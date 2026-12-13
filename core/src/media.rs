//! Pemeriksaan media dengan FFprobe + aturan kompatibilitas browser.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct VideoStream {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    #[serde(default)]
    pub pix_fmt: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AudioStream {
    pub codec: String,
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
    pub language: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MediaInfo {
    pub container: String,
    pub duration_secs: Option<f64>,
    pub bit_rate: Option<u64>,
    pub video: VideoStream,
    pub audio: Vec<AudioStream>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Container {
    Mp4Family,
    Matroska,
    Other,
}

pub fn classify(format_name: &str) -> Container {
    let parts: Vec<&str> = format_name.split(',').collect();
    if parts.contains(&"mp4") || parts.contains(&"mov") {
        Container::Mp4Family
    } else if parts.contains(&"matroska") || parts.contains(&"webm") {
        Container::Matroska
    } else {
        Container::Other
    }
}

/// Ekstensi internal ditentukan dari isi file (hasil probe); nama dari pengguna
/// hanya dipakai untuk membedakan varian dalam satu keluarga container.
pub fn pick_extension(container: Container, user_ext: &str) -> Option<&'static str> {
    match container {
        Container::Mp4Family => Some(match user_ext {
            "mov" => "mov",
            "m4v" => "m4v",
            _ => "mp4",
        }),
        Container::Matroska => Some(if user_ext == "webm" { "webm" } else { "mkv" }),
        Container::Other => None,
    }
}

/// Konservatif: hanya kombinasi yang aman diputar di browser utama.
pub fn browser_playable(ext: &str, info: &MediaInfo) -> (bool, Option<String>) {
    let video_ok = match ext {
        "webm" => matches!(info.video.codec.as_str(), "vp8" | "vp9" | "av1"),
        "mp4" | "m4v" | "mov" => matches!(info.video.codec.as_str(), "h264" | "av1" | "vp9"),
        _ => false,
    };
    let audio_ok = info.audio.iter().all(|a| matches!(a.codec.as_str(), "aac" | "mp3" | "opus" | "vorbis" | "flac"));
    if ext == "mkv" {
        return (false, Some("Container MKV sering tidak bisa diputar di browser. Remux ke MP4 dijadwalkan di v0.2.".into()));
    }
    if !video_ok {
        return (false, Some(format!("Codec video {} mungkin tidak didukung browser. Transcode dijadwalkan di v0.2.", info.video.codec)));
    }
    if !audio_ok {
        return (false, Some("Codec audio mungkin tidak didukung browser. Transcode dijadwalkan di v0.2.".into()));
    }
    (true, None)
}

fn parse_rate(s: &str) -> Option<f64> {
    let (n, d) = s.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (d > 0.0 && n > 0.0).then(|| (n / d * 100.0).round() / 100.0)
}

pub fn parse_probe(v: &Value) -> Result<MediaInfo, String> {
    let streams = v["streams"].as_array().ok_or("Output ffprobe tidak memiliki streams")?;
    let video = streams
        .iter()
        // abaikan cover art (disposition attached_pic)
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 0)
        .ok_or("File tidak memiliki track video")?;
    let audio = streams
        .iter()
        .filter(|s| s["codec_type"] == "audio")
        .map(|s| AudioStream {
            codec: s["codec_name"].as_str().unwrap_or("unknown").to_string(),
            channels: s["channels"].as_u64().map(|c| c as u32),
            sample_rate: s["sample_rate"].as_str().and_then(|r| r.parse().ok()),
            language: s["tags"]["language"].as_str().map(str::to_string),
        })
        .collect();
    let fmt = &v["format"];
    Ok(MediaInfo {
        container: fmt["format_name"].as_str().unwrap_or("unknown").to_string(),
        duration_secs: fmt["duration"].as_str().and_then(|d| d.parse().ok()),
        bit_rate: fmt["bit_rate"].as_str().and_then(|b| b.parse().ok()),
        video: VideoStream {
            codec: video["codec_name"].as_str().unwrap_or("unknown").to_string(),
            width: video["width"].as_u64().unwrap_or(0) as u32,
            height: video["height"].as_u64().unwrap_or(0) as u32,
            fps: video["avg_frame_rate"].as_str().and_then(parse_rate),
            pix_fmt: video["pix_fmt"].as_str().map(str::to_string),
        },
        audio,
    })
}

pub async fn ffprobe_available() -> bool {
    tool_available("ffprobe").await
}

pub async fn tool_available(name: &str) -> bool {
    binary_runs(name, "-version").await
}

