// End-to-end handler tests: real migration SQL on node:sqlite, GitHub stubbed via fetch.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { crawl } from "../src/crawler";
import type { Env } from "../src/env";
import { handle } from "../src/index";
import { createD1 } from "./helpers/d1";

const SHA = "a".repeat(40);
const MANIFEST = `schema = 1
[package]
name = "github-mcp"
kind = "mcp-server"
description = "GitHub tools <b>for</b> agents"
keywords = ["github"]
homepage = "javascript:alert(1)"
[run]
runtime = "node"
command = ["node", "dist/index.js"]
[ports]
net = ["api.github.com"]
read = ["$WORKSPACE"]
env = ["GITHUB_TOKEN"]
[secrets.GITHUB_TOKEN]
description = "<script>alert(1)</script>"
url = "https://github.com/settings/tokens"
`;

interface Repo {
  manifest?: Record<string, string>; // subdir -> toml
  private?: boolean;
}
let repos: Record<string, Repo>;
let codeSearch: { path: string; full: string }[];

function stubFetch() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      const p = u.pathname.split("/").filter(Boolean);
      if (u.host === "api.github.com" && p[0] === "search") {
        const items = codeSearch.map((c) => {
          const [owner, name] = c.full.split("/");
          return { path: c.path, repository: { name, owner: { login: owner }, private: false, fork: false } };
        });
        return Response.json({ total_count: items.length, items });
      }
      if (u.host === "api.github.com" && p[0] === "repos") {
        const key = `${p[1]}/${p[2]}`.toLowerCase();
        const r = Object.entries(repos).find(([k]) => k.toLowerCase() === key);
        if (!r) return new Response("{}", { status: 404 });
        const [full, info] = r;
        if (p[3] === "commits") return new Response(SHA);
        const [owner, name] = full.split("/");
        return Response.json({ name, owner: { login: owner }, default_branch: "main", description: "repo desc", stargazers_count: 42, private: !!info.private });
      }
      if (u.host === "raw.githubusercontent.com") {
        const r = repos[`${p[0]}/${p[1]}`];
        const sub = p.slice(3, -1).join("/");
        const text = r?.manifest?.[sub];
        return text ? new Response(text) : new Response("404", { status: 404 });
      }
      throw new Error(`unexpected fetch ${u}`);
    }),
  );
}

let env: Env;
let ipCounter = 0;
const req = (path: string, init: RequestInit = {}) =>
  handle(new Request(`https://gitport.works${path}`, { ...init, headers: { "CF-Connecting-IP": `10.0.0.${++ipCounter % 250}`, ...(init.headers ?? {}) } }), env);
const reindex = (body: unknown, ip?: string) =>
  req("/api/v1/reindex", { method: "POST", body: JSON.stringify(body), headers: { "Content-Type": "application/json", ...(ip ? { "CF-Connecting-IP": ip } : {}) } });

beforeEach(() => {
  env = { DB: createD1(), ADMIN_TOKEN: "s3cret" };
  repos = { "Acme/Tools": { manifest: { "": MANIFEST } }, "acme/mono": { manifest: { "pkgs/a": MANIFEST.replace("github-mcp", "pkg-a") } }, "acme/bare": {}, "acme/secret": { private: true, manifest: { "": MANIFEST } } };
  codeSearch = [];
  stubFetch();
});
afterEach(() => vi.unstubAllGlobals());

