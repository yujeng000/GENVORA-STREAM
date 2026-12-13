//! TTS Engine v0.5: antarmuka provider text-to-speech yang modular + validasi di sekitarnya.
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

use crate::{config::TtsConfig, options::valid_language, translation::BoxFuture};
pub use crate::translation::ProviderKind;
use serde::Serialize;
use std::{sync::Arc, time::Duration};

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

/// Membangun provider dari konfigurasi. `None` = TTS tidak dikonfigurasi (dubbing mati).
pub fn build_provider(cfg: &TtsConfig) -> Result<Option<Arc<dyn TtsProvider>>, String> {
    if let Some(v) = &cfg.voice {
        if !valid_voice(v) {
            return Err("GENVORA_TTS_VOICE tidak valid (maksimal 128 karakter, tanpa karakter kontrol)".into());
        }
    }
    let provider: Option<Arc<dyn TtsProvider>> = match cfg.provider.as_deref() {
        None => None,
        Some("mock") => Some(Arc::new(mock::MockTtsProvider::new())),
        Some("local") => Some(Arc::new(local::LocalTts::new(cfg)?)),
        Some(other) => return Err(format!("GENVORA_TTS_PROVIDER tidak dikenal: {other:?} (pilihan: mock, local)")),
    };
    // Suara bawaan yang tidak dikenal provider adalah kesalahan konfigurasi: gagal cepat, bukan saat job berjalan.
    if let (Some(p), Some(v)) = (&provider, &cfg.voice) {
        check_voice(p.info(), Some(v)).map_err(|e| format!("GENVORA_TTS_VOICE: {e}"))?;
    }
    Ok(provider)
}

fn check_voice(info: &TtsProviderInfo, voice: Option<&str>) -> Result<(), String> {
    match voice {
        None => Ok(()),
        Some(v) if !valid_voice(v) => Err("Nama suara tidak valid".into()),
        Some(v) if !info.voices.is_empty() && !info.voices.iter().any(|x| x == v) => Err(format!("Provider {} tidak memiliki suara {v:?} (pilihan: {}).", info.name, info.voices.join(", "))),
        Some(_) => Ok(()),
    }
}

pub struct TtsEngine {
    provider: Arc<dyn TtsProvider>,
    timeout: Duration,
    default_voice: Option<String>,
}

impl TtsEngine {
    pub fn new(provider: Arc<dyn TtsProvider>, timeout: Duration, default_voice: Option<String>) -> Self {
        Self { provider, timeout, default_voice }
    }

    pub fn info(&self) -> &TtsProviderInfo {
        self.provider.info()
    }

    pub fn default_voice(&self) -> Option<&str> {
        self.default_voice.as_deref()
    }

    pub async fn health(&self) -> Result<(), TtsError> {
        match tokio::time::timeout(Duration::from_millis(2500), self.provider.health()).await {
            Ok(r) => r,
            Err(_) => Err(TtsError::Timeout),
        }
    }

    /// Bahasa harus valid dan (bila provider membatasi) didukung; varian regional mengikuti bahasa dasar.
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

    pub fn check_voice(&self, voice: Option<&str>) -> Result<(), String> {
        check_voice(self.info(), voice)
    }

    /// Mengubah satu teks menjadi audio tervalidasi: teks tidak kosong dan terbatas, timeout
    /// diterapkan, hasil kosong/terlalu besar/ekstensi asing ditolak.
    pub async fn synthesize(&self, text: &str, language: &str, voice: Option<&str>) -> Result<SynthesizedAudio, TtsError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(TtsError::Invalid("teks segmen kosong".into()));
        }
        if text.chars().count() > MAX_INPUT_CHARS {
            return Err(TtsError::Invalid(format!("teks segmen melebihi batas {MAX_INPUT_CHARS} karakter")));
        }
        self.check_language(language).map_err(TtsError::Rejected)?;
        self.check_voice(voice).map_err(TtsError::Rejected)?;
        let req = SynthesizeRequest { text, language, voice };
        let mut audio = match tokio::time::timeout(self.timeout, self.provider.synthesize(req)).await {
            Err(_) => return Err(TtsError::Timeout),
            Ok(r) => r?,
        };
        if audio.bytes.is_empty() {
            return Err(TtsError::Invalid("provider mengembalikan audio kosong".into()));
        }
        if audio.bytes.len() > MAX_AUDIO_BYTES {
            return Err(TtsError::Invalid(format!("audio segmen melebihi batas {} MB", MAX_AUDIO_BYTES / (1024 * 1024))));
        }
        audio.extension = audio.extension.trim().trim_start_matches('.').to_ascii_lowercase();
        if !AUDIO_EXTENSIONS.contains(&audio.extension.as_str()) {
            return Err(TtsError::Invalid(format!("jenis audio {:?} tidak didukung (pilihan: {})", audio.extension, AUDIO_EXTENSIONS.join(", "))));
        }
        if audio.media_type.trim().is_empty() || audio.media_type.chars().any(char::is_control) {
            return Err(TtsError::Invalid("media type audio tidak valid".into()));
        }
        Ok(audio)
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
