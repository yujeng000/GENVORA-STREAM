//! Relay HLS/MP4 (opt-in: GENVORA_RELAY_ENABLED=1).
//!
//! Browser tidak mengambil stream dari situs sumber (yang sering memblokir lewat CORS/Referer),
//! tetapi dari backend ini. Backend mengambil playlist dan segmen, lalu meneruskannya TANPA menyimpan ke disk.
//!
//! Keamanan (endpoint ini membuat server mengambil URL luar, jadi risikonya SSRF):
//! - Setiap URL, termasuk tiap redirect, divalidasi `url_guard::check`.
//! - Resolver DNS menyaring alamat privat saat menyambung (mencegah DNS rebinding).
//! - Browser hanya dapat meminta URL yang muncul di playlist hasil tulis ulang: tiap URL ditandatangani
//!   HMAC-SHA256 dengan kunci acak per proses, sehingga ini bukan proxy terbuka.
//! - Respons non-media dipaksa `application/octet-stream` (HTML dari sumber tidak pernah disajikan dari origin ini).
//! - Batas: jumlah sesi, ukuran playlist, ukuran respons, dan permintaan paralel.
use crate::{error::ApiError, url_guard::{self, SourceKind}, SharedState};
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use tokio_stream::StreamExt;
use uuid::Uuid;

const MAX_SESSIONS: usize = 32;
const SESSION_TTL: Duration = Duration::from_secs(6 * 3600);
const MAX_PLAYLIST_BYTES: usize = 4 * 1024 * 1024;
/// Batas tulis ulang playlist: masukan 4 MB berisi baris/URI sangat pendek dapat
/// mengembang jauh lebih besar setelah tiap URI ditandatangani, jadi baris, jumlah
/// URI, dan keluaran dibatasi sendiri. Playlist normal berjam-jam tetap jauh di bawahnya.
const MAX_PLAYLIST_LINES: usize = 200_000;
const MAX_PLAYLIST_LINE_BYTES: usize = 8192;
const MAX_PLAYLIST_URIS: usize = 100_000;
const MAX_PLAYLIST_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const MAX_PARALLEL: usize = 16;

#[derive(Clone)]
struct Session {
    referer: Option<String>,
    user_agent: Option<String>,
    created: Instant,
}

pub struct Relay {
    secret: [u8; 32],
    client: reqwest::Client,
    sessions: Mutex<HashMap<String, Session>>,
    gate: Arc<Semaphore>,
}

/// Resolver DNS yang membuang alamat privat/loopback/metadata. Karena koneksi memakai hasil resolver ini,
/// tidak ada celah antara "cek" dan "pakai" (DNS rebinding).
struct GuardedResolver {
    allow_private: bool,
}

impl reqwest::dns::Resolve for GuardedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allow = self.allow_private;
        Box::pin(async move {
            let host = name.as_str().to_string();
            let found = tokio::net::lookup_host((host.as_str(), 0)).await?;
            let ok: Vec<SocketAddr> = found.filter(|a| allow || !url_guard::is_blocked_ip(a.ip())).collect();
            if ok.is_empty() {
                return Err("host tidak ditemukan atau mengarah ke alamat jaringan privat".into());
            }
            let it: reqwest::dns::Addrs = Box::new(ok.into_iter());
            Ok(it)
        })
    }
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut h = Sha256::new();
    h.update(ipad);
    h.update(msg);
    let inner = h.finalize();
    let mut h = Sha256::new();
    h.update(opad);
    h.update(inner);
    h.finalize().into()
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |x, (p, q)| x | (p ^ q)) == 0
}

