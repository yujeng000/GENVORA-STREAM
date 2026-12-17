//! Infrastruktur rantai provider terjemahan (v0.6, disederhanakan v0.12.0).
//!
//! Yang tinggal di sini: identitas provider di berkas hasil, circuit breaker
//! per job, riwayat percobaan di SQLite, cache health singkat, dan
//! pembersihan pesan error. Aturan khusus batch terjemahan tetap di engine
//! terjemahan.
//!
//! Privasi: riwayat dan log terstruktur tidak pernah memuat teks segmen, URL
//! provider, atau API key. Pesan error dari provider dibersihkan dari ketiganya
//! (key dan teks yang dikenal diganti sebelum pemotongan, token mirip URL
//! dihapus) lalu dibatasi panjangnya; log hanya memuat kelas errornya.
use crate::{config::Secret, db::Db, error::ApiError, translation::ProviderKind};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Kegagalan percobaan berturut-turut (retry ikut dihitung) per provider dalam satu job sebelum
/// circuit-nya terbuka untuk sisa job itu. Sukses mengembalikan hitungan ke nol.
pub const CIRCUIT_FAILURES: u32 = 3;
/// Umur cache hasil health satu provider.
pub const HEALTH_CACHE: Duration = Duration::from_secs(5);
/// Batas waktu satu pemeriksaan health.
pub const HEALTH_TIMEOUT: Duration = Duration::from_millis(2500);
/// Baris riwayat percobaan terbanyak yang disimpan (terbaru menang).
pub const HISTORY_RETENTION: i64 = 5000;
/// Panjang maksimum pesan error yang disimpan/ditampilkan dari provider.
pub const MAX_ERROR_CHARS: usize = 200;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Translation,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Translation => "translation",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "translation" => Some(Capability::Translation),
            _ => None,
        }
    }
}

/// Identitas provider seperti dicatat di kepala berkas hasil skema 2.
/// `kind: None` hanya untuk provenans lama yang jenisnya memang tidak pernah
/// dicatat (berkas terjemahan v1 selain mock); hasil baru selalu mengisinya.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProviderRef {
    pub id: String,
    pub name: String,
    pub kind: Option<ProviderKind>,
}

impl ProviderRef {
    pub fn new(id: &str, name: &str, kind: ProviderKind) -> Self {
        Self { id: id.into(), name: name.into(), kind: Some(kind) }
    }
    /// Provenans berkas v1: hanya id yang dikenal (mock tetap mock dari id-nya).
    pub fn legacy(id: &str) -> Self {
        Self { id: id.into(), name: id.into(), kind: (id == "mock").then_some(ProviderKind::Mock) }
    }
    pub fn is_mock(&self) -> bool {
        self.kind == Some(ProviderKind::Mock) || self.id == "mock"
    }
}

/// Daftar provider kepala berkas sah: tidak kosong, id unik dan tidak kosong,
/// dan mock tidak pernah campur dengan provider nyata.
pub fn valid_refs(refs: &[ProviderRef]) -> bool {
    if refs.is_empty() {
        return false;
    }
    let mut ids = std::collections::HashSet::with_capacity(refs.len());
    refs.iter().all(|r| !r.id.trim().is_empty() && ids.insert(r.id.as_str()))
        && !(refs.iter().any(ProviderRef::is_mock) && refs.iter().any(|r| !r.is_mock()))
}

/// Apakah hasil lama dan rantai sekarang sama-sama mock atau sama-sama nyata.
/// Provenans lama tanpa `kind` dan bukan mock dianggap nyata (satu-satunya
/// provider mock bawaan selalu ber-id `mock`).
pub fn same_mockness(old: &[ProviderRef], current: &[ProviderRef]) -> bool {
    let mock = |refs: &[ProviderRef]| refs.iter().any(ProviderRef::is_mock);
    mock(old) == mock(current)
}

/// Kepala berkas setelah resume: rantai sekarang lebih dulu (utama = elemen
/// pertama), lalu provenans lama yang tidak lagi terkonfigurasi, agar provider
/// segmen lama yang sah tetap menjadi anggota kepala berkas.
pub fn merge_refs(current: &[ProviderRef], old: &[ProviderRef]) -> Vec<ProviderRef> {
    let mut out = current.to_vec();
    for r in old {
        if !out.iter().any(|x| x.id == r.id) {
            out.push(r.clone());
        }
    }
    out
}

