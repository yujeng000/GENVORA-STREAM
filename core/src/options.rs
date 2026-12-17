//! Opsi pemrosesan (terjemahan & subtitle) yang bisa dimatikan pengguna.
//!
//! Preferensi disimpan apa adanya; nilai yang benar-benar dipakai pipeline
//! dihitung lewat [`ProcessingOptions::effective`].
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Nilai field JSON lama yang dipertahankan inert demi rollback (Pilihan A
/// v0.12.0): terbaca dari berkas/payload lama dan ditulis ulang apa adanya ke
/// berkas yang sama oleh storage, tetapi tidak pernah diekspos API
/// (`skip_serializing` pada field pemakainya) dan tidak dipakai perilaku apa
/// pun. `None` di dalam berarti field tidak ada sama sekali, sehingga
/// ketiadaan pun dipertahankan; nilai JSON apa pun (termasuk `null`) yang
/// memang ada disimpan persis seperti semula.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyInertValue(Option<serde_json::Value>);

impl LegacyInertValue {
    pub fn is_absent(&self) -> bool {
        self.0.is_none()
    }
    pub fn as_value(&self) -> Option<&serde_json::Value> {
        self.0.as_ref()
    }
}

impl Serialize for LegacyInertValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(v) => v.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for LegacyInertValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Field yang hadir selalu menjadi Some, termasuk bila nilainya null;
        // field yang tidak hadir diisi Default (absent) oleh serde.
        Ok(Self(Some(serde_json::Value::deserialize(deserializer)?)))
    }
}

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
}

/// Nilai khusus bahasa sumber: biarkan transkrip/provider yang menentukan.
pub const AUTO: &str = "auto";

