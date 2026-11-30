//! Package references (docs/SPEC.md §5).

use anyhow::{bail, Result};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub enum PkgRef {
    Git {
        host: String,
        owner: String,
        repo: String,
        subdir: String,
        rev: Option<String>,
    },
    Registry {
        ns: String,
        name: String,
        version: Option<String>,
    },
    Local(PathBuf),
}

impl PkgRef {
    pub fn parse(s: &str) -> Result<PkgRef> {
        let s = s.trim();
        if s.is_empty() {
            bail!("empty package reference");
        }
        if s.starts_with("./")
            || s.starts_with("../")
            || s.starts_with('/')
            || s == "."
            || s.starts_with("~/")
        {
            let p = if let Some(rest) = s.strip_prefix("~/") {
                dirs::home_dir().unwrap_or_default().join(rest)
            } else {
                PathBuf::from(s)
            };
            return Ok(PkgRef::Local(p));
        }
        if let Some(rest) = s.strip_prefix('@') {
            let (body, version) = match rest.split_once('@') {
                Some((b, v)) => (b, Some(v.to_string())),
                None => (rest, None),
            };
            let Some((ns, name)) = body.split_once('/') else {
                bail!("registry reference must look like @namespace/name");
            };
            if ns.is_empty() || name.is_empty() || name.contains('/') {
                bail!("registry reference must look like @namespace/name");
            }
            return Ok(PkgRef::Registry {
                ns: ns.to_ascii_lowercase(),
                name: name.to_string(),
                version,
            });
        }
        let (host, rest) = if let Some(r) = s.strip_prefix("gh:") {
            ("github.com", r)
        } else if let Some(r) = s.strip_prefix("gl:") {
            ("gitlab.com", r)
        } else if let Some(r) = s
            .strip_prefix("https://github.com/")
            .or_else(|| s.strip_prefix("github.com/"))
        {
            ("github.com", r)
        } else if let Some(r) = s
            .strip_prefix("https://gitlab.com/")
            .or_else(|| s.strip_prefix("gitlab.com/"))
        {
            ("gitlab.com", r)
        } else if s.contains("://") {
            bail!(
                "unsupported URL {s:?}; use gh:owner/repo, gl:owner/repo, @ns/name or a local path"
            );
        } else {
            ("github.com", s)
        };
        // rev is the last `@…` (after any subdir)
        let (rest, rev) = match rest.rsplit_once('@') {
            Some((r, v)) if !v.is_empty() && !v.contains('/') => (r, Some(v.to_string())),
            _ => (rest, None),
        };
        let (repo_part, subdir) = match rest.split_once("//") {
            Some((r, sd)) => (r, sd.trim_matches('/').to_string()),
            None => (rest, String::new()),
        };
        // tolerate github web URLs like owner/repo/tree/main/sub/dir
        let segs: Vec<&str> = repo_part.trim_end_matches('/').split('/').collect();
        let (owner, repo, subdir, rev) = match segs.as_slice() {
            [o, r] => (*o, *r, subdir, rev),
            [o, r, "tree", branch, sub @ ..] if subdir.is_empty() => {
                (*o, *r, sub.join("/"), rev.or(Some(branch.to_string())))
            }
            _ => bail!("could not parse {s:?}; expected owner/repo"),
        };
        let repo = repo.trim_end_matches(".git");
        let ok = |x: &str| {
            !x.is_empty()
                && x.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if !ok(owner) || !ok(repo) {
            bail!("invalid owner/repo in {s:?}");
        }
        if subdir.split('/').any(|p| p == "..") {
            bail!("subdir may not contain `..`");
        }
        Ok(PkgRef::Git {
            host: host.into(),
            owner: owner.into(),
            repo: repo.into(),
            subdir,
            rev,
        })
    }

    /// Short canonical id, e.g. `gh:owner/repo//sub`.
    pub fn id(&self) -> String {
        match self {
            PkgRef::Git {
                host,
                owner,
                repo,
                subdir,
                ..
            } => {
                let p = if host == "github.com" {
                    "gh"
                } else if host == "gitlab.com" {
                    "gl"
                } else {
                    host
                };
                if subdir.is_empty() {
                    format!("{p}:{owner}/{repo}")
                } else {
                    format!("{p}:{owner}/{repo}//{subdir}")
                }
            }
            PkgRef::Registry { ns, name, .. } => format!("@{ns}/{name}"),
            PkgRef::Local(p) => p.display().to_string(),
        }
    }

    /// The reference as the user would type it, including a pinned rev/version.
    pub fn spec_string(&self) -> String {
        match self {
            PkgRef::Git { rev: Some(r), .. } => format!("{}@{r}", self.id()),
            PkgRef::Registry {
                version: Some(v), ..
            } => format!("{}@{v}", self.id()),
            _ => self.id(),
        }
    }

    pub fn clone_url(&self) -> Option<String> {
        match self {
            PkgRef::Git {
                host, owner, repo, ..
            } => Some(format!("https://{host}/{owner}/{repo}.git")),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(s: &str) -> (String, String, String, String, Option<String>) {
        match PkgRef::parse(s).unwrap() {
            PkgRef::Git {
                host,
                owner,
                repo,
                subdir,
                rev,
            } => (host, owner, repo, subdir, rev),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses() {
        assert_eq!(git("owner/repo").2, "repo");
        assert_eq!(git("gh:o/r@v1.2").4.as_deref(), Some("v1.2"));
        let g = git("gh:modelcontextprotocol/servers//src/git@main");
        assert_eq!((g.3.as_str(), g.4.as_deref()), ("src/git", Some("main")));
        assert_eq!(git("https://github.com/o/r.git").2, "r");
        let g = git("https://github.com/o/r/tree/dev/pkg/a");
        assert_eq!((g.3.as_str(), g.4.as_deref()), ("pkg/a", Some("dev")));
        assert_eq!(git("gl:o/r").0, "gitlab.com");
        assert_eq!(
            PkgRef::parse("@Stripe/payments@1.0").unwrap(),
            PkgRef::Registry {
                ns: "stripe".into(),
                name: "payments".into(),
                version: Some("1.0".into())
            }
        );
        assert!(matches!(PkgRef::parse("./x").unwrap(), PkgRef::Local(_)));
        assert!(PkgRef::parse("o/r//../../etc").is_err());
        assert!(PkgRef::parse("ftp://x/y").is_err());
        assert_eq!(PkgRef::parse("gh:o/r//a/b").unwrap().id(), "gh:o/r//a/b");
    }
}
