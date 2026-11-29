// JSON API handlers (SPEC §7).
import {
  getOverlay,
  getPackage,
  hitRateLimit,
  listRepoPackages,
  putOverlay,
  resolveName,
  searchPackages,
  toPackageJson,
} from "./db";
import { HttpError, type Env } from "./env";
import { indexRepo } from "./indexer";
import { KINDS, parseManifest, sha256Hex } from "./manifest";
import { isValidOwner, isValidRepo, normalizeSubdir, packageId, parseRef, RefError } from "./refs";
import type { Params } from "./router";

export const RATE_REPO = { limit: 1, windowSec: 60 };
export const RATE_IP = { limit: 30, windowSec: 3600 };

const CORS = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
  "Access-Control-Allow-Headers": "Content-Type, Authorization",
  "Access-Control-Max-Age": "86400",
};

export function json(body: unknown, status = 200, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body, null, 2), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", ...CORS, ...extra },
  });
}

export function apiError(e: HttpError): Response {
  const extra: Record<string, string> = e.status === 429 ? { "Retry-After": String(e.details?.retry_after ?? 60) } : {};
  return json({ error: e.message, ...e.details }, e.status, extra);
}

export function preflight(): Response {
  return new Response(null, { status: 204, headers: CORS });
}

const cached = { "Cache-Control": "public, max-age=60" };

function githubOnly(host: string): void {
  if (host.toLowerCase() !== "github.com") throw new HttpError(404, `host "${host}" is not indexed; v1 indexes github.com only`);
}

function repoParams(p: Params): { owner: string; repo: string } {
  const owner = p.owner ?? "";
  const repo = p.repo ?? "";
  if (!isValidOwner(owner) || !isValidRepo(repo)) throw new HttpError(400, "malformed owner/repo");
  return { owner, repo };
}

function subdirParam(url: URL): string {
  try {
    return normalizeSubdir(url.searchParams.get("subdir"));
  } catch (e) {
    throw new HttpError(400, (e as Error).message);
  }
}

export async function getPackageApi(env: Env, p: Params, url: URL): Promise<Response> {
  githubOnly(p.host ?? "");
  const { owner, repo } = repoParams(p);
  const subdir = subdirParam(url);
  const row = await getPackage(env.DB, packageId(owner, repo), subdir);
  if (!row) {
    const others = subdir === "" ? await listRepoPackages(env.DB, packageId(owner, repo)) : [];
    throw new HttpError(404, `${owner}/${repo}${subdir ? `//${subdir}` : ""} is not indexed`, {
      hint: `POST /api/v1/reindex {"repo":"gh:${owner}/${repo}"${subdir ? `,"subdir":"${subdir}"` : ""}}`,
      ...(others.length ? { subdirs: others.map((o) => o.subdir) } : {}),
    });
  }
  return json(toPackageJson(row), 200, cached);
}

export async function resolveApi(env: Env, p: Params): Promise<Response> {
  const ns = (p.ns ?? "").toLowerCase();
  const [name = "", version] = (p.name ?? "").split("@", 2);
  if (!isValidOwner(ns) || !/^[a-z0-9][a-z0-9-]{0,63}$/.test(name)) throw new HttpError(400, "malformed @ns/name");
  const row = await resolveName(env.DB, ns, name);
  if (!row) throw new HttpError(404, `@${ns}/${name} not found. Namespaces are GitHub owners; is the repo indexed?`);
  if (version !== undefined && version !== row.version && !row.commit_sha.startsWith(version))
    throw new HttpError(404, `@${ns}/${name}@${version} not found; the registry only tracks the latest version (${row.version ?? row.commit_sha.slice(0, 12)})`, {
      hint: `install a specific tag directly: gitport add gh:${row.owner}/${row.repo}@<tag>`,
    });
  return json(
    {
      host: row.host,
      owner: row.owner,
      repo: row.repo,
      subdir: row.subdir,
      commit: row.commit_sha,
      id: row.id,
      name: row.name,
      version: row.version,
      manifest_sha256: row.manifest_sha256,
    },
    200,
    cached,
  );
}

export function searchParams(url: URL): { q: string; kind: string | null; limit: number } {
  const q = (url.searchParams.get("q") ?? "").slice(0, 200);
  const kindRaw = url.searchParams.get("kind") || null;
  const kind = kindRaw && (KINDS as readonly string[]).includes(kindRaw) ? kindRaw : null;
  if (kindRaw && !kind) throw new HttpError(400, `unknown kind "${kindRaw}"`);
  const n = Number.parseInt(url.searchParams.get("limit") ?? "20", 10);
  const limit = Number.isFinite(n) ? Math.min(100, Math.max(1, n)) : 20;
  return { q, kind, limit };
}

export async function searchApi(env: Env, url: URL): Promise<Response> {
  const { q, kind, limit } = searchParams(url);
  const rows = await searchPackages(env.DB, q, kind, limit);
  return json({ query: q, kind, results: rows.map(toPackageJson) }, 200, cached);
}

