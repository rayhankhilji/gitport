//! Linux backend: Bubblewrap (user + mount + pid + net namespaces).

use super::{apply_proxy_env, Backend, NetSetup, Spec};
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

pub struct Bwrap;

const ETC_FILES: &[&str] = &[
    "/etc/ssl",
    "/etc/ca-certificates",
    "/etc/pki",
    "/etc/resolv.conf",
    "/etc/hosts",
    "/etc/nsswitch.conf",
    "/etc/passwd",
    "/etc/group",
    "/etc/localtime",
    "/etc/alternatives",
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/gai.conf",
    "/etc/host.conf",
    "/etc/mime.types",
    "/etc/os-release",
];

impl Backend for Bwrap {
    fn name(&self) -> &'static str {
        "bwrap"
    }

    fn check(&self) -> Result<()> {
        if !cfg!(target_os = "linux") {
            bail!("bubblewrap is Linux-only");
        }
        which::which("bwrap").context("`bwrap` not found; install bubblewrap (apt install bubblewrap / dnf install bubblewrap)")?;
        let ok = Command::new("bwrap")
            .args([
                "--ro-bind",
                "/",
                "/",
                "--unshare-all",
                "--die-with-parent",
                "true",
            ])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            bail!("bwrap cannot create namespaces here (unprivileged user namespaces disabled? try: sysctl kernel.unprivileged_userns_clone=1)");
        }
        Ok(())
    }

    fn supports_uds_bridge(&self) -> bool {
        true
    }

    fn command(&self, s: &Spec, net: &NetSetup) -> Result<Command> {
        let mut c = Command::new("bwrap");
        let mut a: Vec<String> = vec!["--die-with-parent".into(), "--unshare-all".into()];
        if matches!(net, NetSetup::All) {
            a.push("--share-net".into());
        }
        if !s.interactive {
            a.push("--new-session".into()); // blocks TIOCSTI terminal injection
        }
        let ro = |a: &mut Vec<String>, p: &Path| {
            a.extend([
                "--ro-bind-try".into(),
                p.display().to_string(),
                p.display().to_string(),
            ]);
        };
        a.extend(["--ro-bind".into(), "/usr".into(), "/usr".into()]);
        for d in ["bin", "sbin", "lib", "lib64", "lib32"] {
            let host = Path::new("/").join(d);
            if let Ok(target) = std::fs::read_link(&host) {
                a.extend([
                    "--symlink".into(),
                    target.display().to_string(),
                    host.display().to_string(),
                ]);
            } else if host.exists() {
                ro(&mut a, &host);
            }
        }
        for e in ETC_FILES {
            ro(&mut a, Path::new(e));
        }
        a.extend([
            "--proc".into(),
            "/proc".into(),
            "--dev".into(),
            "/dev".into(),
            "--tmpfs".into(),
            "/tmp".into(),
        ]);
        for t in &s.toolchain {
            ro(&mut a, t);
        }
        for r in &s.read {
            ro(&mut a, r);
        }
        let pkg = s.pkg_dir.display().to_string();
        a.extend([
            if s.pkg_writable {
                "--bind"
            } else {
                "--ro-bind"
            }
            .into(),
            pkg.clone(),
            pkg,
        ]);
        for w in [&s.home, &s.tmp].into_iter().chain(s.write.iter()) {
            let w = w.display().to_string();
            a.extend(["--bind".into(), w.clone(), w]);
        }
        let mut argv = s.argv.clone();
        if let NetSetup::UdsProxy { socket, inner_port } = net {
            let exe = std::env::current_exe()?.canonicalize()?;
            ro(&mut a, &exe);
            let sock_dir = socket.parent().unwrap().display().to_string();
            a.extend(["--bind".into(), sock_dir.clone(), sock_dir]);
            let mut shim = vec![
                exe.display().to_string(),
                "__shim".into(),
                "--uds".into(),
                socket.display().to_string(),
                "--port".into(),
                inner_port.to_string(),
                "--".into(),
            ];
            shim.extend(argv);
            argv = shim;
        }
        if let Some(fd) = seccomp_fd(s)? {
            a.extend(["--seccomp".into(), fd.to_string()]);
        }
        a.extend(["--chdir".into(), s.cwd.display().to_string(), "--".into()]);
        a.extend(argv);
        c.args(a).env_clear().envs(&s.env);
        apply_proxy_env(&mut c, net);
        Ok(c)
    }
}

/// Write the seccomp program to a file in the run's temp dir and hand bwrap an inheritable fd.
/// Disable with `GITPORT_SECCOMP=off` (e.g. to debug a tool that needs a denied syscall).
fn seccomp_fd(s: &Spec) -> Result<Option<i32>> {
    use std::os::fd::IntoRawFd;
    if std::env::var("GITPORT_SECCOMP").is_ok_and(|v| v == "off") {
        return Ok(None);
    }
    let Some(arch) = super::seccomp::Arch::host() else {
        return Ok(None);
    };
    let path = s.tmp.join(format!("seccomp-{}.bpf", std::process::id()));
    std::fs::write(&path, super::seccomp::program(arch))?;
    let fd = std::fs::File::open(&path)?.into_raw_fd();
    let _ = std::fs::remove_file(&path); // the open fd keeps the data alive
                                         // SAFETY: plain fcntl on an fd we own; clears FD_CLOEXEC so bwrap inherits it. The fd is
                                         // intentionally leaked: the parent only waits for the child and then exits.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } != 0 {
        bail!("fcntl on seccomp fd failed");
    }
    Ok(Some(fd))
}
