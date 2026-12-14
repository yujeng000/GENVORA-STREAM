//! Provider TTS tiruan untuk pengembangan dan test. HASILNYA BUKAN SUARA: hanya nada sinus
//! deterministik yang durasinya mengikuti panjang teks, cukup untuk membuktikan pipeline
//! sintesis -> sinkronisasi -> trek dubbing. Dipilih lewat `GENVORA_TTS_PROVIDER=mock`;
//! API dan UI menandainya sebagai tiruan (`kind: "mock"`).
use super::{ProviderKind, SynthesizeRequest, SynthesizedAudio, TtsError, TtsProvider, TtsProviderInfo};
use crate::translation::BoxFuture;

pub const SAMPLE_RATE: u32 = 24_000;
/// Satu-satunya "suara" mock, dinamai jujur.
pub const MOCK_VOICE: &str = "mock-tone";

pub struct MockTtsProvider {
    info: TtsProviderInfo,
}

impl MockTtsProvider {
    pub fn new() -> Self {
        Self {
            info: TtsProviderInfo {
                id: "mock".into(),
                name: "Mock (tiruan, nada saja - bukan suara)".into(),
                kind: ProviderKind::Mock,
                languages: crate::translation::mock::LANGUAGES.iter().map(|s| s.to_string()).collect(),
                voices: vec![MOCK_VOICE.into()],
            },
        }
    }
}

impl Default for MockTtsProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// Durasi nada dari panjang teks (kira-kira kecepatan bicara, ~15 karakter per detik).
pub fn tone_duration_secs(text: &str) -> f64 {
    0.2 + text.chars().count() as f64 / 15.0
}

/// Kepala WAV PCM 16-bit mono (44 byte) untuk `data_len` byte sampel. Dipisah agar
/// hening panjang dapat ditulis mengalir tanpa menampung seluruh sampel di memori.
pub fn pcm_wav_header(sample_rate: u32, data_len: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(44);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // ukuran chunk fmt
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte per detik
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bit per sampel
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out
}

/// WAV PCM 16-bit mono dari sampel.
pub fn pcm_wav(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let mut out = pcm_wav_header(sample_rate, (samples.len() * 2) as u32);
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Nada deterministik: frekuensi dari isi teks/bahasa/suara, dengan fade di kedua ujung
/// agar tidak berbunyi klik. Teks yang sama selalu menghasilkan byte yang sama.
pub fn tone_wav(text: &str, language: &str, voice: Option<&str>) -> Vec<u8> {
    // Hash sederhana yang stabil antar versi (bukan DefaultHasher, yang tidak dijanjikan stabil).
    let mut h: u32 = 0x811c_9dc5;
    for b in language.bytes().chain(voice.unwrap_or(MOCK_VOICE).bytes()).chain(text.bytes()) {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    let freq = 180.0 + (h % 241) as f64; // 180..=420 Hz
    let total = (tone_duration_secs(text) * SAMPLE_RATE as f64).round() as usize;
    let fade = (SAMPLE_RATE as usize / 50).min(total / 2).max(1); // 20 ms
    let samples: Vec<i16> = (0..total)
        .map(|i| {
            let envelope = (i.min(total - 1 - i) as f64 / fade as f64).min(1.0);
            let v = (2.0 * std::f64::consts::PI * freq * i as f64 / SAMPLE_RATE as f64).sin();
            (v * envelope * 9000.0) as i16
        })
        .collect();
    pcm_wav(SAMPLE_RATE, &samples)
}

impl TtsProvider for MockTtsProvider {
    fn info(&self) -> &TtsProviderInfo {
        &self.info
    }

    fn synthesize<'a>(&'a self, req: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>> {
        let bytes = tone_wav(req.text, req.language, req.voice);
        Box::pin(async move { Ok(SynthesizedAudio { bytes, extension: "wav".into(), media_type: "audio/wav".into() }) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_seconds(bytes: &[u8]) -> f64 {
        let rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as f64;
        let data = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as f64;
        data / 2.0 / rate
    }

    #[test]
    fn mock_is_a_deterministic_tone_whose_duration_follows_the_text() {
        let a = tone_wav("Halo dunia", "id", None);
        assert_eq!(&a[..4], b"RIFF");
        assert_eq!(&a[8..12], b"WAVE");
        assert_eq!(a, tone_wav("Halo dunia", "id", None), "deterministik");
        assert_ne!(a, tone_wav("Teks lain sama panjang?", "id", None));
        assert!((wav_seconds(&a) - tone_duration_secs("Halo dunia")).abs() < 0.01);
        let long = tone_wav(&"kata ".repeat(30), "id", None);
        assert!(wav_seconds(&long) > wav_seconds(&a) + 5.0, "teks lebih panjang = nada lebih lama");
        assert!(wav_seconds(&tone_wav("x", "id", None)) >= 0.2, "teks sangat pendek tetap punya durasi");
        let p = MockTtsProvider::new();
        assert_eq!(p.info().kind, ProviderKind::Mock);
        assert!(p.info().name.contains("bukan suara"), "ditandai jujur: {}", p.info().name);
        assert_eq!(p.info().voices, vec![MOCK_VOICE.to_string()]);
    }
}
