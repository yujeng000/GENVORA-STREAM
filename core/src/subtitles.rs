//! Subtitle ganda (v0.4): menyusun WebVTT/SRT dari transkrip (asli) dan terjemahan.
//! Murni (tanpa I/O). Fungsi `to_vtt`/`to_srt` milik transkrip (v0.3) tidak diubah.
use crate::{
    transcript::{timestamp, Transcript},
    translate::{SegmentStatus, Translation},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CueMode {
    Original,
    Translated,
    Both,
}

impl CueMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "original" => Some(Self::Original),
            "translated" => Some(Self::Translated),
            "both" => Some(Self::Both),
            _ => None,
        }
    }
}

pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub original: Option<String>,
    pub translated: Option<String>,
}

/// Timestamp selalu dari transkrip asli, jadi kedua bahasa identik waktunya.
/// - `Original`: semua segmen.
/// - `Translated`: hanya segmen yang hasilnya tersedia (tidak ada cue palsu).
/// - `Both`: asli + terjemahan bila ada; segmen tanpa terjemahan tampil dengan teks asli saja.
pub fn cues(t: &Transcript, tr: Option<&Translation>, mode: CueMode) -> Vec<Cue> {
    let by_id: HashMap<u32, &str> = tr
        .map(|tr| tr.segments.iter().filter(|s| s.status == SegmentStatus::Ok).filter_map(|s| s.translation.as_deref().filter(|x| !x.trim().is_empty()).map(|x| (s.id, x))).collect())
        .unwrap_or_default();
    t.segments
        .iter()
        .filter_map(|s| {
            let translated = by_id.get(&s.id).map(|x| x.to_string());
            match mode {
                CueMode::Original => Some(Cue { start: s.start, end: s.end, original: Some(s.text.clone()), translated: None }),
                CueMode::Translated => translated.map(|x| Cue { start: s.start, end: s.end, original: None, translated: Some(x) }),
                CueMode::Both => Some(Cue { start: s.start, end: s.end, original: Some(s.text.clone()), translated }),
            }
        })
        .collect()
}

fn vtt_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// VTT: baris asli dulu, lalu terjemahan di dalam `<c.tr>` supaya bisa diberi gaya berbeda (`::cue(.tr)`).
pub fn to_vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for c in cues {
        let mut lines: Vec<String> = Vec::new();
        if let Some(o) = &c.original {
            lines.extend(o.lines().map(vtt_escape));
        }
        if let Some(t) = &c.translated {
            let wrap = c.original.is_some();
            lines.extend(t.lines().map(|l| if wrap { format!("<c.tr>{}</c>", vtt_escape(l)) } else { vtt_escape(l) }));
        }
        out.push_str(&format!("{} --> {}\n{}\n\n", timestamp(c.start, '.'), timestamp(c.end, '.'), lines.join("\n")));
    }
    out
}

pub fn to_srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (i, c) in cues.iter().enumerate() {
        let text = [c.original.as_deref(), c.translated.as_deref()].into_iter().flatten().collect::<Vec<_>>().join("\n");
        out.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, timestamp(c.start, ','), timestamp(c.end, ','), text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Segment;
    use uuid::Uuid;

    fn fixture() -> (Transcript, Translation) {
        let t = Transcript {
            language: "en".into(),
            language_probability: None,
            duration: Some(9.0),
            engine: "fake".into(),
            model: "tiny".into(),
            created_at: 1,
            segments: vec![
                Segment { id: 0, start: 0.0, end: 2.0, text: "Hello <b> & bye".into() },
                Segment { id: 1, start: 2.0, end: 4.0, text: "Second".into() },
                Segment { id: 2, start: 4.0, end: 6.0, text: "Third\nline".into() },
            ],
        };
        let mut tr = Translation::new(Uuid::new_v4(), &t, "en", "id", "mock", 1);
        tr.segments[0].translation = Some("Halo & sampai jumpa".into());
        tr.segments[0].status = SegmentStatus::Ok;
        tr.segments[2].translation = Some("Ketiga\nbaris".into());
        tr.segments[2].status = SegmentStatus::Ok;
        tr.segments[1].status = SegmentStatus::Failed; // segmen 1 gagal diterjemahkan
        (t, tr)
    }

    #[test]
    fn original_mode_ignores_translation_and_keeps_all_cues() {
        let (t, tr) = fixture();
        let c = cues(&t, Some(&tr), CueMode::Original);
        assert_eq!(c.len(), 3);
        assert!(to_vtt(&c).contains("Hello &lt;b&gt; &amp; bye"));
        assert!(c.iter().all(|c| c.translated.is_none()));
    }

    #[test]
    fn translated_mode_only_has_cues_where_a_result_exists_with_original_timestamps() {
        let (t, tr) = fixture();
        let c = cues(&t, Some(&tr), CueMode::Translated);
        assert_eq!(c.len(), 2, "segmen gagal tidak punya cue terjemahan");
        assert_eq!((c[0].start, c[0].end, c[1].start, c[1].end), (0.0, 2.0, 4.0, 6.0));
        assert_eq!(to_srt(&c), "1\n00:00:00,000 --> 00:00:02,000\nHalo & sampai jumpa\n\n2\n00:00:04,000 --> 00:00:06,000\nKetiga\nbaris\n\n");
        assert!(cues(&t, None, CueMode::Translated).is_empty());
    }

    #[test]
    fn both_mode_shows_two_languages_and_falls_back_to_original_only() {
        let (t, tr) = fixture();
        let c = cues(&t, Some(&tr), CueMode::Both);
        assert_eq!(c.len(), 3);
        let vtt = to_vtt(&c);
        assert!(vtt.contains("00:00:00.000 --> 00:00:02.000\nHello &lt;b&gt; &amp; bye\n<c.tr>Halo &amp; sampai jumpa</c>\n"), "{vtt}");
        assert!(vtt.contains("00:00:02.000 --> 00:00:04.000\nSecond\n\n"), "segmen tanpa terjemahan: asli saja\n{vtt}");
        assert!(vtt.contains("Third\nline\n<c.tr>Ketiga</c>\n<c.tr>baris</c>"));
        assert_eq!(vtt.matches("-->").count(), 3, "tidak ada penanda waktu palsu dari teks");
        let srt = to_srt(&c);
        assert!(srt.contains("1\n00:00:00,000 --> 00:00:02,000\nHello <b> & bye\nHalo & sampai jumpa\n\n"));
        assert_eq!(to_srt(&cues(&t, None, CueMode::Both)).matches("-->").count(), 3);
    }
}
