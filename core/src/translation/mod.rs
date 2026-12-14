//! Translation Engine: antarmuka provider yang modular + validasi di sekitarnya (v0.4),
//! rantai provider terurut dengan retry/fallback/circuit/riwayat (v0.6).
//!
//! Provider hanya tahu cara menerjemahkan satu *batch* teks. Semua hal lain (batas panjang,
//! timeout, validasi hasil kosong/tidak valid, pemetaan hasil ke segmen) dijaga di sini agar
//! provider baru cukup mengimplementasikan [`TranslationProvider`].
//! API key hanya hidup di sisi backend (lihat [`crate::config::Secret`]) dan tidak pernah masuk log/respons.
pub mod http;
pub mod hymt3;
pub mod lang;
pub mod libretranslate;
pub mod llm;
pub mod mock;
pub mod ollama;

use crate::{
    config::{Secret, TranslationConfig, TranslationProviderConfig},
    options::valid_language,
    providers::{self, CallResult, HealthCache, ProviderRef, ProviderSession, ProviderStatus},
    transcript::clean_text,
};
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Batas satu teks masukan (sama dengan batas teks segmen transkrip).
pub const MAX_INPUT_CHARS: usize = crate::transcript::MAX_TEXT_CHARS;
/// Batas satu teks hasil; lebih panjang dari ini dianggap hasil tidak valid.
pub const MAX_OUTPUT_CHARS: usize = 4000;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    /// Tiruan untuk pengujian/pengembangan. Bukan terjemahan nyata.
    Mock,
    /// Berjalan di mesin ini (loopback).
    Local,
    /// Berjalan di host lain: teks transkrip dikirim lewat jaringan.
    Remote,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub supports_auto_detect: bool,
    /// Maksimum teks per permintaan dan total karakter per permintaan.
    pub max_batch_items: usize,
    pub max_batch_chars: usize,
    /// Daftar bahasa yang didukung; kosong = tidak dibatasi (provider sendiri yang menolak).
    pub languages: Vec<String>,
}

pub struct TranslateRequest<'a> {
    pub texts: &'a [String],
    /// Kode bahasa atau `auto` (hanya bila `supports_auto_detect`).
    pub source: &'a str,
    pub target: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// Provider tidak dapat dihubungi / sedang sibuk (layak dicoba lagi nanti).
    Unavailable(String),
    /// Provider menolak permintaan (bahasa tidak didukung, kuota, dll).
    Rejected(String),
    /// Respons provider tidak sesuai kontrak (jumlah hasil beda, bukan JSON, dll).
    Invalid(String),
    Timeout,
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProviderError::Unavailable(m) => write!(f, "Provider terjemahan tidak tersedia: {m}"),
            ProviderError::Rejected(m) => write!(f, "Provider menolak permintaan: {m}"),
            ProviderError::Invalid(m) => write!(f, "Respons provider tidak valid: {m}"),
            ProviderError::Timeout => write!(f, "Provider terjemahan tidak merespons (timeout)"),
        }
    }
}

impl ProviderError {
    pub fn class(&self) -> &'static str {
        match self {
            ProviderError::Unavailable(_) => "unavailable",
            ProviderError::Rejected(_) => "rejected",
            ProviderError::Invalid(_) => "invalid",
            ProviderError::Timeout => "timeout",
        }
    }
    /// Pesan provider tanpa key, teks segmen, dan URL (lihat `providers::scrub`).
    pub fn scrubbed(self, secret: Option<&Secret>, texts: &[String]) -> Self {
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let clean = |m: String| providers::scrub(&m, secret, &texts);
        match self {
            ProviderError::Unavailable(m) => ProviderError::Unavailable(clean(m)),
            ProviderError::Rejected(m) => ProviderError::Rejected(clean(m)),
            ProviderError::Invalid(m) => ProviderError::Invalid(clean(m)),
            ProviderError::Timeout => ProviderError::Timeout,
        }
    }
}

pub trait TranslationProvider: Send + Sync {
    fn info(&self) -> &ProviderInfo;
    /// Hasil HARUS sepanjang `req.texts` dan berurutan sama. Engine memeriksanya.
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>>;
    /// Pemeriksaan ringan apakah provider dapat dijangkau (untuk status di UI).
    fn health(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }
}

