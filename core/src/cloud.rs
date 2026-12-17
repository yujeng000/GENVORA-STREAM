//! Klien modul cloud generik (protokol provider cloud v1, v0.10.0).
//!
//! Core tidak mengenal logika layanan apa pun di sini: tidak ada domain,
//! format tautan, autentikasi, atau adapter layanan. Yang dikenal Core hanya
//! URL modul loopback, protokol v1 (lihat `modules/genvora-cloud/PROTOCOL.md`),
//! item/operasi buram, dan metadata standar. Modul dijalankan operator dan
//! mati secara default; crash-nya adalah status tidak tersedia, bukan
//! kegagalan Core. Hasil modul tidak dipercaya: path dikurung, ukuran dibaca
//! dari filesystem, isi divalidasi FFprobe lewat `finalize_upload` yang sama
//! dengan upload.
use crate::{
    config::Secret,
    error::ApiError,
    jobs::{Job, JobKind},
    media,
    options::{valid_language, AUTO},
    providers, storage::MediaRecord,
    transcode::RunError,
    translation::http::parse_base_url_var,
    upload::{finalize_upload, finalize_upload_with_auto_transcribe, sanitize_display_name},
    url_guard, SharedState,
};
use axum::{extract::{Path as UrlPath, State}, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{path::{Component, Path, PathBuf}, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Take},
    net::TcpStream,
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SUPPORTED_PROTOCOL: u32 = 1;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const HEALTH_TIMEOUT: Duration = Duration::from_millis(1500);
const CALL_TIMEOUT: Duration = Duration::from_secs(90);
/// Batas diam antar baris NDJSON unduhan; modul mengirim progres per potongan.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_RESPONSE: u64 = 1024 * 1024;
/// NDJSON unduhan mengirim satu baris progres per potongan 256 KB modul,
/// jadi batas JSON 1 MB akan memotong unduhan besar yang sah (mis. batas
/// upload yang dinaikkan operator). 64 MB seperti mesin Whisper: tetap
/// berbatas, jauh di atas progres berkas yang masuk akal.
const MAX_DOWNLOAD_STREAM: u64 = 64 * 1024 * 1024;

#[derive(Deserialize, Clone, Debug)]
pub struct CloudHealth {
    pub status: String,
    pub module: String,
    pub version: String,
    pub protocol: u32,
    pub data_root: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct CloudCapabilities {
    pub provider: String,
    pub display_name: String,
    pub auth: String,
    pub resolve: bool,
    pub metadata: bool,
    pub stream: bool,
    pub temp_download: bool,
    /// Aditif protokol 1 (modul v1.0.0): modul lama tanpa field ini terbaca
    /// sebagai tidak mendukung unduhan terbantu.
    #[serde(default)]
    pub assisted_download: bool,
    #[serde(default)]
    pub downloads_dir: Option<String>,
    #[serde(default)]
    pub assisted_reason: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct CloudAuthStatus {
    pub state: String,
    pub expires_at: Option<u64>,
    pub reason: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct CloudDeviceStart {
    pub qrcode: String,
    pub expires_at: u64,
    pub interval_secs: u64,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct CloudMetadata {
    pub title: String,
    pub size_bytes: u64,
    pub duration_secs: Option<u64>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub media_kind: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct CloudItem {
    pub item_id: String,
    pub provider: String,
    pub metadata: CloudMetadata,
    pub can_stream: bool,
    pub can_download: bool,
    pub expires_at: u64,
}

/// Kandidat berkas unduhan terbantu (aditif protokol 1). Id buram milik
/// modul; Core tidak mengenal asal/layanan berkasnya.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct AssistedCandidate {
    pub candidate_id: String,
    pub name: String,
    pub size_bytes: u64,
    pub duration_secs: Option<f64>,
    pub width: u64,
    pub height: u64,
}

/// Sesi unduhan terbantu persis kontrak protokol 1. `open_url` hanya ada
/// pada respons pembuatan sesi (tautan kanonis untuk dibuka pengguna
/// sendiri); Core tidak menyimpannya.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct AssistedSession {
    pub session_id: String,
    pub state: String,
    pub open_url: Option<String>,
    pub downloads_dir: String,
    pub expires_at: i64,
    pub in_progress: u64,
    pub candidates: Vec<AssistedCandidate>,
    pub message: Option<String>,
}

/// Catatan sesi assisted aktif di memori Core untuk peringatan stop Cloud.
/// Hanya id buram + state terakhir; URL/kode berbagi tidak pernah dicatat.
#[derive(Default)]
pub struct AssistedSessions {
    inner: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl AssistedSessions {
    pub fn record(&self, session: &AssistedSession) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if matches!(session.state.as_str(), "waiting" | "downloading" | "ready" | "choice_required" | "claimed") {
            inner.insert(session.session_id.clone(), session.state.clone());
        } else {
            inner.remove(&session.session_id);
        }
    }
    pub fn record_import(&self, session_id: &str) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).insert(session_id.to_string(), "claimed".into());
    }
    pub fn active_count(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).len() as u64
    }
    pub fn remove(&self, session_id: &str) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).remove(session_id);
    }
    pub fn clear(&self) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}