/// Membersihkan pesan dari provider: ganti rahasia dan teks yang dikenal
/// SEBELUM memotong (agar tidak bocor sebagian di batas potong), buang token
/// mirip URL, buang karakter kontrol, lalu batasi panjangnya.
pub fn scrub(msg: &str, secret: Option<&Secret>, texts: &[&str]) -> String {
    let mut m = msg.to_string();
    if let Some(k) = secret {
        if !k.expose().is_empty() {
            m = m.replace(k.expose(), "***");
        }
    }
    for t in texts {
        let t = t.trim();
        if !t.is_empty() {
            m = m.replace(t, "[teks]");
        }
    }
    let cleaned: Vec<&str> = m
        .split_whitespace()
        .map(|w| if w.contains("://") { "[url]" } else { w })
        .collect();
    cleaned.join(" ").chars().filter(|c| !c.is_control()).take(MAX_ERROR_CHARS).collect()
}

/// Satu baris riwayat percobaan seperti disajikan API. Tanpa teks, URL, key.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ProviderAttempt {
    pub id: i64,
    pub created_at: u64,
    pub job_id: Option<Uuid>,
    pub media_id: Option<Uuid>,
    pub capability: String,
    pub provider: String,
    /// Nomor percobaan dalam satu panggilan (1 = pertama, >1 = retry).
    pub attempt: u32,
    /// `succeeded` bila panggilan memenuhi kontrak (item invalid dihitung di
    /// `succeeded` < `items`), selain itu `failed`.
    pub outcome: String,
    /// `unavailable`/`rejected`/`invalid`/`timeout`, null bila berhasil.
    pub error_class: Option<String>,
    pub items: u32,
    pub succeeded: u32,
    pub duration_ms: u64,
    pub error: Option<String>,
}

/// Hasil satu panggilan ke satu provider setelah retry/circuit diterapkan.
#[derive(Debug)]
pub enum CallResult<T, E> {
    /// Panggilan benar-benar dicoba (mungkin dengan retry).
    Done(Result<T, E>),
    /// Circuit provider ini sudah terbuka di job ini: tidak dicoba sama sekali.
    CircuitOpen,
    Cancelled,
}

/// Konteks satu job untuk rantai provider: circuit per provider (hanya hidup
/// selama job ini, bukan keadaan global) dan tujuan riwayat percobaan.
/// `db: None` dipakai test unit engine; job sungguhan selalu mengisinya.
pub struct ProviderSession {
    capability: Capability,
    job_id: Option<Uuid>,
    media_id: Option<Uuid>,
    db: Option<Db>,
    failures: Mutex<HashMap<String, u32>>,
}

impl ProviderSession {
    pub fn new(capability: Capability, job_id: Uuid, media_id: Uuid, db: Db) -> Self {
        Self { capability, job_id: Some(job_id), media_id: Some(media_id), db: Some(db), failures: Mutex::new(HashMap::new()) }
    }
    /// Sesi tanpa DB untuk test unit.
    pub fn detached(capability: Capability) -> Self {
        Self { capability, job_id: None, media_id: None, db: None, failures: Mutex::new(HashMap::new()) }
    }

    pub fn circuit_open(&self, provider: &str) -> bool {
        self.failures.lock().unwrap_or_else(|p| p.into_inner()).get(provider).copied().unwrap_or(0) >= CIRCUIT_FAILURES
    }

    fn note(&self, provider: &str, ok: bool) {
        let mut f = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        if ok {
            f.insert(provider.into(), 0);
        } else {
            *f.entry(provider.into()).or_insert(0) += 1;
        }
    }

    /// Mencatat satu percobaan: circuit diperbarui, log terstruktur (tanpa
    /// teks/URL/key/pesan provider), lalu baris riwayat. Kegagalan menulis
    /// riwayat tidak pernah menggagalkan job.
    #[allow(clippy::too_many_arguments)]
    pub async fn record(&self, provider: &str, attempt: u32, error_class: Option<&str>, items: u32, succeeded: u32, duration: Duration, error: Option<String>) {
        self.note(provider, error_class.is_none());
        tracing::info!(
            capability = self.capability.as_str(),
            provider,
            attempt,
            outcome = if error_class.is_none() { "succeeded" } else { "failed" },
            error_class = error_class.unwrap_or("-"),
            items,
            succeeded,
            duration_ms = duration.as_millis() as u64,
            "panggilan provider"
        );
        let Some(db) = &self.db else { return };
        let (now, job, media, cap, prov) = (
            crate::db::now_secs() as i64,
            self.job_id.map(|j| j.to_string()),
            self.media_id.map(|m| m.to_string()),
            self.capability.as_str().to_string(),
            provider.to_string(),
        );
        let (class, ms) = (error_class.map(str::to_string), duration.as_millis() as i64);
        let error = error.map(|e| scrub(&e, None, &[]));
        let outcome = if class.is_none() { "succeeded" } else { "failed" }.to_string();
        let written = db
            .call(move |c| {
                c.execute(
                    "INSERT INTO provider_attempts (created_at, job_id, media_id, capability, provider, attempt, outcome, error_class, items, succeeded, duration_ms, error) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    rusqlite::params![now, job, media, cap, prov, attempt, outcome, class, items, succeeded, ms, error],
                )?;
                // Retensi terbatas: simpan baris terbaru saja.
                c.execute("DELETE FROM provider_attempts WHERE id NOT IN (SELECT id FROM provider_attempts ORDER BY id DESC LIMIT ?1)", [HISTORY_RETENTION])
            })
            .await;
        if let Err(e) = written {
            tracing::warn!("riwayat provider tidak dapat ditulis (job tetap berjalan): {}", e.user_message());
        }
    }
}

