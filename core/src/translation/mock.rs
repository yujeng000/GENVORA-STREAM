//! Provider tiruan untuk pengembangan dan test. HASILNYA BUKAN TERJEMAHAN NYATA.
//! Dipilih lewat `GENVORA_TRANSLATION_PROVIDER=mock`; UI menandainya sebagai tiruan.
use super::{BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider};

pub const LANGUAGES: [&str; 11] = ["id", "en", "ms", "ja", "ko", "zh", "es", "fr", "de", "ar", "pt"];

pub struct MockProvider {
    info: ProviderInfo,
}

impl MockProvider {
    pub fn new() -> Self {
        Self {
            info: ProviderInfo {
                id: "mock".into(),
                name: "Mock (tiruan, bukan terjemahan nyata)".into(),
                kind: ProviderKind::Mock,
                supports_auto_detect: true,
                max_batch_items: 16,
                max_batch_chars: 8000,
                languages: LANGUAGES.iter().map(|s| s.to_string()).collect(),
            },
        }
    }
}

impl Default for MockProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TranslationProvider for MockProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    /// Deterministik: `[<tujuan>] <teks asli>`.
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        let out = req.texts.iter().map(|t| format!("[{}] {}", req.target, t)).collect();
        Box::pin(async move { Ok(out) })
    }
}
