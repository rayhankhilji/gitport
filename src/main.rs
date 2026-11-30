//! gitport — sandboxed package manager and runtime for AI agent tools.

mod clients;
mod fetch;
mod infer;
mod jsonc;
mod manifest;
mod mcp;
mod net;
mod ops;
mod refs;
mod registry;
mod remote;
mod sandbox;
mod secrets;
mod store;
mod ui;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
}

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use std::io::IsTerminal;
use std::path::PathBuf;
use store::{Db, Grants};

#[derive(Parser)]
#[command(name = "gitport", version, about = "Install and run any Git repo as a sandboxed tool for AI agents.", long_about = None)]
struct Cli {
    /// Print sandbox commands and network decisions.
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args, Clone, Default)]
struct Perms {
    /// Extra network host to allow (repeatable), e.g. --allow-net api.example.com
    #[arg(long = "allow-net", value_name = "HOST")]
    allow_net: Vec<String>,
    /// Extra path the tool may read (repeatable)
    #[arg(long = "read", value_name = "PATH")]
    read: Vec<String>,
    /// Extra path the tool may write (repeatable)
    #[arg(long = "write", value_name = "PATH")]
    write: Vec<String>,
    /// Extra env var / secret to pass in (repeatable)
    #[arg(long = "allow-env", value_name = "NAME")]
    allow_env: Vec<String>,
    /// Make the tool read-only: drop all declared write ports
    #[arg(long = "read-only")]
    read_only: bool,
}

