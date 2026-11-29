// D1 data access. All SQL lives here.
import type { Grade, RiskCode } from "./manifest";

export interface PackageRow {
  id: string;
  subdir: string;
  host: string;
  owner: string;
  repo: string;
  name: string;
  namespace: string;
  kind: string;
  version: string | null;
  description: string;
  license: string | null;
  keywords: string;
  commit_sha: string;
  manifest_sha256: string;
  manifest: string;
  manifest_toml: string;
  risk_score: number;
  risk_grade: string;
  risk_reasons: string;
  stars: number;
  source: "manifest" | "overlay";
  indexed_at: string;
}

/** Package object as defined in SPEC §7. */
export interface PackageJson {
  id: string;
  host: string;
  owner: string;
  repo: string;
  subdir: string;
  name: string;
  namespace: string;
  kind: string;
  version: string | null;
  description: string;
  license: string | null;
  keywords: string[];
  commit: string;
  manifest_sha256: string;
  manifest: unknown;
  risk: { score: number; grade: Grade; reasons: RiskCode[] };
  stars: number;
  indexed_at: string;
  source: "manifest" | "overlay";
}

export function toPackageJson(r: PackageRow): PackageJson {
  return {
    id: r.id,
    host: r.host,
    owner: r.owner,
    repo: r.repo,
    subdir: r.subdir,
    name: r.name,
    namespace: r.namespace,
    kind: r.kind,
    version: r.version,
    description: r.description,
    license: r.license,
    keywords: JSON.parse(r.keywords) as string[],
    commit: r.commit_sha,
    manifest_sha256: r.manifest_sha256,
    manifest: JSON.parse(r.manifest),
    risk: { score: r.risk_score, grade: r.risk_grade as Grade, reasons: JSON.parse(r.risk_reasons) as RiskCode[] },
    stars: r.stars,
    indexed_at: r.indexed_at,
    source: r.source,
  };
}

const COLS =
  "id, subdir, host, owner, repo, name, namespace, kind, version, description, license, keywords, commit_sha, manifest_sha256, manifest, manifest_toml, risk_score, risk_grade, risk_reasons, stars, source, indexed_at";

export async function getPackage(db: D1Database, id: string, subdir: string): Promise<PackageRow | null> {
  return db.prepare(`SELECT ${COLS} FROM packages WHERE id = ? AND subdir = ?`).bind(id, subdir).first<PackageRow>();
}

export async function listRepoPackages(db: D1Database, id: string): Promise<PackageRow[]> {
  const r = await db.prepare(`SELECT ${COLS} FROM packages WHERE id = ? ORDER BY subdir`).bind(id).all<PackageRow>();
  return r.results;
}

/** @ns/name → package. Prefers the repo root, then the most-starred repo. */
export async function resolveName(db: D1Database, ns: string, name: string): Promise<PackageRow | null> {
  return db
    .prepare(`SELECT ${COLS} FROM packages WHERE namespace = ? AND name = ? ORDER BY (subdir = '') DESC, stars DESC, indexed_at DESC LIMIT 1`)
    .bind(`@${ns.toLowerCase()}`, name)
    .first<PackageRow>();
}

export async function upsertPackage(db: D1Database, p: PackageRow): Promise<void> {
  await db
    .prepare(
      `INSERT INTO packages (${COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT (id, subdir) DO UPDATE SET
         host = excluded.host, owner = excluded.owner, repo = excluded.repo, name = excluded.name,
         namespace = excluded.namespace, kind = excluded.kind, version = excluded.version,
         description = excluded.description, license = excluded.license, keywords = excluded.keywords,
         commit_sha = excluded.commit_sha, manifest_sha256 = excluded.manifest_sha256,
         manifest = excluded.manifest, manifest_toml = excluded.manifest_toml,
         risk_score = excluded.risk_score, risk_grade = excluded.risk_grade, risk_reasons = excluded.risk_reasons,
         stars = excluded.stars, source = excluded.source, indexed_at = excluded.indexed_at`,
    )
    .bind(
      p.id, p.subdir, p.host, p.owner, p.repo, p.name, p.namespace, p.kind, p.version, p.description, p.license,
      p.keywords, p.commit_sha, p.manifest_sha256, p.manifest, p.manifest_toml, p.risk_score, p.risk_grade,
      p.risk_reasons, p.stars, p.source, p.indexed_at,
    )
    .run();
}

export async function deletePackage(db: D1Database, id: string, subdir: string): Promise<void> {
  await db.prepare("DELETE FROM packages WHERE id = ? AND subdir = ?").bind(id, subdir).run();
}

export async function recentPackages(db: D1Database, limit: number): Promise<PackageRow[]> {
  const r = await db.prepare(`SELECT ${COLS} FROM packages ORDER BY indexed_at DESC LIMIT ?`).bind(limit).all<PackageRow>();
  return r.results;
}

