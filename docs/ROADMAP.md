# Roadmap

## v0.1 — the wedge (this release)
- [x] `gitport.toml` spec + conformance fixtures
- [x] CLI: add / run / mount / list / remove / info / explain / init / validate / publish / search / clients / secret / doctor
- [x] Sandboxes: bubblewrap (enforced egress allowlist), Seatbelt, Docker/Podman, wasmtime
- [x] Pinned installs, manifest tamper check, OS keychain secrets
- [x] Data-driven wiring for 10 agent clients
- [x] Curated overlays (official git/time/fetch MCP servers)
- [x] `gitport mcp` with grade-based policy for agent-initiated installs
- [x] gitport.works registry: API, search, crawler, package pages, install.sh
- [x] Release pipeline: static binaries, npm launcher, crates.io

## v0.2 — hardening and reach
- [ ] Verify Seatbelt profile across macOS versions; narrow `mach-lookup` to a known list
- [x] seccomp filter for bwrap (49 syscalls: ptrace, mount, bpf, keyctl, unshare, io_uring, kernel modules…)
- [ ] Landlock fallback when user namespaces are disabled
- [ ] CPU/memory limits (cgroups / `ulimit`)
- [ ] `http` transport MCP servers (sandboxed port forwarding)
- [x] JSONC support for client configs: surgical edits that keep comments and formatting; Zed client added
- [ ] Many more clients and overlays (community PRs)
- [x] `gitport update` / `outdated` with diffed port changes ("this update now wants network")
- [x] Docker backend verified on Linux (fs, env, egress allowlist via socket bridge, zero capabilities)
- [ ] Remote: verify boat.dev + agent37 adapters with real keys in CI; add E2B, Daytona, Cloudflare Sandbox; stdio MCP over SSH

## v0.3 — trust
- [ ] Signed manifests (Sigstore / GitHub OIDC attestations) and verified-publisher badges
- [ ] Static audit in the registry: detect `postinstall` scripts, network calls, obfuscation
- [ ] Runtime telemetry opt-in: "this tool actually used: api.github.com" → suggest tighter ports
- [ ] Org policy files (allowed grades, required signatures) for teams

## v0.4 — agent-to-agent handoffs ("porting" state)
- [ ] `gitport snapshot` → bundle of workspace diff + tool state + manifest lock, content-addressed and signed
- [ ] `gitport port <bundle> --to <agent>`: resume on another agent/machine with the same ports
- [ ] Firecracker / microVM backend for untrusted bundles