impl Perms {
    fn grants(&self) -> Grants {
        Grants {
            net: self.allow_net.clone(),
            read: self.read.clone(),
            write: self.write.clone(),
            env: self.allow_env.clone(),
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Install a package and wire it into your agent clients.
    Add {
        /// gh:owner/repo, owner/repo, @ns/name, a GitHub URL, or a local path
        reference: String,
        /// Local name (defaults to the manifest's package.name)
        #[arg(long)]
        name: Option<String>,
        /// Agent client(s) to wire into: an id from `gitport clients`, `all` (detected), or `none`
        #[arg(long = "client", short = 'c')]
        clients: Vec<String>,
        /// Write project-level client config (.mcp.json, .cursor/mcp.json…) instead of user-level
        #[arg(long)]
        project: bool,
        #[command(flatten)]
        perms: Perms,
        /// Approve without prompting
        #[arg(short, long)]
        yes: bool,
        /// Sandbox backend: auto, bwrap, seatbelt, docker, wasm, none
        #[arg(long)]
        backend: Option<String>,
        /// Replace existing client entries even if gitport didn't create them
        #[arg(long)]
        force: bool,
    },
    /// Run a package (installed name or any reference) inside its sandbox.
    Run(RunArgs),
    /// Mount a package onto a directory: run it with that directory as its workspace.
    Mount {
        reference: String,
        dir: PathBuf,
        #[command(flatten)]
        run: RunShared,
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Show installed packages that have newer commits upstream.
    Outdated {
        #[arg(long)]
        json: bool,
    },
    /// Update packages. If an update asks for new permissions, you are shown the diff and asked again.
    Update {
        /// Package names (default: all installed)
        names: Vec<String>,
        /// Move to a different reference, e.g. --to gh:owner/repo@v2.0 (one package only)
        #[arg(long)]
        to: Option<String>,
        /// Approve new permissions without prompting
        #[arg(short, long)]
        yes: bool,
    },
    /// List installed packages.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Uninstall a package and remove it from agent client configs.
    Remove { name: String },
    /// Show a package's manifest, permissions and risk without installing.
    Info {
        reference: String,
        #[arg(long)]
        json: bool,
    },
    /// Print the exact sandbox command / profile gitport would use.
    Explain {
        reference: String,
        #[arg(long)]
        backend: Option<String>,
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
    /// Create a gitport.toml for the current repo (inferred, for you to edit).
    Init {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Validate a gitport.toml.
    Validate {
        #[arg(default_value = "gitport.toml")]
        path: PathBuf,
    },
    /// Ask gitport.works to (re)index a repo (defaults to this repo's GitHub origin).
    Publish {
        repo: Option<String>,
        #[arg(long, default_value = "")]
        subdir: String,
    },
    /// Search the gitport.works registry.
    Search {
        query: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// List supported agent clients and which are installed here.
    Clients,
    /// Manage secrets (stored in the OS keychain).
    Secret {
        #[command(subcommand)]
        cmd: SecretCmd,
    },
    /// Check sandbox backends, remotes and agent clients on this machine.
    Doctor,
    /// Run gitport itself as an MCP server, so agents can search, inspect, install and run tools.
    Mcp,
    #[command(name = "__shim", hide = true)]
    Shim {
        #[arg(long)]
        uds: PathBuf,
        #[arg(long)]
        port: u16,
        #[arg(last = true)]
        argv: Vec<String>,
    },
}

#[derive(Args, Clone)]
struct RunShared {
    /// Sandbox backend: auto, bwrap, seatbelt, docker, wasm, none
    #[arg(long)]
    backend: Option<String>,
    /// Run on a remote sandbox provider instead (boat, agent37, …)
    #[arg(long)]
    remote: Option<String>,
    /// Keep the remote sandbox after the run
    #[arg(long)]
    keep: bool,
    #[command(flatten)]
    perms: Perms,
    /// Approve running an uninstalled package without prompting
    #[arg(short, long)]
    yes: bool,
    /// Required with --backend none
    #[arg(long)]
    unsafe_no_sandbox: bool,
}

#[derive(Args)]
struct RunArgs {
    target: String,
    /// Directory the tool sees as $WORKSPACE (default: current directory)
    #[arg(long, short = 'w')]
    workspace: Option<PathBuf>,
    #[command(flatten)]
    run: RunShared,
    /// Arguments passed to the tool
    #[arg(last = true)]
    args: Vec<String>,
}

#[derive(Subcommand)]
enum SecretCmd {
    /// Store a secret (prompts for the value)
    Set {
        name: String,
        /// Value (avoid: ends up in shell history). Omit to be prompted.
        #[arg(long)]
        value: Option<String>,
    },
    /// Delete a secret
    Rm { name: String },
    /// List stored secret names
    Ls,
}

fn main() {
    let cli = Cli::parse();
    match real_main(cli) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("gitport: error: {e:#}");
            std::process::exit(1);
        }
    }
}

fn real_main(cli: Cli) -> Result<i32> {
    let v = cli.verbose;
    match cli.cmd {
        Cmd::Add {
            reference,
            name,
            clients,
            project,
            perms,
            yes,
            backend,
            force,
        } => cmd_add(
            &reference,
            name.as_deref(),
            clients,
            project,
            perms,
            yes,
            backend.as_deref(),
            force,
            v,
        ),
        Cmd::Run(a) => cmd_run(&a.target, a.workspace, a.run, a.args, v),
        Cmd::Mount {
            reference,
            dir,
            run,
            args,
        } => cmd_run(&reference, Some(dir), run, args, v),
        Cmd::Outdated { json } => cmd_outdated(json),
        Cmd::Update { names, to, yes } => cmd_update(names, to, yes, v),
        Cmd::List { json } => cmd_list(json),
        Cmd::Remove { name } => cmd_remove(&name),
        Cmd::Info { reference, json } => cmd_info(&reference, json),
        Cmd::Explain {
            reference,
            backend,
            workspace,
        } => cmd_explain(&reference, backend.as_deref(), workspace),
        Cmd::Init { dir, force } => cmd_init(&dir, force),
        Cmd::Validate { path } => cmd_validate(&path),
        Cmd::Publish { repo, subdir } => cmd_publish(repo, &subdir),
        Cmd::Search { query, kind, json } => cmd_search(&query, kind.as_deref(), json),
        Cmd::Clients => cmd_clients(),
        Cmd::Secret { cmd } => cmd_secret(cmd),
        Cmd::Doctor => cmd_doctor(),
        Cmd::Mcp => mcp::serve(),
        Cmd::Shim { uds, port, argv } => {
            #[cfg(unix)]
            return net::run_shim(&uds, port, &argv);
            #[cfg(not(unix))]
            {
                let _ = (uds, port, argv);
                bail!("__shim is unix-only")
            }
        }
    }
}

fn apply_perms(t: &mut ops::Target, p: &Perms) {
    let g = p.grants();
    for (dst, src) in [
        (&mut t.grants.net, g.net),
        (&mut t.grants.read, g.read),
        (&mut t.grants.write, g.write),
        (&mut t.grants.env, g.env),
    ] {
        for s in src {
            if !dst.contains(&s) {
                dst.push(s);
            }
        }
    }
    if p.read_only {
        t.manifest.ports.write.clear();
        t.grants.write.clear();
    }
}

fn check_unsafe(backend: Option<&str>, unsafe_ok: bool) -> Result<()> {
    if backend == Some("none") && !unsafe_ok {
        bail!("--backend none runs the tool WITHOUT a sandbox; add --unsafe-no-sandbox if you really mean it");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cmd_add(
    reference: &str,
    name: Option<&str>,
    clients_arg: Vec<String>,
    project: bool,
    perms: Perms,
    yes: bool,
    backend: Option<&str>,
    force: bool,
    v: bool,
) -> Result<i32> {
    check_unsafe(backend, true)?;
    let r = refs::PkgRef::parse(reference)?;
    eprintln!("{}", ui::dim(&format!("gitport: fetching {}", r.id())));
    let f = fetch::fetch(&r)?;
    for w in &f.validation.warnings {
        ui::warn(w);
    }
    if !f.validation.is_valid() {
        bail!("invalid manifest:\n  {}", f.validation.errors.join("\n  "));
    }
    let mut t = ops::resolve_fetched(f, name);
    apply_perms(&mut t, &perms);
    let risk = t.risk();
    let steps = t.manifest.install_steps(&t.pkg_dir);
    ui::print_ports(
        &format!(
            "{} ({}@{})",
            t.name,
            t.id,
            &t.commit[..t.commit.len().min(12)]
        ),
        &t.manifest,
        &risk,
        &t.source,
        &t.grants,
        &steps,
    );
    if t.source == "inferred" {
        ui::warn("this repo has no gitport.toml and no curated overlay; gitport guessed how to run it with minimal permissions. Widen them with --allow-net / --write if it fails.");
    }
    if !yes
        && !ui::confirm(
            "Install with these permissions?",
            risk.grade != "D" && risk.grade != "F",
        )
    {
        if !std::io::stdin().is_terminal() {
            bail!("not a terminal: pass --yes to approve non-interactively");
        }
        eprintln!("aborted");
        return Ok(1);
    }
    ops::install(&t, backend, v)?;

    // secrets
    for n in t.manifest.ports.env.iter().chain(t.grants.env.iter()) {
        if secrets::resolve(std::slice::from_ref(n)).1.is_empty() {
            continue;
        }
        let meta = t.manifest.secrets.get(n);
        let required = meta.map(|s| s.required).unwrap_or(false);
        if std::io::stdin().is_terminal() && !yes {
            let desc = meta.and_then(|s| s.description.clone()).unwrap_or_default();
            let url = meta
                .and_then(|s| s.url.clone())
                .map(|u| format!(" ({u})"))
                .unwrap_or_default();
            eprintln!("{} {desc}{url}", ui::bold(n));
            let val = rpassword::prompt_password(format!(
                "  value for {n}{}: ",
                if required { "" } else { " (Enter to skip)" }
            ))?;
            if !val.is_empty() {
                let where_ = secrets::set(n, &val)?;
                eprintln!("  stored in {where_}");
            }
        } else if required {
            ui::warn(&format!(
                "{n} is required: run `gitport secret set {n}` before using {}",
                t.name
            ));
        }
    }

    // agent clients
    let scope = if project {
        clients::Scope::Project
    } else {
        clients::Scope::User
    };
    let root = std::env::current_dir()?;
    let mut targets: Vec<clients::ClientDef> = vec![];
    let detected: Vec<clients::ClientDef> = clients::all()
        .into_iter()
        .filter(|c| c.detected() || project)
        .collect();
    if clients_arg.iter().any(|c| c == "none") {
    } else if clients_arg.is_empty() || clients_arg.iter().any(|c| c == "all") {
        let pool: Vec<_> = detected
            .into_iter()
            .filter(|c| c.config_path(scope, &root).is_some())
            .filter(|c| !project || c.paths.project.is_some())
            .collect();
        if clients_arg.is_empty() && std::io::stdin().is_terminal() && !yes && !pool.is_empty() {
            eprintln!("\nWire {} into which agent clients?", ui::bold(&t.name));
            for (i, c) in pool.iter().enumerate() {
                eprintln!("  {}) {}", i + 1, c.name);
            }
            let ans = ui::ask("Numbers separated by spaces, Enter = all, 0 = none: ");
            if ans.is_empty() {
                targets = pool;
            } else {
                for tok in ans.split([' ', ',']).filter(|s| !s.is_empty()) {
                    if let Ok(i) = tok.parse::<usize>() {
                        if i >= 1 && i <= pool.len() {
                            targets.push(pool[i - 1].clone());
                        }
                    }
                }
            }
        } else {
            targets = pool;
        }
    } else {
        for id in &clients_arg {
            targets.push(clients::find(id)?);
        }
    }
    let mut args = vec!["run".to_string(), t.name.clone()];
    if project {
        args.extend(["--workspace".into(), root.display().to_string()]);
    }
    let mut wired = vec![];
    for c in &targets {
        match clients::wire(c, scope, &root, &t.name, &args, force) {
            Ok(p) => {
                eprintln!(
                    "  wired into {} {}",
                    c.name,
                    ui::dim(&format!("({})", p.display()))
                );
                wired.push(format!(
                    "{}:{}:{}",
                    c.id,
                    if project { "project" } else { "user" },
                    p.display()
                ));
            }
            Err(e) => ui::warn(&format!("{}: {e:#}", c.name)),
        }
    }
    ops::record(&t, backend, wired.clone())?;
    eprintln!(
        "\n✔ installed {} {}",
        ui::bold(&t.name),
        ui::grade_badge(&risk.grade)
    );
    if wired.is_empty() {
        eprintln!("  run it:   gitport run {}", t.name);
        eprintln!(
            "  wire it:  gitport add {} --client claude-code   (see `gitport clients`)",
            t.id
        );
    } else {
        eprintln!("  restart your agent client to pick it up");
    }
    Ok(0)
}

fn cmd_run(
    target: &str,
    workspace: Option<PathBuf>,
    o: RunShared,
    args: Vec<String>,
    v: bool,
) -> Result<i32> {
    check_unsafe(o.backend.as_deref(), o.unsafe_no_sandbox)?;
    let mut t = ops::resolve(target, None)?;
    apply_perms(&mut t, &o.perms);
    if let Some(remote) = &o.remote {
        let r = remote::provider(remote)?;
        let mut names = t.manifest.ports.env.clone();
        names.extend(t.grants.env.iter().cloned());
        let (env, _) = secrets::resolve(&names);
        let mut command = t.manifest.run.command.clone();
        command.extend(args);
        return remote::run(
            r.as_ref(),
            remote::RemoteRun {
                pkg_dir: &t.pkg_dir,
                install: t.manifest.install_steps(&t.pkg_dir),
                command,
                env,
                keep: o.keep,
            },
        );
    }
    if !t.installed {
        let risk = t.risk();
        let steps = t.manifest.install_steps(&t.pkg_dir);
        let interactive = std::io::stdin().is_terminal();
        if !o.yes {
            ui::print_ports(
                &format!("{} ({})", t.name, t.id),
                &t.manifest,
                &risk,
                &t.source,
                &t.grants,
                &steps,
            );
            if !interactive {
                bail!(
                    "{} is not installed; run `gitport add {}` first, or pass --yes",
                    t.name,
                    target
                );
            }
            if !ui::confirm(
                "Run with these permissions?",
                risk.grade != "D" && risk.grade != "F",
            ) {
                return Ok(1);
            }
        }
        ops::install(&t, o.backend.as_deref(), v)?;
    }
    let interactive = std::io::stdin().is_terminal() && t.manifest.kind() != "mcp-server";
    let res = ops::run(
        &t,
        ops::RunOpts {
            workspace: workspace.as_deref(),
            backend: o.backend.as_deref(),
            args,
            argv_override: None,
            interactive,
            verbose: v,
            capture: false,
        },
    )?;
    Ok(res.code)
}

fn cmd_list(json: bool) -> Result<i32> {
    let db = Db::load()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&db.packages)?);
        return Ok(0);
    }
    if db.packages.is_empty() {
        eprintln!("nothing installed yet — try `gitport add owner/repo`");
        return Ok(0);
    }
    for p in &db.packages {
        let grade = ops::load_installed(p)
            .map(|t| t.risk().grade)
            .unwrap_or_else(|_| "?".into());
        let clients: Vec<&str> = p
            .clients
            .iter()
            .filter_map(|c| c.split(':').next())
            .collect();
        println!(
            "{:<24} {} {:<44} {}",
            p.name,
            ui::grade_badge(&grade),
            p.id,
            if clients.is_empty() {
                String::new()
            } else {
                format!("→ {}", clients.join(", "))
            }
        );
    }
    Ok(0)
}

fn cmd_remove(name: &str) -> Result<i32> {
    let mut db = Db::load()?;
    let Some(p) = db.remove(name) else {
        bail!("{name} is not installed")
    };
    for c in &p.clients {
        let mut parts = c.splitn(3, ':');
        let (Some(id), Some(_scope), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if let Ok(def) = clients::find(id) {
            match clients::unwire(&def, std::path::Path::new(path), name) {
                Ok(true) => eprintln!("  removed from {} ({path})", def.name),
                Ok(false) => {}
                Err(e) => ui::warn(&format!("{}: {e}", def.name)),
            }
        }
    }
    db.save()?;
    let _ = std::fs::remove_dir_all(store::pkg_meta_dir(name));
    let _ = std::fs::remove_dir_all(store::state_dir(name));
    eprintln!("✔ removed {name}");
    Ok(0)
}

fn cmd_info(reference: &str, json: bool) -> Result<i32> {
    let t = ops::resolve(reference, None)?;
    let risk = t.risk();
    let steps = t.manifest.install_steps(&t.pkg_dir);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "name": t.name, "id": t.id, "commit": t.commit, "source": t.source, "installed": t.installed,
                "manifest": t.manifest, "manifest_sha256": manifest::sha256_hex(&t.manifest_text),
                "risk": risk, "install_steps": steps, "install_net": t.manifest.install_net(),
            }))?
        );
    } else {
        ui::print_ports(
            &format!(
                "{} ({}@{})",
                t.name,
                t.id,
                &t.commit[..t.commit.len().min(12)]
            ),
            &t.manifest,
            &risk,
            &t.source,
            &t.grants,
            &steps,
        );
    }
    Ok(0)
}

