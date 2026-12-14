//! TTS Engine (v0.5, rantai provider v0.6): antarmuka provider text-to-speech yang modular + validasi di sekitarnya.
//!
//! Provider hanya tahu cara mengubah satu teks menjadi byte audio. Semua hal lain (batas panjang
//! teks, timeout, bahasa/suara yang didukung, batas ukuran dan jenis audio hasil) dijaga di sini
//! agar provider baru cukup mengimplementasikan [`TtsProvider`].
//! Tidak ada engine TTS nyata yang dibundel: `mock` menghasilkan nada tiruan (BUKAN suara), dan
//! `local` adalah adapter HTTP ke worker TTS milik operator. Mati tanpa konfigurasi, sehingga
//! tidak ada teks yang dikirim ke mana pun dan tidak ada layanan berbayar yang dipakai diam-diam.
//! API key hanya hidup di sisi backend (lihat [`crate::config::Secret`]) dan tidak pernah masuk log/respons.
pub mod local;
pub mod mock;

use crate::{
    config::{Secret, TtsConfig, TtsProviderConfig},
    options::valid_language,
    providers::{self, CallResult, HealthCache, ProviderRef, ProviderSession, ProviderStatus},
    translation::BoxFuture,
};
pub use crate::translation::ProviderKind;
use serde::Serialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

/// Batas satu teks masukan (sama dengan batas hasil terjemahan per segmen).
pub const MAX_INPUT_CHARS: usize = crate::translation::MAX_OUTPUT_CHARS;
/// Batas ukuran audio satu segmen; lebih besar dari ini dianggap hasil tidak valid.
pub const MAX_AUDIO_BYTES: usize = 32 * 1024 * 1024;
/// Ekstensi audio segmen yang diterima (semuanya dapat dinormalisasi FFmpeg).
pub const AUDIO_EXTENSIONS: [&str; 4] = ["wav", "mp3", "ogg", "m4a"];

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct TtsProviderInfo {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    /// Daftar bahasa yang didukung; kosong = tidak dibatasi (provider sendiri yang menolak).
    pub languages: Vec<String>,
    /// Daftar suara yang dikenal; kosong = tidak dibatasi (provider sendiri yang menolak).
    pub voices: Vec<String>,
}

pub struct SynthesizeRequest<'a> {
    pub text: &'a str,
    pub language: &'a str,
    /// `None` = suara bawaan provider.
    pub voice: Option<&'a str>,
}

/// Audio satu segmen dari provider. `extension` tanpa titik (mis. `wav`).
#[derive(Clone, Debug)]
pub struct SynthesizedAudio {
    pub bytes: Vec<u8>,
    pub extension: String,
    pub media_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsError {
    /// Provider tidak dapat dihubungi / sedang sibuk (layak dicoba lagi nanti).
    Unavailable(String),
    /// Provider menolak permintaan (bahasa/suara tidak didukung, kuota, dll).
    Rejected(String),
    /// Respons provider tidak sesuai kontrak (kosong, terlalu besar, jenis audio asing, dll).
    Invalid(String),
    Timeout,
}

impl std::fmt::Display for TtsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TtsError::Unavailable(m) => write!(f, "Provider TTS tidak tersedia: {m}"),
            TtsError::Rejected(m) => write!(f, "Provider TTS menolak permintaan: {m}"),
            TtsError::Invalid(m) => write!(f, "Respons provider TTS tidak valid: {m}"),
            TtsError::Timeout => write!(f, "Provider TTS tidak merespons (timeout)"),
        }
    }
}

impl TtsError {
    pub fn class(&self) -> &'static str {
        match self {
            TtsError::Unavailable(_) => "unavailable",
            TtsError::Rejected(_) => "rejected",
            TtsError::Invalid(_) => "invalid",
            TtsError::Timeout => "timeout",
        }
    }
    pub fn scrubbed(self, secret: Option<&Secret>, text: &str) -> Self {
        let clean = |m: String| providers::scrub(&m, secret, &[text]);
        match self {
            TtsError::Unavailable(m) => TtsError::Unavailable(clean(m)),
            TtsError::Rejected(m) => TtsError::Rejected(clean(m)),
            TtsError::Invalid(m) => TtsError::Invalid(clean(m)),
            TtsError::Timeout => TtsError::Timeout,
        }
    }
}

