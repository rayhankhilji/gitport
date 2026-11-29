//! Resolve a package reference to a pinned checkout plus the manifest that governs it.

use crate::manifest::{self, Manifest, Validation, MANIFEST_FILE};
use crate::refs::PkgRef;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct Fetched {
    pub pkg_ref: PkgRef,
    pub id: String,
    pub commit: String,
    /// Directory containing the package (repo root or subdir).
    pub pkg_dir: PathBuf,
    pub manifest: Manifest,
    pub manifest_text: String,
    pub validation: Validation,
    /// manifest | overlay | inferred
    pub source: String,
}

fn git(args: &[&str], cwd: Option<&Path>) -> Result<String> {
    let mut c = Command::new("git");
    c.args(args).env("GIT_TERMINAL_PROMPT", "0");
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let out = c.output().context("running git (is git installed?)")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Resolve a branch/tag (or HEAD) to a commit SHA without cloning.
pub fn resolve_commit(url: &str, rev: Option<&str>) -> Result<String> {
    if let Some(r) = rev {
        if is_sha(r) {
            return Ok(r.to_ascii_lowercase());
        }
    }
    let want = rev.unwrap_or("HEAD");
    let out = git(
        &["ls-remote", url, want, &format!("refs/tags/{want}^{{}}")],
        None,
    )?;
    // prefer peeled tag, then exact match
    let mut best = None;
    for line in out.lines() {
        let mut it = line.split_whitespace();
        let (Some(sha), Some(name)) = (it.next(), it.next()) else {
            continue;
        };
        if name.ends_with("^{}") {
            return Ok(sha.into());
        }
        best.get_or_insert(sha.to_string());
    }
    best.with_context(|| format!("{url}: no branch or tag named {want:?}"))
}

/// Shallow-fetch exactly one commit into the store (idempotent).
fn checkout(host: &str, owner: &str, repo: &str, url: &str, commit: &str) -> Result<PathBuf> {
    let dest = crate::store::store_dir()
        .join(host)
        .join(owner)
        .join(repo)
        .join(commit);
    if dest.join(".gitport-complete").exists() {
        return Ok(dest);
    }
    let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    git(&["init", "-q"], Some(&tmp))?;
    git(&["fetch", "-q", "--depth", "1", url, commit], Some(&tmp))
        .with_context(|| format!("fetching {url}@{commit}"))?;
    git(
        &[
            "-c",
            "advice.detachedHead=false",
            "checkout",
            "-q",
            "FETCH_HEAD",
        ],
        Some(&tmp),
    )?;
    std::fs::remove_dir_all(tmp.join(".git"))?;
    std::fs::write(tmp.join(".gitport-complete"), commit)?;
    if dest.exists() {
        crate::store::make_writable(&dest);
        std::fs::remove_dir_all(&dest)?;
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

/// Pick the governing manifest: in-repo gitport.toml > curated overlay > inference.
fn load_manifest(
    pkg_dir: &Path,
    overlay: Option<String>,
    fallback_name: &str,
) -> Result<(Manifest, String, Validation, String)> {
    let path = pkg_dir.join(MANIFEST_FILE);
    if path.exists() {
        let text = std::fs::read_to_string(&path)?;
        let (m, v) =
            manifest::parse(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        return Ok((m, text, v, "manifest".into()));
    }
    if let Some(text) = overlay {
        let (m, v) = manifest::parse(&text).map_err(|e| anyhow::anyhow!("overlay: {e}"))?;
        return Ok((m, text, v, "overlay".into()));
    }
    let m = crate::infer::infer(pkg_dir, fallback_name)?;
    let text = m.to_toml();
    let v = manifest::validate(&m);
    Ok((m, text, v, "inferred".into()))
}

pub fn fetch(r: &PkgRef) -> Result<Fetched> {
    match r {
        PkgRef::Registry { ns, name, version } => {
            let res = crate::registry::resolve(ns, name)?;
            let rev = version.clone().or(res.commit);
            let git_ref = PkgRef::Git {
                host: res.host,
                owner: res.owner,
                repo: res.repo,
                subdir: res.subdir,
                rev,
            };
            let mut f = fetch(&git_ref)?;
            f.pkg_ref = r.clone();
            Ok(f)
        }
        PkgRef::Git {
            host,
            owner,
            repo,
            subdir,
            rev,
        } => {
            let url = r.clone_url().unwrap();
            let commit = resolve_commit(&url, rev.as_deref())?;
            let root = checkout(host, owner, repo, &url, &commit)?;
            let pkg_dir = if subdir.is_empty() {
                root.clone()
            } else {
                root.join(subdir)
            };
            if !pkg_dir.is_dir() {
                bail!("{} has no directory {subdir:?} at {commit}", r.id());
            }
            let overlay = if pkg_dir.join(MANIFEST_FILE).exists() {
                None
            } else {
                crate::registry::overlay(host, owner, repo, subdir)
            };
            let fallback = if subdir.is_empty() {
                repo.clone()
            } else {
                subdir.rsplit('/').next().unwrap_or(repo).to_string()
            };
            let (manifest, manifest_text, validation, source) =
                load_manifest(&pkg_dir, overlay, &fallback)?;
            Ok(Fetched {
                pkg_ref: r.clone(),
                id: r.id(),
                commit,
                pkg_dir,
                manifest,
                manifest_text,
                validation,
                source,
            })
        }
        PkgRef::Local(p) => {
            let pkg_dir = p
                .canonicalize()
                .with_context(|| format!("{} does not exist", p.display()))?;
            let fallback = pkg_dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "local".into());
            let (manifest, manifest_text, validation, source) =
                load_manifest(&pkg_dir, None, &fallback)?;
            Ok(Fetched {
                pkg_ref: r.clone(),
                id: pkg_dir.display().to_string(),
                commit: "local".into(),
                pkg_dir,
                manifest,
                manifest_text,
                validation,
                source,
            })
        }
    }
}
