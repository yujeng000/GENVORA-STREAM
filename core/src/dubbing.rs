//! Job dubbing (v0.5, rantai TTS + skema 2 di v0.6): terjemahan v0.4 -> TTS per segmen -> sinkronisasi -> trek audio terpisah.
//!
//! Berkas di `storage/audio/<id>/`: manifest `dubbing.<lang>.json`, audio segmen
//! `dubbing.<lang>/seg-<id>.<ext>`, dan trek akhir `dubbing.<lang>.m4a`. File asli dan salinan
//! playback tidak pernah ditimpa; pemutar menyinkronkan trek ini di sisi klien.
//!
//! Prinsip yang sama seperti terjemahan: timestamp asli tidak diubah, kegagalan dicatat per
//! segmen, hasil parsial yang valid disimpan (termasuk trek dari segmen yang berhasil), dan
//! segmen yang sudah valid tidak disintesis ulang (retry hanya yang gagal/belum). Segmen tanpa
//! terjemahan dilewati (`skipped`), segmen yang audionya tidak muat menjadi `unsyncable`
//! (hening di trek + fallback subtitle), bukan dipotong dan bukan kegagalan job.
use crate::{
    audiosync::{self, Slot, SyncPlan},
    jobs::Job,
    media,
    providers::{self, CallResult, Capability, ProviderRef, ProviderSession},
    storage::MediaRecord,
    transcode::{run_ffmpeg, RunError},
    transcript::Transcript,
    translate::{SegmentStatus, TranslatedSegment, Translation},
    tts::{mock::pcm_wav_header, AudioValidationError, ProviderKind, TtsCallError, TtsEngine, TtsProviderInfo, AUDIO_EXTENSIONS},
    SharedState,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 2;
const SAVE_EVERY_SEGMENTS: usize = 5;
/// Progres job: sintesis 0..0,85 (segmen selesai/total), lalu sinkronisasi dan encode.
const SYNTHESIS_SPAN: f64 = 0.85;
const TRACK_SAMPLE_RATE: u32 = 48_000;
/// Selisih durasi trek terhadap media yang masih diterima (priming AAC dan pembulatan).
const TRACK_DURATION_TOLERANCE: f64 = 1.0;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DubbedSegmentStatus {
    Pending,
    Ok,
    Failed,
    /// Audio ada, tetapi tidak muat di slotnya walau dipercepat maksimum. Fallback subtitle.
    Unsyncable,
    /// Tidak ada terjemahan yang valid untuk segmen ini.
    Skipped,
}

/// Satu segmen dubbing. `error` juga berisi alasan untuk `unsyncable`/`skipped` agar UI dapat menjelaskannya.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DubbedSegment {
    pub id: u32,
    pub video_id: Uuid,
    pub start: f64,
    pub end: f64,
    /// Ruang waktu segmen ini di trek: [slot_start, slot_end).
    pub slot_start: f64,
    pub slot_end: f64,
    /// Teks asli (tidak pernah dihapus/diubah).
    pub text: String,
    pub translation: Option<String>,
    pub status: DubbedSegmentStatus,
    pub error: Option<String>,
    /// Nama berkas audio segmen di `dubbing.<lang>/` (mis. `seg-0.wav`), bukan path.
    pub audio_file: Option<String>,
    /// Durasi audio hasil TTS sebelum penyesuaian tempo (ffprobe).
    pub audio_duration_secs: Option<f64>,
    /// Tempo yang dipakai di trek (1,0..=1,25); `None` bila segmen tidak masuk trek.
    pub tempo: Option<f64>,
    /// Skema 2: provider yang menghasilkan audio ini (atau terakhir mencobanya
    /// bila gagal); `None` untuk pending/skipped dan berkas v1.
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Dubbing {
    pub schema_version: u32,
    pub video_id: Uuid,
    pub source_language: String,
    pub target_language: String,
    /// Provider utama rantai saat manifest dibuat/dilanjutkan (field lama).
    pub provider: String,
    /// Skema 2: rantai sekarang lalu provenans lama. V1 tidak punya field ini.
    #[serde(default)]
    pub providers: Vec<ProviderRef>,
    /// `mock` berarti nada tiruan, bukan suara; UI wajib menandainya. Untuk
    /// skema 2 ini batas atas kepala berkas: `remote` bila ada provider remote
    /// yang terkonfigurasi/tercatat, walau segmen akhirnya dilayani lokal —
    /// teks memang bisa saja sudah dikirim ke cadangan itu sebelum gagal.
    pub provider_kind: ProviderKind,
    pub voice: Option<String>,
    /// Sidik jari isi terjemahan + suara (skema 2; v1 juga memuat provider).
    pub fingerprint: String,
    pub created_at: u64,
    pub updated_at: u64,
    /// Nama berkas trek akhir (mis. `dubbing.id.m4a`); `None` bila belum ada segmen yang masuk trek.
    pub track_file: Option<String>,
    pub track_duration_secs: Option<f64>,
    pub segments: Vec<DubbedSegment>,
}

/// Ringkasan di metadata media (daftar/pustaka); sumber kebenaran tetap manifest dubbing.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DubbingInfo {
    pub target_language: String,
    pub provider: String,
    #[serde(default)]
    pub providers: Vec<ProviderRef>,
    pub provider_kind: ProviderKind,
    pub voice: Option<String>,
    pub segment_count: u32,
    pub dubbed_count: u32,
    pub failed_count: u32,
    pub unsyncable_count: u32,
    pub skipped_count: u32,
    pub pending_count: u32,
    pub has_track: bool,
    pub track_duration_secs: Option<f64>,
    pub updated_at: u64,
}

/// Teks terjemahan yang boleh disintesis: hanya segmen `ok` yang tidak kosong.
pub fn usable_translation(s: &TranslatedSegment) -> Option<&str> {
    (s.status == SegmentStatus::Ok).then(|| s.translation.as_deref().map(str::trim).filter(|t| !t.is_empty())).flatten()
}

fn hash_parts(h: &mut Sha256, parts: &[&str]) {
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
}

fn hash_voice(h: &mut Sha256, voice: Option<&str>) {
    match voice {
        Some(v) => {
            h.update([1u8]);
            hash_parts(h, &[v]);
        }
        None => h.update([0u8]),
    }
}

