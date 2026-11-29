// Package reference parsing (SPEC §5).

export type Ref =
  | { type: "repo"; host: "github.com" | "gitlab.com"; owner: string; repo: string; subdir: string; ref?: string }
  | { type: "registry"; ns: string; name: string; version?: string }
  | { type: "local"; path: string };

const OWNER_RE = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$/;
const REPO_RE = /^[A-Za-z0-9._-]{1,100}$/;
const NAME_RE = /^[a-z0-9][a-z0-9-]{0,63}$/;
const SUBDIR_SEG_RE = /^[A-Za-z0-9._@+-]+$/;

export class RefError extends Error {}

export function isValidOwner(s: string): boolean {
  return OWNER_RE.test(s);
}

export function isValidRepo(s: string): boolean {
  return REPO_RE.test(s) && s !== "." && s !== "..";
}

/** Normalize a subdirectory: strip slashes, reject traversal and odd characters. */
export function normalizeSubdir(input: string | null | undefined): string {
  const s = (input ?? "").trim().replace(/^\/+|\/+$/g, "");
  if (s === "") return "";
  const segs = s.split("/");
  for (const seg of segs)
    if (seg === "" || seg === "." || seg === ".." || !SUBDIR_SEG_RE.test(seg)) throw new RefError(`invalid subdir "${input}"`);
  if (s.length > 200) throw new RefError("subdir too long");
  return segs.join("/");
}

/** Parse any reference form from SPEC §5. Throws RefError on malformed input. */
export function parseRef(input: string): Ref {
  const s = input.trim();
  if (s === "") throw new RefError("empty reference");
  if (s.startsWith("./") || s.startsWith("../") || s.startsWith("/") || s === ".") return { type: "local", path: s };

  if (s.startsWith("@")) {
    const m = /^@([^/@]+)\/([^/@]+)(?:@(.+))?$/.exec(s);
    if (!m || !isValidOwner(m[1]!) || !NAME_RE.test(m[2]!)) throw new RefError(`malformed registry reference "${s}"`);
    const out: Ref = { type: "registry", ns: m[1]!.toLowerCase(), name: m[2]! };
    if (m[3]) out.version = m[3];
    return out;
  }

  let host: "github.com" | "gitlab.com" = "github.com";
  let rest = s;
  const url = /^https?:\/\/(?:www\.)?(github\.com|gitlab\.com)\/(.+)$/i.exec(s);
  if (url) {
    host = url[1]!.toLowerCase() as "github.com" | "gitlab.com";
    rest = url[2]!;
    // https://github.com/o/r/tree/<ref>/<subdir>
    const tree = /^([^/]+)\/([^/]+)\/tree\/([^/]+)(?:\/(.+))?$/.exec(rest.replace(/\/+$/, ""));
    if (tree) rest = `${tree[1]}/${tree[2]}${tree[4] ? `//${tree[4]}` : ""}@${tree[3]}`;
  } else if (s.startsWith("gh:")) rest = s.slice(3);
  else if (s.startsWith("gl:")) {
    host = "gitlab.com";
    rest = s.slice(3);
  }

  let ref: string | undefined;
  const at = rest.lastIndexOf("@");
  if (at > 0) {
    ref = rest.slice(at + 1);
    rest = rest.slice(0, at);
    if (!/^[A-Za-z0-9._\/+-]+$/.test(ref)) throw new RefError(`malformed ref "@${ref}"`);
  }
  let subdir = "";
  const dbl = rest.indexOf("//");
  if (dbl >= 0) {
    subdir = normalizeSubdir(rest.slice(dbl + 2));
    rest = rest.slice(0, dbl);
  }
  rest = rest.replace(/\/+$/, "").replace(/\.git$/, "");
  const parts = rest.split("/");
  if (parts.length !== 2 || !isValidOwner(parts[0]!) || !isValidRepo(parts[1]!))
    throw new RefError(`malformed repository reference "${s}" (expected owner/repo)`);
  const out: Ref = { type: "repo", host, owner: parts[0]!, repo: parts[1]!, subdir };
  if (ref) out.ref = ref;
  return out;
}

/** Registry id for a GitHub repo: "gh:owner/repo", lowercase. */
export function packageId(owner: string, repo: string): string {
  return `gh:${owner.toLowerCase()}/${repo.toLowerCase()}`;
}
