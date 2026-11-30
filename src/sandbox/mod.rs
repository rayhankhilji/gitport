//! Sandbox backends. A [`Spec`] is the backend-neutral description of one sandboxed process;
//! each backend turns it into an OS-level boundary.
//!
//! Enforcement matrix (see docs/ARCHITECTURE.md):
//!
//! | backend  | filesystem             | network none | network allowlist                 |
//! |----------|------------------------|--------------|-----------------------------------|
//! | bwrap    | enforced (mount ns)    | enforced     | enforced (netns + socket bridge)  |
//! | seatbelt | enforced (SBPL)        | enforced     | enforced (only proxy port open)   |
//! | docker   | enforced (bind mounts) | enforced     | enforced on Linux; advisory macOS |
//! | wasm     | enforced (WASI preopens; read-only not enforced) | enforced | not supported (denied) |
//! | none     | NOT sandboxed          | –            | –                                 |

pub mod bwrap;
pub mod docker;
pub mod seatbelt;
pub mod seccomp;
pub mod wasm;

use crate::manifest::Manifest;
use crate::net::{self, NetPolicy};
use crate::store::Grants;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct Spec {
    pub name: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub pkg_dir: PathBuf,
    pub pkg_writable: bool,
    /// Private writable $HOME (state dir).
    pub home: PathBuf,
    /// Private writable temp dir.
    pub tmp: PathBuf,
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    /// Read-only toolchain prefixes (node, python, cargo…) the command needs.
    pub toolchain: Vec<PathBuf>,
    pub net: NetPolicy,
    pub runtime: String,
    pub interactive: bool,
}

/// How the backend should wire networking for the process.
#[derive(Debug, Clone)]
pub enum NetSetup {
    None,
    All,
    /// Host-loopback TCP proxy (Seatbelt, advisory Docker).
    TcpProxy(u16),
    /// Unix-socket proxy bridged into an isolated netns by `gitport __shim`.
    UdsProxy {
        socket: PathBuf,
        inner_port: u16,
    },
}

pub trait Backend {
    fn name(&self) -> &'static str;
    /// Ok if usable on this machine; Err explains how to get it.
    fn check(&self) -> Result<()>;
    /// Whether this backend can isolate the network so only a unix-socket bridge remains.
    fn supports_uds_bridge(&self) -> bool {
        false
    }
    fn command(&self, spec: &Spec, net: &NetSetup) -> Result<Command>;
}

pub struct NoSandbox;
impl Backend for NoSandbox {
    fn name(&self) -> &'static str {
        "none"
    }
    fn check(&self) -> Result<()> {
        Ok(())
    }
    fn command(&self, spec: &Spec, net: &NetSetup) -> Result<Command> {
        let mut c = Command::new(&spec.argv[0]);
        c.args(&spec.argv[1..])
            .current_dir(&spec.cwd)
            .env_clear()
            .envs(&spec.env);
        apply_proxy_env(&mut c, net);
        Ok(c)
    }
}

pub fn backend_by_name(name: &str) -> Result<Box<dyn Backend>> {
    Ok(match name {
        "bwrap" | "bubblewrap" => Box::new(bwrap::Bwrap),
        "seatbelt" | "sandbox-exec" => Box::new(seatbelt::Seatbelt),
        "docker" | "podman" => Box::new(docker::Docker::detect()),
        "wasm" | "wasmtime" => Box::new(wasm::Wasm),
        "none" => Box::new(NoSandbox),
        other => {
            bail!("unknown backend {other:?} (expected auto, bwrap, seatbelt, docker, wasm, none)")
        }
    })
}

/// Pick a backend: explicit choice > runtime requirement > best native option.
pub fn select(requested: Option<&str>, runtime: &str) -> Result<Box<dyn Backend>> {
    let requested = requested.filter(|s| !s.is_empty() && *s != "auto");
    let cfg = crate::store::Config::load().backend;
    let choice = requested
        .map(String::from)
        .or(cfg)
        .unwrap_or_else(|| "auto".into());
    if choice == "none" {
        return Ok(Box::new(NoSandbox));
    }
    if choice != "auto" {
        let b = backend_by_name(&choice)?;
        b.check()?;
        return Ok(b);
    }
    let candidates: Vec<&str> = match runtime {
        "wasm" => vec!["wasm"],
        "docker" => vec!["docker"],
        _ if cfg!(target_os = "macos") => vec!["seatbelt", "docker"],
        _ if cfg!(target_os = "linux") => vec!["bwrap", "docker"],
        _ => vec!["docker"],
    };
    let mut why = vec![];
    for c in &candidates {
        let b = backend_by_name(c)?;
        match b.check() {
            Ok(()) => return Ok(b),
            Err(e) => why.push(format!("  {c}: {e}")),
        }
    }
    bail!(
        "no sandbox backend available for runtime {runtime:?}:\n{}\nInstall one, or pass --backend none --unsafe-no-sandbox to run unsandboxed.",
        why.join("\n")
    )
}

