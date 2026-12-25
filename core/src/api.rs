//! Handler HTTP. Kontrak lengkap: shared/contracts/openapi.yaml
use crate::{
    auth,
    error::ApiError,
    jobs::{Job, JobKind},
    media,
    options::{EffectiveOptions, ProcessingOptions, VideoOverrides, AUTO},
    cloud, modules, providers, relay, sources, subtitles, system, transcript, translate, trim, tus, upload,
    storage::MediaRecord,
    url_guard, SharedState,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware,
    response::{sse::{Event, KeepAlive, Sse}, IntoResponse, Response},
    routing::{any, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use serde_json::json;
use std::{convert::Infallible, net::IpAddr, time::{Duration, Instant}};
use tokio_stream::{wrappers::BroadcastStream, Stream, StreamExt};
use tower::ServiceExt;
use tower_http::{
    cors::CorsLayer,
    limit::RequestBodyLimitLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use uuid::Uuid;

pub fn router(state: SharedState) -> Router {
    let limit = state.config.max_upload_bytes.saturating_add(1024 * 1024) as usize;

    let origins: Vec<HeaderValue> = state.config.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE, Method::HEAD])
        .allow_headers([header::CONTENT_TYPE, header::RANGE, "tus-resumable".parse().unwrap(), "upload-offset".parse().unwrap(), "upload-length".parse().unwrap(), "upload-metadata".parse().unwrap()]);

    // Upload multipart: batas ukuran khusus (streaming ke disk). tus: tanpa batas bawaan axum.
    let uploads = Router::new()
        .route("/api/uploads", post(upload::upload))
        .layer(DefaultBodyLimit::disable())
        .layer(RequestBodyLimitLayer::new(limit));
    let tus_routes = Router::new()
        .route("/api/tus", any(tus_collection))
        .route("/api/tus/:id", any(tus_item))
        .layer(DefaultBodyLimit::disable());

    let app = Router::new()
        .merge(uploads)
        .merge(tus_routes)
        .route("/api/health", get(health))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        .route("/api/auth/me", get(auth::me))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/sources/validate", post(validate_source))
        .route("/api/sources/resolve", post(resolve_source))
        .route("/api/sources/import", post(import_source))
        .route("/api/relay", post(relay::create))
        .route("/api/cloud", get(cloud::status))
        .route("/api/cloud/auth/start", post(cloud::auth_start))
        .route("/api/cloud/auth/poll", post(cloud::auth_poll))
        .route("/api/cloud/logout", post(cloud::logout))
        .route("/api/cloud/resolve", post(cloud::resolve))
        .route("/api/cloud/import", post(cloud::import))
        .route("/api/cloud/assisted/sessions", post(cloud::assisted_start))
        .route("/api/cloud/assisted/sessions/:id", get(cloud::assisted_get))
        .route("/api/cloud/assisted/sessions/:id/cancel", post(cloud::assisted_cancel))
        .route("/api/cloud/assisted/sessions/:id/import", post(cloud::assisted_import))
        .route("/api/relay/:id/x", get(relay::fetch))
        .route("/api/media", get(list_media))
        .route("/api/media/:id", get(get_media).delete(delete_media))
        .route("/api/media/:id/stream", get(stream_media))
        .route("/api/media/:id/thumbnail", get(media_thumbnail))
        .route("/api/media/:id/prepare", post(prepare_media))
        .route("/api/media/:id/trim", post(trim_media))
        .route("/api/media/:id/transcribe", post(transcribe_media))
        .route("/api/media/:id/transcript", get(get_transcript).delete(delete_transcript))
        .route("/api/media/:id/transcript.vtt", get(transcript_vtt))
        .route("/api/media/:id/transcript.srt", get(transcript_srt))
        .route("/api/media/:id/settings", get(get_video_settings).put(put_video_settings).delete(delete_video_settings))
        .route("/api/media/:id/translate", post(translate_media))
        .route("/api/media/:id/translation", get(get_translation).delete(delete_translation))
        .route("/api/media/:id/subtitle.vtt", get(subtitle_vtt))
        .route("/api/media/:id/subtitle.srt", get(subtitle_srt))
        .route("/api/translation", get(translation_status))
        .route("/api/providers", get(providers_status))
        .route("/api/providers/history", get(providers_history))
        .route("/api/system/resources", get(system_resources))
        .route("/api/dashboard/stats", get(dashboard_stats))
        .route("/api/modules", get(modules_status))
        .route("/api/modules/start-all", post(modules_start_all))
        .route("/api/modules/:id/start", post(module_start))
        .route("/api/modules/:id/stop", post(module_stop))
        .route("/api/modules/:id/restart", post(module_restart))
        .route("/api/modules/:id/logs", get(module_logs))
        .route("/api/jobs", get(list_jobs))
        .route("/api/jobs/:id", get(get_job).delete(delete_job))
        .route("/api/jobs/:id/cancel", post(cancel_job))
        .route("/api/jobs/:id/retry", post(retry_job))
        .route("/api/events", get(events));

    // Auth hanya untuk rute yang benar-benar ada: /api yang tidak dikenal
    // (termasuk endpoint versi lama yang sudah dihapus) menjawab 404 dengan
    // dan tanpa login, dan tidak pernah jatuh ke fallback SPA.
    let mut app = app
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::require_auth))
        .route("/api", any(api_not_found))
        .route("/api/*rest", any(api_not_found));

    if let Some(dir) = &state.config.web_dir {
        let index = ServeFile::new(dir.join("index.html"));
        app = app.fallback_service(ServeDir::new(dir).fallback(index));
    }

    // Urutan: auth paling dalam (route_layer di atas), CORS di luarnya
    // (preflight dijawab sebelum auth), lalu Host/Origin (sebelum CORS
    // menjawab apa pun), header keamanan, dan trace.
    app.layer(cors)
        .layer(middleware::from_fn_with_state(state.clone(), tus_capabilities))
        .layer(middleware::from_fn_with_state(state.clone(), require_trusted_host))
        .layer(middleware::from_fn_with_state(state.clone(), security_headers))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn api_not_found() -> ApiError {
    ApiError::NotFound
}

/// `CorsLayer` menjawab semua OPTIONS sendiri. OPTIONS tus yang BUKAN preflight CORS
/// (tanpa Access-Control-Request-Method) harus tetap dijawab dengan kemampuan server tus.
async fn tus_capabilities(State(st): State<SharedState>, req: Request, next: middleware::Next) -> Response {
    if req.method() == Method::OPTIONS && req.uri().path().starts_with("/api/tus") && !req.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD) {
        return tus::options(State(st)).await;
    }
    next.run(req).await
}

// ---------- kepercayaan Host/Origin & header keamanan (v0.7) ----------

/// Otoritas `host[:port]` ternormalisasi (huruf kecil, IP kanonis, titik akhir dibuang).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Authority {
    host: String,
    port: Option<u16>,
}

fn parse_port(raw: &str) -> Option<u16> {
    raw.parse::<u16>().ok().filter(|p| *p != 0)
}

fn normalize_host(raw: &str) -> Option<String> {
    let h = raw.strip_suffix('.').unwrap_or(raw).to_ascii_lowercase();
    if let Ok(ip) = h.parse::<IpAddr>() {
        return Some(ip.to_string());
    }
    // Nama host ASCII biasa (browser mengirim punycode); bentuk IP aneh seperti
    // `127.1` atau `0x7f000001` tinggal nama asing dan tidak pernah jadi loopback.
    if h.is_empty() || h.len() > 253 || h.split('.').any(|l| l.is_empty() || l.len() > 63 || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        return None;
    }
    Some(h)
}