impl Relay {
    pub fn new(allow_private: bool) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none()) // redirect ditangani manual agar tiap hop divalidasi
            .no_proxy() // proxy sistem akan melakukan DNS sendiri dan melewati penyaringan
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(4)
            .dns_resolver(Arc::new(GuardedResolver { allow_private }))
            .build()
            .map_err(|e| format!("klien relay gagal dibuat: {e}"))?;
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut secret = [0u8; 32];
        secret[..16].copy_from_slice(a.as_bytes());
        secret[16..].copy_from_slice(b.as_bytes());
        Ok(Self { secret, client, sessions: Mutex::new(HashMap::new()), gate: Arc::new(Semaphore::new(MAX_PARALLEL)) })
    }

    fn tag(&self, id: &str, url: &str) -> String {
        let mut m = Vec::with_capacity(id.len() + url.len() + 1);
        m.extend_from_slice(id.as_bytes());
        m.push(0);
        m.extend_from_slice(url.as_bytes());
        B64.encode(hmac_sha256(&self.secret, &m))
    }

    fn verify(&self, id: &str, url: &str, tag: &str) -> bool {
        ct_eq(self.tag(id, url).as_bytes(), tag.as_bytes())
    }

    /// URL relay (relatif terhadap origin) untuk satu URL sumber absolut.
    pub fn url_for(&self, id: &str, abs: &str) -> String {
        format!("/api/relay/{id}/x?u={}&s={}", B64.encode(abs), self.tag(id, abs))
    }

    fn create_session(&self, referer: Option<String>, user_agent: Option<String>) -> String {
        let mut g = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        g.retain(|_, s| s.created.elapsed() < SESSION_TTL);
        while g.len() >= MAX_SESSIONS {
            let oldest = g.iter().min_by_key(|(_, s)| s.created).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => g.remove(&k),
                None => break,
            };
        }
        let id = Uuid::new_v4().simple().to_string();
        g.insert(id.clone(), Session { referer, user_agent, created: Instant::now() });
        id
    }

    fn session(&self, id: &str) -> Option<Session> {
        let g = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        g.get(id).filter(|s| s.created.elapsed() < SESSION_TTL).cloned()
    }

    async fn fetch(&self, allow_private: bool, sess: &Session, start: &str, range: Option<&str>) -> Result<(reqwest::Response, Url), String> {
        let mut cur = start.to_string();
        for _ in 0..=MAX_REDIRECTS {
            let checked = url_guard::check(&cur, allow_private).await.map_err(|e| e.message().to_string())?;
            let mut rb = self.client.get(&checked.normalized);
            if let Some(r) = &sess.referer {
                rb = rb.header(header::REFERER, r);
            }
            if let Some(u) = &sess.user_agent {
                rb = rb.header(header::USER_AGENT, u);
            }
            if let Some(r) = range {
                rb = rb.header(header::RANGE, r);
            }
            let resp = rb.send().await.map_err(|e| {
                if e.is_timeout() {
                    "Sumber terlalu lama merespons".to_string()
                } else if e.is_connect() {
                    "Tidak dapat terhubung ke sumber (atau alamatnya diblokir)".to_string()
                } else {
                    "Gagal mengambil data dari sumber".to_string()
                }
            })?;
            if resp.status().is_redirection() {
                let loc = resp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).ok_or("Redirect tanpa lokasi")?;
                cur = resp.url().join(loc).map_err(|_| "Lokasi redirect tidak valid".to_string())?.to_string();
                continue;
            }
            let url = resp.url().clone();
            return Ok((resp, url));
        }
        Err("Terlalu banyak redirect".into())
    }
}

fn resolve_ref(base: &Url, raw: &str, map: &dyn Fn(&str) -> String) -> Option<String> {
    let u = base.join(raw.trim()).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| map(u.as_str()))
}

