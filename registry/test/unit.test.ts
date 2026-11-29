import { describe, expect, it } from "vitest";
import { parseReindexTarget } from "../src/api";
import { ftsQuery } from "../src/db";
import { escapeHtml, html, raw, safeUrl } from "../src/html";
import { refRedirect } from "../src/index";
import { installScript } from "../src/install";
import { computeRisk, gradeFor, isValidNetEntry, parseManifest } from "../src/manifest";
import { normalizeSubdir, parseRef } from "../src/refs";
import { matchPath, route } from "../src/router";

const base = (extra = "", run = 'command = ["x"]') => `schema = 1\n[package]\nname = "t"\n[run]\n${run}\n${extra}`;

describe("router", () => {
  it("captures params and decodes them", () => {
    expect(matchPath("/api/v1/packages/:host/:owner/:repo", "/api/v1/packages/github.com/a/b%2Ec")).toEqual({ host: "github.com", owner: "a", repo: "b.c" });
    expect(matchPath("/:owner/:repo", "/a")).toBeNull();
  });
  it("supports literal prefixes like @:ns", () => {
    expect(matchPath("/api/v1/resolve/@:ns/:name", "/api/v1/resolve/@stripe/payments")).toEqual({ ns: "stripe", name: "payments" });
    expect(matchPath("/api/v1/resolve/@:ns/:name", "/api/v1/resolve/stripe/payments")).toBeNull();
    expect(matchPath("/api/v1/resolve/@:ns/:name", "/api/v1/resolve/@/payments")).toBeNull();
  });
  it("reports method-not-allowed and first match wins", () => {
    const routes = [
      { method: "POST", pattern: "/x", handler: 1 },
      { method: "GET", pattern: "/docs/spec", handler: 2 },
      { method: "GET", pattern: "/:a/:b", handler: 3 },
    ];
    expect(route(routes, "GET", "/x")).toEqual({ methodNotAllowed: ["POST"] });
    expect(route(routes, "GET", "/docs/spec")).toMatchObject({ handler: 2 });
    expect(route(routes, "HEAD", "/o/r")).toMatchObject({ handler: 3, params: { a: "o", b: "r" } });
    expect(route(routes, "GET", "/%E0%A4%A/b")).toBeNull();
  });
});

describe("html escaping", () => {
  it("escapes interpolations but not nested SafeHtml", () => {
    expect(escapeHtml(`<a href="x" onclick='y'>&\``)).toBe("&lt;a href=&quot;x&quot; onclick=&#39;y&#39;&gt;&amp;&#96;");
    const evil = '"><script>alert(1)</script>';
    const out = html`<p title="${evil}">${evil}${html`<b>${evil}</b>`}${raw("<i>ok</i>")}${[evil, 1]}${null}${false}</p>`.toString();
    expect(out).not.toContain("<script>");
    expect(out).toContain("<b>&quot;&gt;&lt;script&gt;");
    expect(out).toContain("<i>ok</i>");
  });
  it("only allows http(s) URLs", () => {
    expect(safeUrl("javascript:alert(1)")).toBeNull();
    expect(safeUrl("data:text/html,x")).toBeNull();
    expect(safeUrl("/relative")).toBeNull();
    expect(safeUrl("https://example.com/a?b")).toBe("https://example.com/a?b");
  });
});

describe("refs", () => {
  it("parses all SPEC §5 forms", () => {
    expect(parseRef("gh:owner/repo")).toEqual({ type: "repo", host: "github.com", owner: "owner", repo: "repo", subdir: "" });
    expect(parseRef("owner/repo")).toMatchObject({ host: "github.com", owner: "owner", repo: "repo" });
    expect(parseRef("https://github.com/Owner/Repo.git")).toMatchObject({ owner: "Owner", repo: "Repo" });
    expect(parseRef("https://github.com/o/r/tree/main/src/git")).toMatchObject({ owner: "o", repo: "r", subdir: "src/git", ref: "main" });
    expect(parseRef("gl:owner/repo")).toMatchObject({ host: "gitlab.com" });
    expect(parseRef("gh:org/servers//src/git")).toMatchObject({ repo: "servers", subdir: "src/git" });
    expect(parseRef("gh:org/tool@v1.2.0")).toMatchObject({ repo: "tool", ref: "v1.2.0" });
    expect(parseRef("gh:org/servers//src/git@abc123")).toMatchObject({ subdir: "src/git", ref: "abc123" });
    expect(parseRef("@Stripe/payments@1.0.0")).toEqual({ type: "registry", ns: "stripe", name: "payments", version: "1.0.0" });
    expect(parseRef("./local")).toEqual({ type: "local", path: "./local" });
  });
  it("rejects malformed refs and traversal", () => {
    expect(() => parseRef("just-a-word")).toThrow();
    expect(() => parseRef("a/b/c")).toThrow();
    expect(() => parseRef("@ns/Bad_Name")).toThrow();
    expect(() => normalizeSubdir("../etc")).toThrow();
    expect(() => normalizeSubdir("a//b")).toThrow();
    expect(normalizeSubdir("/src/git/")).toBe("src/git");
  });
  it("parses reindex bodies", () => {
    expect(parseReindexTarget({ repo: "gh:o/r" })).toEqual({ owner: "o", repo: "r", subdir: "" });
    expect(parseReindexTarget({ repo: "o/r", subdir: "pkg/a" })).toEqual({ owner: "o", repo: "r", subdir: "pkg/a" });
    expect(() => parseReindexTarget({ repo: "gl:o/r" })).toThrow(/GitHub/);
    expect(() => parseReindexTarget({ repo: "o/r@v1" })).toThrow(/default branch/);
    expect(() => parseReindexTarget({})).toThrow();
  });
  it("redirects repo-looking searches", () => {
    expect(refRedirect("gh:o/r//a/b")).toBe("/o/r?subdir=a%2Fb");
    expect(refRedirect("https://github.com/o/r")).toBe("/o/r");
    expect(refRedirect("o/r")).toBe("/o/r");
    expect(refRedirect("github mcp")).toBeNull();
  });
});

