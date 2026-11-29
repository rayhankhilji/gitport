// Server-rendered HTML. All untrusted values (manifest content, repo metadata,
// query strings) go through the `html` tag, which escapes them.
import { GITHUB_REPO, SITE } from "./config";
import type { PackageJson } from "./db";
import { html, raw, safeUrl, type SafeHtml } from "./html";
import { DEFAULT_INSTALL_NET, explainRisk, parseManifest, riskBreakdown, type Manifest } from "./manifest";

export const CLIENTS = [
  { id: "claude-code", name: "Claude Code" },
  { id: "cursor", name: "Cursor" },
  { id: "vscode", name: "VS Code" },
] as const;

const CSS = `
:root{--bg:#fbfbfa;--fg:#1b1b1f;--muted:#6b6b76;--line:#e4e4e7;--card:#fff;--code:#f3f3f1;--accent:#2f6feb;
--A:#1a7f37;--B:#4d8a0f;--C:#9a6700;--D:#c4510b;--F:#cf222e;color-scheme:light dark}
@media (prefers-color-scheme:dark){:root{--bg:#0e0f12;--fg:#e6e6ea;--muted:#9a9aa5;--line:#26272d;--card:#15161a;--code:#1c1d22;--accent:#6ea8fe;
--A:#3fb950;--B:#8cc63f;--C:#d29922;--D:#f0883e;--F:#f85149}}
*{box-sizing:border-box}html{-webkit-text-size-adjust:100%}
body{margin:0;background:var(--bg);color:var(--fg);font:16px/1.55 ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}
code,pre,.mono{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:.88em}
.wrap{max-width:900px;margin:0 auto;padding:0 16px}
header{border-bottom:1px solid var(--line)}header .wrap{display:flex;gap:16px;align-items:center;height:60px}
.logo{font-weight:700;color:var(--fg);font-family:ui-monospace,Menlo,monospace;letter-spacing:-.02em;white-space:nowrap}
.logo span{color:var(--accent)}header form{flex:1;max-width:420px;margin-left:auto}
input[type=search],select{width:100%;padding:8px 12px;border:1px solid var(--line);border-radius:8px;background:var(--card);color:var(--fg);font:inherit}
main{padding:32px 0 64px}h1{font-size:1.9rem;line-height:1.2;margin:0 0 8px;letter-spacing:-.02em}h2{font-size:1.1rem;margin:36px 0 12px}
.muted{color:var(--muted)}.pitch{font-size:1.15rem;margin:0 0 24px}.pitch p{margin:2px 0}
.cmd{display:flex;align-items:center;gap:8px;background:var(--code);border:1px solid var(--line);border-radius:8px;padding:8px 8px 8px 12px;margin:8px 0;overflow:hidden}
.cmd code{flex:1;overflow-x:auto;white-space:nowrap}.cmd code::before{content:"$ ";color:var(--muted)}
button{font:inherit;font-size:.85rem;padding:5px 10px;border:1px solid var(--line);border-radius:6px;background:var(--card);color:var(--fg);cursor:pointer}
button:hover{border-color:var(--accent)}button.primary{background:var(--accent);border-color:var(--accent);color:#fff;padding:8px 16px;font-size:1rem}
button:disabled{opacity:.6;cursor:wait}
.big-search{display:flex;gap:8px;margin:24px 0}.big-search input{padding:12px 14px;font-size:1.05rem}
.list{display:grid;gap:10px;padding:0;margin:0;list-style:none}
.card{display:block;background:var(--card);border:1px solid var(--line);border-radius:10px;padding:14px 16px;color:inherit}
a.card:hover{border-color:var(--accent);text-decoration:none}
.card .top{display:flex;gap:8px;align-items:center;flex-wrap:wrap}.card .desc{margin:4px 0 0;color:var(--muted);font-size:.95rem}
.tag{display:inline-block;font-size:.75rem;padding:1px 8px;border:1px solid var(--line);border-radius:99px;color:var(--muted);white-space:nowrap}
.grade{display:inline-flex;align-items:center;justify-content:center;min-width:1.7em;height:1.7em;padding:0 6px;border-radius:6px;color:#fff;font-weight:700;font-size:.85rem}
.grade.lg{font-size:1.4rem;min-width:2.2em;height:2.2em;border-radius:10px}
.g-A{background:var(--A)}.g-B{background:var(--B)}.g-C{background:var(--C)}.g-D{background:var(--D)}.g-F{background:var(--F)}
.meta{display:flex;gap:6px 18px;flex-wrap:wrap;color:var(--muted);font-size:.9rem;margin:8px 0 0}
.risk{display:flex;gap:16px;align-items:flex-start;background:var(--card);border:1px solid var(--line);border-radius:10px;padding:16px}
.risk ul{margin:6px 0 0;padding-left:18px}.risk li{margin:2px 0}.pts{color:var(--muted);font-size:.85rem}
table{width:100%;border-collapse:collapse;background:var(--card);border:1px solid var(--line);border-radius:10px;overflow:hidden}
th,td{text-align:left;vertical-align:top;padding:10px 12px;border-bottom:1px solid var(--line)}tr:last-child td,tr:last-child th{border-bottom:0}
th{width:32%;font-weight:600}th small{display:block;font-weight:400;color:var(--muted)}
td code{display:inline-block;background:var(--code);padding:1px 6px;border-radius:4px;margin:0 4px 4px 0;word-break:break-all}
.denied{color:var(--muted);font-style:italic}
details{margin-top:12px}summary{cursor:pointer;color:var(--muted)}pre{background:var(--code);border:1px solid var(--line);border-radius:8px;padding:12px;overflow-x:auto}
.empty{background:var(--card);border:1px dashed var(--line);border-radius:10px;padding:24px;text-align:center}
#status{margin-top:12px;min-height:1.5em}.err{color:var(--F)}
footer{border-top:1px solid var(--line);padding:24px 0;color:var(--muted);font-size:.9rem}footer a{color:var(--muted);margin-right:16px}
@media (max-width:600px){h1{font-size:1.5rem}header .wrap{height:auto;padding:10px 16px;flex-wrap:wrap}header form{max-width:none;flex-basis:100%}th{width:40%}}
`;