/// Riwayat percobaan terjemahan terbaru. Baris kemampuan lama dari versi
/// sebelumnya tetap di SQLite (inert, terdorong keluar oleh retensi) tetapi
/// tidak pernah dikembalikan, termasuk bila filter tidak diberikan.
pub async fn history(db: &Db, limit: u32, capability: Option<Capability>) -> Result<Vec<ProviderAttempt>, ApiError> {
    let cap = capability.map(|c| c.as_str().to_string());
    db.call(move |c| {
        let mut st = c.prepare(
            "SELECT id, created_at, job_id, media_id, capability, provider, attempt, outcome, error_class, items, succeeded, duration_ms, error \
             FROM provider_attempts WHERE capability = 'translation' AND (?2 IS NULL OR capability = ?2) ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = st
            .query_map(rusqlite::params![limit, cap], |r| {
                let uuid = |i: usize| -> rusqlite::Result<Option<Uuid>> {
                    Ok(r.get::<_, Option<String>>(i)?.and_then(|s| Uuid::parse_str(&s).ok()))
                };
                Ok(ProviderAttempt {
                    id: r.get(0)?,
                    created_at: r.get::<_, i64>(1)? as u64,
                    job_id: uuid(2)?,
                    media_id: uuid(3)?,
                    capability: r.get(4)?,
                    provider: r.get(5)?,
                    attempt: r.get::<_, i64>(6)? as u32,
                    outcome: r.get(7)?,
                    error_class: r.get(8)?,
                    items: r.get::<_, i64>(9)? as u32,
                    succeeded: r.get::<_, i64>(10)? as u32,
                    duration_ms: r.get::<_, i64>(11)? as u64,
                    error: r.get(12)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
    .await
}

/// Jeda sebelum retry ke-`retry` (1 = retry pertama): basis yang digandakan
/// tiap retry. Basis sendiri dibatasi 0..=10 detik di konfigurasi/engine.
pub fn backoff_delay(base: Duration, retry: u32) -> Duration {
    base * 2u32.pow(retry.saturating_sub(1).min(3))
}

/// Cache health satu provider: hasil terakhir + kapan dicek. Kunci async
/// dipegang selama pemeriksaan agar permintaan bersamaan tidak menggandakan
/// panggilan ke provider yang sama.
#[derive(Clone, Default)]
pub struct HealthCache(Arc<tokio::sync::Mutex<Option<(Instant, u64, Result<(), String>)>>>);

impl HealthCache {
    pub async fn get_or_check<F, Fut>(&self, check: F) -> (u64, Result<(), String>)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        let mut guard = self.0.lock().await;
        if let Some((at, checked_at, result)) = &*guard {
            if at.elapsed() < HEALTH_CACHE {
                return (*checked_at, result.clone());
            }
        }
        let result = check().await;
        let checked_at = crate::db::now_secs();
        *guard = Some((Instant::now(), checked_at, result.clone()));
        (checked_at, result)
    }
}

/// Status satu provider dalam rantai seperti disajikan API (tanpa URL/key).
#[derive(Serialize, Clone, Debug)]
pub struct ProviderStatus<I> {
    /// 1 = dicoba lebih dulu.
    pub priority: u32,
    /// `primary` untuk prioritas 1, selain itu `fallback`.
    pub role: String,
    pub available: bool,
    pub reason: Option<String>,
    pub checked_at: u64,
    pub timeout_secs: u64,
    pub provider: I,
}

impl<I> ProviderStatus<I> {
    pub fn new(index: usize, checked_at: u64, health: Result<(), String>, timeout: Duration, provider: I) -> Self {
        Self {
            priority: index as u32 + 1,
            role: if index == 0 { "primary".into() } else { "fallback".into() },
            available: health.is_ok(),
            reason: health.err(),
            checked_at,
            timeout_secs: timeout.as_secs(),
            provider,
        }
    }
}

/// Rantai suntikan harus memenuhi aturan yang sama dengan rantai konfigurasi.
pub fn validate_chain(refs: &[ProviderRef], what: &str) -> Result<(), String> {
    if refs.is_empty() {
        return Err(format!("rantai provider {what} kosong"));
    }
    if !valid_refs(refs) {
        return Err(format!("rantai provider {what} tidak valid (id ganda/kosong, atau mock campur provider nyata)"));
    }
    Ok(())
}

/// Menjalankan future kecuali job dibatalkan lebih dulu (`None` = dibatalkan).
/// Dipakai untuk antre semaphore, panggilan provider, dan jeda backoff, agar
/// pembatalan tidak pernah menunggu ketiganya selesai.
pub async fn cancellable<T>(cancel: Option<&CancellationToken>, fut: impl std::future::Future<Output = T>) -> Option<T> {
    match cancel {
        None => Some(fut.await),
        Some(c) if c.is_cancelled() => None,
        Some(c) => {
            tokio::select! {
                biased;
                _ = c.cancelled() => None,
                r = fut => Some(r),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_key_text_and_urls_before_truncating() {
        let key = Secret::new("S3CRET-KEY");
        let msg = format!("{}S3CRET-KEY gagal untuk Halo dunia di http://127.0.0.1:9999/x", "x".repeat(196));
        let out = scrub(&msg, Some(&key), &["Halo dunia"]);
        assert!(!out.contains("S3CR") && out.chars().count() <= MAX_ERROR_CHARS, "{out}");
        let out = scrub("key S3CRET-KEY teks Halo dunia url http://h:1/a?k=S3CRET-KEY selesai", Some(&key), &["Halo dunia"]);
        assert_eq!(out, "key *** teks [teks] url [url] selesai");
        assert_eq!(scrub("a\u{0}b", None, &[]), "ab");
    }

    #[test]
    fn refs_reject_duplicates_and_mixed_mock_and_merge_keeps_provenance() {
        let a = ProviderRef::new("a", "A", ProviderKind::Local);
        let b = ProviderRef::new("b", "B", ProviderKind::Remote);
        let m = ProviderRef::new("mock", "Mock", ProviderKind::Mock);
        assert!(valid_refs(&[a.clone(), b.clone()]) && valid_refs(&[m.clone()]));
        assert!(!valid_refs(&[]) && !valid_refs(&[a.clone(), a.clone()]) && !valid_refs(&[a.clone(), m.clone()]));
        assert!(same_mockness(&[ProviderRef::legacy("hymt3")], &[b.clone()]));
        assert!(!same_mockness(&[ProviderRef::legacy("mock")], &[b.clone()]));
        assert_eq!(merge_refs(&[b.clone()], &[a.clone(), b.clone()]), vec![b, a], "rantai sekarang dulu, provenans lama menyusul");
    }

    #[test]
    fn backoff_doubles_per_retry() {
        let base = Duration::from_millis(1000);
        assert_eq!(backoff_delay(base, 1), Duration::from_millis(1000));
        assert_eq!(backoff_delay(base, 2), Duration::from_millis(2000));
        assert_eq!(backoff_delay(base, 3), Duration::from_millis(4000));
        assert_eq!(backoff_delay(Duration::ZERO, 3), Duration::ZERO);
    }

    #[tokio::test]
    async fn circuit_opens_after_three_consecutive_failures_and_success_resets() {
        let s = ProviderSession::detached(Capability::Translation);
        for _ in 0..2 {
            s.record("a", 1, Some("unavailable"), 1, 0, Duration::ZERO, None).await;
        }
        assert!(!s.circuit_open("a"));
        s.record("a", 1, None, 1, 1, Duration::ZERO, None).await;
        for _ in 0..2 {
            s.record("a", 1, Some("timeout"), 1, 0, Duration::ZERO, None).await;
        }
        assert!(!s.circuit_open("a"), "sukses mengembalikan hitungan");
        s.record("a", 1, Some("invalid"), 1, 0, Duration::ZERO, None).await;
        assert!(s.circuit_open("a") && !s.circuit_open("b"), "circuit per provider");
    }

    #[tokio::test]
    async fn health_cache_checks_once_within_the_window() {
        let cache = HealthCache::default();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for _ in 0..3 {
            let c = calls.clone();
            let (_, r) = cache
                .get_or_check(move || async move {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Err("mati".to_string())
                })
                .await;
            assert_eq!(r, Err("mati".to_string()));
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
