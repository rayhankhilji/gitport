# @gitport/cli

`npx @gitport/cli add owner/repo` installs any Git repo (MCP server, CLI, agent workflow) into an
OS sandbox with declared permission "ports", then wires it into Claude Code, Cursor, VS Code and more.

This package is a tiny launcher: on first run it downloads the native `gitport` binary for your
platform from GitHub releases (sha256-verified) into `~/.gitport/bin/`. See https://gitport.works.
