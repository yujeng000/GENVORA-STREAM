//! Upload resumable memakai protokol tus 1.0.0 (ekstensi: creation, termination).
//! Spesifikasi: https://tus.io/protocols/resumable-upload
//!
//! Alur: POST (buat) -> PATCH berulang (kirim potongan, bisa dilanjutkan setelah putus) ->
//! saat byte terakhir diterima file divalidasi dan jadi media (id ada di header `X-Genvora-Media-Id`).
use crate::{error::ApiError, options::valid_language, trim::{self, TrimMode, TrimRequest}, upload, SharedState};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tokio::{fs::OpenOptions, io::AsyncWriteExt};
use tokio_stream::StreamExt;
use uuid::Uuid;

const TUS_VERSION: &str = "1.0.0";
/// Sesi unggahan belum selesai terbanyak. Sesi selesai tidak dihitung (HEAD-nya
/// masih berguna setelah reload); sisa lama dibersihkan berkala oleh storage.
const MAX_ACTIVE_SESSIONS: usize = 32;
/// Pembuatan sesi diserialkan agar hitung-lalu-tulis batas di atas tidak balapan.
static CREATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const OFFSET_CT: &str = "application/offset+octet-stream";
const H_OFFSET: HeaderName = HeaderName::from_static("upload-offset");
const H_LENGTH: HeaderName = HeaderName::from_static("upload-length");
const H_METADATA: HeaderName = HeaderName::from_static("upload-metadata");
const H_RESUMABLE: HeaderName = HeaderName::from_static("tus-resumable");
const H_MEDIA: HeaderName = HeaderName::from_static("x-genvora-media-id");
const H_TRIM_JOB: HeaderName = HeaderName::from_static("x-genvora-trim-job-id");
const H_TRIM_ERROR: HeaderName = HeaderName::from_static("x-genvora-trim-error");

/// Niat potong yang dikirim sejak sesi TUS dibuat (v0.15.0). Browser hanya
/// mengirim angka/enum/bahasa; ID output dibuat server agar pembuatan job
/// idempoten bila respons final hilang.
#[derive(Serialize, Deserialize, Clone)]
struct TusTrimIntent {
    start_ms: i64,
    end_ms: i64,
    mode: String,
    keep_original: bool,
    target_language: Option<String>,
    output_media_id: Uuid,
}

#[derive(Serialize, Deserialize)]
struct TusInfo {
    length: u64,
    display_name: String,
    media_id: Option<Uuid>,
    #[serde(default)]
    trim: Option<TusTrimIntent>,
    #[serde(default)]
    trim_job_id: Option<Uuid>,
    #[serde(default)]
    trim_error: Option<String>,
}

fn hv(v: impl ToString) -> HeaderValue {
    HeaderValue::from_str(&v.to_string()).unwrap_or_else(|_| HeaderValue::from_static(""))
}

