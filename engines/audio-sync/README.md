# Audio Sync Engine (v0.5)

Kode murni tanpa I/O: `core/src/audiosync.rs`; penerapan FFmpeg di `core/src/dubbing.rs`.

- Slot segmen = `[start, min(start segmen berikut, durasi media))`, dijepit dan dibuat tidak
  menurun, sehingga tidak ada tumpang tindih walau timestamp bertabrakan/tidak urut.
- Durasi audio TTS diukur ffprobe. Audio yang muat diputar apa adanya (tempo 1,0, sisanya
  hening; tidak pernah diperlambat). Audio lebih panjang dipercepat secukupnya sampai maksimum
  **1,25x** (`atempo`).
- Di atas 1,25x, slot nol, atau durasi tidak valid: segmen `unsyncable` — tidak dipotong, tidak
  menabrak segmen berikutnya; trek berisi hening di slot itu dan penonton memakai subtitle
  terjemahan. Alasan disimpan di manifest untuk UI.

FFmpeg menormalisasi segmen, menyisipkan hening celah, menggabungkan, meng-encode AAC `.m4a`
48 kHz, lalu durasi trek diverifikasi ffprobe terhadap durasi media (toleransi 1 detik untuk
priming/pembulatan AAC). Batas: satu trek mono/stereo hasil normalisasi per bahasa, tanpa
pencampuran musik/latar asli, tanpa diarisasi, dan tanpa penyesuaian prosodi.
