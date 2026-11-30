//! Agent clients (Claude Code, Cursor, VS Code, …) are data files (`clients/*.toml`, embedded at
//! build time, plus `~/.gitport/clients/*.toml`). Wiring writes an MCP server entry that runs
//! `gitport run <name>`. Secrets never go into client configs.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct ClientDef {
    pub id: String,
    pub name: String,
    #[serde(default = "json")]
    pub format: String,
    pub servers_key: Vec<String>,
    #[serde(default)]
    pub entry_extra: toml::Table,
    #[serde(default)]
    pub paths: Paths,
    pub docs: Option<String>,
}

fn json() -> String {
    "json".into()
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Paths {
    pub user: Option<String>,
    pub user_macos: Option<String>,
    pub user_linux: Option<String>,
    pub user_windows: Option<String>,
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    User,
    Project,
}

impl ClientDef {
    pub fn config_path(&self, scope: Scope, project_root: &Path) -> Option<PathBuf> {
        match scope {
            Scope::Project => self.paths.project.as_ref().map(|p| project_root.join(p)),
            Scope::User => {
                let os = if cfg!(target_os = "macos") {
                    &self.paths.user_macos
                } else if cfg!(windows) {
                    &self.paths.user_windows
                } else {
                    &self.paths.user_linux
                };
                os.as_ref().or(self.paths.user.as_ref()).map(|p| expand(p))
            }
        }
    }

    /// Installed = its user config file, or the directory holding it, exists.
    pub fn detected(&self) -> bool {
        self.config_path(Scope::User, Path::new("."))
            .map(|p| {
                p.exists()
                    || p.parent()
                        .is_some_and(|d| d.exists() && d != dirs::home_dir().unwrap_or_default())
            })
            .unwrap_or(false)
    }
}

fn expand(p: &str) -> PathBuf {
    let home = dirs::home_dir().unwrap_or_default();
    let xdg = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".config"));
    let appdata = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join("AppData/Roaming"));
    let s = p
        .replace("$XDG_CONFIG_HOME", &xdg.display().to_string())
        .replace("$APPDATA", &appdata.display().to_string());
    if let Some(rest) = s.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(s)
    }
}