describe("reindex + read API", () => {
  it("indexes a repo and serves the SPEC §7 package object", async () => {
    const r = await reindex({ repo: "gh:acme/tools" });
    expect(r.status).toBe(200);
    const pkg = (await r.json()) as Record<string, any>;
    expect(pkg).toMatchObject({
      id: "gh:acme/tools", host: "github.com", owner: "Acme", repo: "Tools", subdir: "", name: "github-mcp", namespace: "@acme",
      kind: "mcp-server", version: null, keywords: ["github"], commit: SHA, stars: 42, source: "manifest",
      risk: { score: 10, grade: "B", reasons: ["env-secret", "net-host"] },
    });
    expect(pkg.manifest_sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(pkg.manifest.package.name).toBe("github-mcp");
    expect(pkg.indexed_at).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);

    const g = await req("/api/v1/packages/github.com/ACME/tools");
    expect(g.status).toBe(200);
    expect(((await g.json()) as any).id).toBe("gh:acme/tools");

    const res = await req("/api/v1/resolve/@Acme/github-mcp");
    expect(await res.json()).toMatchObject({ host: "github.com", owner: "Acme", repo: "Tools", subdir: "", commit: SHA });
    expect((await req("/api/v1/resolve/@acme/github-mcp@9.9.9")).status).toBe(404);
    expect((await req("/api/v1/resolve/@other/github-mcp")).status).toBe(404);

    const s = (await (await req("/api/v1/search?q=agents%20git&limit=5")).json()) as any;
    expect(s.results.map((x: any) => x.name)).toEqual(["github-mcp"]);
    expect(((await (await req("/api/v1/search?q=git&kind=cli")).json()) as any).results).toEqual([]);
    expect((await req("/api/v1/search?kind=bogus")).status).toBe(400);
  });

  it("handles monorepo subdirs", async () => {
    expect((await reindex({ repo: "gh:acme/mono//pkgs/a" })).status).toBe(200);
    expect((await req("/api/v1/packages/github.com/acme/mono?subdir=pkgs/a")).status).toBe(200);
    const root = await req("/api/v1/packages/github.com/acme/mono");
    expect(root.status).toBe(404);
    expect(((await root.json()) as any).subdirs).toEqual(["pkgs/a"]);
  });

  it("re-indexing updates in place and keeps FTS consistent", async () => {
    await reindex({ repo: "acme/tools" }, "1.1.1.1");
    repos["Acme/Tools"]!.manifest![""] = MANIFEST.replace("GitHub tools <b>for</b> agents", "Totally different words");
    await env.DB.prepare("DELETE FROM rate_limits").run();
    await reindex({ repo: "acme/tools" }, "1.1.1.1");
    expect(((await (await req("/api/v1/search?q=agents")).json()) as any).results).toHaveLength(0);
    expect(((await (await req("/api/v1/search?q=totally")).json()) as any).results).toHaveLength(1);
    expect((await env.DB.prepare("SELECT count(*) n FROM packages").first<{ n: number }>())!.n).toBe(1);
  });

  it("falls back to overlays, else 404 with guidance; refuses private repos", async () => {
    const miss = await reindex({ repo: "acme/bare" });
    expect(miss.status).toBe(404);
    expect(((await miss.json()) as any).error).toMatch(/no gitport.toml.*overlay/);

    const put = await req("/api/v1/admin/overlays", {
      method: "POST",
      headers: { Authorization: "Bearer s3cret" },
      body: JSON.stringify({ host: "github.com", owner: "Acme", repo: "Bare", toml: MANIFEST.replace("github-mcp", "bare") }),
    });
    expect(put.status).toBe(200);
    const ov = await req("/api/v1/overlays/github.com/acme/bare");
    expect(ov.headers.get("content-type")).toMatch(/^text\/plain/);
    expect(await ov.text()).toContain('name = "bare"');
    expect((await req("/api/v1/overlays/github.com/acme/bare?subdir=x")).status).toBe(404);

    await env.DB.prepare("DELETE FROM rate_limits").run(); // per-repo limit counts failed attempts too
    const ok = await reindex({ repo: "acme/bare" });
    expect(ok.status).toBe(200);
    expect(((await ok.json()) as any).source).toBe("overlay");

    expect((await reindex({ repo: "acme/secret" })).status).toBe(404);
    expect((await reindex({ repo: "acme/nope" })).status).toBe(404);
  });

  it("stores subdir overlays separately", async () => {
    const body = (subdir: string, name: string) => JSON.stringify({ owner: "acme", repo: "bare", subdir, toml: MANIFEST.replace("github-mcp", name) });
    for (const [sd, n] of [["", "root"], ["src/git", "git"]] as const)
      expect((await req("/api/v1/admin/overlays", { method: "POST", headers: { Authorization: "Bearer s3cret" }, body: body(sd, n) })).status).toBe(200);
    expect(await (await req("/api/v1/overlays/github.com/acme/bare?subdir=src/git")).text()).toContain('"git"');
    expect(await (await req("/api/v1/overlays/github.com/acme/bare")).text()).toContain('"root"');
  });

  it("protects the admin endpoint and validates overlays", async () => {
    const post = (auth: string, toml = MANIFEST) =>
      req("/api/v1/admin/overlays", { method: "POST", headers: { Authorization: auth }, body: JSON.stringify({ owner: "a", repo: "b", toml }) });
    expect((await post("Bearer wrong")).status).toBe(401);
    expect((await post("")).status).toBe(401);
    expect((await post("Bearer s3cret", "schema = 2")).status).toBe(422);
    env.ADMIN_TOKEN = undefined;
    expect((await post("Bearer s3cret")).status).toBe(503);
  });

  it("rejects invalid manifests with the validation errors", async () => {
    repos["acme/bad"] = { manifest: { "": 'schema = 1\n[package]\nname = "Bad Name"\n[run]\ncommand = ["x"]' } };
    const r = await reindex({ repo: "acme/bad" });
    expect(r.status).toBe(422);
    expect(((await r.json()) as any).errors.join()).toMatch(/package.name/);
  });

  it("rate-limits per repo and per IP", async () => {
    expect((await reindex({ repo: "acme/tools" }, "2.2.2.2")).status).toBe(200);
    const again = await reindex({ repo: "acme/tools" }, "3.3.3.3");
    expect(again.status).toBe(429);
    expect(again.headers.get("retry-after")).toBe("60");
    for (let i = 0; i < 30; i++) await reindex({ repo: `acme/nope${i}` }, "4.4.4.4");
    expect((await reindex({ repo: "acme/mono//pkgs/a" }, "4.4.4.4")).status).toBe(429);
  });

  it("returns JSON errors for bad input and unknown endpoints", async () => {
    expect((await reindex({ repo: "gl:acme/tools" })).status).toBe(400);
    expect((await req("/api/v1/reindex", { method: "POST", body: "nope" })).status).toBe(400);
    expect((await req("/api/v1/packages/gitlab.com/a/b")).status).toBe(404);
    const unk = await req("/api/v1/nothing");
    expect(unk.status).toBe(404);
    expect(unk.headers.get("content-type")).toMatch(/json/);
    expect((await req("/api/v1/reindex")).status).toBe(405);
    expect((await req("/api/v1/search", { method: "OPTIONS" })).headers.get("access-control-allow-origin")).toBe("*");
  });
});