export async function overlayApi(env: Env, p: Params, url: URL): Promise<Response> {
  const host = (p.host ?? "").toLowerCase();
  const { owner, repo } = repoParams(p);
  const subdir = subdirParam(url);
  const toml = await getOverlay(env.DB, host, owner, repo, subdir);
  if (toml === null) throw new HttpError(404, `no overlay for ${host}/${owner}/${repo}${subdir ? `//${subdir}` : ""}`);
  return new Response(toml, { headers: { "Content-Type": "text/plain; charset=utf-8", ...CORS, ...cached } });
}

async function readJson(req: Request): Promise<Record<string, unknown>> {
  const len = Number(req.headers.get("content-length") ?? "0");
  if (len > 256 * 1024) throw new HttpError(413, "request body too large");
  let body: unknown;
  try {
    body = await req.json();
  } catch {
    throw new HttpError(400, "request body must be JSON");
  }
  if (typeof body !== "object" || body === null || Array.isArray(body)) throw new HttpError(400, "request body must be a JSON object");
  return body as Record<string, unknown>;
}

/** Parse a reindex target. Exported for tests. */
export function parseReindexTarget(body: Record<string, unknown>): { owner: string; repo: string; subdir: string } {
  if (typeof body.repo !== "string") throw new HttpError(400, 'expected {"repo": "gh:owner/repo"}');
  let ref;
  try {
    ref = parseRef(body.repo);
  } catch (e) {
    throw new HttpError(400, e instanceof RefError ? e.message : "malformed repo");
  }
  if (ref.type !== "repo") throw new HttpError(400, "repo must be gh:owner/repo, owner/repo or a GitHub URL");
  if (ref.host !== "github.com") throw new HttpError(400, "v1 of the registry indexes GitHub repositories only");
  if (ref.ref) throw new HttpError(400, "the registry indexes the default branch; drop the @ref");
  let subdir = ref.subdir;
  if (body.subdir !== undefined && body.subdir !== null) {
    if (typeof body.subdir !== "string") throw new HttpError(400, "subdir must be a string");
    try {
      subdir = normalizeSubdir(body.subdir);
    } catch (e) {
      throw new HttpError(400, (e as Error).message);
    }
  }
  return { owner: ref.owner, repo: ref.repo, subdir };
}

export async function reindexApi(env: Env, req: Request): Promise<Response> {
  const target = parseReindexTarget(await readJson(req));
  const ip = req.headers.get("CF-Connecting-IP") ?? "unknown";
  if (!(await hitRateLimit(env.DB, `ip:${ip}`, RATE_IP.limit, RATE_IP.windowSec)))
    throw new HttpError(429, `rate limit: at most ${RATE_IP.limit} reindex requests per hour per IP`, { retry_after: 600 });
  const key = `repo:${packageId(target.owner, target.repo)}//${target.subdir}`;
  if (!(await hitRateLimit(env.DB, key, RATE_REPO.limit, RATE_REPO.windowSec)))
    throw new HttpError(429, "this repo was re-indexed less than a minute ago; try again shortly", { retry_after: 60 });
  const pkg = await indexRepo(env, target.owner, target.repo, target.subdir);
  return json(pkg);
}

async function tokensEqual(a: string, b: string): Promise<boolean> {
  const [x, y] = await Promise.all([sha256Hex(a), sha256Hex(b)]);
  let diff = 0;
  for (let i = 0; i < x.length; i++) diff |= x.charCodeAt(i) ^ y.charCodeAt(i);
  return diff === 0;
}

export async function requireAdmin(env: Env, req: Request): Promise<void> {
  if (!env.ADMIN_TOKEN) throw new HttpError(503, "admin API disabled: ADMIN_TOKEN secret is not set");
  const m = /^Bearer\s+(.+)$/i.exec(req.headers.get("Authorization") ?? "");
  if (!m || !(await tokensEqual(m[1]!.trim(), env.ADMIN_TOKEN))) throw new HttpError(401, "invalid or missing bearer token");
}

export async function adminOverlayApi(env: Env, req: Request): Promise<Response> {
  await requireAdmin(env, req);
  const body = await readJson(req);
  const host = typeof body.host === "string" ? body.host.toLowerCase() : "github.com";
  const owner = typeof body.owner === "string" ? body.owner : "";
  const repo = typeof body.repo === "string" ? body.repo : "";
  if (!/^[a-z0-9.-]+\.[a-z]{2,}$/.test(host)) throw new HttpError(400, "malformed host");
  if (!isValidOwner(owner) || !isValidRepo(repo)) throw new HttpError(400, "malformed owner/repo");
  let subdir: string;
  try {
    subdir = normalizeSubdir(typeof body.subdir === "string" ? body.subdir : "");
  } catch (e) {
    throw new HttpError(400, (e as Error).message);
  }
  if (typeof body.toml !== "string" || body.toml.length === 0) throw new HttpError(400, "toml must be a non-empty string");
  if (body.toml.length > 64 * 1024) throw new HttpError(413, "overlay larger than 64 KiB");
  const result = parseManifest(body.toml);
  if (!result.valid) throw new HttpError(422, "overlay is not a valid gitport manifest", { errors: result.errors, warnings: result.warnings });

  await putOverlay(env.DB, host, owner, repo, subdir, body.toml);
  const out: Record<string, unknown> = { ok: true, host, owner: owner.toLowerCase(), repo: repo.toLowerCase(), subdir, warnings: result.warnings };
  if (body.reindex === true && host === "github.com") {
    try {
      const pkg = await indexRepo(env, owner, repo, subdir);
      out.reindex = { ok: true, source: pkg.source, commit: pkg.commit };
    } catch (e) {
      out.reindex = { ok: false, error: e instanceof Error ? e.message : String(e) };
    }
  }
  return json(out);
}