fn cmd_explain(reference: &str, backend: Option<&str>, workspace: Option<PathBuf>) -> Result<i32> {
    let t = ops::resolve(reference, None)?;
    let opts = ops::RunOpts {
        workspace: workspace.as_deref(),
        backend,
        args: vec![],
        argv_override: None,
        interactive: false,
        verbose: false,
        capture: false,
    };
    let (b, spec) = ops::build_run_spec(&t, &opts)?;
    let net = match &spec.net {
        net::NetPolicy::None => sandbox::NetSetup::None,
        net::NetPolicy::All => sandbox::NetSetup::All,
        _ if b.supports_uds_bridge() => sandbox::NetSetup::UdsProxy {
            socket: spec.tmp.join("proxy.sock"),
            inner_port: 18080,
        },
        _ => sandbox::NetSetup::TcpProxy(18080),
    };
    println!("# backend: {}   network: {:?}", b.name(), spec.net);
    if b.name() == "bwrap" && std::env::var("GITPORT_SECCOMP").map_or(true, |v| v != "off") {
        println!(
            "# seccomp denies (EPERM): {}",
            sandbox::seccomp::denied_names().join(" ")
        );
    }
    if b.name() == "seatbelt" {
        println!(
            "# Seatbelt profile:\n{}",
            sandbox::seatbelt::profile(&spec, &net)
        );
    }
    let mut cmd = b.command(&spec, &net)?;
    let mut envs: Vec<String> = cmd
        .get_envs()
        .filter_map(|(k, v)| v.map(|v| format!("{}={}", k.to_string_lossy(), v.to_string_lossy())))
        .collect();
    envs.sort();
    for e in envs {
        let redacted = match e.split_once('=') {
            Some((k, _)) if t.manifest.ports.env.iter().any(|n| n == k) => format!("{k}=<secret>"),
            _ => e,
        };
        println!("# env {redacted}");
    }
    cmd.env_clear();
    println!("{}", sandbox::describe(&cmd));
    Ok(0)
}

