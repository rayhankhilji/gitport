#!/usr/bin/env node
// npm shim for gitport: downloads the native binary matching this package version from GitHub
// releases on first run (verifying its sha256), caches it in ~/.gitport/bin/<version>/, then
// execs it with the same arguments. No postinstall scripts, no extra dependencies.
"use strict";
const { spawnSync, execFileSync } = require("node:child_process");
const crypto = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const REPO = "rayhankhilji/gitport";
const VERSION = require("../package.json").version;

function target() {
  const arch = { x64: "x86_64", arm64: "aarch64" }[process.arch];
  const plat = { linux: "unknown-linux-musl", darwin: "apple-darwin", win32: "pc-windows-msvc" }[process.platform];
  if (!arch || !plat) throw new Error(`gitport: unsupported platform ${process.platform}/${process.arch}`);
  return `${arch}-${plat}`;
}

async function download(url) {
  const res = await fetch(url, { redirect: "follow" });
  if (!res.ok) throw new Error(`gitport: download failed (${res.status}) ${url}`);
  return Buffer.from(await res.arrayBuffer());
}

async function ensureBinary() {
  if (process.env.GITPORT_BINARY) return process.env.GITPORT_BINARY;
  const home = process.env.GITPORT_HOME || path.join(os.homedir(), ".gitport");
  const dir = path.join(home, "bin", VERSION);
  const exe = path.join(dir, process.platform === "win32" ? "gitport.exe" : "gitport");
  if (fs.existsSync(exe)) return exe;
  const t = target();
  const base = `https://github.com/${REPO}/releases/download/v${VERSION}/gitport-${t}.tar.gz`;
  process.stderr.write(`gitport: downloading v${VERSION} for ${t}…\n`);
  const [tgz, sumText] = await Promise.all([download(base), download(`${base}.sha256`)]);
  const want = sumText.toString().trim().split(/\s+/)[0];
  const got = crypto.createHash("sha256").update(tgz).digest("hex");
  if (want !== got) throw new Error(`gitport: checksum mismatch for ${base} (want ${want}, got ${got})`);
  fs.mkdirSync(dir, { recursive: true });
  const tmp = path.join(dir, `dl-${process.pid}.tar.gz`);
  fs.writeFileSync(tmp, tgz);
  execFileSync("tar", ["xzf", tmp, "-C", dir]);
  fs.unlinkSync(tmp);
  if (process.platform !== "win32") fs.chmodSync(exe, 0o755);
  return exe;
}

ensureBinary()
  .then((exe) => {
    const r = spawnSync(exe, process.argv.slice(2), { stdio: "inherit" });
    if (r.error) throw r.error;
    process.exit(r.status === null ? 1 : r.status);
  })
  .catch((e) => {
    process.stderr.write(`${e.message}\n`);
    process.exit(1);
  });