const JS = `
document.addEventListener("click", async (e) => {
  const t = e.target instanceof Element ? e.target : null;
  const copy = t && t.closest("[data-copy]");
  if (copy) {
    try { await navigator.clipboard.writeText(copy.getAttribute("data-copy")); copy.textContent = "Copied"; }
    catch { copy.textContent = "Select & copy"; }
    setTimeout(() => { copy.textContent = "Copy"; }, 1400);
    return;
  }
  const btn = t && t.closest("[data-reindex]");
  if (!btn) return;
  const status = document.getElementById("status");
  btn.disabled = true;
  if (status) { status.className = "muted"; status.textContent = "Fetching from GitHub..."; }
  try {
    const body = { repo: btn.getAttribute("data-reindex") };
    const sub = btn.getAttribute("data-subdir");
    if (sub) body.subdir = sub;
    const res = await fetch("/api/v1/reindex", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    if (res.ok) { location.reload(); return; }
    const j = await res.json().catch(() => ({}));
    let msg = j.error || ("Indexing failed (HTTP " + res.status + ")");
    if (Array.isArray(j.errors) && j.errors.length) msg += ": " + j.errors.join("; ");
    if (status) { status.className = "err"; status.textContent = msg; }
  } catch (err) {
    if (status) { status.className = "err"; status.textContent = "Network error: " + err; }
  }
  btn.disabled = false;
});
`;

