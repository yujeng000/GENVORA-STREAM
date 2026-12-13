//! Audio Sync Engine v0.5 (murni, tanpa I/O): menentukan apakah audio TTS satu segmen muat di
//! slot waktunya, dan seberapa cepat ia boleh dipercepat.
//!
//! Aturan (lihat README: batas time-stretch, fallback subtitle, bukan memotong/menabrak):
//! - Slot segmen = `[start, min(start segmen berikut, durasi media))`, jadi audio tidak pernah
//!   menabrak segmen berikutnya dan celah antar ucapan boleh dipakai.
//! - Audio yang muat diputar apa adanya (tempo 1,0); sisanya hening. Tidak pernah diperlambat,
//!   karena suara yang ditarik lebih mengganggu daripada jeda.
//! - Audio yang lebih panjang dipercepat secukupnya sampai maksimum [`MAX_TEMPO`] (1,25x).
//! - Di atas itu segmen `unsyncable`: tidak dipotong, tidak ditabrakkan; trek berisi hening di
//!   slot itu dan penonton mengandalkan subtitle terjemahan untuk segmen tersebut.

/// Percepatan maksimum yang masih wajar didengar.
pub const MAX_TEMPO: f64 = 1.25;
/// Toleransi pembulatan durasi (ffprobe/encoder) agar batas persis tidak gagal karena 1e-12.
const EPSILON: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub start: f64,
    pub end: f64,
}