fn cmd_init(dir: &std::path::Path, force: bool) -> Result<i32> {
    let path = dir.join(manifest::MANIFEST_FILE);
    if path.exists() && !force {
        bail!(
            "{} already exists (use --force to overwrite)",
            path.display()
        );
    }
    let name = dir
        .canonicalize()?
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "tool".into());
    let m = infer::infer(dir, &name).unwrap_or_else(|_| manifest::Manifest {
        schema: Some(1),
        package: manifest::Package {
            name: infer::sanitize_name(&name),
            ..Default::default()
        },
        run: manifest::Run {
            runtime: Some("shell".into()),
            command: vec!["./run.sh".into()],
            ..Default::default()
        },
        ..Default::default()
    });
    let q = |v: &[String]| {
        v.iter()
            .map(|s| format!("{s:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let text = format!(
        r#"# gitport.toml — makes this repo installable by any agent: `gitport add <owner>/<repo>`
# Spec: https://github.com/rayhankhilji/gitport/blob/main/docs/SPEC.md
schema = 1

[package]
name = {name:?}
description = {desc:?}
kind = {kind:?}             # mcp-server | cli | workflow | skill

[run]
runtime = {runtime:?}         # node | python | rust | go | binary | docker | wasm | shell
command = [{cmd}]
# transport = "stdio"     # mcp-server only: stdio | http (+ port)

# [install]
# steps = [["npm", "ci"]]  # default depends on runtime
# net = ["registry.npmjs.org"]

# Everything not listed here is denied.
[ports]
net = []                  # e.g. ["api.github.com", "*.example.com"]
read = ["$WORKSPACE"]     # the directory the user mounts
write = []                # e.g. ["$WORKSPACE"] if the tool edits files
env = []                  # secrets, e.g. ["GITHUB_TOKEN"]

# [secrets.GITHUB_TOKEN]
# description = "GitHub token with repo scope"
# required = true
# url = "https://github.com/settings/tokens"
"#,
        name = m.package.name,
        desc = m.package.description.clone().unwrap_or_default(),
        kind = m.kind(),
        runtime = m.runtime(),
        cmd = q(&m.run.command),
    );
    std::fs::write(&path, text)?;
    eprintln!(
        "✔ wrote {} — review the [ports] section, then `gitport validate` and `gitport add .`",
        path.display()
    );
    Ok(0)
}

fn cmd_validate(path: &std::path::Path) -> Result<i32> {
    let path = if path.is_dir() {
        path.join(manifest::MANIFEST_FILE)
    } else {
        path.to_path_buf()
    };
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let (m, v) = manifest::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    for w in &v.warnings {
        ui::warn(w);
    }
    if !v.is_valid() {
        for e in &v.errors {
            eprintln!("error: {e}");
        }
        return Ok(1);
    }
    let r = manifest::risk(&m, false);
    eprintln!(
        "✔ {} is valid — {} {} (score {})",
        path.display(),
        m.package.name,
        ui::grade_badge(&r.grade),
        r.score
    );
    for code in &r.reasons {
        eprintln!("  • {}", manifest::explain_reason(code));
    }
    Ok(0)
}

fn cmd_publish(repo: Option<String>, subdir: &str) -> Result<i32> {
    let repo = match repo {
        Some(r) => r,
        None => {
            let out = std::process::Command::new("git")
                .args(["remote", "get-url", "origin"])
                .output()?;
            let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let slug = url
                .trim_end_matches(".git")
                .rsplit_once("github.com")
                .map(|(_, s)| s.trim_start_matches([':', '/']).to_string())
                .context("no GitHub origin remote; pass owner/repo")?;
            format!("gh:{slug}")
        }
    };
    let res = registry::reindex(&repo, subdir)?;
    let page = format!("{}/{}", registry::base(), repo.trim_start_matches("gh:"));
    eprintln!(
        "✔ indexed {repo} — grade {}",
        res["risk"]["grade"].as_str().unwrap_or("?")
    );
    eprintln!("  {page}");
    Ok(0)
}

fn cmd_search(q: &str, kind: Option<&str>, json: bool) -> Result<i32> {
    let res = registry::search(q, kind, 20)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&res)?);
        return Ok(0);
    }
    let items = res["results"]
        .as_array()
        .or(res.as_array())
        .cloned()
        .unwrap_or_default();
    if items.is_empty() {
        eprintln!("no results for {q:?}");
    }
    for p in items {
        println!(
            "{} {:<40} {}",
            ui::grade_badge(p["risk"]["grade"].as_str().unwrap_or("?")),
            p["id"].as_str().unwrap_or(""),
            ui::dim(p["description"].as_str().unwrap_or(""))
        );
    }
    Ok(0)
}

