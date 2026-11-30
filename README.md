# gitport

**Install and run any Git repo as a sandboxed tool for AI agents.**
`brew` + `docker`, built for agents. Registry at [gitport.works](https://gitport.works).

```bash
gitport add gh:modelcontextprotocol/servers//src/git
```

That one command:

1. pins the repo to an exact commit,
2. reads its `gitport.toml` (or a curated overlay, or infers one),
3. shows you exactly what it can touch, its **ports**, plus a risk grade (A–F),
4. installs it **inside the sandbox** (network limited to the package registry),
5. stores any API keys in your OS keychain,
6. wires it into Claude Code, Cursor, VS Code, Codex, Windsurf, Zed, Gemini CLI, … as an MCP server,
   editing their config surgically so your comments and formatting survive.

When your agent starts the tool, it runs `gitport run <name>`, which spawns it in an OS sandbox
that can see **only** what it declared:

```
mcp-server-git (gh:modelcontextprotocol/servers//src/git@b502fd9fc711)  [B]  risk score 10
  kind mcp-server · runtime python · runs `.venv/bin/mcp-server-git`

  network       none
  read          $WORKSPACE
  write         $WORKSPACE
  secrets/env   none
  install       python3 -m venv .venv && .venv/bin/pip install .  (network: pypi.org, files.pythonhosted.org)
```

## Install

```bash
curl -fsSL https://gitport.works/install.sh | sh     # macOS / Linux
npx @gitport/cli add owner/repo                       # or via npm, no install
cargo install gitport                                 # or from source
```

## Commands

| Command | What it does |
|---|---|
| `gitport add <ref>` | install + approve ports + wire into agent clients (`--client cursor`, `--project`) |
| `gitport run <name\|ref> [-- args]` | run inside the sandbox (workspace = cwd, or `-w dir`) |
| `gitport mount <ref> <dir>` | run with `<dir>` as the workspace |
| `gitport info <ref>` | ports, risk and install steps, without installing |
| `gitport explain <ref>` | print the exact `bwrap` command / Seatbelt profile used |
| `gitport list` / `remove <name>` | manage installs (remove also un-wires clients) |
| `gitport outdated` / `update [name]` | check upstream; updates that ask for new ports show a diff and need re-approval |
| `gitport secret set NAME` | store a secret in the OS keychain |
| `gitport init` / `validate` | write and check a `gitport.toml` for your own repo |
| `gitport publish` | ask gitport.works to index your repo |
| `gitport search <q>` | search the registry |
| `gitport clients` / `doctor` | supported agent clients; sandbox backends available here |
| `gitport mcp` | gitport itself as an MCP server: agents can search/inspect/install/run tools |

References: `owner/repo`, `gh:owner/repo@v1.2`, `gh:org/monorepo//sub/dir`, `@owner/name`
(registry), GitHub URLs, or `./local/path`.

Permission flags on `add`/`run`: `--allow-net HOST`, `--read PATH`, `--write PATH`,
`--allow-env NAME`, `--read-only`.

## Make your repo a gitport package

```bash
gitport init        # writes an inferred gitport.toml for you to edit
gitport validate
gitport publish     # gitport.works/<owner>/<repo> goes live
```

```toml
schema = 1
[package]
name = "github-mcp"
kind = "mcp-server"
[run]
runtime = "node"
command = ["node", "dist/index.js"]
[ports]
net = ["api.github.com"]
read = ["$WORKSPACE"]
env = ["GITHUB_TOKEN"]
[secrets.GITHUB_TOKEN]
description = "GitHub token with repo scope"
required = true
```

Full spec: [docs/SPEC.md](docs/SPEC.md).

## Sandboxes

| Backend | Where | Filesystem | Network allowlist |
|---|---|---|---|
| Bubblewrap | Linux | enforced | enforced (isolated netns + socket bridge to gitport's proxy) |
| Seatbelt | macOS | enforced | enforced (only the proxy port is reachable) |
| Docker / Podman | anywhere | enforced | enforced on Linux, advisory on macOS/Windows |
| wasmtime | anywhere (WASI modules) | enforced | none or all only |
| boat.dev, agent37 *(experimental)* | your cloud account | separate machine | n/a |

Details and threat model: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Roadmap:
[docs/ROADMAP.md](docs/ROADMAP.md). Setting up the domain, npm, crates.io and Cloudflare:
[docs/SETUP.md](docs/SETUP.md).

## Repository layout

```
src/            Rust CLI (sandbox backends in src/sandbox/)
docs/           SPEC, ARCHITECTURE, ROADMAP, SETUP
spec/fixtures/  conformance fixtures shared by the CLI and the registry
clients/        agent client definitions (data only; PRs welcome)
overlays/       curated manifests for popular repos without gitport.toml
registry/       gitport.works: Cloudflare Worker + D1
npm/            @gitport/cli launcher
tests/e2e.sh    sandbox boundary test (runs in CI on Linux and macOS)
```

## License

MIT OR Apache-2.0
