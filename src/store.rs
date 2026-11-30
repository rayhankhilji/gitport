//! On-disk layout under `~/.gitport` (override with `GITPORT_HOME`) and the install database.
//!
//! ```text
//! ~/.gitport/
//!   store/<host>/<owner>/<repo>/<commit>/   pinned checkouts (read-only at run time)
//!   pkgs/<name>/manifest.toml               the exact manifest an install was approved with
//!   state/<name>/home                       private writable $HOME for the tool
//!   installed.toml                          install database (lockfile)
//!   config.toml                             user config (default backend, remotes, policy)
//!   clients/*.toml                          user-defined agent clients
//! ```

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub fn home() -> PathBuf {
    if let Ok(h) = std::env::var("GITPORT_HOME") {
        return PathBuf::from(h);
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".gitport")
}

pub fn store_dir() -> PathBuf {
    home().join("store")
}
pub fn pkg_meta_dir(name: &str) -> PathBuf {
    home().join("pkgs").join(name)
}
pub fn state_dir(name: &str) -> PathBuf {
    home().join("state").join(name)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Grants {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub write: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
}

impl Grants {
    pub fn is_empty(&self) -> bool {
        self.net.is_empty() && self.read.is_empty() && self.write.is_empty() && self.env.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Installed {
    pub name: String,
    pub id: String,
    pub commit: String,
    pub pkg_dir: PathBuf,
    pub manifest_sha256: String,
    /// manifest | overlay | inferred
    pub source: String,
    pub installed_at: u64,
    #[serde(default)]
    pub backend: Option<String>,
    /// What the user asked for (e.g. `gh:o/r@v1.2`, `@ns/name`); `update` re-resolves it.
    #[serde(default)]
    pub reference: Option<String>,
    /// Extra ports the user granted on top of the manifest.
    #[serde(default, skip_serializing_if = "Grants::is_empty")]
    pub grants: Grants,
    /// Agent clients this package was wired into, as `client-id:scope[:path]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clients: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Db {
    #[serde(default, rename = "package")]
    pub packages: Vec<Installed>,
}

impl Db {
    fn path() -> PathBuf {
        home().join("installed.toml")
    }
    pub fn load() -> Result<Db> {
        match std::fs::read_to_string(Self::path()) {
            Ok(t) => toml::from_str(&t).context("parsing ~/.gitport/installed.toml"),
            Err(_) => Ok(Db::default()),
        }
    }
    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(home())?;
        let tmp = Self::path().with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        std::fs::rename(tmp, Self::path())?;
        Ok(())
    }
    pub fn get(&self, name: &str) -> Option<&Installed> {
        self.packages.iter().find(|p| p.name == name)
    }
    pub fn find(&self, name_or_id: &str) -> Option<&Installed> {
        self.get(name_or_id)
            .or_else(|| self.packages.iter().find(|p| p.id == name_or_id))
    }
    pub fn upsert(&mut self, i: Installed) {
        self.packages.retain(|p| p.name != i.name);
        self.packages.push(i);
        self.packages.sort_by(|a, b| a.name.cmp(&b.name));
    }
    pub fn remove(&mut self, name: &str) -> Option<Installed> {
        let pos = self.packages.iter().position(|p| p.name == name)?;
        Some(self.packages.remove(pos))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    /// Default sandbox backend: auto | bwrap | seatbelt | docker | wasm | none
    pub backend: Option<String>,
    /// Highest risk grade an agent may install through `gitport mcp` without a human (A–F).
    pub agent_max_grade: Option<String>,
    pub registry: Option<String>,
}

impl Config {
    pub fn load() -> Config {
        std::fs::read_to_string(home().join("config.toml"))
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Make a tree read-only (best effort) so run-time writes into a pinned checkout fail loudly.
pub fn make_readonly(dir: &std::path::Path) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("chmod")
            .args(["-R", "a-w"])
            .arg(dir)
            .status();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

pub fn make_writable(dir: &std::path::Path) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("chmod")
            .args(["-R", "u+w"])
            .arg(dir)
            .status();
    }
    #[cfg(not(unix))]
    let _ = dir;
}