fn cmd_clients() -> Result<i32> {
    let root = std::env::current_dir()?;
    for c in clients::all() {
        let user = c
            .config_path(clients::Scope::User, &root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "-".into());
        println!(
            "{} {:<16} {:<20} {}",
            if c.detected() { "●" } else { "○" },
            c.id,
            c.name,
            ui::dim(&user)
        );
        if let Some(d) = &c.docs {
            println!("  {:<37}{}", "", ui::dim(d));
        }
    }
    eprintln!("\n● = detected on this machine. Add more: drop a TOML file in ~/.gitport/clients/ (see clients/README.md)");
    Ok(0)
}

fn cmd_secret(cmd: SecretCmd) -> Result<i32> {
    match cmd {
        SecretCmd::Set { name, value } => {
            let v = match value {
                Some(v) => v,
                None => rpassword::prompt_password(format!("value for {name}: "))?,
            };
            if v.is_empty() {
                bail!("empty value");
            }
            eprintln!("✔ stored {name} in {}", secrets::set(&name, &v)?);
        }
        SecretCmd::Rm { name } => {
            secrets::remove(&name)?;
            eprintln!("✔ removed {name}");
        }
        SecretCmd::Ls => {
            for n in secrets::list() {
                println!("{n}");
            }
        }
    }
    Ok(0)
}

