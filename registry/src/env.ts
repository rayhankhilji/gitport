export interface Env {
  DB: D1Database;
  /** Optional for /reindex (raises GitHub rate limits); required for the cron crawler. */
  GITHUB_TOKEN?: string;
  /** Bearer token for /api/v1/admin/*. Admin endpoints are disabled when unset. */
  ADMIN_TOKEN?: string;
  CRAWL_LIMIT?: string;
  REFRESH_LIMIT?: string;
}

export class HttpError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly details?: Record<string, unknown>,
  ) {
    super(message);
  }
}
