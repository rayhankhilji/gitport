// gitport.works: Cloudflare Worker entry point.
import {
  adminOverlayApi,
  apiError,
  getPackageApi,
  json,
  overlayApi,
  preflight,
  reindexApi,
  resolveApi,
  searchApi,
  searchParams,
} from "./api";
import { SPEC_URL } from "./config";
import { crawl } from "./crawler";
import { getPackage, listRepoPackages, recentPackages, searchPackages, toPackageJson } from "./db";
import { HttpError, type Env } from "./env";
import { installScript } from "./install";
import { homePage, notFoundPage, notIndexedPage, packagePage, searchPage } from "./pages";
import { isValidOwner, isValidRepo, normalizeSubdir, packageId, parseRef } from "./refs";
import { route, type Params, type Route } from "./router";

interface Ctx {
  req: Request;
  env: Env;
  url: URL;
  params: Params;
  nonce: string;
}
type Handler = (c: Ctx) => Promise<Response> | Response;

function page(body: string, nonce: string, status = 200): Response {
  return new Response(body, {
    status,
    headers: {
      "Content-Type": "text/html; charset=utf-8",
      "Cache-Control": "no-cache",
      "Content-Security-Policy": `default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-${nonce}'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`,
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "strict-origin-when-cross-origin",
    },
  });
}

function redirect(location: string, status = 302): Response {
  return new Response(null, { status, headers: { Location: location } });
}

/** If a search query is really a repo reference, return its package page path. */
export function refRedirect(q: string): string | null {
  const s = q.trim();
  if (!/^(gh:|https?:\/\/(www\.)?github\.com\/)/i.test(s) && !/^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+(\/\/\S+)?$/.test(s)) return null;
  try {
    const ref = parseRef(s);
    if (ref.type !== "repo" || ref.host !== "github.com") return null;
    return `/${encodeURIComponent(ref.owner)}/${encodeURIComponent(ref.repo)}${ref.subdir ? `?subdir=${encodeURIComponent(ref.subdir)}` : ""}`;
  } catch {
    return null;
  }
}

const apiRoutes: Route<Handler>[] = [
  { method: "GET", pattern: "/api/v1/packages/:host/:owner/:repo", handler: (c) => getPackageApi(c.env, c.params, c.url) },
  { method: "GET", pattern: "/api/v1/resolve/@:ns/:name", handler: (c) => resolveApi(c.env, c.params) },
  { method: "GET", pattern: "/api/v1/search", handler: (c) => searchApi(c.env, c.url) },
  { method: "GET", pattern: "/api/v1/overlays/:host/:owner/:repo", handler: (c) => overlayApi(c.env, c.params, c.url) },
  { method: "POST", pattern: "/api/v1/reindex", handler: (c) => reindexApi(c.env, c.req) },
  { method: "POST", pattern: "/api/v1/admin/overlays", handler: (c) => adminOverlayApi(c.env, c.req) },
];

const pageRoutes: Route<Handler>[] = [
  {
    method: "GET",
    pattern: "/",
    handler: async (c) => page(homePage((await recentPackages(c.env.DB, 12)).map(toPackageJson), c.nonce), c.nonce),
  },
  {
    method: "GET",
    pattern: "/search",
    handler: async (c) => {
      const { q, kind } = searchParams(c.url);
      const to = refRedirect(q);
      if (to) return redirect(to);
      const rows = await searchPackages(c.env.DB, q, kind, 50);
      return page(searchPage(q, kind, rows.map(toPackageJson), c.nonce), c.nonce);
    },
  },
  {
    method: "GET",
    pattern: "/install.sh",
    handler: () =>
      new Response(installScript(), {
        headers: { "Content-Type": "text/x-shellscript; charset=utf-8", "Cache-Control": "public, max-age=300" },
      }),
  },
  { method: "GET", pattern: "/docs/spec", handler: () => redirect(SPEC_URL) },
  {
    method: "GET",
    pattern: "/robots.txt",
    handler: () => new Response("User-agent: *\nDisallow: /api/\n", { headers: { "Content-Type": "text/plain" } }),
  },
  {
    method: "GET",
    pattern: "/:owner/:repo",
    handler: async (c) => {
      const owner = c.params.owner ?? "";
      const repo = c.params.repo ?? "";
      if (!isValidOwner(owner) || !isValidRepo(repo)) return page(notFoundPage(c.nonce), c.nonce, 404);
      let subdir: string;
      try {
        subdir = normalizeSubdir(c.url.searchParams.get("subdir"));
      } catch {
        return page(notFoundPage(c.nonce, "Invalid subdir."), c.nonce, 400);
      }
      const id = packageId(owner, repo);
      const [row, siblings] = await Promise.all([getPackage(c.env.DB, id, subdir), listRepoPackages(c.env.DB, id)]);
      if (!row) {
        const first = siblings[0];
        if (subdir === "" && first) return redirect(`/${encodeURIComponent(first.owner)}/${encodeURIComponent(first.repo)}?subdir=${encodeURIComponent(first.subdir)}`);
        return page(notIndexedPage(owner, repo, subdir, c.nonce), c.nonce, 404);
      }
      return page(packagePage(toPackageJson(row), row.manifest_toml, siblings.map(toPackageJson), c.nonce), c.nonce);
    },
  },
];

export async function handle(req: Request, env: Env): Promise<Response> {
  const url = new URL(req.url);
  const path = url.pathname.length > 1 ? url.pathname.replace(/\/+$/, "") : url.pathname;
  const isApi = path.startsWith("/api/");
  const nonce = crypto.randomUUID().replace(/-/g, "");
  if (isApi && req.method === "OPTIONS") return preflight();
  try {
    const m = route(isApi ? apiRoutes : pageRoutes, req.method, path);
    if (!m) {
      if (isApi) throw new HttpError(404, "no such endpoint; see https://gitport.works/docs/spec");
      return page(notFoundPage(nonce), nonce, 404);
    }
    if ("methodNotAllowed" in m) return json({ error: "method not allowed" }, 405, { Allow: m.methodNotAllowed.join(", ") });
    const res = await m.handler({ req, env, url, params: m.params, nonce });
    return req.method === "HEAD" ? new Response(null, res) : res;
  } catch (e) {
    const err = e instanceof HttpError ? e : new HttpError(500, "internal error");
    if (!(e instanceof HttpError)) console.error("unhandled error", e);
    if (isApi) return apiError(err);
    return page(notFoundPage(nonce, err.message), nonce, err.status);
  }
}

export default {
  fetch: (req, env) => handle(req, env),
  scheduled: (_event, env, ctx) => {
    ctx.waitUntil(crawl(env));
  },
} satisfies ExportedHandler<Env>;
