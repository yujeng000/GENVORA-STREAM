//! Job terjemahan (v0.4): transkrip v0.3 -> terjemahan per segmen -> `storage/subtitles/<id>/translation.<lang>.json`.
//!
//! Prinsip: urutan dan timestamp segmen asli tidak pernah diubah; teks asli selalu dipertahankan;
//! kegagalan dicatat per segmen; hasil parsial yang valid disimpan; segmen yang sudah valid tidak
//! diterjemahkan ulang (retry hanya mengerjakan yang gagal/belum).
use crate::{
    jobs::Job,
    options::AUTO,
    transcode::RunError,
    transcript::Transcript,
    translation::{plan_batches, ProviderError, TranslationEngine},
    SharedState,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 1;
const SAVE_EVERY_BATCHES: usize = 5;
const MAX_CONSECUTIVE_PROVIDER_FAILURES: u32 = 3;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SegmentStatus {
    Pending,
    Ok,
    Failed,
}

/// Satu segmen terjemahan. Semua bidang yang diwajibkan v0.4 ada di tiap segmen.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TranslatedSegment {
    pub id: u32,
    pub video_id: Uuid,
    pub start: f64,
    pub end: f64,
    /// Teks asli (tidak pernah dihapus/diubah).
    pub text: String,
    pub translation: Option<String>,
    pub status: SegmentStatus,
    pub error: Option<String>,
    pub source_language: String,
    pub target_language: String,
    pub provider: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Translation {
    pub schema_version: u32,
    pub video_id: Uuid,
    pub source_language: String,
    pub target_language: String,
    pub provider: String,
    /// Sidik jari transkrip sumber. Terjemahan hanya berlaku bila transkrip masih sama persis.
    pub transcript_fingerprint: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub segments: Vec<TranslatedSegment>,
}

/// Ringkasan di metadata media (daftar/pustaka); sumber kebenaran tetap berkas terjemahan.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TranslationInfo {
    pub source_language: String,
    pub target_language: String,
    pub provider: String,
    pub segment_count: u32,
    pub translated_count: u32,
    pub failed_count: u32,
    pub updated_at: u64,
}