/// Bentuk per-provider dari konfigurasi tunggal lama (untuk konstruktor adapter lama).
pub fn single_config(cfg: &TranslationConfig, id: &str) -> TranslationProviderConfig {
    TranslationProviderConfig {
        id: id.into(),
        url: cfg.url.clone(),
        api_key: cfg.api_key.clone(),
        model: cfg.model.clone(),
        timeout_secs: cfg.timeout_secs,
        allow_remote: cfg.allow_remote,
        env_prefix: "GENVORA_TRANSLATION".into(),
    }
}

fn build_one(cfg: &TranslationProviderConfig) -> Result<Arc<dyn TranslationProvider>, String> {
    Ok(match cfg.id.as_str() {
        "mock" => Arc::new(mock::MockProvider::new()),
        "hymt3" => Arc::new(hymt3::HyMt3::from_provider(cfg)?),
        "nllb" => Arc::new(libretranslate::LibreTranslate::with_identity(cfg, "NLLB-200 distilled 600M (lokal)", false, "http://127.0.0.1:8082")?),
        "ollama" => Arc::new(ollama::Ollama::from_provider(cfg)?),
        "libretranslate" => Arc::new(libretranslate::LibreTranslate::with_identity(cfg, "LibreTranslate (kompatibel)", true, "http://127.0.0.1:5000")?),
        other => return Err(format!("provider terjemahan tidak dikenal: {other:?}")),
    })
}

/// Membangun satu provider dari konfigurasi tunggal. `None` = tidak dikonfigurasi.
/// Rantai lebih dari satu harus lewat [`build_chain`], tidak diam-diam dipotong.
pub fn build_provider(cfg: &TranslationConfig) -> Result<Option<Arc<dyn TranslationProvider>>, String> {
    let chain = cfg.resolved()?;
    match chain.len() {
        0 => Ok(None),
        1 => Ok(Some(build_one(&chain[0])?)),
        _ => Err("rantai terjemahan lebih dari satu provider; gunakan build_chain".into()),
    }
}

/// Membangun seluruh rantai terurut. Satu provider salah konfigurasi menggagalkan
/// semuanya (gagal cepat), bukan diam-diam mengurangi rantai.
pub fn build_chain(cfg: &TranslationConfig) -> Result<Option<Vec<TranslationNode>>, String> {
    let chain = cfg.resolved()?;
    if chain.is_empty() {
        return Ok(None);
    }
    let mut nodes = Vec::with_capacity(chain.len());
    for c in &chain {
        let mut node = TranslationNode::new(build_one(c)?, Duration::from_secs(c.timeout_secs));
        node.secret = c.api_key.clone();
        nodes.push(node);
    }
    Ok(Some(nodes))
}

/// Validasi satu hasil terjemahan. Mengembalikan teks yang sudah dirapikan.
pub fn validate_translation(source: &str, out: &str) -> Result<String, String> {
    if out.chars().count() > MAX_OUTPUT_CHARS {
        return Err("hasil terjemahan terlalu panjang".into());
    }
    let cleaned = clean_text(out);
    if cleaned.is_empty() && !source.trim().is_empty() {
        return Err("provider mengembalikan terjemahan kosong".into());
    }
    Ok(cleaned)
}