/// Mengurai `host`, `host:port`, `[ipv6]:port`, atau IP polos. `None` bila tidak valid.
pub(crate) fn parse_authority(raw: &str) -> Option<Authority> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(|c| c.is_whitespace() || "/@#?\\%".contains(c)) {
        return None;
    }
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(Authority { host: ip.to_string(), port: None });
    }
    if let Some(rest) = raw.strip_prefix('[') {
        let (ip, after) = rest.split_once(']')?;
        let ip: std::net::Ipv6Addr = ip.parse().ok()?;
        let port = match after {
            "" => None,
            a => Some(parse_port(a.strip_prefix(':')?)?),
        };
        return Some(Authority { host: ip.to_string(), port });
    }
    let (host, port) = match raw.split_once(':') {
        Some((h, p)) => (h, Some(parse_port(p)?)),
        None => (raw, None),
    };
    Some(Authority { host: normalize_host(host)?, port })
}

struct Origin {
    scheme: String,
    authority: Authority,
}

impl Origin {
    fn default_port(&self) -> u16 {
        if self.scheme == "https" { 443 } else { 80 }
    }
    fn effective_port(&self) -> u16 {
        self.authority.port.unwrap_or_else(|| self.default_port())
    }
}

/// Origin browser persis `skema://host[:port]` (garis miring akhir ditoleransi
/// untuk konfigurasi); `null`, path, dan skema lain ditolak.
fn parse_origin(raw: &str) -> Option<Origin> {
    let (scheme, rest) = raw.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    Some(Origin { scheme, authority: parse_authority(rest.strip_suffix('/').unwrap_or(rest))? })
}

/// Entri tanpa port cocok dengan port apa pun; entri berport harus persis.
fn authority_matches(entry: &Authority, req: &Authority) -> bool {
    entry.host == req.host && entry.port.map_or(true, |p| req.port == Some(p))
}

fn host_allowed(cfg: &crate::config::Config, host: &Authority) -> bool {
    if host.host == "localhost" || host.host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false) {
        return true;
    }
    // Bind tak tentu (0.0.0.0/::) sengaja tidak memberi izin: nama/IP publiknya
    // harus dinyatakan operator lewat GENVORA_ALLOWED_HOSTS atau origin CORS.
    if !cfg.bind.ip().is_unspecified() && host.host == cfg.bind.ip().to_string() {
        return true;
    }
    cfg.allowed_hosts.iter().filter_map(|h| parse_authority(h)).any(|e| authority_matches(&e, host))
        || cfg.cors_origins.iter().filter_map(|o| parse_origin(o)).any(|o| authority_matches(&o.authority, host))
}

/// `None` terluar = header ganda/bukan teks (tolak); `Some(None)` = tidak ada.
fn single_header<'a>(headers: &'a HeaderMap, name: &header::HeaderName) -> Option<Option<&'a str>> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (None, _) => Some(None),
        (Some(v), None) => v.to_str().ok().map(Some),
        _ => None,
    }
}

fn forbidden(message: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "error": { "code": "forbidden", "message": message } }))).into_response()
}

/// Penangkal DNS rebinding dan CSRF lintas situs.
///
/// `Host` yang ADA harus loopback/localhost, host bind, host origin CORS, atau
/// `GENVORA_ALLOWED_HOSTS`; nama asing (inti rebinding) ditolak 403 untuk semua
/// metode. `Host` yang TIDAK ADA dibiarkan: browser selalu mengirimnya, yang
/// tidak mengirim hanyalah klien non-browser/test dalam proses. Otoritas URI
/// (HTTP/2) dipakai bila header tidak ada.
///
/// Permintaan `/api` yang mengubah keadaan dengan `Origin` harus se-host
/// dengan `Host`-nya atau origin CORS terkonfigurasi persis. Ini mempertahankan
/// same-origin biasa, proxy Vite (`changeOrigin: false`, Host dan Origin sama
/// `localhost:5173`), dan akses langsung dari origin dev terkonfigurasi.
/// Reverse proxy harus meneruskan Host asli, atau origin publiknya dimasukkan
/// ke `GENVORA_CORS_ORIGINS`. Tanpa Origin (curl, test) tidak ada yang diperiksa;
/// GET lintas origin tetap diatur CORS seperti sebelumnya.
async fn require_trusted_host(State(st): State<SharedState>, req: Request, next: middleware::Next) -> Response {
    let Some(host_raw) = single_header(req.headers(), &header::HOST) else {
        return forbidden("Header Host tidak valid.");
    };
    let host_raw = host_raw.or_else(|| req.uri().authority().map(|a| a.as_str()));
    let host = match host_raw {
        Some(raw) => match parse_authority(raw) {
            Some(a) if host_allowed(&st.config, &a) => Some(a),
            _ => return forbidden("Host tidak diizinkan. Untuk nama publik di balik reverse proxy, isi GENVORA_ALLOWED_HOSTS."),
        },
        None => None,
    };
    let path = req.uri().path();
    let state_changing = (path == "/api" || path.starts_with("/api/")) && !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if state_changing {
        let Some(origin_raw) = single_header(req.headers(), &header::ORIGIN) else {
            return forbidden("Header Origin tidak valid.");
        };
        if let Some(raw) = origin_raw {
            let Some(origin) = parse_origin(raw) else {
                return forbidden("Origin tidak diizinkan untuk permintaan ini.");
            };
            let same_host = host.as_ref().map_or(false, |h| h.host == origin.authority.host && h.port.unwrap_or_else(|| origin.default_port()) == origin.effective_port());
            let cors = st.config.cors_origins.iter().filter_map(|o| parse_origin(o)).any(|o| {
                o.scheme == origin.scheme && o.authority.host == origin.authority.host && o.effective_port() == origin.effective_port()
            });
            if !same_host && !cors {
                return forbidden("Origin tidak diizinkan untuk permintaan ini.");
            }
        }
    }
    next.run(req).await
}

/// CSP halaman SPA. Sengaja cukup longgar untuk fitur yang ada: gaya inline
/// React, media/HLS eksternal langsung maupun relay (`http:`/`https:`/`blob:`),
/// dan worker blob hls.js. Skrip tetap hanya dari server ini.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
                   font-src 'self' data:; media-src 'self' blob: http: https:; connect-src 'self' http: https:; \
                   worker-src 'self' blob:; object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'";

/// Header keamanan untuk semua respons (termasuk 403 dan preflight), CSP khusus
/// HTML, dan cache statis: aset Vite ber-hash abadi, index selalu divalidasi.
async fn security_headers(State(st): State<SharedState>, req: Request, next: middleware::Next) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    let mut res = next.run(req).await;
    let status = res.status();
    let html = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map_or(false, |v| v.starts_with("text/html"));
    let h = res.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if html {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    }
    if st.config.web_dir.is_some() && matches!(method, Method::GET | Method::HEAD) && (status.is_success() || status == StatusCode::NOT_MODIFIED) {
        // HTML lebih dulu: fallback SPA juga menjawab aset yang hilang dengan index.
        if html || path == "/" || path.ends_with(".html") {
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        } else if path.starts_with("/assets/") {
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
        }
    }
    res
}

fn parse_id(raw: &str) -> Result<Uuid, ApiError> {
    raw.parse().map_err(|_| ApiError::NotFound)
}