impl Slot {
    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

/// Slot tiap segmen dari waktu mulai segmen (urutan transkrip) dan durasi media.
///
/// Waktu mulai dijepit ke `[0, durasi]` lalu dibuat tidak menurun (maksimum berjalan), sehingga
/// slot selalu berurutan, tidak tumpang tindih, dan bersama hening awal tepat sepanjang media —
/// termasuk bila transkrip di disk tidak urut. Segmen yang bertabrakan (start sama, atau start
/// berikut lebih awal) menghasilkan slot nol untuk segmen yang lebih dulu, bukan slot negatif;
/// segmen seperti itu menjadi `unsyncable` di [`plan`]. Durasi media tidak valid -> semua slot nol.
pub fn slots(starts: &[f64], media_duration: f64) -> Vec<Slot> {
    let duration = if media_duration.is_finite() && media_duration > 0.0 { media_duration } else { 0.0 };
    let clamp = |t: f64| if t.is_finite() { t.clamp(0.0, duration) } else { duration };
    let mut floor = 0.0f64;
    let starts: Vec<f64> = starts
        .iter()
        .map(|&t| {
            floor = floor.max(clamp(t));
            floor
        })
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(i, &start)| Slot { start, end: starts.get(i + 1).copied().unwrap_or(duration) })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum SyncPlan {
    /// Audio muat setelah dipercepat `tempo` kali (1,0 = apa adanya).
    Fit { tempo: f64, synced_duration: f64 },
    /// Audio tidak dapat dimuatkan tanpa memotong/menabrak; `reason` siap ditampilkan ke pengguna.
    Unsyncable { reason: String },
}

/// Rencana sinkronisasi satu segmen. `audio_duration` diukur dari berkas hasil TTS (ffprobe).
pub fn plan(slot: Slot, audio_duration: f64) -> SyncPlan {
    if !audio_duration.is_finite() || audio_duration <= 0.0 {
        return SyncPlan::Unsyncable { reason: "Durasi audio hasil TTS tidak valid; segmen ini memakai subtitle saja.".into() };
    }
    let room = slot.duration();
    if room <= 0.0 {
        return SyncPlan::Unsyncable { reason: "Segmen tidak punya ruang waktu (timestamp bertabrakan dengan segmen berikutnya); segmen ini memakai subtitle saja.".into() };
    }
    if audio_duration <= room + EPSILON {
        return SyncPlan::Fit { tempo: 1.0, synced_duration: audio_duration.min(room) };
    }
    let ratio = audio_duration / room;
    if ratio <= MAX_TEMPO + EPSILON {
        let tempo = ratio.min(MAX_TEMPO);
        return SyncPlan::Fit { tempo, synced_duration: (audio_duration / tempo).min(room) };
    }
    SyncPlan::Unsyncable {
        reason: format!(
            "Audio dubbing {audio_duration:.2} detik tidak muat di ruang {room:.2} detik (perlu {ratio:.2}x, batas {MAX_TEMPO:.2}x); segmen ini memakai subtitle saja."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(p: SyncPlan) -> (f64, f64) {
        match p {
            SyncPlan::Fit { tempo, synced_duration } => (tempo, synced_duration),
            other => panic!("harusnya muat: {other:?}"),
        }
    }

    #[test]
    fn slots_follow_timestamps_gaps_and_media_duration() {
        // ucapan 0,5-2,0 lalu 4,0-5,0 pada media 6 detik: celah boleh dipakai, segmen terakhir sampai akhir media
        assert_eq!(slots(&[0.5, 4.0], 6.0), vec![Slot { start: 0.5, end: 4.0 }, Slot { start: 4.0, end: 6.0 }]);
        assert_eq!(slots(&[0.0, 3.0, 6.0], 9.0).iter().map(|s| s.duration()).collect::<Vec<_>>(), vec![3.0, 3.0, 3.0]);
        assert!(slots(&[], 9.0).is_empty());
        assert_eq!(slots(&[8.0], 6.0), vec![Slot { start: 6.0, end: 6.0 }], "start lewat durasi dijepit");
        assert_eq!(slots(&[-2.0], 6.0), vec![Slot { start: 0.0, end: 6.0 }]);
        assert!(slots(&[1.0, 2.0], 0.0).iter().all(|s| s.duration() == 0.0), "durasi tidak valid");
        assert!(slots(&[1.0], f64::NAN).iter().all(|s| s.duration() == 0.0));
    }

    #[test]
    fn collisions_and_overlap_give_zero_slots_not_negative_ones() {
        let s = slots(&[0.0, 1.0, 1.0, 4.0], 5.0);
        assert_eq!(s.iter().map(|x| x.duration()).collect::<Vec<_>>(), vec![1.0, 0.0, 3.0, 1.0], "start sama: yang dulu tidak punya ruang");
        let s = slots(&[3.0, 1.0], 5.0); // tidak urut (transkrip rusak di disk)
        assert_eq!(s, vec![Slot { start: 3.0, end: 3.0 }, Slot { start: 3.0, end: 5.0 }], "slot tetap berurutan dan tidak tumpang tindih");
        let s = slots(&[0.0, 4.0, 2.0, 5.0], 6.0);
        assert_eq!(s.iter().map(|x| x.duration()).sum::<f64>(), 6.0, "slot + hening awal tepat sepanjang media");
        assert!(matches!(plan(Slot { start: 1.0, end: 1.0 }, 0.5), SyncPlan::Unsyncable { .. }), "slot nol tidak pernah dipaksakan");
    }

    #[test]
    fn shorter_audio_is_never_slowed_down() {
        assert_eq!(fit(plan(Slot { start: 0.0, end: 3.0 }, 1.2)), (1.0, 1.2), "tempo tetap 1,0; sisanya hening");
        assert_eq!(fit(plan(Slot { start: 2.0, end: 5.0 }, 3.0)), (1.0, 3.0), "persis muat");
    }

    #[test]
    fn longer_audio_is_sped_up_only_as_much_as_needed_up_to_the_limit() {
        let (tempo, synced) = fit(plan(Slot { start: 0.0, end: 3.0 }, 3.3));
        assert!((tempo - 1.1).abs() < 1e-12 && (synced - 3.0).abs() < 1e-9, "{tempo} {synced}");
        let (tempo, synced) = fit(plan(Slot { start: 0.0, end: 4.0 }, 5.0));
        assert_eq!((tempo, synced), (MAX_TEMPO, 4.0), "batas persis 1,25x masih muat");
        let (tempo, _) = fit(plan(Slot { start: 0.0, end: 4.0 }, 5.000000001));
        assert_eq!(tempo, MAX_TEMPO, "pembulatan ffprobe di batas tidak menggagalkan");
    }

    #[test]
    fn audio_beyond_the_limit_is_unsyncable_with_a_clear_reason() {
        match plan(Slot { start: 0.0, end: 4.0 }, 5.01) {
            SyncPlan::Unsyncable { reason } => assert!(reason.contains("subtitle") && reason.contains("1.25"), "{reason}"),
            other => panic!("harusnya unsyncable: {other:?}"),
        }
        assert!(matches!(plan(Slot { start: 0.0, end: 1.0 }, 30.0), SyncPlan::Unsyncable { .. }), "jauh lebih panjang tidak dipotong");
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(plan(Slot { start: 0.0, end: 3.0 }, bad), SyncPlan::Unsyncable { .. }), "durasi audio {bad}");
        }
    }
}
