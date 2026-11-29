# Overlays

Curated `gitport.toml` manifests for popular repos that don't ship one yet (like Homebrew
formulae). Path = `<host>/<owner>/<repo>.toml` for a repo root, or
`<host>/<owner>/<repo>/<subdir>.toml` for a monorepo subdirectory.

Rules for contributions:
1. Least privilege: declare only the ports the tool actually needs.
2. Verify it: `GITPORT_OFFLINE=1 gitport add gh:<owner>/<repo>//<subdir>` must install and start.
3. If upstream adds its own gitport.toml, the overlay is ignored — delete it.