fn real_home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Expand `$WORKSPACE`, `$HOME`, `$PKG`, `$TMP`, `~` and workspace-relative paths.
pub fn expand_path(p: &str, workspace: &Path, pkg: &Path, tmp: &Path) -> PathBuf {
    let p = p.trim();
    let sub = |rest: &str, base: &Path| -> PathBuf {
        let rest = rest.trim_start_matches('/');
        if rest.is_empty() {
            base.to_path_buf()
        } else {
            base.join(rest)
        }
    };
    if let Some(r) = p.strip_prefix("$WORKSPACE") {
        sub(r, workspace)
    } else if let Some(r) = p.strip_prefix("$HOME") {
        sub(r, &real_home())
    } else if let Some(r) = p.strip_prefix("$PKG") {
        sub(r, pkg)
    } else if let Some(r) = p.strip_prefix("$TMP") {
        sub(r, tmp)
    } else if p == "~" || p.starts_with("~/") {
        sub(&p[1..], &real_home())
    } else if p.starts_with('/') {
        PathBuf::from(p)
    } else {
        workspace.join(p.trim_start_matches("./"))
    }
}

const SYSTEM_PREFIXES: &[&str] = &[
    "/usr/",
    "/bin/",
    "/sbin/",
    "/lib",
    "/opt/homebrew/",
    "/System/",
    "/Library/",
];

/// For a command name, find the read-only prefix that must be visible for it to run.
fn toolchain_for(cmd: &str, path_env: &str) -> Option<(PathBuf, PathBuf)> {
    if cmd.contains('/') {
        return None;
    }
    let found = which::which_in(cmd, Some(path_env), "/").ok()?;
    let real = found.canonicalize().unwrap_or(found.clone());
    let bin_dir = found.parent()?.to_path_buf();
    let real_s = real.to_string_lossy();
    if SYSTEM_PREFIXES.iter().any(|p| real_s.starts_with(p)) && !real_s.starts_with("/usr/local/") {
        return Some((PathBuf::new(), bin_dir));
    }
    let real_bin = real.parent()?;
    let prefix = real_bin.parent()?.to_path_buf();
    let home = real_home();
    // Never expose all of $HOME or ~/.local (keyrings, app data live there): bind only the bin dir.
    let prefix = if prefix == home
        || prefix == home.join(".local")
        || prefix == Path::new("/")
        || prefix == Path::new("/usr/local")
    {
        real_bin.to_path_buf()
    } else {
        prefix
    };
    Some((prefix, bin_dir))
}

pub struct SpecInput<'a> {
    pub name: &'a str,
    pub manifest: &'a Manifest,
    pub pkg_dir: &'a Path,
    pub workspace: &'a Path,
    pub grants: &'a Grants,
    pub argv: Vec<String>,
    pub install_phase: bool,
    pub interactive: bool,
    /// Resolved secrets/env values to pass in (already filtered to allowed names).
    pub env_values: BTreeMap<String, String>,
}

