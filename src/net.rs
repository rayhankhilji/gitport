//! Network ports: host rules, the filtering egress proxy, and the in-sandbox bridge shim.
//!
//! Sandboxed tools get `HTTP(S)_PROXY` pointing at a proxy that gitport owns. The proxy only
//! forwards to hosts allowed by `ports.net`. Backends that can cut all other egress
//! (bwrap `--unshare-net`, Seatbelt) make this an enforced boundary rather than advisory.

use anyhow::{Context, Result};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

#[derive(Debug, Clone, PartialEq)]
pub enum HostRule {
    Any,
    Exact { host: String, port: Option<u16> },
    Suffix { suffix: String, port: Option<u16> },
}

impl HostRule {
    pub fn parse(s: &str) -> Option<HostRule> {
        let s = s.trim().to_ascii_lowercase();
        if s == "*" {
            return Some(HostRule::Any);
        }
        if s.is_empty() || s.contains('/') || s.contains(' ') {
            return None;
        }
        let (host, port) = match s.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p.parse::<u16>().ok()?)),
            None => (s.clone(), None),
        };
        let valid_host = |h: &str| {
            !h.is_empty()
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
                && !h.starts_with('.')
        };
        if let Some(rest) = host.strip_prefix("*.") {
            if !valid_host(rest) || !rest.contains('.') && rest != "localhost" {
                return None;
            }
            return Some(HostRule::Suffix {
                suffix: format!(".{rest}"),
                port,
            });
        }
        if !valid_host(&host) {
            return None;
        }
        Some(HostRule::Exact { host, port })
    }

    pub fn matches(&self, host: &str, port: u16) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match self {
            HostRule::Any => true,
            HostRule::Exact { host: h, port: p } => *h == host && p.map_or(true, |p| p == port),
            HostRule::Suffix { suffix, port: p } => {
                host.ends_with(suffix.as_str()) && p.map_or(true, |p| p == port)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetPolicy {
    None,
    All,
    Allow(Vec<HostRule>),
}

impl NetPolicy {
    pub fn from_entries(entries: &[String]) -> NetPolicy {
        if entries.is_empty() {
            return NetPolicy::None;
        }
        let rules: Vec<HostRule> = entries.iter().filter_map(|e| HostRule::parse(e)).collect();
        if rules.contains(&HostRule::Any) {
            NetPolicy::All
        } else if rules.is_empty() {
            NetPolicy::None
        } else {
            NetPolicy::Allow(rules)
        }
    }
    pub fn allows(&self, host: &str, port: u16) -> bool {
        match self {
            NetPolicy::None => false,
            NetPolicy::All => true,
            NetPolicy::Allow(r) => r.iter().any(|r| r.matches(host, port)),
        }
    }
}

/// Where the proxy listens.
pub enum ProxyAddr {
    Tcp(u16),
    #[cfg(unix)]
    #[allow(dead_code)]
    Unix(std::path::PathBuf),
}

/// Start the filtering proxy on a background thread.
pub fn start_proxy(
    policy: NetPolicy,
    unix_path: Option<&std::path::Path>,
    verbose: bool,
) -> Result<ProxyAddr> {
    let policy = Arc::new(policy);
    let upstream = Arc::new(upstream_proxy());
    #[cfg(unix)]
    if let Some(p) = unix_path {
        let _ = std::fs::remove_file(p);
        let l = std::os::unix::net::UnixListener::bind(p)
            .with_context(|| format!("binding proxy socket {}", p.display()))?;
        let (pol, up) = (policy.clone(), upstream.clone());
        thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (pol, up) = (pol.clone(), up.clone());
                thread::spawn(move || {
                    let w = c.try_clone();
                    if let Ok(w) = w {
                        let _ = handle_client(c, w, &pol, &up, verbose);
                    }
                });
            }
        });
        return Ok(ProxyAddr::Unix(p.to_path_buf()));
    }
    let _ = unix_path;
    let l = TcpListener::bind("127.0.0.1:0").context("binding proxy port")?;
    let port = l.local_addr()?.port();
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (pol, up) = (policy.clone(), upstream.clone());
            thread::spawn(move || {
                if let Ok(w) = c.try_clone() {
                    let _ = handle_client(c, w, &pol, &up, verbose);
                }
            });
        }
    });
    Ok(ProxyAddr::Tcp(port))
}

/// The host's own outbound proxy, if any (corporate networks, CI); we chain through it.
fn upstream_proxy() -> Option<(String, u16)> {
    let v = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))?;
    let v = v
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    let v = v
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(v)
        .trim_end_matches('/');
    let (h, p) = v.rsplit_once(':')?;
    Some((h.to_string(), p.parse().ok()?))
}

fn read_head<R: Read>(r: &mut R) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if r.read(&mut b)? == 0 || buf.len() > 32 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "bad request head",
            ));
        }
        buf.push(b[0]);
    }
    Ok(buf)
}