/// Error terstruktur dari modul, sudah dibersihkan dari token/URL.
#[derive(Debug)]
pub struct ModuleError {
    pub code: String,
    pub message: String,
}

impl ModuleError {
    fn unavailable(message: &str) -> Self {
        Self { code: "unavailable".into(), message: message.into() }
    }
    fn into_api(self) -> ApiError {
        match self.code.as_str() {
            "invalid_link" | "invalid_request" | "extraction_code_invalid" | "too_large" => ApiError::BadRequest(self.message),
            "unsupported" => ApiError::Unsupported(self.message),
            "auth_unavailable" | "assisted_unavailable" => ApiError::Disabled(self.message),
            "auth_required" | "auth_expired" | "not_found_or_expired" | "cancelled" | "expired" | "not_ready" | "already_claimed" => ApiError::Conflict(self.message),
            "busy" => ApiError::TooManyRequests(self.message),
            _ => ApiError::Upstream(self.message),
        }
    }
}

type Reader = BufReader<Take<TcpStream>>;

#[derive(Clone)]
pub struct CloudClient {
    addr: String,
    token: Option<Secret>,
}

impl std::fmt::Debug for CloudClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudClient").field("addr", &self.addr).finish_non_exhaustive()
    }
}

impl CloudClient {
    /// Hanya loopback, tanpa opsi remote: modul dapat memegang kredensial.
    pub fn from_url(url: &str, token: Option<Secret>) -> Result<Self, String> {
        let (addr, loopback) = parse_base_url_var(url, "GENVORA_CLOUD_URL")?;
        if !loopback {
            return Err("GENVORA_CLOUD_URL harus mengarah ke localhost/loopback (modul cloud tidak boleh terbuka di jaringan)".into());
        }
        Ok(Self { addr, token })
    }

    async fn send(&self, method: &str, path: &str, body: &[u8], limit: u64) -> Result<(u16, Reader), ModuleError> {
        let mut stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(&self.addr))
            .await
            .map_err(|_| ModuleError::unavailable("Modul cloud tidak merespons (timeout koneksi)."))?
            .map_err(|_| ModuleError::unavailable("Modul cloud tidak berjalan. Jalankan ./scripts/cloud.sh"))?;
        let auth = self.token.as_ref().map(|t| format!("Authorization: Bearer {}\r\n", t.expose())).unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\n\r\n",
            self.addr,
            body.len()
        );
        stream.write_all(head.as_bytes()).await.map_err(|_| ModuleError::unavailable("Koneksi ke modul cloud terputus."))?;
        stream.write_all(body).await.map_err(|_| ModuleError::unavailable("Koneksi ke modul cloud terputus."))?;
        let mut reader = BufReader::new(stream.take(limit));
        let mut line = String::new();
        reader.read_line(&mut line).await.map_err(|_| ModuleError::unavailable("Respons modul cloud tidak valid."))?;
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok())
            .ok_or_else(|| ModuleError::unavailable("Respons modul cloud tidak valid."))?;
        for _ in 0..64 {
            line.clear();
            let n = reader.read_line(&mut line).await.map_err(|_| ModuleError::unavailable("Respons modul cloud tidak valid."))?;
            if n == 0 || line == "\r\n" || line == "\n" {
                return Ok((status, reader));
            }
            if line.to_ascii_lowercase().starts_with("transfer-encoding") && line.to_ascii_lowercase().contains("chunked") {
                return Err(ModuleError::unavailable("Modul cloud memakai chunked encoding yang tidak didukung."));
            }
        }
        Err(ModuleError::unavailable("Header respons modul cloud terlalu banyak."))
    }

    fn error_from(&self, value: &serde_json::Value, status: u16) -> ModuleError {
        let code = value["error"]["code"].as_str().filter(|c| c.len() <= 40 && c.chars().all(|x| x.is_ascii_lowercase() || x == '_'));
        let message = value["error"]["message"].as_str().unwrap_or("");
        let message = providers::scrub(message, self.token.as_ref(), &[]);
        ModuleError {
            code: code.unwrap_or("unavailable").to_string(),
            message: if message.is_empty() { format!("Modul cloud menolak permintaan ({status}).") } else { message },
        }
    }

    async fn call<T: serde::de::DeserializeOwned>(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<T, ModuleError> {
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let work = async {
            let (status, mut reader) = self.send(method, path, &bytes, MAX_RESPONSE).await?;
            let mut text = String::new();
            reader.read_to_string(&mut text).await.map_err(|_| ModuleError::unavailable("Respons modul cloud tidak valid."))?;
            let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| ModuleError::unavailable("Respons modul cloud tidak valid."))?;
            if status != 200 {
                return Err(self.error_from(&value, status));
            }
            serde_json::from_value(value).map_err(|_| ModuleError::unavailable("Respons modul cloud tidak sesuai protokol v1."))
        };
        timeout(CALL_TIMEOUT, work).await.map_err(|_| ModuleError { code: "timeout".into(), message: "Modul cloud tidak merespons (timeout).".into() })?
    }

    pub async fn health(&self) -> Option<CloudHealth> {
        timeout(HEALTH_TIMEOUT, self.call("GET", "/health", None)).await.ok()?.ok()
    }

    /// Health yang boleh dipakai: protokol didukung dan data-root cocok.
    async fn verified_health(&self, st: &SharedState) -> Result<CloudHealth, ModuleError> {
        let health = self.health().await.ok_or_else(|| ModuleError::unavailable("Modul cloud tidak berjalan. Jalankan ./scripts/cloud.sh"))?;
        if health.protocol != SUPPORTED_PROTOCOL {
            return Err(ModuleError::unavailable("Protokol modul cloud tidak didukung Core ini. Perbarui modul atau Core."));
        }
        if !crate::same_path(&health.data_root, &st.storage.cloud_data_root()) {
            return Err(ModuleError::unavailable("Folder data modul cloud berbeda dengan backend (samakan GENVORA_STORAGE_DIR)."));
        }
        Ok(health)
    }
}