export async function stalePackages(db: D1Database, limit: number): Promise<{ owner: string; repo: string; subdir: string }[]> {
  const r = await db
    .prepare(`SELECT owner, repo, subdir FROM packages ORDER BY indexed_at ASC LIMIT ?`)
    .bind(limit)
    .all<{ owner: string; repo: string; subdir: string }>();
  return r.results;
}

/** Turn free text into a safe FTS5 query: each word becomes a quoted prefix term (implicit AND). */
export function ftsQuery(q: string): string | null {
  const terms = q
    .toLowerCase()
    .split(/[^\p{L}\p{N}_-]+/u)
    .map((t) => t.replace(/^-+|-+$/g, ""))
    .filter(Boolean)
    .slice(0, 8);
  return terms.length ? terms.map((t) => `"${t}"*`).join(" ") : null;
}

export async function searchPackages(db: D1Database, q: string, kind: string | null, limit: number): Promise<PackageRow[]> {
  const fts = ftsQuery(q);
  const prefixed = COLS.split(", ").map((c) => `p.${c}`).join(", ");
  if (!fts) {
    const sql = `SELECT ${prefixed} FROM packages p ${kind ? "WHERE p.kind = ?" : ""} ORDER BY p.stars DESC, p.indexed_at DESC LIMIT ?`;
    const stmt = kind ? db.prepare(sql).bind(kind, limit) : db.prepare(sql).bind(limit);
    return (await stmt.all<PackageRow>()).results;
  }
  const sql = `SELECT ${prefixed} FROM packages_fts f JOIN packages p ON p.pk = f.rowid
     WHERE packages_fts MATCH ? ${kind ? "AND p.kind = ?" : ""}
     ORDER BY bm25(packages_fts, 10.0, 2.0, 4.0, 3.0, 5.0), p.stars DESC LIMIT ?`;
  const stmt = kind ? db.prepare(sql).bind(fts, kind, limit) : db.prepare(sql).bind(fts, limit);
  return (await stmt.all<PackageRow>()).results;
}

// ---------------------------------------------------------------- overlays

export async function getOverlay(db: D1Database, host: string, owner: string, repo: string, subdir: string): Promise<string | null> {
  const r = await db
    .prepare("SELECT toml FROM overlays WHERE host = ? AND owner = ? AND repo = ? AND subdir = ?")
    .bind(host.toLowerCase(), owner.toLowerCase(), repo.toLowerCase(), subdir)
    .first<{ toml: string }>();
  return r?.toml ?? null;
}

export async function putOverlay(db: D1Database, host: string, owner: string, repo: string, subdir: string, toml: string): Promise<void> {
  await db
    .prepare(
      `INSERT INTO overlays (host, owner, repo, subdir, toml, updated_at) VALUES (?, ?, ?, ?, ?, ?)
       ON CONFLICT (host, owner, repo, subdir) DO UPDATE SET toml = excluded.toml, updated_at = excluded.updated_at`,
    )
    .bind(host.toLowerCase(), owner.toLowerCase(), repo.toLowerCase(), subdir, toml, new Date().toISOString())
    .run();
}

// ---------------------------------------------------------------- rate limits

/**
 * Fixed-window counter. Atomically increments `key` and returns true if the
 * request is within `limit` per `windowSec`.
 */
export async function hitRateLimit(db: D1Database, key: string, limit: number, windowSec: number, now = Date.now()): Promise<boolean> {
  const t = Math.floor(now / 1000);
  const expired = t - windowSec;
  const r = await db
    .prepare(
      `INSERT INTO rate_limits (key, window_start, count) VALUES (?1, ?2, 1)
       ON CONFLICT (key) DO UPDATE SET
         count = CASE WHEN window_start <= ?3 THEN 1 ELSE count + 1 END,
         window_start = CASE WHEN window_start <= ?3 THEN ?2 ELSE window_start END
       RETURNING count`,
    )
    .bind(key, t, expired)
    .first<{ count: number }>();
  return (r?.count ?? 1) <= limit;
}

export async function pruneRateLimits(db: D1Database, olderThanSec: number, now = Date.now()): Promise<void> {
  await db.prepare("DELETE FROM rate_limits WHERE window_start < ?").bind(Math.floor(now / 1000) - olderThanSec).run();
}

// ---------------------------------------------------------------- meta

export async function getMeta(db: D1Database, key: string): Promise<string | null> {
  return (await db.prepare("SELECT value FROM meta WHERE key = ?").bind(key).first<{ value: string }>())?.value ?? null;
}

export async function setMeta(db: D1Database, key: string, value: string): Promise<void> {
  await db
    .prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
    .bind(key, value)
    .run();
}
