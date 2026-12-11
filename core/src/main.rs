use genvora_core::{build_app, config::Config, media};
use tracing_subscriber::EnvFilter;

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
    let app = build_app(config).await.expect("gagal menyiapkan storage");
    let listener = tokio::net::TcpListener::bind(bind).await.expect("gagal bind alamat");
    tracing::info!("GenVora-Stream core berjalan di http://{bind}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("server berhenti dengan error");
}