pub fn all() -> Vec<ClientDef> {
    let mut out: Vec<ClientDef> = vec![];
    for (key, text) in crate::embedded::CLIENTS {
        match toml::from_str::<ClientDef>(text) {
            Ok(c) => out.push(c),
            Err(e) => eprintln!("gitport: bad embedded client {key}: {e}"),
        }
    }
    if let Ok(rd) = std::fs::read_dir(crate::store::home().join("clients")) {
        for e in rd.flatten() {
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            match toml::from_str::<ClientDef>(&text) {
                Ok(c) => {
                    out.retain(|x| x.id != c.id);
                    out.push(c)
                }
                Err(err) => eprintln!("gitport: bad client file {}: {err}", e.path().display()),
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn find(id: &str) -> Result<ClientDef> {
    all().into_iter().find(|c| c.id == id).with_context(|| {
        format!(
            "unknown agent client {id:?}; known: {}",
            all()
                .iter()
                .map(|c| c.id.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

pub fn gitport_exe() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "gitport".into())
}

fn entry_json(c: &ClientDef, args: &[String]) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, v) in &c.entry_extra {
        m.insert(
            k.clone(),
            serde_json::to_value(v).unwrap_or(serde_json::Value::Null),
        );
    }
    m.insert("command".into(), gitport_exe().into());
    m.insert("args".into(), args.to_vec().into());
    serde_json::Value::Object(m)
}

fn is_ours(v: &serde_json::Value) -> bool {
    v["command"]
        .as_str()
        .is_some_and(|c| c.ends_with("gitport") || c.ends_with("gitport.exe"))
}

fn backup(path: &Path) {
    let b = path.with_extension(format!(
        "{}.gitport.bak",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    if path.exists() && !b.exists() {
        let _ = std::fs::copy(path, b);
    }
}

/// Add (or replace) server `name` in client `c`'s config. Returns the file written.
pub fn wire(
    c: &ClientDef,
    scope: Scope,
    project_root: &Path,
    name: &str,
    args: &[String],
    force: bool,
) -> Result<PathBuf> {
    let path = c
        .config_path(scope, project_root)
        .with_context(|| format!("{} has no {scope:?}-scope config", c.name))?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    backup(&path);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let new_text = match c.format.as_str() {
        // json and jsonc: surgical edit, so comments and formatting survive
        "json" | "jsonc" => {
            let root = crate::jsonc::to_value(&text)
                .with_context(|| format!("{} is not valid JSON/JSONC", path.display()))?;
            let mut cur = &root;
            for k in &c.servers_key {
                match cur.get(k) {
                    Some(v) if v.is_object() => cur = v,
                    Some(_) => bail!("{}: `{k}` is not an object", path.display()),
                    None => break,
                }
            }
            if let Some(existing) = cur.get(name) {
                if !is_ours(existing) && !force {
                    bail!("{} already has a server named {name:?} not managed by gitport (use --name or --force)", path.display());
                }
            }
            crate::jsonc::upsert(&text, &c.servers_key, name, &entry_json(c, args))?
        }
        "toml" => {
            let mut doc: toml_edit::DocumentMut = text
                .parse()
                .with_context(|| format!("{} is not valid TOML", path.display()))?;
            let mut table = doc.as_table_mut();
            for k in &c.servers_key {
                let item = table.entry(k).or_insert(toml_edit::table());
                if let Some(t) = item.as_table_mut() {
                    t.set_implicit(true);
                }
                table = item
                    .as_table_mut()
                    .with_context(|| format!("{}: `{k}` is not a table", path.display()))?;
            }
            if let Some(existing) = table.get(name).and_then(|i| i.as_table()) {
                let ours = existing
                    .get("command")
                    .and_then(|v| v.as_str())
                    .is_some_and(|c| c.ends_with("gitport"));
                if !ours && !force {
                    bail!(
                        "{} already has a server named {name:?} not managed by gitport",
                        path.display()
                    );
                }
            }
            let mut t = toml_edit::Table::new();
            for (k, v) in &c.entry_extra {
                if let Some(s) = v.as_str() {
                    t[k] = toml_edit::value(s);
                }
            }
            t["command"] = toml_edit::value(gitport_exe());
            let mut arr = toml_edit::Array::new();
            for a in args {
                arr.push(a.as_str());
            }
            t["args"] = toml_edit::value(arr);
            table.insert(name, toml_edit::Item::Table(t));
            doc.to_string()
        }
        f => bail!("client {}: unsupported format {f:?}", c.id),
    };
    std::fs::write(&path, new_text)?;
    Ok(path)
}

pub fn unwire(c: &ClientDef, path: &Path, name: &str) -> Result<bool> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(false);
    };
    match c.format.as_str() {
        "json" | "jsonc" => match crate::jsonc::remove(&text, &c.servers_key, name)? {
            Some(new) => {
                std::fs::write(path, new)?;
                Ok(true)
            }
            None => Ok(false),
        },
        "toml" => {
            let mut doc: toml_edit::DocumentMut = text.parse()?;
            let mut table = doc.as_table_mut();
            for k in &c.servers_key {
                match table.get_mut(k).and_then(|i| i.as_table_mut()) {
                    Some(t) => table = t,
                    None => return Ok(false),
                }
            }
            let removed = table.remove(name).is_some();
            if removed {
                std::fs::write(path, doc.to_string())?;
            }
            Ok(removed)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_jsonc_keeps_comments() {
        let d = tempfile::tempdir().unwrap();
        let zed = find("zed").unwrap();
        let p = d.path().join("settings.json");
        let orig = "// my zed settings\n{\n  \"theme\": \"Ayu\", // fav\n}\n";
        std::fs::write(&p, orig).unwrap();
        let def = ClientDef {
            paths: Paths {
                project: Some("settings.json".into()),
                ..Default::default()
            },
            ..zed
        };
        wire(
            &def,
            Scope::Project,
            d.path(),
            "git",
            &["run".into(), "git".into()],
            false,
        )
        .unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(
            t.contains("// my zed settings") && t.contains("// fav"),
            "{t}"
        );
        assert_eq!(
            crate::jsonc::to_value(&t).unwrap()["context_servers"]["git"]["args"][0],
            "run"
        );
        assert!(unwire(&def, &p, "git").unwrap());
        let back = std::fs::read_to_string(&p).unwrap();
        assert!(
            back.contains("// fav") && !back.contains("\"git\""),
            "{back}"
        );
    }

    #[test]
    fn embedded_clients_parse() {
        let all = all();
        assert!(all.len() >= 7, "{}", all.len());
        for id in [
            "claude-code",
            "claude-desktop",
            "cursor",
            "vscode",
            "windsurf",
            "codex",
            "gemini-cli",
        ] {
            assert!(all.iter().any(|c| c.id == id), "missing {id}");
        }
    }

    #[test]
    fn wire_json_and_toml_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let vs = find("vscode").unwrap();
        std::fs::create_dir_all(d.path().join(".vscode")).unwrap();
        std::fs::write(
            d.path().join(".vscode/mcp.json"),
            r#"{"servers":{"other":{"command":"x"}},"inputs":[]}"#,
        )
        .unwrap();
        let p = wire(
            &vs,
            Scope::Project,
            d.path(),
            "git",
            &["run".into(), "git".into()],
            false,
        )
        .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["servers"]["git"]["type"], "stdio");
        assert_eq!(v["servers"]["git"]["args"][1], "git");
        assert_eq!(
            v["servers"]["other"]["command"], "x",
            "existing entries preserved"
        );
        assert!(
            wire(&vs, Scope::Project, d.path(), "other", &[], false).is_err(),
            "won't clobber foreign entries"
        );
        assert!(unwire(&vs, &p, "git").unwrap());

        let codex = ClientDef {
            id: "codex".into(),
            name: "Codex".into(),
            format: "toml".into(),
            servers_key: vec!["mcp_servers".into()],
            entry_extra: Default::default(),
            paths: Paths {
                project: Some("config.toml".into()),
                ..Default::default()
            },
            docs: None,
        };
        std::fs::write(d.path().join("config.toml"), "model = \"x\" # keep me\n").unwrap();
        let p = wire(
            &codex,
            Scope::Project,
            d.path(),
            "git",
            &["run".into(), "git".into()],
            false,
        )
        .unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(
            t.contains("# keep me") && t.contains("[mcp_servers.git]"),
            "{t}"
        );
        assert!(unwire(&codex, &p, "git").unwrap());
    }
}
