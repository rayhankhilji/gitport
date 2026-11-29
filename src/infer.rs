//! Runtime defaults (SPEC §4) and manifest inference for repos without `gitport.toml`.

use crate::manifest::{Manifest, Package, Ports, Run};
use anyhow::{bail, Result};
use std::path::Path;

pub fn default_install_net(runtime: &str) -> Vec<String> {
    let v: &[&str] = match runtime {
        "node" => &["registry.npmjs.org"],
        "python" => &["pypi.org", "files.pythonhosted.org"],
        "rust" => &["index.crates.io", "static.crates.io", "crates.io"],
        "go" => &[
            "proxy.golang.org",
            "sum.golang.org",
            "storage.googleapis.com",
        ],
        _ => &[],
    };
    v.iter().map(|s| s.to_string()).collect()
}

fn argv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

pub fn default_install_steps(runtime: &str, dir: &Path) -> Vec<Vec<String>> {
    match runtime {
        "node" => {
            let mut steps = vec![];
            if dir.join("package-lock.json").exists() {
                steps.push(argv(&["npm", "ci", "--no-audit", "--no-fund"]));
            } else if dir.join("package.json").exists() {
                steps.push(argv(&["npm", "install", "--no-audit", "--no-fund"]));
            }
            if read_json(&dir.join("package.json"))
                .is_some_and(|p| p["scripts"]["build"].is_string())
            {
                steps.push(argv(&["npm", "run", "build"]));
            }
            steps
        }
        "python" => {
            let mut steps = vec![argv(&["python3", "-m", "venv", ".venv"])];
            if dir.join("pyproject.toml").exists() || dir.join("setup.py").exists() {
                steps.push(argv(&[
                    ".venv/bin/pip",
                    "install",
                    "--disable-pip-version-check",
                    ".",
                ]));
            } else if dir.join("requirements.txt").exists() {
                steps.push(argv(&[
                    ".venv/bin/pip",
                    "install",
                    "--disable-pip-version-check",
                    "-r",
                    "requirements.txt",
                ]));
            }
            steps
        }
        "rust" => vec![argv(&["cargo", "build", "--release"])],
        "go" => vec![argv(&["go", "build", "-o", ".gitport/bin/", "./..."])],
        _ => vec![],
    }
}

fn read_json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