fn cmd_doctor() -> Result<i32> {
    println!("{}", ui::bold("Sandbox backends"));
    for name in ["bwrap", "seatbelt", "docker", "wasm"] {
        let b = sandbox::backend_by_name(name)?;
        match b.check() {
            Ok(()) => println!("  ✔ {name}"),
            Err(e) => println!("  ✘ {name:<9} {}", ui::dim(&e.to_string())),
        }
    }
    match sandbox::select(None, "node") {
        Ok(b) => println!("  default for node/python/rust/go: {}", ui::bold(b.name())),
        Err(_) => println!("  {}", ui::bold("no native sandbox available")),
    }
    println!("{}", ui::bold("Remote sandboxes"));
    for p in remote::PROVIDERS {
        let key = if secrets::resolve(&[p.key.to_string()]).1.is_empty() {
            "key set"
        } else {
            "no key"
        };
        println!(
            "  {:<11} {:<13} {}",
            p.id,
            p.status,
            ui::dim(&format!("{} ({key})", p.key))
        );
    }
    println!("{}", ui::bold("Agent clients"));
    for c in clients::all().into_iter().filter(|c| c.detected()) {
        println!("  ● {}", c.name);
    }
    println!("{}", ui::bold("Tools"));
    for t in ["git", "node", "npm", "python3", "uv", "cargo", "go"] {
        println!(
            "  {} {t}",
            if which::which(t).is_ok() {
                "✔"
            } else {
                "–"
            }
        );
    }
    println!("{}  {}", ui::bold("Home"), store::home().display());
    println!("{}  {}", ui::bold("Registry"), registry::base());
    Ok(0)
}

