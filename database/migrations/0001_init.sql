-- v0.2: Job Manager + sesi autentikasi.
-- Migrasi dijalankan berurutan dan berversi lewat PRAGMA user_version.
CREATE TABLE jobs (
    id         TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    media_id   TEXT,
    status     TEXT NOT NULL CHECK (status IN ('queued','running','succeeded','failed','cancelled')),
    progress   REAL NOT NULL DEFAULT 0,
    error      TEXT,
    attempts   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_jobs_status ON jobs(status, created_at);
CREATE INDEX idx_jobs_media  ON jobs(media_id);

CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX idx_sessions_expiry ON sessions(expires_at);