// ---------- tus (dispatch per metode) ----------

async fn tus_collection(State(st): State<SharedState>, req: Request) -> Response {
    match *req.method() {
        Method::POST => tus::create(State(st), req.headers().clone()).await.into_response_lossy(),
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

async fn tus_item(State(st): State<SharedState>, Path(id): Path<String>, req: Request) -> Response {
    let headers = req.headers().clone();
    match *req.method() {
        Method::HEAD => tus::head(State(st), Path(id), headers).await.into_response_lossy(),
        Method::PATCH => tus::patch(State(st), Path(id), headers, req.into_body()).await.into_response_lossy(),
        Method::DELETE => tus::terminate(State(st), Path(id), headers).await.into_response_lossy(),
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

trait IntoResponseLossy {
    fn into_response_lossy(self) -> Response;
}
impl IntoResponseLossy for Result<Response, ApiError> {
    fn into_response_lossy(self) -> Response {
        match self {
            Ok(r) => r,
            Err(e) => e.into_response(),
        }
    }
}

// ---------- health & settings ----------

async fn health(State(st): State<SharedState>) -> Json<serde_json::Value> {
    let (ffprobe, ffmpeg) = tool_availability(&st).await;
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "ffprobe": ffprobe,
        "ffmpeg": ffmpeg,
        "max_upload_bytes": st.config.max_upload_bytes,
        "features": {
            "ytdlp": st.config.ytdlp_enabled,
            "relay": st.config.relay_enabled,
            "ytdlp_installed": ytdlp_installed(&st).await,
            "auth_required": st.auth.required(),
            "transcription": transcription_status(&st).await,
        },
    }))
}

/// Ketersediaan ffprobe/ffmpeg, di-cache 60 detik seperti yt-dlp: health yang
/// sering dipanggil tidak lagi menjalankan dua proses tiap kali. Kunci async
/// dipegang selama pemeriksaan agar panggilan bersamaan tidak beramai-ramai;
/// `media::binary_runs` sendiri berbatas waktu dengan stdin null.
async fn tool_availability(st: &SharedState) -> (bool, bool) {
    let mut cache = st.tool_probe.lock().await;
    if let Some((at, ffprobe, ffmpeg)) = *cache {
        if at.elapsed() < Duration::from_secs(60) {
            return (ffprobe, ffmpeg);
        }
    }
    let (ffprobe, ffmpeg) = tokio::join!(media::ffprobe_available(), media::tool_available("ffmpeg"));
    *cache = Some((Instant::now(), ffprobe, ffmpeg));
    (ffprobe, ffmpeg)
}

/// Apakah yt-dlp terpasang (hanya dicek bila fitur diaktifkan; hasil di-cache 60 detik).
async fn ytdlp_installed(st: &SharedState) -> bool {
    if !st.config.ytdlp_enabled {
        return false;
    }
    if let Some((at, ok)) = *st.ytdlp_probe.lock().unwrap_or_else(|p| p.into_inner()) {
        if at.elapsed() < std::time::Duration::from_secs(60) {
            return ok;
        }
    }
    let ok = media::binary_runs(&st.config.ytdlp_bin, "--version").await;
    *st.ytdlp_probe.lock().unwrap_or_else(|p| p.into_inner()) = Some((std::time::Instant::now(), ok));
    ok
}

/// Status mesin transkripsi: dikonfigurasi, berjalan, dan folder audio-nya cocok dengan backend.
async fn transcription_status(st: &SharedState) -> serde_json::Value {
    let Some(client) = &st.engine else {
        return json!({ "configured": false, "available": false, "engine": null, "model": null, "reason": "GENVORA_ENGINE_URL tidak diset" });
    };
    match client.health().await {
        None => json!({ "configured": true, "available": false, "engine": null, "model": null, "reason": "Mesin tidak berjalan. Jalankan ./scripts/engine.sh" }),
        Some(h) if !crate::same_path(&h.audio_root, &st.storage.audio_root()) => json!({
            "configured": true, "available": false, "engine": h.engine, "model": h.model,
            "reason": "Folder audio mesin berbeda dengan backend (samakan --audio-root)"
        }),
        Some(h) => json!({ "configured": true, "available": true, "engine": h.engine, "model": h.model, "reason": null }),
    }
}

#[derive(Serialize)]
struct SettingsResponse {
    options: ProcessingOptions,
    effective: EffectiveOptions,
}

fn settings_response(o: ProcessingOptions) -> Json<SettingsResponse> {
    Json(SettingsResponse { effective: o.effective(), options: o })
}

async fn get_settings(State(st): State<SharedState>) -> Json<SettingsResponse> {
    settings_response(st.options.read().await.clone())
}

async fn put_settings(State(st): State<SharedState>, Json(body): Json<ProcessingOptions>) -> Result<Json<SettingsResponse>, ApiError> {
    body.validate_source().map_err(ApiError::BadRequest)?;
    let mut new = body.sanitized();
    let mut guard = st.options.write().await;
    // Payload lama yang memuat field inert diterima dan disimpan apa adanya;
    // payload baru tanpa field itu tidak menghapus nilai lama dari berkas.
    if new.dubbing_enabled.is_absent() {
        new.dubbing_enabled = guard.dubbing_enabled.clone();
    }
    st.storage.save_options(&new).await?;
    *guard = new.clone();
    Ok(settings_response(new))
}

// ---------- sumber online ----------

#[derive(Deserialize)]
struct UrlReq {
    url: String,
}

async fn validate_source(State(st): State<SharedState>, Json(req): Json<UrlReq>) -> Json<serde_json::Value> {
    Json(match url_guard::check(&req.url, st.config.allow_private_urls).await {
        Ok(c) => json!({ "ok": true, "kind": c.kind, "normalized_url": c.normalized, "reason": null }),
        Err(e) => json!({ "ok": false, "kind": null, "normalized_url": null, "reason": e.message() }),
    })
}

async fn resolve_source(State(st): State<SharedState>, Json(req): Json<UrlReq>) -> Result<Json<sources::Resolved>, ApiError> {
    if !st.config.ytdlp_enabled {
        return Err(ApiError::Disabled("Ekstraksi yt-dlp tidak diaktifkan (set GENVORA_YTDLP_ENABLED=1).".into()));
    }
    let checked = url_guard::check(&req.url, st.config.allow_private_urls).await.map_err(|e| ApiError::BadRequest(e.message().to_string()))?;
    let resolved = sources::resolve_ytdlp_checked(&st.config.ytdlp_bin, &checked.normalized, st.config.allow_private_urls).await.map_err(ApiError::Unsupported)?;
    Ok(Json(resolved))
}

#[derive(Deserialize)]
struct ImportReq {
    url: String,
    /// Pernyataan pengguna bahwa ia berhak mengunduh video ini. Wajib true.
    #[serde(default)]
    confirm_rights: bool,
}

async fn import_source(State(st): State<SharedState>, Json(req): Json<ImportReq>) -> Result<(StatusCode, Json<Job>), ApiError> {
    if !st.config.ytdlp_enabled {
        return Err(ApiError::Disabled("Impor dari tautan tidak diaktifkan (set GENVORA_YTDLP_ENABLED=1 dan pasang yt-dlp).".into()));
    }
    if !req.confirm_rights {
        return Err(ApiError::BadRequest("Konfirmasi diperlukan: Anda harus berhak mengunduh video ini (milik sendiri, berlisensi bebas, atau diizinkan pemiliknya).".into()));
    }
    let checked = url_guard::check(&req.url, st.config.allow_private_urls).await.map_err(|e| ApiError::BadRequest(e.message().to_string()))?;
    let job = st.jobs.enqueue_with(JobKind::ImportUrl, None, Some(json!({ "url": checked.normalized }))).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

// ---------- media ----------

async fn list_media(State(st): State<SharedState>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!({ "items": st.storage.list_records().await? })))
}

