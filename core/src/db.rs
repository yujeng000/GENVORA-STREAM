//! SQLite (rusqlite) dengan migrasi berversi. Semua akses lewat `spawn_blocking`.
use crate::error::ApiError;
use rusqlite::Connection;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

/// Migrasi tinggal di `database/migrations/` dan ditanam saat kompilasi.
const MIGRATIONS: [&str; 3] = [
    include_str!("../../database/migrations/0001_init.sql"),
    include_str!("../../database/migrations/0002_job_params.sql"),
    include_str!("../../database/migrations/0003_provider_attempts.sql"),
];

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("tidak dapat membuka database: {e}"))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")
            .map_err(|e| e.to_string())?;
        Self::migrate(&conn)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    fn migrate(conn: &Connection) -> Result<(), String> {
        let current: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())? as usize;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
            conn.execute_batch(&format!("BEGIN;\n{sql}\nPRAGMA user_version = {};\nCOMMIT;", i + 1))
                .map_err(|e| format!("migrasi {} gagal: {e}", i + 1))?;
        }
        Ok(())
    }

    pub async fn call<T, F>(&self, f: F) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut guard)
        })
        .await
        .map_err(|e| ApiError::Internal(format!("db task: {e}")))?
        .map_err(ApiError::from)
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_0002_to_0003_keeps_jobs_and_adds_provider_attempts() {
        let dir = std::env::temp_dir().join(format!("genvora-db-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        // Database persis seperti ditinggalkan v0.5: migrasi 0001+0002, user_version 2, satu job.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&format!("{}\n{}\nPRAGMA user_version = 2;", MIGRATIONS[0], MIGRATIONS[1])).unwrap();
            conn.execute(
                "INSERT INTO jobs (id, kind, media_id, status, progress, attempts, created_at, updated_at, params) \
                 VALUES ('00000000-0000-4000-8000-000000000001', 'translate', NULL, 'failed', 0.5, 1, 10, 11, '{\"target\":\"id\"}')",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version, 3);
            let (kind, params): (String, String) = conn.query_row("SELECT kind, params FROM jobs", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!((kind.as_str(), params.as_str()), ("translate", "{\"target\":\"id\"}"), "job lama utuh");
            conn.execute(
                "INSERT INTO provider_attempts (created_at, capability, provider, attempt, outcome, error_class, items, succeeded, duration_ms) \
                 VALUES (1, 'tts', 'local2', 2, 'failed', 'timeout', 1, 0, 5)",
                [],
            )
            .unwrap();
            assert!(conn
                .execute(
                    "INSERT INTO provider_attempts (created_at, capability, provider, attempt, outcome, items, succeeded, duration_ms) \
                     VALUES (1, 'video', 'x', 1, 'failed', 1, 0, 5)",
                    [],
                )
                .is_err(), "kemampuan asing ditolak skema");
        }
        drop(db);
        // Membuka ulang tidak menjalankan migrasi dua kali.
        let db = Db::open(&path).unwrap();
        let n: i64 = db.conn.lock().unwrap().query_row("SELECT COUNT(*) FROM provider_attempts", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
