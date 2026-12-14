//! Transport HTTP/1.0 minimal ke server LOKAL (tanpa TLS, tanpa dependensi baru), dipakai semua provider berbasis HTTP.
//! `Connection: close` + HTTP/1.0 membuat server tidak memakai chunked encoding. Respons dibatasi ukurannya.
use super::ProviderError;
use serde_json::Value;
use std::{net::IpAddr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

pub const MAX_RESPONSE: u64 = 8 * 1024 * 1024;
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Memecah `http://host:port` (tanpa path/userinfo). Mengembalikan (host:port, apakah loopback).
pub fn parse_base_url(url: &str) -> Result<(String, bool), String> {
    parse_base_url_var(url, "GENVORA_TRANSLATION_URL")
}

/// Seperti [`parse_base_url`], tetapi pesan error menyebut variabel konfigurasi pemanggil
/// (dipakai juga adapter TTS lokal agar aturannya persis sama).
pub fn parse_base_url_var(url: &str, var: &str) -> Result<(String, bool), String> {
    let t = url.trim();
    if t.starts_with("https://") {
        return Err(format!("{var}: HTTPS belum didukung. Gunakan instance lokal (http://127.0.0.1:<port>) atau reverse proxy lokal."));
    }
    let rest = t.strip_prefix("http://").ok_or_else(|| format!("{var} harus berbentuk http://127.0.0.1:<port>"))?;
    let hostport = rest.trim_end_matches('/');
    if hostport.is_empty() || hostport.contains('/') || hostport.contains('@') || hostport.contains('?') {
        return Err(format!("{var} tidak valid (tanpa path, user, atau query)"));
    }
    let (host, port) = hostport.rsplit_once(':').ok_or_else(|| format!("{var} harus menyertakan port"))?;
    port.parse::<u16>().map_err(|_| format!("Port {var} tidak valid"))?;
    let h = host.trim_start_matches('[').trim_end_matches(']');
    if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')) {
        return Err(format!("Host {var} tidak valid"));
    }
    let loopback = h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
    Ok((hostport.to_string(), loopback))
}

/// Alamat provider dari konfigurasi: URL bawaan bila kosong; host non-loopback hanya dengan persetujuan eksplisit.
pub fn resolve_addr(cfg: &crate::config::TranslationProviderConfig, default_url: &str) -> Result<(String, bool), String> {
    let (addr, loopback) = parse_base_url_var(cfg.url.as_deref().unwrap_or(default_url), &format!("{}_URL", cfg.env_prefix))?;
    if !loopback && !cfg.allow_remote {
        return Err(format!(
            "{}_URL bukan loopback. Teks transkrip akan dikirim lewat jaringan tanpa enkripsi; set {}_ALLOW_REMOTE=1 hanya bila Anda memahami dan menyetujuinya.",
            cfg.env_prefix, cfg.env_prefix
        ));
    }
    Ok((addr, loopback))
}

/// Pemetaan status HTTP ke galat provider yang sama untuk semua adapter.
/// `detail` HANYA boleh teks statis milik kita (mis. petunjuk health), tidak pernah
/// isi respons provider: server dapat menggemakan teks segmen/key, dan pemotongan
/// panjang di sini akan membuat pembersihan exact-match di engine tidak lagi cocok.
pub fn status_error(status: u16, detail: &str) -> ProviderError {
    let d: String = detail.chars().filter(|c| !c.is_control()).take(200).collect();
    match status {
        429 | 503 => ProviderError::Unavailable(if d.is_empty() { format!("server sibuk atau model masih dimuat ({status})") } else { d }),
        500..=599 => ProviderError::Unavailable(format!("server provider error ({status})")),
        _ => ProviderError::Rejected(if d.is_empty() { format!("permintaan ditolak ({status})") } else { d }),
    }
}

/// Klien ke satu `host:port`.
pub struct Http {
    pub addr: String,
    pub io_timeout: Duration,
}

impl Http {
    pub fn new(addr: String, io_timeout: Duration) -> Self {
        Self { addr, io_timeout }
    }

    pub async fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Vec<u8>), ProviderError> {
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        let work = async {
            let mut s = timeout(CONNECT_TIMEOUT, TcpStream::connect(&self.addr))
                .await
                .map_err(|_| ProviderError::Unavailable("timeout koneksi".into()))?
                .map_err(|_| ProviderError::Unavailable("server tidak dapat dihubungi".into()))?;
            let head = format!("{method} {path} HTTP/1.0\r\nHost: {}\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", self.addr, payload.len());
            s.write_all(head.as_bytes()).await.map_err(|e| ProviderError::Unavailable(e.to_string()))?;
            s.write_all(payload.as_bytes()).await.map_err(|e| ProviderError::Unavailable(e.to_string()))?;
            let mut buf = Vec::new();
            s.take(MAX_RESPONSE).read_to_end(&mut buf).await.map_err(|e| ProviderError::Unavailable(e.to_string()))?;
            Ok::<_, ProviderError>(buf)
        };
        let raw = timeout(self.io_timeout, work).await.map_err(|_| ProviderError::Timeout)??;
        parse_response(&raw)
    }
}

pub fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>), ProviderError> {
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| ProviderError::Invalid("respons HTTP tidak lengkap".into()))?;
    let head = String::from_utf8_lossy(&raw[..sep]).to_string();
    let status: u16 = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok()).ok_or_else(|| ProviderError::Invalid("status HTTP tidak valid".into()))?;
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Err(ProviderError::Invalid("server memakai chunked encoding (tidak didukung)".into()));
    }
    Ok((status, raw[sep + 4..].to_vec()))
}

/// Server palsu untuk test: menjawab satu permintaan per koneksi dengan `reply(request_text) -> (status, body)`
/// dan mengembalikan alamat `host:port`.
#[cfg(test)]
pub async fn fake_server(reply: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let reply = std::sync::Arc::new(reply);
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let reply = reply.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let mut n = 0;
                // baca sampai header lengkap dan body sepanjang Content-Length
                loop {
                    let r = s.read(&mut buf[n..]).await.unwrap_or(0);
                    if r == 0 { break; }
                    n += r;
                    let t = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(p) = t.find("\r\n\r\n") {
                        let cl = t.to_ascii_lowercase().lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                        if n >= p + 4 + cl { break; }
                    }
                }
                let (status, body) = reply(&String::from_utf8_lossy(&buf[..n]));
                let resp = format!("HTTP/1.0 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    addr
}
