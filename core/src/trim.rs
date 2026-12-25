//! Potong video offline (v0.15.0): satu job `trim_video` membuat media
//! potongan baru dengan encode ulang FFmpeg pada titik mulai tepat.
//! Pilihan penyimpanan pemilik adalah simpan potongan saja: sumber hanya
//! dihapus sesudah potongan terprobe, tercatat, dan penjadwalan lanjutan
//! dicoba. Gagal/batal sebelum titik commit mempertahankan sumber.
use crate::{
    error::ApiError,
    jobs::{Job, JobKind},
    media,
    options::valid_language,
    storage::{ClipInfo, MediaRecord},
    transcode::{run_ffmpeg, RunError},
    SharedState,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrimMode {
    TrimOnly,
    TrimTranscribe,
    TrimTranscribeTranslate,
}

impl TrimMode {
    pub fn as_str(self) -> &'static str {
        match self {
            TrimMode::TrimOnly => "trim_only",
            TrimMode::TrimTranscribe => "trim_transcribe",
            TrimMode::TrimTranscribeTranslate => "trim_transcribe_translate",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "trim_only" => Some(TrimMode::TrimOnly),
            "trim_transcribe" => Some(TrimMode::TrimTranscribe),
            "trim_transcribe_translate" => Some(TrimMode::TrimTranscribeTranslate),
            _ => None,
        }
    }
    pub fn needs_transcription(self) -> bool {
        !matches!(self, TrimMode::TrimOnly)
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct TrimRequest {
    pub start_ms: i64,
    pub end_ms: i64,
    pub mode: TrimMode,
    /// UI v0.15.0 selalu mengirim false (simpan potongan saja). Field tetap
    /// ada di kontrak/internal agar perilaku cleanup eksplisit dan teruji.
    #[serde(default)]
    pub keep_original: bool,
    #[serde(default)]
    pub target_language: Option<String>,
}

#[derive(Clone, Debug)]
struct TrimParams {
    start_ms: u64,
    end_ms: u64,
    mode: TrimMode,
    keep_original: bool,
    target_language: Option<String>,
    source_name: String,
    output_media_id: Uuid,
    source_duration_ms: Option<u64>,
}

/// Validasi rentang terhadap durasi FFprobe server. Toleransi pembulatan
/// akhir video 1 detik di-clamp; selebihnya ditolak.
pub fn validate_range(start_ms: i64, end_ms: i64, duration_secs: Option<f64>) -> Result<(u64, u64), String> {
    let duration = duration_secs.filter(|d| d.is_finite() && *d > 0.0).ok_or("Durasi video tidak diketahui, jadi rentang potongan tidak dapat divalidasi.".to_string())?;
    let duration_ms = (duration * 1000.0).round() as i64;
    if start_ms < 0 {
        return Err("Waktu mulai tidak boleh negatif.".into());
    }
    if end_ms <= start_ms {
        return Err("Waktu selesai harus sesudah waktu mulai.".into());
    }
    if start_ms >= duration_ms {
        return Err("Waktu mulai berada di luar durasi video.".into());
    }
    if end_ms > duration_ms + 1000 {
        return Err("Waktu selesai melewati durasi video.".into());
    }
    let end = end_ms.min(duration_ms);
    if end - start_ms < 1000 {
        return Err("Potongan minimal 1 detik.".into());
    }
    Ok((start_ms as u64, end as u64))
}

pub fn format_ms(ms: u64) -> String {
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn checked_target(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    match raw.map(|v| v.trim().to_ascii_lowercase()) {
        None => Ok(None),
        Some(v) if v.is_empty() => Ok(None),
        Some(v) if v != "auto" && valid_language(&v) => Ok(Some(v)),
        Some(_) => Err(ApiError::BadRequest("Kode bahasa tujuan tidak valid".into())),
    }
}

/// Validasi permintaan terhadap media sumber dan antrekan job potong.
/// `output_media_id` ditentukan pemanggil agar jalur TUS idempoten.
pub async fn enqueue_trim(st: &SharedState, source: &MediaRecord, req: &TrimRequest, output_media_id: Uuid) -> Result<Job, ApiError> {
    let (start_ms, end_ms) = validate_range(req.start_ms, req.end_ms, source.info.duration_secs).map_err(ApiError::BadRequest)?;
    let target = if matches!(req.mode, TrimMode::TrimTranscribeTranslate) {
        match checked_target(req.target_language.as_deref())? {
            Some(v) => Some(v),
            None => {
                let eff = st.effective_for(source).await;
                checked_target(Some(&eff.options.target_language))?.or_else(|| Some("id".into()))
            }
        }
    } else {
        checked_target(req.target_language.as_deref())?;
        None
    };
    if req.mode.needs_transcription() && source.info.audio.is_empty() {
        return Err(ApiError::Conflict("Video ini tidak memiliki track audio, jadi hanya dapat dipotong saja.".into()));
    }
    let params = serde_json::json!({
        "start_ms": start_ms,
        "end_ms": end_ms,
        "mode": req.mode.as_str(),
        "keep_original": req.keep_original,
        "target_language": target,
        "source_name": source.display_name,
        "output_media_id": output_media_id.to_string(),
        "source_duration_ms": source.info.duration_secs.map(|d| (d * 1000.0).round() as u64),
    });
    st.jobs.enqueue_trim_exclusive(source.id, params).await
}

fn parse_params(job: &Job) -> Result<TrimParams, RunError> {
    let p = job.params.as_ref().ok_or_else(|| RunError::Failed("Parameter potong tidak ada".into()))?;
    let get_u64 = |k: &str| p[k].as_u64().ok_or_else(|| RunError::Failed(format!("Parameter potong {k} tidak valid")));
    Ok(TrimParams {
        start_ms: get_u64("start_ms")?,
        end_ms: get_u64("end_ms")?,
        mode: p["mode"].as_str().and_then(TrimMode::parse).ok_or_else(|| RunError::Failed("Mode potong tidak valid".into()))?,
        keep_original: p["keep_original"].as_bool().unwrap_or(false),
        target_language: p["target_language"].as_str().map(String::from),
        source_name: p["source_name"].as_str().unwrap_or("video").to_string(),
        output_media_id: p["output_media_id"]
            .as_str()
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| RunError::Failed("ID media potongan tidak valid".into()))?,
        source_duration_ms: p["source_duration_ms"].as_u64(),
    })
}

/// Argumen FFmpeg potong: seek input + durasi output, encode ulang selalu
/// (bukan stream copy) agar titik mulai tepat, map stream eksplisit,
/// subtitle/data dibuang, hanya protokol file, tanpa shell.
pub fn ffmpeg_args(input: &Path, output: &Path, start_ms: u64, end_ms: u64, has_audio: bool) -> Vec<String> {
    let secs = |ms: u64| format!("{:.3}", ms as f64 / 1000.0);
    let mut a: Vec<String> = [
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-protocol_whitelist",
        "file",
        "-ss",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    a.push(secs(start_ms));
    a.push("-i".into());
    a.push(input.to_string_lossy().to_string());
    a.extend(["-t".into(), secs(end_ms.saturating_sub(start_ms))]);
    a.extend(["-map", "0:v:0"].map(String::from));
    if has_audio {
        a.extend(["-map", "0:a:0"].map(String::from));
    }
    a.extend(["-sn", "-dn"].map(String::from));
    a.extend(["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p"].map(String::from));
    if has_audio {
        a.extend(["-c:a", "aac", "-b:a", "160k", "-ac", "2"].map(String::from));
    }
    a.extend(["-movflags", "+faststart", "-progress", "pipe:1", "-nostats", "-f", "mp4"].map(String::from));
    a.push(output.to_string_lossy().to_string());
    a
}

fn output_name(source_name: &str, start_ms: u64, end_ms: u64) -> String {
    let base = source_name.rsplit(['/', '\\']).next().unwrap_or("video");
    let stem = base.rsplit_once('.').map(|(s, _)| s).unwrap_or(base);
    let stem: String = stem.chars().filter(|c| !c.is_control()).take(160).collect();
    let stem = if stem.trim().is_empty() { "video" } else { stem.trim() };
    format!("{stem}.mp4 ({}–{})", format_ms(start_ms), format_ms(end_ms))
}

async fn verify_output(path: &Path, start_ms: u64, end_ms: u64) -> Result<media::MediaInfo, RunError> {
    let meta = tokio::fs::metadata(path).await.map_err(|e| RunError::Failed(format!("Hasil potongan tidak terbaca: {e}")))?;
    if meta.len() == 0 {
        return Err(RunError::Failed("Hasil potongan kosong".into()));
    }
    let info = media::probe(path).await.map_err(RunError::Failed)?;
    let (ok, note) = media::browser_playable("mp4", &info);
    if !ok {
        return Err(RunError::Failed(note.unwrap_or_else(|| "Hasil potongan tidak kompatibel dengan browser".into())));
    }
    let expected = (end_ms - start_ms) as f64 / 1000.0;
    let actual = info.duration_secs.ok_or_else(|| RunError::Failed("Durasi hasil potongan tidak diketahui".into()))?;
    let tolerance = (expected * 0.1).max(1.5);
    if (actual - expected).abs() > tolerance {
        return Err(RunError::Failed(format!("Durasi hasil potongan {actual:.1} detik tidak sesuai rentang {expected:.1} detik")));
    }
    Ok(info)
}

async fn finalize_output(st: &SharedState, source_id: Uuid, params: &TrimParams, file: &Path, info: media::MediaInfo) -> Result<MediaRecord, RunError> {
    let size = tokio::fs::metadata(file).await.map(|m| m.len()).map_err(|e| RunError::Failed(e.to_string()))?;
    let rec = MediaRecord {
        id: params.output_media_id,
        display_name: output_name(&params.source_name, params.start_ms, params.end_ms),
        size_bytes: size,
        created_at: crate::db::now_secs(),
        file_name: "original.mp4".into(),
        info,
        browser_playable: true,
        playback_note: None,
        playback_file: None,
        transcript: None,
        source_url: None,
        overrides: None,
        translations: Vec::new(),
        clip: Some(ClipInfo {
            source_media_id: Some(source_id),
            source_name: params.source_name.clone(),
            start_ms: params.start_ms,
            end_ms: params.end_ms,
            source_duration_ms: params.source_duration_ms,
            mode: params.mode.as_str().into(),
            source_kept: params.keep_original,
        }),
        dubbings: Default::default(),
    };
    st.storage.save_record(&rec).await.map_err(|e| RunError::Failed(format!("Metadata potongan gagal disimpan: {e}")))?;
    Ok(rec)
}

/// Sesudah titik commit: jadwalkan lanjutan hanya untuk potongan, lalu
/// hapus sumber bila simpan potongan saja. Kegagalan menjadwalkan tidak
/// menghapus potongan; kegagalan menghapus sumber dilaporkan gagal agar
/// retry mencoba cleanup lagi tanpa membuat potongan kedua.
async fn after_commit(st: &SharedState, source_id: Uuid, params: &TrimParams) -> Result<(), RunError> {
    if params.mode.needs_transcription() {
        let already = st.jobs.has_job(params.output_media_id, JobKind::Transcribe).await.unwrap_or(false);
        let rec = st.storage.get_record(params.output_media_id).await.ok().flatten();
        if !already && rec.map(|r| r.transcript.is_none()).unwrap_or(true) {
            let mut p = serde_json::json!({ "language": null });
            if matches!(params.mode, TrimMode::TrimTranscribeTranslate) {
                if let Some(target) = &params.target_language {
                    p["auto_translate"] = serde_json::json!({ "target_language": target });
                }
            }
            if let Err(e) = st.jobs.enqueue_with(JobKind::Transcribe, Some(params.output_media_id), Some(p)).await {
                tracing::warn!("gagal menjadwalkan transkripsi potongan: {e:?}");
            }
        }
    }
    if !params.keep_original && source_id != params.output_media_id {
        match st.storage.delete(source_id).await {
            Ok(_) => {
                let _ = st
                    .storage
                    .update_record(params.output_media_id, |r| {
                        if let Some(clip) = &mut r.clip {
                            clip.source_media_id = None;
                            clip.source_kept = false;
                        }
                    })
                    .await;
            }
            Err(e) => {
                return Err(RunError::Failed(format!(
                    "Potongan sudah tersimpan, tetapi video asli gagal dihapus ({e}). Video asli masih ada; ulangi pekerjaan ini atau hapus manual."
                )));
            }
        }
    }
    Ok(())
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let source_id = job.media_id.ok_or_else(|| RunError::Failed("Job potong tanpa media sumber".into()))?;
    let params = parse_params(job)?;

    // Retry sesudah titik commit: verifikasi hasil lama, jangan potong ulang.
    if let Some(existing) = st.storage.get_record(params.output_media_id).await.map_err(|e| RunError::Failed(e.to_string()))? {
        let clip_ok = existing.clip.as_ref().map(|c| c.start_ms == params.start_ms && c.end_ms == params.end_ms).unwrap_or(false);
        if !clip_ok {
            return Err(RunError::Failed("Media hasil potongan tidak cocok dengan parameter pekerjaan".into()));
        }
        let file = st.storage.media_file(&existing);
        verify_output(&file, params.start_ms, params.end_ms).await?;
        return after_commit(st, source_id, &params).await;
    }
    // Crash sesudah rename tetapi sebelum metadata: finalisasi berkas sah.
    let output_dir = st.storage.media_dir(params.output_media_id);
    let output_file = output_dir.join("original.mp4");
    if tokio::fs::metadata(&output_file).await.map(|m| m.is_file() && m.len() > 0).unwrap_or(false) {
        match verify_output(&output_file, params.start_ms, params.end_ms).await {
            Ok(info) => {
                finalize_output(st, source_id, &params, &output_file, info).await?;
                return after_commit(st, source_id, &params).await;
            }
            Err(_) => {
                let _ = tokio::fs::remove_dir_all(&output_dir).await;
            }
        }
    }

    let source = st
        .storage
        .get_record(source_id)
        .await
        .map_err(|e| RunError::Failed(e.to_string()))?
        .ok_or_else(|| RunError::Failed("Video sumber tidak ditemukan".into()))?;
    let (start_ms, end_ms) = validate_range(params.start_ms as i64, params.end_ms as i64, source.info.duration_secs).map_err(RunError::Failed)?;
    if params.mode.needs_transcription() && source.info.audio.is_empty() {
        return Err(RunError::Failed("Video ini tidak memiliki track audio, jadi hanya dapat dipotong saja.".into()));
    }
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let input = st.storage.media_file(&source);
    let tmp = st.storage.trim_temp_path(job.id);
    if let Some(parent) = tmp.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| RunError::Failed(e.to_string()))?;
    }
    let _ = tokio::fs::remove_file(&tmp).await;
    let duration = (end_ms - start_ms) as f64 / 1000.0;
    let args = ffmpeg_args(&input, &tmp, start_ms, end_ms, !source.info.audio.is_empty());
    run_ffmpeg(st, job.id, args, duration, &cancel, (0.0, 0.98), &tmp).await?;

    // Titik commit dimulai: hasil terprobe lalu tercatat sebagai media.
    let info = match verify_output(&tmp, start_ms, end_ms).await {
        Ok(info) => info,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
    };
    let commit: Result<MediaRecord, RunError> = async {
        tokio::fs::create_dir_all(&output_dir).await.map_err(|e| RunError::Failed(e.to_string()))?;
        tokio::fs::rename(&tmp, &output_file).await.map_err(|e| RunError::Failed(e.to_string()))?;
        finalize_output(st, source_id, &params, &output_file, info).await
    }
    .await;
    if let Err(e) = commit {
        let _ = tokio::fs::remove_file(&tmp).await;
        let _ = tokio::fs::remove_dir_all(&output_dir).await;
        return Err(e);
    }
    st.jobs.set_progress(job.id, 0.99).await;
    after_commit(st, source_id, &params).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_validation() {
        assert_eq!(validate_range(0, 1000, Some(10.0)).unwrap(), (0, 1000));
        assert_eq!(validate_range(9000, 10500, Some(10.0)).unwrap(), (9000, 10000));
        assert!(validate_range(-1, 2000, Some(10.0)).is_err());
        assert!(validate_range(2000, 2000, Some(10.0)).is_err());
        assert!(validate_range(0, 999, Some(10.0)).is_err());
        assert!(validate_range(0, 12000, Some(10.0)).is_err());
        assert!(validate_range(0, 1000, None).is_err());
        assert!(validate_range(10000, 11000, Some(10.0)).is_err());
    }

    #[test]
    fn ffmpeg_args_reencode_exact_range() {
        let a = ffmpeg_args(Path::new("/in/original.mkv"), Path::new("/tmp/trim.mp4"), 600_000, 1_500_000, true);
        let joined = a.join(" ");
        assert!(joined.contains("-protocol_whitelist file -ss 600.000 -i /in/original.mkv -t 900.000"), "{joined}");
        assert!(joined.contains("-map 0:v:0 -map 0:a:0 -sn -dn"));
        assert!(joined.contains("-c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p"));
        assert!(joined.contains("-c:a aac -b:a 160k -ac 2"));
        assert!(!joined.contains("copy"));
        let silent = ffmpeg_args(Path::new("/in/a.mp4"), Path::new("/tmp/b.mp4"), 0, 2000, false).join(" ");
        assert!(!silent.contains("0:a:0") && !silent.contains("-c:a"));
    }

    #[test]
    fn labels_and_names() {
        assert_eq!(format_ms(600_000), "10:00");
        assert_eq!(format_ms(3_900_000), "1:05:00");
        assert_eq!(output_name("../../video saya.mkv", 600_000, 1_500_000), "video saya.mp4 (10:00–25:00)");
    }
}
