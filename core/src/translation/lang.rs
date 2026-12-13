//! Tabel bahasa untuk provider LLM (nama bahasa Inggris dalam prompt) dan NLLB (kode FLORES-200).
//! Hanya bahasa yang diuji/umum dipakai; bahasa lain ditolak dengan pesan jelas, bukan diterjemahkan sembarangan.

/// (kode, nama Inggris untuk prompt Hy-MT3/Ollama, kode NLLB)
pub const LANGS: &[(&str, &str, &str)] = &[
    ("id", "Indonesian", "ind_Latn"),
    ("en", "English", "eng_Latn"),
    ("ms", "Malay", "zsm_Latn"),
    ("ja", "Japanese", "jpn_Jpan"),
    ("ko", "Korean", "kor_Hang"),
    ("zh", "Chinese", "zho_Hans"),
    ("es", "Spanish", "spa_Latn"),
    ("fr", "French", "fra_Latn"),
    ("de", "German", "deu_Latn"),
    ("ar", "Arabic", "arb_Arab"),
    ("pt", "Portuguese", "por_Latn"),
    ("ru", "Russian", "rus_Cyrl"),
    ("hi", "Hindi", "hin_Deva"),
    ("th", "Thai", "tha_Thai"),
    ("vi", "Vietnamese", "vie_Latn"),
    ("tr", "Turkish", "tur_Latn"),
    ("it", "Italian", "ita_Latn"),
    ("nl", "Dutch", "nld_Latn"),
    ("pl", "Polish", "pol_Latn"),
    ("uk", "Ukrainian", "ukr_Cyrl"),
];

fn primary(code: &str) -> String {
    code.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase()
}

pub fn english_name(code: &str) -> Option<&'static str> {
    let p = primary(code);
    LANGS.iter().find(|l| l.0 == p).map(|l| l.1)
}

pub fn codes() -> Vec<String> {
    LANGS.iter().map(|l| l.0.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_codes_and_regional_variants() {
        assert_eq!(english_name("id"), Some("Indonesian"));
        assert_eq!(english_name("EN-us"), Some("English"));
        assert_eq!(english_name("pt_BR"), Some("Portuguese"));
        assert_eq!(english_name("xx"), None);
        assert_eq!(english_name("auto"), None);
    }

    #[test]
    fn nllb_codes_look_like_flores() {
        for (_, _, n) in LANGS {
            assert!(n.len() == 8 && n.as_bytes()[3] == b'_', "{n}");
        }
    }
}
