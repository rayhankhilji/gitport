# gitport architecture

## Big picture

```
 agent (Claude Code, Cursor, …)
   │ spawns MCP server from its config:  gitport run <name>
   ▼
 gitport CLI ── reads ~/.gitport/installed.toml (pinned commit + manifest sha256)
   │            resolves secrets (OS keychain), builds a sandbox Spec
   │            starts the egress proxy (host allowlist) if ports.net is a list
   ▼
 sandbox backend (bwrap │ seatbelt │ docker │ wasmtime │ remote)
   └─ tool process: sees only $PKG (ro), its private $HOME, declared read/write paths,
      declared env vars, and network only through gitport's proxy

 gitport.works (Cloudflare Worker + D1) ── metadata only: manifests, hashes, risk grades,
                                            overlays, search. Never runs code.
```

Compute always runs on the user's hardware (or the user's own cloud account), so hosting the
registry costs almost nothing.

## Lifecycle

1. **Resolve.** `PkgRef::parse` → `git ls-remote` resolves branch/tag to a commit SHA.
2. **Fetch.** Shallow-fetch exactly that commit into `~/.gitport/store/<host>/<owner>/<repo>/<sha>`
   and delete `.git`. Checkouts are content-addressed by commit and shared.
3. **Manifest.** In-repo `gitport.toml` > overlay (registry, then the copy embedded in the binary)
   > inference. Inferred manifests are deny-by-default and score +15 risk.
4. **Approve.** Show ports + risk; the user approves, optionally adding grants
   (`--allow-net` …) or removing writes (`--read-only`).
5. **Install.** Install steps run *in the sandbox* with the package dir writable and network
   limited to `install.net` (e.g. only `registry.npmjs.org`). Then the tree is made read-only and
   a marker records the manifest hash.
6. **Record.** The approved manifest text is saved to `~/.gitport/pkgs/<name>/manifest.toml`; its
   sha256 is recorded. Every `run` re-verifies it, so a modified manifest can't silently widen
   ports.
7. **Wire.** Each agent client's config gets `{command: <abs gitport>, args: ["run", name]}`.
   Clients are data files (`clients/*.toml`); existing entries not created by gitport are never
   overwritten without `--force`, and a `.gitport.bak` backup is kept.
8. **Run.** Build `Spec` → pick backend → start proxy if needed → spawn with inherited stdio, so
   MCP JSON-RPC flows straight through.

## Network enforcement

`ports.net` = `[]` → no network at all. `["*"]` → unrestricted. A host list → gitport runs a
filtering HTTP CONNECT proxy (`src/net.rs`) and sets `HTTP(S)_PROXY` (+ `NODE_USE_ENV_PROXY=1`).
The proxy resolves DNS on the host, checks the host rule, and chains through the user's own
upstream proxy if one is configured.

What makes this a real boundary rather than a hint:

- **bwrap:** the tool runs with `--unshare-net` (only loopback). gitport's proxy listens on a
  unix socket bound into the sandbox; `gitport __shim` inside the sandbox forwards
  `127.0.0.1:18080` to that socket. There is no other route out.
- **Seatbelt:** the profile allows `network-outbound` only to `localhost:<proxy port>`.
- **Docker on Linux:** `--network none` plus the same socket bridge.

## Enforcement matrix

| backend  | filesystem | network none | network allowlist | notes |
|----------|-----------|--------------|-------------------|-------|
| bwrap    | enforced  | enforced     | enforced          | user/pid/ipc/uts/net namespaces, seccomp deny list (EPERM), `--new-session`, `--die-with-parent` |
| seatbelt | enforced  | enforced     | enforced          | deny-default SBPL; system paths readable; `mach-lookup` allowed broadly (tighten in v0.2) |
| docker   | enforced  | enforced     | Linux: enforced; else advisory | `--cap-drop=ALL`, `no-new-privileges`, pids limit, runs as your uid |
| wasm     | enforced (read-only not distinguished) | enforced | unsupported | wasmtime CLI, WASI preopens |
| none     | **not sandboxed** | – | – | requires `--unsafe-no-sandbox` |

## Threat model (v1)

Protects against a tool that **reads secrets** (`~/.ssh`, `~/.aws`, `.env` outside the workspace),
**exfiltrates** to undeclared hosts, **modifies files** outside declared write paths, or
**reads env vars** it didn't declare. Protects against an agent **installing risky tools on its
own** (`gitport mcp` refuses anything above `agent_max_grade`, default B, and inferred manifests).

Not yet covered: kernel exploits (use the Docker or remote backend for untrusted code; Firecracker
is on the roadmap), data exfiltration *to an allowed host*, and resource exhaustion (Docker sets a
pids limit; others don't yet). On bwrap, a seccomp deny list blocks 49 high-risk syscalls
(ptrace, mount APIs, bpf, keyctl, unshare/setns, io_uring, kernel modules, clock changes, x32 and
foreign-arch syscalls); `GITPORT_SECCOMP=off` disables it for debugging.

## Risk score

Identical rules in Rust (`src/manifest.rs`) and TypeScript (`registry/src/manifest.ts`); both run
`spec/fixtures` in CI so they can't drift.

## Code map

| File | Responsibility |
|---|---|
| `src/manifest.rs` | parse, validate, risk |
| `src/refs.rs`, `src/fetch.rs` | references, pinned fetch, manifest selection |
| `src/infer.rs` | runtime defaults, inference |
| `src/sandbox/*` | Spec builder + backends |
| `src/net.rs` | host rules, egress proxy, in-sandbox shim |
| `src/ops.rs` | install / record / run (shared by CLI and MCP server) |
| `src/clients.rs` | data-driven agent client wiring |
| `src/jsonc.rs` | byte-preserving JSON/JSONC member upsert/remove |
| `src/secrets.rs` | OS keychain with 0600 file fallback |
| `src/mcp.rs` | `gitport mcp` server |
| `src/remote.rs` | remote sandbox providers |
| `registry/` | gitport.works Worker, D1 schema, crawler, HTML pages |
