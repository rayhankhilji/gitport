// GitHub REST + raw content access. Never executes anything from a repo.

export const MAX_MANIFEST_BYTES = 64 * 1024;

export interface RepoInfo {
  owner: string; // canonical case
  repo: string;
  defaultBranch: string;
  description: string;
  stars: number;
  private: boolean;
}

export class UpstreamError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

function headers(token: string | undefined, accept = "application/vnd.github+json"): HeadersInit {
  const h: Record<string, string> = {
    Accept: accept,
    "User-Agent": "gitport-registry (+https://gitport.works)",
    "X-GitHub-Api-Version": "2022-11-28",
  };
  if (token) h.Authorization = `Bearer ${token}`;
  return h;
}

async function gh(path: string, token: string | undefined, accept?: string): Promise<Response> {
  const res = await fetch(`https://api.github.com${path}`, { headers: headers(token, accept) });
  if (res.status === 404) throw new UpstreamError(404, "repository not found on GitHub (or it is private)");
  if (res.status === 429 || (res.status === 403 && res.headers.get("x-ratelimit-remaining") === "0"))
    throw new UpstreamError(503, "GitHub API rate limit reached; try again later");
  if (!res.ok) throw new UpstreamError(502, `GitHub API error ${res.status}`);
  return res;
}

const seg = (s: string) => encodeURIComponent(s);

export async function getRepo(owner: string, repo: string, token?: string): Promise<RepoInfo> {
  const res = await gh(`/repos/${seg(owner)}/${seg(repo)}`, token);
  const j = (await res.json()) as {
    name: string;
    owner: { login: string };
    default_branch: string;
    description: string | null;
    stargazers_count: number;
    private: boolean;
  };
  return {
    owner: j.owner.login,
    repo: j.name,
    defaultBranch: j.default_branch,
    description: j.description ?? "",
    stars: j.stargazers_count ?? 0,
    private: j.private,
  };
}

/** Full commit SHA at the head of `branch`. */
export async function getHeadSha(owner: string, repo: string, branch: string, token?: string): Promise<string> {
  const res = await gh(`/repos/${seg(owner)}/${seg(repo)}/commits/${seg(branch)}`, token, "application/vnd.github.sha");
  const sha = (await res.text()).trim();
  if (!/^[0-9a-f]{40}$/.test(sha)) throw new UpstreamError(502, "unexpected commit SHA from GitHub");
  return sha;
}

/** Fetch gitport.toml at an exact commit. Returns null if the file doesn't exist. */
export async function getManifestAt(owner: string, repo: string, sha: string, subdir: string): Promise<string | null> {
  const path = [subdir, "gitport.toml"].filter(Boolean).map(seg).join("/").replace(/%2F/g, "/");
  const res = await fetch(`https://raw.githubusercontent.com/${seg(owner)}/${seg(repo)}/${sha}/${path}`, {
    headers: { "User-Agent": "gitport-registry (+https://gitport.works)" },
  });
  if (res.status === 404) return null;
  if (!res.ok) throw new UpstreamError(502, `could not fetch gitport.toml (HTTP ${res.status})`);
  const len = Number(res.headers.get("content-length") ?? "0");
  if (len > MAX_MANIFEST_BYTES) throw new UpstreamError(422, "gitport.toml is larger than 64 KiB");
  const text = await res.text();
  if (text.length > MAX_MANIFEST_BYTES) throw new UpstreamError(422, "gitport.toml is larger than 64 KiB");
  return text;
}

const SKIP_DIRS = new Set(["node_modules", "vendor", "test", "tests", "testdata", "fixtures", "examples"]);

export interface CodeSearchHit {
  owner: string;
  repo: string;
  subdir: string;
}

/** GitHub code search for gitport.toml files. Requires a token. */
export async function searchManifests(token: string, page: number, perPage: number): Promise<{ hits: CodeSearchHit[]; total: number }> {
  const q = encodeURIComponent("filename:gitport.toml");
  const res = await gh(`/search/code?q=${q}&per_page=${perPage}&page=${page}`, token);
  const j = (await res.json()) as {
    total_count: number;
    items: { path: string; repository: { name: string; owner: { login: string }; private: boolean; fork: boolean } }[];
  };
  const hits: CodeSearchHit[] = [];
  for (const it of j.items ?? []) {
    const parts = it.path.split("/");
    if (parts.pop() !== "gitport.toml" || it.repository.private) continue;
    if (parts.some((p) => SKIP_DIRS.has(p) || p.startsWith("."))) continue;
    hits.push({ owner: it.repository.owner.login, repo: it.repository.name, subdir: parts.join("/") });
  }
  return { hits, total: j.total_count ?? 0 };
}
