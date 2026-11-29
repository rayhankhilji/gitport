//! Client for the gitport.works metadata index (SPEC §7). The registry is optional:
//! everything except `@ns/name` resolution and search works offline from Git directly.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::time::Duration;

pub fn base() -> String {
    std::env::var("GITPORT_REGISTRY")
        .ok()
        .or_else(|| crate::store::Config::load().registry)
        .unwrap_or_else(|| "https://gitport.works".into())
        .trim_end_matches('/')
        .to_string()
}

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("gitport/", env!("CARGO_PKG_VERSION")))
        .build()
}

#[derive(Debug, Deserialize)]
pub struct Resolved {
    pub host: String,
    pub owner: String,
    pub repo: String,
    #[serde(default)]
    pub subdir: String,
    pub commit: Option<String>,
}

pub fn resolve(ns: &str, name: &str) -> Result<Resolved> {
    let url = format!("{}/api/v1/resolve/@{ns}/{name}", base());
    match agent().get(&url).call() {
        Ok(r) => r.into_json().context("decoding registry response"),
        Err(ureq::Error::Status(404, _)) => bail!(
            "@{ns}/{name} is not in the registry ({}). Try gh:{ns}/<repo> directly.",
            base()
        ),
        Err(e) => bail!("registry unreachable ({url}): {e}"),
    }
}

/// Curated overlay manifest for a repo without gitport.toml. Falls back to the copy embedded
/// in this binary when the registry is unreachable.
pub fn overlay(host: &str, owner: &str, repo: &str, subdir: &str) -> Option<String> {
    if std::env::var("GITPORT_OFFLINE").is_err() {
        let mut url = format!("{}/api/v1/overlays/{host}/{owner}/{repo}", base());
        if !subdir.is_empty() {
            url.push_str(&format!("?subdir={subdir}"));
        }
        if let Ok(r) = agent().get(&url).timeout(Duration::from_secs(5)).call() {
            if let Ok(t) = r.into_string() {
                if !t.trim().is_empty() {
                    return Some(t);
                }
            }
        }
    }
    let key = if subdir.is_empty() {
        format!("{host}/{owner}/{repo}")
    } else {
        format!("{host}/{owner}/{repo}/{subdir}")
    };
    crate::embedded::OVERLAYS
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&key))
        .map(|(_, v)| v.to_string())
}

pub fn search(q: &str, kind: Option<&str>, limit: u32) -> Result<serde_json::Value> {
    let mut req = agent()
        .get(&format!("{}/api/v1/search", base()))
        .query("q", q)
        .query("limit", &limit.to_string());
    if let Some(k) = kind {
        req = req.query("kind", k);
    }
    match req.call() {
        Ok(r) => Ok(r.into_json()?),
        Err(e) => bail!("registry search failed: {e}"),
    }
}

pub fn reindex(repo: &str, subdir: &str) -> Result<serde_json::Value> {
    let url = format!("{}/api/v1/reindex", base());
    match agent()
        .post(&url)
        .send_json(serde_json::json!({ "repo": repo, "subdir": subdir }))
    {
        Ok(r) => Ok(r.into_json()?),
        Err(ureq::Error::Status(code, r)) => bail!(
            "registry refused ({code}): {}",
            r.into_string().unwrap_or_default()
        ),
        Err(e) => bail!("registry unreachable: {e}"),
    }
}
