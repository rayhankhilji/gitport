//! Core operations shared by the CLI and the `gitport mcp` server.

use crate::fetch::{self, Fetched};
use crate::manifest::{self, Manifest};
use crate::refs::PkgRef;
use crate::sandbox::{self, SpecInput};
use crate::store::{self, Db, Grants, Installed};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// Something runnable: either an installed package or a freshly fetched reference.
pub struct Target {
    pub name: String,
    pub id: String,
    pub manifest: Manifest,
    pub manifest_text: String,
    pub pkg_dir: PathBuf,
    pub source: String,
    pub commit: String,
    pub grants: Grants,
    pub backend: Option<String>,
    pub installed: bool,
    pub reference: String,
}

impl Target {
    pub fn risk(&self) -> manifest::Risk {
        manifest::risk(&self.manifest, self.source == "inferred")
    }
    fn from_fetched(f: Fetched, name: Option<&str>) -> Target {
        Target {
            name: name
                .map(String::from)
                .unwrap_or_else(|| f.manifest.package.name.clone()),
            id: f.id,
            manifest_text: f.manifest_text,
            manifest: f.manifest,
            pkg_dir: f.pkg_dir,
            source: f.source,
            commit: f.commit,
            grants: Grants::default(),
            backend: None,
            installed: false,
            reference: f.pkg_ref.spec_string(),
        }
    }
}

pub fn load_installed(i: &Installed) -> Result<Target> {
    let mpath = store::pkg_meta_dir(&i.name).join("manifest.toml");
    let text = std::fs::read_to_string(&mpath).with_context(|| {
        format!(
            "missing {}; reinstall with `gitport add {}`",
            mpath.display(),
            i.id
        )
    })?;
    if manifest::sha256_hex(&text) != i.manifest_sha256 {
        bail!("manifest for {} changed on disk since it was approved (expected sha256 {}); reinstall to re-approve", i.name, i.manifest_sha256);
    }
    let (m, v) = manifest::parse(&text).map_err(|e| anyhow::anyhow!(e))?;
    if !v.is_valid() {
        bail!("installed manifest invalid: {}", v.errors.join("; "));
    }
    Ok(Target {
        name: i.name.clone(),
        id: i.id.clone(),
        manifest: m,
        manifest_text: text,
        pkg_dir: i.pkg_dir.clone(),
        source: i.source.clone(),
        commit: i.commit.clone(),
        grants: i.grants.clone(),
        backend: i.backend.clone(),
        installed: true,
        reference: i.reference.clone().unwrap_or_else(|| i.id.clone()),
    })
}

/// Resolve an installed name, or fetch a reference.
pub fn resolve(target: &str, name: Option<&str>) -> Result<Target> {
    let db = Db::load()?;
    if let Some(i) = db.find(target) {
        return load_installed(i);
    }
    let r = PkgRef::parse(target)?;
    let f = fetch::fetch(&r)?;
    if !f.validation.is_valid() {
        bail!(
            "{} has an invalid manifest:\n  {}",
            f.id,
            f.validation.errors.join("\n  ")
        );
    }
    Ok(Target::from_fetched(f, name))
}

fn marker(pkg_dir: &Path) -> PathBuf {
    pkg_dir.join(".gitport-installed")
}

/// Run the manifest's install steps inside the sandbox (writable package dir, install-only network).
pub fn install(t: &Target, backend: Option<&str>, verbose: bool) -> Result<()> {
    let sha = manifest::sha256_hex(&t.manifest_text);
    if std::fs::read_to_string(marker(&t.pkg_dir)).ok().as_deref() == Some(sha.as_str()) {
        return Ok(());
    }
    let steps = t.manifest.install_steps(&t.pkg_dir);
    let local = t.commit == "local";
    let root = sandbox::repo_root(&t.pkg_dir);
    if !local {
        store::make_writable(&root);
    }
    let b = sandbox::select(backend.or(t.backend.as_deref()), t.manifest.runtime())?;
    for step in &steps {
        eprintln!(
            "{} {}",
            crate::ui::dim(&format!("gitport: [{} install]", b.name())),
            step.join(" ")
        );
        let spec = sandbox::build_spec(SpecInput {
            name: &t.name,
            manifest: &t.manifest,
            pkg_dir: &t.pkg_dir,
            workspace: &t.pkg_dir,
            grants: &Grants::default(),
            argv: step.clone(),
            install_phase: true,
            interactive: false,
            env_values: Default::default(),
        })?;
        let code = sandbox::run(b.as_ref(), &spec, verbose)?;
        if code != 0 {
            bail!("install step `{}` failed (exit {code})", step.join(" "));
        }
    }
    if !local {
        let _ = std::fs::write(marker(&t.pkg_dir), &sha);
        store::make_readonly(&root);
    }
    Ok(())
}

