# gitport.works registry

This folder is the website and API at **https://gitport.works**. It is a
[Cloudflare Worker](https://developers.cloudflare.com/workers/) (a small program
that runs on Cloudflare's servers) with a [D1](https://developers.cloudflare.com/d1/)
database (SQLite hosted by Cloudflare).

The registry is only a **metadata index**. It reads `gitport.toml` files from
GitHub, checks them, computes a risk grade and stores the result. It never
downloads or runs anyone's code. The rules it follows are in
[`docs/SPEC.md`](../docs/SPEC.md): manifest format (§1-4), references (§5),
risk score (§6) and API (§7).

## What's inside

| Path | What it does |
|---|---|
| `src/index.ts` | Entry point: routes requests, runs the cron job |
| `src/api.ts` | JSON API (`/api/v1/...`) |
| `src/manifest.ts` | Parses and validates `gitport.toml`, computes the risk score |
| `src/indexer.ts` | Fetches a repo from GitHub and stores it in the database |
| `src/crawler.ts` | Cron job: finds new `gitport.toml` files and refreshes old entries |
| `src/github.ts` | GitHub API and raw file access |
| `src/db.ts` | All SQL queries |
| `src/pages.ts`, `src/html.ts` | Server-rendered HTML pages (all values are HTML-escaped) |
| `src/install.ts` | The `curl ... /install.sh | sh` installer script |
| `src/refs.ts`, `src/router.ts` | Reference parsing (`gh:owner/repo//subdir@ref`) and URL routing |
| `migrations/` | Database schema |
| `scripts/sync-overlays.mjs` | Uploads curated overlays from `../overlays/` |
| `test/` | Tests (`npm test`) |

## API

Base URL: `https://gitport.works/api/v1`

| Method & path | Purpose |
|---|---|
| `GET /packages/:host/:owner/:repo?subdir=` | The indexed package (see the package object in SPEC §7) |
| `GET /resolve/@:ns/:name` | `{ host, owner, repo, subdir, commit, ... }` for `@ns/name` |
| `GET /search?q=&kind=&limit=` | Full-text search, `{ query, kind, results: [package, ...] }` |
| `GET /overlays/:host/:owner/:repo?subdir=` | Curated overlay manifest (TOML text), 404 if none |
| `POST /reindex` with `{"repo": "gh:owner/repo", "subdir": "optional"}` | Fetch and index a repo now |
| `POST /admin/overlays` (needs `Authorization: Bearer $ADMIN_TOKEN`) | Upsert an overlay: `{host, owner, repo, subdir, toml, reindex?}` |

`/reindex` is rate-limited: 1 request per minute per repo, 30 per hour per IP.

Web pages: `/` (home and search), `/search?q=`, `/:owner/:repo` (package page),
`/install.sh`, `/docs/spec` (redirects to SPEC.md on GitHub).

## Run it on your computer

You need [Node.js](https://nodejs.org/) 20 or newer. You do **not** need a
Cloudflare account for local development.

```sh
cd registry
npm install                                   # download dependencies
npx wrangler d1 migrations apply gitport --local   # create the local database
npx wrangler dev                              # start the server
```

Open http://localhost:8787. The local database lives in `.wrangler/` (git ignores it).
Delete that folder to start over.

To index a repo locally:

```sh
curl -X POST http://localhost:8787/api/v1/reindex \
  -H 'content-type: application/json' -d '{"repo":"gh:owner/repo"}'
```

Without a token GitHub allows about 60 API requests per hour from your IP. To
raise that, and to test the admin endpoint, create a file `registry/.dev.vars`
(git ignores it):

```sh
GITHUB_TOKEN=github_pat_...
ADMIN_TOKEN=any-long-random-string
```

To run the cron crawler locally:

```sh
npx wrangler dev --test-scheduled
curl "http://localhost:8787/__scheduled?cron=17+*/6+*+*+*"
```

### Tests

```sh
npm test            # vitest: spec fixtures, unit tests, API and HTML tests
npx tsc --noEmit    # type check
```

`test/conformance.test.ts` loads every `../spec/fixtures/*.toml` and checks it
against its `*.expected.json`. The Rust CLI runs the same fixtures, so the
two implementations always agree. The API tests run the real migration SQL on
Node's built-in SQLite and stub out GitHub, so they need no network.

## Deploy to Cloudflare (first time)

1. **Create a Cloudflare account** at https://dash.cloudflare.com/sign-up (the free plan is enough).

2. **Log in from the terminal:**
   ```sh
   npx wrangler login
   ```
   A browser window opens; click "Allow".

3. **Create the database:**
   ```sh
   npx wrangler d1 create gitport
   ```
   It prints a `database_id`. Open `wrangler.toml` and replace `REPLACE_ME`
   with that id.

4. **Create the tables in the real database:**
   ```sh
   npx wrangler d1 migrations apply gitport --remote
   ```

5. **Add the secrets.** Secrets are stored encrypted by Cloudflare, never in this repo.
   Each command asks you to paste the value.
   ```sh
   npx wrangler secret put GITHUB_TOKEN
   npx wrangler secret put ADMIN_TOKEN
   ```
   - `GITHUB_TOKEN`: create one at https://github.com/settings/personal-access-tokens.
     A fine-grained token with **public repositories, read-only** access and no
     extra permissions is enough. It is optional for `/reindex` (but raises the
     GitHub rate limit from 60 to 5,000 requests per hour) and **required** for the
     crawler, because GitHub code search needs authentication. Without it the
     crawler only refreshes packages that are already indexed.
   - `ADMIN_TOKEN`: any long random string, for example the output of
     `openssl rand -hex 32`. It protects `POST /api/v1/admin/overlays`. Keep a copy
     in your password manager; you need it to sync overlays.

6. **Deploy:**
   ```sh
   npx wrangler deploy
   ```
   Wrangler prints a URL like `https://gitport-registry.<you>.workers.dev`. Open it to check.

To deploy changes later, run `npx wrangler deploy` again. If you add a new file in
`migrations/`, run step 4 again first.

## Attach the gitport.works domain

The Worker answers on `*.workers.dev` until you connect the domain.

1. **Add the domain to Cloudflare.** In the dashboard choose *Add a domain*,
   enter `gitport.works` and pick the Free plan. Cloudflare shows two
   nameservers (like `ada.ns.cloudflare.com`).
2. **Point the domain at Cloudflare.** Log in where you bought `gitport.works`
   (your registrar) and replace its nameservers with the two from step 1. This
   can take from a few minutes to a day. Cloudflare emails you when the domain
   is active.
3. **Connect the Worker.** In `wrangler.toml`, uncomment the `routes` block:
   ```toml
   routes = [
     { pattern = "gitport.works", custom_domain = true },
     { pattern = "www.gitport.works", custom_domain = true },
   ]
   ```
   and run `npx wrangler deploy`. With `custom_domain = true` Cloudflare creates
   the DNS records and the HTTPS certificate for you; you don't add DNS records
   by hand. (Alternative: dashboard → Workers & Pages → `gitport-registry` →
   Settings → Domains & Routes → Add → Custom domain.)
4. Open https://gitport.works.

If DNS for the domain is managed somewhere other than Cloudflare, custom domains
aren't available; moving the nameservers (step 2) is the simplest route.

## Overlays

An overlay is a curated `gitport.toml` for a repo that doesn't ship one. Overlays
live in the main repo:

```
overlays/github.com/<owner>/<repo>.toml            # repo root
overlays/github.com/<owner>/<repo>/<sub/dir>.toml  # a subdirectory (monorepos)
```

For example `overlays/github.com/modelcontextprotocol/servers/src/git.toml` is the
overlay for subdir `src/git`. To upload all of them:

```sh
ADMIN_TOKEN=... npm run sync-overlays                 # to https://gitport.works
ADMIN_TOKEN=... npm run sync-overlays -- --reindex    # also re-index each repo now
GITPORT_REGISTRY_URL=http://localhost:8787 ADMIN_TOKEN=... npm run sync-overlays
npm run sync-overlays -- --dry-run                    # just list what would be sent
```

The registry rejects overlays that don't validate. When a repo has no
`gitport.toml`, `/reindex` uses its overlay and the package shows `"source": "overlay"`.

## Crawler

The cron trigger in `wrangler.toml` runs every 6 hours. Each run:

1. re-indexes the `REFRESH_LIMIT` (default 4) packages that were indexed longest
   ago, and removes packages whose repo or manifest is gone;
2. if `GITHUB_TOKEN` is set, takes the next page of GitHub code search results
   for `filename:gitport.toml` (`CRAWL_LIMIT` per run, default 8) and indexes them.

Each indexed repo costs 3 outgoing requests. The defaults stay under the Workers
Free plan limit of 50 outgoing requests per invocation. On a paid plan you can
raise both limits in `wrangler.toml`.

## Troubleshooting

- **`no such table: packages`**: run the migrations (`--local` or `--remote`).
- **`GitHub API rate limit reached`**: set `GITHUB_TOKEN`.
- **Admin endpoint returns 503**: `ADMIN_TOKEN` isn't set for that environment.
- **Logs from the live Worker**: `npx wrangler tail`.