fn hex(h: Sha256) -> String {
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Sidik jari skema 2: isi dan status terjemahan, bahasa, sidik jari transkrip,
/// dan suara — BUKAN kepala provider terjemahan dan BUKAN rantai TTS. Menambah
/// cadangan atau mengganti utama karena itu tidak membuang dubbing yang sah,
/// sedangkan terjemahan yang berubah sedikit saja (mis. segmen gagal kemudian
/// berhasil) atau suara lain tetap menghasilkan sidik jari baru.
pub fn fingerprint(t: &Translation, voice: Option<&str>) -> String {
    let mut h = Sha256::new();
    h.update(SCHEMA_VERSION.to_le_bytes());
    hash_parts(&mut h, &[&t.source_language, &t.target_language, &t.transcript_fingerprint]);
    hash_voice(&mut h, voice);
    for s in &t.segments {
        h.update(s.id.to_le_bytes());
        h.update(s.start.to_bits().to_le_bytes());
        h.update(s.end.to_bits().to_le_bytes());
        hash_parts(&mut h, &[&s.text]);
        h.update([match s.status { SegmentStatus::Pending => 0u8, SegmentStatus::Ok => 1, SegmentStatus::Failed => 2 }]);
        match &s.translation {
            Some(x) => {
                h.update([1u8]);
                hash_parts(&mut h, &[x]);
            }
            None => h.update([0u8]),
        }
    }
    hex(h)
}

/// Sidik jari v1 persis seperti ditulis v0.5 (termasuk provider terjemahan dan
/// TTS), hanya untuk memvalidasi manifest lama sebelum dimigrasi saat resume.
fn fingerprint_v1(t: &Translation, provider: &str, voice: Option<&str>) -> String {
    let mut h = Sha256::new();
    h.update(1u32.to_le_bytes());
    hash_parts(&mut h, &[&t.source_language, &t.target_language, &t.provider, &t.transcript_fingerprint, provider]);
    hash_voice(&mut h, voice);
    for s in &t.segments {
        h.update(s.id.to_le_bytes());
        h.update(s.start.to_bits().to_le_bytes());
        h.update(s.end.to_bits().to_le_bytes());
        h.update([match s.status { SegmentStatus::Pending => 0u8, SegmentStatus::Ok => 1, SegmentStatus::Failed => 2 }]);
        match &s.translation {
            Some(x) => {
                h.update([1u8]);
                hash_parts(&mut h, &[x]);
            }
            None => h.update([0u8]),
        }
    }
    hex(h)
}

/// Batas atas jenis kepala berkas (lihat `Dubbing::provider_kind`).
fn header_kind(refs: &[ProviderRef]) -> ProviderKind {
    if refs.iter().any(ProviderRef::is_mock) {
        ProviderKind::Mock
    } else if refs.iter().any(|r| r.kind == Some(ProviderKind::Remote)) {
        ProviderKind::Remote
    } else {
        ProviderKind::Local
    }
}

/// Durasi media untuk slot dan trek: ffprobe saat upload, selain itu durasi transkrip/segmen terakhir.
pub fn media_duration(rec: &MediaRecord, t: &Transcript) -> Option<f64> {
    let valid = |d: f64| (d.is_finite() && d > 0.0).then_some(d);
    rec.info.duration_secs.and_then(valid).or_else(|| t.duration.and_then(valid)).or_else(|| valid(t.segments.iter().map(|s| s.end).fold(0.0, f64::max)))
}

impl Dubbing {
    pub fn new(video_id: Uuid, t: &Translation, duration: f64, provider: &TtsProviderInfo, voice: Option<&str>, now: u64) -> Self {
        Self::new_with_providers(video_id, t, duration, vec![ProviderRef::new(&provider.id, &provider.name, provider.kind)], voice, now)
    }

    pub fn new_with_providers(video_id: Uuid, t: &Translation, duration: f64, providers: Vec<ProviderRef>, voice: Option<&str>, now: u64) -> Self {
        let starts: Vec<f64> = t.segments.iter().map(|s| s.start).collect();
        let segments = t
            .segments
            .iter()
            .zip(audiosync::slots(&starts, duration))
            .map(|(s, slot)| {
                let text = usable_translation(s).map(str::to_string);
                DubbedSegment {
                    id: s.id,
                    video_id,
                    start: s.start,
                    end: s.end,
                    slot_start: slot.start,
                    slot_end: slot.end,
                    text: s.text.clone(),
                    status: if text.is_some() { DubbedSegmentStatus::Pending } else { DubbedSegmentStatus::Skipped },
                    error: text.is_none().then(|| "Segmen belum memiliki terjemahan yang valid; segmen ini dilewati dan memakai subtitle saja.".to_string()),
                    translation: text,
                    audio_file: None,
                    audio_duration_secs: None,
                    tempo: None,
                    provider: None,
                }
            })
            .collect();
        Dubbing {
            schema_version: SCHEMA_VERSION,
            video_id,
            source_language: t.source_language.clone(),
            target_language: t.target_language.clone(),
            provider: providers.first().map(|p| p.id.clone()).unwrap_or_default(),
            provider_kind: header_kind(&providers),
            providers,
            voice: voice.map(str::to_string),
            fingerprint: fingerprint(t, voice),
            created_at: now,
            updated_at: now,
            track_file: None,
            track_duration_secs: None,
            segments,
        }
    }

    pub fn effective_refs(&self) -> Vec<ProviderRef> {
        if self.schema_version == 1 {
            vec![ProviderRef { id: self.provider.clone(), name: self.provider.clone(), kind: Some(self.provider_kind) }]
        } else {
            self.providers.clone()
        }
    }

    /// Konsistensi objektif manifest (skema 1 atau 2) terhadap terjemahan segar
    /// dan durasi media, tanpa mencocokkan konfigurasi sekarang.
    ///
    /// Sidik jari saja tidak cukup (ia dihitung dari terjemahan, jadi manifest yang segmennya
    /// diubah sendiri tetap lolos — cacat yang sama seperti terjemahan v0.4 sebelum diperbaiki):
    /// kepala berkas, tiap segmen (id, video, waktu, teks asli, teks terjemahan, slot hasil
    /// hitung ulang, provider anggota kepala berkas), dan konsistensi status/berkas/tempo
    /// ikut divalidasi. V1 divalidasi dengan sidik jari v1-nya sendiri.
    pub fn matches_translation(&self, t: &Translation, duration: f64) -> bool {
        let refs = self.effective_refs();
        let fingerprint_ok = match self.schema_version {
            1 => self.providers.is_empty() && self.fingerprint == fingerprint_v1(t, &self.provider, self.voice.as_deref()),
            2 => self.fingerprint == fingerprint(t, self.voice.as_deref()) && self.provider_kind == header_kind(&refs),
            _ => false,
        };
        if !fingerprint_ok
            || !providers::valid_refs(&refs)
            || refs[0].id != self.provider
            || self.video_id != t.video_id
            || self.source_language != t.source_language
            || self.target_language != t.target_language
            || self.segments.len() != t.segments.len()
            || self.track_file.is_some() != self.track_duration_secs.is_some()
            || self.track_file.as_deref().map(|f| f != format!("dubbing.{}.m4a", self.target_language)).unwrap_or(false)
            || self.track_duration_secs.map(|d| !d.is_finite() || d <= 0.0).unwrap_or(false)
        {
            return false;
        }
        let starts: Vec<f64> = t.segments.iter().map(|s| s.start).collect();
        self.segments.iter().zip(&t.segments).zip(audiosync::slots(&starts, duration)).all(|((s, o), slot)| {
            let usable = usable_translation(o);
            let audio_ok = s.audio_file.as_deref().map(|n| valid_segment_file(n, s.id)).unwrap_or(false)
                && s.audio_duration_secs.map(|d| d.is_finite() && d > 0.0).unwrap_or(false);
            let no_audio = s.audio_file.is_none() && s.audio_duration_secs.is_none() && s.tempo.is_none();
            let status_ok = match s.status {
                DubbedSegmentStatus::Ok => usable.is_some() && audio_ok && s.tempo.map(|x| (1.0..=audiosync::MAX_TEMPO).contains(&x)).unwrap_or(false),
                DubbedSegmentStatus::Unsyncable => usable.is_some() && audio_ok && s.tempo.is_none(),
                DubbedSegmentStatus::Pending | DubbedSegmentStatus::Failed => usable.is_some() && no_audio,
                DubbedSegmentStatus::Skipped => usable.is_none() && no_audio,
            };
            let provider_ok = if self.schema_version == 1 {
                s.provider.is_none()
            } else {
                s.provider.as_deref().map(|p| refs.iter().any(|r| r.id == p)).unwrap_or(true)
                    && match s.status {
                        DubbedSegmentStatus::Ok | DubbedSegmentStatus::Unsyncable => s.provider.is_some(),
                        DubbedSegmentStatus::Pending | DubbedSegmentStatus::Skipped => s.provider.is_none(),
                        DubbedSegmentStatus::Failed => true,
                    }
            };
            s.id == o.id
                && s.video_id == self.video_id
                && s.start == o.start
                && s.end == o.end
                && s.text == o.text
                && s.translation.as_deref() == usable
                && s.slot_start == slot.start
                && s.slot_end == slot.end
                && status_ok
                && provider_ok
        })
    }

    /// Jalur lama: manifest untuk provider utama dan suara ini persis.
    pub fn is_valid_for(&self, t: &Translation, duration: f64, provider: &str, voice: Option<&str>) -> bool {
        self.provider == provider && self.voice.as_deref() == voice && self.matches_translation(t, duration)
    }

    /// Apakah manifest boleh dilanjutkan/diakui rantai sekarang: isi terjemahan
    /// dan suara sama, mock tidak campur nyata. Rantai yang berubah tidak
    /// membuang audio yang sah.
    pub fn is_reusable_for(&self, t: &Translation, duration: f64, current: &[ProviderRef], voice: Option<&str>) -> bool {
        self.voice.as_deref() == voice && self.matches_translation(t, duration) && providers::same_mockness(&self.effective_refs(), current)
    }

    /// Migrasi saat resume: v1 mendapat provider segmen dari kepala berkasnya
    /// (yang memang satu-satunya provider saat itu) dan sidik jari v2; rantai
    /// sekarang menjadi utama dan provenans lama tetap dicatat.
    pub fn prepare_resume(&mut self, current: &[ProviderRef], t: &Translation) {
        if self.schema_version == 1 {
            let old = self.provider.clone();
            for s in &mut self.segments {
                if matches!(s.status, DubbedSegmentStatus::Ok | DubbedSegmentStatus::Unsyncable | DubbedSegmentStatus::Failed) {
                    s.provider = Some(old.clone());
                }
            }
        }
        self.providers = providers::merge_refs(current, &self.effective_refs());
        self.provider = self.providers[0].id.clone();
        self.provider_kind = header_kind(&self.providers);
        self.schema_version = SCHEMA_VERSION;
        self.fingerprint = fingerprint(t, self.voice.as_deref());
    }

    pub fn count(&self, st: DubbedSegmentStatus) -> u32 {
        self.segments.iter().filter(|s| s.status == st).count() as u32
    }

    /// Tidak ada lagi yang perlu disintesis. `unsyncable`/`skipped` adalah hasil akhir, bukan kegagalan.
    pub fn is_finished(&self) -> bool {
        self.count(DubbedSegmentStatus::Pending) == 0 && self.count(DubbedSegmentStatus::Failed) == 0
    }

    pub fn info(&self) -> DubbingInfo {
        DubbingInfo {
            target_language: self.target_language.clone(),
            provider: self.provider.clone(),
            providers: self.effective_refs(),
            provider_kind: self.provider_kind,
            voice: self.voice.clone(),
            segment_count: self.segments.len() as u32,
            dubbed_count: self.count(DubbedSegmentStatus::Ok),
            failed_count: self.count(DubbedSegmentStatus::Failed),
            unsyncable_count: self.count(DubbedSegmentStatus::Unsyncable),
            skipped_count: self.count(DubbedSegmentStatus::Skipped),
            pending_count: self.count(DubbedSegmentStatus::Pending),
            has_track: self.track_file.is_some(),
            track_duration_secs: self.track_duration_secs,
            updated_at: self.updated_at,
        }
    }
}

fn fail(m: impl Into<String>) -> RunError {
    RunError::Failed(m.into())
}

/// Simpan manifest DAN ringkasan metadata, juga untuk hasil parsial/dibatalkan.
async fn persist(st: &SharedState, dub: &mut Dubbing) -> Result<(), RunError> {
    dub.updated_at = crate::db::now_secs();
    st.storage.save_dubbing(dub).await.map_err(|e| fail(e.to_string()))?;
    let info = dub.info();
    let updated = st
        .storage
        .update_record(dub.video_id, |r| {
            r.dubbings.retain(|x| x.target_language != info.target_language);
            r.dubbings.push(info.clone());
        })
        .await;
    if !matches!(updated, Ok(Some(_))) {
        let _ = st.storage.delete_dubbing(dub.video_id, &dub.target_language).await; // media dihapus saat job berjalan
        return Err(fail("Media tidak ditemukan"));
    }
    Ok(())
}

/// Path audio segmen hanya bila nama di manifest persis pola yang kita tulis sendiri
/// (manifest di disk tidak boleh menunjuk ke luar folder dubbing).
fn valid_segment_file(name: &str, id: u32) -> bool {
    AUDIO_EXTENSIONS.iter().any(|e| name == format!("seg-{id}.{e}"))
}

fn segment_path(st: &SharedState, dub: &Dubbing, seg: &DubbedSegment) -> Option<PathBuf> {
    let name = seg.audio_file.as_deref()?;
    if !valid_segment_file(name, seg.id) {
        return None;
    }
    st.storage.dubbing_segment_dir(dub.video_id, &dub.target_language).ok().map(|d| d.join(name))
}

fn mark_failed(seg: &mut DubbedSegment, error: String) {
    seg.status = DubbedSegmentStatus::Failed;
    seg.error = Some(error);
    seg.audio_file = None;
    seg.audio_duration_secs = None;
    seg.tempo = None;
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let media_id = job.media_id.ok_or_else(|| fail("Job tanpa media"))?;
    let params = job.params.as_ref();
    let Some(target) = params.and_then(|p| p["target"].as_str()).map(str::to_string) else {
        return Err(fail("Parameter job dubbing tidak lengkap"));
    };
    let voice = params.and_then(|p| p["voice"].as_str()).map(str::to_string);
    let engine: &TtsEngine = st.tts.as_ref().ok_or_else(|| fail("Provider TTS tidak dikonfigurasi (GENVORA_TTS_PROVIDER)."))?;
    let rec = st.storage.get_record(media_id).await.map_err(|e| fail(e.to_string()))?.ok_or_else(|| fail("Media tidak ditemukan"))?;

    // Saklar bisa dimatikan setelah job masuk antrean: hormati saklar saat job benar-benar mulai.
    let eff = st.effective_for(&rec).await;
    if !eff.options.translation_enabled {
        return Err(fail("Terjemahan dimatikan untuk video ini, jadi dubbing tidak dijalankan. Nyalakan lagi lalu klik Coba lagi."));
    }
    if !eff.options.dubbing_enabled {
        return Err(fail("Dubbing dimatikan untuk video ini. Nyalakan lagi lalu klik Coba lagi."));
    }
    engine.check(&target, voice.as_deref()).map_err(fail)?;
    let transcript = st.storage.load_transcript(media_id).await.map_err(|e| fail(e.to_string()))?.ok_or_else(|| fail("Transkrip belum tersedia. Buat transkrip dan terjemahan terlebih dahulu."))?;
    let translation = st.storage.load_translation(media_id, &target).await.map_err(|e| fail(e.to_string()))?.ok_or_else(|| fail("Terjemahan belum tersedia. Buat terjemahan terlebih dahulu."))?;
    if !translation.matches_transcript(media_id, &transcript, &target) {
        return Err(fail("Terjemahan sudah basi (transkrip berubah). Buat ulang terjemahan sebelum dubbing."));
    }
    if !translation.segments.iter().any(|s| usable_translation(s).is_some()) {
        return Err(fail("Tidak ada segmen terjemahan yang valid untuk didubbing."));
    }
    let duration = media_duration(&rec, &transcript).ok_or_else(|| fail("Durasi media tidak diketahui, jadi trek dubbing tidak dapat disinkronkan."))?;

    let current = engine.refs();
    // Lanjutkan manifest yang masih berlaku (v1 dimigrasi di sini); selain itu
    // mulai baru (cache tidak lintas isi terjemahan/suara/mock-nyata).
    let mut dub = match st.storage.load_dubbing(media_id, &target).await.map_err(|e| fail(e.to_string()))? {
        Some(mut d) if d.is_reusable_for(&translation, duration, &current, voice.as_deref()) => {
            d.prepare_resume(&current, &translation);
            d
        }
        _ => Dubbing::new_with_providers(media_id, &translation, duration, current, voice.as_deref(), crate::db::now_secs()),
    };
    // Segmen `ok` yang berkas audionya hilang/kosong bukan cache yang valid.
    for i in 0..dub.segments.len() {
        if dub.segments[i].status == DubbedSegmentStatus::Ok {
            let ok = match segment_path(st, &dub, &dub.segments[i]) {
                Some(p) => tokio::fs::metadata(&p).await.map(|m| m.len() > 0).unwrap_or(false),
                None => false,
            };
            if !ok {
                let seg = &mut dub.segments[i];
                seg.status = DubbedSegmentStatus::Pending;
                seg.error = None;
                seg.audio_file = None;
                seg.audio_duration_secs = None;
                seg.tempo = None;
                seg.provider = None;
            }
        }
    }

    let seg_dir = st.storage.dubbing_segment_dir(media_id, &target).map_err(|e| fail(e.to_string()))?;
    tokio::fs::create_dir_all(&seg_dir).await.map_err(|e| fail(e.to_string()))?;
    let todo: Vec<usize> = dub.segments.iter().enumerate().filter(|(_, s)| matches!(s.status, DubbedSegmentStatus::Pending | DubbedSegmentStatus::Failed)).map(|(i, _)| i).collect();
    let total = dub.segments.len().max(1) as f64;
    let mut done = (dub.segments.len() - todo.len()) as f64;
    st.jobs.set_progress(job.id, SYNTHESIS_SPAN * done / total).await;

    let eligible = engine.eligible(&target, voice.as_deref());
    let session = ProviderSession::new(Capability::Tts, job.id, media_id, st.db.clone());
    let mut last_error: Option<String> = None;
    let mut since_save = 0usize;
    let mut unattempted = 0usize;

    for i in todo {
        if cancel.is_cancelled() {
            persist(st, &mut dub).await?;
            return Err(RunError::Cancelled);
        }
        let text = dub.segments[i].translation.clone().unwrap_or_default();
        let seg_id = dub.segments[i].id;
        let old_file = segment_path(st, &dub, &dub.segments[i]);
        // Satu segmen menuruni rantai: retry/circuit/riwayat di engine, ffprobe
        // termasuk percobaan yang sama, dan hanya audio yang lolos ffprobe yang
        // berhenti di provider itu. `unsyncable` ditentukan sesudahnya dan
        // TIDAK fallback: audionya sah, hanya tidak muat.
        let mut outcome: Option<Result<(String, f64, String), (String, Option<String>)>> = None;
        let mut attempted = false;
        let mut circuit_blocked = false;
        let mut failure: Option<(String, Option<String>)> = None;
        for &node_index in &eligible {
            let provider_id = engine.nodes()[node_index].info().id.clone();
            let dir = seg_dir.clone();
            let validate = move |audio: crate::tts::SynthesizedAudio| {
                let dir = dir.clone();
                Box::pin(async move {
                    let name = format!("seg-{seg_id}.{}", audio.extension);
                    let (tmp, path) = (dir.join(format!("seg-{seg_id}.tmp")), dir.join(&name));
                    let written = async {
                        tokio::fs::write(&tmp, &audio.bytes).await.map_err(|e| e.to_string())?;
                        tokio::fs::rename(&tmp, &path).await.map_err(|e| e.to_string())
                    }
                    .await;
                    match written {
                        Err(e) => {
                            let _ = tokio::fs::remove_file(&tmp).await;
                            Err(AudioValidationError::Local(format!("Audio segmen tidak dapat disimpan: {e}")))
                        }
                        Ok(()) => match media::probe_duration(&path).await {
                            Ok(secs) => Ok((name, secs)),
                            Err(e) => {
                                let _ = tokio::fs::remove_file(&path).await;
                                Err(AudioValidationError::Invalid(format!("audio dari provider TTS tidak valid: {e}")))
                            }
                        },
                    }
                }) as crate::translation::BoxFuture<'static, Result<(String, f64), AudioValidationError>>
            };
            match engine.call_validated(&session, node_index, &text, &target, voice.as_deref(), &cancel, validate).await {
                CallResult::Cancelled => {
                    persist(st, &mut dub).await?;
                    return Err(RunError::Cancelled);
                }
                CallResult::CircuitOpen => circuit_blocked = true,
                CallResult::Done(Ok((name, secs))) => {
                    outcome = Some(Ok((name, secs, provider_id)));
                    break;
                }
                CallResult::Done(Err(TtsCallError::Local(m))) => {
                    // Disk lokal, bukan provider: fallback tidak akan menolong.
                    outcome = Some(Err((m, Some(provider_id))));
                    break;
                }
                CallResult::Done(Err(TtsCallError::Provider(e))) => {
                    attempted = true;
                    failure = Some((e.to_string(), Some(provider_id)));
                }
            }
        }
        let outcome = outcome.or_else(|| {
            if attempted {
                failure.map(Err)
            } else if circuit_blocked {
                None // belum dicoba: status lama tidak disentuh
            } else {
                Some(Err(("Tidak ada provider TTS yang dapat melayani segmen ini.".into(), None)))
            }
        });
        let Some(outcome) = outcome else {
            unattempted += 1;
            continue;
        };
        match outcome {
            Ok((name, secs, provider_id)) => {
                if let Some(old) = old_file.filter(|p| p.file_name().map(|n| n != name.as_str()).unwrap_or(false)) {
                    let _ = tokio::fs::remove_file(old).await; // ekstensi berubah: jangan tinggalkan berkas lama
                }
                let seg = &mut dub.segments[i];
                seg.audio_file = Some(name);
                seg.audio_duration_secs = Some(secs);
                seg.provider = Some(provider_id);
                match audiosync::plan(Slot { start: seg.slot_start, end: seg.slot_end }, secs) {
                    SyncPlan::Fit { tempo, .. } => {
                        seg.status = DubbedSegmentStatus::Ok;
                        seg.error = None;
                        seg.tempo = Some(tempo);
                    }
                    SyncPlan::Unsyncable { reason } => {
                        seg.status = DubbedSegmentStatus::Unsyncable;
                        seg.error = Some(reason);
                        seg.tempo = None;
                    }
                }
            }
            Err((e, provider_id)) => {
                if let Some(old) = old_file {
                    let _ = tokio::fs::remove_file(old).await;
                }
                last_error = Some(e.clone());
                dub.segments[i].provider = provider_id;
                mark_failed(&mut dub.segments[i], e);
            }
        }
        done += 1.0;
        st.jobs.set_progress(job.id, SYNTHESIS_SPAN * (done / total).min(1.0)).await;
        since_save += 1;
        if since_save >= SAVE_EVERY_SEGMENTS {
            persist(st, &mut dub).await?;
            since_save = 0;
        }
    }
    let aborted = unattempted > 0;

    // Trek dibangun dari segmen yang berhasil walau ada yang gagal; tanpa segmen berhasil tidak ada trek.
    if dub.count(DubbedSegmentStatus::Ok) > 0 {
        if let Err(e) = build_track(st, job, &mut dub, duration, &cancel).await {
            persist(st, &mut dub).await?; // status segmen tetap tersimpan walau encode gagal/dibatalkan
            return Err(e);
        }
    } else if let Some(track) = st.storage.dubbing_track_path(media_id, &target).ok() {
        let _ = tokio::fs::remove_file(track).await; // trek lama tidak lagi mewakili manifest ini
        dub.track_file = None;
        dub.track_duration_secs = None;
    }
    persist(st, &mut dub).await?;

    let (failed, pending) = (dub.count(DubbedSegmentStatus::Failed), dub.count(DubbedSegmentStatus::Pending));
    if aborted {
        return Err(fail(format!(
            "Dubbing dihentikan karena provider TTS gagal berturut-turut. {} segmen sudah didubbing dan disimpan{}; klik Coba lagi untuk melanjutkan. {}",
            dub.count(DubbedSegmentStatus::Ok),
            if dub.track_file.is_some() { " (termasuk trek parsial)" } else { "" },
            last_error.unwrap_or_default()
        )));
    }
    if failed > 0 || pending > 0 {
        let sample = dub.segments.iter().find(|s| s.status == DubbedSegmentStatus::Failed).and_then(|s| s.error.clone()).unwrap_or_default();
        return Err(fail(format!(
            "{failed} dari {} segmen gagal didubbing. Hasil yang valid sudah disimpan{}; klik Coba lagi untuk mengulang yang gagal. {sample}",
            dub.segments.len(),
            if dub.track_file.is_some() { " (termasuk trek parsial)" } else { "" }
        )));
    }
    Ok(())
}

/// Hening ditulis mengalir dalam potongan tetap: RAM tidak sebanding durasi
/// (hening awal media berjam-jam dulu berarti ratusan MB vec sampel + salinannya).
async fn write_silence(path: &Path, secs: f64) -> Result<(), RunError> {
    use tokio::io::AsyncWriteExt;
    let samples = (secs.max(0.0) * TRACK_SAMPLE_RATE as f64).round() as u64;
    let data_len = u32::try_from(samples.saturating_mul(2)).map_err(|_| fail("Slot hening terlalu panjang untuk WAV"))?;
    let mut file = tokio::fs::File::create(path).await.map_err(|e| fail(e.to_string()))?;
    file.write_all(&pcm_wav_header(TRACK_SAMPLE_RATE, data_len)).await.map_err(|e| fail(e.to_string()))?;
    let zeros = [0u8; 64 * 1024];
    let mut left = data_len as u64;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        file.write_all(&zeros[..n]).await.map_err(|e| fail(e.to_string()))?;
        left -= n as u64;
    }
    file.flush().await.map_err(|e| fail(e.to_string()))
}

