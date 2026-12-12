//! Adapter untuk server yang kompatibel dengan LibreTranslate (`POST /translate`).
//!
//! Dipilih agar tidak ada layanan berbayar yang dipakai diam-diam: instance LibreTranslate dapat
//! dijalankan sendiri secara lokal (gratis). Keterbatasan yang disengaja:
//! - Hanya `http://` (tanpa TLS). Server di loopback diizinkan; host lain HANYA bila
//!   `GENVORA_TRANSLATION_ALLOW_REMOTE=1`, karena teks transkrip lalu dikirim lewat jaringan tanpa enkripsi.
//! - API key (bila ada) hanya dikirim di body ke server itu dan tidak pernah dicatat/ditampilkan.
use super::{BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider};
use crate::config::{Secret, TranslationConfig};
use serde_json::{json, Value};
use std::{net::IpAddr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

const MAX_RESPONSE: u64 = 8 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

pub struct LibreTranslate {
    info: ProviderInfo,
    addr: String,
    api_key: Option<Secret>,
    io_timeout: Duration,
}

/// Memecah `http://host:port` (tanpa path/userinfo). Mengembalikan (host:port, apakah loopback).
pub fn parse_base_url(url: &str) -> Result<(String, bool), String> {
    let t = url.trim();
    if t.starts_with("https://") {
        return Err("GENVORA_TRANSLATION_URL: HTTPS belum didukung. Gunakan instance lokal (http://127.0.0.1:5000) atau reverse proxy lokal.".into());
    }
    let rest = t.strip_prefix("http://").ok_or("GENVORA_TRANSLATION_URL harus berbentuk http://127.0.0.1:5000")?;
    let hostport = rest.trim_end_matches('/');
    if hostport.is_empty() || hostport.contains('/') || hostport.contains('@') || hostport.contains('?') {
        return Err("GENVORA_TRANSLATION_URL tidak valid (tanpa path, user, atau query)".into());
    }
    let (host, port) = hostport.rsplit_once(':').ok_or("GENVORA_TRANSLATION_URL harus menyertakan port")?;
    port.parse::<u16>().map_err(|_| "Port GENVORA_TRANSLATION_URL tidak valid".to_string())?;
    let h = host.trim_start_matches('[').trim_end_matches(']');
    if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')) {
        return Err("Host GENVORA_TRANSLATION_URL tidak valid".into());
    }
    let loopback = h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
    Ok((hostport.to_string(), loopback))
}

impl LibreTranslate {
    pub fn new(cfg: &TranslationConfig) -> Result<Self, String> {
        let url = cfg.url.as_deref().ok_or("GENVORA_TRANSLATION_URL wajib diisi untuk provider libretranslate")?;
        let (addr, loopback) = parse_base_url(url)?;
        if !loopback && !cfg.allow_remote {
            return Err("GENVORA_TRANSLATION_URL bukan loopback. Teks transkrip akan dikirim lewat jaringan tanpa enkripsi; \
                        set GENVORA_TRANSLATION_ALLOW_REMOTE=1 hanya bila Anda memahami dan menyetujuinya."
                .into());
        }
        Ok(Self {
            info: ProviderInfo {
                id: "libretranslate".into(),
                name: "LibreTranslate (kompatibel)".into(),
                kind: if loopback { ProviderKind::Local } else { ProviderKind::Remote },
                supports_auto_detect: true,
                max_batch_items: 16,
                max_batch_chars: 6000,
                languages: vec![],
            },
            addr,
            api_key: cfg.api_key.clone(),
            io_timeout: Duration::from_secs(cfg.timeout_secs.clamp(1, 300)),
        })
    }

    /// Hapus API key dari pesan yang berasal dari server sebelum ditampilkan/dicatat.
    fn scrub(&self, msg: &str) -> String {
        let mut m: String = msg.chars().filter(|c| !c.is_control()).take(200).collect();
        if let Some(k) = &self.api_key {
            if !k.expose().is_empty() {
                m = m.replace(k.expose(), "***");
            }
        }
        m
    }

