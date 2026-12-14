-- v0.6: riwayat percobaan provider (terjemahan/TTS) untuk halaman pemantauan.
-- Sengaja TANPA teks segmen, URL provider, dan API key; error sudah dibersihkan
-- dan dibatasi panjangnya sebelum ditulis. Health tidak dicatat di sini.
-- Retensi dibatasi di kode (baris terbaru saja).
CREATE TABLE provider_attempts (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at  INTEGER NOT NULL,
    job_id      TEXT,
    media_id    TEXT,
    capability  TEXT NOT NULL CHECK (capability IN ('translation','tts')),
    provider    TEXT NOT NULL,
    attempt     INTEGER NOT NULL,
    outcome     TEXT NOT NULL CHECK (outcome IN ('succeeded','failed')),
    error_class TEXT CHECK (error_class IN ('unavailable','rejected','invalid','timeout')),
    items       INTEGER NOT NULL,
    succeeded   INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    error       TEXT
);
CREATE INDEX idx_provider_attempts_capability ON provider_attempts(capability, id DESC);