/// Newest commit the stored reference points at (a pinned SHA or tag simply resolves to itself).
fn latest_commit(reference: &str) -> Result<String> {
    match refs::PkgRef::parse(reference)? {
        r @ refs::PkgRef::Git { .. } => {
            let rev = match &r {
                refs::PkgRef::Git { rev, .. } => rev.clone(),
                _ => None,
            };
            fetch::resolve_commit(&r.clone_url().unwrap(), rev.as_deref())
        }
        refs::PkgRef::Registry { ns, name, .. } => registry::resolve(&ns, &name)?
            .commit
            .context("registry did not return a commit"),
        refs::PkgRef::Local(_) => Ok("local".into()),
    }
}

fn short(c: &str) -> &str {
    &c[..c.len().min(12)]
}

fn cmd_outdated(json: bool) -> Result<i32> {
    let db = Db::load()?;
    let mut rows = vec![];
    for p in db.packages.iter().filter(|p| p.commit != "local") {
        let reference = p.reference.clone().unwrap_or_else(|| p.id.clone());
        let latest = latest_commit(&reference);
        rows.push((p, reference, latest));
    }
    if json {
        let out: Vec<_> = rows
            .iter()
            .map(|(p, r, l)| {
                serde_json::json!({
                    "name": p.name, "reference": r, "current": p.commit,
                    "latest": l.as_ref().ok(), "error": l.as_ref().err().map(|e| e.to_string()),
                    "outdated": l.as_ref().is_ok_and(|l| *l != p.commit),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(0);
    }
    let mut n = 0;
    for (p, r, l) in &rows {
        match l {
            Ok(l) if *l != p.commit => {
                n += 1;
                println!(
                    "{:<24} {} → {}  {}",
                    p.name,
                    short(&p.commit),
                    short(l),
                    ui::dim(r)
                );
            }
            Ok(_) => println!("{:<24} {}", p.name, ui::dim("up to date")),
            Err(e) => println!(
                "{:<24} {}",
                p.name,
                ui::dim(&format!("could not check: {e:#}"))
            ),
        }
    }
    if n > 0 {
        eprintln!("\n{n} update(s) available — run `gitport update`");
    }
    Ok(0)
}

fn cmd_update(names: Vec<String>, to: Option<String>, yes: bool, v: bool) -> Result<i32> {
    let db = Db::load()?;
    let names: Vec<String> = if names.is_empty() {
        db.packages
            .iter()
            .filter(|p| p.commit != "local")
            .map(|p| p.name.clone())
            .collect()
    } else {
        names
    };
    if to.is_some() && names.len() != 1 {
        bail!("--to needs exactly one package name");
    }
    let mut status = 0;
    for name in &names {
        let Some(inst) = db.get(name).cloned() else {
            ui::warn(&format!("{name} is not installed"));
            status = 1;
            continue;
        };
        let old = ops::load_installed(&inst)?;
        let reference = to.clone().unwrap_or_else(|| old.reference.clone());
        if to.is_none() && latest_commit(&reference).ok().as_deref() == Some(old.commit.as_str()) {
            eprintln!("{name}: up to date");
            continue;
        }
        let f = fetch::fetch(&refs::PkgRef::parse(&reference)?)?;
        if !f.validation.is_valid() {
            ui::warn(&format!(
                "{name}: new version has an invalid manifest, skipping:\n  {}",
                f.validation.errors.join("\n  ")
            ));
            status = 1;
            continue;
        }
        let mut new = ops::resolve_fetched(f, Some(name));
        new.grants = old.grants.clone();
        new.backend = old.backend.clone();
        let (ro, rn) = (old.risk(), new.risk());
        let diff = ops::port_diff(&old.manifest, &new.manifest);
        eprintln!(
            "\n{}  {} → {}  {} → {}",
            ui::bold(name),
            short(&old.commit),
            short(&new.commit),
            ui::grade_badge(&ro.grade),
            ui::grade_badge(&rn.grade)
        );
        if diff.is_empty() {
            eprintln!("  {}", ui::dim("no permission changes"));
        }
        for row in &diff {
            for a in &row.added {
                eprintln!("  + {:<16}{a}", row.field);
            }
            for r in &row.removed {
                eprintln!("  - {:<16}{}", row.field, ui::dim(r));
            }
        }
        let needs_ok =
            ops::widens(&diff) || ops::grade_rank(&rn.grade) > ops::grade_rank(&ro.grade);
        if needs_ok && !yes {
            if !std::io::stdin().is_terminal() {
                ui::warn(&format!(
                    "{name}: update asks for new permissions; re-run interactively or with --yes"
                ));
                status = 1;
                continue;
            }
            if !ui::confirm("This update asks for new permissions. Approve?", false) {
                eprintln!("  skipped {name}");
                continue;
            }
        }
        ops::install(&new, new.backend.as_deref(), v)?;
        ops::record(&new, new.backend.as_deref(), inst.clients.clone())?;
        eprintln!("✔ updated {name}");
    }
    Ok(status)
}
