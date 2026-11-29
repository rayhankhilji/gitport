// Minimal path router: "/api/v1/packages/:host/:owner/:repo", "/resolve/@:ns/:name".

export type Params = Record<string, string>;

export interface Route<H> {
  method: string;
  pattern: string;
  handler: H;
}

export type Match<H> = { handler: H; params: Params } | { methodNotAllowed: string[] } | null;

/** Match one pattern against a path. Segments like ":x" capture; "@:x" requires a literal "@" prefix. */
export function matchPath(pattern: string, path: string): Params | null {
  const ps = pattern.split("/").filter(Boolean);
  const xs = path.split("/").filter(Boolean);
  if (ps.length !== xs.length) return null;
  const params: Params = {};
  for (let i = 0; i < ps.length; i++) {
    const p = ps[i]!;
    let x: string;
    try {
      x = decodeURIComponent(xs[i]!);
    } catch {
      return null;
    }
    const colon = p.indexOf(":");
    if (colon < 0) {
      if (p !== x) return null;
      continue;
    }
    const prefix = p.slice(0, colon);
    if (!x.startsWith(prefix) || x.length === prefix.length) return null;
    params[p.slice(colon + 1)] = x.slice(prefix.length);
  }
  return params;
}

export function route<H>(routes: Route<H>[], method: string, path: string): Match<H> {
  const allowed: string[] = [];
  for (const r of routes) {
    const params = matchPath(r.pattern, path);
    if (!params) continue;
    if (r.method === method || (method === "HEAD" && r.method === "GET")) return { handler: r.handler, params };
    allowed.push(r.method);
  }
  return allowed.length ? { methodNotAllowed: allowed } : null;
}
