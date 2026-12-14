//! Menyiapkan salinan yang bisa diputar browser (remux bila bisa, transcode bila perlu).
//! File asli TIDAK diubah; hasilnya ditulis sebagai `playback.mp4` di folder media yang sama.
use crate::{
    jobs::Job,
    media::{self, MediaInfo},
    storage::MediaRecord,
    SharedState,
};
use std::{path::Path, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub enum RunError {
    Cancelled,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub copy_video: bool,
    pub copy_audio: bool,
    pub has_audio: bool,
}

impl Plan {
    pub fn describe(&self) -> &'static str {
        match (self.copy_video, self.copy_audio) {
            (true, true) => "remux",
            (true, false) => "transcode audio",
            (false, true) => "transcode video",
            (false, false) => "transcode video+audio",
        }
    }
}

/// Salin stream apa adanya bila sudah kompatibel; selain itu encode ulang.
pub fn plan(info: &MediaInfo) -> Plan {
    let eight_bit = matches!(info.video.pix_fmt.as_deref(), None | Some("yuv420p") | Some("yuvj420p"));
    let copy_video = info.video.codec == "h264" && eight_bit;
    let has_audio = !info.audio.is_empty();
    let copy_audio = info.audio.first().map(|a| matches!(a.codec.as_str(), "aac" | "mp3")).unwrap_or(true);
    Plan { copy_video, copy_audio, has_audio }
}

pub fn ffmpeg_args(input: &Path, output: &Path, plan: &Plan) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let mut a: Vec<String> = ["-nostdin", "-v", "error", "-y", "-protocol_whitelist", "file", "-i"].iter().map(|x| x.to_string()).collect();
    a.push(s(input));
    a.extend(["-map", "0:v:0"].map(String::from));
    if plan.has_audio {
        a.extend(["-map", "0:a:0"].map(String::from));
    }
    a.extend(["-sn", "-dn"].map(String::from));
    if plan.copy_video {
        a.extend(["-c:v", "copy"].map(String::from));
    } else {
        a.extend(["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p"].map(String::from));
    }
    if plan.has_audio {
        if plan.copy_audio {
            a.extend(["-c:a", "copy"].map(String::from));
        } else {
            a.extend(["-c:a", "aac", "-b:a", "160k", "-ac", "2"].map(String::from));
        }
    }
    a.extend(["-movflags", "+faststart", "-progress", "pipe:1", "-nostats", "-f", "mp4"].map(String::from));
    a.push(s(output));
    a
}

pub fn parse_progress_line(line: &str, duration: f64) -> Option<f64> {
    let v = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms="))?;
    let micros: f64 = v.trim().parse().ok()?;
    (duration > 0.0 && micros >= 0.0).then(|| (micros / 1_000_000.0 / duration).min(0.99))
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let media_id = job.media_id.ok_or_else(|| RunError::Failed("Job tanpa media".into()))?;
    let rec: MediaRecord = st
        .storage
        .get_record(media_id)
        .await
        .map_err(|e| RunError::Failed(e.to_string()))?
        .ok_or_else(|| RunError::Failed("Media tidak ditemukan".into()))?;
    let input = st.storage.media_file(&rec);
    let dir = st.storage.media_dir(rec.id);
    let tmp_out = dir.join("playback.tmp.mp4");
    let final_out = dir.join("playback.mp4");
    let plan = plan(&rec.info);
    tracing::info!(job = %job.id, media = %rec.id, plan = plan.describe(), "menyiapkan pemutaran");

    let duration = rec.info.duration_secs.unwrap_or(0.0);
    run_ffmpeg(st, job.id, ffmpeg_args(&input, &tmp_out, &plan), duration, &cancel, (0.0, 1.0), &tmp_out).await?;

    // Pastikan hasilnya benar-benar bisa diputar sebelum dipakai.
    let out_info = media::probe(&tmp_out).await.map_err(RunError::Failed)?;
    let (ok, note) = media::browser_playable("mp4", &out_info);
    if !ok {
        let _ = tokio::fs::remove_file(&tmp_out).await;
        return Err(RunError::Failed(note.unwrap_or_else(|| "Hasil konversi tidak kompatibel".into())));
    }
    if let Err(e) = tokio::fs::rename(&tmp_out, &final_out).await {
        let _ = tokio::fs::remove_file(&tmp_out).await;
        return Err(RunError::Failed(e.to_string()));
    }
    match st.storage.update_record(rec.id, |r| {
        r.playback_file = Some("playback.mp4".into());
        r.playback_note = None;
    })
    .await
    {
        Ok(Some(_)) => Ok(()),
        _ => {
            let _ = tokio::fs::remove_file(&final_out).await; // media dihapus saat konversi berjalan
            Err(RunError::Failed("Media tidak ditemukan".into()))
        }
    }
}

