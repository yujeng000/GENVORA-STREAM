//! Penyimpanan di filesystem. File asli ditulis sekali dan tidak pernah diubah.
use crate::{
    dubbing::{Dubbing, DubbingInfo},
    media::MediaInfo,
    options::{valid_language, ProcessingOptions, VideoOverrides},
    transcript::{Transcript, TranscriptInfo},
    translate::{Translation, TranslationInfo},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokio::{fs, sync::Mutex};
use uuid::Uuid;

const SUBDIRS: [&str; 7] = ["uploads", "cache", "subtitles", "audio", "exports", "temp", "tus"];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MediaRecord {
    pub id: Uuid,
    pub display_name: String,
    pub size_bytes: u64,
    pub created_at: u64,
    pub file_name: String,
    pub info: MediaInfo,
    /// Apakah FILE ASLI aman diputar di browser.
    pub browser_playable: bool,
    pub playback_note: Option<String>,
    /// Salinan hasil remux/transcode (mis. "playback.mp4"); asli tidak diubah.
    #[serde(default)]
    pub playback_file: Option<String>,
    /// Ringkasan transkrip bila sudah dibuat (isi lengkap di storage/subtitles/<id>/).
    #[serde(default)]
    pub transcript: Option<TranscriptInfo>,
    /// Tautan asal bila video diimpor dari URL.
    #[serde(default)]
    pub source_url: Option<String>,
    /// Override pengaturan per video (v0.4). None = ikuti pengaturan global sepenuhnya.
    #[serde(default)]
    pub overrides: Option<VideoOverrides>,
    /// Ringkasan terjemahan per bahasa tujuan (isi lengkap di storage/subtitles/<id>/translation.<lang>.json).
    #[serde(default)]
    pub translations: Vec<TranslationInfo>,
    /// Ringkasan dubbing per bahasa tujuan (v0.5; isi lengkap di storage/audio/<id>/dubbing.<lang>.json).
    /// Metadata v0.4 tanpa field ini terbaca sebagai daftar kosong.
    #[serde(default)]
    pub dubbings: Vec<DubbingInfo>,
}

pub struct Storage {
    root: PathBuf,
    rec_lock: Mutex<()>,
}

async fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).await?;
    fs::rename(&tmp, path).await
}

fn safe_name(name: &str) -> PathBuf {
    Path::new(name).file_name().map(PathBuf::from).unwrap_or_default()
}

impl Storage {
    pub async fn new(root: PathBuf) -> io::Result<Self> {
        for d in SUBDIRS {
            fs::create_dir_all(root.join(d)).await?;
        }
        // Sisa upload multipart yang terputus tidak berguna lagi (upload tus dipertahankan).
        let mut rd = fs::read_dir(root.join("temp")).await?;
        while let Some(e) = rd.next_entry().await? {
            // file .part upload terputus, dan folder impor/unduhan yang tidak sempat dibersihkan
            let _ = if e.file_type().await.map(|t| t.is_dir()).unwrap_or(false) { fs::remove_dir_all(e.path()).await } else { fs::remove_file(e.path()).await };
        }
        Ok(Self { root, rec_lock: Mutex::new(()) })
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("genvora.db")
    }
    pub fn temp_path(&self, id: Uuid) -> PathBuf {
        self.root.join("temp").join(format!("{id}.part"))
    }
    pub fn import_dir(&self, job_id: Uuid) -> PathBuf {
        self.root.join("temp").join(format!("import-{job_id}"))
    }
    pub fn tus_part(&self, id: Uuid) -> PathBuf {
        self.root.join("tus").join(format!("{id}.part"))
    }
    pub fn tus_dir(&self) -> PathBuf {
        self.root.join("tus")
    }
    pub fn tus_info(&self, id: Uuid) -> PathBuf {
        self.root.join("tus").join(format!("{id}.json"))
    }
    pub fn audio_dir(&self, id: Uuid) -> PathBuf {
        self.root.join("audio").join(id.to_string())
    }
    pub fn audio_root(&self) -> PathBuf {
        self.root.join("audio")
    }
    /// Data modul cloud (v0.10): di bawah storage agar cadangan satu kesatuan
    /// dan berkas sementara satu filesystem dengan Pustaka. Core tidak
    /// membersihkannya; isinya milik modul.
    pub fn cloud_data_root(&self) -> PathBuf {
        self.root.join("modules").join("genvora-cloud").join("data")
    }
    pub fn cloud_tmp_root(&self) -> PathBuf {
        self.cloud_data_root().join("tmp")
    }
    pub fn subtitle_dir(&self, id: Uuid) -> PathBuf {
        self.root.join("subtitles").join(id.to_string())
    }
    pub fn transcript_path(&self, id: Uuid) -> PathBuf {
        self.subtitle_dir(id).join("transcript.json")
    }
    pub fn media_dir(&self, id: Uuid) -> PathBuf {
        self.root.join("uploads").join(id.to_string())
    }
    pub fn media_file(&self, rec: &MediaRecord) -> PathBuf {
        self.media_dir(rec.id).join(safe_name(&rec.file_name))
    }
    /// File yang disajikan ke pemutar: salinan playback bila ada, selain itu file asli.
    pub async fn stream_file(&self, rec: &MediaRecord) -> PathBuf {
        if let Some(pb) = &rec.playback_file {
            let p = self.media_dir(rec.id).join(safe_name(pb));
            if fs::metadata(&p).await.is_ok() {
                return p;
            }
        }
        self.media_file(rec)
    }

