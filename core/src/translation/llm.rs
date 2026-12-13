//! Bagian bersama untuk provider berbasis model bahasa (Hy-MT3 lewat llama.cpp, dan Ollama).

/// Perintah terjemahan resmi Hy-MT3 (prompt Inggris, tanpa system prompt). Nama bahasa tujuan harus lengkap, mis. "Indonesian".
pub fn prompt(target_name: &str, text: &str) -> String {
    format!("Translate the following text into {target_name}. Note that you should only output the translated result without any additional explanation:\n\n{text}")
}

/// Merapikan keluaran model: buang blok <think>...</think> bila ada dan spasi di tepi.
pub fn clean_output(raw: &str) -> String {
    let mut s = raw.to_string();
    while let (Some(a), Some(b)) = (s.find("<think>"), s.find("</think>")) {
        if b < a {
            break;
        }
        s.replace_range(a..b + "</think>".len(), "");
    }
    s.trim().to_string()
}

/// Terjemahan satu baris subtitle tidak boleh berubah drastis panjangnya; hasil yang jauh lebih panjang
/// hampir pasti penjelasan/halusinasi model, bukan terjemahan.
pub fn plausible(source: &str, out: &str) -> bool {
    let (s, o) = (source.chars().count().max(1), out.chars().count());
    o <= s * 8 + 40
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_matches_vendor_format() {
        let p = prompt("Indonesian", "Hello");
        assert!(p.starts_with("Translate the following text into Indonesian. Note that you should only output the translated result without any additional explanation:\n\nHello"));
    }

    #[test]
    fn strips_think_blocks_and_whitespace() {
        assert_eq!(clean_output("  <think>hmm</think>\nHalo dunia \n"), "Halo dunia");
        assert_eq!(clean_output("Halo"), "Halo");
    }

    #[test]
    fn rejects_runaway_output() {
        assert!(plausible("Hi", "Halo"));
        assert!(!plausible("Hi", &"x".repeat(500)));
    }
}