/// Memecah indeks menjadi batch yang patuh pada batas provider (jumlah item dan total karakter).
pub fn plan_batches(lens: &[usize], max_items: usize, max_chars: usize) -> Vec<Vec<usize>> {
    let (max_items, max_chars) = (max_items.max(1), max_chars.max(1));
    let mut out: Vec<Vec<usize>> = Vec::new();
    let (mut cur, mut chars) = (Vec::new(), 0usize);
    for (i, &l) in lens.iter().enumerate() {
        if !cur.is_empty() && (cur.len() >= max_items || chars + l > max_chars) {
            out.push(std::mem::take(&mut cur));
            chars = 0;
        }
        cur.push(i);
        chars += l;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Satu provider dalam rantai: timeout sendiri, satu panggilan pada satu waktu
/// (semaphore 1), dan cache health sendiri.
#[derive(Clone)]
pub struct TranslationNode {
    provider: Arc<dyn TranslationProvider>,
    timeout: Duration,
    gate: Arc<tokio::sync::Semaphore>,
    secret: Option<Secret>,
    health: HealthCache,
}

impl TranslationNode {
    pub fn new(provider: Arc<dyn TranslationProvider>, timeout: Duration) -> Self {
        Self { provider, timeout, gate: Arc::new(tokio::sync::Semaphore::new(1)), secret: None, health: HealthCache::default() }
    }
    pub fn info(&self) -> &ProviderInfo {
        self.provider.info()
    }
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
    pub fn provider_ref(&self) -> ProviderRef {
        ProviderRef::new(&self.info().id, &self.info().name, self.info().kind)
    }
    /// Apakah provider ini dapat menerima satu teks sebesar ini sama sekali.
    pub fn fits(&self, chars: usize) -> bool {
        chars <= MAX_INPUT_CHARS && chars <= self.info().max_batch_chars.max(1)
    }
    pub fn eligible(&self, source: &str, target: &str) -> bool {
        let info = self.info();
        if source == crate::options::AUTO && !info.supports_auto_detect {
            return false;
        }
        info.languages.is_empty()
            || [source, target].iter().all(|l| {
                let primary = l.split('-').next().unwrap_or(l);
                *l == crate::options::AUTO || info.languages.iter().any(|x| x == l || x == primary)
            })
    }

    async fn health(&self) -> (u64, Result<(), String>) {
        let (provider, secret) = (self.provider.clone(), self.secret.clone());
        self.health
            .get_or_check(move || async move {
                match tokio::time::timeout(providers::HEALTH_TIMEOUT, provider.health()).await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e)) => Err(providers::scrub(&e.to_string(), secret.as_ref(), &[])),
                    Err(_) => Err(ProviderError::Timeout.to_string()),
                }
            })
            .await
    }

    /// Satu panggilan fisik (tanpa retry/circuit/riwayat). `None` = dibatalkan
    /// saat antre semaphore atau saat provider bekerja.
    async fn translate_once(&self, texts: &[String], source: &str, target: &str, cancel: Option<&CancellationToken>) -> Option<(Result<Vec<Result<String, String>>, ProviderError>, Duration)> {
        let _permit = providers::cancellable(cancel, self.gate.acquire()).await?.ok()?;
        let started = Instant::now();
        let req = TranslateRequest { texts, source, target };
        let out = providers::cancellable(cancel, tokio::time::timeout(self.timeout, self.provider.translate(req))).await?;
        let result = match out {
            Err(_) => Err(ProviderError::Timeout),
            Ok(Err(e)) => Err(e),
            Ok(Ok(out)) if out.len() != texts.len() => Err(ProviderError::Invalid(format!("jumlah hasil ({}) berbeda dengan jumlah teks ({})", out.len(), texts.len()))),
            Ok(Ok(out)) => Ok(texts.iter().zip(out).map(|(src, o)| validate_translation(src, &o)).collect()),
        };
        Some((result, started.elapsed()))
    }
}

pub struct TranslationEngine {
    nodes: Vec<TranslationNode>,
    retries: u32,
    backoff: Duration,
}

impl TranslationEngine {
    /// Konstruktor tunggal lama (v0.4): rantai satu provider.
    pub fn new(provider: Arc<dyn TranslationProvider>, timeout: Duration) -> Self {
        Self { nodes: vec![TranslationNode::new(provider, timeout)], retries: 1, backoff: Duration::from_millis(1000) }
    }

    /// Rantai terurut (utama lebih dulu). Aturannya sama dengan konfigurasi:
    /// tidak kosong, id unik, mock tidak campur nyata.
    pub fn chain(nodes: Vec<TranslationNode>, retries: u32, backoff: Duration) -> Result<Self, String> {
        providers::validate_chain(&nodes.iter().map(TranslationNode::provider_ref).collect::<Vec<_>>(), "terjemahan")?;
        Ok(Self { nodes, retries: retries.clamp(0, 3), backoff: backoff.min(Duration::from_secs(10)) })
    }

    pub fn with_retry_policy(mut self, retries: u32, backoff: Duration) -> Self {
        self.retries = retries.clamp(0, 3);
        self.backoff = backoff.min(Duration::from_secs(10));
        self
    }

    /// Provider utama (prioritas 1), untuk field `provider` lama di API/berkas.
    pub fn info(&self) -> &ProviderInfo {
        self.nodes[0].info()
    }
    pub fn nodes(&self) -> &[TranslationNode] {
        &self.nodes
    }
    pub fn refs(&self) -> Vec<ProviderRef> {
        self.nodes.iter().map(TranslationNode::provider_ref).collect()
    }
    pub fn retries(&self) -> u32 {
        self.retries
    }