describe("HTML pages", () => {
  it("renders home, search, package and not-indexed pages with escaping", async () => {
    await reindex({ repo: "acme/tools" });
    const home = await (await req("/")).text();
    expect(home).toContain("npx @gitport/cli add owner/repo");
    expect(home).toContain("curl -fsSL https://gitport.works/install.sh | sh");
    expect(home).toContain("github-mcp");

    const page = await req("/acme/tools");
    expect(page.status).toBe(200);
    const csp = page.headers.get("content-security-policy")!;
    const body = await page.text();
    const nonce = /nonce-([0-9a-f]+)/.exec(csp)![1]!;
    expect(body).toContain(`<script nonce="${nonce}">`);
    expect(body.match(/<script/g)).toHaveLength(1);
    expect(body).not.toContain("<script>alert");
    expect(body).not.toContain("<b>for</b>");
    expect(body).not.toContain('href="javascript:');
    expect(body).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    for (const c of ["gitport add gh:Acme/Tools", "npx @gitport/cli add gh:Acme/Tools", "--client claude-code", "--client cursor", "--client vscode", "Grade B", "api.github.com", "GITHUB_TOKEN", "registry.npmjs.org"])
      expect(body).toContain(c);

    const missing = await req("/someone/else");
    expect(missing.status).toBe(404);
    expect(await missing.text()).toContain('data-reindex="gh:someone/else"');

    const search = await req("/search?q=%3Cscript%3E");
    expect(await search.text()).toContain("&lt;script&gt;");
    const redir = await req("/search?q=gh:acme/tools");
    expect(redir.status).toBe(302);
    expect(redir.headers.get("location")).toBe("/acme/tools");
  });

  it("serves install.sh and the spec redirect", async () => {
    const sh = await req("/install.sh");
    expect(sh.headers.get("content-type")).toMatch(/shellscript/);
    expect(await sh.text()).toContain("releases/latest/download");
    const spec = await req("/docs/spec");
    expect(spec.status).toBe(302);
    expect(spec.headers.get("location")).toMatch(/SPEC\.md$/);
  });
});

describe("crawler", () => {
  it("skips code search without a token but still refreshes", async () => {
    await reindex({ repo: "acme/tools" });
    const r = await crawl(env);
    expect(r).toMatchObject({ refreshed: 1, searched: false });
  });

  it("discovers manifests via code search and drops vanished packages", async () => {
    env.GITHUB_TOKEN = "t";
    await reindex({ repo: "acme/tools" });
    delete repos["Acme/Tools"];
    codeSearch = [
      { path: "pkgs/a/gitport.toml", full: "acme/mono" },
      { path: "test/fixtures/gitport.toml", full: "acme/mono" },
      { path: "gitport.toml.bak", full: "acme/mono" },
    ];
    const r = await crawl(env);
    expect(r).toMatchObject({ searched: true, discovered: 1, removed: 1, failed: 0 });
    const rows = await env.DB.prepare("SELECT id, subdir FROM packages").all();
    expect(rows.results).toEqual([{ id: "gh:acme/mono", subdir: "pkgs/a" }]);
  });
});
