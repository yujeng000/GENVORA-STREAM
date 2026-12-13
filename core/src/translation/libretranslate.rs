//! Adapter untuk server yang kompatibel dengan LibreTranslate (`POST /translate`).
//!
//! Dipilih agar tidak ada layanan berbayar yang dipakai diam-diam: instance LibreTranslate dapat
//! dijalankan sendiri secara lokal (gratis). Keterbatasan yang disengaja:
//! - Hanya `http://` (tanpa TLS). Server di loopback diizinkan; host lain HANYA bila
//!   `GENVORA_TRANSLATION_ALLOW_REMOTE=1`, karena teks transkrip lalu dikirim lewat jaringan tanpa enkripsi.
//! - API key (bila ada) hanya dikirim di body ke server itu dan tidak pernah dicatat/ditampilkan.
use super::http::Http;
#[cfg(test)]
use super::http::{parse_base_url, parse_response};
#[cfg(not(test))]
use super::http::parse_base_url;
use super::{BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider};
use crate::config::{Secret, TranslationConfig};
use serde_json::{json, Value};
use std::time::Duration;

pub struct LibreTranslate {
    info: ProviderInfo,
    http: Http,
    api_key: Option<Secret>,
}

impl LibreTranslate {
    pub fn new(cfg: &TranslationConfig) -> Result<Self, String> {
        Self::with_identity(cfg, "libretranslate", "LibreTranslate (kompatibel)", true, "http://127.0.0.1:5000")
    }

    /// Server dengan protokol yang sama (`POST /translate`, `GET /languages`), mis. worker NLLB milik proyek ini.
    pub fn with_identity(cfg: &TranslationConfig, id: &str, name: &str, auto_detect: bool, default_url: &str) -> Result<Self, String> {
        let url = cfg.url.as_deref().unwrap_or(default_url);
        let (addr, loopback) = parse_base_url(url)?;
        if !loopback && !cfg.allow_remote {
            return Err("GENVORA_TRANSLATION_URL bukan loopback. Teks transkrip akan dikirim lewat jaringan tanpa enkripsi; \
                        set GENVORA_TRANSLATION_ALLOW_REMOTE=1 hanya bila Anda memahami dan menyetujuinya."
                .into());
        }
        Ok(Self {
            info: ProviderInfo {
                id: id.into(),
                name: name.into(),
                kind: if loopback { ProviderKind::Local } else { ProviderKind::Remote },
                supports_auto_detect: auto_detect,
                max_batch_items: 16,
                max_batch_chars: 6000,
                languages: vec![],
            },
            http: Http::new(addr, Duration::from_secs(cfg.timeout_secs.clamp(1, 300))),
            api_key: cfg.api_key.clone(),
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
            let (status, bytes) = self.http.request("POST", "/translate", Some(&body)).await?;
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
            let (status, _) = self.http.request("GET", "/languages", None).await?;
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
