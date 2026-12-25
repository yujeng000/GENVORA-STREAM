# Komponen Pihak Ketiga dan Lisensi

Inventaris hasil audit v0.7 atas manifest repo ini, ditinjau ulang pada penutupan v1.0.0 (2026-12-25) untuk lisensi proyek dan kompatibilitasnya. **Ini bukan SBOM lengkap, bukan nasihat
hukum, dan bukan klaim bahwa gabungan ini aman untuk komersial atau redistribusi.** Sebelum
merilis atau mendistribusikan biner/arsip apa pun, periksa teks lisensi persis dari versi dan
artefak yang benar-benar disertakan, termasuk dependensi transitif dan model.

Kode proyek GenVora-Stream sendiri: **AGPL-3.0-only sejak v1.0.0** (lihat `LICENSE`); salinan versi sebelum v1.0.0 yang sudah diperoleh di bawah MIT tetap MIT. Dependensi permisif di bawah (MIT/Apache-2.0/OFL/domain publik) kompatibel untuk digabungkan ke karya AGPL-3.0; kewajiban lisensi masing-masing komponen tetap berlaku. Komponen copyleft eksternal yang tidak dibundel (build FFmpeg GPL, LibreTranslate AGPL-3.0) tetap urusan operator yang memasang dan mendistribusikannya. Model AI, biner FFmpeg/yt-dlp/
whisper.cpp/llama.cpp/Ollama **tidak dibundel** di repo ini; operator
menyiapkannya sendiri dan lisensi pilihannya berlaku.

## Rust (`core/Cargo.toml`, `Cargo.lock`)

Dependensi langsung: axum, tokio, tower, tower-http, serde, serde_json, uuid, sha2, base64,
reqwest (rustls), tokio-stream, tokio-util, tracing, tracing-subscriber, dan
http-body-util (dev) — umumnya **MIT atau MIT/Apache-2.0** menurut metadata crate-nya.
`rusqlite` **MIT**, dengan SQLite terbundel **3.45.0** yang **domain publik**
(<https://sqlite.org/src/doc/tip/LICENSE.md>).

Batas audit: `Cargo.lock` memuat 216 paket; metadata yang tersedia lokal saat audit hanya
mencakup 170 dari 215 paket eksternal, jadi daftar transitif lengkap beserta teks
lisensinya **belum** dihasilkan. Jangan menganggap paragraf di atas mencakup semuanya.

## Web (`apps/web/package.json`, `package-lock.json`)

- Font Bricolage Grotesque dan Instrument Sans (Fontsource): **OFL-1.1**.
- hls.js: **Apache-2.0**. React dan React DOM: **MIT**. React Router: **MIT** menurut repo-nya.
- Perkakas dev (Vite, Vitest, TypeScript, Testing Library, jsdom, openapi-typescript, dll.)
  tidak ikut hasil build yang disajikan, tetapi lisensinya tetap milik masing-masing.

Batas audit: lockfile npm memuat 150 entri dan 61 di antaranya tidak punya field lisensi di
lockfile, jadi inventaris transitif web juga belum lengkap.

## Alat eksternal yang dipanggil

- **FFmpeg/FFprobe**: eksternal, tidak dibundel. Lisensinya **LGPL atau GPL tergantung
  build**; build dengan `libx264` — yang dibutuhkan konversi encode proyek ini — adalah
  build **GPL** (<https://ffmpeg.org/legal.html>). Mendistribusikan biner FFmpeg bersama
  aplikasi membawa kewajiban build itu; memasangnya dari distro adalah urusan operator.
- **yt-dlp** (opt-in): sumbernya **Unlicense**, tetapi artefak rilis/biner dapat berbeda
  karena komponen yang disertakan
  (<https://github.com/yt-dlp/yt-dlp/blob/master/LICENSE>). Periksa artefak yang dipakai.
  Lisensi alat tidak memberi hak mengunduh konten orang lain.
- **whisper.cpp**: **MIT**. Bobot model Whisper OpenAI: **MIT**. Keduanya disiapkan operator.
- **faster-whisper**: **MIT**, tetapi tumpukannya (PyAV/FFmpeg, CTranslate2, Silero VAD, dan
  transitif lain) **tidak di-pin** di proyek ini dan lisensinya bermacam-macam; periksa
  virtualenv yang benar-benar terpasang.
- **llama.cpp**: **MIT**.

## Model dan layanan terjemahan

- **Hy-MT3**: dinyatakan **Apache-2.0** oleh penerbitnya, tetapi audit v0.7 tidak berhasil
  mengekstrak teks `LICENSE.txt` revisi persisnya. **Verifikasi `LICENSE.txt` revisi yang
  dipakai sebelum redistribusi apa pun.**
- **NLLB-200 distilled 600M**: **CC-BY-NC-4.0**, untuk riset dan **bukan produksi/komersial**
  (<https://huggingface.co/facebook/nllb-200-distilled-600M>). Worker-nya juga memakai
  PyTorch/Transformers/SentencePiece yang dipasang tanpa pin.
- **Ollama**: lisensi runtime-nya **tidak terverifikasi dari sumber primer** dalam audit ini;
  model yang dijalankan di dalamnya punya lisensi sendiri-sendiri. Periksa keduanya.
- **LibreTranslate**: **AGPL-3.0** (layanan terpisah milik operator; adapter proyek hanya
  berbicara HTTP kepadanya).
- Sejak v0.12.0 proyek tidak lagi punya komponen TTS/dubbing, jadi tidak ada lisensi
  engine, model, atau suara TTS yang perlu diinventarisasi.

## Kesimpulan jujur

Tidak ada komponen di atas yang membuat repo ini otomatis boleh dirilis sebagai produk.
Titik yang paling menentukan sebelum rilis publik atau komersial: SBOM transitif lengkap
(Rust dan npm), build FFmpeg yang disertakan, artefak yt-dlp, teks lisensi Hy-MT3 revisi
persis, larangan produksi NLLB, lisensi Ollama + modelnya, dan AGPL LibreTranslate bila
disertakan.