export function layout(opts: { title: string; description?: string; nonce: string; q?: string; body: SafeHtml }): string {
  const desc = opts.description ?? "gitport: install any Git repo as a sandboxed tool for AI agents.";
  return `<!doctype html>${html`<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>${opts.title}</title><meta name="description" content="${desc}">
<link rel="icon" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='7' fill='%232f6feb'/%3E%3Cpath d='M9 11l6 5-6 5M17 22h7' stroke='white' stroke-width='3' fill='none' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E">
<style>${raw(CSS)}</style></head><body>
<header><div class="wrap"><a class="logo" href="/">git<span>port</span>.works</a>
<form action="/search" method="get" role="search"><input type="search" name="q" value="${opts.q ?? ""}" placeholder="Search packages or paste owner/repo" aria-label="Search packages"></form></div></header>
<main><div class="wrap">${opts.body}</div></main>
<footer><div class="wrap"><a href="/docs/spec">Spec</a><a href="https://github.com/${GITHUB_REPO}">GitHub</a><a href="/install.sh">install.sh</a><a href="/api/v1/search?q=">API</a>
<span>gitport.works indexes metadata only; it never runs code.</span></div></footer>
<script nonce="${opts.nonce}">${raw(JS)}</script></body></html>`}`;
}

function cmd(text: string): SafeHtml {
  return html`<div class="cmd"><code>${text}</code><button type="button" data-copy="${text}">Copy</button></div>`;
}

function gradeBadge(grade: string, large = false): SafeHtml {
  const g = /^[A-F]$/.test(grade) ? grade : "F";
  return html`<span class="grade g-${g}${large ? " lg" : ""}" title="Risk grade ${g}">${g}</span>`;
}

function repoPath(p: { owner: string; repo: string; subdir: string }): string {
  return `/${encodeURIComponent(p.owner)}/${encodeURIComponent(p.repo)}${p.subdir ? `?subdir=${encodeURIComponent(p.subdir)}` : ""}`;
}

function refOf(p: { owner: string; repo: string; subdir: string }): string {
  return `gh:${p.owner}/${p.repo}${p.subdir ? `//${p.subdir}` : ""}`;
}