fn auto_language() -> String {
    AUTO.into()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProcessingOptions {
    pub translation_enabled: bool,
    /// Saklar lama v0.5 di `settings.json`/payload lama: inert, tidak
    /// diekspos API, hanya ditulis ulang apa adanya oleh storage.
    #[serde(default, skip_serializing)]
    pub dubbing_enabled: LegacyInertValue,
    pub subtitle_mode: SubtitleMode,
    /// Bahasa tujuan default (v0.4: juga dipakai sebagai default per video).
    pub target_language: String,
    /// Bahasa sumber terjemahan: `auto` (ikuti bahasa transkrip) atau kode bahasa. Berkas lama tanpa field ini = `auto`.
    #[serde(default = "auto_language")]
    pub source_language: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EffectiveOptions {
    #[serde(flatten)]
    pub options: ProcessingOptions,
    pub playback_mode: PlaybackMode,
}

impl Default for ProcessingOptions {
    fn default() -> Self {
        Self {
            translation_enabled: true,
            dubbing_enabled: LegacyInertValue::default(),
            subtitle_mode: SubtitleMode::Both,
            target_language: "id".into(),
            source_language: AUTO.into(),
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
        self.source_language = self.source_language.trim().to_ascii_lowercase();
        if self.source_language != AUTO && !valid_language(&self.source_language) {
            self.source_language = AUTO.into();
        }
        self
    }

    /// Validasi ketat untuk field yang baru di v0.4 (bahasa sumber): kode tidak valid ditolak, bukan diubah diam-diam.
    pub fn validate_source(&self) -> Result<(), String> {
        let s = self.source_language.trim().to_ascii_lowercase();
        if s == AUTO || valid_language(&s) {
            Ok(())
        } else {
            Err("Kode bahasa sumber tidak valid (gunakan \"auto\" atau kode seperti en, ja, pt-br)".into())
        }
    }

    /// Terapkan override per video di atas pengaturan global. Hanya field yang diisi yang menimpa.
    /// Field inert lama pada override sengaja tidak diterapkan ke mana pun.
    pub fn with_overrides(&self, ov: &VideoOverrides) -> ProcessingOptions {
        let mut o = self.clone();
        if let Some(v) = ov.translation_enabled {
            o.translation_enabled = v;
        }
        if let Some(v) = &ov.source_language {
            o.source_language = v.clone();
        }
        if let Some(v) = &ov.target_language {
            o.target_language = v.clone();
        }
        if let Some(v) = ov.subtitle_mode {
            o.subtitle_mode = v;
        }
        o
    }

    /// Nilai yang dipakai pipeline: subtitle terjemahan hanya ada bila
    /// terjemahan aktif.
    pub fn effective(&self) -> EffectiveOptions {
        let mut o = self.clone();
        if !o.translation_enabled && matches!(o.subtitle_mode, SubtitleMode::Translated | SubtitleMode::Both) {
            o.subtitle_mode = SubtitleMode::Original;
        }
        let playback_mode = if o.translation_enabled && matches!(o.subtitle_mode, SubtitleMode::Translated | SubtitleMode::Both) {
            PlaybackMode::Subtitled
        } else {
            PlaybackMode::Original
        };
        EffectiveOptions { options: o, playback_mode }
    }
}

/// Override per video (v0.4). `None` = ikuti pengaturan global. Disimpan di metadata media.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct VideoOverrides {
    #[serde(default)]
    pub translation_enabled: Option<bool>,
    /// Saklar lama v0.5 di `meta.json`/payload lama: inert, tidak diekspos
    /// API, hanya ditulis ulang apa adanya oleh storage.
    #[serde(default, skip_serializing)]
    pub dubbing_enabled: LegacyInertValue,
    #[serde(default)]
    pub source_language: Option<String>,
    #[serde(default)]
    pub target_language: Option<String>,
    #[serde(default)]
    pub subtitle_mode: Option<SubtitleMode>,
}

impl VideoOverrides {
    /// Kosong dari sisi perilaku aktif; field inert lama tidak dihitung
    /// (kehadirannya ditangani terpisah agar tetap tersimpan di berkas).
    pub fn is_empty(&self) -> bool {
        self.translation_enabled.is_none()
            && self.source_language.is_none()
            && self.target_language.is_none()
            && self.subtitle_mode.is_none()
    }

    /// Validasi ketat + normalisasi (huruf kecil). Kode bahasa tidak valid -> error, tidak diam-diam diganti.
    pub fn validated(mut self) -> Result<Self, String> {
        if let Some(s) = self.source_language.take() {
            let s = s.trim().to_ascii_lowercase();
            if s != AUTO && !valid_language(&s) {
                return Err("Kode bahasa sumber tidak valid (gunakan \"auto\" atau kode seperti en, ja, pt-br)".into());
            }
            self.source_language = Some(s);
        }
        if let Some(t) = self.target_language.take() {
            let t = t.trim().to_ascii_lowercase();
            if t == AUTO || !valid_language(&t) {
                return Err("Kode bahasa tujuan tidak valid (contoh: id, en, pt-br)".into());
            }
            self.target_language = Some(t);
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_off_downgrades_subtitle_mode_but_keeps_preference() {
        let pref = ProcessingOptions { translation_enabled: false, ..Default::default() };
        let eff = pref.effective();
        assert_eq!(eff.options.subtitle_mode, SubtitleMode::Original);
        assert_eq!(eff.playback_mode, PlaybackMode::Original);
        assert_eq!(pref.subtitle_mode, SubtitleMode::Both, "preferensi asli tidak boleh berubah");
    }

    #[test]
    fn playback_modes() {
        let mut o = ProcessingOptions::default();
        assert_eq!(o.effective().playback_mode, PlaybackMode::Subtitled);
        o.subtitle_mode = SubtitleMode::Off;
        assert_eq!(o.effective().playback_mode, PlaybackMode::Original);
        o.translation_enabled = false;
        o.subtitle_mode = SubtitleMode::Both;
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

    #[test]
    fn source_language_defaults_to_auto_for_old_settings_files() {
        let old = r#"{"translation_enabled":true,"subtitle_mode":"both","target_language":"id"}"#;
        let o: ProcessingOptions = serde_json::from_str(old).unwrap();
        assert_eq!(o.source_language, "auto");
        assert!(o.dubbing_enabled.is_absent());
        let mk = |l: &str| ProcessingOptions { source_language: l.into(), ..Default::default() };
        assert_eq!(mk(" EN ").sanitized().source_language, "en");
        assert_eq!(mk("../x").sanitized().source_language, "auto");
        assert!(mk("../x").validate_source().is_err());
        assert!(mk("auto").validate_source().is_ok() && mk("pt-br").validate_source().is_ok());
    }

    #[test]
    fn legacy_dubbing_field_is_inert_and_never_serialized() {
        // Nilai lama apa pun terbaca apa adanya (termasuk bukan bool), tidak
        // mengubah perilaku, dan tidak pernah ikut serialisasi API.
        for raw in ["true", "false", "null", "\"ya\"", "1"] {
            let old = format!(r#"{{"translation_enabled":true,"dubbing_enabled":{raw},"subtitle_mode":"both","target_language":"id"}}"#);
            let o: ProcessingOptions = serde_json::from_str(&old).unwrap();
            assert_eq!(o.dubbing_enabled.as_value(), Some(&serde_json::from_str::<serde_json::Value>(raw).unwrap()), "{raw}");
            assert_eq!(o.effective().playback_mode, PlaybackMode::Subtitled, "field lama tidak berpengaruh: {raw}");
            let api = serde_json::to_string(&o).unwrap();
            assert!(!api.contains("dubbing_enabled"), "tidak diekspos: {api}");
            let eff = serde_json::to_string(&o.effective()).unwrap();
            assert!(!eff.contains("dubbing_enabled") && !eff.contains("dubbed"), "{eff}");
        }
        let ov: VideoOverrides = serde_json::from_str(r#"{"dubbing_enabled":true}"#).unwrap();
        assert_eq!(ov.dubbing_enabled.as_value(), Some(&serde_json::json!(true)));
        assert!(ov.is_empty(), "inert saja = tidak ada override aktif");
        assert!(!serde_json::to_string(&ov).unwrap().contains("dubbing_enabled"));
        assert_eq!(
            ProcessingOptions::default().with_overrides(&ov).effective().playback_mode,
            PlaybackMode::Subtitled,
            "override inert tidak diterapkan"
        );
    }

    #[test]
    fn overrides_only_replace_fields_that_are_set_and_never_touch_global() {
        let global = ProcessingOptions::default(); // ON, auto, id, both
        let b = VideoOverrides { target_language: Some("en".into()), ..Default::default() };
        let eff = global.with_overrides(&b);
        assert_eq!((eff.target_language.as_str(), eff.translation_enabled, eff.source_language.as_str()), ("en", true, "auto"));
        assert_eq!(global.target_language, "id", "global tidak berubah");
        let c = VideoOverrides { translation_enabled: Some(false), ..Default::default() };
        let eff = global.with_overrides(&c).effective();
        assert!(!eff.options.translation_enabled);
        assert_eq!(eff.options.subtitle_mode, SubtitleMode::Original, "translation OFF -> subtitle terjemahan tidak efektif");
        assert_eq!(global.with_overrides(&VideoOverrides::default()), global);
    }

    #[test]
    fn override_validation_is_strict() {
        let ok = VideoOverrides { source_language: Some(" JA ".into()), target_language: Some("PT-BR".into()), ..Default::default() }.validated().unwrap();
        assert_eq!((ok.source_language.as_deref(), ok.target_language.as_deref()), (Some("ja"), Some("pt-br")));
        for bad in ["../x", "", "e", "auto", "en us"] {
            let o = VideoOverrides { target_language: Some(bad.into()), ..Default::default() };
            assert!(o.validated().is_err(), "target harus ditolak: {bad:?}");
        }
        let o = VideoOverrides { source_language: Some("../x".into()), ..Default::default() };
        assert!(o.validated().is_err());
        assert!(VideoOverrides { source_language: Some("auto".into()), ..Default::default() }.validated().is_ok());
    }
}
