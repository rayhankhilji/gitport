//! `gitport mcp`: gitport as an MCP server (stdio, JSON-RPC 2.0, one message per line).
//! Lets any agent discover, inspect, install and run sandboxed tools with a single tool call.
//!
//! Safety: an agent can never widen a package's ports through this interface, and installs/runs
//! of uninstalled packages are refused above `agent_max_grade` (config.toml; default "B") or when
//! the manifest was inferred. Humans approve anything riskier with `gitport add`.

use crate::ops;
use anyhow::Result;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    json!([
        {
            "name": "gitport_search",
            "description": "Search the gitport.works registry for sandboxed agent tools (MCP servers, CLIs, workflows).",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string" },
                "kind": { "type": "string", "enum": ["mcp-server", "cli", "workflow", "skill"] }
            }, "required": ["query"] }
        },
        {
            "name": "gitport_info",
            "description": "Inspect a package without installing: manifest, permission ports, risk grade. ref: gh:owner/repo, owner/repo, @ns/name, or an installed name.",
            "inputSchema": { "type": "object", "properties": { "ref": { "type": "string" } }, "required": ["ref"] }
        },
        {
            "name": "gitport_list",
            "description": "List installed gitport packages.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "gitport_add",
            "description": "Install a package into its sandbox (only if its risk grade is within the user's policy). Optionally wire it into agent clients (e.g. [\"claude-code\"]).",
            "inputSchema": { "type": "object", "properties": {
                "ref": { "type": "string" },
                "clients": { "type": "array", "items": { "type": "string" } }
            }, "required": ["ref"] }
        },
        {
            "name": "gitport_run",
            "description": "Run a CLI package once inside its sandbox and return stdout/stderr. workspace = directory the tool may access per its ports.",
            "inputSchema": { "type": "object", "properties": {
                "ref": { "type": "string" },
                "args": { "type": "array", "items": { "type": "string" } },
                "workspace": { "type": "string" }
            }, "required": ["ref"] }
        }
    ])
}

fn max_grade() -> String {
    crate::store::Config::load()
        .agent_max_grade
        .unwrap_or_else(|| "B".into())
        .to_ascii_uppercase()
}

fn policy_check(t: &ops::Target) -> Result<(), String> {
    if t.installed {
        return Ok(());
    }
    let r = t.risk();
    if t.source == "inferred" {
        return Err(format!(
            "{} has no gitport.toml or overlay; a human must approve it: `gitport add {}`",
            t.id, t.id
        ));
    }
    if ops::grade_rank(&r.grade) > ops::grade_rank(&max_grade()) {
        return Err(format!(
            "{} is grade {} (reasons: {}); policy allows agents up to grade {}. A human can approve it with `gitport add {}`",
            t.id,
            r.grade,
            r.reasons.join(", "),
            max_grade(),
            t.id
        ));
    }
    Ok(())
}

fn call(name: &str, a: &Value) -> Result<String, String> {
    let s = |k: &str| a[k].as_str().map(String::from);
    let e = |x: anyhow::Error| format!("{x:#}");
    match name {
        "gitport_search" => {
            let q = s("query").ok_or("query is required")?;
            let r = crate::registry::search(&q, s("kind").as_deref(), 10).map_err(e)?;
            Ok(serde_json::to_string_pretty(&r).unwrap_or_default())
        }
        "gitport_info" => {
            let t = ops::resolve(&s("ref").ok_or("ref is required")?, None).map_err(e)?;
            Ok(serde_json::to_string_pretty(&json!({
                "name": t.name, "id": t.id, "commit": t.commit, "source": t.source, "installed": t.installed,
                "ports": t.manifest.ports, "kind": t.manifest.kind(), "description": t.manifest.package.description,
                "risk": t.risk(), "agent_policy_max_grade": max_grade(),
            }))
            .unwrap_or_default())
        }
        "gitport_list" => {
            let db = crate::store::Db::load().map_err(e)?;
            Ok(serde_json::to_string_pretty(
                &db.packages
                    .iter()
                    .map(|p| json!({"name": p.name, "id": p.id}))
                    .collect::<Vec<_>>(),
            )
            .unwrap_or_default())
        }
        "gitport_add" => {
            let r = s("ref").ok_or("ref is required")?;
            let t = ops::resolve(&r, None).map_err(e)?;
            policy_check(&t)?;
            if t.installed {
                return Ok(format!("{} is already installed", t.name));
            }
            ops::install(&t, None, false).map_err(e)?;
            let mut wired = vec![];
            let root = std::env::current_dir().map_err(|x| x.to_string())?;
            for c in a["clients"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
            {
                let def = crate::clients::find(c).map_err(e)?;
                let p = crate::clients::wire(
                    &def,
                    crate::clients::Scope::User,
                    &root,
                    &t.name,
                    &["run".into(), t.name.clone()],
                    false,
                )
                .map_err(e)?;
                wired.push(format!("{}:user:{}", def.id, p.display()));
            }
            ops::record(&t, None, wired.clone()).map_err(e)?;
            let (_, missing) = crate::secrets::resolve(&t.manifest.ports.env);
            let mut msg = format!(
                "installed {} (grade {}); wired into: {}",
                t.name,
                t.risk().grade,
                if wired.is_empty() {
                    "none".into()
                } else {
                    wired.join(", ")
                }
            );
            if !missing.is_empty() {
                msg.push_str(&format!(
                    ". The user must set secrets: {}",
                    missing
                        .iter()
                        .map(|m| format!("`gitport secret set {m}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            Ok(msg)
        }
        "gitport_run" => {
            let t = ops::resolve(&s("ref").ok_or("ref is required")?, None).map_err(e)?;
            policy_check(&t)?;
            if t.manifest.kind() == "mcp-server" {
                return Err(format!("{} is an MCP server; install it with gitport_add and wire it into a client instead", t.name));
            }
            ops::install(&t, None, false).map_err(e)?;
            let args: Vec<String> = a["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            let ws = s("workspace").map(std::path::PathBuf::from);
            let r = ops::run(
                &t,
                ops::RunOpts {
                    workspace: ws.as_deref(),
                    backend: None,
                    args,
                    argv_override: None,
                    interactive: false,
                    verbose: false,
                    capture: true,
                },
            )
            .map_err(e)?;
            Ok(format!(
                "exit code: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                r.code, r.stdout, r.stderr
            ))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

pub fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "gitport", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Use gitport_search to find tools, gitport_info to inspect their permissions, gitport_add to install, gitport_run to run CLI tools in a sandbox."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = msg["params"]["arguments"].clone();
            Ok(match call(name, &args) {
                Ok(text) => {
                    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
                }
                Err(err) => {
                    json!({ "content": [{ "type": "text", "text": err }], "isError": true })
                }
            })
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err(json!({ "code": -32601, "message": format!("method not found: {method}") })),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    })
}

pub fn serve() -> Result<i32> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg),
            Err(e) => Some(
                json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }),
            ),
        };
        if let Some(r) = resp {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_basics() {
        let r = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        let r = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 5);
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let r = handle(&json!({"jsonrpc":"2.0","id":3,"method":"nope"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }
}