    pub async fn save_record(&self, rec: &MediaRecord) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(rec).map_err(io::Error::other)?;
        write_atomic(&self.media_dir(rec.id).join("meta.json"), &bytes).await
    }

    /// Baca-ubah-tulis yang diserialkan agar pembaruan bersamaan tidak saling menimpa.
    pub async fn update_record<F: FnOnce(&mut MediaRecord)>(&self, id: Uuid, f: F) -> io::Result<Option<MediaRecord>> {
        let _guard = self.rec_lock.lock().await;
        let Some(mut rec) = self.get_record(id).await? else { return Ok(None) };
        f(&mut rec);
        self.save_record(&rec).await?;
        Ok(Some(rec))
    }

    pub async fn get_record(&self, id: Uuid) -> io::Result<Option<MediaRecord>> {
        match fs::read(self.media_dir(id).join("meta.json")).await {
            Ok(b) => Ok(serde_json::from_slice(&b).ok()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn list_records(&self) -> io::Result<Vec<MediaRecord>> {
        let mut out = Vec::new();
        let mut rd = fs::read_dir(self.root.join("uploads")).await?;
        while let Some(e) = rd.next_entry().await? {
            if let Ok(id) = e.file_name().to_string_lossy().parse::<Uuid>() {
                if let Some(rec) = self.get_record(id).await? {
                    out.push(rec);
                }
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(out)
    }

    pub async fn save_transcript(&self, id: Uuid, t: &Transcript) -> io::Result<()> {
        fs::create_dir_all(self.subtitle_dir(id)).await?;
        let bytes = serde_json::to_vec(t).map_err(io::Error::other)?;
        write_atomic(&self.transcript_path(id), &bytes).await
    }

    pub async fn load_transcript(&self, id: Uuid) -> io::Result<Option<Transcript>> {
        match fs::read(self.transcript_path(id)).await {
            Ok(b) => Ok(serde_json::from_slice(&b).ok()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn translation_path(&self, id: Uuid, lang: &str) -> io::Result<PathBuf> {
        // valid_language hanya mengizinkan huruf/angka/'-' sehingga aman dipakai sebagai bagian nama berkas.
        if !valid_language(lang) || lang != lang.to_ascii_lowercase() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "kode bahasa tidak valid"));
        }
        Ok(self.subtitle_dir(id).join(format!("translation.{lang}.json")))
    }

    pub async fn save_translation(&self, t: &Translation) -> io::Result<()> {
        let path = self.translation_path(t.video_id, &t.target_language)?;
        fs::create_dir_all(self.subtitle_dir(t.video_id)).await?;
        let bytes = serde_json::to_vec(t).map_err(io::Error::other)?;
        write_atomic(&path, &bytes).await
    }

    /// Berkas apa adanya; keberlakuannya terhadap transkrip diperiksa pemanggil (`Translation::is_valid_for`).
    pub async fn load_translation(&self, id: Uuid, lang: &str) -> io::Result<Option<Translation>> {
        match fs::read(self.translation_path(id, lang)?).await {
            Ok(b) => Ok(serde_json::from_slice(&b).ok()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn delete_translation(&self, id: Uuid, lang: &str) -> io::Result<bool> {
        match fs::remove_file(self.translation_path(id, lang)?).await {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn check_lang(lang: &str) -> io::Result<()> {
        if !valid_language(lang) || lang != lang.to_ascii_lowercase() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "kode bahasa tidak valid"));
        }
        Ok(())
    }

    pub fn dubbing_manifest_path(&self, id: Uuid, lang: &str) -> io::Result<PathBuf> {
        Self::check_lang(lang)?;
        Ok(self.audio_dir(id).join(format!("dubbing.{lang}.json")))
    }

    pub fn dubbing_track_path(&self, id: Uuid, lang: &str) -> io::Result<PathBuf> {
        Self::check_lang(lang)?;
        Ok(self.audio_dir(id).join(format!("dubbing.{lang}.m4a")))
    }

    pub fn dubbing_segment_dir(&self, id: Uuid, lang: &str) -> io::Result<PathBuf> {
        Self::check_lang(lang)?;
        Ok(self.audio_dir(id).join(format!("dubbing.{lang}")))
    }

    pub async fn save_dubbing(&self, d: &Dubbing) -> io::Result<()> {
        let path = self.dubbing_manifest_path(d.video_id, &d.target_language)?;
        fs::create_dir_all(self.audio_dir(d.video_id)).await?;
        let bytes = serde_json::to_vec(d).map_err(io::Error::other)?;
        write_atomic(&path, &bytes).await
    }

    /// Manifest apa adanya; keberlakuannya terhadap terjemahan diperiksa pemanggil (`Dubbing::is_valid_for`).
    pub async fn load_dubbing(&self, id: Uuid, lang: &str) -> io::Result<Option<Dubbing>> {
        match fs::read(self.dubbing_manifest_path(id, lang)?).await {
            Ok(b) => Ok(serde_json::from_slice(&b).ok()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Hapus manifest, trek, dan audio segmen satu bahasa. `true` bila manifestnya ada.
    pub async fn delete_dubbing(&self, id: Uuid, lang: &str) -> io::Result<bool> {
        let existed = match fs::remove_file(self.dubbing_manifest_path(id, lang)?).await {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        let _ = fs::remove_file(self.dubbing_track_path(id, lang)?).await;
        let _ = fs::remove_dir_all(self.dubbing_segment_dir(id, lang)?).await;
        Ok(existed)
    }

    /// Hapus semua dubbing satu media (transkrip sumbernya dihapus), tanpa menyentuh berkas lain di folder audio.
    pub async fn delete_all_dubbings(&self, id: Uuid) -> io::Result<()> {
        let mut rd = match fs::read_dir(self.audio_dir(id)).await {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        while let Some(e) = rd.next_entry().await? {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("dubbing.") || name.starts_with(".dubbing.") {
                let _ = if e.path().is_dir() { fs::remove_dir_all(e.path()).await } else { fs::remove_file(e.path()).await };
            }
        }
        Ok(())
    }

    pub async fn delete_transcript(&self, id: Uuid) -> io::Result<()> {
        match fs::remove_dir_all(self.subtitle_dir(id)).await {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub async fn delete(&self, id: Uuid) -> io::Result<bool> {
        let _guard = self.rec_lock.lock().await;
        // Data turunan (subtitle, audio sementara) ikut dihapus bersama media.
        let _ = fs::remove_dir_all(self.subtitle_dir(id)).await;
        let _ = fs::remove_dir_all(self.audio_dir(id)).await;
        match fs::remove_dir_all(self.media_dir(id)).await {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Hapus sisa upload tus yang tidak pernah diselesaikan.
    pub async fn cleanup_stale_tus(&self, max_age: Duration) {
        let Ok(mut rd) = fs::read_dir(self.root.join("tus")).await else { return };
        while let Ok(Some(e)) = rd.next_entry().await {
            let old = e.metadata().await.ok().and_then(|m| m.modified().ok()).and_then(|t| SystemTime::now().duration_since(t).ok()).map(|a| a > max_age).unwrap_or(false);
            if old {
                let _ = fs::remove_file(e.path()).await;
            }
        }
    }

    pub async fn load_options(&self) -> ProcessingOptions {
        match fs::read(self.root.join("settings.json")).await {
            Ok(b) => serde_json::from_slice::<ProcessingOptions>(&b).map(|o| o.sanitized()).unwrap_or_default(),
            Err(_) => ProcessingOptions::default(),
        }
    }

    pub async fn save_options(&self, o: &ProcessingOptions) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(o).map_err(io::Error::other)?;
        write_atomic(&self.root.join("settings.json"), &bytes).await
    }
}
