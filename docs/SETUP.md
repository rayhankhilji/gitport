# Launch setup: step by step

You already own **gitport.works** and a **GitHub org**. Do these in order; each step says when
it's needed. Nothing here is required to develop locally.

---

## Step 1 — Move the code to your GitHub org (do first, 5 min)

The code currently points at `rayhankhilji/gitport`. Once you tell me the org name (e.g.
`gitport-works`), I'll swap it in these places:
`Cargo.toml` (repository), `npm/package.json` + `npm/bin/gitport.js` (`REPO`),
`registry/src/config.ts` (`GITHUB_REPO`), `README.md`, `src/main.rs` (`init` template).

Then on github.com:
1. In your org → **New repository** → name `gitport` → public → no README.
2. Push this branch there (I can do it once the repo is added to this session), or use
   **Settings → Transfer** on the existing repo to move it into the org.
3. Repo **Settings → General → Default branch** = `main`.

## Step 2 — Cloudflare: deploy gitport.works (when you want the website live, ~20 min)

1. Create a free account at https://dash.cloudflare.com.
2. **Add the domain:** Dashboard → *Add a domain* → `gitport.works` → Free plan. Cloudflare shows
   two nameservers. Go to the registrar where you bought the domain and replace its nameservers
   with those two. Wait until Cloudflare says *Active* (minutes to a few hours).
3. On your computer:
   ```bash
   cd registry
   npm install
   npx wrangler login
   npx wrangler d1 create gitport
   ```
   Copy the printed `database_id` into `registry/wrangler.toml` (replace `REPLACE_ME`).
4. Create the tables and deploy:
   ```bash
   npx wrangler d1 migrations apply gitport --remote
   npx wrangler deploy
   ```
5. Secrets:
   - **GITHUB_TOKEN** lets the crawler search GitHub. Create one at https://github.com/settings/tokens?type=beta
     (fine-grained, *public repositories read-only*, no extra permissions), then:
     `npx wrangler secret put GITHUB_TOKEN`
   - **ADMIN_TOKEN** is for uploading overlays. Make any long random string
     (`openssl rand -hex 32`), save it in a password manager, then:
     `npx wrangler secret put ADMIN_TOKEN`
6. Attach the domain: in `registry/wrangler.toml`, uncomment the `routes` block for
   `gitport.works`, then run `npx wrangler deploy` again. Or use Dashboard → Workers →
   gitport-registry → Settings → Domains → *Add custom domain* → `gitport.works`.
7. Upload the curated overlays:
   ```bash
   ADMIN_TOKEN=<your admin token> node scripts/sync-overlays.mjs --reindex
   ```
8. Open https://gitport.works. You should see the home page.

> Your Cloudflare connector in claude.ai needs re-authorizing (claude.ai → Settings →
> Connectors). After that I can run most of this for you.

## Step 3 — First release: binaries (when you're ready for real users, ~10 min)

1. On GitHub: repo → **Actions** → enable workflows.
2. Tag a release:
   ```bash
   git tag v0.1.0
   git push origin v0.1.0
   ```
3. The `release` workflow builds macOS/Linux/Windows binaries and attaches them to a GitHub
   Release. After that, `curl -fsSL https://gitport.works/install.sh | sh` works.

## Step 4 — npm: `npx @gitport/cli` (~10 min)

The plain name `gitport` on npm belongs to an unrelated 2024 package, so we publish as `@gitport/cli`.
1. Create an account at https://www.npmjs.com/signup and turn on 2FA.
2. Create the org: avatar → *Add Organization* → name `gitport` → free (public packages).
3. Create a token: avatar → *Access Tokens* → *Generate New Token* → **Granular**, packages:
   read+write, scope `@gitport`.
4. GitHub repo → **Settings → Secrets and variables → Actions**:
   - *Secrets* → `NPM_TOKEN` = the token.
   - *Variables* → `PUBLISH_NPM` = `true`.
5. The next tag (`v0.1.1`) publishes automatically. Optional: email the owner of the `gitport`
   package (listed on npmjs.com) and ask whether they'd transfer the name.

## Step 5 — crates.io: `cargo install gitport` (~5 min)

The name `gitport` is still free on crates.io, so claim it early.
1. Sign in at https://crates.io with GitHub.
2. Account settings → verify your email → *API Tokens* → new token with `publish-new` +
   `publish-update`.
3. GitHub repo secrets: `CARGO_REGISTRY_TOKEN` = token; variables: `PUBLISH_CRATES` = `true`.
4. Next tag publishes it. (To reserve the name today: `cargo publish` locally after `cargo login`.)

## Step 6 — Funding (optional, any time)

- GitHub Sponsors for the org: https://github.com/sponsors → *Join the waitlist / set up*.
- Open Collective: https://opencollective.com/create, for transparent spending on the domain and Cloudflare.
- Add a `.github/FUNDING.yml` once those exist.

## Step 7 — Remote sandboxes (optional)

To run tools on a cloud box instead of your machine:
```bash
gitport secret set BOAT_API_KEY        # from https://boat.dev (API keys)
gitport run gh:owner/tool --remote boat -- --help
```
These adapters are **experimental**: they were written from the providers' docs and haven't
been tested with real keys yet.