function packageCard(p: PackageJson): SafeHtml {
  return html`<li><a class="card" href="${repoPath(p)}"><div class="top">${gradeBadge(p.risk.grade)}<strong>${p.name}</strong>
<span class="muted mono">${p.owner}/${p.repo}${p.subdir ? `//${p.subdir}` : ""}</span><span class="tag">${p.kind}</span>
${p.stars > 0 ? html`<span class="muted" style="margin-left:auto">&#9733; ${p.stars.toLocaleString("en-US")}</span>` : ""}</div>
${p.description ? html`<p class="desc">${p.description}</p>` : ""}</a></li>`;
}

export function homePage(recent: PackageJson[], nonce: string): string {
  const body = html`
<h1>Install any Git repo as an agent tool.</h1>
<div class="pitch muted">
<p>gitport is brew + docker for AI agents: MCP servers, CLIs and workflows from any repo.</p>
<p>Every package runs in an OS sandbox and only gets the permission &ldquo;ports&rdquo; it declares.</p>
<p>One command wires it into Claude Code, Cursor or VS Code.</p>
</div>
${cmd("npx @gitport/cli add owner/repo")}
${cmd(`curl -fsSL ${SITE}/install.sh | sh`)}
<form class="big-search" action="/search" method="get" role="search">
<input type="search" name="q" placeholder="Search: github, postgres, browser... or paste owner/repo" aria-label="Search packages" autofocus>
<button class="primary" type="submit">Search</button></form>
<h2>Recently indexed</h2>
${recent.length ? html`<ul class="list">${recent.map(packageCard)}</ul>` : html`<div class="empty muted">Nothing indexed yet. Open <span class="mono">gitport.works/owner/repo</span> for any repo with a gitport.toml to add it.</div>`}`;
  return layout({ title: "gitport.works: sandboxed tools for AI agents", nonce, body });
}

export function searchPage(q: string, kind: string | null, results: PackageJson[], nonce: string): string {
  const kinds = ["", "mcp-server", "cli", "workflow", "skill"];
  const body = html`
<h1>Search</h1>
<form class="big-search" action="/search" method="get" role="search">
<input type="search" name="q" value="${q}" aria-label="Search packages" placeholder="Search packages">
<select name="kind" aria-label="Kind" style="max-width:160px">${kinds.map(
    (k) => html`<option value="${k}"${k === (kind ?? "") ? raw(" selected") : ""}>${k || "any kind"}</option>`,
  )}</select>
<button class="primary" type="submit">Search</button></form>
<p class="muted">${results.length} result${results.length === 1 ? "" : "s"}${q ? html` for <strong>${q}</strong>` : ""}</p>
${results.length ? html`<ul class="list">${results.map(packageCard)}</ul>` : html`<div class="empty muted">No packages found. If you know the repo, go to <span class="mono">gitport.works/owner/repo</span> to index it.</div>`}`;
  return layout({ title: q ? `${q} - gitport.works search` : "Search - gitport.works", nonce, q, body });
}

function list(items: string[], empty = "none (denied)"): SafeHtml {
  return items.length ? html`${items.map((i) => html`<code>${i}</code>`)}` : html`<span class="denied">${empty}</span>`;
}

function portsTable(m: Manifest): SafeHtml {
  const secretRows = m.ports.env.map((name) => {
    const s = m.secrets[name];
    const url = safeUrl(s?.url);
    return html`<div><code>${name}</code>${s ? html`${s.required ? "" : html` <span class="tag">optional</span>`}${s.description ? html` <span class="muted">${s.description}</span>` : ""}${url ? html` <a href="${url}" rel="nofollow noopener noreferrer" target="_blank">get one</a>` : ""}` : ""}</div>`;
  });
  let installNet: SafeHtml;
  if (m.install.net !== null) installNet = list(m.install.net);
  else if (m.run.runtime && DEFAULT_INSTALL_NET[m.run.runtime].length)
    installNet = html`${list(DEFAULT_INSTALL_NET[m.run.runtime])} <span class="muted">(${m.run.runtime} default)</span>`;
  else installNet = html`<span class="denied">none (denied)</span>`;
  return html`<table>
<tr><th>Network<small>hosts reachable while running</small></th><td>${list(m.ports.net)}</td></tr>
<tr><th>Read<small>paths it can read</small></th><td>${list(m.ports.read, "only its own files")}</td></tr>
<tr><th>Write<small>paths it can modify</small></th><td>${list(m.ports.write, "only its private state dir")}</td></tr>
<tr><th>Env &amp; secrets<small>passed in from your machine</small></th><td>${m.ports.env.length ? secretRows : html`<span class="denied">none</span>`}</td></tr>
<tr><th>Exec<small>external programs it uses (informational)</small></th><td>${list(m.ports.exec, "none declared")}</td></tr>
<tr><th>Install network<small>hosts reachable during install</small></th><td>${installNet}</td></tr>
</table>`;
}

export function packagePage(p: PackageJson, manifestToml: string, siblings: PackageJson[], nonce: string): string {
  const parsed = parseManifest(manifestToml);
  const m = parsed.manifest;
  const ref = refOf(p);
  const home = safeUrl(m?.package.homepage);
  const gh = `https://github.com/${p.owner}/${p.repo}`;
  const items = m ? riskBreakdown(m) : [];
  const body = html`
<div class="top" style="display:flex;gap:14px;align-items:center;flex-wrap:wrap">
<h1 style="margin:0">${p.name}</h1><span class="tag">${p.kind}</span>${p.source === "overlay" ? html`<span class="tag" title="This repo has no gitport.toml; the manifest is a curated overlay from the gitport repo.">curated overlay</span>` : ""}</div>
<div class="meta"><a class="mono" href="${p.subdir ? `${gh}/tree/${p.commit}/${p.subdir}` : gh}" rel="noopener">${p.owner}/${p.repo}${p.subdir ? `//${p.subdir}` : ""}</a>
<span>${p.version ? html`v${p.version} &middot; ` : ""}<a class="mono" href="${gh}/commit/${p.commit}" rel="noopener">${p.commit.slice(0, 7)}</a></span>
<span>&#9733; ${p.stars.toLocaleString("en-US")}</span>${p.license ? html`<span>${p.license}</span>` : ""}
<span class="mono">${p.namespace}/${p.name}</span>${home ? html`<a href="${home}" rel="nofollow noopener noreferrer">homepage</a>` : ""}</div>
${p.description ? html`<p style="font-size:1.1rem">${p.description}</p>` : ""}

<h2>Install</h2>
${cmd(`gitport add ${ref}`)}
${cmd(`npx @gitport/cli add ${ref}`)}
<p class="muted" style="margin:14px 0 4px">Wire it into a specific client:</p>
${CLIENTS.map((c) => cmd(`gitport add ${ref} --client ${c.id}`))}
<p class="muted">Or by name: <code>gitport add ${p.namespace}/${p.name}</code>. Installs are pinned to commit <code>${p.commit.slice(0, 12)}</code> and manifest SHA-256 <code title="${p.manifest_sha256}">${p.manifest_sha256.slice(0, 12)}</code>.</p>

<h2>Risk</h2>
<div class="risk">${gradeBadge(p.risk.grade, true)}<div><strong>Grade ${p.risk.grade}</strong> <span class="muted">(score ${p.risk.score})</span>
${items.length ? html`<ul>${items.map((i) => html`<li>${m ? explainRisk(i, m) : i.code} <span class="pts">+${i.points} &middot; <code>${i.code}</code></span></li>`)}</ul>` : html`<p style="margin:4px 0 0">No risky permissions: no network, no secrets, no writes outside its sandbox.</p>`}
<p class="muted" style="margin:8px 0 0;font-size:.85rem">A 0&ndash;9, B 10&ndash;24, C 25&ndash;44, D 45&ndash;69, F 70+. <a href="/docs/spec">How this is computed</a>.</p></div></div>

<h2>Permissions (ports)</h2>
<p class="muted" style="margin-top:-6px">Everything not listed is denied by the sandbox.</p>
${m ? portsTable(m) : html`<div class="empty err">The stored manifest could not be parsed.</div>`}
${m ? html`<p class="muted">Runs <code>${m.run.command.join(" ")}</code>${m.run.runtime ? html` with the <code>${m.run.runtime}</code> runtime` : ""}${p.kind === "mcp-server" ? html` over <code>${m.run.transport}${m.run.port ? `:${m.run.port}` : ""}</code>` : ""}.</p>` : ""}

${siblings.length > 1 ? html`<h2>Other packages in this repo</h2><ul class="list">${siblings.filter((s) => s.subdir !== p.subdir).map(packageCard)}</ul>` : ""}

<details><summary>${p.source === "overlay" ? "Overlay manifest" : "gitport.toml"} (indexed ${p.indexed_at})</summary>
<pre>${manifestToml}</pre></details>
<p><button type="button" data-reindex="gh:${p.owner}/${p.repo}" data-subdir="${p.subdir}">Re-index from GitHub</button></p><div id="status" role="status"></div>`;
  return layout({
    title: `${p.name} (${p.owner}/${p.repo}) - gitport.works`,
    description: p.description || `${p.name}: a gitport package`,
    nonce,
    body,
  });
}

export function notIndexedPage(owner: string, repo: string, subdir: string, nonce: string): string {
  const body = html`
<h1 class="mono">${owner}/${repo}${subdir ? `//${subdir}` : ""}</h1>
<div class="empty" style="margin-top:20px"><p><strong>This repo isn't indexed yet.</strong></p>
<p class="muted">gitport.works will fetch its <code>gitport.toml</code> (or a curated overlay) from GitHub, check it and compute a risk grade. Nothing is executed.</p>
<button class="primary" type="button" data-reindex="gh:${owner}/${repo}" data-subdir="${subdir}">Index this repo</button>
<div id="status" role="status"></div></div>
<h2>Install without the registry</h2>
<p class="muted">The CLI can install any repo directly; without a manifest it infers minimal permissions.</p>
${cmd(`gitport add gh:${owner}/${repo}${subdir ? `//${subdir}` : ""}`)}`;
  return layout({ title: `${owner}/${repo} - gitport.works`, nonce, body });
}

export function notFoundPage(nonce: string, message = "Page not found."): string {
  return layout({ title: "Not found - gitport.works", nonce, body: html`<h1>404</h1><p class="muted">${message}</p><p><a href="/">Back to search</a></p>` });
}
