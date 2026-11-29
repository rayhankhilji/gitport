# gitport specification (v1)

This document is normative for the `gitport` CLI and the `gitport.works` registry.
Both implementations MUST agree on the fixtures in `spec/fixtures/`.

## 1. The manifest: `gitport.toml`

A repository becomes a gitport package by putting `gitport.toml` at its root
(or at the root of a subdirectory, for monorepos).

```toml
schema = 1                     # required; manifest schema version

[package]
name = "github-mcp"            # required; ^[a-z0-9][a-z0-9-]{0,63}$
version = "0.3.1"              # optional; semver. If absent the git commit is the version.
description = "GitHub tools for agents"
kind = "mcp-server"            # mcp-server | cli | workflow | skill   (default: cli)
license = "MIT"
homepage = "https://example.com"
keywords = ["github", "git"]   # max 10

[run]
runtime = "node"               # node | python | rust | go | binary | docker | wasm | shell
command = ["node", "dist/index.js"]   # required; argv. Relative paths resolve against the package dir.
transport = "stdio"            # stdio | http      (mcp-server only; default stdio)
port = 8080                    # required when transport = "http"
cwd = "."                      # working dir, relative to package dir (default ".")
env = { LOG_LEVEL = "info" }   # static, non-secret environment

[install]
steps = [["npm", "ci"], ["npm", "run", "build"]]   # argv list, run in order inside the sandbox
net = ["registry.npmjs.org"]   # network allowed during install only (defaults per runtime, §4)

[ports]                        # everything not listed here is DENIED
net = ["api.github.com"]       # network at run time (§2)
read = ["$WORKSPACE"]          # readable paths (§3)
write = []                     # writable paths (§3)
env = ["GITHUB_TOKEN"]         # host env vars / secrets passed in
exec = ["git"]                 # informational: external binaries the tool invokes

[secrets.GITHUB_TOKEN]         # metadata for entries in ports.env
description = "GitHub token with `repo` scope"
required = true
url = "https://github.com/settings/tokens"
```

Unknown keys are a validation **warning**, not an error. Forward compatibility comes
from `schema`. A client that sees `schema` greater than it supports MUST refuse to run the package.

## 2. Network ports

Each entry in `ports.net` / `install.net` is one of:

| Form | Meaning |
|---|---|
| `api.github.com` | exact host, any port |
| `api.github.com:443` | exact host and port |
| `*.github.com` | any subdomain (not the apex) |
| `*` | unrestricted network |

An empty list means **no network**. How strictly this is enforced depends on the backend
(see docs/ARCHITECTURE.md, "Enforcement matrix"). Allowlists are enforced through a
filtering proxy that gitport owns. Where the backend can block every other egress path (bwrap
`--unshare-net` plus a socket bridge, or Seatbelt allowing only the proxy port), enforcement is real.

## 3. Filesystem ports and variables

Paths may use these variables:

| Var | Meaning |
|---|---|
| `$WORKSPACE` | the directory the user mounts (`gitport mount pkg ./dir`, or the cwd of `gitport run`) |
| `$PKG` | the package's own checkout (always readable, never writable) |
| `$HOME` | the user's real home. Requesting it raises risk sharply. |
| `$TMP` | a per-run private temp dir (always writable, implicit) |

Paths may also be relative to `$WORKSPACE` (`./src` = `$WORKSPACE/src`) or absolute.
Every tool also gets a private writable `$HOME` (its *state dir*) that is not the user's home.

## 4. Runtime defaults

| runtime | inferred from | default install | default install.net |
|---|---|---|---|
| node | `package.json` | `npm ci` (or `npm install` with no lockfile); then `npm run build` if a build script exists | `registry.npmjs.org` |
| python | `pyproject.toml` / `requirements.txt` | `uv sync` if uv exists, else `python3 -m venv .venv && pip install .` | `pypi.org`, `files.pythonhosted.org` |
| rust | `Cargo.toml` | `cargo build --release` | `index.crates.io`, `static.crates.io` |
| go | `go.mod` | `go build -o .gitport/bin/` | `proxy.golang.org`, `sum.golang.org` |
| docker | `Dockerfile` | `docker build` | n/a |
| wasm | `*.wasm` + manifest | none | none |

When a repo has **no manifest**, gitport looks for a curated **overlay**
(`overlays/<host>/<owner>/<repo>.toml` in the registry). Failing that, it **infers** one from the
files above. Inferred manifests get `ports.read = ["$WORKSPACE"]` and **no** network, and are flagged
`inferred` (+15 risk). The user must widen ports explicitly.

## 5. Package references