pub trait TtsProvider: Send + Sync {
    fn info(&self) -> &TtsProviderInfo;
    /// Satu teks -> byte audio. Engine memeriksa ukuran dan jenis hasilnya.
    fn synthesize<'a>(&'a self, req: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>>;
    /// Pemeriksaan ringan apakah provider dapat dijangkau (untuk status di UI).
    fn health(&self) -> BoxFuture<'_, Result<(), TtsError>> {
        Box::pin(async { Ok(()) })
    }
}

/// Nama suara yang wajar: tidak kosong, terbatas, tanpa karakter kontrol (masuk JSON dan sidik jari).
pub fn valid_voice(v: &str) -> bool {
    !v.trim().is_empty() && v.chars().count() <= 128 && !v.chars().any(char::is_control)
}

/// Bentuk per-provider dari konfigurasi tunggal lama.
pub fn single_config(cfg: &TtsConfig, id: &str) -> TtsProviderConfig {
    TtsProviderConfig {
        id: id.into(),
        url: cfg.url.clone(),
        api_key: cfg.api_key.clone(),
        timeout_secs: cfg.timeout_secs,
        allow_remote: cfg.allow_remote,
        env_prefix: "GENVORA_TTS".into(),
    }
}

fn build_one(cfg: &TtsProviderConfig) -> Result<Arc<dyn TtsProvider>, String> {
    Ok(match cfg.id.as_str() {
        "mock" => Arc::new(mock::MockTtsProvider::new()),
        "local" | "local2" => Arc::new(local::LocalTts::from_provider(cfg)?),
        other => return Err(format!("provider TTS tidak dikenal: {other:?}")),
    })
}

fn check_default_voice(cfg: &TtsConfig, infos: &[&TtsProviderInfo]) -> Result<(), String> {
    if let Some(v) = &cfg.voice {
        if !valid_voice(v) {
            return Err("GENVORA_TTS_VOICE tidak valid (maksimal 128 karakter, tanpa karakter kontrol)".into());
        }
        // Suara bawaan yang tidak dikenal satu pun provider adalah kesalahan
        // konfigurasi: gagal cepat, bukan saat job berjalan. Dikenal sebagian
        // rantai boleh; provider lain hanya tidak layak untuk suara itu.
        if !infos.is_empty() && !infos.iter().any(|i| check_voice(i, Some(v)).is_ok()) {
            return Err(format!("GENVORA_TTS_VOICE: {}", check_voice(infos[0], Some(v)).unwrap_err()));
        }
    }
    Ok(())
}

/// Membangun satu provider dari konfigurasi tunggal. `None` = TTS tidak dikonfigurasi.
pub fn build_provider(cfg: &TtsConfig) -> Result<Option<Arc<dyn TtsProvider>>, String> {
    let chain = cfg.resolved()?;
    match chain.len() {
        0 => {
            check_default_voice(cfg, &[])?;
            Ok(None)
        }
        1 => {
            let p = build_one(&chain[0])?;
            check_default_voice(cfg, &[p.info()])?;
            Ok(Some(p))
        }
        _ => Err("rantai TTS lebih dari satu provider; gunakan build_chain".into()),
    }
}

/// Membangun seluruh rantai terurut (`local2` = instans kedua adapter worker
/// HTTP yang sama). Satu provider salah konfigurasi menggagalkan semuanya.
pub fn build_chain(cfg: &TtsConfig) -> Result<Option<Vec<TtsNode>>, String> {
    let chain = cfg.resolved()?;
    if chain.is_empty() {
        check_default_voice(cfg, &[])?;
        return Ok(None);
    }
    let mut nodes = Vec::with_capacity(chain.len());
    for c in &chain {
        let mut node = TtsNode::new(build_one(c)?, Duration::from_secs(c.timeout_secs));
        node.secret = c.api_key.clone();
        nodes.push(node);
    }
    check_default_voice(cfg, &nodes.iter().map(TtsNode::info).collect::<Vec<_>>())?;
    Ok(Some(nodes))
}

