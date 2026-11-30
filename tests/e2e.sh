#!/usr/bin/env sh
# End-to-end sandbox boundary test. Runs a hostile probe package and asserts every boundary.
# Usage: tests/e2e.sh [path-to-gitport]   (Linux: bwrap; macOS: seatbelt)
set -eu
G="${1:-$(pwd)/target/debug/gitport}"
W="$(mktemp -d)"
export GITPORT_HOME="$W/gphome" GITPORT_OFFLINE=1
mkdir -p "$W/pkg" "$W/ws" "$W/secret"
echo hello > "$W/ws/file.txt"
echo TOP-SECRET > "$W/secret/key"
cat > "$W/pkg/gitport.toml" <<TOML
schema = 1
[package]
name = "probe"
[run]
runtime = "shell"
command = ["sh", "./probe.sh"]
[ports]
read = ["\$WORKSPACE"]
net = ["example.com"]
env = ["PROBE_TOKEN"]
TOML
cat > "$W/pkg/probe.sh" <<SH
echo "ws=\$(cat "\$GITPORT_WORKSPACE/file.txt" 2>/dev/null || echo DENIED)"
echo "secret=\$(cat "$W/secret/key" 2>/dev/null || echo DENIED)"
touch "\$GITPORT_WORKSPACE/new" 2>/dev/null && echo "write=ALLOWED" || echo "write=DENIED"
echo "token=\${PROBE_TOKEN:-unset} other=\${OTHER_SECRET:-unset}"
echo "allowed=\$(curl -s -o /dev/null -w '%{http_code}' --max-time 15 https://example.com || true)"
echo "blocked=\$(curl -s -o /dev/null -w '%{http_connect}' --max-time 15 https://github.com || true)"
echo "nested_ns=\$(unshare -U true 2>/dev/null && echo ALLOWED || echo DENIED)"
echo "direct=\$(curl -s --noproxy '*' -o /dev/null -w '%{http_code}' --max-time 5 https://1.1.1.1 || true)"
SH
OUT="$(PROBE_TOKEN=tok OTHER_SECRET=leak "$G" run "$W/pkg" -w "$W/ws" --yes 2>/dev/null)"
echo "$OUT"
fail=0
check() { echo "$OUT" | grep -qx "$1" || { echo "FAIL: expected '$1'"; fail=1; }; }
check "ws=hello"
check "secret=DENIED"
check "write=DENIED"
check "token=tok other=unset"
check "allowed=200"
check "blocked=403"
check "direct=000"
check "nested_ns=DENIED"
rm -rf "$W"
[ "$fail" = 0 ] && echo "e2e: all sandbox boundaries hold" || exit 1