pub fn build_spec(i: SpecInput) -> Result<Spec> {
    let m = i.manifest;
    let state = crate::store::state_dir(i.name);
    let home = state.join("home");
    let tmp = state.join("tmp");
    std::fs::create_dir_all(&home)?;
    std::fs::create_dir_all(&tmp)?;
    let pkg = i.pkg_dir.to_path_buf();
    let ws = i.workspace.to_path_buf();
    let exp = |v: &[String]| -> Vec<PathBuf> {
        v.iter().map(|p| expand_path(p, &ws, &pkg, &tmp)).collect()
    };

    let (read, write, net_entries) = if i.install_phase {
        (vec![], vec![], m.install_net())
    } else {
        let mut r = exp(&m.ports.read);
        r.extend(exp(&i.grants.read));
        let mut w = exp(&m.ports.write);
        w.extend(exp(&i.grants.write));
        let mut n = m.ports.net.clone();
        n.extend(i.grants.net.iter().cloned());
        (r, w, n)
    };
    let net = NetPolicy::from_entries(&net_entries);

    let host_path = std::env::var("PATH").unwrap_or_default();
    let mut toolchain = vec![];
    let mut path_dirs: Vec<PathBuf> = vec![];
    let mut cmds: Vec<String> = vec![i.argv[0].clone()];
    if i.install_phase {
        cmds.extend(
            [
                "npm", "node", "python3", "pip", "uv", "cargo", "rustc", "go", "git",
            ]
            .map(String::from),
        );
    } else {
        cmds.extend(m.ports.exec.iter().cloned());
        if m.runtime() == "node" {
            cmds.push("node".into());
        }
    }
    for c in &cmds {
        if let Some((prefix, bin)) = toolchain_for(c, &host_path) {
            if !prefix.as_os_str().is_empty() && !toolchain.contains(&prefix) {
                toolchain.push(prefix);
            }
            if !path_dirs.contains(&bin) {
                path_dirs.push(bin);
            }
        }
    }
    // rustup proxies need RUSTUP_HOME
    let mut env = BTreeMap::new();
    let rustup = real_home().join(".rustup");
    if m.runtime() == "rust" && rustup.is_dir() {
        toolchain.push(rustup.clone());
        env.insert("RUSTUP_HOME".into(), rustup.display().to_string());
    }
    for extra in [
        ".gitport/bin",
        "node_modules/.bin",
        ".venv/bin",
        "target/release",
    ] {
        path_dirs.push(pkg.join(extra));
    }
    for sys in [
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
        "/opt/homebrew/bin",
    ] {
        let p = PathBuf::from(sys);
        if p.exists() && !path_dirs.contains(&p) {
            path_dirs.push(p);
        }
    }
    let path_str = std::env::join_paths(&path_dirs)
        .context("building PATH")?
        .to_string_lossy()
        .to_string();

    env.insert("PATH".into(), path_str.clone());
    env.insert("HOME".into(), home.display().to_string());
    env.insert("TMPDIR".into(), tmp.display().to_string());
    env.insert("GITPORT".into(), "1".into());
    env.insert("GITPORT_PACKAGE".into(), i.name.to_string());
    env.insert("GITPORT_WORKSPACE".into(), ws.display().to_string());
    for k in ["LANG", "LC_ALL", "TERM", "TZ", "COLORTERM", "NO_COLOR"] {
        if let Ok(v) = std::env::var(k) {
            env.insert(k.into(), v);
        }
    }
    if i.install_phase {
        // keep installs reproducible-ish and quiet
        env.insert("npm_config_update_notifier".into(), "false".into());
        env.insert("PIP_NO_INPUT".into(), "1".into());
        env.insert("CI".into(), "1".into());
    }
    for (k, v) in &m.run.env {
        env.insert(k.clone(), v.clone());
    }
    for (k, v) in i.env_values {
        env.insert(k, v);
    }

    // Resolve argv[0]: package-relative paths stay as absolute paths into the package.
    let mut argv = i.argv.clone();
    if argv[0].contains('/') && !argv[0].starts_with('/') {
        argv[0] = pkg
            .join(argv[0].trim_start_matches("./"))
            .display()
            .to_string();
    } else if !argv[0].contains('/') {
        if let Ok(p) = which::which_in(&argv[0], Some(&path_str), &pkg) {
            argv[0] = p.display().to_string();
        }
    }
    let cwd = match &m.run.cwd {
        Some(c) if !i.install_phase => pkg.join(c),
        _ => pkg.clone(),
    };
    Ok(Spec {
        name: i.name.to_string(),
        argv,
        cwd,
        env,
        pkg_dir: repo_root(&pkg),
        pkg_writable: i.install_phase,
        home,
        tmp,
        read: read.into_iter().filter(|p| p.exists()).collect(),
        write: write.into_iter().filter(|p| p.exists()).collect(),
        toolchain,
        net,
        runtime: m.runtime().to_string(),
        interactive: i.interactive,
    })
}