    async fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Vec<u8>), ProviderError> {
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        let work = async {
            let mut s = timeout(CONNECT_TIMEOUT, TcpStream::connect(&self.addr))
                .await
                .map_err(|_| ProviderError::Unavailable("timeout koneksi".into()))?
                .map_err(|_| ProviderError::Unavailable("server tidak dapat dihubungi".into()))?;
            // HTTP/1.0 + Connection: close -> server tidak memakai chunked encoding.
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

fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>), ProviderError> {
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| ProviderError::Invalid("respons HTTP tidak lengkap".into()))?;
    let head = String::from_utf8_lossy(&raw[..sep]).to_string();
    let status: u16 = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok()).ok_or_else(|| ProviderError::Invalid("status HTTP tidak valid".into()))?;
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Err(ProviderError::Invalid("server memakai chunked encoding (tidak didukung)".into()));
    }
    Ok((status, raw[sep + 4..].to_vec()))
}

impl TranslationProvider for LibreTranslate {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        Box::pin(async move {
            let mut body = json!({ "q": req.texts, "source": req.source, "target": req.target, "format": "text" });
            if let Some(k) = &self.api_key {
                body["api_key"] = json!(k.expose());
            }
            let (status, bytes) = self.request("POST", "/translate", Some(&body)).await?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|_| ProviderError::Invalid("respons bukan JSON".into()))?;
            match status {
                200 => {}
                429 => return Err(ProviderError::Unavailable("batas permintaan provider tercapai".into())),
                500..=599 => return Err(ProviderError::Unavailable(format!("server provider error ({status})"))),
                _ => return Err(ProviderError::Rejected(self.scrub(v["error"].as_str().unwrap_or("permintaan ditolak")))),
            }
            match &v["translatedText"] {
                Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| ProviderError::Invalid("elemen hasil bukan teks".into()))).collect(),
                Value::String(s) if req.texts.len() == 1 => Ok(vec![s.clone()]),
                _ => Err(ProviderError::Invalid("field translatedText tidak ada".into())),
            }
        })
    }

    fn health(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        Box::pin(async move {
            let (status, _) = self.request("GET", "/languages", None).await?;
            if status == 200 {
                Ok(())
            } else {
                Err(ProviderError::Unavailable(format!("server menjawab {status}")))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_rules() {
        assert_eq!(parse_base_url("http://127.0.0.1:5000").unwrap(), ("127.0.0.1:5000".into(), true));
        assert_eq!(parse_base_url("http://localhost:5000/").unwrap().1, true);
        assert_eq!(parse_base_url("http://[::1]:5000").unwrap().1, true);
        assert_eq!(parse_base_url("http://192.168.1.9:5000").unwrap().1, false);
        for bad in ["https://127.0.0.1:5000", "127.0.0.1:5000", "http://127.0.0.1", "http://127.0.0.1:5000/x", "http://u:p@127.0.0.1:1", "http://:80", "http://a b:80"] {
            assert!(parse_base_url(bad).is_err(), "harus ditolak: {bad}");
        }
    }

    #[test]
    fn remote_hosts_need_explicit_consent_and_key_never_in_scrubbed_text() {
        let mut cfg = TranslationConfig { provider: Some("libretranslate".into()), url: Some("http://10.0.0.5:5000".into()), ..Default::default() };
        assert!(LibreTranslate::new(&cfg).is_err(), "non-loopback tanpa persetujuan ditolak");
        cfg.allow_remote = true;
        cfg.api_key = Some(Secret::new("S3CRET-KEY"));
        let p = LibreTranslate::new(&cfg).unwrap();
        assert_eq!(p.info().kind, ProviderKind::Remote);
        assert_eq!(p.scrub("invalid key S3CRET-KEY!"), "invalid key ***!");
        assert!(!format!("{cfg:?}").contains("S3CRET-KEY"), "Debug config tidak boleh membocorkan key");
    }

    #[test]
    fn rejects_chunked_and_malformed_responses() {
        assert!(parse_response(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\n{}").is_ok());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n").is_err());
        assert!(parse_response(b"garbage").is_err());
        assert!(parse_response(b"HTTP/1.0 abc\r\n\r\n").is_err());
    }
}