fn check_voice(info: &TtsProviderInfo, voice: Option<&str>) -> Result<(), String> {
    match voice {
        None => Ok(()),
        Some(v) if !valid_voice(v) => Err("Nama suara tidak valid".into()),
        Some(v) if !info.voices.is_empty() && !info.voices.iter().any(|x| x == v) => Err(format!("Provider {} tidak memiliki suara {v:?} (pilihan: {}).", info.name, info.voices.join(", "))),
        Some(_) => Ok(()),
    }
}

/// Satu provider TTS dalam rantai: timeout sendiri, semaphore 1, cache health sendiri.
#[derive(Clone)]
pub struct TtsNode {
    provider: Arc<dyn TtsProvider>,
    timeout: Duration,
    gate: Arc<tokio::sync::Semaphore>,
    secret: Option<Secret>,
    health: HealthCache,
}

impl TtsNode {
    pub fn new(provider: Arc<dyn TtsProvider>, timeout: Duration) -> Self {
        Self { provider, timeout, gate: Arc::new(tokio::sync::Semaphore::new(1)), secret: None, health: HealthCache::default() }
    }
    pub fn info(&self) -> &TtsProviderInfo {
        self.provider.info()
    }
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
    pub fn provider_ref(&self) -> ProviderRef {
        ProviderRef::new(&self.info().id, &self.info().name, self.info().kind)
    }
    pub fn check_language(&self, language: &str) -> Result<(), String> {
        let info = self.info();
        if !valid_language(language) {
            return Err("Kode bahasa dubbing tidak valid".into());
        }
        let primary = language.split('-').next().unwrap_or(language);
        if !info.languages.is_empty() && !info.languages.iter().any(|x| x == language || x == primary) {
            return Err(format!("Provider {} tidak mendukung bahasa {language}.", info.name));
        }
        Ok(())
    }
    pub fn eligible(&self, language: &str, voice: Option<&str>) -> bool {
        self.check_language(language).is_ok() && check_voice(self.info(), voice).is_ok()
    }

    async fn health(&self) -> (u64, Result<(), String>) {
        let (provider, secret) = (self.provider.clone(), self.secret.clone());
        self.health
            .get_or_check(move || async move {
                match tokio::time::timeout(providers::HEALTH_TIMEOUT, provider.health()).await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e)) => Err(providers::scrub(&e.to_string(), secret.as_ref(), &[])),
                    Err(_) => Err(TtsError::Timeout.to_string()),
                }
            })
            .await
    }

    /// Satu panggilan fisik + validasi byte audio. `None` = dibatalkan.
    async fn synthesize_once(&self, text: &str, language: &str, voice: Option<&str>, cancel: Option<&CancellationToken>) -> Option<(Result<SynthesizedAudio, TtsError>, Duration)> {
        let _permit = providers::cancellable(cancel, self.gate.acquire()).await?.ok()?;
        let started = Instant::now();
        let req = SynthesizeRequest { text, language, voice };
        let out = providers::cancellable(cancel, tokio::time::timeout(self.timeout, self.provider.synthesize(req))).await?;
        let result = match out {
            Err(_) => Err(TtsError::Timeout),
            Ok(Err(e)) => Err(e),
            Ok(Ok(mut audio)) => {
                if audio.bytes.is_empty() {
                    return Some((Err(TtsError::Invalid("provider mengembalikan audio kosong".into())), started.elapsed()));
                }
                if audio.bytes.len() > MAX_AUDIO_BYTES {
                    return Some((Err(TtsError::Invalid(format!("audio segmen melebihi batas {} MB", MAX_AUDIO_BYTES / (1024 * 1024)))), started.elapsed()));
                }
                audio.extension = audio.extension.trim().trim_start_matches('.').to_ascii_lowercase();
                if !AUDIO_EXTENSIONS.contains(&audio.extension.as_str()) {
                    return Some((Err(TtsError::Invalid(format!("jenis audio {:?} tidak didukung (pilihan: {})", audio.extension, AUDIO_EXTENSIONS.join(", ")))), started.elapsed()));
                }
                if audio.media_type.trim().is_empty() || audio.media_type.chars().any(char::is_control) {
                    return Some((Err(TtsError::Invalid("media type audio tidak valid".into())), started.elapsed()));
                }
                Ok(audio)
            }
        };
        Some((result, started.elapsed()))
    }
}

