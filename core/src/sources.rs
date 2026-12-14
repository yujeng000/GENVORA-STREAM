//! Adapter sumber online lewat yt-dlp (opsional, mati secara default).
//!
//! Hanya mengambil metadata dan memilih satu URL yang bisa diputar langsung oleh browser
//! (progressive MP4/WebM dengan audio+video, atau HLS). Tidak mengunduh dan tidak melewati
//! DRM, login, atau pembatasan akses. Peringatan: yt-dlp melakukan request sendiri dan mengikuti
//! redirect, jadi hanya URL awal yang divalidasi anti-SSRF; karena itu fitur ini opt-in.
use crate::url_guard::{self, SourceKind};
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
    /// Header yang diminta sumber (tanpa cookie/otorisasi); dipakai relay agar CDN mau melayani.
    pub referer: Option<String>,
    pub user_agent: Option<String>,
}

fn header_of(f: &Value, name: &str) -> Option<String> {
    f["http_headers"].as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|(_, v)| v.as_str()).map(str::to_string)
}

pub fn pick_format(info: &Value) -> Result<Resolved, String> {
    let title = info["title"].as_str().map(str::to_string);
    let duration_secs = info["duration"].as_f64();
    // Info codec sering kosong (null) pada situs generik; hanya "none" yang pasti berarti tidak ada trek itu.
    let has = |f: &Value, k: &str| f[k].as_str() != Some("none");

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
        return Ok(Resolved { title, duration_secs, stream_url: f["url"].as_str().unwrap().to_string(), kind: SourceKind::Direct, note, referer: header_of(f, "referer"), user_agent: header_of(f, "user-agent") });
    }
    // 2) HLS
    if let Some(formats) = info["formats"].as_array() {
        for f in formats.iter().rev() {
            if f["protocol"].as_str().map(|p| p.starts_with("m3u8")).unwrap_or(false) && has(f, "vcodec") && has(f, "acodec") && f["url"].is_string() {
                let note = needs_headers(f).then(|| "Sumber meminta header khusus; pemutaran di browser mungkin gagal.".to_string());
                return Ok(Resolved { title, duration_secs, stream_url: f["url"].as_str().unwrap().to_string(), kind: SourceKind::Hls, note, referer: header_of(f, "referer"), user_agent: header_of(f, "user-agent") });
            }
        }
    }
    // 3) satu URL langsung di level atas
    if let Some(u) = info["url"].as_str() {
        if u.starts_with("http") && matches!(info["ext"].as_str(), Some("mp4") | Some("webm")) {
            return Ok(Resolved { title, duration_secs, stream_url: u.to_string(), kind: SourceKind::Direct, note: None, referer: header_of(info, "referer"), user_agent: header_of(info, "user-agent") });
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
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("yt-dlp tidak dapat dijalankan: {e}"))?;
    let mut out = child.stdout.take().expect("stdout piped");
    let mut errp = child.stderr.take().expect("stderr piped");
    // stderr dibaca bersamaan agar pipa tidak penuh dan penyebab kegagalan tidak hilang
    let err_task = tokio::spawn(async move {
        let mut b = Vec::new();
        let _ = (&mut errp).take(16 * 1024).read_to_end(&mut b).await;
        String::from_utf8_lossy(&b).to_string()
    });
    let work = async {
        let mut buf = Vec::new();
        (&mut out).take(MAX_JSON_BYTES + 1).read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
        let status = child.wait().await.map_err(|e| e.to_string())?;
        Ok::<_, String>((buf, status))
    };
    let (buf, status) = tokio::time::timeout(Duration::from_secs(45), work).await.map_err(|_| "yt-dlp terlalu lama (timeout)".to_string())??;
    let stderr_text = err_task.await.unwrap_or_default();
    if buf.len() as u64 > MAX_JSON_BYTES {
        return Err("Respons yt-dlp terlalu besar".into());
    }
    if !status.success() {
        // Detail mentah yt-dlp tidak dikirim ke klien (disengaja, ada tesnya), tetapi dicatat di log server
        // agar penyebab kegagalan tetap bisa ditelusuri.
        tracing::warn!("yt-dlp gagal: {}", crate::importer::error_hint(&stderr_text));
        return Err("Sumber ini tidak dapat diekstrak (tidak didukung, privat, atau memerlukan login). Lihat log server untuk detail.".into());
    }
    serde_json::from_slice(&buf).map_err(|_| "Output yt-dlp tidak valid".to_string())
}