describe("manifest validation", () => {
  it("accepts net entry forms from SPEC §2", () => {
    for (const ok of ["*", "api.github.com", "api.github.com:443", "*.github.com", "localhost", "10.0.0.1:8080", "[::1]:80"]) expect(isValidNetEntry(ok), ok).toBe(true);
    for (const bad of ["", "*:443", "http://x.com", "x.com:0", "x.com:99999", "a..b", "*.", "**.x.com", "x.com/path", "-x.com"]) expect(isValidNetEntry(bad), bad).toBe(false);
  });
  it("reports each SPEC §6 validation error", () => {
    const invalid = [
      'schema = 1\n[package]\nname="t"', // no [run]
      '[package]\nname="t"\n[run]\ncommand=["x"]', // no schema
      'schema = "1"\n[package]\nname="t"\n[run]\ncommand=["x"]',
      'schema = 1\n[run]\ncommand=["x"]', // no name
      base("", "command = []"),
      base('[ports]\nnet = ["https://x"]'),
      base('[ports]\nenv = ["lower"]'),
      base("", 'command = ["x"]\nruntime = "java"'),
      base("", 'command = ["x"]\ntransport = "sse"'),
      'schema = 1\n[package]\nname="t"\nkind="plugin"\n[run]\ncommand=["x"]',
      "not toml = = =",
    ];
    for (const t of invalid) expect(parseManifest(t).valid, t).toBe(false);
  });
  it("treats unknown keys as warnings", () => {
    const r = parseManifest(base("[extras]\nfoo = 1"));
    expect(r.valid).toBe(true);
    expect(r.warnings.join()).toMatch(/extras/);
  });
  it("accepts docker @entrypoint", () => {
    const r = parseManifest(base("", 'runtime = "docker"\ncommand = ["@entrypoint"]'));
    expect(r.valid).toBe(true);
    expect(computeRisk(r.manifest!).reasons).toEqual(["opaque-runtime"]);
  });
  it("accepts http transport with port", () => {
    expect(parseManifest('schema=1\n[package]\nname="w"\nkind="mcp-server"\n[run]\ncommand=["x"]\ntransport="http"\nport=8080').valid).toBe(true);
  });
});

describe("risk", () => {
  const risk = (ports: string, extra = "") => computeRisk(parseManifest(base(`${extra}\n[ports]\n${ports}`)).manifest!);
  it("caps net-host and env-secret at 20", () => {
    expect(risk('net = ["a.com","b.com","c.com","d.com","e.com"]').score).toBe(20);
    expect(risk('env = ["A","B","C","D","E","F"]').score).toBe(20);
  });
  it("detects credential paths once, including .config/gh", () => {
    expect(risk('read = ["~/.config/gh"]')).toEqual({ score: 50, grade: "D", reasons: ["credential-path"] });
    expect(risk('read = ["$HOME/.aws"]\nwrite = ["./.env"]').reasons).toEqual(["credential-path", "write-workspace"]);
    expect(risk('read = ["~/.configs/ghost"]').score).toBe(0);
  });
  it("write rules", () => {
    expect(risk('write = ["$WORKSPACE", "src", "$WORKSPACE/out"]').score).toBe(10);
    expect(risk('write = ["$TMP/x", "/opt/x"]').score).toBe(0);
    expect(risk('write = ["~/"]').reasons).toEqual(["write-home"]);
    expect(risk('read = ["/"]').reasons).toEqual(["read-home"]);
  });
  it("inferred adds 15", () => {
    expect(computeRisk(parseManifest(base()).manifest!, { inferred: true })).toEqual({ score: 15, grade: "B", reasons: ["inferred"] });
  });
  it("grades at boundaries", () => {
    expect([0, 9, 10, 24, 25, 44, 45, 69, 70, 500].map(gradeFor).join("")).toBe("AABBCCDDFF");
  });
});

describe("misc", () => {
  it("builds safe FTS queries", () => {
    expect(ftsQuery('github-mcp "OR" NEAR(x')).toBe('"github-mcp"* "or"* "near"* "x"*');
    expect(ftsQuery("  ***  ")).toBeNull();
  });
  it("install.sh covers all four targets and uses one repo constant", () => {
    const s = installScript();
    expect(s.startsWith("#!/bin/sh")).toBe(true);
    for (const t of ["x86_64", "aarch64", "unknown-linux-musl", "apple-darwin", 'REPO="rayhankhilji/gitport"', ".gitport/bin"]) expect(s).toContain(t);
  });
});