/// Apakah `name <arg>` berjalan dan berhasil (yt-dlp memakai --version, ffmpeg memakai -version).
pub async fn binary_runs(name: &str, arg: &str) -> bool {
    Command::new(name)
        .arg(arg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

pub async fn probe(path: &Path) -> Result<MediaInfo, String> {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error", "-protocol_whitelist", "file", "-print_format", "json", "-show_format", "-show_streams", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| "ffprobe terlalu lama (timeout)".to_string())?
        .map_err(|e| format!("ffprobe tidak dapat dijalankan: {e}"))?;
    if !out.status.success() {
        return Err("File bukan media yang dapat dibaca".into());
    }
    let json: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Output ffprobe tidak valid".to_string())?;
    parse_probe(&json)
}

/// Durasi berkas audio (detik) untuk segmen TTS dan trek dubbing. Berbeda dengan [`probe`],
/// berkas audio-saja diterima; yang wajib ada adalah track audio dan durasi positif.
pub async fn probe_duration(path: &Path) -> Result<f64, String> {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error", "-protocol_whitelist", "file", "-print_format", "json", "-show_format", "-show_streams", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| "ffprobe terlalu lama (timeout)".to_string())?
        .map_err(|e| format!("ffprobe tidak dapat dijalankan: {e}"))?;
    if !out.status.success() {
        return Err("Audio tidak dapat dibaca ffprobe".into());
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Output ffprobe tidak valid".to_string())?;
    parse_audio_duration(&v)
}

pub fn parse_audio_duration(v: &Value) -> Result<f64, String> {
    let streams = v["streams"].as_array().ok_or("Output ffprobe tidak memiliki streams")?;
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").ok_or("Berkas tidak memiliki track audio")?;
    let secs = |x: &Value| x.as_str().and_then(|d| d.parse::<f64>().ok());
    match secs(&v["format"]["duration"]).or_else(|| secs(&audio["duration"])) {
        Some(d) if d.is_finite() && d > 0.0 => Ok(d),
        _ => Err("Durasi audio tidak diketahui".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(codec: &str, acodec: &str) -> MediaInfo {
        MediaInfo {
            container: "mov,mp4".into(),
            duration_secs: Some(1.0),
            bit_rate: None,
            video: VideoStream { codec: codec.into(), width: 1280, height: 720, fps: Some(30.0), pix_fmt: None },
            audio: vec![AudioStream { codec: acodec.into(), channels: Some(2), sample_rate: Some(48000), language: None }],
        }
    }

    #[test]
    fn classify_containers() {
        assert_eq!(classify("mov,mp4,m4a,3gp,3g2,mj2"), Container::Mp4Family);
        assert_eq!(classify("matroska,webm"), Container::Matroska);
        assert_eq!(classify("avi"), Container::Other);
        assert_eq!(pick_extension(Container::Matroska, "webm"), Some("webm"));
        assert_eq!(pick_extension(Container::Matroska, "exe"), Some("mkv"));
        assert_eq!(pick_extension(Container::Mp4Family, "../../x"), Some("mp4"));
        assert_eq!(pick_extension(Container::Other, "mp4"), None);
    }

    #[test]
    fn playable_rules() {
        assert!(browser_playable("mp4", &info("h264", "aac")).0);
        assert!(!browser_playable("mp4", &info("hevc", "aac")).0);
        assert!(!browser_playable("mp4", &info("h264", "ac3")).0);
        assert!(!browser_playable("mkv", &info("h264", "aac")).0);
    }

    #[test]
    fn parses_probe_json_and_skips_cover_art() {
        let v = json!({
            "streams": [
                {"codec_type":"video","codec_name":"mjpeg","disposition":{"attached_pic":1}},
                {"codec_type":"video","codec_name":"h264","width":640,"height":360,"avg_frame_rate":"30000/1001","disposition":{"attached_pic":0}},
                {"codec_type":"audio","codec_name":"aac","channels":2,"sample_rate":"44100","tags":{"language":"eng"}}
            ],
            "format": {"format_name":"mov,mp4","duration":"12.5","bit_rate":"800000"}
        });
        let i = parse_probe(&v).unwrap();
        assert_eq!(i.video.codec, "h264");
        assert_eq!(i.video.fps, Some(29.97));
        assert_eq!(i.audio[0].language.as_deref(), Some("eng"));
        assert_eq!(i.duration_secs, Some(12.5));
    }

    #[test]
    fn audio_duration_accepts_audio_only_and_rejects_the_rest() {
        let v = json!({"streams":[{"codec_type":"audio","codec_name":"pcm_s16le"}],"format":{"duration":"2.500000"}});
        assert_eq!(parse_audio_duration(&v).unwrap(), 2.5);
        let v = json!({"streams":[{"codec_type":"audio","duration":"1.25"}],"format":{}});
        assert_eq!(parse_audio_duration(&v).unwrap(), 1.25, "durasi stream bila format tidak punya");
        for bad in [
            json!({"streams":[{"codec_type":"video"}],"format":{"duration":"2.0"}}),
            json!({"streams":[{"codec_type":"audio"}],"format":{"duration":"0"}}),
            json!({"streams":[{"codec_type":"audio"}],"format":{}}),
            json!({"format":{"duration":"2.0"}}),
        ] {
            assert!(parse_audio_duration(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_audio_only() {
        let v = json!({"streams":[{"codec_type":"audio","codec_name":"mp3"}],"format":{}});
        assert!(parse_probe(&v).is_err());
    }
}
