//! Job terjemahan (v0.4, rantai provider + skema 2 di v0.6): transkrip v0.3 -> terjemahan per segmen -> `storage/subtitles/<id>/translation.<lang>.json`.
//!
//! Prinsip: urutan dan timestamp segmen asli tidak pernah diubah; teks asli selalu dipertahankan;
//! kegagalan dicatat per segmen; hasil parsial yang valid disimpan; segmen yang sudah valid tidak
//! diterjemahkan ulang (retry hanya mengerjakan yang gagal/belum).
use crate::{
    jobs::Job,
    options::AUTO,
    providers::{self, CallResult, Capability, ProviderRef, ProviderSession},
    transcode::RunError,
    transcript::Transcript,
    translation::{plan_batches, ProviderError, TranslationEngine},
    SharedState,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 2;
const SAVE_EVERY_BATCHES: usize = 5;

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
    /// Provider utama rantai saat berkas dibuat/dilanjutkan (field lama).
    pub provider: String,
    /// Skema 2: rantai sekarang lalu provenans lama; provider tiap segmen harus
    /// anggota daftar ini. Berkas v1 tidak punya field ini (daftar kosong).
    #[serde(default)]
    pub providers: Vec<ProviderRef>,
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
    #[serde(default)]
    pub providers: Vec<ProviderRef>,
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
        Self::new_with_providers(video_id, t, source, target, vec![ProviderRef::legacy(provider)], now)
    }

    pub fn new_with_providers(video_id: Uuid, t: &Transcript, source: &str, target: &str, providers: Vec<ProviderRef>, now: u64) -> Self {
        let provider = providers.first().map(|p| p.id.as_str()).unwrap_or("");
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
            providers,
            transcript_fingerprint: fingerprint(t),
            created_at: now,
            updated_at: now,
            segments,
        }
    }

    /// Kepala berkas efektif: skema 2 apa adanya; v1 menjadi satu provenans lama.
    pub fn effective_refs(&self) -> Vec<ProviderRef> {
        if self.schema_version == 1 {
            vec![ProviderRef::legacy(&self.provider)]
        } else {
            self.providers.clone()
        }
    }

    /// Konsistensi objektif berkas ini terhadap transkrip saat ini: versi skema
    /// (1 atau 2), video, bahasa tujuan, sidik jari, kepala provider, dan tiap
    /// segmen (id unik, waktu, teks asli persis, provider anggota kepala berkas,
    /// dan konsistensi status/isi — `ok` tanpa teks tidak pernah sah). Sidik jari
    /// saja tidak cukup, karena ia dihitung dari transkrip: berkas terjemahan yang
    /// segmennya diubah sendiri akan tetap lolos.
    ///
    /// Bahasa sumber dan rantai sengaja tidak dicocokkan dengan konfigurasi saat
    /// ini di sini: jalur baca tidak menerima parameter itu, dan provider bisa saja
    /// tidak dikonfigurasi sama sekali. Hasil lama yang sah tidak boleh hilang hanya
    /// karena provider diganti/dimatikan. Pencocokan sumber + mock/nyata ditegakkan
    /// saat hasil dipakai ulang oleh job, lewat [`Translation::is_reusable_for`].
    pub fn matches_transcript(&self, video_id: Uuid, t: &Transcript, target: &str) -> bool {
        if !matches!(self.schema_version, 1 | 2)
            || self.video_id != video_id
            || self.target_language != target
            || self.segments.len() != t.segments.len()
            || self.transcript_fingerprint != fingerprint(t)
        {
            return false;
        }
        let refs = self.effective_refs();
        if !providers::valid_refs(&refs) || refs[0].id != self.provider || (self.schema_version == 1 && !self.providers.is_empty()) {
            return false;
        }
        let mut ids = std::collections::HashSet::with_capacity(self.segments.len());
        self.segments.iter().zip(&t.segments).all(|(s, o)| {
            let content_ok = match s.status {
                SegmentStatus::Ok if s.text.trim().is_empty() => s.translation.as_deref() == Some(""),
                SegmentStatus::Ok => s.translation.as_deref().map(|x| !x.trim().is_empty()).unwrap_or(false),
                SegmentStatus::Pending | SegmentStatus::Failed => s.translation.is_none(),
            };
            ids.insert(s.id)
                && s.id == o.id
                && s.video_id == self.video_id
                && s.start == o.start
                && s.end == o.end
                && s.text == o.text
                && s.source_language == self.source_language
                && s.target_language == self.target_language
                && refs.iter().any(|r| r.id == s.provider)
                && content_ok
        })
    }

    /// Apakah berkas ini masih berlaku untuk transkrip dan provider utama ini (jalur lama).
    pub fn is_valid_for(&self, video_id: Uuid, t: &Transcript, source: &str, target: &str, provider: &str) -> bool {
        self.source_language == source && self.provider == provider && self.matches_transcript(video_id, t, target)
    }

    /// Apakah hasil ini boleh dilanjutkan/diakui oleh rantai sekarang: transkrip
    /// dan bahasa sumber sama, dan mock tidak campur nyata. Rantai yang berubah
    /// (cadangan ditambah, utama diganti) TIDAK membuang segmen `ok` lama;
    /// provenansnya dipertahankan di kepala berkas.
    pub fn is_reusable_for(&self, video_id: Uuid, t: &Transcript, source: &str, target: &str, current: &[ProviderRef]) -> bool {
        self.source_language == source && self.matches_transcript(video_id, t, target) && providers::same_mockness(&self.effective_refs(), current)
    }

    /// Menyiapkan berkas lama untuk dilanjutkan: naik ke skema 2, utama = rantai
    /// sekarang, provenans lama yang tidak lagi terkonfigurasi tetap dicatat.
    pub fn prepare_resume(&mut self, current: &[ProviderRef]) {
        self.providers = providers::merge_refs(current, &self.effective_refs());
        self.provider = self.providers[0].id.clone();
        self.schema_version = SCHEMA_VERSION;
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
            providers: self.effective_refs(),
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

fn apply(seg: &mut TranslatedSegment, r: Result<String, String>, provider: Option<&str>) {
    if let Some(p) = provider {
        seg.provider = p.into();
    }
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

/// Satu kelompok segmen yang menunggu provider layak ke-`pos` (indeks ke daftar
/// layak, bukan ke rantai). Batch TIDAK direncanakan untuk seluruh job di muka:
/// kelompok dipecah ulang menurut batas provider yang benar-benar akan
/// menerimanya, sehingga cadangan dengan batas lebih kecil menerima sub-batch
/// yang sah dan item invalid hanya menyeret item itu sendiri ke fallback.
#[derive(Clone)]
struct Task {
    indices: Vec<usize>,
    pos: usize,
    /// Sudah ada panggilan terminal untuk segmen ini (batch invalid/rejected
    /// yang diisolasi belum terminal: segmen yang tak sempat diisolasi tetap
    /// belum dicoba, bukan gagal).
    attempted: bool,
    circuit_blocked: bool,
    last_error: Option<String>,
    last_provider: Option<String>,
}

impl Task {
    fn next(&self, indices: Vec<usize>) -> Self {
        Self { indices, pos: self.pos + 1, ..self.clone() }
    }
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
    let current = engine.refs();

    // Lanjutkan hasil yang masih berlaku (segmen valid tidak diterjemahkan ulang,
    // juga bila rantai berubah); selain itu mulai baru.
    let mut tr = match st.storage.load_translation(media_id, &target).await.map_err(|e| fail(e.to_string()))? {
        Some(mut t) if t.is_reusable_for(media_id, &transcript, &source, &target, &current) => {
            t.prepare_resume(&current);
            t
        }
        _ => Translation::new_with_providers(media_id, &transcript, &source, &target, current, crate::db::now_secs()),
    };

    let todo: Vec<usize> = tr.segments.iter().enumerate().filter(|(_, s)| s.status != SegmentStatus::Ok).map(|(i, _)| i).collect();
    let total = tr.segments.len().max(1) as f64;
    // Progres hanya menghitung segmen yang selesai ditentukan (ok/gagal) di job
    // ini ditambah yang sudah ok sebelumnya; yang belum dicoba tidak dihitung.
    let mut done = (tr.segments.len() - todo.len()) as f64;
    let eligible = engine.eligible(&source, &target);
    let session = ProviderSession::new(Capability::Translation, job.id, media_id, st.db.clone());
    let mut stack: Vec<Task> = if todo.is_empty() {
        vec![]
    } else {
        vec![Task { indices: todo, pos: 0, attempted: false, circuit_blocked: false, last_error: None, last_provider: None }]
    };
    let mut last_error: Option<String> = None;
    let mut unattempted = 0usize;
    let mut calls_since_save = 0usize;

    while let Some(task) = stack.pop() {
        if cancel.is_cancelled() {
            persist(st, &mut tr).await?;
            return Err(RunError::Cancelled);
        }
        if task.pos >= eligible.len() {
            if task.attempted || !task.circuit_blocked {
                let error = task.last_error.clone().unwrap_or_else(|| "Tidak ada provider terjemahan yang dapat melayani segmen ini.".into());
                for &i in &task.indices {
                    apply(&mut tr.segments[i], Err(error.clone()), task.last_provider.as_deref());
                }
                done += task.indices.len() as f64;
            } else {
                // Semua provider yang bisa melayaninya sedang terbuka circuit-nya:
                // segmen tidak disentuh (pending tetap pending, gagal lama tetap gagal).
                unattempted += task.indices.len();
            }
            st.jobs.set_progress(job.id, (done / total).min(0.99)).await;
            continue;
        }
        let node_index = eligible[task.pos];
        let node = &engine.nodes()[node_index];
        if session.circuit_open(&node.info().id) {
            let mut t = task.next(task.indices.clone());
            t.circuit_blocked = true;
            stack.push(t);
            continue;
        }
        let (fitting, too_large): (Vec<usize>, Vec<usize>) =
            task.indices.iter().partition(|&&i| node.fits(tr.segments[i].text.chars().count()));
        if !too_large.is_empty() {
            let mut t = task.next(too_large);
            if t.last_error.is_none() {
                t.last_error = Some("Teks segmen melebihi batas semua provider terjemahan yang layak.".into());
            }
            stack.push(t);
        }
        if fitting.is_empty() {
            continue;
        }
        let lens: Vec<usize> = fitting.iter().map(|&i| tr.segments[i].text.chars().count()).collect();
        let batches: Vec<Vec<usize>> = plan_batches(&lens, node.info().max_batch_items, node.info().max_batch_chars)
            .into_iter()
            .map(|b| b.into_iter().map(|x| fitting[x]).collect())
            .collect();
        if batches.len() > 1 {
            for indices in batches.into_iter().rev() {
                stack.push(Task { indices, ..task.clone() });
            }
            continue;
        }
        let indices = fitting;
        let texts: Vec<String> = indices.iter().map(|&i| tr.segments[i].text.clone()).collect();
        let provider_id = node.info().id.clone();
        let result = engine.call_batch(&session, node_index, &texts, &source, &target, &cancel).await;
        calls_since_save += 1;
        match result {
            CallResult::Cancelled => {
                persist(st, &mut tr).await?;
                return Err(RunError::Cancelled);
            }
            CallResult::CircuitOpen => {
                let mut t = task.next(indices);
                t.circuit_blocked = true;
                stack.push(t);
            }
            CallResult::Done(Ok(items)) => {
                // Item invalid hanya item itu yang fallback, dikelompokkan per pesan
                // agar cadangan tetap menerimanya sebagai batch.
                let mut invalid: Vec<(String, Vec<usize>)> = Vec::new();
                for (&i, r) in indices.iter().zip(items) {
                    match r {
                        Ok(text) => {
                            apply(&mut tr.segments[i], Ok(text), Some(&provider_id));
                            done += 1.0;
                        }
                        Err(e) => match invalid.iter_mut().find(|(m, _)| *m == e) {
                            Some((_, group)) => group.push(i),
                            None => invalid.push((e, vec![i])),
                        },
                    }
                }
                for (error, group) in invalid.into_iter().rev() {
                    last_error = Some(error.clone());
                    let mut t = task.next(group);
                    t.attempted = true;
                    t.last_error = Some(error);
                    t.last_provider = Some(provider_id.clone());
                    stack.push(t);
                }
            }
            // Kontrak batch dilanggar / ditolak: isolasi satu per satu di provider
            // yang sama lebih dulu (perilaku v0.4), baru yang gagal fallback.
            CallResult::Done(Err(e @ (ProviderError::Invalid(_) | ProviderError::Rejected(_)))) if indices.len() > 1 => {
                last_error = Some(e.to_string());
                for i in indices.into_iter().rev() {
                    stack.push(Task { indices: vec![i], ..task.clone() });
                }
            }
            CallResult::Done(Err(e)) => {
                last_error = Some(e.to_string());
                let mut t = task.next(indices);
                t.attempted = true;
                t.last_error = Some(e.to_string());
                t.last_provider = Some(provider_id);
                stack.push(t);
            }
        }
        st.jobs.set_progress(job.id, (done / total).min(0.99)).await;
        if calls_since_save >= SAVE_EVERY_BATCHES {
            if !persist(st, &mut tr).await? {
                return Err(fail("Media tidak ditemukan"));
            }
            calls_since_save = 0;
        }
    }

    if !persist(st, &mut tr).await? {
        return Err(fail("Media tidak ditemukan"));
    }

    let (failed, pending_left) = (tr.count(SegmentStatus::Failed), tr.count(SegmentStatus::Pending));
    if unattempted > 0 {
        return Err(fail(format!(
            "Penerjemahan dihentikan karena provider gagal berturut-turut. {} segmen sudah diterjemahkan dan disimpan, {unattempted} belum dicoba; klik Coba lagi untuk melanjutkan. {}",
            tr.count(SegmentStatus::Ok),
            last_error.unwrap_or_default()
        )));
    }
    if failed > 0 || pending_left > 0 {
        let sample = tr.segments.iter().find(|s| s.status == SegmentStatus::Failed).and_then(|s| s.error.clone()).unwrap_or_default();
        return Err(fail(format!("{failed} dari {} segmen gagal diterjemahkan. Hasil yang valid sudah disimpan; klik Coba lagi untuk mengulang yang gagal. {sample}", tr.segments.len())));
    }
    Ok(())
}
