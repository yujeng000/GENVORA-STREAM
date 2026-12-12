//! GenVora-Stream core backend (modular monolith).
pub mod api;
pub mod auth;
pub mod config;
pub mod db;
pub mod engine;
pub mod error;
pub mod importer;
pub mod jobs;
pub mod media;
pub mod options;
pub mod relay;
pub mod sources;
pub mod storage;
pub mod transcode;
pub mod transcribe;
pub mod transcript;
pub mod tus;
pub mod upload;
pub mod url_guard;
pub mod worker;

use axum::Router;
use std::{collections::HashSet, path::Path, sync::Arc, sync::Mutex, time::Duration};
use tokio::sync::RwLock;
use uuid::Uuid;

pub struct AppState {
    pub config: config::Config,
    pub storage: storage::Storage,
    pub options: RwLock<options::ProcessingOptions>,
    pub db: db::Db,
    pub jobs: jobs::JobManager,
    pub auth: auth::Auth,
    /// Klien mesin AI lokal (None bila tidak dikonfigurasi).
    pub engine: Option<engine::EngineClient>,
    /// Satu transkripsi pada satu waktu.
    pub engine_gate: Arc<tokio::sync::Semaphore>,
    /// Cache singkat status terpasangnya yt-dlp (menjalankan --version tidak murah).
    /// Relay HLS/MP4 (opt-in).
    pub relay: relay::Relay,
    pub ytdlp_probe: Mutex<Option<(std::time::Instant, bool)>>,
    /// id upload tus yang sedang menerima PATCH (mencegah dua PATCH bersamaan).
    pub tus_busy: Mutex<HashSet<Uuid>>,
}

pub type SharedState = Arc<AppState>;

/// Membandingkan dua path setelah canonicalize (fallback ke teks bila path belum ada).
pub fn same_path(a: &str, b: &Path) -> bool {
    let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.into());
    let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

pub async fn build_app(config: config::Config) -> std::io::Result<Router> {
    let storage = storage::Storage::new(config.storage_dir.clone()).await?;
    storage.cleanup_stale_tus(Duration::from_secs(48 * 3600)).await;
    let db = db::Db::open(&storage.db_path()).map_err(std::io::Error::other)?;
    let jobs = jobs::JobManager::new(db.clone());
    jobs.recover().await.map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    let auth = auth::Auth::new(config.password.as_deref(), config.cookie_secure, config.session_ttl_secs);
    let options = RwLock::new(storage.load_options().await);

    let engine = config.engine_url.as_deref().map(engine::EngineClient::from_url).transpose().map_err(std::io::Error::other)?;
    let relay = relay::Relay::new(config.allow_private_urls).map_err(std::io::Error::other)?;
    let state: SharedState = Arc::new(AppState {
        config,
        storage,
        options,
        db,
        jobs,
        auth,
        engine,
        engine_gate: Arc::new(tokio::sync::Semaphore::new(1)),
        relay,
        ytdlp_probe: Mutex::new(None),
        tus_busy: Mutex::new(HashSet::new()),
    });
    worker::spawn_workers(state.clone());
    Ok(api::router(state))
}