/// Menjalankan FFmpeg dengan pelaporan progres (`-progress pipe:1`) dan pembatalan.
/// Progres 0..1 dipetakan ke rentang `span` pada job. `cleanup` dihapus bila gagal/dibatalkan.
pub async fn run_ffmpeg(
    st: &SharedState,
    job_id: uuid::Uuid,
    args: Vec<String>,
    duration: f64,
    cancel: &CancellationToken,
    span: (f64, f64),
    cleanup: &Path,
) -> Result<(), RunError> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| RunError::Failed(format!("ffmpeg tidak dapat dijalankan: {e}")))?;
    let stdout = child.stdout.take().expect("stdout piped");
    let mut stderr = child.stderr.take().expect("stderr piped");
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = (&mut stderr).take(8192).read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).trim().to_string()
    });

    let mut lines = BufReader::new(stdout).lines();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = tokio::fs::remove_file(cleanup).await;
                return Err(RunError::Cancelled);
            }
            line = lines.next_line() => match line {
                Ok(Some(l)) => if let Some(p) = parse_progress_line(&l, duration) { st.jobs.set_progress(job_id, span.0 + p * (span.1 - span.0)).await },
                _ => break,
            }
        }
    }
    let status = child.wait().await.map_err(|e| RunError::Failed(e.to_string()))?;
    let stderr_text = err_task.await.unwrap_or_default();
    if cancel.is_cancelled() {
        let _ = tokio::fs::remove_file(cleanup).await;
        return Err(RunError::Cancelled);
    }
    if !status.success() {
        let _ = tokio::fs::remove_file(cleanup).await;
        let hint: String = stderr_text.lines().last().unwrap_or("ffmpeg gagal").chars().take(200).collect();
        return Err(RunError::Failed(format!("Konversi gagal: {hint}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{AudioStream, VideoStream};

    fn info(v: &str, pix: Option<&str>, a: &[&str]) -> MediaInfo {
        MediaInfo {
            container: "matroska,webm".into(),
            duration_secs: Some(10.0),
            bit_rate: None,
            video: VideoStream { codec: v.into(), width: 640, height: 360, fps: Some(30.0), pix_fmt: pix.map(String::from) },
            audio: a.iter().map(|c| AudioStream { codec: (*c).into(), channels: Some(2), sample_rate: Some(48000), language: None }).collect(),
        }
    }

    #[test]
    fn plans() {
        assert_eq!(plan(&info("h264", Some("yuv420p"), &["aac"])).describe(), "remux");
        assert_eq!(plan(&info("h264", Some("yuv420p"), &["ac3"])).describe(), "transcode audio");
        assert_eq!(plan(&info("hevc", Some("yuv420p"), &["aac"])).describe(), "transcode video");
        assert_eq!(plan(&info("h264", Some("yuv420p10le"), &["aac"])).describe(), "transcode video");
        assert!(!plan(&info("h264", None, &[])).has_audio);
    }

    #[test]
    fn args_never_write_over_input_and_force_mp4() {
        let a = ffmpeg_args(Path::new("/in/original.mkv"), Path::new("/out/playback.tmp.mp4"), &plan(&info("hevc", None, &["ac3"])));
        let joined = a.join(" ");
        assert!(joined.contains("-c:v libx264") && joined.contains("-c:a aac"));
        assert!(joined.contains("-protocol_whitelist file -i"), "hanya berkas lokal: {joined}");
        assert!(joined.contains("-f mp4") && joined.ends_with("/out/playback.tmp.mp4"));
        assert_eq!(a.iter().position(|x| x == "-i").map(|i| a[i + 1].as_str()), Some("/in/original.mkv"));
    }

    #[test]
    fn progress_parsing() {
        assert_eq!(parse_progress_line("out_time_us=5000000", 10.0), Some(0.5));
        assert_eq!(parse_progress_line("out_time_us=99999999999", 10.0), Some(0.99));
        assert_eq!(parse_progress_line("frame=12", 10.0), None);
        assert_eq!(parse_progress_line("out_time_us=1000", 0.0), None);
    }
}