/// Ganti nilai `URI="..."` pada satu baris tag HLS. `None` bila jumlah URI melewati batas.
fn rewrite_attr_uris(line: &str, base: &Url, map: &dyn Fn(&str) -> String, uris: &mut usize) -> Option<String> {
    let mut out = String::with_capacity(line.len() + 64);
    let mut rest = line;
    while let Some(i) = rest.find("URI=\"") {
        let (head, tail) = rest.split_at(i + 5);
        out.push_str(head);
        match tail.find('"') {
            Some(j) => {
                let val = &tail[..j];
                *uris += 1;
                if *uris > MAX_PLAYLIST_URIS {
                    return None;
                }
                if val.starts_with("data:") {
                    out.push_str(val);
                } else {
                    out.push_str(&resolve_ref(base, val, map).unwrap_or_default());
                }
                rest = &tail[j..];
            }
            None => {
                out.push_str(tail);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

/// Tulis ulang playlist HLS: semua URL (segmen, kunci, peta init, playlist varian, rendisi) lewat `map`.
/// `None` bila baris/jumlah URI/keluaran melewati batas (playlist rekayasa ditolak utuh, bukan dipotong).
pub fn rewrite_playlist(text: &str, base: &Url, map: &dyn Fn(&str) -> String) -> Option<String> {
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut uris = 0usize;
    for (n, raw) in text.lines().enumerate() {
        if n >= MAX_PLAYLIST_LINES || raw.len() > MAX_PLAYLIST_LINE_BYTES {
            return None;
        }
        let line = raw.trim_end();
        if line.trim().is_empty() {
            out.push('\n');
            continue;
        }
        if line.starts_with('#') {
            out.push_str(&rewrite_attr_uris(line, base, map, &mut uris)?);
        } else {
            uris += 1;
            if uris > MAX_PLAYLIST_URIS {
                return None;
            }
            if let Some(u) = resolve_ref(base, line, map) {
                out.push_str(&u);
            }
        }
        out.push('\n');
        if out.len() > MAX_PLAYLIST_OUTPUT_BYTES {
            return None;
        }
    }
    Some(out)
}

fn safe_content_type(ct: &str) -> String {
    let main = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ok = (main.starts_with("video/") || main.starts_with("audio/")) && main.len() < 64 && main.chars().all(|c| c.is_ascii_alphanumeric() || "/.+-_".contains(c));
    if ok { main } else { "application/octet-stream".into() }
}

fn err(status: StatusCode, code: &str, msg: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": msg } }))).into_response()
}

fn clean_header(v: Option<String>, name: &str, url_only: bool) -> Result<Option<String>, ApiError> {
    let Some(v) = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else { return Ok(None) };
    let bad = v.len() > 512 || !v.chars().all(|c| c.is_ascii() && !c.is_ascii_control());
    if bad || (url_only && !((v.starts_with("http://") || v.starts_with("https://")) && v.parse::<Url>().is_ok())) {
        return Err(ApiError::BadRequest(format!("{name} tidak valid")));
    }
    Ok(Some(v))
}

#[derive(Deserialize)]
pub struct CreateReq {
    url: String,
    #[serde(default)]
    referer: Option<String>,
    #[serde(default)]
    user_agent: Option<String>,
    /// "hls" atau "direct"; kosong = ditebak dari ekstensi URL.
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Serialize)]
pub struct CreateResp {
    id: String,
    play_url: String,
    kind: SourceKind,
}

pub async fn create(State(st): State<SharedState>, Json(req): Json<CreateReq>) -> Result<Json<CreateResp>, ApiError> {
    if !st.config.relay_enabled {
        return Err(ApiError::Disabled("Relay tidak diaktifkan (set GENVORA_RELAY_ENABLED=1).".into()));
    }
    let checked = url_guard::check(&req.url, st.config.allow_private_urls).await.map_err(|e| ApiError::BadRequest(e.message().to_string()))?;
    let kind = match req.kind.as_deref().unwrap_or("") {
        "hls" => SourceKind::Hls,
        "direct" => SourceKind::Direct,
        "" => if checked.kind == SourceKind::Hls { SourceKind::Hls } else { SourceKind::Direct },
        _ => return Err(ApiError::BadRequest("kind harus hls atau direct".into())),
    };
    let referer = clean_header(req.referer, "Referer", true)?;
    let user_agent = clean_header(req.user_agent, "User-Agent", false)?;
    let id = st.relay.create_session(referer, user_agent);
    Ok(Json(CreateResp { play_url: st.relay.url_for(&id, &checked.normalized), id, kind }))
}

#[derive(Deserialize)]
pub struct XQuery {
    u: String,
    s: String,
}

pub async fn fetch(State(st): State<SharedState>, Path(id): Path<String>, Query(q): Query<XQuery>, headers: HeaderMap) -> Response {
    if !st.config.relay_enabled {
        return err(StatusCode::NOT_IMPLEMENTED, "feature_disabled", "Relay tidak diaktifkan.");
    }
    let Some(sess) = st.relay.session(&id) else {
        return err(StatusCode::NOT_FOUND, "not_found", "Sesi relay tidak ditemukan atau sudah berakhir. Muat ulang video.");
    };
    let Some(target) = B64.decode(q.u.as_bytes()).ok().and_then(|b| String::from_utf8(b).ok()).filter(|u| u.len() <= 4096) else {
        return err(StatusCode::BAD_REQUEST, "bad_request", "Parameter tidak valid");
    };
    if !st.relay.verify(&id, &target, &q.s) {
        return err(StatusCode::FORBIDDEN, "forbidden", "Tanda tangan relay tidak cocok");
    }
    let permit = match tokio::time::timeout(Duration::from_secs(10), st.relay.gate.clone().acquire_owned()).await {
        Ok(Ok(p)) => p,
        _ => return err(StatusCode::TOO_MANY_REQUESTS, "too_many_requests", "Relay sedang sibuk"),
    };
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|r| r.len() <= 64 && r.starts_with("bytes=") && r.chars().all(|c| c.is_ascii_digit() || "bytes=-,".contains(c)));

    let (mut resp, final_url) = match st.relay.fetch(st.config.allow_private_urls, &sess, &target, range).await {
        Ok(x) => x,
        Err(m) => return err(StatusCode::BAD_GATEWAY, "upstream_error", &m),
    };
    let status = resp.status();
    if !(status.is_success() || status == StatusCode::RANGE_NOT_SATISFIABLE) {
        return err(StatusCode::BAD_GATEWAY, "upstream_error", &format!("Sumber menolak permintaan (HTTP {})", status.as_u16()));
    }
    let ct = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let is_playlist = ct.contains("mpegurl") || final_url.path().to_ascii_lowercase().ends_with(".m3u8");

    if is_playlist {
        let mut buf: Vec<u8> = Vec::new();
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => {
                    if buf.len() + c.len() > MAX_PLAYLIST_BYTES {
                        return err(StatusCode::BAD_GATEWAY, "upstream_error", "Playlist terlalu besar");
                    }
                    buf.extend_from_slice(&c);
                }
                Ok(None) => break,
                Err(_) => return err(StatusCode::BAD_GATEWAY, "upstream_error", "Gagal membaca playlist dari sumber"),
            }
        }
        let text = String::from_utf8_lossy(&buf);
        if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
            return err(StatusCode::BAD_GATEWAY, "upstream_error", "Sumber tidak mengembalikan playlist HLS yang valid (mungkin tautan kedaluwarsa atau diblokir)");
        }
        let Some(body) = rewrite_playlist(&text, &final_url, &|abs| st.relay.url_for(&id, abs)) else {
            return err(StatusCode::BAD_GATEWAY, "upstream_error", "Playlist terlalu besar atau tidak wajar");
        };
        return (
            [
                (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
                (header::CACHE_CONTROL, "no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            body,
        )
            .into_response();
    }

    let mut b = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, safe_content_type(&ct))
        .header(header::CACHE_CONTROL, "private, max-age=300")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "sandbox");
    for name in [header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ACCEPT_RANGES] {
        if let Some(v) = resp.headers().get(&name).and_then(|v| HeaderValue::from_bytes(v.as_bytes()).ok()) {
            b = b.header(name, v);
        }
    }
    let mut sent = 0u64;
    let stream = resp.bytes_stream().map(move |c| {
        let _keep = &permit; // izin paralel dilepas saat stream selesai/dibatalkan
        match c {
            Ok(bytes) => {
                sent += bytes.len() as u64;
                if sent > MAX_BODY_BYTES { Err(std::io::Error::other("batas ukuran relay terlampaui")) } else { Ok(bytes) }
            }
            Err(e) => Err(std::io::Error::other(e)),
        }
    });
    b.body(Body::from_stream(stream)).unwrap_or_else(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Terjadi kesalahan pada server"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn hmac_matches_rfc4231_vectors() {
        assert_eq!(hex(&hmac_sha256(&[0x0b; 20], b"Hi There")), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        assert_eq!(hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        // kunci lebih panjang dari blok (kasus uji 6)
        assert_eq!(
            hex(&hmac_sha256(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First")),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn rewrites_every_uri_kind() {
        let base = Url::parse("https://cdn.example/v/a/master.m3u8?t=1").unwrap();
        let pl = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x1\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-MEDIA:TYPE=AUDIO,URI=\"/aud/a.m3u8\",NAME=\"x\"\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"data:text/plain;base64,AAAA\"\n#EXTINF:4.0,\nseg1.ts\n#EXTINF:4.0,\nhttps://other.example/s2.ts?x=1&y=2\n\n#EXT-X-ENDLIST\n";
        let out = rewrite_playlist(pl, &base, &|u| format!("<{u}>")).unwrap();
        assert!(out.contains("URI=\"<https://cdn.example/v/a/key.bin>\",IV=0x1"), "{out}");
        assert!(out.contains("URI=\"<https://cdn.example/v/a/init.mp4>\""));
        assert!(out.contains("URI=\"<https://cdn.example/aud/a.m3u8>\",NAME=\"x\""));
        assert!(out.contains("URI=\"data:text/plain;base64,AAAA\""));
        assert!(out.contains("\n<https://cdn.example/v/a/seg1.ts>\n"));
        assert!(out.contains("\n<https://other.example/s2.ts?x=1&y=2>\n"));
        assert!(out.contains("#EXT-X-ENDLIST"));
    }

    #[test]
    fn non_http_references_are_dropped() {
        let base = Url::parse("https://cdn.example/a.m3u8").unwrap();
        let out = rewrite_playlist("#EXTM3U\nfile:///etc/passwd\nftp://x/y.ts\n#EXT-X-MAP:URI=\"javascript:alert(1)\"\n", &base, &|u| format!("<{u}>")).unwrap();
        assert!(!out.contains("passwd") && !out.contains("ftp://") && !out.contains("javascript"), "{out}");
    }

    #[test]
    fn signatures_bind_session_and_url() {
        let r = Relay::new(false).unwrap();
        let t = r.tag("s1", "https://a/b.ts");
        assert!(r.verify("s1", "https://a/b.ts", &t));
        assert!(!r.verify("s2", "https://a/b.ts", &t));
        assert!(!r.verify("s1", "https://a/c.ts", &t));
        assert!(!r.verify("s1", "https://a/b.ts", "AAAA"));
    }

    #[test]
    fn only_media_content_types_pass() {
        assert_eq!(safe_content_type("video/MP2T"), "video/mp2t");
        assert_eq!(safe_content_type("audio/mp4; codecs=x"), "audio/mp4");
        assert_eq!(safe_content_type("text/html"), "application/octet-stream");
        assert_eq!(safe_content_type("image/svg+xml"), "application/octet-stream");
        assert_eq!(safe_content_type(""), "application/octet-stream");
    }

    #[test]
    fn session_cap_evicts_oldest() {
        let r = Relay::new(false).unwrap();
        let first = r.create_session(None, None);
        for _ in 0..MAX_SESSIONS {
            r.create_session(None, None);
        }
        assert!(r.session(&first).is_none());
        assert!(r.sessions.lock().unwrap().len() <= MAX_SESSIONS);
    }

    #[tokio::test]
    async fn resolver_refuses_loopback_hostnames_at_connect_time() {
        // Menembak klien langsung (melewati url_guard) membuktikan penyaringan terjadi di tingkat koneksi,
        // sehingga DNS rebinding (nama publik -> IP privat) tidak lolos.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                if let Ok((mut s, _)) = l.accept().await {
                    use tokio::io::AsyncWriteExt;
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok").await;
                }
            }
        });
        let url = format!("http://localhost:{port}/");
        let strict = Relay::new(false).unwrap();
        assert!(strict.client.get(&url).send().await.is_err(), "host yang resolve ke loopback harus ditolak");
        let dev = Relay::new(true).unwrap();
        assert_eq!(dev.client.get(&url).send().await.unwrap().status(), 200);
    }

    #[test]
    fn playlist_rewrite_is_bounded() {
        let base = Url::parse("https://cdn.example/a.m3u8").unwrap();
        let map = |u: &str| format!("<{u}>");
        // Baris raksasa, terlalu banyak baris, dan terlalu banyak URI ditolak utuh.
        assert!(rewrite_playlist(&format!("#EXTM3U\n{}.ts\n", "a".repeat(MAX_PLAYLIST_LINE_BYTES)), &base, &map).is_none());
        assert!(rewrite_playlist(&"#x\n".repeat(MAX_PLAYLIST_LINES + 1), &base, &map).is_none());
        assert!(rewrite_playlist(&"a.ts\n".repeat(MAX_PLAYLIST_URIS + 1), &base, &map).is_none());
        // URI atribut ikut dihitung, bukan hanya baris segmen.
        let attr = format!("#EXT-X-MAP:{}\n", "URI=\"a\" ".repeat(900));
        assert!(attr.len() <= MAX_PLAYLIST_LINE_BYTES + 1);
        assert!(rewrite_playlist(&attr.repeat(MAX_PLAYLIST_URIS / 900 + 1), &base, &map).is_none());
        // Keluaran yang mengembang melewati batas (tanda tangan panjang) juga ditolak.
        let long_map = |_: &str| "x".repeat(4096);
        assert!(rewrite_playlist(&"a.ts\n".repeat(MAX_PLAYLIST_OUTPUT_BYTES / 4096 + 1), &base, &long_map).is_none());
        // Playlist normal yang besar tetap lolos.
        assert!(rewrite_playlist(&"#EXTINF:4,\na.ts\n".repeat(10_000), &base, &map).is_some());
    }
}
