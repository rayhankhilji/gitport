//! Secrets live in the OS keychain (macOS Keychain, Windows Credential Manager, Linux kernel
//! keyring persistent store). On machines without one, gitport falls back to a 0600 file and
//! says so. Secrets are injected only into sandboxes whose manifest lists them in `ports.env`.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

const SERVICE: &str = "gitport";

fn file_path() -> PathBuf {
    crate::store::home().join("secrets.toml")
}

fn load_file() -> BTreeMap<String, String> {
    std::fs::read_to_string(file_path())
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_file(m: &BTreeMap<String, String>) -> Result<()> {
    std::fs::create_dir_all(crate::store::home())?;
    let p = file_path();
    std::fs::write(&p, toml::to_string(m)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn index_path() -> PathBuf {
    crate::store::home().join("secrets-index.toml")
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Index {
    #[serde(default)]
    names: Vec<String>,
}

fn update_index(name: &str, present: bool) {
    let mut idx: Index = std::fs::read_to_string(index_path())
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default();
    idx.names.retain(|n| n != name);
    if present {
        idx.names.push(name.into());
        idx.names.sort();
    }
    let _ = std::fs::create_dir_all(crate::store::home());
    let _ = std::fs::write(index_path(), toml::to_string(&idx).unwrap_or_default());
}

fn use_file() -> bool {
    std::env::var("GITPORT_SECRETS")
        .map(|v| v == "file")
        .unwrap_or(false)
}

pub fn set(name: &str, value: &str) -> Result<&'static str> {
    if !crate::manifest::valid_env_name(name) {
        anyhow::bail!("secret names must look like ENV_VARS (A-Z, 0-9, _)");
    }
    let stored = if !use_file()
        && keyring::Entry::new(SERVICE, name)
            .and_then(|e| e.set_password(value))
            .is_ok()
    {
        "OS keychain"
    } else {
        let mut m = load_file();
        m.insert(name.into(), value.into());
        save_file(&m).context("writing ~/.gitport/secrets.toml")?;
        "~/.gitport/secrets.toml (0600; no OS keychain available)"
    };
    update_index(name, true);
    Ok(stored)
}

pub fn get(name: &str) -> Option<String> {
    if !use_file() {
        if let Ok(v) = keyring::Entry::new(SERVICE, name).and_then(|e| e.get_password()) {
            return Some(v);
        }
    }
    load_file().get(name).cloned()
}

pub fn remove(name: &str) -> Result<()> {
    if let Ok(e) = keyring::Entry::new(SERVICE, name) {
        let _ = e.delete_credential();
    }
    let mut m = load_file();
    if m.remove(name).is_some() {
        save_file(&m)?;
    }
    update_index(name, false);
    Ok(())
}

pub fn list() -> Vec<String> {
    let idx: Index = std::fs::read_to_string(index_path())
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default();
    idx.names
}

/// Values for the allowed env names: the caller's environment wins, then stored secrets.
pub fn resolve(names: &[String]) -> (BTreeMap<String, String>, Vec<String>) {
    let mut found = BTreeMap::new();
    let mut missing = vec![];
    for n in names {
        match std::env::var(n)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| get(n))
        {
            Some(v) => {
                found.insert(n.clone(), v);
            }
            None => missing.push(n.clone()),
        }
    }
    (found, missing)
}
