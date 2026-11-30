# Agent clients

Each file teaches gitport how to wire MCP servers into one agent client. Adding a client is a
data-only pull request — no Rust needed. Users can also drop files into `~/.gitport/clients/`.

```toml
id = "my-agent"                  # used with --client my-agent
name = "My Agent"
format = "json"                  # json | jsonc | toml (json edits also tolerate comments)
servers_key = ["mcpServers"]     # path to the map of servers inside the config file
entry_extra = { type = "stdio" } # extra static fields added to every server entry
docs = "https://…"               # where the client documents its MCP config
[paths]
user = "~/.my-agent/mcp.json"    # or user_macos / user_linux / user_windows
project = ".my-agent/mcp.json"   # optional, relative to the project root
```

Path variables: `~`, `$XDG_CONFIG_HOME` (default `~/.config`), `$APPDATA` (Windows).