/// Argumen normalisasi satu segmen: tempo hasil sinkronisasi, lalu hening sampai slot penuh.
/// `atrim` hanya menegakkan panjang slot (audio yang tidak muat sudah `unsyncable`, tidak sampai sini).
pub fn normalize_args(input: &Path, output: &Path, tempo: f64, slot_secs: f64) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let filter = format!("aresample={TRACK_SAMPLE_RATE},atempo={tempo:.6},apad,atrim=0:{slot_secs:.6},asetpts=N/SR/TB");
    let mut a: Vec<String> = ["-nostdin", "-v", "error", "-y", "-protocol_whitelist", "file", "-i"].iter().map(|x| x.to_string()).collect();
    a.push(s(input));
    a.extend(["-vn", "-sn", "-dn", "-af", &filter, "-ac", "1", "-ar", &TRACK_SAMPLE_RATE.to_string(), "-c:a", "pcm_s16le", "-progress", "pipe:1", "-nostats", "-f", "wav"].iter().map(|x| x.to_string()));
    a.push(s(output));
    a
}

pub fn concat_args(list: &Path, output: &Path) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let mut a: Vec<String> = ["-nostdin", "-v", "error", "-y", "-protocol_whitelist", "file,concat", "-f", "concat", "-safe", "0", "-i"].iter().map(|x| x.to_string()).collect();
    a.push(s(list));
    a.extend(["-vn", "-c:a", "aac", "-b:a", "128k", "-ac", "1", "-ar", &TRACK_SAMPLE_RATE.to_string(), "-movflags", "+faststart", "-progress", "pipe:1", "-nostats", "-f", "mp4"].iter().map(|x| x.to_string()));
    a.push(s(output));
    a
}