| Syntax | Resolves to |
|---|---|
| `gh:owner/repo` / `owner/repo` / `https://github.com/owner/repo` | GitHub repo, default branch |
| `gl:owner/repo` | GitLab repo |
| `…//sub/dir` | subdirectory inside the repo (monorepos), e.g. `gh:org/servers//src/git` |
| `…@ref` | branch, tag or commit SHA, e.g. `gh:org/tool@v1.2.0` |
| `@ns/name[@version]` | registry lookup on gitport.works. `@ns` is the GitHub owner. |
| `./path` or `/abs/path` | local directory |

**Namespaces are not claimable in v1.** `@stripe/payments` means "the package named `payments` in a repo
owned by GitHub user/org `stripe`", so a namespace can't be spoofed without owning the GitHub account.

Every install is pinned to a full commit SHA and a SHA-256 of the manifest
in `~/.gitport/installed.toml`.

## 6. Risk score

Computed identically by the CLI and the registry. Points add up:

| Rule | Points | Code |
|---|---|---|
| `ports.net` contains `*` | 40 | `net-unrestricted` |
| each `ports.net` entry other than `*` (max 20 total) | 5 | `net-host` |
| a `ports.read` entry is exactly `$HOME`, `$HOME/`, `~`, `~/` or `/` | 40 | `read-home` |
| any `ports.read`/`write` entry has path segment(s) `.ssh`, `.aws`, `.gnupg`, `.config/gh`, `.kube`, `.docker`, `.netrc` or `.env` (counted once) | 50 | `credential-path` |
| a `ports.write` entry is `$WORKSPACE`, starts with `$WORKSPACE/`, or is relative (counted once) | 10 | `write-workspace` |
| a `ports.write` entry is exactly `$HOME`, `$HOME/`, `~`, `~/` or `/` | 40 | `write-home` |
| each `ports.env` entry (max 20 total) | 5 | `env-secret` |
| runtime is `binary` or `docker` (opaque) | 10 | `opaque-runtime` |
| `install.net` contains `*` | 10 | `install-net-unrestricted` |
| manifest was inferred (no gitport.toml, no overlay) | 15 | `inferred` |

Grade: **A** 0–9, **B** 10–24, **C** 25–44, **D** 45–69, **F** ≥70.

`spec/fixtures/*.toml` each have a sibling `*.expected.json`:
`{ "valid": bool, "score": n, "grade": "A", "reasons": ["code", ...] }`. Reasons are deduplicated
and sorted alphabetically. When `valid` is false, only `valid` is compared.

Validation errors: missing/unsupported `schema` (must be 1), missing or malformed `package.name`,
empty `run.command`, unknown `kind`/`runtime`/`transport` value, `transport = "http"` without `port`,
malformed `ports.net` entry, a `ports.env` name that is not `^[A-Z_][A-Z0-9_]*$`.

## 7. Registry API (gitport.works)

All responses are JSON. Base: `https://gitport.works/api/v1`.

| Method & path | Purpose |
|---|---|
| `GET /packages/:host/:owner/:repo` | latest indexed package (`?subdir=` for monorepos) |
| `GET /resolve/@:ns/:name` | → `{ host, owner, repo, subdir, commit }` |
| `GET /search?q=&kind=&limit=` | full-text search |
| `GET /overlays/:host/:owner/:repo` | curated overlay manifest (TOML text), 404 if none |
| `POST /reindex` `{ "repo": "gh:owner/repo" }` | ask the registry to (re)fetch and index a repo; rate-limited |

Package object:

```json
{
  "id": "gh:owner/repo", "host": "github.com", "owner": "owner", "repo": "repo", "subdir": "",
  "name": "github-mcp", "namespace": "@owner", "kind": "mcp-server", "version": "0.3.1",
  "description": "…", "license": "MIT", "keywords": [], "commit": "<sha>",
  "manifest_sha256": "<hex>", "manifest": { … parsed manifest … },
  "risk": { "score": 20, "grade": "B", "reasons": ["env-secret", "net-host"] },
  "stars": 123, "indexed_at": "2026-11-29T00:00:00Z", "source": "manifest" | "overlay"
}
```

HTML pages: `/` (search), `/:owner/:repo` (package page with ports, risk, install commands).

## 8. Agent clients

Agent clients (Claude Code, Cursor, …) are **data**, not code. See `clients/*.toml`:

```toml
id = "cursor"
name = "Cursor"
format = "json"                 # json | toml
servers_key = ["mcpServers"]    # path to the server map in the config file
entry_extra = { }               # extra static fields per server entry (e.g. { type = "stdio" })
[paths]
user = "~/.cursor/mcp.json"     # optional per-OS overrides: user_macos, user_linux, user_windows
project = ".cursor/mcp.json"
```

Each wired entry is `{ command = "<abs path to gitport>", args = ["run", "<name>"] }` plus
`entry_extra`. Secrets are **never** written into client configs; gitport injects them at run time
from the OS keychain.
