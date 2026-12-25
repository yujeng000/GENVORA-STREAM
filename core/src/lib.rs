//! GenVora-Stream core backend (modular monolith).
pub mod api;
pub mod auth;
pub mod cloud;
pub mod config;
pub mod db;
pub mod engine;
pub mod error;
pub mod importer;
pub mod jobs;
pub mod media;
pub mod modules;
pub mod options;
pub mod providers;
pub mod relay;
pub mod sources;
pub mod storage;
pub mod transcode;
pub mod transcribe;
pub mod subtitles;
pub mod system;
pub mod transcript;
pub mod trim;
pub mod translate;
pub mod translation;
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
    /// Relay HLS/MP4 (opt-in).
    pub relay: relay::Relay,
    /// Cache singkat status terpasangnya yt-dlp (menjalankan --version tidak murah).
    pub ytdlp_probe: Mutex<Option<(std::time::Instant, bool)>>,
    /// Cache 60 detik ketersediaan (ffprobe, ffmpeg) untuk /api/health.
    pub tool_probe: tokio::sync::Mutex<Option<(std::time::Instant, bool, bool)>>,
    /// Engine terjemahan (None bila provider/rantai terjemahan tidak diset).
    pub translation: Option<translation::TranslationEngine>,
    /// id upload tus yang sedang menerima PATCH (mencegah dua PATCH bersamaan).
    pub tus_busy: Mutex<HashSet<Uuid>>,
    /// Klien modul cloud generik (None bila GENVORA_CLOUD_URL tidak diset).
    pub cloud: Option<cloud::CloudClient>,
    /// Supervisor proses modul lokal (v0.13.0); tidak men-spawn apa pun
    /// kecuali launcher mengaktifkan mode supervisor.
    pub supervisor: Arc<modules::Supervisor>,
    /// Sesi assisted aktif yang diteruskan Core (id + state saja).
    pub assisted_sessions: cloud::AssistedSessions,
    /// Sampel monitoring resource (v0.14.0); cache singkat di dalamnya.
    pub resources: system::ResourceSampler,
    /// Paling banyak dua ekstraksi thumbnail FFmpeg bersamaan.
    pub thumbnail_gate: Arc<tokio::sync::Semaphore>,
}

pub type SharedState = Arc<AppState>;

/// Membandingkan dua path setelah canonicalize (fallback ke teks bila path belum ada).
pub fn same_path(a: &str, b: &Path) -> bool {
    let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.into());
    let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

impl AppState {
    /// Pengaturan efektif untuk satu video: global + override per video (+ aturan `effective()`).
    pub async fn effective_for(&self, rec: &storage::MediaRecord) -> options::EffectiveOptions {
        let global = self.options.read().await.clone();
        match &rec.overrides {
            Some(ov) => global.with_overrides(ov).effective(),
            None => global.effective(),
        }
    }
}

pub async fn build_app(config: config::Config) -> std::io::Result<Router> {
    build_app_with(config, None).await
}

/// Seperti [`build_app`], tetapi provider terjemahan bisa disuntikkan (dipakai test dan provider baru).
pub async fn build_app_with(config: config::Config, provider: Option<Arc<dyn translation::TranslationProvider>>) -> std::io::Result<Router> {
    let backoff = Duration::from_millis(config.provider_retry_backoff_ms.clamp(0, 10_000));
    let translation = provider.map(|p| {
        translation::TranslationEngine::new(p, Duration::from_secs(config.translation.timeout_secs.clamp(1, 300)))
            .with_retry_policy(config.translation.retries, backoff)
    });
    build_app_with_engines(config, translation).await
}

/// Seperti [`build_app`], tetapi juga mengembalikan state untuk lifecycle
/// supervisor di `main` (start modul + shutdown bersih).
pub async fn build_app_with_state(config: config::Config) -> std::io::Result<(Router, SharedState)> {
    build_app_internal(config, None).await
}

/// Injeksi engine utuh (v0.6): jalur test untuk rantai provider suntikan dengan
/// timeout/retry/backoff per engine. `None` berarti ikuti konfigurasi.
pub async fn build_app_with_engines(
    config: config::Config,
    translation: Option<translation::TranslationEngine>,
) -> std::io::Result<Router> {
    Ok(build_app_internal(config, translation).await?.0)
}

async fn build_app_internal(
    config: config::Config,
    translation: Option<translation::TranslationEngine>,
) -> std::io::Result<(Router, SharedState)> {
    let storage = storage::Storage::new(config.storage_dir.clone()).await?;
    storage.cleanup_stale_tus(Duration::from_secs(48 * 3600)).await;
    let db = db::Db::open(&storage.db_path()).map_err(std::io::Error::other)?;
    let jobs = jobs::JobManager::new(db.clone());
    jobs.recover().await.map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    let auth = auth::Auth::new(config.password.as_ref().map(|p| p.expose()), config.cookie_secure, config.session_ttl_secs);
    let options = RwLock::new(storage.load_options().await);

    let backoff = Duration::from_millis(config.provider_retry_backoff_ms.clamp(0, 10_000));
    let translation = match translation {
        Some(e) => Some(e),
        None => translation::build_chain(&config.translation)
            .map_err(std::io::Error::other)?
            .map(|nodes| translation::TranslationEngine::chain(nodes, config.translation.retries, backoff))
            .transpose()
            .map_err(std::io::Error::other)?,
    };
    let engine = config.engine_url.as_deref().map(engine::EngineClient::from_url).transpose().map_err(std::io::Error::other)?;
    let cloud = config.cloud_url.as_deref()
        .map(|u| cloud::CloudClient::from_url(u, config.cloud_token.clone()))
        .transpose().map_err(std::io::Error::other)?;
    let relay = relay::Relay::new(config.allow_private_urls).map_err(std::io::Error::other)?;
    let supervisor = modules::Supervisor::new(&config, storage.audio_root(), storage.root().to_path_buf());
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
        tool_probe: tokio::sync::Mutex::new(None),
        translation,
        tus_busy: Mutex::new(HashSet::new()),
        cloud,
        supervisor,
        assisted_sessions: cloud::AssistedSessions::default(),
        resources: system::ResourceSampler::default(),
        thumbnail_gate: Arc::new(tokio::sync::Semaphore::new(2)),
    });
    worker::spawn_workers(state.clone());
    Ok((api::router(state.clone()), state))
}
