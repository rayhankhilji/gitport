//! WebAssembly backend via the `wasmtime` CLI (WASI). Capability-based by construction:
//! the module sees only preopened directories and passed env vars.

use super::{Backend, NetSetup, Spec};
use anyhow::{bail, Context, Result};
use std::process::Command;

pub struct Wasm;

impl Backend for Wasm {
    fn name(&self) -> &'static str {
        "wasm"
    }
    fn check(&self) -> Result<()> {
        which::which("wasmtime")
            .context("`wasmtime` not found; install from https://wasmtime.dev")?;
        Ok(())
    }
    fn command(&self, s: &Spec, net: &NetSetup) -> Result<Command> {
        let module = s.argv.first().context("missing wasm module")?;
        if !module.ends_with(".wasm") && !module.ends_with(".cwasm") {
            bail!("wasm runtime expects run.command[0] to be a .wasm file, got {module:?}");
        }
        let mut c = Command::new("wasmtime");
        c.arg("run");
        match net {
            NetSetup::None => {}
            NetSetup::All => {
                c.args(["-S", "inherit-network=y", "-S", "allow-ip-name-lookup=y"]);
            }
            _ => bail!("the wasm backend cannot enforce a host allowlist yet; use ports.net = [] or [\"*\"], or another backend"),
        }
        for d in std::iter::once(&s.pkg_dir)
            .chain(&s.read)
            .chain(&s.write)
            .chain([&s.home, &s.tmp])
        {
            let d = d.display();
            c.arg("--dir").arg(format!("{d}::{d}"));
        }
        for (k, v) in &s.env {
            if k != "PATH" {
                c.arg("--env").arg(format!("{k}={v}"));
            }
        }
        c.arg(module)
            .args(&s.argv[1..])
            .current_dir(&s.cwd)
            .env_clear();
        Ok(c)
    }
}
