//! Job transkripsi: ekstrak audio (FFmpeg) -> mesin ASR lokal -> simpan transkrip.
use crate::{
    engine::EngineError,
    jobs::{Job, JobKind},
    options::{valid_language, AUTO},
    transcode::{run_ffmpeg, RunError},
    transcript::{build_segments, Transcript},
    translate,
    SharedState,
};
use std::path::Path;
use tokio_util::sync::CancellationToken;

/// Bahasa dari parameter job; "auto"/kosong/tidak valid -> deteksi otomatis.
pub fn language_param(job: &Job) -> Option<String> {
    let l = job.params.as_ref()?["language"].as_str()?.trim().to_ascii_lowercase();
    (l != "auto" && valid_language(&l)).then_some(l)
}

/// Bahasa tujuan rantai terjemahan opsional dari parameter job transkripsi
/// (`auto_translate.target_language`). Generik: pemanggil mana pun boleh
/// memintanya; tanpa parameter ini perilaku transkripsi lama tidak berubah.
fn auto_translate_target(job: &Job) -> Option<String> {
    let l = job.params.as_ref()?["auto_translate"]["target_language"].as_str()?.trim().to_ascii_lowercase();
    (l != AUTO && valid_language(&l)).then_some(l)
}

/// Sesudah transkrip tersimpan, jadwalkan terjemahan hanya bila diminta,
/// saklar terjemahan efektif hidup, pasangan bahasa sah/didukung, dan
/// minimal satu provider yang layak benar-benar sehat. Kegagalan di sini
/// tidak menggagalkan transkripsi yang sudah berhasil.
async fn chain_translation(st: &SharedState, job: &Job, media_id: uuid::Uuid, transcript_language: &str) {
    let Some(target) = auto_translate_target(job) else { return };
    let Some(engine) = &st.translation else { return };
    let Ok(Some(rec)) = st.storage.get_record(media_id).await else { return };
    let eff = st.effective_for(&rec).await;
    if !eff.options.translation_enabled {
        return;
    }
    let source = translate::resolve_source(&eff.options.source_language, transcript_language);
    if source == target || engine.check_languages(&source, &target).is_err() {
        return;
    }
    // Terjemahan lengkap yang masih segar untuk transkrip ini tidak dibuat ulang.
    if let (Ok(Some(transcript)), Ok(Some(existing))) =
        (st.storage.load_transcript(media_id).await, st.storage.load_translation(media_id, &target).await)
    {
        if existing.is_reusable_for(media_id, &transcript, &source, &target, &engine.refs()) && existing.is_complete() {
            return;
        }
    }
    let eligible = engine.eligible(&source, &target);
    let healthy = engine.health_all().await.iter()
        .any(|p| p.available && eligible.contains(&(p.priority.saturating_sub(1) as usize)));
    if !healthy {
        tracing::warn!("terjemahan otomatis dilewati: tidak ada provider layak yang sehat");
        return;
    }
    match st.jobs.enqueue_with(JobKind::Translate, Some(media_id), Some(serde_json::json!({ "source": source, "target": target }))).await {
        Ok(queued) if queued.params.as_ref().and_then(|p| p["target"].as_str()) == Some(target.as_str()) => {}
        Ok(_) => tracing::warn!("terjemahan otomatis dilewati: terjemahan bahasa lain sedang aktif"),
        Err(e) => tracing::warn!("gagal menjadwalkan terjemahan otomatis: {e:?}"),
    }
}