async fn get_media(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<MediaRecord>, ApiError> {
    Ok(Json(st.storage.get_record(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?))
}

async fn ensure_not_trimming(st: &SharedState, id: Uuid) -> Result<(), ApiError> {
    if st.jobs.active_job(id, JobKind::TrimVideo).await?.is_some() {
        return Err(ApiError::Conflict("Video ini sedang dipotong. Batalkan pekerjaan Potong video dulu.".into()));
    }
    Ok(())
}

async fn delete_media(State(st): State<SharedState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    ensure_not_trimming(&st, id).await?;
    st.jobs.purge_media(id).await?; // hentikan konversi yang sedang menulis ke folder ini
    if st.storage.delete(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}

/// Streaming dengan HTTP Range. Menyajikan salinan playback bila sudah ada; file asli tidak diubah.
async fn stream_media(State(st): State<SharedState>, Path(id): Path<String>, req: Request<Body>) -> Result<Response, ApiError> {
    let rec = st.storage.get_record(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?;
    let path = st.storage.stream_file(&rec).await;
    let res = ServeFile::new(path).oneshot(req).await.map_err(|e| ApiError::Internal(format!("{e:?}")))?;
    let mut res = res.map(Body::new).into_response();
    res.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(res)
}


/// Monitoring resource mesin + modul GenVora (v0.14.0), terautentikasi dan
/// hanya baca. Metrik yang tidak terbaca adalah null; UI menampilkannya
/// sebagai "tidak tersedia", bukan 0.
async fn system_resources(State(st): State<SharedState>) -> Json<system::SystemResources> {
    let mut modules = st.supervisor.pid_snapshot().await;
    // Baris "application" adalah Core sendiri; modul status-only lain tidak
    // pernah diberi PID proses asing.
    for (id, pid) in &mut modules {
        if id == "application" && pid.is_none() {
            *pid = Some(std::process::id());
        }
    }
    Json(st.resources.sample(st.storage.root(), &modules))
}


/// Statistik dashboard padat (rev3, terautentikasi, hanya baca): agregat job
/// nyata agar KPI/grafik akurat melewati batas halaman daftar job.
async fn dashboard_stats(
    State(st): State<SharedState>,
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> Result<Json<crate::jobs::DashboardStats>, ApiError> {
    let days = query_clamped(&q, "days", 30, 7, 90)?;
    Ok(Json(st.jobs.dashboard_stats(days).await?))
}

/// Thumbnail frame asli video (v0.14.0). Dibuat malas saat pertama diminta
/// (video lama ikut dapat), di-cache di storage/thumbnails/<id>.jpg, dan
/// ikut terhapus bersama media. Gagal ekstrak -> 404 jujur; UI menampilkan
/// tile ikon/resolusi/durasi, bukan gambar stok.
async fn media_thumbnail(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let dest = st.storage.thumbnail_path(id);
    if !thumbnail_cache_valid(&st, &dest).await {
        let _permit = st.thumbnail_gate.clone().acquire_owned().await.map_err(|_| ApiError::Internal("gerbang thumbnail tertutup".into()))?;
        // Peminta bersamaan lain mungkin sudah mengisi cache saat kita menunggu.
        if !thumbnail_cache_valid(&st, &dest).await {
            generate_thumbnail(&st, &rec, &dest).await?;
        }
    }
    let bytes = tokio::fs::read(&dest).await.map_err(|_| ApiError::NotFound)?;
    if bytes.is_empty() || bytes.len() as u64 > media::MAX_THUMBNAIL_BYTES || bytes[..3.min(bytes.len())] != [0xFF, 0xD8, 0xFF] {
        return Err(ApiError::NotFound);
    }
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    Ok(res)
}

/// Cache hanya sah bila berkas biasa (bukan symlink), di dalam folder
/// thumbnails storage, dan berukuran wajar.
async fn thumbnail_cache_valid(st: &SharedState, dest: &std::path::Path) -> bool {
    let Ok(meta) = tokio::fs::symlink_metadata(dest).await else { return false };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() == 0 || meta.len() > media::MAX_THUMBNAIL_BYTES {
        return false;
    }
    match (tokio::fs::canonicalize(dest).await, tokio::fs::canonicalize(st.storage.thumbnails_dir()).await) {
        (Ok(file), Ok(dir)) => file.starts_with(dir),
        _ => false,
    }
}

async fn generate_thumbnail(st: &SharedState, rec: &MediaRecord, dest: &std::path::Path) -> Result<(), ApiError> {
    // Sumber harus berkas biasa di dalam uploads/<id>/; symlink yang
    // menunjuk keluar storage ditolak, bukan diikuti diam-diam.
    let source = st.storage.media_file(rec);
    let source_meta = tokio::fs::symlink_metadata(&source).await.map_err(|_| ApiError::NotFound)?;
    if !source_meta.is_file() {
        return Err(ApiError::NotFound);
    }
    let canonical_source = tokio::fs::canonicalize(&source).await.map_err(|_| ApiError::NotFound)?;
    let canonical_dir = tokio::fs::canonicalize(st.storage.media_dir(rec.id)).await.map_err(|_| ApiError::NotFound)?;
    if !canonical_source.starts_with(&canonical_dir) {
        return Err(ApiError::NotFound);
    }
    tokio::fs::create_dir_all(st.storage.thumbnails_dir()).await?;
    if let Ok(meta) = tokio::fs::symlink_metadata(dest).await {
        if meta.file_type().is_symlink() || !meta.is_file() {
            // Cache rusak/symlink tidak ditimpa lewat rename mengikuti tautan.
            let _ = tokio::fs::remove_file(dest).await;
        }
    }
    let tmp = st.storage.thumbnails_dir().join(format!(".{}-{}.tmp.jpg", rec.id, Uuid::new_v4()));
    let result = media::extract_thumbnail(&canonical_source, rec.info.duration_secs, &tmp).await;
    match result {
        Ok(()) => {
            tokio::fs::rename(&tmp, dest).await?;
            Ok(())
        }
        Err(_) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(ApiError::NotFound)
        }
    }
}

async fn prepare_media(State(st): State<SharedState>, Path(id): Path<String>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
    ensure_not_trimming(&st, id).await?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    if rec.browser_playable || rec.playback_file.is_some() {
        return Err(ApiError::Conflict("Video ini sudah dapat diputar di browser".into()));
    }
    Ok((StatusCode::ACCEPTED, Json(st.jobs.enqueue(JobKind::PreparePlayback, Some(id)).await?)))
}

/// Potong bagian video yang sudah ada (v0.15.0). UI selalu mengirim
/// keep_original=false: sumber dihapus sesudah potongan terverifikasi.
async fn trim_media(State(st): State<SharedState>, Path(id): Path<String>, Json(req): Json<trim::TrimRequest>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let job = trim::enqueue_trim(&st, &rec, &req, Uuid::new_v4()).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

// ---------- transkrip ----------

#[derive(Deserialize)]
struct TranscribeReq {
    #[serde(default)]
    language: Option<String>,
}

async fn transcribe_media(State(st): State<SharedState>, Path(id): Path<String>, Json(req): Json<TranscribeReq>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
    ensure_not_trimming(&st, id).await?;
    if st.engine.is_none() {
        return Err(ApiError::Disabled("Mesin transkripsi tidak dikonfigurasi (GENVORA_ENGINE_URL).".into()));
    }
    let language = match req.language.as_deref().map(|l| l.trim().to_ascii_lowercase()) {
        None => None,
        Some(l) if l.is_empty() || l == "auto" => None,
        Some(l) if crate::options::valid_language(&l) => Some(l),
        Some(_) => return Err(ApiError::BadRequest("Kode bahasa tidak valid".into())),
    };
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    if rec.info.audio.is_empty() {
        return Err(ApiError::Conflict("Video ini tidak memiliki track audio".into()));
    }
    if rec.transcript.is_some() {
        return Err(ApiError::Conflict("Transkrip sudah ada. Hapus dulu untuk membuat ulang.".into()));
    }
    let job = st.jobs.enqueue_with(JobKind::Transcribe, Some(id), Some(json!({ "language": language }))).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

async fn get_transcript(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<transcript::Transcript>, ApiError> {
    Ok(Json(st.storage.load_transcript(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?))
}

async fn delete_transcript(State(st): State<SharedState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    if rec.transcript.is_none() {
        return Err(ApiError::NotFound);
    }
    st.jobs.purge_media_kind(id, JobKind::Translate).await?; // terjemahan berasal dari transkrip ini
    st.storage.delete_transcript(id).await?; // folder subtitle (termasuk terjemahan) ikut dihapus
    // Berkas lama di folder audio dan field inert metadata tidak disentuh:
    // keduanya hanya ikut hilang bila medianya sendiri dihapus.
    st.storage.update_record(id, |r| {
        r.transcript = None;
        r.translations.clear();
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn transcript_text(st: &SharedState, id: &str, ext: &str) -> Result<Response, ApiError> {
    let id = parse_id(id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let t = st.storage.load_transcript(id).await?.ok_or(ApiError::NotFound)?;
    let (body, ctype) = match ext {
        "vtt" => (transcript::to_vtt(&t), "text/vtt; charset=utf-8"),
        _ => (transcript::to_srt(&t), "application/x-subrip; charset=utf-8"),
    };
    let mut res = body.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if ext == "srt" {
        let name = transcript::download_name(&rec.display_name, "srt");
        h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")).unwrap_or_else(|_| HeaderValue::from_static("attachment")));
    }
    Ok(res)
}

async fn transcript_vtt(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    transcript_text(&st, &id, "vtt").await
}

async fn transcript_srt(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    transcript_text(&st, &id, "srt").await
}

// ---------- jobs ----------

/// Angka query yang dibatasi; bukan angka adalah 400, bukan diam-diam bawaan.
fn query_clamped(q: &HashMap<String, String>, key: &str, default: i64, min: i64, max: i64) -> Result<u32, ApiError> {
    match q.get(key) {
        None => Ok(default as u32),
        Some(v) => v
            .trim()
            .parse::<i64>()
            .map(|n| n.clamp(min, max) as u32)
            .map_err(|_| ApiError::BadRequest(format!("{key} harus angka"))),
    }
}

/// Daftar job tersaring dan berhalaman. Tanpa query perilakunya halaman lama
/// (200 pertama), hanya urutannya yang disengaja baru: aktif lebih dulu
/// (running, lalu queued terlama), baru selesai terbaru — lihat
/// `JobManager::list_page`. `total` selalu jumlah seluruh yang cocok.
async fn list_jobs(State(st): State<SharedState>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<Json<serde_json::Value>, ApiError> {
    let limit = query_clamped(&q, "limit", 200, 1, 500)?;
    let offset = query_clamped(&q, "offset", 0, 0, 1_000_000)?;
    let status = match q.get("status").map(|v| v.trim()) {
        None | Some("") => None,
        Some(v) => Some(crate::jobs::JobStatus::parse(v).ok_or_else(|| ApiError::BadRequest("status harus queued, running, succeeded, failed, atau cancelled".into()))?),
    };
    let kind = match q.get("kind").map(|v| v.trim()) {
        None | Some("") => None,
        Some(v) => Some(JobKind::parse(v).ok_or_else(|| ApiError::BadRequest("kind tidak dikenal".into()))?),
    };
    let (items, total) = st.jobs.list_page(limit, offset, status, kind).await?;
    Ok(Json(json!({ "items": items, "total": total, "limit": limit, "offset": offset })))
}

async fn get_job(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    Ok(Json(st.jobs.get(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?))
}

async fn delete_job(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> Result<StatusCode, ApiError> {
    let expected = match q.get("expected_status").map(|v| v.trim()) {
        None | Some("") => None,
        Some(v) => Some(crate::jobs::JobStatus::parse(v).ok_or_else(|| {
            ApiError::BadRequest("expected_status harus queued, running, succeeded, failed, atau cancelled".into())
        })?),
    };
    st.jobs.delete_expected(parse_id(&id)?, expected).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel_job(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    Ok(Json(st.jobs.cancel(parse_id(&id)?).await?))
}

async fn retry_job(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    let job = st.jobs.get(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?;
    if let Some(m) = job.media_id {
        if st.storage.get_record(m).await?.is_none() {
            return Err(ApiError::Conflict("Media untuk job ini sudah dihapus".into()));
        }
    }
    Ok(Json(st.jobs.retry(job.id).await?))
}

/// Satu event aliran job. Penerima yang tertinggal (`Lagged`) tidak lagi
/// dibuang diam-diam: klien menerima `resync` dan harus mengambil ulang
/// daftar job, karena event yang hilang tidak dapat direkonstruksi.
fn job_event(r: Result<crate::jobs::JobEvent, tokio_stream::wrappers::errors::BroadcastStreamRecvError>) -> Option<(&'static str, serde_json::Value)> {
    use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
    match r {
        Ok(crate::jobs::JobEvent::Updated(job)) => serde_json::to_value(job).ok().map(|v| ("job", v)),
        Ok(crate::jobs::JobEvent::Deleted { id }) => Some(("job_deleted", json!({ "id": id }))),
        Err(BroadcastStreamRecvError::Lagged(skipped)) => Some(("resync", json!({ "skipped": skipped }))),
    }
}

/// Server-Sent Events: setiap perubahan job dikirim sebagai event `job`, dan
/// `resync` bila klien tertinggal. (SSE dipilih daripada WebSocket: aliran
/// satu arah, reconnect otomatis, lewat HTTP biasa.)
async fn events(State(st): State<SharedState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(st.jobs.subscribe())
        .filter_map(job_event)
        .filter_map(|(name, data)| Event::default().event(name).json_data(&data).ok())
        .map(Ok);
    Sse::new(stream).keep_alive(KeepAlive::default())
}

// ---------- pengaturan per video (v0.4) ----------

#[derive(Serialize)]
struct VideoSettingsResponse {
    /// Pengaturan global (default).
    global: ProcessingOptions,
    /// Hanya field yang ditimpa untuk video ini; `null` = ikuti global.
    overrides: VideoOverrides,
    /// Nilai yang dipakai pipeline untuk video ini.
    effective: EffectiveOptions,
}

async fn video_settings_response(st: &SharedState, rec: &MediaRecord) -> Json<VideoSettingsResponse> {
    let global = st.options.read().await.clone();
    let overrides = rec.overrides.clone().unwrap_or_default();
    Json(VideoSettingsResponse { effective: global.with_overrides(&overrides).effective(), global, overrides })
}

async fn get_video_settings(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<VideoSettingsResponse>, ApiError> {
    let rec = st.storage.get_record(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?;
    Ok(video_settings_response(&st, &rec).await)
}

async fn put_video_settings(State(st): State<SharedState>, Path(id): Path<String>, Json(body): Json<VideoOverrides>) -> Result<Json<VideoSettingsResponse>, ApiError> {
    let mut ov = body.validated().map_err(ApiError::BadRequest)?;
    let rec = st
        .storage
        .update_record(parse_id(&id)?, |r| {
            // Field inert lama dipertahankan apa adanya bila payload baru
            // tidak memuatnya; payload lama yang memuatnya disimpan inert.
            if ov.dubbing_enabled.is_absent() {
                if let Some(old) = &r.overrides {
                    ov.dubbing_enabled = old.dubbing_enabled.clone();
                }
            }
            r.overrides = (!ov.is_empty() || !ov.dubbing_enabled.is_absent()).then_some(ov);
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(video_settings_response(&st, &rec).await)
}

async fn delete_video_settings(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<VideoSettingsResponse>, ApiError> {
    // Override aktif dihapus; field inert lama tetap di berkas demi rollback.
    let rec = st
        .storage
        .update_record(parse_id(&id)?, |r| {
            let inert = r.overrides.as_ref().map(|o| o.dubbing_enabled.clone()).unwrap_or_default();
            r.overrides = (!inert.is_absent()).then(|| VideoOverrides { dubbing_enabled: inert, ..Default::default() });
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(video_settings_response(&st, &rec).await)
}

// ---------- terjemahan (v0.4) ----------

/// Status rantai terjemahan: field lama tetap (`provider` = utama,
/// `available` = ada yang sehat), `providers` adalah rantai utuhnya.
async fn translation_status_value(st: &SharedState) -> serde_json::Value {
    let Some(engine) = &st.translation else {
        return json!({
            "configured": false, "available": false, "provider": null, "providers": [],
            "retries": st.config.translation.retries,
            "reason": "Provider terjemahan belum dikonfigurasi (GENVORA_TRANSLATION_PROVIDER atau GENVORA_TRANSLATION_PROVIDERS)."
        });
    };
    let providers = engine.health_all().await;
    let available = providers.iter().any(|p| p.available);
    json!({
        "configured": true,
        "available": available,
        "provider": engine.info(),
        "providers": providers,
        "retries": engine.retries(),
        "reason": if available { None } else { providers.first().and_then(|p| p.reason.clone()) },
    })
}

async fn translation_status(State(st): State<SharedState>) -> Json<serde_json::Value> {
    Json(translation_status_value(&st).await)
}

/// Bahasa tujuan efektif untuk video ini, atau `?lang=` bila diberikan (divalidasi).
fn lang_or_effective(q: &HashMap<String, String>, effective_target: &str) -> Result<String, ApiError> {
    match q.get("lang").map(|l| l.trim().to_ascii_lowercase()) {
        None => Ok(effective_target.to_string()),
        Some(l) if crate::options::valid_language(&l) => Ok(l),
        Some(_) => Err(ApiError::BadRequest("Kode bahasa tidak valid".into())),
    }
}

async fn translate_media(State(st): State<SharedState>, Path(id): Path<String>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
    ensure_not_trimming(&st, id).await?;
    let engine = st.translation.as_ref().ok_or_else(|| ApiError::Disabled("Provider terjemahan belum dikonfigurasi (GENVORA_TRANSLATION_PROVIDER).".into()))?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let eff = st.effective_for(&rec).await;
    // Saklar OFF (global atau per video) -> tidak ada job, tidak ada panggilan ke provider.
    if !eff.options.translation_enabled {
        return Err(ApiError::Conflict("Terjemahan dimatikan untuk video ini".into()));
    }
    let Some(info) = &rec.transcript else {
        return Err(ApiError::Conflict("Transkrip belum tersedia. Buat transkrip terlebih dahulu.".into()));
    };
    let source = translate::resolve_source(&eff.options.source_language, &info.language);
    let target = eff.options.target_language.clone();
    if source != AUTO && source == target {
        return Err(ApiError::Conflict("Bahasa sumber dan bahasa tujuan sama; tidak ada yang perlu diterjemahkan".into()));
    }
    engine.check_languages(&source, &target).map_err(ApiError::Conflict)?;
    let transcript = st.storage.load_transcript(id).await?.ok_or_else(|| ApiError::Conflict("Transkrip belum tersedia".into()))?;
    if let Some(t) = st.storage.load_translation(id, &target).await? {
        // Lengkap dan segar tetap konflik walau rantai berubah (kecuali mock/nyata).
        if t.is_reusable_for(id, &transcript, &source, &target, &engine.refs()) && t.is_complete() {
            return Err(ApiError::Conflict("Terjemahan ke bahasa ini sudah ada. Hapus dulu untuk membuat ulang.".into()));
        }
    }
    let job = st.jobs.enqueue_with(JobKind::Translate, Some(id), Some(json!({ "source": source, "target": target }))).await?;
    // enqueue mengembalikan job aktif yang sudah ada; jangan diam-diam menganggapnya sama bila bahasanya beda.
    if job.params.as_ref().and_then(|p| p["target"].as_str()) != Some(target.as_str()) {
        return Err(ApiError::Conflict("Penerjemahan ke bahasa lain sedang berjalan untuk video ini. Tunggu selesai atau batalkan dulu.".into()));
    }
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// Terjemahan yang masih berlaku untuk transkrip saat ini (basi/berbeda versi/segmen diubah -> tidak ada).
/// Yang divalidasi hanya yang objektif dari berkas + transkrip; sumber/provider tidak dicocokkan
/// dengan konfigurasi saat ini (lihat `Translation::matches_transcript`).
async fn fresh_translation(st: &SharedState, id: uuid::Uuid, lang: &str) -> Result<Option<translate::Translation>, ApiError> {
    let Some(t) = st.storage.load_translation(id, lang).await? else { return Ok(None) };
    let Some(transcript) = st.storage.load_transcript(id).await? else { return Ok(None) };
    Ok(t.matches_transcript(id, &transcript, lang).then_some(t))
}

async fn get_translation(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<Json<translate::Translation>, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let lang = lang_or_effective(&q, &st.effective_for(&rec).await.options.target_language)?;
    Ok(Json(fresh_translation(&st, id, &lang).await?.ok_or(ApiError::NotFound)?))
}

async fn delete_translation(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let lang = lang_or_effective(&q, &st.effective_for(&rec).await.options.target_language)?;
    st.jobs.purge_media_kind(id, JobKind::Translate).await?;
    let existed = st.storage.delete_translation(id, &lang).await?;
    // Berkas lama di folder audio dan field inert metadata tidak disentuh.
    st.storage.update_record(id, |r| r.translations.retain(|x| x.target_language != lang)).await?;
    if !existed {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn subtitle_file(st: &SharedState, id: &str, q: &HashMap<String, String>, ext: &str) -> Result<Response, ApiError> {
    let id = parse_id(id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let eff = st.effective_for(&rec).await;
    let mode = match q.get("mode").map(String::as_str) {
        Some(m) => subtitles::CueMode::parse(m).ok_or_else(|| ApiError::BadRequest("mode harus original, translated, atau both".into()))?,
        None => match eff.options.subtitle_mode {
            crate::options::SubtitleMode::Off => return Err(ApiError::BadRequest("Subtitle dimatikan untuk video ini".into())),
            crate::options::SubtitleMode::Original => subtitles::CueMode::Original,
            crate::options::SubtitleMode::Translated => subtitles::CueMode::Translated,
            crate::options::SubtitleMode::Both => subtitles::CueMode::Both,
        },
    };
    let lang = lang_or_effective(q, &eff.options.target_language)?;
    let t = st.storage.load_transcript(id).await?.ok_or(ApiError::NotFound)?;
    let tr = if mode == subtitles::CueMode::Original { None } else { fresh_translation(st, id, &lang).await? };
    if mode == subtitles::CueMode::Translated && tr.is_none() {
        return Err(ApiError::NotFound); // subtitle terjemahan hanya ada bila hasilnya tersedia
    }
    let cues = subtitles::cues(&t, tr.as_ref(), mode);
    let (body, ctype) = if ext == "vtt" { (subtitles::to_vtt(&cues), "text/vtt; charset=utf-8") } else { (subtitles::to_srt(&cues), "application/x-subrip; charset=utf-8") };
    let mut res = body.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if ext == "srt" {
        let suffix = match mode {
            subtitles::CueMode::Original => "",
            subtitles::CueMode::Translated => ".translated",
            subtitles::CueMode::Both => ".bilingual",
        };
        let name = transcript::download_name(&rec.display_name, &format!("{lang}{suffix}.srt"));
        h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")).unwrap_or_else(|_| HeaderValue::from_static("attachment")));
    }
    Ok(res)
}

async fn subtitle_vtt(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    subtitle_file(&st, &id, &q, "vtt").await
}

async fn subtitle_srt(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    subtitle_file(&st, &id, &q, "srt").await
}

// ---------- pemantauan provider (v0.6, terautentikasi seperti /api lain) ----------

/// Rantai terjemahan, hitungan job, konkurensi, dan versi. Tanpa URL, key,
/// atau biaya/kuota karangan; `/api/health` publik tetap tanpa detail provider.

// ---------- modul & mesin (v0.13.0) ----------

async fn active_work_map(st: &SharedState) -> Result<HashMap<modules::ModuleId, modules::ActiveWork>, ApiError> {
    let (transcribe_q, transcribe_r) = st.jobs.active_counts(JobKind::Transcribe).await?;
    let (translate_q, translate_r) = st.jobs.active_counts(JobKind::Translate).await?;
    let (cloud_q, cloud_r) = st.jobs.active_counts(JobKind::ImportCloud).await?;
    let mut map = HashMap::new();
    map.insert(modules::ModuleId::Whisper, modules::ActiveWork { queued: transcribe_q, running: transcribe_r, assisted_sessions: 0 });
    for id in [modules::ModuleId::Hymt3, modules::ModuleId::Nllb, modules::ModuleId::Ollama, modules::ModuleId::LibreTranslate] {
        map.insert(id, modules::ActiveWork { queued: translate_q, running: translate_r, assisted_sessions: 0 });
    }
    map.insert(modules::ModuleId::Cloud, modules::ActiveWork {
        queued: cloud_q,
        running: cloud_r,
        assisted_sessions: st.assisted_sessions.active_count(),
    });
    Ok(map)
}

async fn modules_status(State(st): State<SharedState>) -> Result<Json<modules::ModulesResponse>, ApiError> {
    let active = active_work_map(&st).await?;
    let mut response = st.supervisor.statuses(&active).await;
    let (ffprobe, ffmpeg) = tool_availability(&st).await;
    let ytdlp = if st.config.ytdlp_enabled {
        if ytdlp_installed(&st).await { "yt-dlp terpasang" } else { "yt-dlp belum terpasang" }
    } else {
        "yt-dlp dimatikan"
    };
    for module in &mut response.modules {
        if module.id == "tools" {
            module.detail = format!(
                "FFmpeg {} · FFprobe {} · {ytdlp}; hanya berjalan saat ada job.",
                if ffmpeg { "tersedia" } else { "tidak ditemukan" },
                if ffprobe { "tersedia" } else { "tidak ditemukan" },
            );
        }
    }
    Ok(Json(response))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ModuleActionReq {
    #[serde(default)]
    confirm_active: bool,
}

fn module_error_response(error: modules::ModuleActionError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let code = if error.status == 404 { "not_found" } else if error.status == 409 { "conflict" } else { "upstream" };
    (status, Json(json!({
        "error": { "code": code, "message": error.message },
        "module": error.module,
    }))).into_response()
}

fn parse_module_action_body(body: &axum::body::Bytes) -> Result<ModuleActionReq, Response> {
    if body.is_empty() {
        return Ok(ModuleActionReq::default());
    }
    serde_json::from_slice(body).map_err(|_| {
        (StatusCode::BAD_REQUEST, Json(json!({
            "error": { "code": "bad_request", "message": "Body aksi modul tidak valid; hanya confirm_active yang diterima." },
            "module": null,
        }))).into_response()
    })
}

fn parse_module_id(raw: &str) -> Result<modules::ModuleId, Response> {
    modules::ModuleId::parse(raw).ok_or_else(|| {
        (StatusCode::NOT_FOUND, Json(json!({
            "error": { "code": "not_found", "message": "Modul tidak dikenal." },
            "module": null,
        }))).into_response()
    })
}

async fn module_start(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    if let Err(response) = parse_module_action_body(&body) { return response; }
    let id = match parse_module_id(&id) { Ok(id) => id, Err(response) => return response };
    let active = match active_work_map(&st).await {
        Ok(active) => active,
        Err(error) => return error.into_response(),
    };
    match st.supervisor.start(id, active.get(&id).copied().unwrap_or_default()).await {
        Ok(status) => Json(status).into_response(),
        Err(error) => module_error_response(error),
    }
}

async fn confirmation_response(
    st: &SharedState,
    id: modules::ModuleId,
    action: &str,
    active: &HashMap<modules::ModuleId, modules::ActiveWork>,
) -> Option<Response> {
    let work = active.get(&id).copied().unwrap_or_default();
    if work.total() == 0 {
        return None;
    }
    let status = st.supervisor.status(id, work).await?;
    if status.pid.is_none() {
        return None;
    }
    let impact = match id {
        modules::ModuleId::Whisper => "Job transkripsi yang berjalan dapat gagal; job antre yang mulai saat Whisper mati juga dapat gagal.".to_string(),
        modules::ModuleId::Hymt3 | modules::ModuleId::Nllb => {
            let all = st.supervisor.statuses(active).await;
            let fallback_ready = all.modules.iter().any(|m| {
                m.id != id.as_str()
                    && matches!(m.id.as_str(), "hymt3" | "nllb" | "ollama" | "libretranslate")
                    && m.ready
            });
            if fallback_ready {
                "Panggilan terjemahan berjalan dapat gagal lalu pindah ke provider cadangan yang siap; segmen tersimpan mengikuti resume yang ada.".into()
            } else {
                "Panggilan terjemahan berjalan dapat gagal/retry dan job translate dapat gagal karena tidak ada provider cadangan yang siap; segmen tersimpan mengikuti resume yang ada.".into()
            }
        }
        modules::ModuleId::Cloud => "Sesi unduhan terbantu di memori modul akan hilang dan alur harus dimulai lagi dari tautan; berkas browser yang sudah selesai tetap di folder unduhan. Job impor yang mengklaim/menyalin dapat gagal atau perlu retry, dan sumber tidak dihapus sebelum impor berhasil.".into(),
        _ => "Pekerjaan aktif dapat gagal.".into(),
    };
    let verb = if action == "restart" { "Restart" } else { "Matikan" };
    Some((StatusCode::CONFLICT, Json(json!({
        "error": {
            "code": "confirmation_required",
            "message": format!("{verb} {} sekarang? Ada {} pekerjaan aktif ({} berjalan, {} antre, {} sesi terbantu). {impact}", status.name, work.total(), work.running, work.queued, work.assisted_sessions),
        },
        "module": status,
        "active_work": work,
        "requires_confirmation": true,
    }))).into_response())
}

async fn module_stop(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let id = match parse_module_id(&id) { Ok(id) => id, Err(response) => return response };
    let confirm = match parse_module_action_body(&body) { Ok(req) => req.confirm_active, Err(response) => return response };
    let active = match active_work_map(&st).await {
        Ok(active) => active,
        Err(error) => return error.into_response(),
    };
    if !confirm {
        if let Some(response) = confirmation_response(&st, id, "stop", &active).await {
            return response;
        }
    }
    match st.supervisor.stop(id, active.get(&id).copied().unwrap_or_default()).await {
        Ok(status) => Json(status).into_response(),
        Err(error) => module_error_response(error),
    }
}

async fn module_restart(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let id = match parse_module_id(&id) { Ok(id) => id, Err(response) => return response };
    let confirm = match parse_module_action_body(&body) { Ok(req) => req.confirm_active, Err(response) => return response };
    let active = match active_work_map(&st).await {
        Ok(active) => active,
        Err(error) => return error.into_response(),
    };
    if !confirm {
        if let Some(response) = confirmation_response(&st, id, "restart", &active).await {
            return response;
        }
    }
    match st.supervisor.restart(id, active.get(&id).copied().unwrap_or_default()).await {
        Ok(status) => Json(status).into_response(),
        Err(error) => module_error_response(error),
    }
}

async fn modules_start_all(
    State(st): State<SharedState>,
    body: axum::body::Bytes,
) -> Response {
    if let Err(response) = parse_module_action_body(&body) { return response; }
    let active = match active_work_map(&st).await {
        Ok(active) => active,
        Err(error) => return error.into_response(),
    };
    Json(st.supervisor.start_all(&active).await).into_response()
}

async fn module_logs(
    State(st): State<SharedState>,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let id = match parse_module_id(&id) { Ok(id) => id, Err(response) => return response };
    let limit = match query_clamped(&q, "limit", 50, 1, 200) {
        Ok(limit) => limit as usize,
        Err(error) => return error.into_response(),
    };
    match st.supervisor.logs(id, limit) {
        Ok(lines) => Json(json!({ "id": id.as_str(), "lines": lines })).into_response(),
        Err(error) => module_error_response(error),
    }
}

async fn providers_status(State(st): State<SharedState>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "job_concurrency": st.config.job_concurrency,
        "provider_retry_backoff_ms": st.config.provider_retry_backoff_ms,
        "jobs": st.jobs.counts().await?,
        "translation": translation_status_value(&st).await,
    })))
}

async fn providers_history(State(st): State<SharedState>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<Json<serde_json::Value>, ApiError> {
    let limit = query_clamped(&q, "limit", 50, 1, 200)?;
    let capability = match q.get("capability").map(|v| v.trim()) {
        None | Some("") => None,
        Some(v) => Some(providers::Capability::parse(v).ok_or_else(|| ApiError::BadRequest("capability harus translation".into()))?),
    };
    Ok(Json(json!({ "items": providers::history(&st.db, limit, capability).await?, "limit": limit })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lagged_sse_receivers_get_a_resync_event_not_silence() {
        use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
        let (name, data) = job_event(Err(BroadcastStreamRecvError::Lagged(17))).unwrap();
        assert_eq!((name, data["skipped"].as_u64()), ("resync", Some(17)));
    }

    #[test]
    fn authorities_and_origins_are_parsed_strictly() {
        let a = parse_authority("LocalHost.:5173").unwrap();
        assert_eq!((a.host.as_str(), a.port), ("localhost", Some(5173)));
        assert_eq!(parse_authority("[0:0:0:0:0:0:0:1]:8080").unwrap().host, "::1");
        assert_eq!(parse_authority("127.0.0.1").unwrap().port, None);
        for bad in ["", "evil contoh.com", "contoh.com/path", "pengguna@contoh.com", "contoh.com:0", "contoh.com:bukan-port", "contoh.com:80:90", "[::1", "http://contoh.com", "%31%32%37.0.0.1"] {
            assert!(parse_authority(bad).is_none(), "{bad:?} harus ditolak");
        }
        assert_eq!(parse_origin("https://Contoh.com").unwrap().effective_port(), 443);
        assert_eq!(parse_origin("http://localhost:5173/").unwrap().effective_port(), 5173);
        for bad in ["null", "file:///etc", "https://contoh.com/path", "contoh.com"] {
            assert!(parse_origin(bad).is_none(), "{bad:?} harus ditolak");
        }
    }

    #[test]
    fn allowed_hosts_cover_loopback_bind_cors_and_operator_names_only() {
        let mut cfg = crate::config::Config::local("./storage".into());
        cfg.cors_origins = vec!["https://app.contoh.com:8443".into()];
        cfg.allowed_hosts = vec!["genvora.contoh.com".into(), "192.168.1.10:8080".into()];
        let ok = |cfg: &crate::config::Config, h: &str| host_allowed(cfg, &parse_authority(h).unwrap());
        for h in ["localhost:5173", "127.0.0.1:8080", "127.9.9.9", "[::1]:8080", "app.contoh.com:8443", "genvora.contoh.com", "genvora.contoh.com:443", "192.168.1.10:8080"] {
            assert!(ok(&cfg, h), "{h} harus boleh");
        }
        for h in ["jahat.contoh.com:8080", "127.1:8080", "0x7f000001:8080", "app.contoh.com:9999", "192.168.1.10:9999", "192.168.1.11:8080", "0.0.0.0:8080"] {
            assert!(!ok(&cfg, h), "{h} harus ditolak");
        }
        // Host bind tertentu boleh; bind tak tentu tidak memberi izin sendiri.
        cfg.bind = "192.168.1.5:8080".parse().unwrap();
        assert!(ok(&cfg, "192.168.1.5:8080"));
        cfg.bind = "0.0.0.0:8080".parse().unwrap();
        assert!(!ok(&cfg, "0.0.0.0:8080") && !ok(&cfg, "192.168.1.5:8080"));
    }

    #[test]
    fn query_numbers_are_clamped_and_non_numbers_rejected() {
        let q = |v: &str| HashMap::from([("limit".to_string(), v.to_string())]);
        assert_eq!(query_clamped(&HashMap::new(), "limit", 200, 1, 500).unwrap(), 200);
        assert_eq!(query_clamped(&q("0"), "limit", 200, 1, 500).unwrap(), 1);
        assert_eq!(query_clamped(&q("99999"), "limit", 200, 1, 500).unwrap(), 500);
        assert_eq!(query_clamped(&q("-5"), "limit", 200, 1, 500).unwrap(), 1);
        assert!(query_clamped(&q("banyak"), "limit", 200, 1, 500).is_err());
    }
}
