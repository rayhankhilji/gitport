//! Remote sandboxes: run a package on a rented cloud machine instead of locally.
//!
//! The user brings their own provider key (stored as a gitport secret), so gitport.works still
//! runs no compute. v1 supports one-shot runs (`gitport run --remote <provider> pkg -- args`):
//! create box → upload package → install → run → print output → destroy.
//!
//! Adapters are written against each provider's public API docs and are marked experimental
//! until verified in CI with real keys. Long-lived stdio MCP sessions over remote boxes are on
//! the roadmap (via SSH).

use anyhow::{bail, Context, Result};
use std::time::{Duration, Instant};

pub struct ExecOut {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub trait Remote {
    fn name(&self) -> &'static str;
    fn create(&self) -> Result<String>;
    fn exec(&self, id: &str, cmd: &str) -> Result<ExecOut>;
    fn destroy(&self, id: &str) -> Result<()>;
}

pub struct ProviderInfo {
    pub id: &'static str,
    pub status: &'static str,
    pub key: &'static str,
    pub docs: &'static str,
}

pub const PROVIDERS: &[ProviderInfo] = &[
    ProviderInfo {
        id: "boat",
        status: "experimental",
        key: "BOAT_API_KEY",
        docs: "https://docs.boat.dev/api/v1",
    },
    ProviderInfo {
        id: "agent37",
        status: "experimental",
        key: "AGENT37_API_KEY",
        docs: "https://www.agent37.com/docs",
    },
    ProviderInfo {
        id: "e2b",
        status: "planned",
        key: "E2B_API_KEY",
        docs: "https://e2b.dev/docs",
    },
    ProviderInfo {
        id: "daytona",
        status: "planned",
        key: "DAYTONA_API_KEY",
        docs: "https://www.daytona.io/docs",
    },
    ProviderInfo {
        id: "cloudflare",
        status: "planned",
        key: "CLOUDFLARE_API_TOKEN",
        docs: "https://developers.cloudflare.com/sandbox/",
    },
];

pub fn provider(id: &str) -> Result<Box<dyn Remote>> {
    let info = PROVIDERS.iter().find(|p| p.id == id).with_context(|| {
        format!(
            "unknown remote {id:?}; known: {}",
            PROVIDERS
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    if info.status == "planned" {
        bail!("remote provider {id:?} is planned but not implemented yet (see docs/ROADMAP.md). Contributions welcome: src/remote.rs");
    }
    let key = crate::secrets::resolve(&[info.key.to_string()])
        .0
        .remove(info.key)
        .with_context(|| {
            format!(
                "no API key for {id}: run `gitport secret set {}` (get one at {})",
                info.key, info.docs
            )
        })?;
    Ok(match id {
        "boat" => Box::new(Boat { key }),
        "agent37" => Box::new(Agent37 { key }),
        _ => unreachable!(),
    })
}

fn http() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout(Duration::from_secs(660))
        .build()
}

fn err(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(c, r) => {
            anyhow::anyhow!("HTTP {c}: {}", r.into_string().unwrap_or_default())
        }
        e => anyhow::anyhow!("{e}"),
    }
}

fn pick_id(v: &serde_json::Value) -> Option<String> {
    for k in ["id", "sandboxId", "sandbox_id", "instanceId"] {
        if let Some(s) = v[k].as_str() {
            return Some(s.to_string());
        }
        if let Some(s) = v["sandbox"][k].as_str().or(v["data"][k].as_str()) {
            return Some(s.to_string());
        }
    }
    None
}

pub struct Boat {
    key: String,
}
const BOAT: &str = "https://boat.dev/api/v1";

impl Remote for Boat {
    fn name(&self) -> &'static str {
        "boat"
    }
    fn create(&self) -> Result<String> {
        let v: serde_json::Value = http()
            .post(&format!("{BOAT}/sandboxes"))
            .set("Authorization", &format!("Bearer {}", self.key))
            .send_json(serde_json::json!({ "ttlSeconds": 3600 }))
            .map_err(err)?
            .into_json()?;
        pick_id(&v).with_context(|| format!("boat: no sandbox id in response: {v}"))
    }
    fn exec(&self, id: &str, cmd: &str) -> Result<ExecOut> {
        let v: serde_json::Value = http()
            .post(&format!("{BOAT}/sandboxes/{id}/commands"))
            .set("Authorization", &format!("Bearer {}", self.key))
            .send_json(serde_json::json!({ "command": cmd, "timeoutSeconds": 600 }))
            .map_err(err)?
            .into_json()?;
        Ok(ExecOut {
            code: v["exitCode"].as_i64().unwrap_or(-1) as i32,
            stdout: v["stdout"].as_str().unwrap_or("").into(),
            stderr: v["stderr"].as_str().unwrap_or("").into(),
        })
    }
    fn destroy(&self, id: &str) -> Result<()> {
        http()
            .delete(&format!("{BOAT}/sandboxes/{id}"))
            .set("Authorization", &format!("Bearer {}", self.key))
            .set("X-Ascii-Confirm-Delete", id)
            .call()
            .map_err(err)?;
        Ok(())
    }
}

pub struct Agent37 {
    key: String,
}

impl Remote for Agent37 {
    fn name(&self) -> &'static str {
        "agent37"
    }
    fn create(&self) -> Result<String> {
        let v: serde_json::Value = http()
            .post("https://api.agent37.com/v1/instances")
            .set("Authorization", &format!("Bearer {}", self.key))
            .send_json(serde_json::json!({ "template": "agent37-base" }))
            .map_err(err)?
            .into_json()?;
        pick_id(&v).with_context(|| format!("agent37: no instance id in response: {v}"))
    }
    fn exec(&self, id: &str, cmd: &str) -> Result<ExecOut> {
        let v: serde_json::Value = http()
            .post(&format!(
                "https://sandbox.agent37.app/v1/instances/{id}/exec"
            ))
            .set("X-Agent37-Key", &self.key)
            .send_json(serde_json::json!({ "command": cmd }))
            .map_err(err)?
            .into_json()?;
        Ok(ExecOut {
            code: v["exit_code"].as_i64().unwrap_or(-1) as i32,
            stdout: v["stdout"].as_str().unwrap_or("").into(),
            stderr: v["stderr"].as_str().unwrap_or("").into(),
        })
    }
    fn destroy(&self, id: &str) -> Result<()> {
        http()
            .delete(&format!("https://api.agent37.com/v1/instances/{id}"))
            .set("Authorization", &format!("Bearer {}", self.key))
            .call()
            .map_err(err)?;
        Ok(())
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn sh(argv: &[String]) -> String {
    argv.iter()
        .map(|a| crate::sandbox::shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct RemoteRun<'a> {
    pub pkg_dir: &'a std::path::Path,
    pub install: Vec<Vec<String>>,
    pub command: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    pub keep: bool,
}

pub fn run(r: &dyn Remote, job: RemoteRun) -> Result<i32> {
    let tar = std::process::Command::new("tar")
        .args([
            "czf",
            "-",
            "--exclude=node_modules",
            "--exclude=.venv",
            "--exclude=target",
            "--exclude=.gitport",
            "-C",
        ])
        .arg(job.pkg_dir)
        .arg(".")
        .output()
        .context("running tar")?;
    if !tar.status.success() {
        bail!("tar failed: {}", String::from_utf8_lossy(&tar.stderr));
    }
    eprintln!("gitport: creating {} sandbox…", r.name());
    let id = r.create()?;
    let result = (|| -> Result<i32> {
        let start = Instant::now();
        loop {
            match r.exec(&id, "true") {
                Ok(o) if o.code == 0 => break,
                _ if start.elapsed() > Duration::from_secs(180) => {
                    bail!("{} sandbox {id} never became ready", r.name())
                }
                _ => std::thread::sleep(Duration::from_secs(3)),
            }
        }
        eprintln!(
            "gitport: uploading package ({} KB)…",
            tar.stdout.len() / 1024
        );
        let b64 = base64(&tar.stdout);
        r.exec(&id, "rm -f /tmp/gitport.b64 && mkdir -p /work")?;
        for chunk in b64.as_bytes().chunks(600 * 1024) {
            let o = r.exec(
                &id,
                &format!(
                    "printf '%s' '{}' >> /tmp/gitport.b64",
                    std::str::from_utf8(chunk)?
                ),
            )?;
            if o.code != 0 {
                bail!("upload failed: {}", o.stderr);
            }
        }
        let o = r.exec(&id, "base64 -d /tmp/gitport.b64 | tar xzf - -C /work")?;
        if o.code != 0 {
            bail!("unpack failed: {}", o.stderr);
        }
        let exports: String = job
            .env
            .iter()
            .map(|(k, v)| format!("export {k}={}; ", crate::sandbox::shell_quote(v)))
            .collect();
        for step in &job.install {
            eprintln!("gitport: [remote] {}", sh(step));
            let o = r.exec(&id, &format!("cd /work && {exports}{}", sh(step)))?;
            if o.code != 0 {
                eprint!("{}{}", o.stdout, o.stderr);
                bail!("install step failed with exit code {}", o.code);
            }
        }
        let o = r.exec(&id, &format!("cd /work && {exports}{}", sh(&job.command)))?;
        print!("{}", o.stdout);
        eprint!("{}", o.stderr);
        Ok(o.code)
    })();
    if job.keep {
        eprintln!(
            "gitport: keeping {} sandbox {id} (destroy it in the provider's dashboard)",
            r.name()
        );
    } else if let Err(e) = r.destroy(&id) {
        eprintln!(
            "gitport: warning: failed to destroy {} sandbox {id}: {e}",
            r.name()
        );
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn b64() {
        assert_eq!(super::base64(b"hello"), "aGVsbG8=");
        assert_eq!(super::base64(b"hi!"), "aGkh");
        assert_eq!(super::base64(b"a"), "YQ==");
    }
}
