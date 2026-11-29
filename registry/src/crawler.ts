// Cron crawler: discover repos with a gitport.toml via GitHub code search and
// keep already-indexed packages fresh (stars, HEAD commit, manifest changes).
import { deletePackage, getMeta, pruneRateLimits, setMeta, stalePackages } from "./db";
import { HttpError, type Env } from "./env";
import { searchManifests } from "./github";
import { indexRepo } from "./indexer";
import { packageId } from "./refs";

const CODE_SEARCH_MAX = 1000; // GitHub code search never returns more than 1000 results

function intVar(v: string | undefined, dflt: number, max: number): number {
  const n = Number.parseInt(v ?? "", 10);
  return Number.isFinite(n) && n >= 0 ? Math.min(n, max) : dflt;
}

export interface CrawlReport {
  refreshed: number;
  removed: number;
  discovered: number;
  failed: number;
  searched: boolean;
}

export async function crawl(env: Env): Promise<CrawlReport> {
  const report: CrawlReport = { refreshed: 0, removed: 0, discovered: 0, failed: 0, searched: false };
  await pruneRateLimits(env.DB, 2 * 3600);

  // 1. Refresh the stalest packages. Drop ones whose repo or manifest disappeared.
  for (const p of await stalePackages(env.DB, intVar(env.REFRESH_LIMIT, 4, 25))) {
    try {
      await indexRepo(env, p.owner, p.repo, p.subdir);
      report.refreshed++;
    } catch (e) {
      if (e instanceof HttpError && e.status === 404) {
        await deletePackage(env.DB, packageId(p.owner, p.repo), p.subdir);
        report.removed++;
      } else {
        report.failed++;
        console.warn(`refresh ${p.owner}/${p.repo}//${p.subdir}: ${(e as Error).message}`);
      }
    }
  }

  // 2. Discover new manifests (code search requires an authenticated token).
  if (!env.GITHUB_TOKEN) {
    console.log("crawler: GITHUB_TOKEN not set; skipping GitHub code search");
    console.log("crawler:", JSON.stringify(report));
    return report;
  }
  const perPage = intVar(env.CRAWL_LIMIT, 8, 100);
  if (perPage > 0) {
    const page = Math.max(1, Number.parseInt((await getMeta(env.DB, "crawl_page")) ?? "1", 10) || 1);
    try {
      const { hits, total } = await searchManifests(env.GITHUB_TOKEN, page, perPage);
      report.searched = true;
      for (const h of hits) {
        try {
          await indexRepo(env, h.owner, h.repo, h.subdir);
          report.discovered++;
        } catch (e) {
          report.failed++;
          console.warn(`index ${h.owner}/${h.repo}//${h.subdir}: ${(e as Error).message}`);
        }
      }
      const exhausted = total === 0 || page * perPage >= Math.min(total, CODE_SEARCH_MAX);
      await setMeta(env.DB, "crawl_page", String(exhausted ? 1 : page + 1));
    } catch (e) {
      console.warn(`crawler: code search failed: ${(e as Error).message}`);
    }
  }
  console.log("crawler:", JSON.stringify(report));
  return report;
}