fn client(st: &SharedState) -> Result<&CloudClient, ApiError> {
    st.cloud.as_ref().ok_or_else(|| ApiError::Disabled("Modul cloud tidak dikonfigurasi (set GENVORA_CLOUD_URL lalu jalankan ./scripts/cloud.sh).".into()))
}

fn valid_item_id(id: &str) -> bool {
    (8..=80).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Id buram sesi/kandidat terbantu: cukup untuk token modul, tidak pernah
/// cukup untuk menyisipkan path atau query ke URL modul.
fn valid_opaque_id(id: &str) -> bool {
    (8..=128).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn rights_error() -> ApiError {
    ApiError::BadRequest("Konfirmasi diperlukan: Anda harus berhak mengunduh video ini (milik sendiri, berlisensi bebas, atau diizinkan pemiliknya).".into())
}

/// Hasil modul tidak dipercaya begitu saja, termasuk sesi terbantu: id,
/// status, dan tautan yang akan dibuka browser harus berbentuk wajar.
/// Validasi domain/format tautan layanan tetap milik modul, bukan Core.
fn validate_session(session: &AssistedSession) -> Result<(), ApiError> {
    let bad = || ApiError::Upstream("Modul cloud mengembalikan sesi unduhan terbantu yang tidak valid.".into());
    if !valid_opaque_id(&session.session_id)
        || !matches!(session.state.as_str(), "waiting" | "downloading" | "ready" | "choice_required" | "expired" | "cancelled" | "claimed" | "completed")
        || session.downloads_dir.is_empty()
        || session.candidates.len() > 1000
        || session.candidates.iter().any(|c| !valid_opaque_id(&c.candidate_id) || c.name.chars().any(char::is_control))
    {
        return Err(bad());
    }
    if let Some(url) = &session.open_url {
        let host = url.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("");
        if url.len() > 4096 || host.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
            return Err(bad());
        }
    }
    Ok(())
}

// ---------- handler API generik (di balik auth aplikasi yang sudah ada) ----------

pub async fn status(State(st): State<SharedState>) -> Json<serde_json::Value> {
    let Some(c) = &st.cloud else {
        return Json(json!({ "configured": false, "available": false, "module": null, "version": null,
            "protocol": null, "capabilities": null, "auth": null,
            "reason": "GENVORA_CLOUD_URL tidak diset" }));
    };
    match c.verified_health(&st).await {
        Err(e) => Json(json!({ "configured": true, "available": false, "module": null, "version": null,
            "protocol": null, "capabilities": null, "auth": null, "reason": e.message })),
        Ok(h) => {
            let capabilities: Option<CloudCapabilities> = c.call("GET", "/v1/capabilities", None).await.ok();
            let auth: Option<CloudAuthStatus> = c.call("GET", "/v1/auth/status", None).await.ok();
            let available = capabilities.is_some() && auth.is_some();
            Json(json!({ "configured": true, "available": available, "module": h.module, "version": h.version,
                "protocol": h.protocol, "capabilities": capabilities, "auth": auth,
                "reason": if available { None } else { Some("Modul cloud tidak menjawab protokol v1 dengan lengkap.") } }))
        }
    }
}

pub async fn auth_start(State(st): State<SharedState>) -> Result<Json<CloudDeviceStart>, ApiError> {
    let c = client(&st)?;
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    Ok(Json(c.call("POST", "/v1/auth/device/start", Some(json!({}))).await.map_err(ModuleError::into_api)?))
}

pub async fn auth_poll(State(st): State<SharedState>) -> Result<Json<CloudAuthStatus>, ApiError> {
    let c = client(&st)?;
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    Ok(Json(c.call("POST", "/v1/auth/device/poll", Some(json!({}))).await.map_err(ModuleError::into_api)?))
}

pub async fn logout(State(st): State<SharedState>) -> Result<Json<CloudAuthStatus>, ApiError> {
    let c = client(&st)?;
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    Ok(Json(c.call("POST", "/v1/auth/logout", Some(json!({}))).await.map_err(ModuleError::into_api)?))
}

#[derive(Deserialize)]
pub struct ResolveReq {
    url: String,
    #[serde(default)]
    extraction_code: Option<String>,
}

pub async fn resolve(State(st): State<SharedState>, Json(req): Json<ResolveReq>) -> Result<Json<CloudItem>, ApiError> {
    let c = client(&st)?;
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    // Gerbang SSRF yang sudah ada lebih dulu; URL utuh hanya diteruskan ke
    // modul loopback pada permintaan ini, tidak disimpan Core di mana pun.
    let checked = url_guard::check(&req.url, st.config.allow_private_urls).await
        .map_err(|e| ApiError::BadRequest(e.message().to_string()))?;
    let item: CloudItem = c
        .call("POST", "/v1/resolve", Some(json!({ "url": checked.normalized, "extraction_code": req.extraction_code })))
        .await
        .map_err(ModuleError::into_api)?;
    if !valid_item_id(&item.item_id) {
        return Err(ApiError::Upstream("Modul cloud mengembalikan item yang tidak valid.".into()));
    }
    Ok(Json(item))
}

#[derive(Deserialize)]
pub struct ImportReq {
    item_id: String,
    /// Pernyataan pengguna bahwa ia berhak mengunduh video ini. Wajib true.
    #[serde(default)]
    confirm_rights: bool,
}

pub async fn import(State(st): State<SharedState>, Json(req): Json<ImportReq>) -> Result<(StatusCode, Json<Job>), ApiError> {
    client(&st)?;
    if !req.confirm_rights {
        return Err(rights_error());
    }
    if !valid_item_id(&req.item_id) {
        return Err(ApiError::BadRequest("Item tidak valid. Resolve tautannya lagi.".into()));
    }
    // Parameter job hanya id item buram: URL dan kode ekstraksi tidak ke DB.
    let job = st.jobs.enqueue_with(JobKind::ImportCloud, None, Some(json!({ "item_id": req.item_id }))).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

// ---------- unduhan terbantu generik (aditif protokol 1) ----------

#[derive(Deserialize)]
pub struct AssistedStartReq {
    url: String,
    #[serde(default)]
    confirm_rights: bool,
}

pub async fn assisted_start(State(st): State<SharedState>, Json(req): Json<AssistedStartReq>) -> Result<Json<AssistedSession>, ApiError> {
    let c = client(&st)?;
    if !req.confirm_rights {
        return Err(rights_error());
    }
    if req.url.trim().is_empty() || req.url.len() > 4096 {
        return Err(ApiError::BadRequest("Tautan tidak valid.".into()));
    }
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    // Sengaja TANPA url_guard/DNS/fetch: Core tidak pernah menghubungi
    // tautan ini. Modul memvalidasinya secara ketat dan mengembalikan
    // tautan kanonis yang dibuka pengguna sendiri di browsernya; URL utuh
    // hanya lewat pada permintaan loopback ini, tidak disimpan/dilog Core.
    let session: AssistedSession = c
        .call("POST", "/v1/assisted/sessions", Some(json!({
            "url": req.url,
            "max_bytes": st.config.max_upload_bytes,
            "max_duration_secs": st.config.import_max_minutes * 60,
        })))
        .await
        .map_err(ModuleError::into_api)?;
    validate_session(&session)?;
    st.assisted_sessions.record(&session);
    if session.open_url.is_none() {
        return Err(ApiError::Upstream("Modul cloud tidak mengembalikan tautan untuk dibuka.".into()));
    }
    Ok(Json(session))
}

fn checked_session_id(id: &str) -> Result<&str, ApiError> {
    valid_opaque_id(id).then_some(id)
        .ok_or_else(|| ApiError::BadRequest("Sesi unduhan terbantu tidak valid. Mulai lagi dari tautannya.".into()))
}

pub async fn assisted_get(State(st): State<SharedState>, UrlPath(id): UrlPath<String>) -> Result<Json<AssistedSession>, ApiError> {
    let c = client(&st)?;
    let id = checked_session_id(&id)?;
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    let mut session: AssistedSession = c.call("GET", &format!("/v1/assisted/sessions/{id}"), None).await.map_err(ModuleError::into_api)?;
    validate_session(&session)?;
    st.assisted_sessions.record(&session);
    session.open_url = None; // tautan hanya pada respons pembuatan sesi
    Ok(Json(session))
}

pub async fn assisted_cancel(State(st): State<SharedState>, UrlPath(id): UrlPath<String>) -> Result<Json<AssistedSession>, ApiError> {
    let c = client(&st)?;
    let id = checked_session_id(&id)?;
    c.verified_health(&st).await.map_err(ModuleError::into_api)?;
    let mut session: AssistedSession = c
        .call("POST", &format!("/v1/assisted/sessions/{id}/cancel"), Some(json!({})))
        .await
        .map_err(ModuleError::into_api)?;
    validate_session(&session)?;
    st.assisted_sessions.record(&session);
    session.open_url = None;
    Ok(Json(session))
}

#[derive(Deserialize)]
pub struct AssistedImportReq {
    candidate_id: String,
    #[serde(default)]
    confirm_rights: bool,
    target_language: String,
    #[serde(default)]
    auto_process: bool,
}

fn checked_target(raw: &str) -> Option<String> {
    let l = raw.trim().to_ascii_lowercase();
    (l != AUTO && valid_language(&l)).then_some(l)
}

pub async fn assisted_import(State(st): State<SharedState>, UrlPath(id): UrlPath<String>, Json(req): Json<AssistedImportReq>) -> Result<(StatusCode, Json<Job>), ApiError> {
    client(&st)?;
    let id = checked_session_id(&id)?;
    if !req.confirm_rights {
        return Err(rights_error());
    }
    if !valid_opaque_id(&req.candidate_id) {
        return Err(ApiError::BadRequest("Pilihan berkas tidak valid. Muat ulang status sesi.".into()));
    }
    let target = checked_target(&req.target_language)
        .ok_or_else(|| ApiError::BadRequest("Kode bahasa tujuan tidak valid (contoh: id, en, pt-br)".into()))?;
    // Parameter job HANYA empat field ini: URL, nama/path Downloads, dan
    // data sesi layanan tidak pernah masuk DB.
    st.assisted_sessions.record_import(id);
    let job = st.jobs.enqueue_with(JobKind::ImportCloud, None, Some(json!({
        "session_id": id,
        "candidate_id": req.candidate_id,
        "target_language": target,
        "auto_process": req.auto_process,
    }))).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

// ---------- job unduhan sementara ----------

#[derive(Deserialize)]
struct DownloadResult {
    relative_path: String,
    #[serde(default)]
    size_bytes: Option<u64>,
    display_name: String,
}

/// Kurung `relative_path` modul di dalam tmp-nya sesudah canonicalize.
fn confined_tmp_file(tmp_root: &Path, relative: &str) -> Result<PathBuf, String> {
    let rel = Path::new(relative);
    if relative.is_empty() || rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("Modul cloud mengembalikan path berkas yang tidak valid.".into());
    }
    let root = std::fs::canonicalize(tmp_root).map_err(|_| "Folder sementara modul cloud tidak ditemukan.".to_string())?;
    let target = std::fs::canonicalize(root.join(rel)).map_err(|_| "Berkas hasil modul cloud tidak ditemukan.".to_string())?;
    if !target.starts_with(&root) || target == root {
        return Err("Berkas hasil modul cloud berada di luar folder sementaranya.".into());
    }
    Ok(target)
}

/// Ukuran nyata + FFprobe + batas durasi untuk berkas tmp modul, jalur lama
/// maupun terbantu. Klaim ukuran modul yang tidak cocok dengan filesystem
/// ditolak; yang dipakai selanjutnya selalu ukuran nyata.
async fn checked_tmp_size(st: &SharedState, path: &Path, claimed: Option<u64>) -> Result<u64, String> {
    let meta = tokio::fs::metadata(path).await.map_err(|_| "Berkas hasil modul cloud tidak ditemukan.".to_string())?;
    if !meta.is_file() {
        return Err("Hasil modul cloud bukan berkas.".into());
    }
    if meta.len() == 0 || meta.len() > st.config.max_upload_bytes {
        return Err("Berkas cloud kosong atau melebihi batas ukuran GenVora.".into());
    }
    if claimed.is_some_and(|n| n != meta.len()) {
        return Err("Ukuran berkas hasil modul cloud tidak cocok dengan yang dilaporkan.".into());
    }
    let info = media::probe(path).await?;
    if let Some(secs) = info.duration_secs {
        if secs > (st.config.import_max_minutes * 60) as f64 {
            return Err(format!("Video lebih panjang dari batas impor {} menit.", st.config.import_max_minutes));
        }
    }
    Ok(meta.len())
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    // Job terbantu dikenali dari parameter sesinya; job lama (item_id)
    // berjalan persis seperti sebelumnya, tanpa migrasi.
    if job.params.as_ref().is_some_and(|p| !p["session_id"].is_null()) {
        run_assisted(st, job, cancel).await
    } else {
        run_download(st, job, cancel).await
    }
}

async fn session_call(c: &CloudClient, session_id: &str, action: &str, job: &Job) -> Result<AssistedSession, ModuleError> {
    c.call("POST", &format!("/v1/assisted/sessions/{session_id}/{action}"),
        Some(json!({ "operation_id": job.id.to_string() }))).await
}

fn cleanup_unfinished(detail: &str) -> String {
    format!("Video sudah masuk Pustaka, tetapi pembersihan berkas unduhan aslinya belum selesai ({detail}). Coba lagi job ini.")
}

/// Complete klaim sesudah finalisasi. Sukses ber-`message` (mis. berkas
/// sumber berubah sejak klaim, jadi modul sengaja tidak menghapusnya) tetap
/// sukses: Core tidak mencatat isi pesan itu (bisa memuat nama berkas), dan
/// UI mengambilnya sendiri lewat GET sesi. `ignore_missing` hanya untuk
/// retry yang medianya sudah ada: sesi di memori modul yang sudah hilang
/// (`not_found_or_expired`) tidak bisa dibersihkan lagi, tetapi error lain
/// apa pun tetap menggagalkan job agar pembersihannya diulang.
async fn complete_claim(st: &SharedState, c: &CloudClient, session_id: &str, job: &Job, ignore_missing: bool) -> Result<(), String> {
    match session_call(c, session_id, "complete", job).await {
        Ok(session) => {
            st.assisted_sessions.record(&session);
            if session.message.is_some() {
                tracing::warn!("complete unduhan terbantu sukses dengan pesan sesi; pesan ditampilkan UI lewat GET sesi");
            }
            Ok(())
        }
        Err(e) if ignore_missing && e.code == "not_found_or_expired" => {
            st.assisted_sessions.remove(session_id);
            Ok(())
        }
        Err(e) => Err(cleanup_unfinished(&e.message)),
    }
}

/// Pemrosesan otomatis opsional sesudah impor terbantu: hanya bila ada
/// audio, belum ada transkrip, dan mesin transkripsi sehat (termasuk folder
/// audio yang cocok). Mesin mati/tidak dikonfigurasi bukan kegagalan impor.
/// Terjemahannya dirantai generik oleh job transkripsi (`auto_translate`).
async fn maybe_auto_process(st: &SharedState, rec: &MediaRecord, target: &str, auto: bool) {
    if !auto || rec.info.audio.is_empty() || rec.transcript.is_some() {
        return;
    }
    let Some(engine) = &st.engine else { return };
    match engine.health().await {
        Some(h) if crate::same_path(&h.audio_root, &st.storage.audio_root()) => {}
        _ => {
            tracing::warn!("pemrosesan otomatis dilewati: mesin transkripsi tidak sehat");
            return;
        }
    }
    if let Err(e) = st.jobs.enqueue_with(JobKind::Transcribe, Some(rec.id), Some(json!({
        "language": null,
        "auto_translate": { "target_language": target },
    }))).await {
        tracing::warn!("gagal menjadwalkan transkripsi otomatis: {e:?}");
    }
}

/// Override bahasa tujuan per video; field override lain yang sudah ada
/// dipertahankan.
async fn apply_target_override(st: &SharedState, id: Uuid, target: &str) -> Result<MediaRecord, String> {
    let target = target.to_string();
    st.storage.update_record(id, move |r| {
        let mut ov = r.overrides.clone().unwrap_or_default();
        ov.target_language = Some(target);
        r.overrides = Some(ov);
    }).await.ok().flatten()
        .ok_or_else(|| "Video sudah masuk Pustaka, tetapi bahasa tujuannya belum tersimpan. Coba lagi job ini.".to_string())
}

async fn run_assisted(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let fail = |m: String| RunError::Failed(m);
    let p = job.params.clone().unwrap_or(serde_json::Value::Null);
    let (Some(session_id), Some(candidate_id), Some(target)) = (
        p["session_id"].as_str().filter(|id| valid_opaque_id(id)).map(str::to_string),
        p["candidate_id"].as_str().filter(|id| valid_opaque_id(id)).map(str::to_string),
        p["target_language"].as_str().and_then(checked_target),
    ) else {
        return Err(fail("Job unduhan terbantu tanpa sesi, pilihan, atau bahasa yang valid".into()));
    };
    let auto = p["auto_process"].as_bool().unwrap_or(false);

    // Id media = id job: retry sesudah finalisasi berhasil (mis. complete
    // terputus) menemukan medianya, bukan mengklaim berkas kedua. Hanya
    // sesi yang sudah hilang dari memori modul (`not_found_or_expired`) yang
    // boleh diabaikan; modul tidak dikonfigurasi/tidak terjangkau, health
    // gagal, dan error complete lain menggagalkan job dengan pesan bahwa
    // videonya sudah di Pustaka tetapi pembersihannya belum selesai, supaya
    // retry berikutnya benar-benar mencobanya lagi.
    if let Ok(Some(_)) = st.storage.get_record(job.id).await {
        let rec = apply_target_override(st, job.id, &target).await.map_err(fail)?;
        let _ = st.jobs.set_media(job.id, rec.id).await;
        let Some(c) = &st.cloud else {
            return Err(fail(cleanup_unfinished("modul cloud tidak dikonfigurasi (GENVORA_CLOUD_URL)")));
        };
        c.verified_health(st).await.map_err(|e| fail(cleanup_unfinished(&e.message)))?;
        complete_claim(st, c, &session_id, job, true).await.map_err(fail)?;
        maybe_auto_process(st, &rec, &target, auto).await;
        return Ok(());
    }

    let Some(c) = &st.cloud else {
        return Err(fail("Modul cloud tidak dikonfigurasi (GENVORA_CLOUD_URL).".into()));
    };
    c.verified_health(st).await.map_err(|e| fail(e.message))?;
    if cancel.is_cancelled() {
        // Abort idempoten untuk operation job ini tetap dikirim, walau
        // klaimnya belum tentu terdaftar di modul.
        if let Ok(session) = session_call(c, &session_id, "abort", job).await { st.assisted_sessions.record(&session); }
        return Err(RunError::Cancelled);
    }
    // Claim: modul menyalin aman ke tmp-nya; berkas sumber pengguna belum
    // disentuh sampai complete, jadi kegagalan apa pun sebelum itu cukup
    // di-abort dan sumber tetap utuh. Abort dimiliki pemanggil ini, bukan
    // `stream_result` (`cancel_request` kosong), agar SELALU terkirim untuk
    // operation job ini: termasuk cancel saat permintaan claim masih
    // dikirim/menunggu header, cancel di tengah NDJSON, dan error
    // `cancelled` dari modul, yang tidak semuanya melewati cabang
    // pembatalan di dalam stream.
    let result = match stream_result(st, c, job,
        &format!("/v1/assisted/sessions/{session_id}/claim"),
        json!({ "candidate_id": candidate_id, "operation_id": job.id.to_string(), "max_bytes": st.config.max_upload_bytes }),
        None,
        &cancel).await
    {
        Ok(r) => r,
        Err(e) => {
            if let Ok(session) = session_call(c, &session_id, "abort", job).await { st.assisted_sessions.record(&session); }
            return Err(e);
        }
    };
    if cancel.is_cancelled() {
        if let Ok(session) = session_call(c, &session_id, "abort", job).await { st.assisted_sessions.record(&session); }
        return Err(RunError::Cancelled);
    }
    let finish = async {
        let path = confined_tmp_file(&st.storage.cloud_tmp_root(), &result.relative_path)?;
        let size = checked_tmp_size(st, &path, result.size_bytes).await?;
        // Finalisasi yang sama dengan upload (FFprobe ulang, nama internal
        // aman), hanya transkripsi otomatis global ditekan: jalur ini
        // memutuskan pemrosesan dari pilihan pengguna + health mesin.
        // source_url sengaja kosong: tautan sensitif tidak disimpan.
        finalize_upload_with_auto_transcribe(st, &path, size, sanitize_display_name(&result.display_name), job.id, false).await
            .map_err(|e| e.user_message())
    };
    let rec = match finish.await {
        Ok(rec) => rec,
        Err(message) => {
            if let Ok(session) = session_call(c, &session_id, "abort", job).await { st.assisted_sessions.record(&session); } // tmp klaim dibersihkan modul, sumber utuh
            return Err(fail(message));
        }
    };
    // Sesudah finalisasi tidak ada abort lagi: berkas sudah di Pustaka.
    let rec = apply_target_override(st, rec.id, &target).await.map_err(fail)?;
    let _ = st.jobs.set_media(job.id, rec.id).await;
    // Di sini sesi yang hilang pun gagal: yang mengabaikannya hanya retry
    // yang medianya sudah ada.
    complete_claim(st, c, &session_id, job, false).await.map_err(fail)?;
    maybe_auto_process(st, &rec, &target, auto).await;
    Ok(())
}

async fn run_download(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let fail = |m: String| RunError::Failed(m);
    let item_id = job.params.as_ref().and_then(|p| p["item_id"].as_str()).filter(|id| valid_item_id(id))
        .ok_or_else(|| fail("Job cloud tanpa item yang valid".into()))?.to_string();
    let Some(c) = &st.cloud else {
        return Err(fail("Modul cloud tidak dikonfigurasi (GENVORA_CLOUD_URL).".into()));
    };
    c.verified_health(st).await.map_err(|e| fail(e.message))?;
    let result = download(st, c, job, &item_id, &cancel).await?;
    let path = confined_tmp_file(&st.storage.cloud_tmp_root(), &result.relative_path).map_err(fail)?;
    let finish = async {
        let size = checked_tmp_size(st, &path, result.size_bytes).await?;
        let id = Uuid::new_v4();
        let rec = finalize_upload(st, &path, size, sanitize_display_name(&result.display_name), id).await
            .map_err(|e| e.user_message())?;
        // source_url sengaja kosong: tautan sensitif tidak disimpan.
        let _ = st.jobs.set_media(job.id, rec.id).await;
        Ok::<(), String>(())
    };
    match finish.await {
        Ok(()) => Ok(()),
        Err(message) => {
            let _ = tokio::fs::remove_file(&path).await;
            Err(fail(message))
        }
    }
}

async fn download(st: &SharedState, c: &CloudClient, job: &Job, item_id: &str, cancel: &CancellationToken) -> Result<DownloadResult, RunError> {
    stream_result(st, c, job, &format!("/v1/items/{item_id}/download"),
        json!({ "operation_id": job.id.to_string(), "max_bytes": st.config.max_upload_bytes }),
        Some((format!("/v1/operations/{}/cancel", job.id), json!({}))), cancel).await
}

async fn send_cancel_request(c: &CloudClient, cancel_request: &Option<(String, serde_json::Value)>) {
    if let Some((path, body)) = cancel_request {
        let _: Result<serde_json::Value, _> = c.call("POST", path, Some(body.clone())).await;
    }
}

/// Satu operasi NDJSON modul (unduhan lama atau claim terbantu): progres
/// diteruskan ke job, hasil/error terstruktur, diam terlalu lama = gagal,
/// dan pembatalan menutup koneksi lalu mengirim permintaan batal operasi
/// yang sesuai (`cancel_request`), termasuk bila batalnya tiba saat
/// permintaan masih dikirim/menunggu header. Claim terbantu mengosongkan
/// `cancel_request` karena abort-nya dikirim pemanggil untuk semua
/// kegagalan dan pembatalan.
async fn stream_result(st: &SharedState, c: &CloudClient, job: &Job, path: &str, body: serde_json::Value, cancel_request: Option<(String, serde_json::Value)>, cancel: &CancellationToken) -> Result<DownloadResult, RunError> {
    let body = body.to_string();
    let (status, mut reader) = tokio::select! {
        _ = cancel.cancelled() => {
            // Future send dijatuhkan (koneksi tertutup), tetapi modul bisa
            // sudah menerima operasinya, jadi batalnya tetap dikirim.
            send_cancel_request(c, &cancel_request).await;
            return Err(RunError::Cancelled);
        }
        r = c.send("POST", path, body.as_bytes(), MAX_DOWNLOAD_STREAM) =>
            r.map_err(|e| RunError::Failed(e.message))?,
    };
    if status != 200 {
        let mut text = String::new();
        let _ = reader.read_to_string(&mut text).await;
        let value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
        return Err(RunError::Failed(c.error_from(&value, status).message));
    }
    let mut line = String::new();
    loop {
        line.clear();
        let n = tokio::select! {
            _ = cancel.cancelled() => {
                drop(reader); // menutup koneksi NDJSON = membatalkan di modul
                send_cancel_request(c, &cancel_request).await;
                return Err(RunError::Cancelled);
            }
            r = timeout(IDLE_TIMEOUT, reader.read_line(&mut line)) => match r {
                Err(_) => return Err(RunError::Failed("Modul cloud tidak merespons (timeout operasi).".into())),
                Ok(Err(_)) => return Err(RunError::Failed("Koneksi ke modul cloud terputus di tengah operasi.".into())),
                Ok(Ok(n)) => n,
            },
        };
        if n == 0 {
            return Err(RunError::Failed("Modul cloud berhenti sebelum operasi selesai.".into()));
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
        match value["type"].as_str() {
            Some("progress") => {
                if let Some(p) = value["value"].as_f64() {
                    st.jobs.set_progress(job.id, p.clamp(0.0, 0.99)).await;
                }
            }
            Some("result") => {
                return serde_json::from_value(value["data"].clone())
                    .map_err(|_| RunError::Failed("Hasil modul cloud tidak sesuai protokol v1.".into()));
            }
            Some("error") => {
                let e = c.error_from(&value, 502);
                return Err(if e.code == "cancelled" { RunError::Cancelled } else { RunError::Failed(e.message) });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_modules_are_accepted() {
        assert!(CloudClient::from_url("http://127.0.0.1:8780", None).is_ok());
        assert!(CloudClient::from_url("http://localhost:8780", None).is_ok());
        for bad in ["http://192.168.1.5:8780", "https://127.0.0.1:8780", "http://127.0.0.1", "http://127.0.0.1:8780/x"] {
            assert!(CloudClient::from_url(bad, None).is_err(), "harus ditolak: {bad}");
        }
    }

    #[test]
    fn module_paths_stay_inside_tmp() {
        let dir = std::env::temp_dir().join(format!("genvora-cloud-test-{}", Uuid::new_v4()));
        let tmp = dir.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("a.part"), b"x").unwrap();
        std::fs::write(dir.join("rahasia"), b"x").unwrap();
        assert!(confined_tmp_file(&tmp, "a.part").is_ok());
        for bad in ["../rahasia", "/etc/passwd", "", "a/../../rahasia", "./a.part"] {
            assert!(confined_tmp_file(&tmp, bad).is_err(), "harus ditolak: {bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