/// For monorepo subdirectories, the whole pinned checkout is mounted (packages often reference
/// `../../tsconfig.json` or workspace lockfiles); `cwd` still points at the subdirectory.
pub fn repo_root(pkg: &Path) -> PathBuf {
    let store = crate::store::store_dir();
    let mut cur = pkg;
    while cur.starts_with(&store) {
        if cur.join(".gitport-complete").exists() {
            return cur.to_path_buf();
        }
        match cur.parent() {
            Some(p) => cur = p,
            None => break,
        }
    }
    pkg.to_path_buf()
}

pub fn apply_proxy_env(c: &mut Command, net: &NetSetup) {
    let port = match net {
        NetSetup::TcpProxy(p) => *p,
        NetSetup::UdsProxy { inner_port, .. } => *inner_port,
        _ => return,
    };
    let url = format!("http://127.0.0.1:{port}");
    for k in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "http_proxy",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        c.env(k, &url);
    }
    c.env("NO_PROXY", "localhost,127.0.0.1")
        .env("no_proxy", "localhost,127.0.0.1");
    // Node ≥22.21/24.5 honors proxy env vars only with this flag.
    c.env("NODE_USE_ENV_PROXY", "1");
}

/// Set up networking for `spec` on backend `b`, returning the NetSetup to hand to `command`.
pub fn prepare_net(b: &dyn Backend, spec: &Spec, verbose: bool) -> Result<NetSetup> {
    Ok(match &spec.net {
        NetPolicy::None => NetSetup::None,
        NetPolicy::All => NetSetup::All,
        policy @ NetPolicy::Allow(_) => {
            if b.supports_uds_bridge() && cfg!(unix) {
                // Unix socket paths are limited to ~104 bytes, so use a short private dir.
                let dir = PathBuf::from(format!("/tmp/gitport-{}", std::process::id()));
                std::fs::create_dir_all(&dir)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
                }
                let socket = dir.join("proxy.sock");
                net::start_proxy(policy.clone(), Some(&socket), verbose)?;
                NetSetup::UdsProxy {
                    socket,
                    inner_port: 18080,
                }
            } else {
                match net::start_proxy(policy.clone(), None, verbose)? {
                    net::ProxyAddr::Tcp(p) => NetSetup::TcpProxy(p),
                    #[cfg(unix)]
                    net::ProxyAddr::Unix(_) => unreachable!(),
                }
            }
        }
    })
}

/// Run `spec` in backend `b`, inheriting stdio (so MCP stdio passes straight through).
pub fn run(b: &dyn Backend, spec: &Spec, verbose: bool) -> Result<i32> {
    let net = prepare_net(b, spec, verbose)?;
    let mut cmd = b.command(spec, &net)?;
    if verbose {
        eprintln!("gitport: [{}] {}", b.name(), describe(&cmd));
    }
    let status = cmd
        .status()
        .with_context(|| format!("starting sandbox ({})", b.name()))?;
    if let NetSetup::UdsProxy { socket, .. } = &net {
        let _ = std::fs::remove_file(socket);
        if let Some(d) = socket.parent() {
            let _ = std::fs::remove_dir(d);
        }
    }
    Ok(status.code().unwrap_or(1))
}

pub fn describe(c: &Command) -> String {
    let mut s = shell_quote(&c.get_program().to_string_lossy());
    for a in c.get_args() {
        s.push(' ');
        s.push_str(&shell_quote(&a.to_string_lossy()));
    }
    s
}

pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@,+".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands() {
        let ws = Path::new("/w");
        let pkg = Path::new("/p");
        let tmp = Path::new("/t");
        assert_eq!(expand_path("$WORKSPACE", ws, pkg, tmp), PathBuf::from("/w"));
        assert_eq!(expand_path("./src", ws, pkg, tmp), PathBuf::from("/w/src"));
        assert_eq!(expand_path("src", ws, pkg, tmp), PathBuf::from("/w/src"));
        assert_eq!(
            expand_path("$PKG/data", ws, pkg, tmp),
            PathBuf::from("/p/data")
        );
        assert_eq!(expand_path("/etc/x", ws, pkg, tmp), PathBuf::from("/etc/x"));
        assert_eq!(
            expand_path("$WORKSPACE/a/b", ws, pkg, tmp),
            PathBuf::from("/w/a/b")
        );
    }
}
