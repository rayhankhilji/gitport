-- gitport.works registry schema (v1)

-- One row per indexed package. A repo can hold several packages (monorepo
-- subdirectories), so the natural key is (id, subdir). `pk` is an explicit
-- INTEGER PRIMARY KEY so the FTS index can use it as a stable rowid.
CREATE TABLE packages (
  pk              INTEGER PRIMARY KEY,
  id              TEXT    NOT NULL,              -- "gh:owner/repo", lowercase
  subdir          TEXT    NOT NULL DEFAULT '',   -- "" for the repo root
  host            TEXT    NOT NULL,              -- "github.com"
  owner           TEXT    NOT NULL,              -- canonical case from the host
  repo            TEXT    NOT NULL,
  name            TEXT    NOT NULL,              -- package.name
  namespace       TEXT    NOT NULL,              -- "@" + lower(owner)
  kind            TEXT    NOT NULL,
  version         TEXT,
  description     TEXT    NOT NULL DEFAULT '',
  license         TEXT,
  keywords        TEXT    NOT NULL DEFAULT '[]', -- JSON array
  commit_sha      TEXT    NOT NULL,
  manifest_sha256 TEXT    NOT NULL,
  manifest        TEXT    NOT NULL,              -- JSON of the parsed manifest
  manifest_toml   TEXT    NOT NULL,              -- raw TOML as fetched
  risk_score      INTEGER NOT NULL,
  risk_grade      TEXT    NOT NULL,
  risk_reasons    TEXT    NOT NULL DEFAULT '[]', -- JSON array
  stars           INTEGER NOT NULL DEFAULT 0,
  source          TEXT    NOT NULL CHECK (source IN ('manifest', 'overlay')),
  indexed_at      TEXT    NOT NULL,              -- ISO-8601 UTC
  UNIQUE (id, subdir)
);

CREATE INDEX packages_ns_name   ON packages (namespace, name);
CREATE INDEX packages_indexed   ON packages (indexed_at);
CREATE INDEX packages_stars     ON packages (stars DESC);

-- Full-text search over packages (external content table).
CREATE VIRTUAL TABLE packages_fts USING fts5 (
  name, description, keywords, owner, repo,
  content = 'packages',
  content_rowid = 'pk',
  tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER packages_ai AFTER INSERT ON packages BEGIN
  INSERT INTO packages_fts (rowid, name, description, keywords, owner, repo)
  VALUES (new.pk, new.name, new.description, new.keywords, new.owner, new.repo);
END;

CREATE TRIGGER packages_ad AFTER DELETE ON packages BEGIN
  INSERT INTO packages_fts (packages_fts, rowid, name, description, keywords, owner, repo)
  VALUES ('delete', old.pk, old.name, old.description, old.keywords, old.owner, old.repo);
END;

CREATE TRIGGER packages_au AFTER UPDATE ON packages BEGIN
  INSERT INTO packages_fts (packages_fts, rowid, name, description, keywords, owner, repo)
  VALUES ('delete', old.pk, old.name, old.description, old.keywords, old.owner, old.repo);
  INSERT INTO packages_fts (rowid, name, description, keywords, owner, repo)
  VALUES (new.pk, new.name, new.description, new.keywords, new.owner, new.repo);
END;

-- Curated manifests for repos that don't ship a gitport.toml.
-- Mirrors overlays/<host>/<owner>/<repo>.toml (repo root, subdir "") and
-- overlays/<host>/<owner>/<repo>/<subdir...>.toml (monorepo subdirectories).
CREATE TABLE overlays (
  host       TEXT NOT NULL,
  owner      TEXT NOT NULL,              -- lowercase
  repo       TEXT NOT NULL,              -- lowercase
  subdir     TEXT NOT NULL DEFAULT '',   -- "" for the repo root, e.g. "src/git"
  toml       TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (host, owner, repo, subdir)
);

-- Fixed-window rate limiting for POST /reindex.
CREATE TABLE rate_limits (
  key          TEXT    PRIMARY KEY,   -- "ip:<addr>" or "repo:<id>//<subdir>"
  window_start INTEGER NOT NULL,      -- unix seconds
  count        INTEGER NOT NULL
);

-- Small key/value store for crawler state (code-search page cursor).
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
