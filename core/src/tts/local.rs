//! Adapter HTTP ke worker TTS milik operator (protokol didefinisikan proyek ini).
//!
//! Kontrak worker:
//! - `GET /health` -> 200 bila siap.
//! - `POST /synthesize` dengan JSON `{"text": "...", "language": "id", "voice": "nama"|null}`
//!   -> 200 dengan byte audio mentah dan `Content-Type` salah satu dari audio/wav, audio/mpeg,
//!   audio/ogg, audio/mp4. Kesalahan: status non-200, opsional JSON `{"error": "..."}`.
//! - Bila `GENVORA_TTS_API_KEY` diisi, key dikirim sebagai `Authorization: Bearer <key>`
//!   hanya ke worker itu dan tidak pernah dicatat/ditampilkan (pesan error dari worker dibersihkan).
//!
//! Keterbatasan yang disengaja, sama seperti adapter terjemahan: hanya `http://` (tanpa TLS),
//! server di loopback diizinkan, host lain HANYA bila `GENVORA_TTS_ALLOW_REMOTE=1` karena teks
//! terjemahan lalu dikirim lewat jaringan tanpa enkripsi. Engine TTS nyata (model, suara,
//! lisensinya) adalah pilihan dan tanggung jawab operator; proyek tidak membundelnya.
use super::{ProviderKind, SynthesizeRequest, SynthesizedAudio, TtsError, TtsProvider, TtsProviderInfo, MAX_AUDIO_BYTES};
use crate::{
    config::{Secret, TtsConfig, TtsProviderConfig},
    translation::{http::parse_base_url_var, BoxFuture},
};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

/// Batas respons mentah: audio maksimum + ruang header + 1 byte agar kelebihan terdeteksi, bukan terpotong diam-diam.
const MAX_RESPONSE: u64 = MAX_AUDIO_BYTES as u64 + 64 * 1024 + 1;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

pub struct LocalTts {
    info: TtsProviderInfo,
    addr: String,
    api_key: Option<Secret>,
    io_timeout: Duration,
}

/// Content-Type worker -> (ekstensi, media type kanonis). Jenis lain ditolak.
pub fn audio_kind(content_type: &str) -> Option<(&'static str, &'static str)> {
    let ct = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match ct.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => Some(("wav", "audio/wav")),
        "audio/mpeg" | "audio/mp3" => Some(("mp3", "audio/mpeg")),
        "audio/ogg" => Some(("ogg", "audio/ogg")),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Some(("m4a", "audio/mp4")),
        _ => None,
    }
}

impl LocalTts {
    pub fn new(cfg: &TtsConfig) -> Result<Self, String> {
        Self::from_provider(&super::single_config(cfg, "local"))
    }

    /// `local` dan `local2` adalah adapter yang sama persis; hanya id, URL, key,
    /// dan timeout-nya yang berbeda.
    pub fn from_provider(cfg: &TtsProviderConfig) -> Result<Self, String> {
        let url = cfg.url.as_deref().ok_or_else(|| format!("{}_URL wajib diisi untuk provider {}", cfg.env_prefix, cfg.id))?;
        let (addr, loopback) = parse_base_url_var(url, &format!("{}_URL", cfg.env_prefix))?;
        if !loopback && !cfg.allow_remote {
            return Err(format!(
                "{}_URL bukan loopback. Teks terjemahan akan dikirim lewat jaringan tanpa enkripsi; set {}_ALLOW_REMOTE=1 hanya bila Anda memahami dan menyetujuinya.",
                cfg.env_prefix, cfg.env_prefix
            ));
        }
        if let Some(k) = &cfg.api_key {
            if k.expose().chars().any(char::is_control) {
                return Err(format!("{}_API_KEY mengandung karakter kontrol", cfg.env_prefix));
            }
        }
        Ok(Self {
            info: TtsProviderInfo {
                id: cfg.id.clone(),
                name: if cfg.id == "local2" { "TTS lokal 2 (worker HTTP operator)".into() } else { "TTS lokal (worker HTTP operator)".into() },
                kind: if loopback { ProviderKind::Local } else { ProviderKind::Remote },
                // Worker operator yang tahu bahasa/suaranya; backend tidak mengarang daftar.
                languages: vec![],
                voices: vec![],
            },
            addr,
            api_key: cfg.api_key.clone(),
            io_timeout: Duration::from_secs(cfg.timeout_secs.clamp(1, 600)),
        })
    }

    /// Hapus API key dari pesan yang berasal dari worker sebelum ditampilkan/dicatat.
    fn scrub(&self, msg: &str) -> String {
        crate::providers::scrub(msg, self.api_key.as_ref(), &[])
    }

    async fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, String, Vec<u8>), TtsError> {
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        let auth = self.api_key.as_ref().map(|k| format!("Authorization: Bearer {}\r\n", k.expose())).unwrap_or_default();
        let work = async {
            let mut s = timeout(CONNECT_TIMEOUT, TcpStream::connect(&self.addr))
                .await
                .map_err(|_| TtsError::Unavailable("timeout koneksi".into()))?
                .map_err(|_| TtsError::Unavailable("worker TTS tidak dapat dihubungi".into()))?;
            // HTTP/1.0 + Connection: close -> server tidak memakai chunked encoding.
            let head = format!("{method} {path} HTTP/1.0\r\nHost: {}\r\nAccept: audio/wav, audio/mpeg, audio/ogg, audio/mp4\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth}Connection: close\r\n\r\n", self.addr, payload.len());
            s.write_all(head.as_bytes()).await.map_err(|e| TtsError::Unavailable(e.to_string()))?;
            s.write_all(payload.as_bytes()).await.map_err(|e| TtsError::Unavailable(e.to_string()))?;
            let mut buf = Vec::new();
            s.take(MAX_RESPONSE).read_to_end(&mut buf).await.map_err(|e| TtsError::Unavailable(e.to_string()))?;
            if buf.len() as u64 >= MAX_RESPONSE {
                return Err(TtsError::Invalid("respons worker melebihi batas ukuran".into()));
            }
            Ok::<_, TtsError>(buf)
        };
        let raw = timeout(self.io_timeout, work).await.map_err(|_| TtsError::Timeout)??;
        parse_response(&raw)
    }
}

