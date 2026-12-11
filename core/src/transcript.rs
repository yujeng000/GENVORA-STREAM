//! Model transkrip + pembuatan SRT/VTT. Murni (tanpa I/O) agar mudah diuji.
use serde::{Deserialize, Serialize};

pub const MAX_SEGMENTS: usize = 200_000;
pub const MAX_TEXT_CHARS: usize = 2000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Segment {
    pub id: u32,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Transcript {
    pub language: String,
    pub language_probability: Option<f64>,
    pub duration: Option<f64>,
    pub engine: String,
    pub model: String,
    pub created_at: u64,
    pub segments: Vec<Segment>,
}

/// Ringkasan yang disimpan di metadata media (untuk daftar/pustaka tanpa membuka transkrip penuh).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TranscriptInfo {
    pub language: String,
    pub segment_count: u32,
    pub duration: Option<f64>,
    pub model: String,
    pub created_at: u64,
}

impl Transcript {
    pub fn info(&self) -> TranscriptInfo {
        TranscriptInfo {
            language: self.language.clone(),
            segment_count: self.segments.len() as u32,
            duration: self.duration,
            model: self.model.clone(),
            created_at: self.created_at,
        }
    }
}

/// Segmen mentah dari mesin (tidak dipercaya sepenuhnya, selalu divalidasi).
#[derive(Deserialize, Debug)]
pub struct RawSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Hilangkan karakter kontrol, rapikan baris, batasi panjang.
pub fn clean_text(raw: &str) -> String {
    let normalized: String = raw.replace("\r\n", "\n").replace('\r', "\n").chars().map(|c| if c != '\n' && c.is_control() { ' ' } else { c }).collect();
    let lines: Vec<&str> = normalized.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join("\n").chars().take(MAX_TEXT_CHARS).collect()
}

/// Validasi + normalisasi: urut menurut waktu, id berurutan, segmen kosong dibuang.
pub fn build_segments(raw: Vec<RawSegment>) -> Result<Vec<Segment>, String> {
    if raw.len() > MAX_SEGMENTS {
        return Err(format!("Mesin mengirim terlalu banyak segmen ({})", raw.len()));
    }
    let mut segs = Vec::with_capacity(raw.len());
    for r in raw {
        if !r.start.is_finite() || !r.end.is_finite() || r.start < 0.0 {
            return Err("Mesin mengirim timestamp yang tidak valid".into());
        }
        let text = clean_text(&r.text);
        if text.is_empty() {
            continue;
        }
        segs.push(Segment { id: 0, start: r.start, end: r.end.max(r.start), text });
    }
    segs.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    for (i, s) in segs.iter_mut().enumerate() {
        s.id = i as u32;
    }
    Ok(segs)
}

/// `HH:MM:SS<sep>mmm` dengan pembulatan milidetik yang benar (59.9996 -> 00:01:00).
pub fn timestamp(secs: f64, sep: char) -> String {
    let ms = (secs.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}{}{:03}", ms / 3_600_000, ms % 3_600_000 / 60_000, ms % 60_000 / 1000, sep, ms % 1000)
}

pub fn to_srt(t: &Transcript) -> String {
    let mut out = String::new();
    for (i, s) in t.segments.iter().enumerate() {
        out.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, timestamp(s.start, ','), timestamp(s.end, ','), s.text));
    }
    out
}

fn vtt_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn to_vtt(t: &Transcript) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for s in &t.segments {
        out.push_str(&format!("{} --> {}\n{}\n\n", timestamp(s.start, '.'), timestamp(s.end, '.'), vtt_escape(&s.text)));
    }
    out
}

/// Nama berkas unduhan yang aman untuk header Content-Disposition.
pub fn download_name(display_name: &str, ext: &str) -> String {
    let stem = display_name.rsplit_once('.').map(|(s, _)| s).unwrap_or(display_name);
    let safe: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let safe = safe.trim_matches('_');
    format!("{}.{ext}", if safe.is_empty() { "transkrip" } else { safe })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(segs: Vec<(f64, f64, &str)>) -> Transcript {
        Transcript {
            language: "en".into(),
            language_probability: Some(0.99),
            duration: Some(10.0),
            engine: "fake".into(),
            model: "tiny".into(),
            created_at: 1,
            segments: segs.into_iter().enumerate().map(|(i, (s, e, x))| Segment { id: i as u32, start: s, end: e, text: x.into() }).collect(),
        }
    }

    #[test]
    fn timestamps_round_and_carry() {
        assert_eq!(timestamp(0.0, ','), "00:00:00,000");
        assert_eq!(timestamp(3661.5, '.'), "01:01:01.500");
        assert_eq!(timestamp(59.9996, ','), "00:01:00,000");
        assert_eq!(timestamp(-3.0, ','), "00:00:00,000");
    }

    #[test]
    fn srt_and_vtt_format() {
        let tr = t(vec![(0.0, 2.5, "Halo dunia"), (2.5, 5.0, "Baris 1\nBaris 2")]);
        assert_eq!(to_srt(&tr), "1\n00:00:00,000 --> 00:00:02,500\nHalo dunia\n\n2\n00:00:02,500 --> 00:00:05,000\nBaris 1\nBaris 2\n\n");
        let vtt = to_vtt(&tr);
        assert!(vtt.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:02.500\nHalo dunia"));
    }

    #[test]
    fn vtt_escapes_markup_and_cannot_forge_cues() {
        let tr = t(vec![(0.0, 1.0, "a <b> & c --> d")]);
        let vtt = to_vtt(&tr);
        assert!(vtt.contains("a &lt;b&gt; &amp; c --&gt; d"));
        assert_eq!(vtt.matches("-->").count(), 1, "hanya satu penanda waktu");
    }

    #[test]
    fn build_segments_cleans_sorts_and_renumbers() {
        let raw = vec![
            RawSegment { start: 5.0, end: 6.0, text: "  kedua \u{0}\n\n lanjut ".into() },
            RawSegment { start: 1.0, end: 0.5, text: "pertama".into() },
            RawSegment { start: 2.0, end: 3.0, text: "   ".into() },
        ];
        let s = build_segments(raw).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].id, s[0].text.as_str(), s[0].end), (0, "pertama", 1.0), "end tidak boleh < start");
        assert_eq!(s[1].text, "kedua\nlanjut");
    }

    #[test]
    fn build_segments_rejects_bad_input() {
        assert!(build_segments(vec![RawSegment { start: f64::NAN, end: 1.0, text: "x".into() }]).is_err());
        assert!(build_segments(vec![RawSegment { start: -1.0, end: 1.0, text: "x".into() }]).is_err());
        let many = (0..MAX_SEGMENTS + 1).map(|_| RawSegment { start: 0.0, end: 1.0, text: "x".into() }).collect();
        assert!(build_segments(many).is_err());
        let long = build_segments(vec![RawSegment { start: 0.0, end: 1.0, text: "x".repeat(5000) }]).unwrap();
        assert_eq!(long[0].text.chars().count(), MAX_TEXT_CHARS);
    }

    #[test]
    fn download_names_are_safe() {
        assert_eq!(download_name("Film Saya (2024).mkv", "srt"), "Film_Saya__2024.srt");
        assert_eq!(download_name("../../x\"y.mp4", "vtt"), "x_y.vtt");
        assert_eq!(download_name("日本語.mp4", "srt"), "transkrip.srt");
    }
}
