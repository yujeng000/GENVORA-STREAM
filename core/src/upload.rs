//! Penyelesaian upload (dipakai multipart dan tus) + endpoint multipart sederhana.
use crate::{
    error::ApiError,
    jobs::JobKind,
    media,
    storage::MediaRecord,
    SharedState,
};
use axum::{extract::{Multipart, State}, http::StatusCode, Json};
use std::path::Path;
use tokio::{fs::File, io::AsyncWriteExt};
use uuid::Uuid;

pub fn sanitize_display_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base.chars().filter(|c| !c.is_control()).take(200).collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() { "video".into() } else { cleaned }
}

/// Memvalidasi isi file (FFprobe), memindahkannya ke lokasi final dengan nama internal aman,
/// menulis metadata, dan menjadwalkan konversi bila file asli tidak bisa diputar browser.
/// File sementara `tmp` selalu dibersihkan bila gagal.
pub async fn finalize_upload(st: &SharedState, tmp: &Path, size: u64, display_name: String, id: Uuid) -> Result<MediaRecord, ApiError> {
    finalize_upload_with_auto_transcribe(st, tmp, size, display_name, id, true).await
}

/// Varian untuk jalur yang mengatur pemrosesan lanjutan sendiri (mis. impor
/// terbantu): `auto_transcribe=false` menekan transkripsi otomatis global
/// tanpa mengubah validasi, penempatan, atau persiapan playback.
pub async fn finalize_upload_with_auto_transcribe(st: &SharedState, tmp: &Path, size: u64, display_name: String, id: Uuid, auto_transcribe: bool) -> Result<MediaRecord, ApiError> {
    finalize_upload_with_options(st, tmp, size, display_name, id, auto_transcribe, true).await
}

/// Varian unggahan potong (v0.15.0): sumber hanya sementara, jadi penyiapan
/// playback dan transkripsi video utuh dapat ditekan agar kerja tidak
/// terbuang dan tidak berlomba dengan penghapusan sumber sesudah potong.
pub async fn finalize_upload_with_options(st: &SharedState, tmp: &Path, size: u64, display_name: String, id: Uuid, auto_transcribe: bool, auto_prepare: bool) -> Result<MediaRecord, ApiError> {
    let fail = |e: ApiError| async move {
        let _ = tokio::fs::remove_file(tmp).await;
        Err::<MediaRecord, ApiError>(e)
    };
    if size == 0 {
        return fail(ApiError::BadRequest("File kosong".into())).await;
    }
    let info = match media::probe(tmp).await {
        Ok(i) => i,
        Err(msg) => return fail(ApiError::Unsupported(msg)).await,
    };
    let user_ext = display_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let Some(ext) = media::pick_extension(media::classify(&info.container), &user_ext) else {
        return fail(ApiError::Unsupported(format!("Container '{}' belum didukung. Gunakan MP4, MKV, MOV, atau WebM.", info.container))).await;
    };
    let (browser_playable, playback_note) = media::browser_playable(ext, &info);
    let rec = MediaRecord {
        id,
        display_name,
        size_bytes: size,
        created_at: crate::db::now_secs(),
        file_name: format!("original.{ext}"),
        info,
        browser_playable,
        playback_note,
        playback_file: None,
        transcript: None,
        source_url: None,
        overrides: None,
        translations: Vec::new(),
        clip: None,
        dubbings: Default::default(),
    };
    let finalize: Result<(), std::io::Error> = async {
        tokio::fs::create_dir_all(st.storage.media_dir(id)).await?;
        tokio::fs::rename(tmp, st.storage.media_file(&rec)).await?;
        st.storage.save_record(&rec).await
    }
    .await;
    if let Err(e) = finalize {
        let _ = tokio::fs::remove_file(tmp).await;
        let _ = st.storage.delete(id).await;
        return Err(e.into());
    }
    if auto_prepare && !rec.browser_playable && st.config.auto_prepare {
        if let Err(e) = st.jobs.enqueue(JobKind::PreparePlayback, Some(id)).await {
            tracing::warn!("gagal menjadwalkan konversi: {e:?}");
        }
    }
    if auto_transcribe && st.config.auto_transcribe && st.engine.is_some() && !rec.info.audio.is_empty() {
        let wants_subtitles = st.options.read().await.effective().options.subtitle_mode != crate::options::SubtitleMode::Off;
        if wants_subtitles {
            if let Err(e) = st.jobs.enqueue_with(JobKind::Transcribe, Some(id), Some(serde_json::json!({ "language": null }))).await {
                tracing::warn!("gagal menjadwalkan transkripsi: {e:?}");
            }
        }
    }
    Ok(rec)
}

/// POST /api/uploads (multipart). Cocok untuk file kecil dan curl; UI memakai tus.
pub async fn upload(State(st): State<SharedState>, mut mp: Multipart) -> Result<(StatusCode, Json<MediaRecord>), ApiError> {
    let max = st.config.max_upload_bytes;
    let bad = move |e: axum::extract::multipart::MultipartError| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::TooLarge(max)
        } else {
            ApiError::BadRequest(format!("Upload tidak valid: {e}"))
        }
    };
    let mut field = loop {
        match mp.next_field().await.map_err(bad)? {
            Some(f) if f.name() == Some("file") => break f,
            Some(_) => continue,
            None => return Err(ApiError::BadRequest("Field 'file' wajib ada".into())),
        }
    };
    let display_name = sanitize_display_name(field.file_name().unwrap_or("video"));
    let id = Uuid::new_v4();
    let tmp = st.storage.temp_path(id);

    let mut size: u64 = 0;
    let written: Result<(), ApiError> = async {
        let mut file = File::create(&tmp).await?;
        while let Some(chunk) = field.chunk().await.map_err(bad)? {
            size += chunk.len() as u64;
            if size > max {
                return Err(ApiError::TooLarge(max));
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(())
    }
    .await;
    if let Err(e) = written {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    let rec = finalize_upload(&st, &tmp, size, display_name, id).await?;
    Ok((StatusCode::CREATED, Json(rec)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_is_sanitized() {
        assert_eq!(sanitize_display_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_display_name("C:\\x\\video.mp4"), "video.mp4");
        assert_eq!(sanitize_display_name("a\u{0}b\n.mp4"), "ab.mp4");
        assert_eq!(sanitize_display_name("   "), "video");
        assert_eq!(sanitize_display_name(&"x".repeat(500)).chars().count(), 200);
    }
}
