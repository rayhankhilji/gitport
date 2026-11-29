// Fetch, validate, score and store one package. Shared by POST /reindex and the cron crawler.
import { getOverlay, getPackage, toPackageJson, upsertPackage, type PackageJson, type PackageRow } from "./db";
import { HttpError, type Env } from "./env";
import { getHeadSha, getManifestAt, getRepo, UpstreamError } from "./github";
import { computeRisk, parseManifest, sha256Hex } from "./manifest";
import { packageId } from "./refs";

export async function indexRepo(env: Env, owner: string, repo: string, subdir: string): Promise<PackageJson> {
  try {
    return await indexRepoInner(env, owner, repo, subdir);
  } catch (e) {
    if (e instanceof UpstreamError) throw new HttpError(e.status, e.message);
    throw e;
  }
}

async function indexRepoInner(env: Env, owner: string, repo: string, subdir: string): Promise<PackageJson> {
  const token = env.GITHUB_TOKEN || undefined;
  const info = await getRepo(owner, repo, token);
  if (info.private) throw new HttpError(404, "repository not found on GitHub (or it is private)");
  const sha = await getHeadSha(info.owner, info.repo, info.defaultBranch, token);

  let source: PackageRow["source"] = "manifest";
  let text = await getManifestAt(info.owner, info.repo, sha, subdir);
  if (text === null) {
    text = await getOverlay(env.DB, "github.com", info.owner, info.repo, subdir);
    source = "overlay";
  }
  const where = `${info.owner}/${info.repo}${subdir ? `//${subdir}` : ""}`;
  if (text === null)
    throw new HttpError(
      404,
      `${where} has no gitport.toml${subdir ? ` in ${subdir}/` : " at its root"} on branch ${info.defaultBranch}, and there is no curated overlay for it. ` +
        "Add a gitport.toml (see https://gitport.works/docs/spec) or contribute an overlay to the gitport repo. " +
        "The gitport CLI can still install it by inferring a manifest.",
    );

  const result = parseManifest(text);
  if (!result.valid || !result.manifest)
    throw new HttpError(422, `${source === "overlay" ? "overlay" : "gitport.toml"} for ${where} is invalid`, {
      errors: result.errors,
      warnings: result.warnings,
    });

  const m = result.manifest;
  const risk = computeRisk(m);
  const id = packageId(info.owner, info.repo);
  const row: PackageRow = {
    id,
    subdir,
    host: "github.com",
    owner: info.owner,
    repo: info.repo,
    name: m.package.name,
    namespace: `@${info.owner.toLowerCase()}`,
    kind: m.package.kind,
    version: m.package.version ?? null,
    description: m.package.description ?? info.description,
    license: m.package.license ?? null,
    keywords: JSON.stringify(m.package.keywords.slice(0, 10)),
    commit_sha: sha,
    manifest_sha256: await sha256Hex(text),
    manifest: JSON.stringify(result.raw),
    manifest_toml: text,
    risk_score: risk.score,
    risk_grade: risk.grade,
    risk_reasons: JSON.stringify(risk.reasons),
    stars: info.stars,
    source,
    indexed_at: new Date().toISOString().replace(/\.\d{3}Z$/, "Z"),
  };
  await upsertPackage(env.DB, row);
  const stored = await getPackage(env.DB, id, subdir);
  return toPackageJson(stored ?? row);
}
