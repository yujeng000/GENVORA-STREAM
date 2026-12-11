//! Opsi pemrosesan (terjemahan & dubbing) yang bisa dimatikan pengguna.
//!
//! Preferensi disimpan apa adanya; nilai yang benar-benar dipakai pipeline
//! dihitung lewat [`ProcessingOptions::effective`]. Dengan begitu mematikan
//! terjemahan tidak menghapus pilihan dubbing pengguna.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleMode {
    Off,
    Original,
    Translated,
    Both,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackMode {
    Original,
    Subtitled,
    Dubbed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProcessingOptions {
    pub translation_enabled: bool,
    pub dubbing_enabled: bool,
    pub subtitle_mode: SubtitleMode,
    pub target_language: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct EffectiveOptions {
    #[serde(flatten)]
    pub options: ProcessingOptions,
    pub playback_mode: PlaybackMode,
}

impl Default for ProcessingOptions {
    fn default() -> Self {
        Self {
            translation_enabled: true,
            dubbing_enabled: false,
            subtitle_mode: SubtitleMode::Both,
            target_language: "id".into(),
        }
    }
}

pub fn valid_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let primary_ok = matches!(parts.next(), Some(p) if (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic()));
    let rest_ok = parts.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()));
    primary_ok && rest_ok && tag.len() <= 16
}

impl ProcessingOptions {
    /// Merapikan input pengguna (bahasa tidak valid -> "id").
    pub fn sanitized(mut self) -> Self {
        self.target_language = self.target_language.trim().to_ascii_lowercase();
        if !valid_language(&self.target_language) {
            self.target_language = "id".into();
        }
        self
    }

    /// Nilai yang dipakai pipeline: dubbing butuh terjemahan, dan subtitle
    /// terjemahan hanya ada bila terjemahan aktif.
    pub fn effective(&self) -> EffectiveOptions {
        let mut o = self.clone();
        if !o.translation_enabled {
            o.dubbing_enabled = false;
            if matches!(o.subtitle_mode, SubtitleMode::Translated | SubtitleMode::Both) {
                o.subtitle_mode = SubtitleMode::Original;
            }
        }
        let playback_mode = if o.dubbing_enabled {
            PlaybackMode::Dubbed
        } else if o.translation_enabled && matches!(o.subtitle_mode, SubtitleMode::Translated | SubtitleMode::Both) {
            PlaybackMode::Subtitled
        } else {
            PlaybackMode::Original
        };
        EffectiveOptions { options: o, playback_mode }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_off_forces_dubbing_off_but_keeps_preference() {
        let pref = ProcessingOptions { translation_enabled: false, dubbing_enabled: true, ..Default::default() };
        let eff = pref.effective();
        assert!(!eff.options.dubbing_enabled);
        assert_eq!(eff.options.subtitle_mode, SubtitleMode::Original);
        assert_eq!(eff.playback_mode, PlaybackMode::Original);
        assert!(pref.dubbing_enabled, "preferensi asli tidak boleh berubah");
    }

    #[test]
    fn playback_modes() {
        let mut o = ProcessingOptions::default();
        assert_eq!(o.effective().playback_mode, PlaybackMode::Subtitled);
        o.dubbing_enabled = true;
        assert_eq!(o.effective().playback_mode, PlaybackMode::Dubbed);
        o.dubbing_enabled = false;
        o.subtitle_mode = SubtitleMode::Off;
        assert_eq!(o.effective().playback_mode, PlaybackMode::Original);
    }

    #[test]
    fn language_sanitizing() {
        let mk = |l: &str| ProcessingOptions { target_language: l.into(), ..Default::default() }.sanitized();
        assert_eq!(mk(" EN ").target_language, "en");
        assert_eq!(mk("pt-BR").target_language, "pt-br");
        assert_eq!(mk("../etc").target_language, "id");
        assert_eq!(mk("").target_language, "id");
    }
}