fn split_host_port(s: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = after
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(default);
        return Some((h.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((s.to_string(), default)),
    }
}

fn handle_client<R, W>(
    mut r: R,
    mut w: W,
    policy: &NetPolicy,
    upstream: &Option<(String, u16)>,
    verbose: bool,
) -> Result<()>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let head = read_head(&mut r)?;
    let text = String::from_utf8_lossy(&head).to_string();
    let first = text.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let (host, port, is_connect) = if method.eq_ignore_ascii_case("CONNECT") {
        let (h, p) = split_host_port(target, 443).context("bad CONNECT target")?;
        (h, p, true)
    } else {
        let rest = target
            .strip_prefix("http://")
            .context("only absolute http:// URLs or CONNECT are proxied")?;
        let authority = rest.split('/').next().unwrap_or("");
        let (h, p) = split_host_port(authority, 80).context("bad URL")?;
        (h, p, false)
    };
    if !policy.allows(&host, port) {
        eprintln!("gitport: blocked network access to {host}:{port} (not in ports.net; allow with --allow-net {host})");
        let body = format!("gitport blocked {host}:{port}: not declared in ports.net\n");
        let _ = write!(w, "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        return Ok(());
    }
    if verbose {
        eprintln!("gitport: allow {host}:{port}");
    }
    let mut up = match upstream {
        Some((uh, up_port)) => {
            let mut s = TcpStream::connect((uh.as_str(), *up_port))?;
            if is_connect || port != 80 {
                write!(
                    s,
                    "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n"
                )?;
                let resp = read_head(&mut s)?;
                let line = String::from_utf8_lossy(&resp);
                if !line
                    .split_whitespace()
                    .nth(1)
                    .is_some_and(|c| c.starts_with('2'))
                {
                    let _ = write!(w, "HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
                    return Ok(());
                }
            }
            s
        }
        None => TcpStream::connect((host.as_str(), port))?,
    };
    if is_connect {
        w.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    } else {
        // Absolute-form request line: valid for upstream HTTP proxies, and HTTP/1.1 origin
        // servers MUST accept it too.
        up.write_all(&head)?;
    }
    pipe(r, w, up)
}

fn pipe<R, W>(mut r: R, mut w: W, up: TcpStream) -> Result<()>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let mut up_r = up.try_clone()?;
    let mut up_w = up;
    let t = thread::spawn(move || {
        let _ = io::copy(&mut r, &mut up_w);
        let _ = up_w.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut up_r, &mut w);
    let _ = t.join();
    Ok(())
}

/// `gitport __shim`: runs *inside* a network-isolated sandbox. Listens on 127.0.0.1:<port>,
/// forwards each connection to the host proxy's unix socket, and runs the real command.
#[cfg(unix)]
pub fn run_shim(uds: &std::path::Path, port: u16, argv: &[String]) -> Result<i32> {
    use std::os::unix::net::UnixStream;
    let l = TcpListener::bind(("127.0.0.1", port)).context("shim: binding loopback")?;
    let uds = uds.to_path_buf();
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            let uds = uds.clone();
            thread::spawn(move || {
                let Ok(u) = UnixStream::connect(&uds) else {
                    return;
                };
                let (Ok(mut cr), Ok(mut uw), Ok(mut ur)) =
                    (c.try_clone(), u.try_clone(), u.try_clone())
                else {
                    return;
                };
                let mut cw = c;
                let t = thread::spawn(move || {
                    let _ = io::copy(&mut cr, &mut uw);
                    let _ = uw.shutdown(Shutdown::Write);
                });
                let _ = io::copy(&mut ur, &mut cw);
                let _ = t.join();
            });
        }
    });
    let (cmd, args) = argv.split_first().context("shim: missing command")?;
    let status = std::process::Command::new(cmd)
        .args(args)
        .status()
        .with_context(|| format!("shim: running {cmd}"))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        let r = HostRule::parse("api.github.com").unwrap();
        assert!(r.matches("api.github.com", 443));
        assert!(!r.matches("evil.com", 443));
        let r = HostRule::parse("*.github.com").unwrap();
        assert!(r.matches("api.github.com", 443));
        assert!(!r.matches("github.com", 443));
        assert!(!r.matches("evilgithub.com", 443));
        let r = HostRule::parse("registry.npmjs.org:443").unwrap();
        assert!(r.matches("registry.npmjs.org", 443));
        assert!(!r.matches("registry.npmjs.org", 80));
        assert!(HostRule::parse("http://x.com").is_none());
        assert!(HostRule::parse("*.com").is_none());
        assert!(HostRule::parse("a b").is_none());
        assert_eq!(HostRule::parse("*"), Some(HostRule::Any));
    }

    #[test]
    fn proxy_blocks_undeclared_hosts() {
        let addr = start_proxy(
            NetPolicy::Allow(vec![HostRule::parse("allowed.example").unwrap()]),
            None,
            false,
        )
        .unwrap();
        let ProxyAddr::Tcp(port) = addr else { panic!() };
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"CONNECT evil.example:443 HTTP/1.1\r\nHost: evil.example:443\r\n\r\n")
            .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
    }
}
