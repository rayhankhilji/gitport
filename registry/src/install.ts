// POSIX sh installer served at /install.sh.
import { GITHUB_REPO } from "./config";

export function installScript(repo = GITHUB_REPO): string {
  return `#!/bin/sh
# gitport installer: https://gitport.works/install.sh
#   curl -fsSL https://gitport.works/install.sh | sh
# Environment:
#   GITPORT_VERSION      release tag to install (default: latest)
#   GITPORT_INSTALL_DIR  install directory     (default: $HOME/.gitport/bin)
set -eu

REPO="${repo}"
VERSION="\${GITPORT_VERSION:-latest}"
BIN_DIR="\${GITPORT_INSTALL_DIR:-$HOME/.gitport/bin}"

say() { printf '%s\\n' "gitport: $*"; }
die() { printf '%s\\n' "gitport: error: $*" >&2; exit 1; }

case "$(uname -s)" in
  Linux) os="unknown-linux-musl" ;;
  Darwin) os="apple-darwin" ;;
  *) die "unsupported OS $(uname -s); build from source: https://github.com/$REPO" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch="x86_64" ;;
  aarch64 | arm64) arch="aarch64" ;;
  *) die "unsupported CPU $(uname -m); build from source: https://github.com/$REPO" ;;
esac
# Rosetta: prefer the native arm64 build on Apple Silicon.
if [ "$os" = "apple-darwin" ] && [ "$arch" = "x86_64" ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
  arch="aarch64"
fi
target="$arch-$os"
asset="gitport-$target.tar.gz"
if [ "$VERSION" = "latest" ]; then
  base="https://github.com/$REPO/releases/latest/download"
else
  base="https://github.com/$REPO/releases/download/$VERSION"
fi

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q --https-only -O "$2" "$1"; }
else
  die "need curl or wget"
fi
command -v tar >/dev/null 2>&1 || die "need tar"

tmp="$(mktemp -d 2>/dev/null || mktemp -d -t gitport)"
trap 'rm -rf "$tmp"' EXIT INT TERM

say "downloading $asset ($VERSION)"
fetch "$base/$asset" "$tmp/$asset" || die "download failed: $base/$asset"

if fetch "$base/$asset.sha256" "$tmp/$asset.sha256" 2>/dev/null; then
  want="$(cut -d ' ' -f 1 < "$tmp/$asset.sha256")"
  if command -v sha256sum >/dev/null 2>&1; then
    got="$(sha256sum "$tmp/$asset" | cut -d ' ' -f 1)"
  elif command -v shasum >/dev/null 2>&1; then
    got="$(shasum -a 256 "$tmp/$asset" | cut -d ' ' -f 1)"
  else
    got="$want"; say "no sha256 tool found; skipping checksum verification"
  fi
  [ "$got" = "$want" ] || die "checksum mismatch for $asset"
fi

tar -xzf "$tmp/$asset" -C "$tmp"
bin="$(find "$tmp" -type f -name gitport | head -n 1)"
[ -n "$bin" ] || die "archive did not contain a gitport binary"
mkdir -p "$BIN_DIR"
cp "$bin" "$BIN_DIR/gitport.tmp"
chmod 755 "$BIN_DIR/gitport.tmp"
mv -f "$BIN_DIR/gitport.tmp" "$BIN_DIR/gitport"
say "installed $BIN_DIR/gitport"

case ":$PATH:" in
  *":$BIN_DIR:"*) say "run: gitport add owner/repo" ;;
  *)
    case "\${SHELL:-}" in
      */zsh) rc="$HOME/.zshrc" ;;
      */bash) rc="$HOME/.bashrc" ;;
      */fish) rc="$HOME/.config/fish/config.fish" ;;
      *) rc="$HOME/.profile" ;;
    esac
    say "$BIN_DIR is not on your PATH. Add it with:"
    if [ "\${rc##*/}" = "config.fish" ]; then
      printf '\\n  fish_add_path %s\\n\\n' "$BIN_DIR"
    else
      printf '\\n  echo '"'"'export PATH="%s:$PATH"'"'"' >> %s\\n\\n' "$BIN_DIR" "$rc"
    fi
    say "then open a new terminal and run: gitport add owner/repo"
    ;;
esac
`;
}