/// Record an approved install: pin manifest text + sha so later runs detect tampering.
pub fn record(t: &Target, backend: Option<&str>, clients: Vec<String>) -> Result<Installed> {
    let dir = store::pkg_meta_dir(&t.name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("manifest.toml"), &t.manifest_text)?;
    let i = Installed {
        name: t.name.clone(),
        id: t.id.clone(),
        commit: t.commit.clone(),
        pkg_dir: t.pkg_dir.clone(),
        manifest_sha256: manifest::sha256_hex(&t.manifest_text),
        source: t.source.clone(),
        installed_at: store::now(),
        backend: backend.map(String::from),
        reference: Some(t.reference.clone()),
        grants: t.grants.clone(),
        clients,
    };
    let mut db = Db::load()?;
    db.upsert(i.clone());
    db.save()?;
    Ok(i)
}

/// Pick the workspace: explicit > $GITPORT_WORKSPACE > cwd. Refuses `/` and `$HOME` (agents
/// often launch servers with cwd=/), substituting an empty private dir.
pub fn workspace_for(name: &str, explicit: Option<&Path>) -> Result<PathBuf> {
    let ws = match explicit {
        Some(p) => p.to_path_buf(),
        None => std::env::var("GITPORT_WORKSPACE")
            .map(PathBuf::from)
            .or_else(|_| std::env::current_dir())?,
    };
    let ws = ws
        .canonicalize()
        .with_context(|| format!("workspace {} does not exist", ws.display()))?;
    let home = dirs::home_dir().and_then(|h| h.canonicalize().ok());
    if ws == Path::new("/") || Some(&ws) == home.as_ref() {
        let alt = store::state_dir(name).join("workspace");
        std::fs::create_dir_all(&alt)?;
        crate::ui::warn(&format!(
            "workspace would be {} — using an empty private workspace instead ({}). Pass --workspace <dir> to mount a project.",
            ws.display(),
            alt.display()
        ));
        return Ok(alt);
    }
    Ok(ws)
}

pub struct RunOpts<'a> {
    pub workspace: Option<&'a Path>,
    pub backend: Option<&'a str>,
    pub args: Vec<String>,
    pub argv_override: Option<Vec<String>>,
    pub interactive: bool,
    pub verbose: bool,
    pub capture: bool,
}

pub struct RunResult {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn build_run_spec(
    t: &Target,
    o: &RunOpts,
) -> Result<(Box<dyn sandbox::Backend>, sandbox::Spec)> {
    let ws = workspace_for(&t.name, o.workspace)?;
    let mut env_names = t.manifest.ports.env.clone();
    env_names.extend(t.grants.env.iter().cloned());
    let (env_values, missing) = crate::secrets::resolve(&env_names);
    let required_missing: Vec<&String> = missing
        .iter()
        .filter(|n| {
            t.manifest
                .secrets
                .get(*n)
                .map(|s| s.required)
                .unwrap_or(false)
        })
        .collect();
    if !required_missing.is_empty() {
        let hints: Vec<String> = required_missing
            .iter()
            .map(|n| format!("gitport secret set {n}"))
            .collect();
        bail!(
            "{} needs secrets that are not set: run `{}`",
            t.name,
            hints.join("` and `")
        );
    }
    let mut argv = o
        .argv_override
        .clone()
        .unwrap_or_else(|| t.manifest.run.command.clone());
    argv.extend(o.args.iter().cloned());
    let b = sandbox::select(o.backend.or(t.backend.as_deref()), t.manifest.runtime())?;
    let spec = sandbox::build_spec(SpecInput {
        name: &t.name,
        manifest: &t.manifest,
        pkg_dir: &t.pkg_dir,
        workspace: &ws,
        grants: &t.grants,
        argv,
        install_phase: false,
        interactive: o.interactive,
        env_values,
    })?;
    Ok((b, spec))
}

pub fn run(t: &Target, o: RunOpts) -> Result<RunResult> {
    let (b, spec) = build_run_spec(t, &o)?;
    if !o.capture {
        let code = sandbox::run(b.as_ref(), &spec, o.verbose)?;
        return Ok(RunResult {
            code,
            stdout: String::new(),
            stderr: String::new(),
        });
    }
    let net = sandbox::prepare_net(b.as_ref(), &spec, o.verbose)?;
    let mut cmd = b.command(&spec, &net)?;
    cmd.stdin(std::process::Stdio::null());
    let out = cmd.output()?;
    let cap = |v: &[u8]| {
        let s = String::from_utf8_lossy(v);
        if s.len() > 64 * 1024 {
            {
                let mut end = 64 * 1024;
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}…[truncated]", &s[..end])
            }
        } else {
            s.to_string()
        }
    };
    Ok(RunResult {
        code: out.status.code().unwrap_or(1),
        stdout: cap(&out.stdout),
        stderr: cap(&out.stderr),
    })
}

