//! Container backend (Docker or Podman): the portable fallback, and the only option on Windows.
//! Paths are mounted at the same location inside the container so argv needs no rewriting.

use super::{apply_proxy_env, Backend, NetSetup, Spec};
use anyhow::{bail, Context, Result};
use std::process::Command;

pub struct Docker {
    pub bin: &'static str,
}

impl Docker {
    pub fn detect() -> Docker {
        if which::which("docker").is_err() && which::which("podman").is_ok() {
            Docker { bin: "podman" }
        } else {
            Docker { bin: "docker" }
        }
    }

    pub fn image_for(runtime: &str) -> &'static str {
        match runtime {
            "node" => "node:22-slim",
            "python" => "python:3.12-slim",
            "rust" => "rust:1-slim",
            "go" => "golang:1-bookworm",
            _ => "debian:stable-slim",
        }
    }

    /// For `runtime = "docker"`: build the repo's Dockerfile into a content-addressed tag.
    pub fn build_image(&self, s: &Spec) -> Result<String> {
        let tag = format!(
            "gitport/{}:{}",
            s.name,
            &crate::manifest::sha256_hex(&s.pkg_dir.display().to_string())[..12]
        );
        let ok = Command::new(self.bin)
            .args(["image", "inspect", &tag])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("gitport: building container image {tag}");
            let st = Command::new(self.bin)
                .args(["build", "-t", &tag])
                .arg(&s.pkg_dir)
                .status()?;
            if !st.success() {
                bail!("{} build failed", self.bin);
            }
        }
        Ok(tag)
    }
}

impl Backend for Docker {
    fn name(&self) -> &'static str {
        "docker"
    }
    fn check(&self) -> Result<()> {
        which::which(self.bin).with_context(|| format!("`{}` not found", self.bin))?;
        let ok = Command::new(self.bin)
            .arg("info")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            bail!("`{} info` failed; is the daemon running?", self.bin);
        }
        Ok(())
    }
    fn supports_uds_bridge(&self) -> bool {
        // Only on Linux is our own binary runnable inside a Linux container.
        cfg!(target_os = "linux")
    }
    fn command(&self, s: &Spec, net: &NetSetup) -> Result<Command> {
        let mut c = Command::new(self.bin);
        c.args([
            "run",
            "--rm",
            "-i",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=512",
        ]);
        if s.interactive {
            c.arg("-t");
        }
        #[cfg(unix)]
        {
            let uid = unsafe_uid();
            c.arg("--user").arg(uid);
        }
        match net {
            NetSetup::All => {}
            NetSetup::TcpProxy(_) => {
                eprintln!("gitport: warning: docker network allowlist is advisory on this OS (proxy env only)");
                c.args(["--add-host", "host.docker.internal:host-gateway"]);
            }
            _ => {
                c.args(["--network", "none"]);
            }
        }
        let mount = |c: &mut Command, p: &std::path::Path, rw: bool| {
            let p = p.display().to_string();
            c.arg("-v")
                .arg(format!("{p}:{p}{}", if rw { "" } else { ":ro" }));
        };
        mount(&mut c, &s.pkg_dir, s.pkg_writable);
        for r in &s.read {
            mount(&mut c, r, false);
        }
        for w in [&s.home, &s.tmp].into_iter().chain(s.write.iter()) {
            mount(&mut c, w, true);
        }
        let mut argv = s.argv.clone();
        if let NetSetup::UdsProxy { socket, inner_port } = net {
            let exe = std::env::current_exe()?.canonicalize()?;
            mount(&mut c, &exe, false);
            mount(&mut c, socket.parent().unwrap(), true);
            let mut shim = vec![
                exe.display().to_string(),
                "__shim".into(),
                "--uds".into(),
                socket.display().to_string(),
                "--port".into(),
                inner_port.to_string(),
                "--".into(),
            ];
            shim.extend(argv);
            argv = shim;
        }
        // PATH inside the image is the image's own; keep our extra package dirs in front.
        let mut env = s.env.clone();
        let pkg = s.pkg_dir.display();
        env.insert("PATH".into(), format!("{pkg}/.gitport/bin:{pkg}/node_modules/.bin:{pkg}/.venv/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"));
        for (k, v) in &env {
            c.arg("-e").arg(format!("{k}={v}"));
        }
        let mut probe = Command::new("true");
        apply_proxy_env(&mut probe, net);
        for (k, v) in probe.get_envs() {
            if let Some(v) = v {
                let v = v.to_string_lossy().replace(
                    "127.0.0.1",
                    if matches!(net, NetSetup::TcpProxy(_)) {
                        "host.docker.internal"
                    } else {
                        "127.0.0.1"
                    },
                );
                c.arg("-e").arg(format!("{}={v}", k.to_string_lossy()));
            }
        }
        c.arg("-w").arg(&s.cwd);
        if s.runtime == "docker" {
            c.arg(self.build_image(s)?);
            if argv
                .first()
                .map(|a| a.ends_with("@entrypoint"))
                .unwrap_or(false)
            {
                argv.remove(0);
            }
        } else {
            c.arg(Self::image_for(&s.runtime));
            // argv[0] may have been resolved to a host path; inside the image use the bare name.
            if let Some(first) = argv.first_mut() {
                if !first.starts_with(&s.pkg_dir.display().to_string())
                    && !first.contains("gitport")
                {
                    if let Some(base) = std::path::Path::new(first).file_name() {
                        *first = base.to_string_lossy().to_string();
                    }
                }
            }
        }
        c.args(argv);
        Ok(c)
    }
}

#[cfg(unix)]
fn unsafe_uid() -> String {
    let out = |a: &str| {
        Command::new("id")
            .arg(a)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|| "1000".into())
    };
    format!("{}:{}", out("-u"), out("-g"))
}