/// Hasil validasi audio oleh pemanggil (menulis berkas + ffprobe): audio yang
/// tidak valid adalah kegagalan provider (`invalid`, layak fallback), sedangkan
/// kegagalan disk lokal bukan salah provider dan tidak di-fallback.
#[derive(Debug)]
pub enum AudioValidationError {
    Invalid(String),
    Local(String),
}

#[derive(Debug)]
pub enum TtsCallError {
    Provider(TtsError),
    Local(String),
}

pub struct TtsEngine {
    nodes: Vec<TtsNode>,
    retries: u32,
    backoff: Duration,
    default_voice: Option<String>,
}

impl TtsEngine {
    /// Konstruktor tunggal lama (v0.5): rantai satu provider.
    pub fn new(provider: Arc<dyn TtsProvider>, timeout: Duration, default_voice: Option<String>) -> Self {
        Self { nodes: vec![TtsNode::new(provider, timeout)], retries: 1, backoff: Duration::from_millis(1000), default_voice }
    }

    pub fn chain(nodes: Vec<TtsNode>, retries: u32, backoff: Duration, default_voice: Option<String>) -> Result<Self, String> {
        providers::validate_chain(&nodes.iter().map(TtsNode::provider_ref).collect::<Vec<_>>(), "TTS")?;
        Ok(Self { nodes, retries: retries.clamp(0, 3), backoff: backoff.min(Duration::from_secs(10)), default_voice })
    }

    pub fn with_retry_policy(mut self, retries: u32, backoff: Duration) -> Self {
        self.retries = retries.clamp(0, 3);
        self.backoff = backoff.min(Duration::from_secs(10));
        self
    }

    pub fn info(&self) -> &TtsProviderInfo {
        self.nodes[0].info()
    }
    pub fn nodes(&self) -> &[TtsNode] {
        &self.nodes
    }
    pub fn refs(&self) -> Vec<ProviderRef> {
        self.nodes.iter().map(TtsNode::provider_ref).collect()
    }
    pub fn retries(&self) -> u32 {
        self.retries
    }
    pub fn default_voice(&self) -> Option<&str> {
        self.default_voice.as_deref()
    }