pub fn grade_rank(g: &str) -> u8 {
    match g {
        "A" => 0,
        "B" => 1,
        "C" => 2,
        "D" => 3,
        _ => 4,
    }
}

pub fn resolve_fetched(f: Fetched, name: Option<&str>) -> Target {
    Target::from_fetched(f, name)
}

/// One changed field between two manifests.
#[derive(Debug, PartialEq)]
pub struct DiffRow {
    pub field: &'static str,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// What changed in the permission surface between an installed manifest and a candidate update.
pub fn port_diff(old: &Manifest, new: &Manifest) -> Vec<DiffRow> {
    let list = |field: &'static str, a: &[String], b: &[String]| DiffRow {
        field,
        added: b.iter().filter(|x| !a.contains(x)).cloned().collect(),
        removed: a.iter().filter(|x| !b.contains(x)).cloned().collect(),
    };
    let scalar = |field: &'static str, a: String, b: String| DiffRow {
        field,
        added: if a != b { vec![b.clone()] } else { vec![] },
        removed: if a != b { vec![a] } else { vec![] },
    };
    let (o, n) = (&old.ports, &new.ports);
    vec![
        list("network", &o.net, &n.net),
        list("read", &o.read, &n.read),
        list("write", &o.write, &n.write),
        list("secrets/env", &o.env, &n.env),
        list("runs", &o.exec, &n.exec),
        list("install network", &old.install_net(), &new.install_net()),
        scalar("runtime", old.runtime().into(), new.runtime().into()),
        scalar(
            "command",
            old.run.command.join(" "),
            new.run.command.join(" "),
        ),
    ]
    .into_iter()
    .filter(|r| !r.added.is_empty() || !r.removed.is_empty())
    .collect()
}

/// True if the update asks for anything the user hasn't approved before.
pub fn widens(diff: &[DiffRow]) -> bool {
    diff.iter()
        .any(|r| !matches!(r.field, "runtime" | "command") && !r.added.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(net: &[&str], write: &[&str]) -> Manifest {
        let mut m = Manifest {
            schema: Some(1),
            ..Default::default()
        };
        m.run.runtime = Some("node".into());
        m.run.command = vec!["node".into(), "x.js".into()];
        m.ports.net = net.iter().map(|s| s.to_string()).collect();
        m.ports.write = write.iter().map(|s| s.to_string()).collect();
        m
    }

    #[test]
    fn diff_detects_widening_only_on_additions() {
        let old = m(&["api.github.com"], &["$WORKSPACE"]);
        let same = port_diff(&old, &old);
        assert!(same.is_empty());
        let narrower = port_diff(&old, &m(&["api.github.com"], &[]));
        assert_eq!(narrower[0].removed, vec!["$WORKSPACE"]);
        assert!(!widens(&narrower));
        let wider = port_diff(
            &old,
            &m(&["api.github.com", "evil.example"], &["$WORKSPACE"]),
        );
        assert_eq!(
            wider[0],
            DiffRow {
                field: "network",
                added: vec!["evil.example".into()],
                removed: vec![]
            }
        );
        assert!(widens(&wider));
    }
}
