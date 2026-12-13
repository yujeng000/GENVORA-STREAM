//! Translation Engine v0.4: antarmuka provider yang modular + validasi di sekitarnya.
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

use crate::{config::TranslationConfig, options::valid_language, transcript::clean_text};
use serde::{Deserialize, Serialize};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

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

pub trait TranslationProvider: Send + Sync {
    fn info(&self) -> &ProviderInfo;
    /// Hasil HARUS sepanjang `req.texts` dan berurutan sama. Engine memeriksanya.
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>>;
    /// Pemeriksaan ringan apakah provider dapat dijangkau (untuk status di UI).
    fn health(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }
}

/// Membangun provider dari konfigurasi. `None` = terjemahan tidak dikonfigurasi.
pub fn build_provider(cfg: &TranslationConfig) -> Result<Option<Arc<dyn TranslationProvider>>, String> {
    match cfg.provider.as_deref() {
        None => Ok(None),
        Some("mock") => Ok(Some(Arc::new(mock::MockProvider::new()))),
        Some("hymt3") => Ok(Some(Arc::new(hymt3::HyMt3::new(cfg)?))),
        Some("nllb") => Ok(Some(Arc::new(libretranslate::LibreTranslate::with_identity(cfg, "nllb", "NLLB-200 distilled 600M (lokal)", false, "http://127.0.0.1:8082")?))),
        Some("ollama") => Ok(Some(Arc::new(ollama::Ollama::new(cfg)?))),
        Some("libretranslate") => Ok(Some(Arc::new(libretranslate::LibreTranslate::new(cfg)?))),
        Some(other) => Err(format!("GENVORA_TRANSLATION_PROVIDER tidak dikenal: {other:?} (pilihan: hymt3, nllb, ollama, libretranslate; mock hanya untuk pengujian)")),
    }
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

pub struct TranslationEngine {
    provider: Arc<dyn TranslationProvider>,
    timeout: Duration,
}

impl TranslationEngine {
    pub fn new(provider: Arc<dyn TranslationProvider>, timeout: Duration) -> Self {
        Self { provider, timeout }
    }

    pub fn info(&self) -> &ProviderInfo {
        self.provider.info()
    }

    pub async fn health(&self) -> Result<(), ProviderError> {
        match tokio::time::timeout(Duration::from_millis(2500), self.provider.health()).await {
            Ok(r) => r,
            Err(_) => Err(ProviderError::Timeout),
        }
    }

    /// Bahasa sumber/tujuan harus valid dan didukung provider.
    pub fn check_languages(&self, source: &str, target: &str) -> Result<(), String> {
        let info = self.info();
        if source == crate::options::AUTO {
            if !info.supports_auto_detect {
                return Err(format!("Provider {} tidak mendukung deteksi bahasa otomatis; pilih bahasa sumber.", info.name));
            }
        } else if !valid_language(source) {
            return Err("Kode bahasa sumber tidak valid".into());
        }
        if !valid_language(target) {
            return Err("Kode bahasa tujuan tidak valid".into());
        }
        if !info.languages.is_empty() {
            for l in [source, target] {
                let primary = l.split('-').next().unwrap_or(l);
                if l != crate::options::AUTO && !info.languages.iter().any(|x| x == l || x == primary) {
                    return Err(format!("Provider {} tidak mendukung bahasa {l}.", info.name));
                }
            }
        }
        Ok(())
    }

    /// Menerjemahkan satu batch. Hasil per teks divalidasi terpisah: satu hasil buruk tidak
    /// menggagalkan yang lain. `Err` berarti seluruh batch gagal (provider/timeout/kontrak).
    pub async fn translate_batch(&self, texts: &[String], source: &str, target: &str) -> Result<Vec<Result<String, String>>, ProviderError> {
        let info = self.info();
        let total: usize = texts.iter().map(|t| t.chars().count()).sum();
        if texts.is_empty() || texts.len() > info.max_batch_items || total > info.max_batch_chars || texts.iter().any(|t| t.chars().count() > MAX_INPUT_CHARS) {
            return Err(ProviderError::Invalid("batch melebihi batas yang diizinkan".into()));
        }
        let req = TranslateRequest { texts, source, target };
        let out = match tokio::time::timeout(self.timeout, self.provider.translate(req)).await {
            Err(_) => return Err(ProviderError::Timeout),
            Ok(r) => r?,
        };
        if out.len() != texts.len() {
            return Err(ProviderError::Invalid(format!("jumlah hasil ({}) berbeda dengan jumlah teks ({})", out.len(), texts.len())));
        }
        Ok(texts.iter().zip(out).map(|(src, o)| validate_translation(src, &o)).collect())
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
