//! Adapter sumber online lewat yt-dlp (opsional, mati secara default).
//!
//! Hanya mengambil metadata dan memilih satu URL yang bisa diputar langsung oleh browser
//! (progressive MP4/WebM dengan audio+video, atau HLS). Tidak mengunduh dan tidak melewati
//! DRM, login, atau pembatasan akses. Peringatan: yt-dlp melakukan request sendiri dan mengikuti
//! redirect, jadi hanya URL awal yang divalidasi anti-SSRF; karena itu fitur ini opt-in.
use crate::url_guard::SourceKind;
use serde::Serialize;
use serde_json::Value;
use std::{process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command};

const MAX_JSON_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Debug, PartialEq)]
pub struct Resolved {
    pub title: Option<String>,
    pub duration_secs: Option<f64>,
    pub stream_url: String,
    pub kind: SourceKind,
    pub note: Option<String>,
}

pub fn pick_format(info: &Value) -> Result<Resolved, String> {
    let title = info["title"].as_str().map(str::to_string);
    let duration_secs = info["duration"].as_f64();
    let has = |f: &Value, k: &str| f[k].as_str().map(|s| s != "none").unwrap_or(false);

    // 1) progressive dengan audio+video, MP4/WebM, tertinggi <= 1080p
    let mut best: Option<(&Value, u64)> = None;
    if let Some(formats) = info["formats"].as_array() {
        for f in formats {
            let proto = f["protocol"].as_str().unwrap_or("");
            let ext = f["ext"].as_str().unwrap_or("");
            if matches!(proto, "https" | "http") && matches!(ext, "mp4" | "webm") && has(f, "vcodec") && has(f, "acodec") && f["url"].is_string() {
                let h = f["height"].as_u64().unwrap_or(0);
                if h <= 1080 && best.map(|(_, bh)| h >= bh).unwrap_or(true) {
                    best = Some((f, h));
                }
            }
        }
    }
    let needs_headers = |f: &Value| f["http_headers"].as_object().map(|h| h.keys().any(|k| k.eq_ignore_ascii_case("cookie") || k.eq_ignore_ascii_case("authorization"))).unwrap_or(false);
    if let Some((f, _)) = best {
        let note = needs_headers(f).then(|| "Sumber meminta header khusus; pemutaran di browser mungkin gagal.".to_string());
        return Ok(Resolved { title, duration_secs, stream_url: f["url"].as_str().unwrap().to_string(), kind: SourceKind::Direct, note });
    }
    // 2) HLS
    if let Some(formats) = info["formats"].as_array() {
        for f in formats.iter().rev() {
            if f["protocol"].as_str().map(|p| p.starts_with("m3u8")).unwrap_or(false) && has(f, "vcodec") && f["url"].is_string() {
                let note = needs_headers(f).then(|| "Sumber meminta header khusus; pemutaran di browser mungkin gagal.".to_string());
                return Ok(Resolved { title, duration_secs, stream_url: f["url"].as_str().unwrap().to_string(), kind: SourceKind::Hls, note });
            }
        }
    }
    // 3) satu URL langsung di level atas
    if let Some(u) = info["url"].as_str() {
        if u.starts_with("http") && matches!(info["ext"].as_str(), Some("mp4") | Some("webm")) {
            return Ok(Resolved { title, duration_secs, stream_url: u.to_string(), kind: SourceKind::Direct, note: None });
        }
    }
    Err("Tidak ada format yang dapat diputar langsung di browser (mis. video dan audio terpisah, atau perlu login/DRM).".into())
}

/// Menjalankan `yt-dlp -J` (hanya metadata, tanpa unduhan). Output dibatasi 8 MB dan 45 detik.
pub async fn fetch_info(bin: &str, url: &str) -> Result<Value, String> {
    let mut cmd = Command::new(bin);
    cmd.args(["--ignore-config", "--no-playlist", "--no-warnings", "--skip-download", "--socket-timeout", "10", "-J", "--", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("yt-dlp tidak dapat dijalankan: {e}"))?;
    let mut out = child.stdout.take().expect("stdout piped");
    let work = async {
        let mut buf = Vec::new();
        (&mut out).take(MAX_JSON_BYTES + 1).read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
        let status = child.wait().await.map_err(|e| e.to_string())?;
        Ok::<_, String>((buf, status))
    };
    let (buf, status) = tokio::time::timeout(Duration::from_secs(45), work).await.map_err(|_| "yt-dlp terlalu lama (timeout)".to_string())??;
    if buf.len() as u64 > MAX_JSON_BYTES {
        return Err("Respons yt-dlp terlalu besar".into());
    }
    if !status.success() {
        return Err("Sumber ini tidak dapat diekstrak (tidak didukung, privat, atau memerlukan login).".into());
    }
    serde_json::from_slice(&buf).map_err(|_| "Output yt-dlp tidak valid".to_string())
}

pub async fn resolve_ytdlp(bin: &str, url: &str) -> Result<Resolved, String> {
    pick_format(&fetch_info(bin, url).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prefers_progressive_mp4_up_to_1080p() {
        let v = json!({"title":"T","duration":12.0,"formats":[
            {"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"none","height":1080,"url":"https://x/video-only.mp4"},
            {"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"mp4a","height":720,"url":"https://x/720.mp4"},
            {"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"mp4a","height":2160,"url":"https://x/4k.mp4"},
            {"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"mp4a","height":1080,"url":"https://x/1080.mp4"}
        ]});
        let r = pick_format(&v).unwrap();
        assert_eq!(r.stream_url, "https://x/1080.mp4");
        assert_eq!(r.kind, SourceKind::Direct);
        assert_eq!(r.title.as_deref(), Some("T"));
    }

    #[test]
    fn falls_back_to_hls_and_flags_special_headers() {
        let v = json!({"formats":[{"protocol":"m3u8_native","vcodec":"avc1","acodec":"mp4a","url":"https://x/a.m3u8","http_headers":{"Cookie":"a=b"}}]});
        let r = pick_format(&v).unwrap();
        assert_eq!(r.kind, SourceKind::Hls);
        assert!(r.note.is_some());
    }

    #[test]
    fn errors_when_only_split_streams() {
        let v = json!({"formats":[
            {"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"none","url":"https://x/v.mp4"},
            {"protocol":"https","ext":"m4a","vcodec":"none","acodec":"mp4a","url":"https://x/a.m4a"}]});
        assert!(pick_format(&v).is_err());
    }
}
