//! Terminal output helpers. Everything human-facing goes to stderr; stdout is reserved for
//! tool output (MCP stdio, `--json`).

use crate::manifest::{explain_reason, Manifest, Risk};
use crate::store::Grants;
use owo_colors::OwoColorize;
use std::io::{IsTerminal, Write};

pub fn color() -> bool {
    std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn grade_badge(g: &str) -> String {
    let s = format!(" {g} ");
    if !color() {
        return format!("[{g}]");
    }
    match g {
        "A" | "B" => s.black().on_green().to_string(),
        "C" => s.black().on_yellow().to_string(),
        _ => s.white().on_red().to_string(),
    }
}

pub fn bold(s: &str) -> String {
    if color() {
        s.bold().to_string()
    } else {
        s.to_string()
    }
}

pub fn dim(s: &str) -> String {
    if color() {
        s.dimmed().to_string()
    } else {
        s.to_string()
    }
}

pub fn warn(s: &str) {
    if color() {
        eprintln!("{} {s}", "warning:".yellow().bold());
    } else {
        eprintln!("warning: {s}");
    }
}

fn list(v: &[String], none: &str) -> String {
    if v.is_empty() {
        dim(none)
    } else {
        v.join(", ")
    }
}

/// The permission ("ports") summary shown before anything is installed or run.
pub fn print_ports(
    title: &str,
    m: &Manifest,
    risk: &Risk,
    source: &str,
    extra: &Grants,
    install_steps: &[Vec<String>],
) {
    let e = |s: String| eprintln!("{s}");
    e(format!(
        "\n{}  {}  {}",
        bold(title),
        grade_badge(&risk.grade),
        dim(&format!("risk score {} · manifest: {source}", risk.score))
    ));
    if let Some(d) = &m.package.description {
        e(format!("  {}", dim(d)));
    }
    e(format!(
        "  kind {} · runtime {} · runs `{}`",
        m.kind(),
        m.runtime(),
        m.run.command.join(" ")
    ));
    e(String::new());
    let row = |k: &str, v: String| eprintln!("  {:<14}{v}", bold(k));
    let with = |base: &[String], add: &[String]| {
        let mut v = base.to_vec();
        v.extend(add.iter().map(|a| format!("{a} (granted by you)")));
        v
    };
    row("network", list(&with(&m.ports.net, &extra.net), "none"));
    row(
        "read",
        list(&with(&m.ports.read, &extra.read), "only its own files"),
    );
    row(
        "write",
        list(
            &with(&m.ports.write, &extra.write),
            "only its private state dir",
        ),
    );
    row("secrets/env", list(&with(&m.ports.env, &extra.env), "none"));
    if !m.ports.exec.is_empty() {
        row("runs", m.ports.exec.join(", "));
    }
    if !install_steps.is_empty() {
        let steps: Vec<String> = install_steps.iter().map(|s| s.join(" ")).collect();
        row(
            "install",
            format!(
                "{}  {}",
                steps.join(" && "),
                dim(&format!("(network: {})", list(&m.install_net(), "none")))
            ),
        );
    }
    if !risk.reasons.is_empty() {
        e(String::new());
        for r in &risk.reasons {
            e(format!("  {} {}", dim("•"), explain_reason(r)));
        }
    }
    e(String::new());
}

pub fn confirm(prompt: &str, default_yes: bool) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{prompt} {} ", if default_yes { "[Y/n]" } else { "[y/N]" });
    let _ = std::io::stderr().flush();
    let mut s = String::new();
    if std::io::stdin().read_line(&mut s).is_err() {
        return false;
    }
    match s.trim().to_ascii_lowercase().as_str() {
        "" => default_yes,
        "y" | "yes" => true,
        _ => false,
    }
}

pub fn ask(prompt: &str) -> String {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    s.trim().to_string()
}