fn read_toml(p: &Path) -> Option<toml::Value> {
    toml::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

pub fn sanitize_name(s: &str) -> String {
    let s = s.rsplit('/').next().unwrap_or(s).to_ascii_lowercase();
    let mut out: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let out = out.trim_matches('-').to_string();
    let out: String = out.chars().take(64).collect();
    if out.is_empty() {
        "package".into()
    } else {
        out
    }
}

/// Guess a manifest from the files in `dir`. Inferred manifests are deny-by-default:
/// read access to $WORKSPACE only, no network at run time.
pub fn infer(dir: &Path, fallback_name: &str) -> Result<Manifest> {
    let mut m = Manifest {
        schema: Some(1),
        package: Package {
            name: sanitize_name(fallback_name),
            ..Default::default()
        },
        run: Run::default(),
        ports: Ports {
            read: vec!["$WORKSPACE".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    if let Some(pj) = read_json(&dir.join("package.json")) {
        if let Some(n) = pj["name"].as_str() {
            m.package.name = sanitize_name(n);
        }
        m.package.description = pj["description"].as_str().map(String::from);
        m.package.version = pj["version"].as_str().map(String::from);
        m.package.license = pj["license"].as_str().map(String::from);
        let deps = |k: &str| {
            pj[k]
                .as_object()
                .map(|o| o.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let all: Vec<String> = [deps("dependencies"), deps("devDependencies")].concat();
        if all
            .iter()
            .any(|d| d == "@modelcontextprotocol/sdk" || d == "fastmcp")
        {
            m.package.kind = Some("mcp-server".into());
        }
        let bin = match &pj["bin"] {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Object(o) => {
                o.values().next().and_then(|v| v.as_str()).map(String::from)
            }
            _ => None,
        };
        m.run.runtime = Some("node".into());
        m.run.command = if let Some(b) = bin.or_else(|| pj["main"].as_str().map(String::from)) {
            vec!["node".into(), b]
        } else if pj["scripts"]["start"].is_string() {
            argv(&["npm", "start", "--silent"])
        } else {
            bail!("package.json has no `bin`, `main` or `start` script; add a gitport.toml (run `gitport init`)");
        };
        return Ok(m);
    }
    let pyproject = read_toml(&dir.join("pyproject.toml"));
    if pyproject.is_some() || dir.join("requirements.txt").exists() || dir.join("setup.py").exists()
    {
        m.run.runtime = Some("python".into());
        if let Some(pp) = &pyproject {
            let proj = &pp["project"];
            if let Some(n) = proj.get("name").and_then(|v| v.as_str()) {
                m.package.name = sanitize_name(n);
            }
            m.package.description = proj
                .get("description")
                .and_then(|v| v.as_str())
                .map(String::from);
            m.package.version = proj
                .get("version")
                .and_then(|v| v.as_str())
                .map(String::from);
            let deps: Vec<String> = proj
                .get("dependencies")
                .and_then(|d| d.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .map(|s| s.to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            if deps
                .iter()
                .any(|d| d.starts_with("mcp") || d.starts_with("fastmcp"))
            {
                m.package.kind = Some("mcp-server".into());
            }
            if let Some(script) = proj
                .get("scripts")
                .and_then(|s| s.as_table())
                .and_then(|t| t.keys().next())
            {
                m.run.command = vec![format!(".venv/bin/{script}")];
                return Ok(m);
            }
        }
        for f in ["server.py", "main.py", "app.py", "__main__.py"] {
            if dir.join(f).exists() {
                m.run.command = vec![".venv/bin/python".into(), f.into()];
                return Ok(m);
            }
        }
        bail!("python project without [project.scripts] or a server.py/main.py; add a gitport.toml (run `gitport init`)");
    }
    if let Some(ct) = read_toml(&dir.join("Cargo.toml")) {
        let name = ct
            .get("bin")
            .and_then(|b| b.as_array())
            .and_then(|a| a.first())
            .and_then(|b| b.get("name"))
            .or_else(|| ct.get("package").and_then(|p| p.get("name")))
            .and_then(|v| v.as_str())
            .map(String::from);
        let Some(name) = name else {
            bail!("Cargo.toml has no package name (workspace?); add a gitport.toml")
        };
        m.package.name = sanitize_name(&name);
        m.package.description = ct
            .get("package")
            .and_then(|p| p.get("description"))
            .and_then(|v| v.as_str())
            .map(String::from);
        m.run.runtime = Some("rust".into());
        m.run.command = vec![format!("target/release/{name}")];
        return Ok(m);
    }
    if let Ok(gomod) = std::fs::read_to_string(dir.join("go.mod")) {
        let module = gomod
            .lines()
            .find_map(|l| l.strip_prefix("module "))
            .unwrap_or(fallback_name)
            .trim();
        let bin = module.rsplit('/').next().unwrap_or("app").to_string();
        m.package.name = sanitize_name(&bin);
        m.run.runtime = Some("go".into());
        m.install.steps = Some(vec![argv(&[
            "go",
            "build",
            "-o",
            &format!(".gitport/bin/{bin}"),
            ".",
        ])]);
        m.run.command = vec![format!(".gitport/bin/{bin}")];
        return Ok(m);
    }
    if dir.join("Dockerfile").exists() {
        m.run.runtime = Some("docker".into());
        m.run.command = vec!["@entrypoint".into()];
        return Ok(m);
    }
    bail!("could not infer how to run this repo (no package.json, pyproject.toml, Cargo.toml, go.mod or Dockerfile); add a gitport.toml (run `gitport init`)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_node_mcp() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("package.json"),
            r#"{"name":"@acme/weather-mcp","bin":{"weather":"dist/cli.js"},"scripts":{"build":"tsc"},"dependencies":{"@modelcontextprotocol/sdk":"1"}}"#,
        )
        .unwrap();
        let m = infer(d.path(), "x").unwrap();
        assert_eq!(m.package.name, "weather-mcp");
        assert_eq!(m.kind(), "mcp-server");
        assert_eq!(m.run.command, vec!["node", "dist/cli.js"]);
        assert!(m.ports.net.is_empty());
        let steps = m.install_steps(d.path());
        assert_eq!(steps.last().unwrap(), &vec!["npm", "run", "build"]);
        assert!(crate::manifest::validate(&m).is_valid());
    }

    #[test]
    fn infers_python_script() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("pyproject.toml"),
            "[project]\nname='mcp-server-git'\ndependencies=['mcp>=1.0']\n[project.scripts]\nmcp-server-git='x:main'\n",
        )
        .unwrap();
        let m = infer(d.path(), "x").unwrap();
        assert_eq!(m.run.command, vec![".venv/bin/mcp-server-git"]);
        assert_eq!(m.kind(), "mcp-server");
    }

    #[test]
    fn names() {
        assert_eq!(sanitize_name("@Scope/My_Tool!!"), "my-tool");
        assert_eq!(sanitize_name("___"), "package");
    }
}