/// Mengembalikan (status, header apa adanya, body). Chunked ditolak.
fn parse_response(raw: &[u8]) -> Result<(u16, String, Vec<u8>), TtsError> {
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| TtsError::Invalid("respons HTTP tidak lengkap".into()))?;
    let head = String::from_utf8_lossy(&raw[..sep]).to_string();
    let status: u16 = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok()).ok_or_else(|| TtsError::Invalid("status HTTP tidak valid".into()))?;
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Err(TtsError::Invalid("worker memakai chunked encoding (tidak didukung)".into()));
    }
    Ok((status, head, raw[sep + 4..].to_vec()))
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

impl TtsProvider for LocalTts {
    fn info(&self) -> &TtsProviderInfo {
        &self.info
    }

    fn synthesize<'a>(&'a self, req: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>> {
        Box::pin(async move {
            let body = json!({ "text": req.text, "language": req.language, "voice": req.voice });
            let (status, head, bytes) = self.request("POST", "/synthesize", Some(&body)).await?;
            match status {
                200 => {}
                429 => return Err(TtsError::Unavailable("batas permintaan worker tercapai".into())),
                500..=599 => return Err(TtsError::Unavailable(format!("worker TTS error ({status})"))),
                _ => {
                    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    let msg = v["error"].as_str().map(str::to_string).unwrap_or_else(|| String::from_utf8_lossy(&bytes).trim().to_string());
                    return Err(TtsError::Rejected(self.scrub(if msg.is_empty() { "permintaan ditolak" } else { &msg })));
                }
            }
            let ct = header_value(&head, "content-type").unwrap_or("");
            let (extension, media_type) = audio_kind(ct).ok_or_else(|| TtsError::Invalid(format!("Content-Type audio tidak didukung: {:?}", self.scrub(ct))))?;
            Ok(SynthesizedAudio { bytes, extension: extension.into(), media_type: media_type.into() })
        })
    }

    fn health(&self) -> BoxFuture<'_, Result<(), TtsError>> {
        Box::pin(async move {
            let (status, _, _) = self.request("GET", "/health", None).await?;
            if status == 200 {
                Ok(())
            } else {
                Err(TtsError::Unavailable(format!("worker menjawab {status}")))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types_map_to_extensions_and_others_are_rejected() {
        assert_eq!(audio_kind("audio/wav"), Some(("wav", "audio/wav")));
        assert_eq!(audio_kind("Audio/X-Wav; charset=binary"), Some(("wav", "audio/wav")));
        assert_eq!(audio_kind("audio/mpeg").unwrap().0, "mp3");
        assert_eq!(audio_kind("audio/ogg; codecs=opus").unwrap().0, "ogg");
        assert_eq!(audio_kind("audio/mp4").unwrap().0, "m4a");
        for bad in ["", "application/json", "text/html", "audio/flac", "video/mp4"] {
            assert!(audio_kind(bad).is_none(), "harus ditolak: {bad:?}");
        }
    }

    #[test]
    fn remote_workers_need_explicit_consent_and_key_never_in_scrubbed_text() {
        let mut cfg = TtsConfig { provider: Some("local".into()), url: Some("http://10.0.0.5:8770".into()), ..Default::default() };
        assert!(LocalTts::new(&cfg).is_err(), "non-loopback tanpa persetujuan ditolak");
        cfg.allow_remote = true;
        cfg.api_key = Some(Secret::new("S3CRET-TTS"));
        let p = LocalTts::new(&cfg).unwrap();
        assert_eq!(p.info().kind, ProviderKind::Remote);
        assert_eq!(p.scrub("bad key S3CRET-TTS!"), "bad key ***!");
        assert!(!p.scrub(&format!("{}S3CRET-TTS", "x".repeat(196))).contains("S3CR"), "key di batas potong tidak bocor sebagian");
        assert!(!format!("{cfg:?}").contains("S3CRET-TTS"), "Debug config tidak boleh membocorkan key");
        let local = TtsConfig { provider: Some("local".into()), url: Some("http://127.0.0.1:8770".into()), ..Default::default() };
        assert_eq!(LocalTts::new(&local).unwrap().info().kind, ProviderKind::Local);
        let https = TtsConfig { provider: Some("local".into()), url: Some("https://127.0.0.1:8770".into()), ..Default::default() };
        assert!(LocalTts::new(&https).err().unwrap().contains("GENVORA_TTS_URL"), "pesan error menyebut variabel yang benar");
    }

    #[test]
    fn rejects_chunked_and_malformed_responses() {
        let (s, head, body) = parse_response(b"HTTP/1.0 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: 3\r\n\r\nabc").unwrap();
        assert_eq!((s, header_value(&head, "content-type"), body.as_slice()), (200, Some("audio/wav"), b"abc".as_slice()));
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n").is_err());
        assert!(parse_response(b"garbage").is_err());
    }
}