pub fn audio_args(input: &Path, output: &Path) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let mut a: Vec<String> = ["-nostdin", "-v", "error", "-y", "-protocol_whitelist", "file", "-i"].map(String::from).to_vec();
    a.push(s(input));
    a.extend(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-progress", "pipe:1", "-nostats", "-f", "wav"].map(String::from));
    a.push(s(output));
    a
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let media_id = job.media_id.ok_or_else(|| RunError::Failed("Job tanpa media".into()))?;
    let rec = st
        .storage
        .get_record(media_id)
        .await
        .map_err(|e| RunError::Failed(e.to_string()))?
        .ok_or_else(|| RunError::Failed("Media tidak ditemukan".into()))?;
    if rec.info.audio.is_empty() {
        return Err(RunError::Failed("Video ini tidak memiliki track audio, jadi tidak ada yang bisa ditranskripsi.".into()));
    }
    let client = st.engine.clone().ok_or_else(|| RunError::Failed("Mesin transkripsi tidak dikonfigurasi (GENVORA_ENGINE_URL).".into()))?;

    let dir = st.storage.audio_dir(media_id);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| RunError::Failed(e.to_string()))?;
    let (wav, tmp) = (dir.join("audio.wav"), dir.join("audio.tmp.wav"));

    let result = async {
        // 1) audio 16 kHz mono (0% - 10%)
        let input = st.storage.media_file(&rec);
        run_ffmpeg(st, job.id, audio_args(&input, &tmp), rec.info.duration_secs.unwrap_or(0.0), &cancel, (0.0, 0.1), &tmp).await?;
        tokio::fs::rename(&tmp, &wav).await.map_err(|e| RunError::Failed(e.to_string()))?;

        // 2) satu transkripsi pada satu waktu; antre di sisi Rust agar pembatalan tetap responsif
        let _permit = tokio::select! {
            _ = cancel.cancelled() => return Err(RunError::Cancelled),
            p = st.engine_gate.clone().acquire_owned() => p.map_err(|e| RunError::Failed(e.to_string()))?,
        };
        let health = client.health().await.ok_or_else(|| {
            RunError::Failed("Mesin transkripsi tidak berjalan. Jalankan ./scripts/engine.sh lalu klik Coba lagi.".into())
        })?;
        if !crate::same_path(&health.audio_root, &st.storage.audio_root()) {
            return Err(RunError::Failed(format!(
                "Folder audio mesin ({}) berbeda dengan backend ({}). Jalankan mesin dengan --audio-root yang sama.",
                health.audio_root,
                st.storage.audio_root().display()
            )));
        }

        // 3) transkripsi (10% - 98%); progres dari mesin diteruskan lewat channel
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<f64>();
        let (st2, job_id) = (st.clone(), job.id);
        let forwarder = tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                st2.jobs.set_progress(job_id, 0.1 + p * 0.88).await;
            }
        });
        let language = language_param(job);
        let outcome = client.transcribe(&wav.to_string_lossy(), language.as_deref(), &cancel, tx).await;
        forwarder.abort();
        let raw = outcome.map_err(|e| match e {
            EngineError::Cancelled => RunError::Cancelled,
            EngineError::Failed(m) => RunError::Failed(m),
        })?;

        // 4) validasi + simpan
        let segments = build_segments(raw.segments).map_err(RunError::Failed)?;
        let transcript = Transcript {
            language: raw.language,
            language_probability: raw.language_probability,
            duration: raw.duration.or(rec.info.duration_secs),
            engine: raw.engine,
            model: raw.model,
            created_at: crate::db::now_secs(),
            segments,
        };
        st.storage.save_transcript(media_id, &transcript).await.map_err(|e| RunError::Failed(e.to_string()))?;
        let info = transcript.info();
        match st.storage.update_record(media_id, |r| r.transcript = Some(info)).await {
            Ok(Some(_)) => Ok(transcript.language.clone()),
            _ => {
                let _ = st.storage.delete_transcript(media_id).await; // media dihapus saat transkripsi berjalan
                Err(RunError::Failed("Media tidak ditemukan".into()))
            }
        }
    }
    .await;

    // Audio sementara tidak disimpan (hemat disk); akan diekstrak ulang bila dibutuhkan lagi.
    let _ = tokio::fs::remove_file(&wav).await;
    let _ = tokio::fs::remove_file(&tmp).await;
    let _ = tokio::fs::remove_dir(&dir).await;
    match result {
        Ok(language) => {
            chain_translation(st, job, media_id, &language).await;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{JobKind, JobStatus};
    use serde_json::json;

    fn job(params: Option<serde_json::Value>) -> Job {
        Job { id: uuid::Uuid::new_v4(), kind: JobKind::Transcribe, media_id: None, status: JobStatus::Queued, progress: 0.0, error: None, params, attempts: 0, created_at: 0, updated_at: 0 }
    }

    #[test]
    fn language_param_rules() {
        assert_eq!(language_param(&job(Some(json!({"language": "EN"})))), Some("en".into()));
        assert_eq!(language_param(&job(Some(json!({"language": "pt-br"})))), Some("pt-br".into()));
        assert_eq!(language_param(&job(Some(json!({"language": "auto"})))), None);
        assert_eq!(language_param(&job(Some(json!({"language": null})))), None);
        assert_eq!(language_param(&job(Some(json!({"language": "../x"})))), None);
        assert_eq!(language_param(&job(None)), None);
    }

    #[test]
    fn auto_translate_target_rules() {
        assert_eq!(auto_translate_target(&job(Some(json!({"auto_translate": {"target_language": "PT-BR"}})))), Some("pt-br".into()));
        assert_eq!(auto_translate_target(&job(Some(json!({"auto_translate": {"target_language": "auto"}})))), None);
        assert_eq!(auto_translate_target(&job(Some(json!({"auto_translate": {"target_language": "../x"}})))), None);
        assert_eq!(auto_translate_target(&job(Some(json!({"language": null})))), None);
        assert_eq!(auto_translate_target(&job(None)), None);
    }

    #[test]
    fn audio_args_extract_first_track_as_16k_mono_wav() {
        let a = audio_args(Path::new("/m/original.mkv"), Path::new("/a/audio.tmp.wav")).join(" ");
        assert!(a.contains("-map 0:a:0") && a.contains("-ar 16000") && a.contains("-ac 1") && a.contains("pcm_s16le"));
        assert!(a.contains("-protocol_whitelist file -i /m/original.mkv"), "hanya berkas lokal: {a}");
        assert!(a.contains("-i /m/original.mkv") && a.ends_with("/a/audio.tmp.wav"));
    }
}
