//! Klien HTTP minimal ke mesin AI lokal (worker Python, lihat engines/whisper).
//!
//! Sengaja ditulis tanpa dependensi HTTP: hanya localhost, satu permintaan per koneksi,
//! respons berupa NDJSON yang dibaca baris demi baris (progres lalu hasil).
//! Menutup koneksi = membatalkan pekerjaan di mesin.
use crate::transcript::RawSegment;
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Take},
    net::TcpStream,
    sync::mpsc::UnboundedSender,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const HEALTH_TIMEOUT: Duration = Duration::from_millis(1500);
/// Batas diam antar baris. Whisper di CPU bisa lama per segmen, tapi tidak selama ini.
const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_RESPONSE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct EngineClient {
    addr: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct EngineHealth {
    pub status: String,
    pub engine: String,
    pub model: String,
    pub loaded: bool,
    pub audio_root: String,
}

#[derive(Deserialize, Debug)]
pub struct EngineResult {
    pub language: String,
    pub language_probability: Option<f64>,
    pub duration: Option<f64>,
    pub engine: String,
    pub model: String,
    pub segments: Vec<RawSegment>,
}

#[derive(Debug)]
pub enum EngineError {
    Cancelled,
    Failed(String),
}

type Reader = BufReader<Take<TcpStream>>;

impl EngineClient {
    /// Hanya `http://<loopback>:<port>`. Mesin tidak boleh berada di jaringan.
    pub fn from_url(url: &str) -> Result<Self, String> {
        let rest = url.trim().strip_prefix("http://").ok_or("GENVORA_ENGINE_URL harus berbentuk http://127.0.0.1:8765")?;
        let hostport = rest.trim_end_matches('/');
        if hostport.is_empty() || hostport.contains('/') || hostport.contains('@') {
            return Err("GENVORA_ENGINE_URL tidak valid".into());
        }
        let (host, port) = hostport.rsplit_once(':').ok_or("GENVORA_ENGINE_URL harus menyertakan port")?;
        port.parse::<u16>().map_err(|_| "Port GENVORA_ENGINE_URL tidak valid".to_string())?;
        let host_clean = host.trim_start_matches('[').trim_end_matches(']');
        let loopback = host_clean.eq_ignore_ascii_case("localhost") || host_clean.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
        if !loopback {
            return Err("GENVORA_ENGINE_URL harus mengarah ke localhost/loopback (mesin AI tidak boleh terbuka di jaringan)".into());
        }
        Ok(Self { addr: hostport.to_string() })
    }

    async fn send(&self, method: &str, path: &str, body: &[u8]) -> Result<(u16, Reader), String> {
        let mut stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(&self.addr))
            .await
            .map_err(|_| "Mesin tidak merespons (timeout koneksi)".to_string())?
            .map_err(|_| "Mesin tidak berjalan".to_string())?;
        let head = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", self.addr, body.len());
        stream.write_all(head.as_bytes()).await.map_err(|e| e.to_string())?;
        stream.write_all(body).await.map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream.take(MAX_RESPONSE));
        let mut line = String::new();
        reader.read_line(&mut line).await.map_err(|e| e.to_string())?;
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or("Respons mesin tidak valid")?;
        for _ in 0..64 {
            line.clear();
            let n = reader.read_line(&mut line).await.map_err(|e| e.to_string())?;
            if n == 0 || line == "\r\n" || line == "\n" {
                return Ok((status, reader));
            }
            if line.to_ascii_lowercase().starts_with("transfer-encoding") && line.to_ascii_lowercase().contains("chunked") {
                return Err("Mesin memakai chunked encoding yang tidak didukung".into());
            }
        }
        Err("Header respons mesin terlalu banyak".into())
    }

    pub async fn health(&self) -> Option<EngineHealth> {
        let work = async {
            let (status, mut r) = self.send("GET", "/health", b"").await.ok()?;
            if status != 200 {
                return None;
            }
            let mut body = String::new();
            r.read_to_string(&mut body).await.ok()?;
            serde_json::from_str(&body).ok()
        };
        timeout(HEALTH_TIMEOUT, work).await.ok().flatten()
    }

    /// Mengirim progres (0..1) lewat `progress`. Dibatalkan lewat `cancel` (koneksi ditutup).
    pub async fn transcribe(
        &self,
        audio_path: &str,
        language: Option<&str>,
        cancel: &CancellationToken,
        progress: UnboundedSender<f64>,
    ) -> Result<EngineResult, EngineError> {
        let body = serde_json::json!({ "audio_path": audio_path, "language": language }).to_string();
        let (status, mut reader) = tokio::select! {
            _ = cancel.cancelled() => return Err(EngineError::Cancelled),
            r = self.send("POST", "/transcribe", body.as_bytes()) => r.map_err(EngineError::Failed)?,
        };
        if status != 200 {
            let mut text = String::new();
            let _ = reader.read_to_string(&mut text).await;
            let msg = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["error"].as_str().map(str::to_string));
            return Err(EngineError::Failed(msg.unwrap_or_else(|| format!("Mesin menolak permintaan ({status})"))));
        }
        let mut line = String::new();
        loop {
            line.clear();
            let n = tokio::select! {
                _ = cancel.cancelled() => return Err(EngineError::Cancelled),
                r = timeout(IDLE_TIMEOUT, reader.read_line(&mut line)) => match r {
                    Err(_) => return Err(EngineError::Failed("Mesin tidak merespons (timeout)".into())),
                    Ok(Err(e)) => return Err(EngineError::Failed(format!("Koneksi ke mesin terputus: {e}"))),
                    Ok(Ok(n)) => n,
                },
            };
            if n == 0 {
                return Err(EngineError::Failed("Mesin berhenti sebelum selesai".into()));
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
            match v["type"].as_str() {
                Some("progress") => {
                    if let Some(p) = v["value"].as_f64() {
                        let _ = progress.send(p.clamp(0.0, 1.0));
                    }
                }
                Some("result") => {
                    return serde_json::from_value::<EngineResult>(v["data"].clone()).map_err(|e| EngineError::Failed(format!("Hasil mesin tidak valid: {e}")));
                }
                Some("error") => return Err(EngineError::Failed(v["message"].as_str().unwrap_or("Mesin melaporkan kesalahan").to_string())),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_engines_are_accepted() {
        assert!(EngineClient::from_url("http://127.0.0.1:8765").is_ok());
        assert!(EngineClient::from_url("http://localhost:8765/").is_ok());
        assert!(EngineClient::from_url("http://[::1]:8765").is_ok());
        for bad in ["http://192.168.1.5:8765", "http://example.com:8765", "https://127.0.0.1:8765", "127.0.0.1:8765", "http://127.0.0.1", "http://127.0.0.1:8765/x", "http://u@127.0.0.1:1"] {
            assert!(EngineClient::from_url(bad).is_err(), "harus ditolak: {bad}");
        }
    }

    #[tokio::test]
    async fn health_is_none_when_engine_is_down() {
        let c = EngineClient::from_url("http://127.0.0.1:1").unwrap();
        assert!(c.health().await.is_none());
    }
}
