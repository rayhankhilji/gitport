#!/usr/bin/env node
// Push every curated overlay in <gitport>/overlays to the registry.
//
//   overlays/<host>/<owner>/<repo>.toml            -> repo root   (subdir "")
//   overlays/<host>/<owner>/<repo>/<sub/dir>.toml  -> subdir "sub/dir"
//
// Usage:
//   ADMIN_TOKEN=... node scripts/sync-overlays.mjs [--dry-run] [--reindex] [overlays-dir]
// Env:
//   ADMIN_TOKEN            required (same value as the Worker secret)
//   GITPORT_REGISTRY_URL   default https://gitport.works (use http://localhost:8787 with wrangler dev)
import { readdir, readFile } from "node:fs/promises";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const dryRun = args.includes("--dry-run");
const reindex = args.includes("--reindex");
const dirArg = args.find((a) => !a.startsWith("--"));
const root = resolve(dirArg ?? join(dirname(fileURLToPath(import.meta.url)), "..", "..", "overlays"));
const base = (process.env.GITPORT_REGISTRY_URL ?? "https://gitport.works").replace(/\/+$/, "");
const token = process.env.ADMIN_TOKEN;

/** Map a path relative to the overlays dir to { host, owner, repo, subdir }, or null. */
export function overlayTarget(rel) {
  const parts = rel.split(sep).join("/").split("/");
  if (parts.length < 3 || !parts[parts.length - 1].endsWith(".toml")) return null;
  parts[parts.length - 1] = parts[parts.length - 1].slice(0, -".toml".length);
  const [host, owner, repo, ...sub] = parts;
  if (!host || !owner || !repo) return null;
  return { host, owner, repo, subdir: sub.join("/") };
}

async function* walk(dir) {
  let entries;
  try {
    entries = await readdir(dir, { withFileTypes: true });
  } catch (e) {
    if (e.code === "ENOENT") return;
    throw e;
  }
  for (const e of entries.sort((a, b) => a.name.localeCompare(b.name))) {
    if (e.name.startsWith(".")) continue;
    const p = join(dir, e.name);
    if (e.isDirectory()) yield* walk(p);
    else if (e.isFile() && e.name.endsWith(".toml")) yield p;
  }
}

async function main() {
  if (!token && !dryRun) {
    console.error("ADMIN_TOKEN is not set (use --dry-run to just list overlays)");
    process.exit(2);
  }
  let ok = 0;
  let failed = 0;
  for await (const file of walk(root)) {
    const target = overlayTarget(relative(root, file));
    if (!target) {
      console.warn(`skip ${relative(root, file)} (expected <host>/<owner>/<repo>[/<subdir>].toml)`);
      continue;
    }
    const label = `${target.host}/${target.owner}/${target.repo}${target.subdir ? `//${target.subdir}` : ""}`;
    if (dryRun) {
      console.log(`would push ${label}`);
      ok++;
      continue;
    }
    const toml = await readFile(file, "utf8");
    const res = await fetch(`${base}/api/v1/admin/overlays`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
      body: JSON.stringify({ ...target, toml, reindex }),
    });
    const body = await res.json().catch(() => ({}));
    if (res.ok) {
      ok++;
      const warn = body.warnings?.length ? ` (warnings: ${body.warnings.join("; ")})` : "";
      const ri = body.reindex ? (body.reindex.ok ? " reindexed" : ` reindex failed: ${body.reindex.error}`) : "";
      console.log(`ok   ${label}${ri}${warn}`);
    } else {
      failed++;
      console.error(`FAIL ${label}: HTTP ${res.status} ${body.error ?? ""}${body.errors ? ` - ${body.errors.join("; ")}` : ""}`);
    }
  }
  console.log(`${ok} overlay(s) ${dryRun ? "found" : "pushed"}, ${failed} failed (from ${root})`);
  if (failed) process.exit(1);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
