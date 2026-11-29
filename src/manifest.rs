//! `gitport.toml` parsing, validation and risk scoring (docs/SPEC.md §1–§6).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: u32 = 1;
pub const MANIFEST_FILE: &str = "gitport.toml";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Manifest {
    pub schema: Option<u32>,
    #[serde(default)]
    pub package: Package,
    #[serde(default)]
    pub run: Run,
    #[serde(default)]
    pub install: Install,
    #[serde(default)]
    pub ports: Ports,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secrets: BTreeMap<String, Secret>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Package {
    #[serde(default)]
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub kind: Option<String>,
    pub license: Option<String>,
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Run {
    pub runtime: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    pub transport: Option<String>,
    pub port: Option<u16>,
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Install {
    /// `None` = use runtime defaults; `Some(vec![])` = explicitly no install steps.
    pub steps: Option<Vec<Vec<String>>>,
    pub net: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Ports {
    #[serde(default)]
    pub net: Vec<String>,
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub write: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub exec: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Secret {
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
    pub url: Option<String>,
}

pub const KINDS: &[&str] = &["mcp-server", "cli", "workflow", "skill"];
pub const RUNTIMES: &[&str] = &[
    "node", "python", "rust", "go", "binary", "docker", "wasm", "shell",
];
pub const TRANSPORTS: &[&str] = &["stdio", "http"];

impl Manifest {
    pub fn kind(&self) -> &str {
        self.package.kind.as_deref().unwrap_or("cli")
    }
    pub fn runtime(&self) -> &str {
        self.run.runtime.as_deref().unwrap_or("shell")
    }
    pub fn transport(&self) -> &str {
        self.run.transport.as_deref().unwrap_or("stdio")
    }

    /// Install steps after applying runtime defaults (§4).
    pub fn install_steps(&self, pkg_dir: &std::path::Path) -> Vec<Vec<String>> {
        if let Some(s) = &self.install.steps {
            return s.clone();
        }
        crate::infer::default_install_steps(self.runtime(), pkg_dir)
    }

    pub fn install_net(&self) -> Vec<String> {
        if let Some(n) = &self.install.net {
            return n.clone();
        }
        crate::infer::default_install_net(self.runtime())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Validation {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl Validation {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Parse TOML text. Unknown keys become warnings.
pub fn parse(text: &str) -> Result<(Manifest, Validation), String> {
    let raw: toml::Value = toml::from_str(text).map_err(|e| format!("invalid TOML: {e}"))?;
    let m: Manifest = raw
        .clone()
        .try_into()
        .map_err(|e| format!("manifest has wrong shape: {e}"))?;
    let mut v = validate(&m);
    v.warnings.extend(unknown_keys(&raw));
    Ok((m, v))
}

fn unknown_keys(raw: &toml::Value) -> Vec<String> {
    let known: &[(&str, &[&str])] = &[
        (
            "package",
            &[
                "name",
                "version",
                "description",
                "kind",
                "license",
                "homepage",
                "keywords",
            ],
        ),
        (
            "run",
            &["runtime", "command", "transport", "port", "cwd", "env"],
        ),
        ("install", &["steps", "net"]),
        ("ports", &["net", "read", "write", "env", "exec"]),
    ];
    let mut out = vec![];
    let Some(t) = raw.as_table() else { return out };
    for (k, val) in t {
        if k == "schema" || k == "secrets" {
            continue;
        }
        match known.iter().find(|(s, _)| s == k) {
            None => out.push(format!("unknown key `{k}`")),
            Some((_, fields)) => {
                if let Some(sub) = val.as_table() {
                    for f in sub.keys() {
                        if !fields.contains(&f.as_str()) {
                            out.push(format!("unknown key `{k}.{f}`"));
                        }
                    }
                }
            }
        }
    }
    out
}

fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn valid_env_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_uppercase() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

pub fn validate(m: &Manifest) -> Validation {
    let mut errors = vec![];
    let mut warnings = vec![];
    match m.schema {
        None => errors.push("missing `schema` (expected 1)".into()),
        Some(SCHEMA_VERSION) => {}
        Some(s) => errors.push(format!("unsupported schema {s}; this gitport supports schema {SCHEMA_VERSION} — upgrade gitport")),
    }
    if !valid_name(&m.package.name) {
        errors.push(format!(
            "`package.name` {:?} must match ^[a-z0-9][a-z0-9-]{{0,63}}$",
            m.package.name
        ));
    }
    if m.run.command.is_empty() || m.run.command[0].trim().is_empty() {
        errors.push("`run.command` must be a non-empty argv array".into());
    }
    if let Some(k) = &m.package.kind {
        if !KINDS.contains(&k.as_str()) {
            errors.push(format!(
                "unknown `package.kind` {k:?} (expected one of {KINDS:?})"
            ));
        }
    }
    if let Some(r) = &m.run.runtime {
        if !RUNTIMES.contains(&r.as_str()) {
            errors.push(format!(
                "unknown `run.runtime` {r:?} (expected one of {RUNTIMES:?})"
            ));
        }
    }
    if let Some(t) = &m.run.transport {
        if !TRANSPORTS.contains(&t.as_str()) {
            errors.push(format!("unknown `run.transport` {t:?}"));
        }
    }
    if m.transport() == "http" && m.run.port.is_none() {
        errors.push("`run.port` is required when `run.transport = \"http\"`".into());
    }
    for n in &m.ports.net {
        if crate::net::HostRule::parse(n).is_none() {
            errors.push(format!("malformed network port {n:?}"));
        }
    }
    for n in m.install.net.iter().flatten() {
        if crate::net::HostRule::parse(n).is_none() {
            warnings.push(format!("malformed install.net entry {n:?} (ignored)"));
        }
    }
    for e in &m.ports.env {
        if !valid_env_name(e) {
            errors.push(format!(
                "`ports.env` entry {e:?} must match ^[A-Z_][A-Z0-9_]*$"
            ));
        }
    }
    for s in m.secrets.keys() {
        if !m.ports.env.contains(s) {
            warnings.push(format!("secret `{s}` is described but not listed in `ports.env`, so it will not be passed in"));
        }
    }
    if m.package.keywords.len() > 10 {
        warnings.push("more than 10 keywords; the registry keeps the first 10".into());
    }
    Validation { errors, warnings }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Risk {
    pub score: u32,
    pub grade: String,
    pub reasons: Vec<String>,
}

const CREDENTIAL_SEGMENTS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gh",
    ".kube",
    ".docker",
    ".netrc",
    ".env",
];

fn is_home_or_root(p: &str) -> bool {
    matches!(p.trim(), "$HOME" | "$HOME/" | "~" | "~/" | "/")
}

fn has_credential_segment(p: &str) -> bool {
    let segs: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    CREDENTIAL_SEGMENTS.iter().any(|c| {
        let cs: Vec<&str> = c.split('/').collect();
        segs.windows(cs.len()).any(|w| w == cs.as_slice())
    })
}

fn is_workspace_path(p: &str) -> bool {
    let p = p.trim();
    p == "$WORKSPACE"
        || p.starts_with("$WORKSPACE/")
        || !(p.starts_with('/') || p.starts_with('$') || p.starts_with('~'))
}

/// Risk score per SPEC §6. `inferred` = no manifest and no overlay.
pub fn risk(m: &Manifest, inferred: bool) -> Risk {
    let mut score = 0u32;
    let mut reasons: Vec<&str> = vec![];
    let mut add = |pts: u32, code: &'static str, reasons: &mut Vec<&str>| {
        score += pts;
        reasons.push(code);
    };
    let p = &m.ports;
    if p.net.iter().any(|n| n.trim() == "*") {
        add(40, "net-unrestricted", &mut reasons);
    }
    let hosts = p.net.iter().filter(|n| n.trim() != "*").count() as u32;
    if hosts > 0 {
        add((hosts * 5).min(20), "net-host", &mut reasons);
    }
    if p.read.iter().any(|r| is_home_or_root(r)) {
        add(40, "read-home", &mut reasons);
    }
    if p.read
        .iter()
        .chain(&p.write)
        .any(|r| has_credential_segment(r))
    {
        add(50, "credential-path", &mut reasons);
    }
    if p.write.iter().any(|w| is_workspace_path(w)) {
        add(10, "write-workspace", &mut reasons);
    }
    if p.write.iter().any(|w| is_home_or_root(w)) {
        add(40, "write-home", &mut reasons);
    }
    if !p.env.is_empty() {
        add((p.env.len() as u32 * 5).min(20), "env-secret", &mut reasons);
    }
    if matches!(m.run.runtime.as_deref(), Some("binary") | Some("docker")) {
        add(10, "opaque-runtime", &mut reasons);
    }
    if m.install.net.iter().flatten().any(|n| n.trim() == "*") {
        add(10, "install-net-unrestricted", &mut reasons);
    }
    if inferred {
        add(15, "inferred", &mut reasons);
    }
    reasons.sort();
    reasons.dedup();
    Risk {
        score,
        grade: grade(score).into(),
        reasons: reasons.into_iter().map(String::from).collect(),
    }
}

pub fn grade(score: u32) -> &'static str {
    match score {
        0..=9 => "A",
        10..=24 => "B",
        25..=44 => "C",
        45..=69 => "D",
        _ => "F",
    }
}

pub fn explain_reason(code: &str) -> &'static str {
    match code {
        "net-unrestricted" => "can reach any host on the internet",
        "net-host" => "can reach specific network hosts",
        "read-home" => "can read your entire home directory",
        "credential-path" => "requests a credential location (.ssh, .aws, .env, …)",
        "write-workspace" => "can modify files in your workspace",
        "write-home" => "can write anywhere in your home directory",
        "env-secret" => "receives secrets / environment variables",
        "opaque-runtime" => "runs a prebuilt binary or container that is hard to audit",
        "install-net-unrestricted" => "install step can reach any host",
        "inferred" => "no gitport.toml: permissions were guessed by gitport",
        _ => "",
    }
}

pub fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn conformance_fixtures() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/fixtures");
        let mut n = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            n += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            let exp: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(path.with_extension("expected.json")).unwrap(),
            )
            .unwrap();
            let name = path.display().to_string();
            let parsed = parse(&text);
            let valid = matches!(&parsed, Ok((_, v)) if v.is_valid());
            assert_eq!(valid, exp["valid"].as_bool().unwrap(), "{name}: {parsed:?}");
            if valid {
                let (m, _) = parsed.unwrap();
                let r = risk(&m, false);
                assert_eq!(r.score as u64, exp["score"].as_u64().unwrap(), "{name}");
                assert_eq!(r.grade, exp["grade"].as_str().unwrap(), "{name}");
                let reasons: Vec<String> = exp["reasons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                assert_eq!(r.reasons, reasons, "{name}");
            }
        }
        assert!(n >= 5);
    }

    #[test]
    fn credential_segments() {
        assert!(has_credential_segment("$HOME/.ssh"));
        assert!(has_credential_segment("~/.config/gh/hosts.yml"));
        assert!(!has_credential_segment("./src/.sshx"));
        assert!(has_credential_segment("./.env"));
    }
}