/// URL stream dari yt-dlp adalah data luar: divalidasi ulang seperti URL pengguna
/// (skema, kredensial, alamat privat/terbungkus) sebelum diberikan ke browser/relay,
/// karena URL awal yang publik dapat menunjuk ke stream internal. Fragmen dibuang.
/// Sisa risiko yang tidak berubah: request yt-dlp sendiri (redirect di dalamnya).
pub async fn revalidate_stream_url(mut r: Resolved, allow_private: bool) -> Result<Resolved, String> {
    let raw = r.stream_url.split('#').next().unwrap_or_default().to_string();
    r.stream_url = url_guard::check_resolved(&raw, allow_private).await.map_err(|e| e.message().to_string())?.normalized;
    Ok(r)
}

pub async fn resolve_ytdlp_checked(bin: &str, url: &str, allow_private: bool) -> Result<Resolved, String> {
    revalidate_stream_url(pick_format(&fetch_info(bin, url).await?)?, allow_private).await
}

/// Jalur lama tanpa konfigurasi: ketat (privat ditolak). Pemanggil yang punya
/// konfigurasi sebaiknya memakai [`resolve_ytdlp_checked`] agar flag dev dihormati.
pub async fn resolve_ytdlp(bin: &str, url: &str) -> Result<Resolved, String> {
    resolve_ytdlp_checked(bin, url, false).await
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

    #[test]
    fn accepts_formats_without_codec_info() {
        let mp4 = json!({"formats":[{"protocol":"https","ext":"mp4","url":"https://x/a.mp4"}]});
        assert_eq!(pick_format(&mp4).unwrap().kind, SourceKind::Direct);
        let hls = json!({"formats":[{"protocol":"m3u8_native","ext":"mp4","vcodec":null,"acodec":null,"url":"https://x/a.m3u8"}]});
        assert_eq!(pick_format(&hls).unwrap().kind, SourceKind::Hls);
    }

    #[test]
    fn rejects_video_only_or_audio_only_hls() {
        let v = json!({"formats":[
            {"protocol":"m3u8_native","vcodec":"avc1","acodec":"none","url":"https://x/v.m3u8"},
            {"protocol":"m3u8_native","vcodec":"none","acodec":"mp4a","url":"https://x/a.m3u8"}]});
        assert!(pick_format(&v).is_err());
    }

    #[test]
    fn exposes_referer_and_user_agent_but_not_cookies() {
        let v = json!({"formats":[{"protocol":"m3u8_native","vcodec":"avc1","acodec":"mp4a","url":"https://x/a.m3u8",
            "http_headers":{"Referer":"https://site.example/watch","User-Agent":"UA/1","Cookie":"a=b"}}]});
        let r = pick_format(&v).unwrap();
        assert_eq!(r.referer.as_deref(), Some("https://site.example/watch"));
        assert_eq!(r.user_agent.as_deref(), Some("UA/1"));
        assert!(!serde_json::to_string(&r).unwrap().contains("a=b"));
    }

    #[tokio::test]
    async fn resolved_stream_url_is_revalidated() {
        let r = |u: &str| Resolved { title: None, duration_secs: None, stream_url: u.into(), kind: SourceKind::Direct, note: None, referer: None, user_agent: None };
        for bad in ["http://127.0.0.1:8080/v.mp4", "http://169.254.169.254/latest", "http://[64:ff9b::7f00:1]/v.mp4", "file:///etc/passwd", "https://user:pass@93.184.216.34/v.mp4"] {
            assert!(revalidate_stream_url(r(bad), false).await.is_err(), "harus ditolak: {bad}");
        }
        let ok = revalidate_stream_url(r("https://93.184.216.34/v.mp4?sig=abc#frag"), false).await.unwrap();
        assert_eq!(ok.stream_url, "https://93.184.216.34/v.mp4?sig=abc", "query bertanda tangan utuh, fragmen dibuang");
        assert!(revalidate_stream_url(r("http://127.0.0.1:8080/v.mp4"), true).await.is_ok(), "flag dev eksplisit dihormati");
    }
}