fn base(status: StatusCode) -> Response {
    let mut r = status.into_response();
    r.headers_mut().insert(H_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn check_version(h: &HeaderMap) -> Result<(), ApiError> {
    match h.get(&H_RESUMABLE).and_then(|v| v.to_str().ok()) {
        Some(TUS_VERSION) => Ok(()),
        _ => Err(ApiError::Precondition(format!("Header Tus-Resumable: {TUS_VERSION} wajib ada"))),
    }
}

fn parse_id(raw: &str) -> Result<Uuid, ApiError> {
    raw.parse().map_err(|_| ApiError::NotFound)
}

fn header_u64(h: &HeaderMap, name: &HeaderName) -> Option<u64> {
    h.get(name)?.to_str().ok()?.trim().parse().ok()
}

/// "filename dmlkZW8ubXA0,type dmlkZW8vbXA0" -> nilai `filename`.
pub fn metadata_filename(raw: &str) -> Option<String> {
    raw.split(',').filter_map(|kv| kv.trim().split_once(' ')).find(|(k, _)| *k == "filename").and_then(|(_, v)| {
        let bytes = STANDARD.decode(v.trim()).ok()?;
        String::from_utf8(bytes).ok()
    })
}


/// Parse Upload-Metadata secara ketat. Metadata asing tidak diteruskan ke
/// FFmpeg; kunci tak dikenal, duplikat, nilai terlalu besar, angka/boolean/
/// enum/bahasa rusak semuanya ditolak sebelum sesi dibuat.
fn parse_metadata(raw: &str) -> Result<(Option<String>, Option<TusTrimIntent>), ApiError> {
    if raw.len() > 4096 {
        return Err(ApiError::BadRequest("Upload-Metadata terlalu besar".into()));
    }
    let mut values = std::collections::HashMap::new();
    for pair in raw.split(',').filter(|p| !p.trim().is_empty()) {
        let (key, value) = pair.trim().split_once(' ').ok_or_else(|| ApiError::BadRequest("Upload-Metadata tidak valid".into()))?;
        if !matches!(key, "filename" | "type" | "trim_start_ms" | "trim_end_ms" | "trim_mode" | "keep_original" | "target_language") {
            return Err(ApiError::BadRequest(format!("Upload-Metadata '{key}' tidak dikenal")));
        }
        if values.contains_key(key) {
            return Err(ApiError::BadRequest(format!("Upload-Metadata '{key}' ganda")));
        }
        if value.len() > 1024 {
            return Err(ApiError::BadRequest("Nilai Upload-Metadata terlalu besar".into()));
        }
        let bytes = STANDARD.decode(value.trim()).map_err(|_| ApiError::BadRequest("Upload-Metadata bukan base64 valid".into()))?;
        let text = String::from_utf8(bytes).map_err(|_| ApiError::BadRequest("Upload-Metadata bukan UTF-8 valid".into()))?;
        values.insert(key.to_string(), text);
    }
    if values.len() > 7 {
        return Err(ApiError::BadRequest("Upload-Metadata terlalu banyak".into()));
    }
    let filename = values.get("filename").cloned();
    let has_trim = ["trim_start_ms", "trim_end_ms", "trim_mode", "keep_original", "target_language"].iter().any(|k| values.contains_key(*k));
    if !has_trim {
        return Ok((filename, None));
    }
    let parse_ms = |key: &str| -> Result<i64, ApiError> {
        values
            .get(key)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .ok_or_else(|| ApiError::BadRequest(format!("{key} harus angka milidetik")))
    };
    let start_ms = parse_ms("trim_start_ms")?;
    let end_ms = parse_ms("trim_end_ms")?;
    if start_ms < 0 || end_ms <= start_ms || end_ms - start_ms < 1000 {
        return Err(ApiError::BadRequest("Rentang potongan minimal 1 detik dan selesai harus sesudah mulai".into()));
    }
    let mode_raw = values.get("trim_mode").map(|v| v.trim().to_string()).unwrap_or_default();
    let mode = TrimMode::parse(&mode_raw).ok_or_else(|| ApiError::BadRequest("trim_mode tidak dikenal".into()))?;
    let keep_original = match values.get("keep_original").map(|v| v.trim()) {
        None => false,
        Some("false") => false,
        Some("true") => true,
        Some(_) => return Err(ApiError::BadRequest("keep_original harus true atau false".into())),
    };
    let target_language = match values.get("target_language") {
        None => None,
        Some(v) => {
            let v = v.trim().to_ascii_lowercase();
            if v == "auto" || !valid_language(&v) {
                return Err(ApiError::BadRequest("target_language tidak valid".into()));
            }
            Some(v)
        }
    };
    if target_language.is_some() && !matches!(mode, TrimMode::TrimTranscribeTranslate) {
        return Err(ApiError::BadRequest("target_language hanya untuk mode potong + transkripsi + terjemahan".into()));
    }
    Ok((
        filename,
        Some(TusTrimIntent {
            start_ms,
            end_ms,
            mode: mode.as_str().into(),
            keep_original,
            target_language,
            output_media_id: Uuid::new_v4(),
        }),
    ))
}

/// Buat job potong untuk sesi yang medianya sudah final. Idempoten lewat
/// ID output di niat; kegagalan validasi menyimpan sumber dan dicatat agar
/// UI mengarahkan ke panel Potong bagian di Watch.
async fn ensure_trim_job(st: &SharedState, session_id: Uuid, info: &mut TusInfo) -> Result<(), ApiError> {
    let (Some(media_id), Some(intent)) = (info.media_id, info.trim.clone()) else { return Ok(()) };
    if info.trim_job_id.is_some() {
        return Ok(());
    }
    let rec = st.storage.get_record(media_id).await?.ok_or(ApiError::NotFound)?;
    let req = TrimRequest {
        start_ms: intent.start_ms,
        end_ms: intent.end_ms,
        mode: TrimMode::parse(&intent.mode).ok_or_else(|| ApiError::BadRequest("trim_mode tidak dikenal".into()))?,
        keep_original: intent.keep_original,
        target_language: intent.target_language.clone(),
    };
    match trim::enqueue_trim(st, &rec, &req, intent.output_media_id).await {
        Ok(job) => {
            info.trim_job_id = Some(job.id);
            info.trim_error = None;
        }
        Err(e) => {
            info.trim_error = Some(match &e {
                ApiError::BadRequest(m) | ApiError::Conflict(m) | ApiError::Unsupported(m) => m.clone(),
                _ => "Job potong gagal dibuat".into(),
            });
            let _ = tokio::fs::write(st.storage.tus_info(session_id), serde_json::to_vec(info).map_err(std::io::Error::other)?).await;
            return Err(e);
        }
    }
    tokio::fs::write(st.storage.tus_info(session_id), serde_json::to_vec(info).map_err(std::io::Error::other)?).await?;
    Ok(())
}

async fn load_info(st: &SharedState, id: Uuid) -> Result<TusInfo, ApiError> {
    let raw = tokio::fs::read(st.storage.tus_info(id)).await.map_err(|_| ApiError::NotFound)?;
    serde_json::from_slice(&raw).map_err(|_| ApiError::NotFound)
}

async fn current_offset(st: &SharedState, id: Uuid) -> u64 {
    tokio::fs::metadata(st.storage.tus_part(id)).await.map(|m| m.len()).unwrap_or(0)
}

pub async fn options(State(st): State<SharedState>) -> Response {
    let mut r = base(StatusCode::NO_CONTENT);
    r.headers_mut().insert(HeaderName::from_static("tus-version"), HeaderValue::from_static(TUS_VERSION));
    r.headers_mut().insert(HeaderName::from_static("tus-extension"), HeaderValue::from_static("creation,termination"));
    r.headers_mut().insert(HeaderName::from_static("tus-max-size"), hv(st.config.max_upload_bytes));
    r
}

async fn active_sessions(st: &SharedState) -> usize {
    let Ok(mut rd) = tokio::fs::read_dir(st.storage.tus_dir()).await else { return 0 };
    let mut n = 0;
    while let Ok(Some(e)) = rd.next_entry().await {
        if e.path().extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        // Berkas info kita sendiri dan kecil; yang tidak terbaca tidak menahan slot.
        if let Ok(raw) = tokio::fs::read(e.path()).await {
            if serde_json::from_slice::<TusInfo>(&raw).map(|i| i.media_id.is_none()).unwrap_or(false) {
                n += 1;
            }
        }
    }
    n
}

pub async fn create(State(st): State<SharedState>, headers: HeaderMap) -> Result<Response, ApiError> {
    check_version(&headers)?;
    let length = header_u64(&headers, &H_LENGTH).ok_or_else(|| ApiError::BadRequest("Upload-Length wajib ada".into()))?;
    if length == 0 {
        return Err(ApiError::BadRequest("File kosong".into()));
    }
    if length > st.config.max_upload_bytes {
        return Err(ApiError::TooLarge(st.config.max_upload_bytes));
    }
    let (name, trim_intent) = match headers.get(&H_METADATA).and_then(|v| v.to_str().ok()) {
        Some(raw) => parse_metadata(raw)?,
        None => (None, None),
    };
    let name = name.unwrap_or_else(|| "video".into());
    let _create = CREATE_LOCK.lock().await;
    if active_sessions(&st).await >= MAX_ACTIVE_SESSIONS {
        return Err(ApiError::TooManyRequests("Terlalu banyak unggahan belum selesai; selesaikan atau batalkan salah satu dulu.".into()));
    }
    let id = Uuid::new_v4();
    let info = TusInfo { length, display_name: upload::sanitize_display_name(&name), media_id: None, trim: trim_intent, trim_job_id: None, trim_error: None };
    tokio::fs::write(st.storage.tus_part(id), b"").await?;
    tokio::fs::write(st.storage.tus_info(id), serde_json::to_vec(&info).map_err(std::io::Error::other)?).await?;

    let mut r = base(StatusCode::CREATED);
    r.headers_mut().insert(header::LOCATION, hv(format!("/api/tus/{id}")));
    r.headers_mut().insert(H_OFFSET, hv(0));
    Ok(r)
}

pub async fn head(State(st): State<SharedState>, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
    check_version(&headers)?;
    let id = parse_id(&id)?;
    let mut info = load_info(&st, id).await?;
    if info.media_id.is_some() && info.trim.is_some() && info.trim_job_id.is_none() {
        let _ = ensure_trim_job(&st, id, &mut info).await;
    }
    let mut r = base(StatusCode::OK);
    r.headers_mut().insert(H_LENGTH, hv(info.length));
    if let Some(m) = info.media_id {
        r.headers_mut().insert(H_OFFSET, hv(info.length));
        r.headers_mut().insert(H_MEDIA, hv(m));
        if let Some(job) = info.trim_job_id {
            r.headers_mut().insert(H_TRIM_JOB, hv(job));
        }
        if info.trim_error.is_some() {
            r.headers_mut().insert(H_TRIM_ERROR, HeaderValue::from_static("1"));
        }
    } else {
        r.headers_mut().insert(H_OFFSET, hv(current_offset(&st, id).await));
    }
    Ok(r)
}

/// Melepas kunci upload apa pun hasil akhirnya.
struct BusyGuard<'a>(&'a SharedState, Uuid);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.tus_busy.lock().unwrap_or_else(|p| p.into_inner()).remove(&self.1);
    }
}

