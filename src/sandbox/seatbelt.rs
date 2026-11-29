//! macOS backend: Seatbelt (`sandbox-exec`) with a generated deny-by-default SBPL profile.

use super::{apply_proxy_env, Backend, NetSetup, Spec};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Seatbelt;

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn q(p: &Path) -> String {
    let s = canon(p).display().to_string();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Generate the SBPL profile for a spec. Public so `gitport explain` can print it.
pub fn profile(s: &Spec, net: &NetSetup) -> String {
    let mut p = String::from(
        r#"(version 1)
(deny default)
(allow process-exec process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow sysctl-read)
(allow mach-lookup)
(allow ipc-posix-shm ipc-posix-sem)
(allow iokit-open (iokit-user-client-class "RootDomainUserClient"))
(allow file-read-metadata)
(allow file-ioctl (literal "/dev/tty") (literal "/dev/null"))
(allow file-read*
  (subpath "/usr") (subpath "/System") (subpath "/Library") (subpath "/bin") (subpath "/sbin")
  (subpath "/opt/homebrew") (subpath "/private/etc") (subpath "/private/var/db/timezone")
  (subpath "/private/var/db/dyld") (subpath "/dev") (subpath "/Applications/Xcode.app")
  (literal "/etc") (literal "/var") (literal "/tmp") (literal "/"))
(allow file-write*
  (literal "/dev/null") (literal "/dev/zero") (literal "/dev/tty") (literal "/dev/dtracehelper")
  (regex #"^/dev/fd/") (regex #"^/dev/ttys[0-9]+$"))
"#,
    );
    let ro: Vec<&PathBuf> = s.toolchain.iter().chain(s.read.iter()).collect();
    if !ro.is_empty() || !s.pkg_writable {
        p.push_str("(allow file-read*");
        for r in &ro {
            p.push_str(&format!(" (subpath {})", q(r)));
        }
        if !s.pkg_writable {
            p.push_str(&format!(" (subpath {})", q(&s.pkg_dir)));
        }
        p.push_str(")\n");
    }
    p.push_str("(allow file-read* file-write*");
    let mut rw: Vec<&PathBuf> = vec![&s.home, &s.tmp];
    if s.pkg_writable {
        rw.push(&s.pkg_dir);
    }
    rw.extend(s.write.iter());
    for w in rw {
        p.push_str(&format!(" (subpath {})", q(w)));
    }
    p.push_str(")\n");
    match net {
        NetSetup::None => {}
        NetSetup::All => p.push_str("(allow network*)\n(allow system-socket)\n"),
        NetSetup::TcpProxy(port)
        | NetSetup::UdsProxy {
            inner_port: port, ..
        } => {
            p.push_str(&format!("(allow network-outbound (remote ip \"localhost:{port}\"))\n(allow system-socket)\n"));
        }
    }
    p
}

impl Backend for Seatbelt {
    fn name(&self) -> &'static str {
        "seatbelt"
    }
    fn check(&self) -> Result<()> {
        if !cfg!(target_os = "macos") {
            bail!("Seatbelt is macOS-only");
        }
        if !Path::new("/usr/bin/sandbox-exec").exists() {
            bail!("/usr/bin/sandbox-exec not found");
        }
        Ok(())
    }
    fn command(&self, s: &Spec, net: &NetSetup) -> Result<Command> {
        let mut c = Command::new("/usr/bin/sandbox-exec");
        c.arg("-p").arg(profile(s, net)).arg("--").args(&s.argv);
        c.current_dir(&s.cwd).env_clear().envs(&s.env);
        apply_proxy_env(&mut c, net);
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetPolicy;

    #[test]
    fn profile_shape() {
        let s = Spec {
            name: "t".into(),
            argv: vec!["/bin/echo".into()],
            cwd: "/tmp".into(),
            env: Default::default(),
            pkg_dir: "/pkg\"x".into(),
            pkg_writable: false,
            home: "/state/home".into(),
            tmp: "/state/tmp".into(),
            read: vec!["/ws".into()],
            write: vec![],
            toolchain: vec![],
            net: NetPolicy::None,
            runtime: "node".into(),
            interactive: false,
        };
        let p = profile(&s, &NetSetup::TcpProxy(4567));
        assert!(p.starts_with("(version 1)\n(deny default)"));
        assert!(
            p.contains("(subpath \"/pkg\\\"x\")"),
            "quotes must be escaped: {p}"
        );
        assert!(p.contains("localhost:4567"));
        assert!(!p.contains("(allow network*)"));
        assert!(!profile(&s, &NetSetup::None).contains("network-outbound"));
    }
}