/// Menyusun trek m4a: hening awal, tiap slot (audio ternormalisasi atau hening), concat, encode AAC,
/// lalu verifikasi durasi dengan ffprobe. Berkas sementara selalu dibersihkan; media asli tidak disentuh.
async fn build_track(st: &SharedState, job: &Job, dub: &mut Dubbing, duration: f64, cancel: &CancellationToken) -> Result<(), RunError> {
    let dir = st.storage.audio_dir(dub.video_id).join(format!(".dubbing.{}.tmp-{}", dub.target_language, job.id));
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::create_dir_all(&dir).await.map_err(|e| fail(e.to_string()))?;
    let result = build_track_in(st, job, dub, duration, cancel, &dir).await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    result
}

async fn build_track_in(st: &SharedState, job: &Job, dub: &mut Dubbing, duration: f64, cancel: &CancellationToken, dir: &Path) -> Result<(), RunError> {
    let mut pieces: Vec<String> = Vec::new();
    let piece = |pieces: &mut Vec<String>| {
        let name = format!("piece-{:06}.wav", pieces.len());
        pieces.push(name.clone());
        dir.join(name)
    };
    if let Some(first) = dub.segments.first() {
        if first.slot_start > 0.0 {
            let p = piece(&mut pieces);
            write_silence(&p, first.slot_start).await?;
        }
    }
    let total = dub.segments.len().max(1) as f64;
    for i in 0..dub.segments.len() {
        if cancel.is_cancelled() {
            return Err(RunError::Cancelled);
        }
        let slot_secs = (dub.segments[i].slot_end - dub.segments[i].slot_start).max(0.0);
        if slot_secs > 0.0 {
            let out = piece(&mut pieces);
            let input = (dub.segments[i].status == DubbedSegmentStatus::Ok).then(|| segment_path(st, dub, &dub.segments[i])).flatten();
            match input {
                Some(input) if tokio::fs::metadata(&input).await.map(|m| m.len() > 0).unwrap_or(false) => {
                    let tempo = dub.segments[i].tempo.unwrap_or(1.0).clamp(1.0, audiosync::MAX_TEMPO);
                    match run_ffmpeg(st, job.id, normalize_args(&input, &out, tempo, slot_secs), slot_secs, cancel, (SYNTHESIS_SPAN + 0.10 * i as f64 / total, SYNTHESIS_SPAN + 0.10 * (i + 1) as f64 / total), &out).await {
                        Ok(()) => {}
                        Err(RunError::Cancelled) => return Err(RunError::Cancelled),
                        Err(RunError::Failed(e)) => {
                            // Audio lolos ffprobe tetapi tidak dapat didekode: gagal per segmen, bukan seluruh trek.
                            mark_failed(&mut dub.segments[i], format!("Audio segmen tidak dapat dinormalisasi: {e}"));
                            write_silence(&out, slot_secs).await?;
                        }
                    }
                }
                _ => {
                    if dub.segments[i].status == DubbedSegmentStatus::Ok {
                        mark_failed(&mut dub.segments[i], "Berkas audio segmen hilang sebelum trek dibuat.".into());
                    }
                    write_silence(&out, slot_secs).await?; // failed/pending/unsyncable/skipped = hening di slotnya
                }
            }
        }
        st.jobs.set_progress(job.id, SYNTHESIS_SPAN + 0.10 * (i + 1) as f64 / total).await;
    }
    if pieces.is_empty() {
        return Err(fail("Tidak ada slot waktu untuk trek dubbing."));
    }
    let list = dir.join("concat.txt");
    let body: String = pieces.iter().map(|p| format!("file '{p}'\n")).collect();
    tokio::fs::write(&list, body).await.map_err(|e| fail(e.to_string()))?;
    let tmp = dir.join("track.m4a");
    run_ffmpeg(st, job.id, concat_args(&list, &tmp), duration, cancel, (0.95, 0.99), &tmp).await?;
    let track_duration = media::probe_duration(&tmp).await.map_err(fail)?;
    if (track_duration - duration).abs() > TRACK_DURATION_TOLERANCE {
        return Err(fail(format!("Durasi trek dubbing ({track_duration:.2} detik) tidak cocok dengan durasi media ({duration:.2} detik); trek tidak dipakai.")));
    }
    let final_path = st.storage.dubbing_track_path(dub.video_id, &dub.target_language).map_err(|e| fail(e.to_string()))?;
    tokio::fs::rename(&tmp, &final_path).await.map_err(|e| fail(e.to_string()))?;
    dub.track_file = final_path.file_name().map(|n| n.to_string_lossy().to_string());
    dub.track_duration_secs = Some(track_duration);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Segment;

    fn translation() -> Translation {
        let t = Transcript {
            language: "en".into(),
            language_probability: None,
            duration: Some(9.0),
            engine: "fake".into(),
            model: "tiny".into(),
            created_at: 1,
            segments: vec![
                Segment { id: 0, start: 0.0, end: 3.0, text: "Hello".into() },
                Segment { id: 1, start: 3.0, end: 6.0, text: "Second".into() },
                Segment { id: 2, start: 6.0, end: 9.0, text: "Third".into() },
            ],
        };
        let mut tr = Translation::new(Uuid::nil(), &t, "en", "id", "mock", 1);
        tr.segments[0].translation = Some("Halo".into());
        tr.segments[0].status = SegmentStatus::Ok;
        tr.segments[1].status = SegmentStatus::Failed;
        tr.segments[2].translation = Some("Ketiga".into());
        tr.segments[2].status = SegmentStatus::Ok;
        tr
    }

    #[test]
    fn manifest_skips_untranslated_segments_and_keeps_timestamps() {
        let tr = translation();
        let info = crate::tts::mock::MockTtsProvider::new();
        use crate::tts::TtsProvider;
        let d = Dubbing::new(Uuid::nil(), &tr, 9.0, info.info(), None, 5);
        let st: Vec<_> = d.segments.iter().map(|s| s.status).collect();
        assert_eq!(st, vec![DubbedSegmentStatus::Pending, DubbedSegmentStatus::Skipped, DubbedSegmentStatus::Pending]);
        assert_eq!((d.segments[1].start, d.segments[1].end, d.segments[1].text.as_str()), (3.0, 6.0, "Second"));
        assert!(d.segments[1].error.as_deref().unwrap().contains("subtitle"));
        assert_eq!((d.segments[2].slot_start, d.segments[2].slot_end), (6.0, 9.0));
        assert_eq!(d.provider_kind, ProviderKind::Mock);
        assert!(!d.is_finished());
        let i = d.info();
        assert_eq!((i.segment_count, i.skipped_count, i.pending_count, i.has_track), (3, 1, 2, false));
    }

    #[test]
    fn fingerprint_v2_covers_content_and_voice_but_not_providers_or_chain() {
        let tr = translation();
        let base = fingerprint(&tr, None);
        assert_eq!(base, fingerprint(&tr, None));
        // Kepala/segmen provider terjemahan dan rantai TTS bukan isi: menambah
        // cadangan tidak boleh membuang dubbing yang sah.
        let mut reheaded = tr.clone();
        reheaded.provider = "nllb".into();
        reheaded.providers = vec![ProviderRef::new("nllb", "NLLB", ProviderKind::Local), ProviderRef::new("hymt3", "Hy", ProviderKind::Local)];
        reheaded.segments[0].provider = "hymt3".into();
        assert_eq!(base, fingerprint(&reheaded, None));
        assert_ne!(base, fingerprint(&tr, Some("mock-tone")), "suara lain");
        let mut changed = tr.clone();
        changed.segments[1].translation = Some("Kedua".into());
        changed.segments[1].status = SegmentStatus::Ok;
        assert_ne!(base, fingerprint(&changed, None), "segmen gagal yang kemudian berhasil mengubah sidik jari");
        let mut retimed = tr.clone();
        retimed.segments[0].end = 2.5;
        assert_ne!(base, fingerprint(&retimed, None));
        let mut reworded = tr.clone();
        reworded.segments[0].text = "Hello!".into();
        assert_ne!(base, fingerprint(&reworded, None), "teks asli ikut dihitung");
    }

    #[test]
    fn tampered_manifest_is_rejected_even_with_a_matching_fingerprint() {
        use crate::tts::TtsProvider;
        let tr = translation();
        let provider = crate::tts::mock::MockTtsProvider::new();
        let mut d = Dubbing::new(Uuid::nil(), &tr, 9.0, provider.info(), None, 5);
        d.segments[0].status = DubbedSegmentStatus::Ok;
        d.segments[0].audio_file = Some("seg-0.wav".into());
        d.segments[0].audio_duration_secs = Some(1.0);
        d.segments[0].tempo = Some(1.0);
        d.segments[0].provider = Some("mock".into());
        assert!(d.is_valid_for(&tr, 9.0, "mock", None));
        assert!(!d.is_valid_for(&tr, 12.0, "mock", None), "slot tidak cocok dengan durasi media");
        assert!(!d.is_valid_for(&tr, 9.0, "local", None), "utama lain pada jalur lama");
        // Sidik jari tetap sama pada semua mutasi ini (ia dihitung dari terjemahan).
        let mutations: Vec<fn(&mut Dubbing)> = vec![
            |d| d.video_id = Uuid::new_v4(),
            |d| d.source_language = "ja".into(),
            |d| d.segments[0].text = "diubah".into(),
            |d| d.segments[0].translation = Some("diubah".into()),
            |d| d.segments[0].slot_end = 99.0,
            |d| d.segments[0].start = 1.0,
            |d| d.segments[0].audio_file = Some("../original.mp4".into()),
            |d| d.segments[0].tempo = Some(2.0),
            |d| d.segments[1].status = DubbedSegmentStatus::Pending,
            |d| d.track_file = Some("dubbing.id.m4a".into()),
            |d| { d.track_file = Some("../original.mp4".into()); d.track_duration_secs = Some(9.0); },
            |d| d.schema_version = 99,
            |d| d.segments[0].provider = Some("asing".into()),
            |d| d.segments[0].provider = None,
            |d| d.segments[2].provider = Some("mock".into()),
            |d| d.providers.push(ProviderRef::new("local", "Local", ProviderKind::Local)),
            |d| d.provider_kind = ProviderKind::Local,
            |d| d.providers.clear(),
        ];
        for (i, m) in mutations.iter().enumerate() {
            let mut x = d.clone();
            m(&mut x);
            assert_eq!(x.fingerprint, d.fingerprint);
            assert!(!x.is_valid_for(&tr, 9.0, "mock", None), "mutasi {i} harus ditolak");
        }
    }

    #[test]
    fn v1_manifest_reads_migrates_on_resume_and_mock_never_mixes_with_real() {
        let tr = translation();
        let local = ProviderRef::new("local", "Local", ProviderKind::Local);
        let local2 = ProviderRef::new("local2", "Local 2", ProviderKind::Remote);
        let mut d = Dubbing::new_with_providers(Uuid::nil(), &tr, 9.0, vec![local.clone()], None, 5);
        d.segments[0].status = DubbedSegmentStatus::Ok;
        d.segments[0].audio_file = Some("seg-0.wav".into());
        d.segments[0].audio_duration_secs = Some(1.0);
        d.segments[0].tempo = Some(1.0);
        // Turunkan persis ke bentuk v0.5: tanpa providers/provider segmen, sidik jari v1.
        d.schema_version = 1;
        d.providers.clear();
        d.fingerprint = fingerprint_v1(&tr, "local", None);
        assert!(d.matches_translation(&tr, 9.0), "v1 tetap dibaca");
        assert_eq!(d.info().providers.len(), 1);
        let json = serde_json::to_value(&d).unwrap();
        let mut old = json.clone();
        old.as_object_mut().unwrap().remove("providers");
        for seg in old["segments"].as_array_mut().unwrap() {
            seg.as_object_mut().unwrap().remove("provider");
        }
        let mut d: Dubbing = serde_json::from_value(old).unwrap();
        assert!(d.matches_translation(&tr, 9.0), "JSON v1 tanpa field baru");

        assert!(d.is_reusable_for(&tr, 9.0, &[local.clone(), local2.clone()], None), "cadangan ditambah");
        assert!(!d.is_reusable_for(&tr, 9.0, &[local.clone()], Some("suara-lain")), "suara berubah");
        assert!(!d.is_reusable_for(&tr, 9.0, &[ProviderRef::new("mock", "Mock", ProviderKind::Mock)], None), "nyata tidak campur mock");
        d.prepare_resume(&[local, local2], &tr);
        assert_eq!(d.schema_version, 2);
        assert_eq!(d.segments[0].provider.as_deref(), Some("local"), "provenans v1 dari kepala berkas");
        assert_eq!(d.segments[2].provider, None, "pending belum punya provider");
        assert_eq!(d.fingerprint, fingerprint(&tr, None));
        assert_eq!(d.provider_kind, ProviderKind::Remote, "batas atas: ada cadangan remote terkonfigurasi");
        assert!(d.matches_translation(&tr, 9.0));
    }

    #[test]
    fn ffmpeg_args_normalize_tempo_and_never_touch_the_original() {
        let a = normalize_args(Path::new("/a/seg-0.wav"), Path::new("/t/piece-000000.wav"), 1.1, 3.0);
        let j = a.join(" ");
        assert!(j.contains("atempo=1.100000") && j.contains("apad") && j.contains("atrim=0:3.000000") && j.contains("pcm_s16le"), "{j}");
        assert!(j.ends_with("/t/piece-000000.wav"));
        let c = concat_args(Path::new("/t/concat.txt"), Path::new("/t/track.m4a")).join(" ");
        assert!(c.contains("-f concat") && c.contains("-c:a aac") && c.ends_with("/t/track.m4a"), "{c}");
    }

    #[tokio::test]
    async fn silence_is_streamed_with_exact_header_and_size() {
        let dir = std::env::temp_dir().join(format!("genvora-silence-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // 90 detik melewati banyak potongan tulis; isinya harus persis WAV hening lama.
        let p = dir.join("hening.wav");
        write_silence(&p, 90.0).await.unwrap();
        let bytes = std::fs::read(&p).unwrap();
        let data = 90 * TRACK_SAMPLE_RATE * 2;
        assert_eq!(bytes.len(), 44 + data as usize);
        assert_eq!(&bytes[..44], crate::tts::mock::pcm_wav_header(TRACK_SAMPLE_RATE, data).as_slice());
        assert!(bytes[44..].iter().all(|b| *b == 0));
        // Pecahan detik dan nol tetap sama seperti pembulatan lama.
        write_silence(&p, 0.0001).await.unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 44 + 5 * 2, "4,8 sampel dibulatkan ke 5");
        write_silence(&p, 0.0).await.unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 44);
        let _ = std::fs::remove_dir_all(dir);
    }
}