pub async fn patch(State(st): State<SharedState>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Result<Response, ApiError> {
    check_version(&headers)?;
    let id = parse_id(&id)?;
    if headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) != Some(OFFSET_CT) {
        return Err(ApiError::Unsupported(format!("Content-Type harus {OFFSET_CT}")));
    }
    let mut info = load_info(&st, id).await?;
    if info.media_id.is_some() {
        return Err(ApiError::Conflict("Upload ini sudah selesai".into()));
    }
    if !st.tus_busy.lock().unwrap_or_else(|p| p.into_inner()).insert(id) {
        return Err(ApiError::Conflict("Upload sedang diproses oleh permintaan lain".into()));
    }
    let _guard = BusyGuard(&st, id);

    let part = st.storage.tus_part(id);
    let start = current_offset(&st, id).await;
    if header_u64(&headers, &H_OFFSET) != Some(start) {
        return Err(ApiError::Conflict(format!("Upload-Offset tidak cocok; offset server {start}")));
    }

    let mut file = OpenOptions::new().append(true).open(&part).await?;
    let mut written: u64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else { break }; // klien terputus: simpan yang sudah masuk
        if start + written + chunk.len() as u64 > info.length {
            file.flush().await?;
            drop(file);
            let f = OpenOptions::new().write(true).open(&part).await?;
            f.set_len(start).await?; // buang potongan yang melebihi Upload-Length
            return Err(ApiError::TooLarge(st.config.max_upload_bytes));
        }
        file.write_all(&chunk).await?;
        written += chunk.len() as u64;
    }
    file.flush().await?;
    drop(file);
    let offset = start + written;

    let mut r = base(StatusCode::NO_CONTENT);
    if offset == info.length {
        let media_id = Uuid::new_v4();
        let rec = if info.trim.is_some() {
            upload::finalize_upload_with_options(&st, &part, offset, info.display_name.clone(), media_id, false, false).await
        } else {
            upload::finalize_upload(&st, &part, offset, info.display_name.clone(), media_id).await
        };
        match rec {
            Ok(rec) => {
                info.media_id = Some(rec.id);
                tokio::fs::write(st.storage.tus_info(id), serde_json::to_vec(&info).map_err(std::io::Error::other)?).await?;
                r.headers_mut().insert(H_MEDIA, hv(rec.id));
                if info.trim.is_some() {
                    // Sumber tetap tersimpan bila rentang/mode tidak cocok;
                    // UI diarahkan memperbaiki lewat Watch, bukan unggah ulang.
                    let _ = ensure_trim_job(&st, id, &mut info).await;
                    if let Some(job) = info.trim_job_id {
                        r.headers_mut().insert(H_TRIM_JOB, hv(job));
                    }
                    if info.trim_error.is_some() {
                        r.headers_mut().insert(H_TRIM_ERROR, HeaderValue::from_static("1"));
                    }
                }
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(st.storage.tus_info(id)).await;
                return Err(e);
            }
        }
    }
    r.headers_mut().insert(H_OFFSET, hv(offset));
    Ok(r)
}

