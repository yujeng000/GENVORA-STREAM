//! Handler HTTP. Kontrak lengkap: shared/contracts/openapi.yaml
use crate::{
    auth,
    error::ApiError,
    jobs::{Job, JobKind},
    media,
    options::{EffectiveOptions, ProcessingOptions, VideoOverrides, AUTO},
    dubbing, relay, sources, subtitles, transcript, translate, tus, upload,
    storage::MediaRecord,
    url_guard, SharedState,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware,
    response::{sse::{Event, KeepAlive, Sse}, IntoResponse, Response},
    routing::{any, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use serde_json::json;
use std::convert::Infallible;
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

    let mut app = Router::new()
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
        .route("/api/relay/:id/x", get(relay::fetch))
        .route("/api/media", get(list_media))
        .route("/api/media/:id", get(get_media).delete(delete_media))
        .route("/api/media/:id/stream", get(stream_media))
        .route("/api/media/:id/prepare", post(prepare_media))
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
        .route("/api/media/:id/dub", post(dub_media))
        .route("/api/media/:id/dubbing", get(get_dubbing).delete(delete_dubbing))
        .route("/api/media/:id/dubbing/audio", get(dubbing_audio))
        .route("/api/tts", get(tts_status))
        .route("/api/jobs", get(list_jobs))
        .route("/api/jobs/:id", get(get_job))
        .route("/api/jobs/:id/cancel", post(cancel_job))
        .route("/api/jobs/:id/retry", post(retry_job))
        .route("/api/events", get(events));

    if let Some(dir) = &state.config.web_dir {
        let index = ServeFile::new(dir.join("index.html"));
        app = app.fallback_service(ServeDir::new(dir).fallback(index));
    }

    // Urutan: auth paling dalam, CORS di luarnya (preflight dijawab sebelum auth), lalu trace.
    app.layer(middleware::from_fn_with_state(state.clone(), auth::require_auth))
        .layer(cors)
        .layer(middleware::from_fn_with_state(state.clone(), tus_capabilities))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// `CorsLayer` menjawab semua OPTIONS sendiri. OPTIONS tus yang BUKAN preflight CORS
/// (tanpa Access-Control-Request-Method) harus tetap dijawab dengan kemampuan server tus.
async fn tus_capabilities(State(st): State<SharedState>, req: Request, next: middleware::Next) -> Response {
    if req.method() == Method::OPTIONS && req.uri().path().starts_with("/api/tus") && !req.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD) {
        return tus::options(State(st)).await;
    }
    next.run(req).await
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
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "ffprobe": media::ffprobe_available().await,
        "ffmpeg": media::tool_available("ffmpeg").await,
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
    let new = body.sanitized();
    let mut guard = st.options.write().await;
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
    let resolved = sources::resolve_ytdlp(&st.config.ytdlp_bin, &checked.normalized).await.map_err(ApiError::Unsupported)?;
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

async fn delete_media(State(st): State<SharedState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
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

async fn prepare_media(State(st): State<SharedState>, Path(id): Path<String>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    if rec.browser_playable || rec.playback_file.is_some() {
        return Err(ApiError::Conflict("Video ini sudah dapat diputar di browser".into()));
    }
    Ok((StatusCode::ACCEPTED, Json(st.jobs.enqueue(JobKind::PreparePlayback, Some(id)).await?)))
}

// ---------- transkrip ----------

#[derive(Deserialize)]
struct TranscribeReq {
    #[serde(default)]
    language: Option<String>,
}

async fn transcribe_media(State(st): State<SharedState>, Path(id): Path<String>, Json(req): Json<TranscribeReq>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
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
    st.jobs.purge_media_kind(id, JobKind::Dub).await?; // dubbing berasal dari terjemahannya
    st.storage.delete_transcript(id).await?; // folder subtitle (termasuk terjemahan) ikut dihapus
    st.storage.delete_all_dubbings(id).await?;
    st.storage.update_record(id, |r| {
        r.transcript = None;
        r.translations.clear();
        r.dubbings.clear();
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

async fn list_jobs(State(st): State<SharedState>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!({ "items": st.jobs.list(200).await? })))
}

async fn get_job(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<Job>, ApiError> {
    Ok(Json(st.jobs.get(parse_id(&id)?).await?.ok_or(ApiError::NotFound)?))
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

/// Server-Sent Events: setiap perubahan job dikirim sebagai event `job`.
/// (SSE dipilih daripada WebSocket: aliran satu arah, reconnect otomatis, lewat HTTP biasa.)
async fn events(State(st): State<SharedState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(st.jobs.subscribe())
        .filter_map(|r| r.ok())
        .filter_map(|job| Event::default().event("job").json_data(&job).ok())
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
    let ov = body.validated().map_err(ApiError::BadRequest)?;
    let stored = (!ov.is_empty()).then_some(ov);
    let rec = st.storage.update_record(parse_id(&id)?, |r| r.overrides = stored).await?.ok_or(ApiError::NotFound)?;
    Ok(video_settings_response(&st, &rec).await)
}

async fn delete_video_settings(State(st): State<SharedState>, Path(id): Path<String>) -> Result<Json<VideoSettingsResponse>, ApiError> {
    let rec = st.storage.update_record(parse_id(&id)?, |r| r.overrides = None).await?.ok_or(ApiError::NotFound)?;
    Ok(video_settings_response(&st, &rec).await)
}

// ---------- terjemahan (v0.4) ----------

async fn translation_status(State(st): State<SharedState>) -> Json<serde_json::Value> {
    let Some(engine) = &st.translation else {
        return Json(json!({ "configured": false, "available": false, "provider": null, "reason": "Provider terjemahan belum dikonfigurasi (GENVORA_TRANSLATION_PROVIDER)." }));
    };
    let health = engine.health().await;
    Json(json!({
        "configured": true,
        "available": health.is_ok(),
        "provider": engine.info(),
        "reason": health.err().map(|e| e.to_string()),
    }))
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
        if t.is_valid_for(id, &transcript, &source, &target, &engine.info().id) && t.is_complete() {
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
    st.jobs.purge_media_kind(id, JobKind::Dub).await?; // dubbing bahasa ini berasal dari terjemahan ini
    let existed = st.storage.delete_translation(id, &lang).await?;
    st.storage.delete_dubbing(id, &lang).await?;
    st.storage
        .update_record(id, |r| {
            r.translations.retain(|x| x.target_language != lang);
            r.dubbings.retain(|x| x.target_language != lang);
        })
        .await?;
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

// ---------- dubbing (v0.5) ----------

async fn tts_status(State(st): State<SharedState>) -> Json<serde_json::Value> {
    let Some(engine) = &st.tts else {
        return Json(json!({ "configured": false, "available": false, "provider": null, "default_voice": null, "reason": "Provider TTS belum dikonfigurasi (GENVORA_TTS_PROVIDER)." }));
    };
    let health = engine.health().await;
    Json(json!({
        "configured": true,
        "available": health.is_ok(),
        "provider": engine.info(),
        "default_voice": engine.default_voice(),
        "reason": health.err().map(|e| e.to_string()),
    }))
}

async fn dub_media(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<(StatusCode, Json<Job>), ApiError> {
    let id = parse_id(&id)?;
    let engine = st.tts.as_ref().ok_or_else(|| ApiError::Disabled("Provider TTS belum dikonfigurasi (GENVORA_TTS_PROVIDER).".into()))?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let eff = st.effective_for(&rec).await;
    // Saklar OFF (global atau per video) -> tidak ada job, tidak ada panggilan ke provider.
    if !eff.options.translation_enabled {
        return Err(ApiError::Conflict("Terjemahan dimatikan untuk video ini, jadi dubbing tidak dijalankan".into()));
    }
    if !eff.options.dubbing_enabled {
        return Err(ApiError::Conflict("Dubbing dimatikan untuk video ini".into()));
    }
    let target = eff.options.target_language.clone();
    engine.check_language(&target).map_err(ApiError::Conflict)?;
    let voice = match q.get("voice").map(|v| v.trim().to_string()) {
        Some(v) if !v.is_empty() => Some(v),
        _ => engine.default_voice().map(str::to_string),
    };
    engine.check_voice(voice.as_deref()).map_err(ApiError::BadRequest)?;
    let transcript = st.storage.load_transcript(id).await?.ok_or_else(|| ApiError::Conflict("Transkrip belum tersedia. Buat transkrip dan terjemahan terlebih dahulu.".into()))?;
    let translation = st.storage.load_translation(id, &target).await?.ok_or_else(|| ApiError::Conflict("Terjemahan belum tersedia. Buat terjemahan terlebih dahulu.".into()))?;
    if !translation.matches_transcript(id, &transcript, &target) {
        return Err(ApiError::Conflict("Terjemahan sudah basi (transkrip berubah). Buat ulang terjemahan sebelum dubbing.".into()));
    }
    if !translation.segments.iter().any(|s| dubbing::usable_translation(s).is_some()) {
        return Err(ApiError::Conflict("Tidak ada segmen terjemahan yang valid untuk didubbing".into()));
    }
    let duration = dubbing::media_duration(&rec, &transcript).ok_or_else(|| ApiError::Conflict("Durasi media tidak diketahui, jadi trek dubbing tidak dapat disinkronkan".into()))?;
    if let Some(d) = st.storage.load_dubbing(id, &target).await? {
        // Selesai untuk sidik jari yang sama dan treknya masih ada (atau memang tidak ada segmen yang muat).
        let track_ok = d.count(dubbing::DubbedSegmentStatus::Ok) == 0
            || st.storage.dubbing_track_path(id, &target).map(|p| p.is_file()).unwrap_or(false);
        if d.is_valid_for(&translation, duration, &engine.info().id, voice.as_deref()) && d.is_finished() && track_ok {
            return Err(ApiError::Conflict("Dubbing ke bahasa ini sudah ada. Hapus dulu untuk membuat ulang.".into()));
        }
    }
    let job = st.jobs.enqueue_with(JobKind::Dub, Some(id), Some(json!({ "target": target, "voice": voice }))).await?;
    // enqueue mengembalikan job aktif yang sudah ada; jangan diam-diam menganggapnya sama bila bahasa/suaranya beda.
    let active = job.params.as_ref();
    if active.and_then(|p| p["target"].as_str()) != Some(target.as_str()) || active.and_then(|p| p["voice"].as_str()) != voice.as_deref() {
        return Err(ApiError::Conflict("Dubbing dengan bahasa atau suara lain sedang berjalan untuk video ini. Tunggu selesai atau batalkan dulu.".into()));
    }
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// Dubbing yang masih berlaku untuk terjemahan segar saat ini (basi/berbeda versi -> tidak ada).
/// Provider tidak perlu masih terkonfigurasi: hasil yang sudah dibuat tetap dapat diputar.
async fn fresh_dubbing(st: &SharedState, rec: &MediaRecord, lang: &str) -> Result<Option<dubbing::Dubbing>, ApiError> {
    let Some(d) = st.storage.load_dubbing(rec.id, lang).await? else { return Ok(None) };
    let Some(transcript) = st.storage.load_transcript(rec.id).await? else { return Ok(None) };
    let Some(t) = fresh_translation(st, rec.id, lang).await? else { return Ok(None) };
    let Some(duration) = dubbing::media_duration(rec, &transcript) else { return Ok(None) };
    // Provider/suara dari manifest sendiri: yang ditegakkan adalah sidik jari + konsistensi
    // segmen terhadap terjemahan segar, bukan konfigurasi saat ini (sama seperti jalur baca terjemahan).
    Ok(d.is_valid_for(&t, duration, d.provider.as_str(), d.voice.as_deref()).then_some(d))
}

async fn get_dubbing(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<Json<dubbing::Dubbing>, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let lang = lang_or_effective(&q, &st.effective_for(&rec).await.options.target_language)?;
    Ok(Json(fresh_dubbing(&st, &rec, &lang).await?.ok_or(ApiError::NotFound)?))
}

async fn delete_dubbing(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let lang = lang_or_effective(&q, &st.effective_for(&rec).await.options.target_language)?;
    st.jobs.purge_media_kind(id, JobKind::Dub).await?;
    if !st.storage.delete_dubbing(id, &lang).await? {
        return Err(ApiError::NotFound);
    }
    st.storage.update_record(id, |r| r.dubbings.retain(|x| x.target_language != lang)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Trek dubbing m4a dengan HTTP Range (pemutar menyinkronkannya dengan video di sisi klien).
async fn dubbing_audio(State(st): State<SharedState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>, req: Request<Body>) -> Result<Response, ApiError> {
    let id = parse_id(&id)?;
    let rec = st.storage.get_record(id).await?.ok_or(ApiError::NotFound)?;
    let lang = lang_or_effective(&q, &st.effective_for(&rec).await.options.target_language)?;
    let dub = fresh_dubbing(&st, &rec, &lang).await?.ok_or(ApiError::NotFound)?;
    let path = st.storage.dubbing_track_path(id, &lang)?;
    if dub.track_file.is_none() || tokio::fs::metadata(&path).await.map(|m| m.len() == 0).unwrap_or(true) {
        return Err(ApiError::NotFound); // trek belum dibuat (mis. semua segmen unsyncable/gagal)
    }
    let res = ServeFile::new(path).oneshot(req).await.map_err(|e| ApiError::Internal(format!("{e:?}")))?;
    let mut res = res.map(Body::new).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mp4"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}