    pub async fn health_all(&self) -> Vec<ProviderStatus<TtsProviderInfo>> {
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

    /// Minimal satu provider mendukung bahasa ini.
    pub fn check_language(&self, language: &str) -> Result<(), String> {
        if !valid_language(language) {
            return Err("Kode bahasa dubbing tidak valid".into());
        }
        if self.nodes.iter().any(|n| n.check_language(language).is_ok()) {
            Ok(())
        } else {
            Err(format!("Provider TTS yang terkonfigurasi tidak mendukung bahasa {language}."))
        }
    }

    /// Minimal satu provider mengenal suara ini (daftar kosong = tidak dibatasi).
    pub fn check_voice(&self, voice: Option<&str>) -> Result<(), String> {
        match voice {
            Some(v) if !valid_voice(v) => Err("Nama suara tidak valid".into()),
            _ if self.nodes.iter().any(|n| check_voice(n.info(), voice).is_ok()) => Ok(()),
            _ => check_voice(self.info(), voice),
        }
    }

    pub fn eligible(&self, language: &str, voice: Option<&str>) -> Vec<usize> {
        self.nodes.iter().enumerate().filter(|(_, n)| n.eligible(language, voice)).map(|(i, _)| i).collect()
    }

    /// Bahasa + suara harus dapat dilayani provider yang SAMA, bukan masing-masing
    /// oleh provider berbeda.
    pub fn check(&self, language: &str, voice: Option<&str>) -> Result<(), String> {
        self.check_language(language)?;
        self.check_voice(voice)?;
        if self.eligible(language, voice).is_empty() {
            return Err(format!("Tidak ada satu provider TTS yang mendukung bahasa {language} dan suara yang dipilih sekaligus."));
        }
        Ok(())
    }

    fn check_text<'a>(&self, text: &'a str) -> Result<&'a str, TtsError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(TtsError::Invalid("teks segmen kosong".into()));
        }
        if text.chars().count() > MAX_INPUT_CHARS {
            return Err(TtsError::Invalid(format!("teks segmen melebihi batas {MAX_INPUT_CHARS} karakter")));
        }
        Ok(text)
    }

    /// Satu panggilan ke provider utama tanpa retry/fallback (jalur lama/test).
    pub async fn synthesize(&self, text: &str, language: &str, voice: Option<&str>) -> Result<SynthesizedAudio, TtsError> {
        let text = self.check_text(text)?;
        let node = &self.nodes[0];
        node.check_language(language).map_err(TtsError::Rejected)?;
        check_voice(node.info(), voice).map_err(TtsError::Rejected)?;
        node.synthesize_once(text, language, voice, None).await.expect("tanpa token pembatalan tidak dapat dibatalkan").0
    }

    /// Panggilan job ke satu provider, termasuk validasi audio pemanggil
    /// (ffprobe) sebagai bagian percobaan yang sama: audio tidak valid dicatat
    /// `invalid` dan menggerakkan circuit, lalu pemanggil fallback. Retry hanya
    /// untuk `Unavailable`; timeout/rejected/invalid tidak di-retry di sini.
    #[allow(clippy::too_many_arguments)]
    pub async fn call_validated<T, F>(
        &self,
        session: &ProviderSession,
        node_index: usize,
        text: &str,
        language: &str,
        voice: Option<&str>,
        cancel: &CancellationToken,
        mut validate: F,
    ) -> CallResult<T, TtsCallError>
    where
        F: FnMut(SynthesizedAudio) -> BoxFuture<'static, Result<T, AudioValidationError>>,
    {
        let node = &self.nodes[node_index];
        let text = match self.check_text(text) {
            Ok(t) => t,
            Err(e) => return CallResult::Done(Err(TtsCallError::Provider(e))),
        };
        if session.circuit_open(&node.info().id) {
            return CallResult::CircuitOpen;
        }
        let mut attempt = 1;
        loop {
            let Some((result, provider_duration)) = node.synthesize_once(text, language, voice, Some(cancel)).await else {
                return CallResult::Cancelled;
            };
            // Validasi (disk + ffprobe) tidak dibatalkan di tengah: berkas segmen
            // tidak boleh tertinggal setengah tertulis tanpa status.
            let validating = Instant::now();
            let outcome: Result<T, TtsCallError> = match result {
                Err(e) => Err(TtsCallError::Provider(e.scrubbed(node.secret.as_ref(), text))),
                Ok(audio) => match validate(audio).await {
                    Ok(v) => Ok(v),
                    Err(AudioValidationError::Invalid(m)) => Err(TtsCallError::Provider(TtsError::Invalid(m))),
                    Err(AudioValidationError::Local(m)) => Err(TtsCallError::Local(m)),
                },
            };
            let (class, succeeded, error) = match &outcome {
                Ok(_) => (None, 1, None),
                // Provider memenuhi kontrak; yang gagal disk lokal.
                Err(TtsCallError::Local(_)) => (None, 1, None),
                Err(TtsCallError::Provider(e)) => (Some(e.class()), 0, Some(e.to_string())),
            };
            session.record(&node.info().id, attempt, class, 1, succeeded, provider_duration + validating.elapsed(), error).await;
            match outcome {
                Err(TtsCallError::Provider(TtsError::Unavailable(_))) if attempt <= self.retries && !session.circuit_open(&node.info().id) => {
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

    struct Fixed(TtsProviderInfo, SynthesizedAudio);
    impl TtsProvider for Fixed {
        fn info(&self) -> &TtsProviderInfo {
            &self.0
        }
        fn synthesize<'a>(&'a self, _r: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>> {
            let a = self.1.clone();
            Box::pin(async move { Ok(a) })
        }
    }

    fn info() -> TtsProviderInfo {
        TtsProviderInfo { id: "fixed".into(), name: "Fixed".into(), kind: ProviderKind::Mock, languages: vec!["id".into(), "pt".into()], voices: vec!["satu".into()] }
    }
    fn engine(audio: SynthesizedAudio) -> TtsEngine {
        TtsEngine::new(Arc::new(Fixed(info(), audio)), Duration::from_secs(1), None)
    }
    fn wav(bytes: Vec<u8>) -> SynthesizedAudio {
        SynthesizedAudio { bytes, extension: ".WAV".into(), media_type: "audio/wav".into() }
    }

    #[tokio::test]
    async fn engine_validates_input_language_voice_and_output() {
        let e = engine(wav(vec![1, 2, 3]));
        assert_eq!(e.synthesize("Halo", "id", None).await.unwrap().extension, "wav", "ekstensi dinormalisasi");
        assert!(e.synthesize("Halo", "pt-br", Some("satu")).await.is_ok(), "varian regional mengikuti bahasa dasar");
        assert!(matches!(e.synthesize("   ", "id", None).await, Err(TtsError::Invalid(_))), "teks kosong");
        assert!(matches!(e.synthesize(&"x".repeat(MAX_INPUT_CHARS + 1), "id", None).await, Err(TtsError::Invalid(_))), "teks terlalu panjang");
        assert!(matches!(e.synthesize("Halo", "xx", None).await, Err(TtsError::Rejected(_))), "bahasa tidak didukung");
        assert!(matches!(e.synthesize("Halo", "../x", None).await, Err(TtsError::Rejected(_))), "kode bahasa tidak valid");
        assert!(matches!(e.synthesize("Halo", "id", Some("tidak-ada")).await, Err(TtsError::Rejected(_))), "suara tidak dikenal");
        assert!(matches!(engine(wav(vec![])).synthesize("Halo", "id", None).await, Err(TtsError::Invalid(_))), "audio kosong ditolak");
        assert!(matches!(engine(wav(vec![0; MAX_AUDIO_BYTES + 1])).synthesize("Halo", "id", None).await, Err(TtsError::Invalid(_))), "audio terlalu besar ditolak");
        let asing = SynthesizedAudio { bytes: vec![1], extension: "exe".into(), media_type: "audio/x".into() };
        assert!(matches!(engine(asing).synthesize("Halo", "id", None).await, Err(TtsError::Invalid(_))), "ekstensi asing ditolak");
    }

    #[tokio::test]
    async fn engine_times_out_slow_providers() {
        struct Slow(TtsProviderInfo);
        impl TtsProvider for Slow {
            fn info(&self) -> &TtsProviderInfo {
                &self.0
            }
            fn synthesize<'a>(&'a self, _r: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>> {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    Ok(wav(vec![1]))
                })
            }
        }
        let e = TtsEngine::new(Arc::new(Slow(info())), Duration::from_millis(100), None);
        assert_eq!(e.synthesize("Halo", "id", None).await.unwrap_err(), TtsError::Timeout);
    }

    #[test]
    fn provider_config_fails_fast_and_off_by_default() {
        assert!(build_provider(&TtsConfig::default()).unwrap().is_none(), "tanpa konfigurasi = mati");
        let bad = TtsConfig { provider: Some("cloud-mahal".into()), ..Default::default() };
        assert!(build_provider(&bad).is_err());
        let no_url = TtsConfig { provider: Some("local".into()), ..Default::default() };
        assert!(build_provider(&no_url).is_err(), "local tanpa URL ditolak");
        let bad_voice = TtsConfig { provider: Some("mock".into()), voice: Some("suara-asli".into()), ..Default::default() };
        assert!(build_provider(&bad_voice).is_err(), "suara bawaan tidak dikenal provider");
        assert!(build_provider(&TtsConfig { provider: Some("mock".into()), ..Default::default() }).unwrap().is_some());
    }
}