pub async fn terminate(State(st): State<SharedState>, Path(id): Path<String>, headers: HeaderMap) -> Result<Response, ApiError> {
    check_version(&headers)?;
    let id = parse_id(&id)?;
    load_info(&st, id).await?;
    let _ = tokio::fs::remove_file(st.storage.tus_part(id)).await;
    let _ = tokio::fs::remove_file(st.storage.tus_info(id)).await;
    Ok(base(StatusCode::NO_CONTENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upload_metadata() {
        let name = STANDARD.encode("film saya.mkv");
        let raw = format!("type dmlkZW8vbWt2,filename {name}");
        assert_eq!(metadata_filename(&raw).as_deref(), Some("film saya.mkv"));
        assert_eq!(metadata_filename("type abc"), None);
        assert_eq!(metadata_filename("filename !!!"), None);
    }

    #[test]
    fn parses_trim_metadata_strictly() {
        let enc = |v: &str| STANDARD.encode(v);
        let raw = format!(
            "filename {},trim_start_ms {},trim_end_ms {},trim_mode {},keep_original {},target_language {}",
            enc("film.mkv"), enc("600000"), enc("1500000"), enc("trim_transcribe_translate"), enc("false"), enc("id")
        );
        let (name, intent) = parse_metadata(&raw).unwrap();
        assert_eq!(name.as_deref(), Some("film.mkv"));
        let intent = intent.unwrap();
        assert_eq!((intent.start_ms, intent.end_ms, intent.mode.as_str(), intent.keep_original), (600000, 1500000, "trim_transcribe_translate", false));
        assert!(parse_metadata(&format!("trim_start_ms {},trim_end_ms {},trim_mode {}", enc("x"), enc("2000"), enc("trim_only"))).is_err());
        assert!(parse_metadata(&format!("trim_start_ms {},trim_end_ms {},trim_mode {},keep_original {}", enc("0"), enc("2000"), enc("trim_only"), enc("yes"))).is_err());
        assert!(parse_metadata(&format!("trim_start_ms {},trim_end_ms {},trim_mode {}", enc("0"), enc("2000"), enc("semua"))).is_err());
        assert!(parse_metadata(&format!("filename {},path {}", enc("a.mp4"), enc("/etc/passwd"))).is_err());
        assert!(parse_metadata(&"x".repeat(4097)).is_err());
    }
}