    /// Health semua provider secara paralel, masing-masing dari cache ~5 detik.
    /// Health tidak masuk riwayat percobaan.
    pub async fn health_all(&self) -> Vec<ProviderStatus<ProviderInfo>> {
        let mut set = tokio::task::JoinSet::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let node = node.clone();
            set.spawn(async move {
                let (checked_at, health) = node.health().await;
                ProviderStatus::new(i, checked_at, health, node.timeout(), node.info().clone())
            });
        }
        let mut out = Vec::new();
        while let Some(r) = set.join_next().await {
            if let Ok(s) = r {
                out.push(s);
            }
        }
        out.sort_by_key(|s| s.priority);
        out
    }

    /// Indeks provider yang layak untuk pasangan bahasa ini, dalam urutan prioritas.
    pub fn eligible(&self, source: &str, target: &str) -> Vec<usize> {
        self.nodes.iter().enumerate().filter(|(_, n)| n.eligible(source, target)).map(|(i, _)| i).collect()
    }

    /// Kode bahasa harus valid dan minimal satu provider dalam rantai mendukungnya.
    pub fn check_languages(&self, source: &str, target: &str) -> Result<(), String> {
        if source != crate::options::AUTO && !valid_language(source) {
            return Err("Kode bahasa sumber tidak valid".into());
        }
        if !valid_language(target) {
            return Err("Kode bahasa tujuan tidak valid".into());
        }
        if self.eligible(source, target).is_empty() {
            if source == crate::options::AUTO && !self.nodes.iter().any(|n| n.info().supports_auto_detect) {
                return Err("Tidak ada provider terjemahan yang mendukung deteksi bahasa otomatis; pilih bahasa sumber.".into());
            }
            return Err(format!("Provider terjemahan yang terkonfigurasi tidak mendukung bahasa {source} ke {target}."));
        }
        Ok(())
    }

    fn check_batch(&self, node: &TranslationNode, texts: &[String]) -> Result<(), ProviderError> {
        let info = node.info();
        let total: usize = texts.iter().map(|t| t.chars().count()).sum();
        if texts.is_empty() || texts.len() > info.max_batch_items.max(1) || total > info.max_batch_chars.max(1) || texts.iter().any(|t| t.chars().count() > MAX_INPUT_CHARS) {
            return Err(ProviderError::Invalid("batch melebihi batas yang diizinkan".into()));
        }
        Ok(())
    }

    /// Satu panggilan ke provider utama tanpa retry/fallback (jalur lama/test).
    /// Hasil per teks divalidasi terpisah: satu hasil buruk tidak menggagalkan yang lain.
    pub async fn translate_batch(&self, texts: &[String], source: &str, target: &str) -> Result<Vec<Result<String, String>>, ProviderError> {
        let node = &self.nodes[0];
        self.check_batch(node, texts)?;
        node.translate_once(texts, source, target, None).await.expect("tanpa token pembatalan tidak dapat dibatalkan").0
    }

    /// Panggilan job ke satu provider: circuit dicek, `Unavailable` di-retry
    /// sampai batas dengan backoff (timeout/rejected/invalid TIDAK di-retry di
    /// provider yang sama — pemanggil yang fallback), dan tiap percobaan dicatat.
    /// Batch yang melanggar batas adalah kesalahan pemanggil, bukan panggilan
    /// provider: dikembalikan tanpa riwayat dan tanpa menyentuh circuit.
    pub async fn call_batch(
        &self,
        session: &ProviderSession,
        node_index: usize,
        texts: &[String],
        source: &str,
        target: &str,
        cancel: &CancellationToken,
    ) -> CallResult<Vec<Result<String, String>>, ProviderError> {
        let node = &self.nodes[node_index];
        if let Err(e) = self.check_batch(node, texts) {
            return CallResult::Done(Err(e));
        }
        if session.circuit_open(&node.info().id) {
            return CallResult::CircuitOpen;
        }
        let mut attempt = 1;
        loop {
            let Some((result, duration)) = node.translate_once(texts, source, target, Some(cancel)).await else {
                return CallResult::Cancelled;
            };
            let result = result.map_err(|e| e.scrubbed(node.secret.as_ref(), texts));
            let (class, succeeded, error) = match &result {
                Ok(items) => (None, items.iter().filter(|i| i.is_ok()).count() as u32, None),
                Err(e) => (Some(e.class()), 0, Some(e.to_string())),
            };
            session.record(&node.info().id, attempt, class, texts.len() as u32, succeeded, duration, error).await;
            match result {
                Err(ProviderError::Unavailable(_)) if attempt <= self.retries && !session.circuit_open(&node.info().id) => {
                    if providers::cancellable(Some(cancel), tokio::time::sleep(providers::backoff_delay(self.backoff, attempt))).await.is_none() {
                        return CallResult::Cancelled;
                    }
                    attempt += 1;
                }
                other => return CallResult::Done(other),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_rejects_empty_and_oversized_results() {
        assert_eq!(validate_translation("Halo", "  Hello \u{0} ").unwrap(), "Hello");
        assert!(validate_translation("Halo", "   ").is_err());
        assert!(validate_translation("Halo", "\u{0}\u{1}").is_err());
        assert!(validate_translation("Halo", &"x".repeat(MAX_OUTPUT_CHARS + 1)).is_err());
        assert_eq!(validate_translation("日本語", "こんにちは 🌏").unwrap(), "こんにちは 🌏", "Unicode utuh");
        assert_eq!(validate_translation("  ", "").unwrap(), "", "sumber kosong -> hasil kosong dibolehkan");
    }

    #[test]
    fn batches_respect_item_and_char_limits_and_keep_order() {
        let b = plan_batches(&[10, 10, 10, 10, 10], 2, 1000);
        assert_eq!(b, vec![vec![0, 1], vec![2, 3], vec![4]]);
        let b = plan_batches(&[600, 600, 100], 10, 1000);
        assert_eq!(b, vec![vec![0], vec![1, 2]]);
        let b = plan_batches(&[5000], 10, 1000);
        assert_eq!(b, vec![vec![0]], "satu item besar tetap dikirim sendirian (ditolak engine bila melebihi batas)");
        assert!(plan_batches(&[], 5, 5).is_empty());
        let flat: Vec<usize> = plan_batches(&[1; 23], 4, 1000).into_iter().flatten().collect();
        assert_eq!(flat, (0..23).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn engine_detects_count_mismatch_and_per_item_invalid_results() {
        struct Bad(ProviderInfo, Vec<String>);
        impl TranslationProvider for Bad {
            fn info(&self) -> &ProviderInfo {
                &self.0
            }
            fn translate<'a>(&'a self, _r: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
                let v = self.1.clone();
                Box::pin(async move { Ok(v) })
            }
        }
        let info = ProviderInfo { id: "bad".into(), name: "Bad".into(), kind: ProviderKind::Mock, supports_auto_detect: true, max_batch_items: 8, max_batch_chars: 1000, languages: vec![] };
        let texts = vec!["a".to_string(), "b".to_string()];
        let e = TranslationEngine::new(Arc::new(Bad(info.clone(), vec!["x".into()])), Duration::from_secs(1));
        assert!(matches!(e.translate_batch(&texts, "en", "id").await, Err(ProviderError::Invalid(_))));
        let e = TranslationEngine::new(Arc::new(Bad(info.clone(), vec!["x".into(), "  ".into()])), Duration::from_secs(1));
        let r = e.translate_batch(&texts, "en", "id").await.unwrap();
        assert_eq!((r[0].as_deref(), r[1].is_err()), (Ok("x"), true));
        assert!(matches!(e.translate_batch(&[], "en", "id").await, Err(ProviderError::Invalid(_))));
        assert!(matches!(e.translate_batch(&["y".repeat(MAX_INPUT_CHARS + 1)], "en", "id").await, Err(ProviderError::Invalid(_))), "batas panjang input");
    }

    #[tokio::test]
    async fn engine_times_out_slow_providers() {
        struct Slow(ProviderInfo);
        impl TranslationProvider for Slow {
            fn info(&self) -> &ProviderInfo {
                &self.0
            }
            fn translate<'a>(&'a self, _r: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    Ok(vec![])
                })
            }
        }
        let info = ProviderInfo { id: "slow".into(), name: "Slow".into(), kind: ProviderKind::Mock, supports_auto_detect: false, max_batch_items: 8, max_batch_chars: 1000, languages: vec![] };
        let e = TranslationEngine::new(Arc::new(Slow(info)), Duration::from_millis(100));
        assert_eq!(e.translate_batch(&["a".into()], "en", "id").await.unwrap_err(), ProviderError::Timeout);
    }

    #[test]
    fn language_checks_use_provider_capabilities() {
        let p = mock::MockProvider::new();
        let e = TranslationEngine::new(Arc::new(p), Duration::from_secs(1));
        assert!(e.check_languages("en", "id").is_ok());
        assert!(e.check_languages("auto", "id").is_ok());
        assert!(e.check_languages("en", "pt-br").is_ok(), "varian regional mengikuti bahasa dasar");
        assert!(e.check_languages("en", "xx").is_err(), "tidak didukung provider");
        assert!(e.check_languages("../x", "id").is_err());
        assert!(e.check_languages("en", "auto").is_err());
    }
}
