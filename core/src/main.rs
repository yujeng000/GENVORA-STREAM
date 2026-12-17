use genvora_core::{build_app_with_state, config::Config, media};
use tracing_subscriber::EnvFilter;

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("gagal memasang handler SIGTERM");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,tower_http=info")))
        .init();

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Konfigurasi tidak valid: {e}");
            std::process::exit(2);
        }
    };
    if !media::ffprobe_available().await {
        tracing::warn!("ffprobe tidak ditemukan di PATH: upload video akan ditolak sampai FFmpeg terpasang");
    }
    if config.password.is_some() {
        tracing::info!("autentikasi kata sandi aktif");
    } else {
        tracing::warn!("tanpa kata sandi: hanya aman bila diakses dari komputer ini (loopback)");
    }
    let bind = config.bind;
    let supervisor_active = config.supervisor.enabled;
    let (app, state) = build_app_with_state(config).await.expect("gagal menyiapkan storage");
    let listener = tokio::net::TcpListener::bind(bind).await.expect("gagal bind alamat");
    tracing::info!("GenVora-Stream core berjalan di http://{bind}");
    if supervisor_active {
        tracing::info!("supervisor modul aktif: menyalakan modul terkonfigurasi di latar belakang");
        state.supervisor.start_all_background();
    }
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    if supervisor_active {
        tracing::info!("menghentikan modul milik supervisor");
        state.supervisor.shutdown().await;
        state.assisted_sessions.clear();
    }
    result.expect("server berhenti dengan error");
}