/// Sidik jari isi transkrip: bahasa, id, waktu, dan teks tiap segmen.
pub fn fingerprint(t: &Transcript) -> String {
    let mut h = Sha256::new();
    h.update(t.language.as_bytes());
    for s in &t.segments {
        h.update(s.id.to_le_bytes());
        h.update(s.start.to_bits().to_le_bytes());
        h.update(s.end.to_bits().to_le_bytes());
        h.update((s.text.len() as u64).to_le_bytes());
        h.update(s.text.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl Translation {
    pub fn new(video_id: Uuid, t: &Transcript, source: &str, target: &str, provider: &str, now: u64) -> Self {
        let segments = t
            .segments
            .iter()
            .map(|s| {
                let empty = s.text.trim().is_empty();
                TranslatedSegment {
                    id: s.id,
                    video_id,
                    start: s.start,
                    end: s.end,
                    text: s.text.clone(),
                    translation: empty.then(String::new),
                    status: if empty { SegmentStatus::Ok } else { SegmentStatus::Pending },
                    error: None,
                    source_language: source.into(),
                    target_language: target.into(),
                    provider: provider.into(),
                }
            })
            .collect();
        Translation {
            schema_version: SCHEMA_VERSION,
            video_id,
            source_language: source.into(),
            target_language: target.into(),
            provider: provider.into(),
            transcript_fingerprint: fingerprint(t),
            created_at: now,
            updated_at: now,
            segments,
        }
    }

    /// Konsistensi objektif berkas ini terhadap transkrip saat ini: versi skema, video, bahasa
    /// tujuan, sidik jari, dan tiap segmen (id unik, waktu, dan teks asli persis seperti transkrip;
    /// video/bahasa/provider segmen sama dengan kepala berkas). Sidik jari saja tidak cukup, karena
    /// ia dihitung dari transkrip: berkas terjemahan yang segmennya diubah sendiri akan tetap lolos.
    ///
    /// Bahasa sumber dan provider sengaja tidak dicocokkan dengan konfigurasi saat ini di sini:
    /// jalur baca tidak menerima parameter sumber/provider, dan provider bisa saja tidak
    /// dikonfigurasi sama sekali. Menegakkan konfigurasi saat ini akan membuat hasil lama yang sah
    /// hilang hanya karena provider diganti/dimatikan atau pengaturan sumber diubah. Pencocokan
    /// sumber + provider (DECISIONS #27) tetap ditegakkan saat hasil dipakai ulang oleh job,
    /// lewat [`Translation::is_valid_for`].
    pub fn matches_transcript(&self, video_id: Uuid, t: &Transcript, target: &str) -> bool {
        if self.schema_version != SCHEMA_VERSION
            || self.video_id != video_id
            || self.target_language != target
            || self.segments.len() != t.segments.len()
            || self.transcript_fingerprint != fingerprint(t)
        {
            return false;
        }
        let mut ids = std::collections::HashSet::with_capacity(self.segments.len());
        self.segments.iter().zip(&t.segments).all(|(s, o)| {
            ids.insert(s.id)
                && s.id == o.id
                && s.video_id == self.video_id
                && s.start == o.start
                && s.end == o.end
                && s.text == o.text
                && s.source_language == self.source_language
                && s.target_language == self.target_language
                && s.provider == self.provider
        })
    }

    /// Apakah berkas ini masih berlaku untuk transkrip dan parameter ini (cache tidak lintas bahasa/versi).
    pub fn is_valid_for(&self, video_id: Uuid, t: &Transcript, source: &str, target: &str, provider: &str) -> bool {
        self.source_language == source && self.provider == provider && self.matches_transcript(video_id, t, target)
    }

    pub fn count(&self, st: SegmentStatus) -> u32 {
        self.segments.iter().filter(|s| s.status == st).count() as u32
    }

    pub fn is_complete(&self) -> bool {
        self.segments.iter().all(|s| s.status == SegmentStatus::Ok)
    }

    pub fn info(&self) -> TranslationInfo {
        TranslationInfo {
            source_language: self.source_language.clone(),
            target_language: self.target_language.clone(),
            provider: self.provider.clone(),
            segment_count: self.segments.len() as u32,
            translated_count: self.count(SegmentStatus::Ok),
            failed_count: self.count(SegmentStatus::Failed),
            updated_at: self.updated_at,
        }
    }
}

/// Bahasa sumber yang dipakai provider: pengaturan eksplisit, selain itu bahasa transkrip, selain itu `auto`.
pub fn resolve_source(setting: &str, transcript_language: &str) -> String {
    let setting = setting.trim().to_ascii_lowercase();
    if setting != AUTO {
        return setting;
    }
    let tl = transcript_language.trim().to_ascii_lowercase();
    if crate::options::valid_language(&tl) {
        tl
    } else {
        AUTO.into()
    }
}

fn param(job: &Job, key: &str) -> Option<String> {
    job.params.as_ref()?[key].as_str().map(str::to_string)
}

fn fail(m: impl Into<String>) -> RunError {
    RunError::Failed(m.into())
}

fn apply(seg: &mut TranslatedSegment, r: Result<String, String>) {
    match r {
        Ok(t) => {
            seg.translation = Some(t);
            seg.status = SegmentStatus::Ok;
            seg.error = None;
        }
        Err(e) => {
            seg.translation = None;
            seg.status = SegmentStatus::Failed;
            seg.error = Some(e);
        }
    }
}

/// Simpan berkas terjemahan sekaligus ringkasannya di `meta.json`, pada setiap penyimpanan
/// (berkala, pembatalan, dan akhir job), agar ringkasan tidak pernah tertinggal dari berkasnya.
/// Mengembalikan `false` bila medianya sudah tidak ada; berkas yang baru ditulis ikut dibersihkan.
async fn persist(st: &SharedState, tr: &mut Translation) -> Result<bool, RunError> {
    tr.updated_at = crate::db::now_secs();
    st.storage.save_translation(tr).await.map_err(|e| fail(e.to_string()))?;
    let info = tr.info();
    let updated = st
        .storage
        .update_record(tr.video_id, |r| {
            r.translations.retain(|x| x.target_language != info.target_language);
            r.translations.push(info.clone());
        })
        .await
        .map_err(|e| fail(e.to_string()))?;
    if updated.is_none() {
        let _ = st.storage.delete_translation(tr.video_id, &tr.target_language).await; // media dihapus saat job berjalan
        return Ok(false);
    }
    Ok(true)
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let media_id = job.media_id.ok_or_else(|| fail("Job tanpa media"))?;
    let (Some(source), Some(target)) = (param(job, "source"), param(job, "target")) else {
        return Err(fail("Parameter job terjemahan tidak lengkap"));
    };
    let engine: &TranslationEngine = st.translation.as_ref().ok_or_else(|| fail("Provider terjemahan tidak dikonfigurasi (GENVORA_TRANSLATION_PROVIDER)."))?;
    let rec = st.storage.get_record(media_id).await.map_err(|e| fail(e.to_string()))?.ok_or_else(|| fail("Media tidak ditemukan"))?;

    // Terjemahan bisa dimatikan setelah job masuk antrean: hormati saklar saat job benar-benar mulai.
    let eff = st.effective_for(&rec).await;
    if !eff.options.translation_enabled {
        return Err(fail("Terjemahan dimatikan untuk video ini. Nyalakan lagi lalu klik Coba lagi."));
    }
    let transcript = st.storage.load_transcript(media_id).await.map_err(|e| fail(e.to_string()))?.ok_or_else(|| fail("Transkrip belum tersedia. Buat transkrip terlebih dahulu."))?;
    engine.check_languages(&source, &target).map_err(fail)?;
    let provider_id = engine.info().id.clone();

    // Lanjutkan hasil yang masih berlaku (segmen valid tidak diterjemahkan ulang); selain itu mulai baru.
    let mut tr = match st.storage.load_translation(media_id, &target).await.map_err(|e| fail(e.to_string()))? {
        Some(t) if t.is_valid_for(media_id, &transcript, &source, &target, &provider_id) => t,
        _ => Translation::new(media_id, &transcript, &source, &target, &provider_id, crate::db::now_secs()),
    };

    let pending: Vec<usize> = tr.segments.iter().enumerate().filter(|(_, s)| s.status != SegmentStatus::Ok).map(|(i, _)| i).collect();
    let total = tr.segments.len().max(1) as f64;
    let mut done = (tr.segments.len() - pending.len()) as f64;
    let lens: Vec<usize> = pending.iter().map(|&i| tr.segments[i].text.chars().count()).collect();
    let (max_items, max_chars) = (engine.info().max_batch_items, engine.info().max_batch_chars);

    let mut consecutive_failures = 0u32;
    let mut last_provider_error: Option<ProviderError> = None;
    let mut since_save = 0usize;
    let mut aborted = false;

    'batches: for batch in plan_batches(&lens, max_items, max_chars) {
        if cancel.is_cancelled() {
            persist(st, &mut tr).await?;
            return Err(RunError::Cancelled);
        }
        let idxs: Vec<usize> = batch.iter().map(|&b| pending[b]).collect();
        let texts: Vec<String> = idxs.iter().map(|&i| tr.segments[i].text.clone()).collect();

        let res = tokio::select! {
            _ = cancel.cancelled() => { persist(st, &mut tr).await?; return Err(RunError::Cancelled); }
            r = engine.translate_batch(&texts, &source, &target) => r,
        };
        // Progres hanya menghitung segmen yang benar-benar dicoba: isolasi bisa berhenti
        // di tengah batch setelah kegagalan berturut-turut, sisanya tetap "pending".
        let mut attempted = idxs.len();
        match res {
            Ok(items) => {
                consecutive_failures = 0;
                for (&i, r) in idxs.iter().zip(items) {
                    apply(&mut tr.segments[i], r);
                }
            }
            // Kontrak batch dilanggar / ditolak: isolasi segmen yang bermasalah dengan mengirim satu per satu.
            Err(e @ (ProviderError::Invalid(_) | ProviderError::Rejected(_))) if idxs.len() > 1 => {
                last_provider_error = Some(e);
                attempted = 0;
                for &i in &idxs {
                    attempted += 1;
                    let one = [tr.segments[i].text.clone()];
                    let r = tokio::select! {
                        _ = cancel.cancelled() => { persist(st, &mut tr).await?; return Err(RunError::Cancelled); }
                        r = engine.translate_batch(&one, &source, &target) => r,
                    };
                    match r {
                        Ok(mut v) => {
                            consecutive_failures = 0;
                            apply(&mut tr.segments[i], v.pop().unwrap_or_else(|| Err("hasil kosong".into())));
                        }
                        Err(e) => {
                            consecutive_failures += 1;
                            apply(&mut tr.segments[i], Err(e.to_string()));
                            last_provider_error = Some(e);
                            if consecutive_failures >= MAX_CONSECUTIVE_PROVIDER_FAILURES {
                                aborted = true;
                                break;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                consecutive_failures += 1;
                for &i in &idxs {
                    apply(&mut tr.segments[i], Err(e.to_string()));
                }
                last_provider_error = Some(e);
            }
        }
        done += attempted as f64;
        st.jobs.set_progress(job.id, (done / total).min(0.99)).await;
        since_save += 1;
        if since_save >= SAVE_EVERY_BATCHES {
            if !persist(st, &mut tr).await? {
                return Err(fail("Media tidak ditemukan"));
            }
            since_save = 0;
        }
        if aborted || consecutive_failures >= MAX_CONSECUTIVE_PROVIDER_FAILURES {
            aborted = true;
            break 'batches;
        }
    }

    // Segmen yang tak sempat dicoba (job dihentikan karena provider terus gagal) tetap "pending".
    if !persist(st, &mut tr).await? {
        return Err(fail("Media tidak ditemukan"));
    }

    let (failed, pending_left) = (tr.count(SegmentStatus::Failed), tr.count(SegmentStatus::Pending));
    if aborted {
        let why = last_provider_error.map(|e| e.to_string()).unwrap_or_default();
        return Err(fail(format!("Penerjemahan dihentikan karena provider gagal berturut-turut. {} segmen sudah diterjemahkan dan disimpan; klik Coba lagi untuk melanjutkan. {why}", tr.count(SegmentStatus::Ok))));
    }
    if failed > 0 || pending_left > 0 {
        let sample = tr.segments.iter().find_map(|s| s.error.clone()).unwrap_or_default();
        return Err(fail(format!("{failed} dari {} segmen gagal diterjemahkan. Hasil yang valid sudah disimpan; klik Coba lagi untuk mengulang yang gagal. {sample}", tr.segments.len())));
    }
    Ok(())
}
