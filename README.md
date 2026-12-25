# GenVora-Stream

[![CI](https://github.com/yujeng000/GENVORA-STREAM/actions/workflows/ci.yml/badge.svg)](https://github.com/yujeng000/GENVORA-STREAM/actions/workflows/ci.yml)

## Panduan Proyek (revisi 5)

**Konsep:** AI Video Streaming & Translation Platform
**Target aplikasi:** Web-only
**Status repository:** Publik di GitHub
**Lisensi:** **AGPL-3.0-only** untuk kode proyek sejak v1.0.0 (lihat berkas [`LICENSE`](LICENSE)); Copyright (c) 2026 Ujang Ramadan. Salinan versi sebelum v1.0.0 yang sudah diperoleh di bawah MIT tetap berlisensi MIT; perubahan lisensi ini berlaku untuk v1.0.0 dan sesudahnya. Inventaris audit komponen pihak ketiga ada di [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) — bukan SBOM lengkap dan bukan klaim aman-komersial.
**Versi saat ini:** **v1.0.0** — penutupan resmi garis 0.x, digabung langsung di branch yang sama dari baseline ter-push `d3fe7f4` (sistem v0.13.0 + GenVora-Cloud v1.0.0 rev2 protokol 1 + CI awal). Isinya seluruh v0.15.0 rev2 (dashboard padat Biru Neon Antariksa tanpa maskot, monitoring/thumbnail/statistik asli, hapus dari Antrean, fitur **Potong bagian** simpan-potongan-saja pada Unggah video/Watch) ditambah penutupan rilis: versi sistem 1.0.0, lisensi AGPL-3.0-only, CHANGELOG/SECURITY/CONTRIBUTING, dan audit secret/lisensi/dependensi. Tetap web di Firefox, label Indonesia, satu perintah dan kontrol modul v0.13.0 utuh, Cloud tetap v1.0.0 rev2 protokol 1 tanpa pasang ulang, tanpa Tauri, tanpa dependensi baru, tanpa migrasi database, dan TTS/dubbing tetap terhapus. Batas penting: **fitur potong dengan video panjang pemilik, codec/pratinjau Firefox, dan waktu encode belum terverifikasi lokal**; unduhan TeraBox nyata juga tetap belum terverifikasi. Lihat [`CHANGELOG.md`](CHANGELOG.md), [`V1.0.0-RELEASE-NOTES.md`](V1.0.0-RELEASE-NOTES.md), `docs/V1.0-CHANGES.md`, `docs/V1.0-TEST-REPORT.md`, `docs/V1.0-INSTALL-CHECKLIST.md`, dan `modules/genvora-cloud/README.md`.

Dokumen ini adalah **satu-satunya sumber panduan**. Keputusan arsitektur yang diambil saat revisi ada di [`docs/DECISIONS.md`](docs/DECISIONS.md).

---

## Mulai Cepat

Prasyarat: Rust 1.75+, Node.js 22.12+ (Node 24 terverifikasi di CI; lihat [`docs/CI.md`](docs/CI.md)), FFmpeg (butuh `ffprobe` di PATH), dan Python 3.9+ bila ingin transkripsi.

```bash
cp .env.example .env            # opsional, semua nilai punya default aman
./scripts/genvora.sh            # satu terminal: web :5173 + Core :8080 + modul terkonfigurasi
./scripts/test.sh               # test Rust + Python + web;  E2E=1 ./scripts/test.sh  menambah test browser
```

Terjemahan (v0.4) memakai mesin lokal yang Anda pilih; tanpa konfigurasi fitur ini mati dan tidak ada data yang dikirim. Tiga pilihan (detail dan cara memasangnya di `providers/translation/README.md`):

- **Hy-MT3-1.8B** (Tencent, Apache-2.0) lewat llama.cpp: `GENVORA_TRANSLATION_PROVIDER=hymt3` dan model GGUF lokal; satu perintah menyalakannya
- **NLLB-200 distilled 600M** (Meta, lisensi CC-BY-NC) lewat Transformers/PyTorch: `GENVORA_TRANSLATION_PROVIDER=nllb` dan venv+model lokal siap; satu perintah menyalakannya bila terkonfigurasi
- **Ollama** (runtime; modelnya Anda pilih sendiri): `GENVORA_TRANSLATION_PROVIDER=ollama` dan `GENVORA_TRANSLATION_MODEL=<nama model>`

Transkripsi memakai **whisper.cpp** (bawaan; biner dan model disiapkan sendiri). Satu perintah menyalakannya dari konfigurasi `.env`; faster-whisper tersedia sebagai cadangan bila virtualenv dan modelnya sudah siap lokal (supervisor tidak memasang atau mengunduh):

```bash
# Isi GENVORA_WHISPERCPP_BIN dan GENVORA_WHISPERCPP_MODEL di .env, lalu:
./scripts/genvora.sh
# Jalur manual lama tetap ada: ./scripts/engine.sh, ./scripts/translator.sh, ./scripts/cloud.sh, ./scripts/dev.sh
```

Langkah lengkap ada di `engines/whisper/README.md`. Pengaturan disimpan di berkas `.env` (salin dari `.env.example`); `genvora.sh`, `dev.sh`, `engine.sh`, `translator.sh`, dan `cloud.sh` membacanya otomatis.

Sejak v0.12.0 tidak ada TTS/dubbing. Variabel `GENVORA_TTS_*` lama di `.env` diabaikan
(aplikasi tetap start; peringatan hanya menyebut nama variabel, tidak pernah nilainya) dan
boleh dihapus manual nanti — itu bukan langkah wajib, dan tidak ada terminal yang hilang
karena worker TTS memang tidak pernah wajib.

Backend (`cargo run`) sendiri hanya membaca environment variable; skrip `./scripts/*.sh` memuat `.env` untuknya. Contoh dengan kata sandi:

```bash
GENVORA_PASSWORD='kata-sandi-anda' ./scripts/dev.sh
```

Mode satu proses (backend menyajikan UI hasil build):

```bash
(cd apps/web && npm install && npm run build)
GENVORA_WEB_DIR=apps/web/dist cargo run --release -p genvora-core   # http://127.0.0.1:8080
```

Catatan: `Cargo.lock` sudah di-pin agar dapat dibangun dengan Rust 1.75. Dengan toolchain lebih baru Anda boleh menjalankan `cargo update`.

---

## 1. Tujuan Proyek

Platform web modular untuk memutar video dari sumber online maupun file lokal, lalu memproses audio agar pengguna dapat:

- Menghasilkan transkrip percakapan dengan timestamp.
- Menerjemahkan percakapan ke bahasa pilihan, terutama Bahasa Indonesia.
- Menampilkan subtitle asli dan terjemahan bersamaan.
- **Mematikan terjemahan kapan saja** (lihat bagian 5).
- Menyimpan riwayat dan mengekspor subtitle atau hasil pemrosesan.

Proyek ini berdiri sendiri dan tidak digabung dengan GenVora-AI.

## 2. Prinsip Utama

1. UI Web, backend, engine AI, dan provider dipisahkan secara modular.
2. Modul berkomunikasi melalui kontrak/API yang jelas (`shared/contracts/openapi.yaml`).
3. Provider dapat diganti tanpa menulis ulang aplikasi.
4. API key hanya disimpan dan dipakai di sisi server.
5. Video lokal dan online masuk ke pipeline pemrosesan yang sama.
6. File asli tidak pernah ditimpa oleh proses AI.
7. Pekerjaan berat berjalan sebagai background job dengan status/progres.
8. Mulai sebagai **modular monolith**; pisahkan service hanya bila ada kebutuhan nyata.
9. Tidak mengasumsikan semua URL atau TeraBox dapat diekstrak.
10. Tidak melewati DRM, autentikasi, atau pembatasan akses sumber video.
11. **Terjemahan selalu opsional**: pengguna memutuskan, bukan pipeline.

## 3. Sumber Video

### A. Online Video
Direncanakan: URL video langsung (MP4/WebM), HLS (.m3u8), yt-dlp untuk situs yang memang didukung, dan adapter TeraBox.

> ⚠️ **Risiko:** adapter TeraBox bergantung pada akses yang sah dan metode yang stabil. Perlakukan sebagai eksperimen di v0.2, bukan jaminan. Dukungan yt-dlp juga bergantung pada situs, perubahan teknis, izin akses, dan ketentuan layanan.

Yang berjalan di v0.2:
- **URL langsung dan HLS**: diputar langsung oleh browser. Server memvalidasi URL (anti-SSRF) tetapi tidak mengunduh apa pun.
- **yt-dlp (opt-in)**: dengan `GENVORA_YTDLP_ENABLED=1` dan yt-dlp terpasang (plus FFmpeg untuk menggabung suara dan gambar), ada dua kemampuan:
  1. **Putar**: tautan halaman web dicoba diekstrak menjadi satu URL yang bisa diputar browser (hanya format yang audio+video-nya sudah menyatu, atau HLS).
  2. **Impor ke Pustaka (v0.3.1)**: server mengunduh videonya (maks. 1080p, 180 menit, dan sesuai batas ukuran upload; semuanya dapat diatur) lalu memasukkannya ke Pustaka sebagai media biasa. Sesudah itu konversi, transkripsi, dan fitur AI berikutnya bekerja persis seperti video yang diunggah. Ini satu-satunya cara agar video dari tautan bisa ditranskripsi dan diterjemahkan.
  - Pengguna **wajib mencentang pernyataan berhak mengunduh** (API menolak tanpa `confirm_rights`). Ini pernyataan, bukan penegakan: tanggung jawab hukum tetap pada Anda, dan banyak situs (termasuk YouTube) melarang pengunduhan di ketentuan layanannya.
  - Ditolak sebelum mengunduh: siaran langsung, video lebih panjang dari batas, URL yang mengarah ke jaringan privat. Hasil unduhan divalidasi isinya (FFprobe) seperti upload. Tidak ada dukungan cookie/login, jadi video privat, berumur-terbatas, atau yang meminta verifikasi "bukan robot" akan gagal dengan pesan dari yt-dlp.
  - Situs besar sering mengubah pertahanannya sehingga yt-dlp perlu diperbarui (`pip install -U yt-dlp`). Kegagalan unduhan dari situs tertentu adalah hal yang wajar dan bukan bug aplikasi.
- **TeraBox (v0.10, dengan catatan besar)**: API/OAuth resmi Open Platform ada, dan modul mandiri `modules/genvora-cloud/` mengimplementasikan adapter resminya (device code, tautan berkode ekstraksi, unduhan sementara ke Pustaka). Modul GenVora-Cloud v1.0.0 juga punya alur terbantu gratis: tautan resmi dibuka di tab baru, pengguna login dan mengunduh sendiri, lalu video lokal baru yang stabil divalidasi FFprobe dan diimpor ke Pustaka. Modul tetap mati secara default; kredensial Open Platform tergerbang pengajuan, adapter itu nonaktif tanpa kredensial sah, dan **keduanya belum terverifikasi terhadap akun/tautan TeraBox nyata**. Tidak ada cookie manual, password akun, endpoint tidak resmi, atau pihak ketiga. Lihat `modules/genvora-cloud/README.md`.
- **Relay HLS/MP4 (opt-in)**: dengan `GENVORA_RELAY_ENABLED=1`, backend mengambil playlist dan segmen dari sumber lalu meneruskannya ke browser tanpa menyimpan ke disk. Ini mengatasi sumber yang memblokir CORS atau mewajibkan `Referer` (opsional diisi di halaman Streaming; yt-dlp juga mengisinya otomatis). Tidak mengatasi tautan kedaluwarsa, DRM, login, atau blokir berdasarkan IP. Playlist ditulis ulang dan setiap URL ditandatangani HMAC, sehingga relay bukan proxy terbuka.

### B. Local Video Upload
Pengguna memilih/menyeret file video lewat browser.

- Format: MP4, MKV, MOV, WebM (divalidasi dari **isi file** dengan FFprobe, bukan ekstensi).
- Batas ukuran dapat dikonfigurasi (`GENVORA_MAX_UPLOAD_MB`).
- Progres upload; file disimpan streaming ke disk, tidak dimuat penuh ke RAM.
- Nama file internal selalu aman (`original.<ext>` dalam folder UUID).
- Pengguna dapat menghapus file dan seluruh turunannya.
- **Upload resumable** memakai protokol **tus 1.0.0** (`/api/tus`): koneksi putus dilanjutkan otomatis, dan memilih file yang sama lagi (bahkan setelah halaman dimuat ulang) melanjutkan dari offset server. Endpoint multipart `/api/uploads` tetap ada untuk file kecil dan curl.

**Kompatibilitas browser.** Browser tidak memutar semua container/codec. v0.1 menandai tiap file `browser_playable` (H.264/VP9/AV1 di MP4/WebM dengan audio AAC/MP3/Opus/Vorbis). MKV, HEVC, atau audio AC3 ditandai "butuh konversi", lalu **otomatis dikonversi di latar belakang** (v0.2) menjadi `playback.mp4`:
- H.264 8-bit + AAC/MP3 → **remux** (`-c copy`, cepat, tanpa kehilangan kualitas).
- Selain itu → encode H.264 + AAC (lebih lambat, memakai CPU).
- Hasil diverifikasi ulang dengan FFprobe sebelum dipakai. **File asli tidak pernah diubah**; salinan konversi menambah pemakaian disk.
- Dapat dimatikan dengan `GENVORA_AUTO_PREPARE=0` dan dipicu manual dari UI.

## 4. Alur Sistem End-to-End

1. Pengguna membuka Web UI dan memilih Online Streaming atau Local Upload.
2. Source Manager mengenali dan memvalidasi sumber.
3. Sumber online: adapter mengambil metadata dan jalur media yang sah. File lokal: Upload Manager menyimpan file asli lalu memeriksanya dengan FFprobe.
4. Streaming/Media Engine menyiapkan pemutaran dan jalur audio.
5. **Transkripsi (v0.3, sudah berjalan):** atas permintaan pengguna (atau otomatis bila `GENVORA_AUTO_TRANSCRIBE=1`), FFmpeg mengekstrak audio 16 kHz mono, mesin ASR lokal menghasilkan segmen dengan timestamp, dan hasilnya disimpan sebagai transkrip (tampil sebagai subtitle di pemutar, bisa diunduh SRT/VTT). **Jika terjemahan aktif (v0.4):** Translation Engine menerjemahkan tiap segmen dan Subtitle Engine menyusun subtitle asli + terjemahan.
6. Player menyajikan video sesuai mode yang berlaku (bagian 5).
7. Pengguna dapat mengekspor subtitle, dan hasil video bila fitur ekspor sudah tersedia.

Bila terjemahan mati, terjemahan dan subtitle terjemahan dilewati sepenuhnya: tidak ada job
terjemahan dan tidak ada biaya provider (transkripsi tetap hanya atas permintaan pengguna).

Terjemahan ditargetkan near-real-time berbasis segmen dan buffer, bukan tanpa jeda.

## 5. Mode Pemutaran dan Saklar Terjemahan

| Mode | Isi | Kapan berlaku |
|---|---|---|
| **Original** | Video dan audio asli | Terjemahan mati, atau subtitle terjemahan tidak dipilih |
| **Subtitled** | Audio asli + subtitle (asli/terjemahan/keduanya) | Terjemahan aktif dan subtitle terjemahan dipilih |

Ekspor SRT/VTT dan ekspor video hasil proses adalah **fitur**, bukan mode pemutaran.

### Aturan saklar (sudah diimplementasikan di v0.1)

- **Terjemahan** punya saklar di Pengaturan dan di panel "jalur" di bawah pemutar.
- Subtitle "terjemahan" dan "asli + terjemahan" tidak tersedia saat terjemahan mati (efektifnya jatuh ke "asli saja").
- Pengaturan disimpan di server (`storage/settings.json`) dan dinormalisasi oleh backend; UI hanya mencerminkan aturan yang sama (diuji di kedua sisi).
- API: `GET/PUT /api/settings` mengembalikan `options` (preferensi) dan `effective` (nilai yang dipakai pipeline, termasuk `playback_mode`).
- **Override per video (v0.4):** `GET/PUT/DELETE /api/media/:id/settings`. Hanya field yang diisi (terjemahan, bahasa sumber/tujuan, mode subtitle) yang menimpa global; `null` = ikuti global. Global tidak pernah berubah oleh override. Job terjemahan hanya dibuat bila terjemahan efektif aktif untuk video itu.

> Mesin terjemahan ada sejak v0.4. TTS/dubbing yang dulu ada sejak v0.5 dihapus di v0.12.0 (lihat `docs/DECISIONS.md` #59–#60); data dubbing lama inert, tidak ditampilkan, dan tidak dihapus diam-diam.

## 6. Rancangan UI Web

Halaman v0.1: **Beranda**, **Streaming online**, **Unggah video**, **Pustaka** (riwayat), **Pemutar** (`/watch/:id`), **Pengaturan**.
Halaman **Subtitle** (v0.3) mendaftar semua video dengan status transkripnya; di halaman **Pemutar** ada panel transkrip (klik segmen untuk melompat, subtitle tampil di video sesuai mode di Pengaturan). Panel **Terjemahan** (v0.4) ada di halaman Pemutar. Halaman **Provider** (`/providers`, v0.6) menampilkan rantai, health (cache ~5 detik), dan 50 riwayat percobaan terakhir, tanpa form rahasia dan tanpa biaya/kuota (tidak tersedia). Antrean punya saringan dan pagination.

Elemen utama UI adalah panel jalur (audio asli / terjemahan) bergaya mixer, tempat jalur terjemahan bisa dimatikan. UI responsif untuk desktop dan browser HP; tidak ada aplikasi Android native pada ruang lingkup awal.

## 7. Arsitektur Modul

### Web UI
React + TypeScript + Vite. Player: HTML5 Video + HLS.js (dimuat malas). Status job lewat Server-Sent Events (`/api/events`, lihat DECISIONS #14).

### Core Backend
Rust + Axum, **satu crate** `core/` (modular monolith). Modul sebagai file/modul Rust, bukan service terpisah:

| Modul | Tanggung jawab | Status |
|---|---|---|
| `api` | Rute HTTP untuk UI (bukan "gateway" terpisah) | ✅ v0.1 |
| `url_guard` (Source Manager) | Validasi URL, anti-SSRF | ✅ v0.1 (adapter v0.2) |
| `upload` | Upload multipart streaming, validasi isi file, simpan | ✅ v0.1 |
| `media` | FFprobe, aturan kompatibilitas browser | ✅ v0.1 |
| streaming (di `api`) | Stream file dengan HTTP Range | ✅ v0.1 (relay HLS opt-in) |
| `storage` (Storage + History Manager) | File, metadata, riwayat | ✅ v0.1 |
| `options` | Saklar terjemahan | ✅ v0.1 |
| `jobs` + `worker` + `transcode` (Job Manager) | Antrean persisten (SQLite), progres, batal/ulang, event SSE, konversi FFmpeg | ✅ v0.2 |
| `auth` | Kata sandi tunggal, sesi cookie, rate limit login | ✅ v0.2 |
| `tus` | Upload resumable (creation, termination) | ✅ v0.2 |
| `sources` + `importer` | Adapter yt-dlp (opt-in): ekstrak URL putar, dan impor ke Pustaka | ✅ v0.2 / v0.3.1 |
| `db` | SQLite + migrasi berversi | ✅ v0.2 |
| `translation/` + `translate` + `subtitles` | Provider terjemahan modular, job terjemahan per segmen, subtitle ganda | ✅ v0.4 |
| `providers` (Provider Manager) | Rantai terurut terjemahan, retry `Unavailable` saja, fallback, circuit per job, riwayat percobaan, health paralel+cache | ✅ v0.6 (fake/stub untuk uji) |

### AI dan Media Engines (Python)
Berjalan sebagai **worker HTTP lokal** (hanya loopback) yang dipanggil Job Manager. Yang sudah ada: **`engines/whisper`** (v0.3), worker stdlib Python yang membungkus faster-whisper atau whisper.cpp (`whisper-cli`) — plus `FakeTranscriber` (`--fake`) untuk uji/demo tanpa model — dengan protokol NDJSON (progres, hasil, pembatalan dengan menutup koneksi); lihat `engines/whisper/README.md`. Terjemahan (v0.4) di sisi Rust (modul `translation/` + `translate`; khusus NLLB memakai worker Python `providers/translation/nllb/`). Audio sementara diekstrak oleh FFmpeg di sisi Rust ke `storage/audio/<id>/` lalu **dihapus setelah job selesai** (hemat disk).

### Providers
Adapter terpisah: video, translation. Cloud adalah modul proses terpisah `modules/genvora-cloud/` (v0.10) di balik protokol provider cloud v1; Core tidak mengenal logika layanannya.

### Shared Contracts
`shared/contracts/openapi.yaml` adalah sumber kebenaran. Tipe TypeScript dan model Pydantic di-generate darinya mulai v0.2 (v0.1: `apps/web/src/types.ts` ditulis tangan dan mencerminkan kontrak).

## 8. Teknologi

| Bagian | Teknologi |
|---|---|
| Web UI | React, TypeScript, Vite, React Router |
| Player | HTML5 Video, HLS.js |
| Core backend | Rust, Axum, Tokio |
| AI integration | Python (worker HTTP lokal) |
| Speech recognition | whisper.cpp (bawaan); faster-whisper sebagai cadangan (`GENVORA_WHISPER_BACKEND=faster-whisper`) |
| Media processing | FFmpeg, FFprobe |
| Extraction | yt-dlp dan adapter khusus |
| Penyimpanan | Filesystem + sidecar `meta.json` (media); SQLite (job, sesi) |
| Database | SQLite (rusqlite, migrasi di `database/migrations/`); PostgreSQL bila dibutuhkan |
| Upload resumable | tus 1.0.0 (implementasi sendiri) |
| Realtime status | Server-Sent Events |
| Kontrak | OpenAPI 3.1 + openapi-typescript (codegen) |
| Test | cargo test, Vitest, unittest (Python), Playwright (E2E) |

Jangan menambah Redis atau microservices sebelum dibutuhkan.

## 9. Struktur Repository

```text
GenVora-Stream/
├── apps/web/src/
│   ├── components/      # Switch, TrackLanes, Player, MediaFacts, PrepareStatus, ImportStatus, TranslationPanel, TranscriptPanel
│   ├── hooks/           # useOptions (saklar), useAuth, useJobs (SSE), useVideoSettings, useTranslationStatus
│   ├── lib/             # format, aturan opsi, logika job/terjemahan/provider (+ test)
│   ├── pages/           # Dashboard, Streaming, Upload, Library, Watch, Queue, Providers, Login, Settings, NotFound
│   ├── services/        # klien API, klien tus (resume otomatis)
│   ├── api-types.gen.ts # DI-GENERATE dari OpenAPI (npm run gen:api)
│   └── styles/
├── core/                # satu crate Rust (modular monolith)
│   ├── src/             # api, auth, config, db, engine (klien mesin), error, jobs, media, options,
│   │                    # importer, relay, sources, storage, transcode, transcribe, transcript (SRT/VTT),
│   │                    # tus, upload, url_guard, worker, translate, translation/ (provider), subtitles,
│   │                    # providers (rantai/riwayat v0.6)
│   └── tests/           # integration test HTTP (api, auth, jobs, tus, sources, import, relay, transcribe, translate, providers)
├── engines/
│   ├── whisper/         # ✅ worker transkripsi: server.py, transcriber.py, tests/
│   └── translation, subtitle, media  (dokumentasi; kode v0.4 di core/src/)
├── providers/           # video, terabox (penunjuk modul), translation (+ worker nllb)
├── modules/genvora-cloud/ # ✅ v0.10 modul cloud mandiri: server.py, manage.py, genvora_cloud/, tests/, PROTOCOL.md
├── shared/              # contracts (OpenAPI), types, utilities
├── database/migrations/ # SQL berversi, ditanam ke binary saat kompilasi
├── models/              # model AI lokal, di-ignore Git
├── storage/             # data runtime, di-ignore Git (dibuat otomatis)
│   └── uploads/ cache/ subtitles/ audio/ exports/ temp/ tus/  + settings.json, genvora.db
├── tests/               # end-to-end/smoke.py (Playwright)
├── scripts/             # dev.sh, engine.sh, test.sh
├── docs/                # DECISIONS.md, V0.3_NEXT_STEPS.md, V0.4_NEXT_STEPS.md, laporan test/audit v0.4, laporan v0.5
├── .env.example         # di root, bukan di env/
├── Cargo.toml / Cargo.lock
└── README.md
```

`storage/`, `models/`, `.env`, dan `target/` tidak ikut Git (folder dipertahankan lewat `.gitkeep`; subfolder runtime dibuat saat backend start).

## 10. Keamanan dan Privasi

Sudah diterapkan di v0.1:
- **Autentikasi (v0.2)**: set `GENVORA_PASSWORD` (min. 8 karakter). Semua `/api/*` kecuali `health` dan `auth/*` butuh sesi. Cookie `gv_session` HttpOnly + SameSite=Strict (tambahkan `GENVORA_COOKIE_SECURE=1` di belakang HTTPS); token acak, hanya hash-nya yang disimpan; logout mencabut sesi di server; perbandingan kata sandi waktu-konstan; login dibatasi 8 kegagalan per 10 menit.
- Backend **menolak bind non-loopback** kecuali `GENVORA_ALLOW_REMOTE=1` **dan** `GENVORA_PASSWORD` diisi. Pasang HTTPS (reverse proxy) sebelum membuka ke jaringan.
- Validasi URL anti-SSRF: skema http/https saja, tanpa `user:pass@`, blokir loopback, private, link-local/metadata cloud (169.254.x), CGNAT, IPv6 lokal, dan nama `.local`/`.internal`; hasil DNS ikut diperiksa.
- Upload: batas ukuran (413), validasi isi file via FFprobe dengan `-protocol_whitelist file`, ekstensi internal ditentukan dari hasil probe, nama tampilan disanitasi, folder berbasis UUID (id yang bukan UUID ditolak).
- Stream memakai `X-Content-Type-Options: nosniff`; error internal tidak membocorkan detail ke klien.
- File temp upload yang terputus dibersihkan saat start.

Keterbatasan yang perlu Anda ketahui:
- Rate limit login bersifat **global**, bukan per klien: pihak luar bisa sengaja memicu blokir 10 menit. Dapat diperbaiki bila ada reverse proxy tepercaya untuk membaca IP klien.
- **Relay HLS/MP4** (`GENVORA_RELAY_ENABLED=1`) membuat server mengambil URL luar, jadi risikonya SSRF. Mitigasi: setiap hop (termasuk redirect) divalidasi, resolver DNS membuang alamat privat saat koneksi (anti DNS rebinding), proxy sistem dimatikan, hanya URL bertanda tangan HMAC yang bisa diminta, respons non-media dipaksa `application/octet-stream`, dan ada batas sesi, ukuran, serta permintaan paralel. Gunakan hanya untuk sumber yang memang boleh Anda putar.
- **yt-dlp mengikuti redirect sendiri**; URL awal dan URL stream hasil resolve divalidasi anti-SSRF (v0.7), tetapi permintaan di dalam yt-dlp tidak dikendalikan aplikasi. Karena itu fitur ini opt-in. Pin IP hasil resolve belum ada, URL impor utuh masih tersimpan di `jobs.params` untuk retry, dan belum ada timeout keseluruhan impor (ada socket timeout, pembatalan, dan penjaga disk).
- Impor dari tautan: URL dipakai sebagai argumen setelah `--` (tanpa shell), durasi/ukuran/resolusi dibatasi, file hasil dicek isinya, folder unduhan sementara dibersihkan (juga saat gagal, dibatalkan, atau server mati). Job impor berjalan di antrean yang sama dengan job lain (`GENVORA_JOB_CONCURRENCY`), jadi satu impor panjang dapat menahan job lain bila konkurensi 1.
- Mode `GENVORA_ALLOW_PRIVATE_URLS=1` mematikan perlindungan SSRF; hanya untuk pengembangan/test.
- Satu pengguna saja: tidak ada akun atau peran; semua yang login melihat semua media.
- Perlindungan CSRF: SameSite=Strict ditambah pemeriksaan Host/Origin v0.7 (Host asing 403; nama publik lewat `GENVORA_ALLOWED_HOSTS`), tanpa token CSRF terpisah. Mengganti kata sandi mencabut semua sesi lama.

Aturan berlanjut:
- Repository GitHub bersifat publik: jangan pernah commit `.env`, `storage/`, atau kunci apa pun; API key dan token hanya di server, tidak pernah ke frontend.
- Batasi durasi dan jumlah pekerjaan (saat Job Manager ada).
- Saat server benar-benar mengambil URL (belum ada): pin IP hasil resolve ke koneksi (anti DNS rebinding) dan batasi redirect.
- Jangan memproses konten yang tidak Anda berhak akses; jangan melewati DRM atau autentikasi.
- Pengguna dapat menghapus file sumber dan hasil.

## 11. Pengelolaan Provider

Status v0.6, sejak v0.12.0 **untuk terjemahan saja** (bukan sumber video; rantai TTS dihapus
bersama dubbing). Konfigurasi tunggal lama (`GENVORA_TRANSLATION_PROVIDER`) tetap berlaku
persis. Sebagai gantinya, `GENVORA_TRANSLATION_PROVIDERS=hymt3,nllb` memberi rantai terurut
dengan env URL/model/key/timeout/allow-remote per provider (lihat `.env.example`); konflik
tunggal+rantai, id ganda/asing, dan mock campur nyata ditolak saat start — mock hanya boleh
tunggal. Retry hanya untuk provider tidak tersedia (bawaan 1, dibatasi 0-3, backoff
digandakan); timeout/ditolak/tidak valid langsung fallback ke provider layak berikutnya.
Satu panggilan per provider pada satu waktu, circuit per job setelah 3 percobaan gagal
berturut-turut, health paralel dengan cache sekitar 5 detik (status bisa tertinggal sesaat),
dan riwayat percobaan SQLite (migrasi 0003, 5000 baris terbaru) tanpa teks segmen, URL, atau
API key; riwayat `tts` lama tidak ditampilkan dan tidak dihapus. Terjemahan membentuk batch
ulang per provider dan mencatat provenans per segmen (skema 2, v1 dapat dilanjutkan).
**Biaya/kuota tidak tersedia** dan tidak dikarang; tidak ada pilihan provider dari UI atau
form rahasia. Downgrade database/skema hasil ke v0.5 tidak didukung. Fallback tidak berarti
semua provider gratis; layanan eksternal kelak punya biaya, batas, dan ketentuan sendiri.

## 12. Roadmap

### v0.1: Foundation ✅
Repo, struktur modular, UI, backend, kontrak API, player URL langsung/HLS, upload lokal dengan progres, metadata FFprobe, riwayat dasar, saklar terjemahan/dubbing, test dasar.

### v0.2: Sumber Video dan Pondasi Job ✅
Job Manager + SQLite + status real-time (SSE), autentikasi kata sandi, remux/transcode FFmpeg otomatis, upload resumable (tus), codegen tipe TypeScript dari OpenAPI (dengan test penjaga kontrak), yt-dlp opt-in, dan test URL langsung.

Tidak dikerjakan (disengaja): adapter TeraBox (tidak ada akses sah yang stabil). Relay HLS tersedia sebagai opt-in. Lihat `docs/V0.2_NEXT_STEPS.md`.

### v0.3.1: Impor dari tautan ✅
Jenis job `import_url`, endpoint `POST /api/sources/import`, tombol Impor ke Pustaka (dengan konfirmasi hak), progres unduhan, pembatalan, pembersihan, `source_url` pada media, serta batas durasi/resolusi/ukuran. Dikerjakan sebelum terjemahan agar video dari tautan ikut mendapat transkripsi dan terjemahan.

### v0.3: Speech Recognition ✅
Worker Python faster-whisper (HTTP lokal), job `transcribe` (ekstraksi audio, ASR, simpan), parameter job di SQLite (migrasi 0002, dipakai ulang saat retry), transkrip dengan timestamp, subtitle WebVTT di pemutar, ekspor SRT/VTT, panel transkrip (klik untuk lompat), halaman Subtitle, transkripsi otomatis opsional yang menghormati pengaturan subtitle, dan status mesin di `/api/health`.

Belum: mengedit teks transkrip, diarisasi pembicara, subtitle per-kata, dan **uji otomatis dengan model Whisper sungguhan** (lihat Status). Lihat `docs/V0.3_NEXT_STEPS.md`.

### v0.4: Translation ✅ (dengan catatan)
Interface provider modular (`mock`, `libretranslate`), terjemahan per segmen sebagai background job (resume, retry hanya segmen gagal, hasil parsial tersimpan), subtitle ganda (asli / terjemahan / bilingual / tanpa) di pemutar + ekspor SRT/VTT bilingual, pengaturan bahasa sumber/tujuan tervalidasi backend, **override per video**. Tanpa migrasi DB baru. Lihat `docs/V0.4_NEXT_STEPS.md` dan `V0.4-RELEASE-NOTES.md`.

Belum: provider cloud/HTTPS, evaluasi kualitas terjemahan nyata, pemecahan baris subtitle panjang, penyuntingan hasil terjemahan, terjemahan otomatis setelah transkripsi.

### v0.5: Dubbing ✅ (pipeline; tanpa suara nyata)
Antarmuka provider TTS modular (`mock` = nada sinus tiruan; `local` = adapter HTTP loopback ke worker operator, diuji stub saja), job dubbing per segmen di atas terjemahan v0.4 (hasil parsial, retry, pembatalan, progres SSE), sinkronisasi FFmpeg tempo 1,0–1,25x dengan fallback subtitle, trek audio terpisah, dan pilihan Asli/Dubbing di pemutar. Tanpa migrasi DB baru. Lihat `V0.5-RELEASE-NOTES.md`.

Belum: engine/model/suara TTS nyata (pilihan dan lisensi operator), uji engine TTS sungguhan, E2E browser fase dubbing yang benar-benar dijalankan, ekspor video hasil dubbing (mux), diarisasi/suara per pembicara.

### v0.6: Reliability ✅ (dengan catatan)
Rantai provider terjemahan/TTS (prioritas, retry terbatas, fallback, circuit per job, health),
riwayat percobaan provider, antrean berfilter/berhalaman dengan job aktif lebih dulu, SSE `resync`,
halaman Provider, logging terstruktur tanpa rahasia. Lihat `V0.6-RELEASE-NOTES.md`.

Ditunda dengan sengaja: retry job otomatis tertunda, pilihan provider dari UI, cache generik/TTL,
Prometheus, dedupe konten, riwayat tontonan, prioritas job. Suara/provider nyata dan E2E browser
nyata tetap belum terverifikasi.

### v0.7: Stabilization ✅ (dengan catatan)
Audit dan perbaikan keamanan, batas sumber daya, ketahanan skrip smoke E2E, dokumentasi instalasi Ubuntu/deployment/cadangan, dan inventaris lisensi. Lihat `V0.7-RELEASE-NOTES.md`.

Belum saat itu: suara TTS natural, E2E browser yang diklaim lulus, SBOM lengkap/pemeriksaan hukum, rilis publik.

### v0.8: E2E browser penuh ✅ (dengan catatan)
Smoke lama dijalankan apa adanya di Chromium nyata, lalu ditambah HLS/relay dan CSP,
gagal/retry/batal, Pustaka/navigasi, viewport sempit, dan pencabutan sesi; satu bug
snapshot status job diperbaiki dengan regresi. Lihat `V0.8-RELEASE-NOTES.md` dan `docs/E2E.md`.

Belum: suara TTS natural, situs/model nyata, Firefox/Safari/ponsel nyata, SBOM, rilis publik.

### v0.9: Redesign UI/UX ✅ (dengan catatan)
Lihat Status v0.9 dan `V0.9-RELEASE-NOTES.md`.

### v0.10.0: GenVora-Cloud & TeraBox ✅ (modul; layanan nyata belum terverifikasi)
Modul mandiri, protokol cloud v1, adapter Open Platform resmi yang nonaktif tanpa
kredensial sah, impor ke Pustaka, update/rollback lokal. Lihat `V0.10-RELEASE-NOTES.md`.
Modulnya kemudian naik sendiri ke **GenVora-Cloud v1.0.0** (sistem tetap v0.10.0):
unduhan terbantu resmi dari folder Downloads operator, tanpa migrasi; lihat
`docs/CLOUD-V1-CHANGES.md`.

### v0.12.0: Hapus TTS dan Dubbing ✅ (penghapusan fitur; data lama inert)
Nomor v0.11.0 dilewati: nomor itu pernah dipakai Generic Media Connector yang dipasang,
diuji, dibatalkan, dan di-rollback total. Di v0.12.0 panel/saklar/toggle dubbing, endpoint
TTS/dubbing, provider TTS, job `dub`, audio sync, dan konfigurasi `GENVORA_TTS_*` dihapus;
transkripsi, terjemahan, subtitle, Pustaka, player asli, dan GenVora-Cloud v1.0.0
dipertahankan. Tanpa migrasi database dan tanpa menghapus data dubbing lama diam-diam
(Pilihan A: field JSON lama inert passthrough). Lihat Status v0.12 dan
`docs/DECISIONS.md` #59–#60.

### v0.13.0: Satu Perintah dan Kontrol Modul ✅ (fixture; laptop pemilik belum)
`./scripts/genvora.sh` satu terminal, supervisor allowlist di Core, panel Modul & mesin
di Provider, bukti PID/port/health untuk Siap/Mati/Restart, proses eksternal/bentrok tidak
dibunuh, konfirmasi job/sesi aktif, log terbatas tersensor. Cloud tetap v1.0.0 rev2
protokol 1, tanpa migrasi database. Lihat Status v0.13 dan `docs/V0.13-CHANGES.md`.

### v0.14.0: Futuristic Botanical AI Command Center + Hapus dari Antrean
Rombak seluruh UI mengikuti referensi pemilik (sidebar ramping, panel
glass/HUD, Beranda dashboard padat satu layar rev4 tanpa maskot dengan KPI/grafik/
Aktivitas Langsung/panel bawah dari data nyata dan panel Status sistem di bawah
sidebar), monitoring resource asli backend, statistik
dashboard asli, dan thumbnail frame video asli. Fitur hapus dari Antrean yang
semula direncanakan v0.13.1 digabung ke paket ini dan tidak dirilis
terpisah: job selesai/gagal/dibatalkan dapat **Hapus riwayat**, job
antre/berjalan dapat **Batalkan & hapus**, hanya baris pekerjaan yang
hilang. Cloud tetap v1.0.0 rev2 protokol 1, tanpa migrasi database, tanpa
dependensi baru. Lihat `docs/V0.14-CHANGES.md`.

### v0.15.0: Potong Video Offline + Dashboard Rev4
Satu paket dari `d3fe7f4` berisi seluruh rev4 dan fitur potong bagian:
pratinjau lokal/garis waktu/manual, mode proses hanya potongan, job
`trim_video`, badge rentang, statistik dashboard, dan simpan potongan saja
dengan cleanup sumber hanya sesudah hasil terverifikasi. Cloud tetap
v1.0.0 rev2 protokol 1, tanpa migrasi database atau dependensi baru.
Lihat `docs/V0.15-CHANGES.md`.

### v1.0
Belum diinstruksikan. Kandidat yang tersisa: SBOM, akses resmi TeraBox, dan keputusan rilis publik.

## 13. Kriteria Selesai

### v0.8 (E2E browser penuh, dengan catatan)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Langkah lama 1–17 plus 6b dan langkah baru 18–25 lulus dua run penuh berturut-turut | `docs/V0.8-TEST-REPORT.md` |
| 2 | HLS relay/langsung dan MP4 lintas-origin benar-benar maju tanpa pelanggaran CSP | langkah 18–20, `docs/E2E.md` |
| 3 | Gagal/retry/batal, Pustaka/404/viewport, sesi dicabut saat kata sandi berubah | langkah 21–25 |
| 4 | Bug yang ditemukan diperbaiki sekecil mungkin dengan regresi | `docs/V0.8-CHANGES.md`, Vitest jobs |
| 5 | **Suara natural, situs/model nyata, browser/perangkat lain, rilis publik** | **Tidak diklaim** |

### v0.7 (stabilisasi, dengan catatan)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Host asing/Origin lintas situs ditolak; loopback, dev Vite, dan proxy terkonfigurasi tetap jalan | test `core/tests/api.rs`, `GENVORA_ALLOWED_HOSTS` |
| 2 | Ganti kata sandi mencabut sesi, login atomik, tanpa migrasi | test auth; login ulang sekali dinyatakan |
| 3 | Batas probe/playlist/worker/tus/disk impor; media normal besar tetap lolos | test unit modul terkait |
| 4 | URL yt-dlp divalidasi ulang, `source_url` tanpa query, detail error provider dibuang | test sources/import/providers |
| 5 | Dokumentasi instalasi/deployment/cadangan dan inventaris lisensi jujur | `docs/INSTALL-UBUNTU.md`, `docs/DEPLOYMENT.md`, `docs/BACKUP-RESTORE.md`, `THIRD_PARTY_NOTICES.md` |
| 6 | **Suara natural, E2E browser, Ubuntu/MSRV tertentu, rilis publik** | **Tidak diklaim**; angka test final hanya di `docs/V0.7-TEST-REPORT.md` |


### v0.6 (selesai, dengan catatan)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Rantai terurut + env per provider; tunggal lama kompatibel; mock campuran/ganda/asing ditolak | test konfigurasi di `core/src/config.rs` |
| 2 | Retry hanya tidak-tersedia, terbatas+backoff; timeout/rejected/invalid fallback; circuit per job | `core/tests/providers.rs` |
| 3 | Terjemahan batch dinamis, provenans skema 2, resume v1; dubbing fallback ffprobe, sidik jari v2 | `core/tests/providers.rs`, test terjemahan/dubbing |
| 4 | Riwayat tanpa teks/URL/key, retensi 5000; `/api/providers` + history terautentikasi | migrasi 0003, `core/tests/providers.rs` |
| 5 | Antrean filter/pagination/total, aktif lebih dulu; SSE `resync` | test job/API + Vitest |
| 6 | Halaman Provider dan panel sadar rantai, tanpa rahasia/biaya karangan | Vitest; `smoke.py` langkah 17 baru `py_compile` |
| 7 | **Suara/provider nyata, E2E browser, MSRV 1.75** | **Belum teruji** (lihat Status v0.6) |

### v0.1 (selesai)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Web UI dapat dibuka | build produksi dan `smoke.py` |
| 2 | Backend berjalan lokal | `cargo run -p genvora-core` |
| 3 | UI berkomunikasi dengan backend | proxy Vite `/api`, test E2E |
| 4 | Unggah satu video yang didukung | `upload_probe_stream_range_delete_and_original_untouched` |
| 5 | Progres upload terlihat | halaman Unggah (XHR progress) |
| 6 | Metadata terbaca | durasi, resolusi, codec, ukuran |
| 7 | Video lokal dapat diputar | `smoke.py` (video `readyState` ≥ 1, tanpa error) |
| 8 | URL media langsung dapat diputar | `smoke.py` memutar URL lokal (dengan `GENVORA_ALLOW_PRIVATE_URLS=1`) |
| 9 | File asli tidak berubah | test membandingkan byte file tersimpan dengan yang diunggah |
| 10 | Test dasar lulus | lihat v0.2 |

### v0.3.1 (selesai, dengan catatan)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Impor tautan menghasilkan media biasa (bisa diputar, ditranskripsi) | `happy_path_imports_into_library_like_an_upload`, `smoke.py` #6b |
| 2 | Wajib konfirmasi hak; mati secara default | `disabled_by_default_and_requires_rights_confirmation` |
| 3 | URL privat/aneh ditolak sebelum job dibuat | `private_and_invalid_urls_are_rejected_before_any_job`, `args_are_safe_and_bounded` |
| 4 | Siaran langsung dan video terlalu panjang ditolak sebelum mengunduh | `live_streams_and_overlong_videos_are_refused…` |
| 5 | Kegagalan jelas; pembatalan menghentikan unduhan; tidak ada sisa file | `ytdlp_errors_surface…`, `cancel_during_download…`, `downloaded_file_that_is_not_a_video…` |
| 6 | URL sama tidak menggandakan job | `same_url_is_deduplicated…` |
| 7 | **yt-dlp asli bekerja terhadap situs sungguhan** | **Belum teruji** (tidak ada akses internet di lingkungan pengembangan). Diuji dengan yt-dlp palsu yang meniru antarmuka CLI-nya |

### v0.3 (selesai, dengan catatan)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Video menghasilkan transkrip dengan timestamp lewat job latar belakang | `full_pipeline_transcript_vtt_srt_delete_and_rerun` (Rust ↔ worker Python lewat HTTP) |
| 2 | Subtitle tampil di pemutar dan mengikuti mode di Pengaturan | `smoke.py` #7–8 (5 cue dimuat browser, track hilang pada mode "tanpa subtitle") |
| 3 | Klik segmen melompat ke waktunya; unduh SRT/VTT | `smoke.py` #7, `srt_and_vtt_format`, `vtt_escapes_markup…` |
| 4 | Pembatalan menghentikan mesin dan tidak meninggalkan hasil sebagian | `cancel_midway_stops_engine…`, `test_client_disconnect_stops_transcription` |
| 5 | Kegagalan jelas dan bisa diulang: mesin mati, folder audio berbeda, tanpa audio | `engine_down_fails_job…`, `mismatched_audio_root_is_detected`, `request_validation` |
| 6 | Mesin hanya loopback; path audio terkurung | `only_loopback_engines_are_accepted`, `test_rejects_paths_outside_audio_root`, `test_refuses_non_loopback_bind` |
| 7 | Transkripsi di bawah autentikasi | `smoke.py` #9 |
| 8 | **Mesin Whisper asli bekerja dengan model nyata** | **Belum teruji otomatis** (model tidak dapat diunduh di lingkungan pengembangan). Adapter diuji terhadap stub (`test_adapter.py`); uji manual: `./scripts/engine.sh`. Backend whisper.cpp dengan model `large-v3-turbo` sudah dicoba manual oleh pemilik (transkrip muncul); kualitas dan kecepatan belum diukur |

### v0.2 (selesai)

| # | Kriteria | Bukti |
|---|---|---|
| 1 | Job berjalan di latar belakang dengan progres, bisa dibatalkan dan diulang, tahan restart | `jobs.rs` (lifecycle, FIFO, recover, purge) |
| 2 | Status job tampil real-time di UI | SSE `/api/events`, halaman Antrean, `smoke.py` #4–5 |
| 3 | MKV/HEVC/AC3 dapat diputar setelah konversi; file asli tidak berubah | `mkv_h264_is_remuxed…`, `unsupported_codecs_are_transcoded…`, `smoke.py` #4 |
| 4 | Upload dapat dilanjutkan setelah koneksi putus | `resumable_upload_survives_interruption…`, `smoke.py` #3 (PATCH diputus sungguhan) |
| 5 | API terlindungi kata sandi; sesi aman; rate limit | `auth.rs` (3 test), `smoke.py` #7 |
| 6 | Tipe TS berasal dari kontrak dan kontrak tidak menyimpang | `npm run gen:api`, `openapi_documents_every_route` |
| 7 | yt-dlp opt-in, SSRF tetap diblokir | `sources.rs` (3 test) |
| 8 | Semua test lulus | lihat v0.3 untuk jumlah terbaru |

## 14. Keputusan yang Belum Dikunci

- Lisensi komponen pihak ketiga (FFmpeg LGPL/GPL, model Whisper). Lisensi kode proyek sejak v1.0.0 adalah AGPL-3.0-only (sebelumnya MIT).
- Batas upload default (kini 2048 MB, dapat dikonfigurasi).
- Provider terjemahan nyata/cloud: setelah evaluasi biaya, kualitas, lisensi (mesin terjemahan lokal belum diuji dengan model asli di test otomatis).
- TeraBox: modul resmi ada (v0.10); kredensial aplikasi, model kepemilikan rahasia server-side untuk aplikasi lokal, dan verifikasi layanan nyata masih terbuka.
- PostgreSQL/Redis: saat kebutuhan meningkat.

---

## Status v0.13

Satu perintah dan kontrol modul di atas v0.12.0 `e815e94`, versi aplikasi **0.13.0**,
tanpa migrasi database. `./scripts/genvora.sh` menjalankan web, Core, dan supervisor
allowlist untuk Whisper, Hy-MT3/NLLB terkonfigurasi yang siap lokal, serta GenVora-Cloud
terpasang bila tidak eksplisit `off`. Panel **Provider → Modul & mesin** hanya menampilkan
**Siap** sesudah proses hidup, port menerima koneksi, dan health identitas lulus; **Mati**
hanya sesudah proses ter-reap, port menolak koneksi, dan health gagal. Restart membuktikan
PID lama berhenti dan PID baru sehat. Proses terminal lama tampil eksternal dan proses asing
pada port bentrok tidak dibunuh. Pilihan mati panel tidak disimpan permanen. Ollama,
LibreTranslate, aplikasi Core/web, dan alat per job hanya status. Cloud tetap v1.0.0 rev2
protokol 1 tanpa pasang ulang; supervisor tidak memasang paket/virtualenv, mengunduh model,
memperbarui Cloud, atau menjalankan `npm install`. Script manual lama tetap tersedia.

**Batas jujur:** angka test/E2E fixture final ada di `docs/V0.13-TEST-REPORT.md`. Model
Whisper/Hy-MT3 asli, Cloud terpasang, Firefox, dan Ubuntu pemilik belum terverifikasi untuk
v0.13.0 sampai checklist di `docs/V0.13-INSTALL-CHECKLIST.md` dijalankan di laptopnya.
SIGKILL pada Core/terminal atau komputer mati tidak dapat dijamin bersih, walau grup proses
dan `PR_SET_PDEATHSIG` mengurangi risiko proses yatim.

## Status v0.12

Penghapusan TTS/dubbing di atas v0.10.0 `43c71e7`, versi aplikasi **0.12.0**, tanpa migrasi
database (skema tetap versi 3) dan tanpa dependensi baru. Nomor v0.11.0 dilewati karena
pernah dipakai Generic Media Connector yang dibatalkan dan di-rollback total. Yang dihapus:
panel Dubbing, saklar global/per video, toggle player Asli/Dubbing, rantai TTS di halaman
Provider, endpoint `POST .../dub`, `GET|DELETE .../dubbing`, `GET .../dubbing/audio`, dan
`GET /api/tts` (menjawab 404), provider TTS `local`/`local2`/`mock`, job `dub`, audio sync,
serta konfigurasi `GENVORA_TTS_*` (env lama diabaikan dengan peringatan nama variabel saja).
Yang dipertahankan: impor/upload/TUS, Pustaka, player asli direct/HLS/relay, transkripsi
Whisper, terjemahan dan Provider Manager-nya, subtitle, auth, jobs/SSE/Queue, dan
GenVora-Cloud v1.0.0 protokol 1 (modul tidak naik versi dan tidak dipasang ulang). Tidak ada
terminal/proses yang hilang karena worker TTS tidak pernah wajib. Angka test dan hasil E2E
tahap ini dinyatakan di laporan tahap v0.12.0, bukan diklaim di sini; jumlah test turun
karena test fitur yang dihapus ikut hilang.

**Batas jujur:** data dubbing lama tidak dihapus diam-diam — job `dub`, riwayat provider
`tts`, manifest/trek/segmen lama, dan field JSON `dubbings`/`dubbing_enabled` (Pilihan A,
passthrough inert) tidak ditampilkan dan tidak dijalankan; pembersihan manual hanya atas
instruksi terpisah sesudah cadangan `storage/`. Kembali ke v0.10.0 membuka `storage/` yang
sama. Unduhan TeraBox nyata, model/situs nyata, Safari/ponsel nyata, MSRV Rust 1.75, dan
SBOM/CVE tetap tidak diklaim.

## Status v0.10

GenVora-Cloud di atas `7067887`, versi aplikasi **0.10.0**, tanpa migrasi
database dan tanpa dependensi baru. "Provider SDK" dan "Module Manager"
umum ternyata tidak ada di repo, jadi tahap ini mendefinisikan protokol
provider cloud v1 pertama dan pengelola minimal satu modul: worker Python
stdlib loopback yang dijalankan operator (`scripts/cloud.sh`), mati tanpa
`GENVORA_CLOUD_URL`, Core generik tanpa logika TeraBox, job `import_cloud`
lewat `finalize_upload`, penyimpanan `storage/modules/genvora-cloud/`,
update/rollback lokal, dan panel UI yang hanya tampil bermakna. Adapter
hanya Open Platform resmi: device code, tautan `https://www.terabox.com/s/1...`
berkode ekstraksi, satu video, unduhan sementara. Streaming langsung tidak
diimplementasikan (`stream: false`). Rincian: `V0.10-RELEASE-NOTES.md`,
`docs/V0.10-CHANGES.md`, `modules/genvora-cloud/README.md`; hasil pengujian
hanya di `docs/V0.10-TEST-REPORT.md`.

**Batas jujur:** belum ada kredensial Open Platform, jadi login, metadata,
streaming, dan unduhan API TeraBox nyata **belum terverifikasi**. GenVora-Cloud
v1.0.0 menambah unduhan terbantu resmi yang teruji modul/Core/UI/E2E dengan
fixture lokal dan Whisper `--fake` (termasuk normalisasi sintaktis domain
berbagi yang dikenali ke situs resmi, tanpa menghubungi alias itu), tetapi
akun, tautan, dan unduhan TeraBox nyata tetap belum terverifikasi dan tidak boleh diklaim bekerja. Konfigurasi lama tidak perlu diubah. Downgrade
kode: job `import_cloud` dilewati versi lama (jenis asing tidak diubah),
tetapi cadangan `storage/` sebelum memasang tetap dianjurkan.

## Status v0.9

Redesign UI/UX frontend di atas `482540f`, tanpa migrasi dan tanpa perubahan
backend/API/dependensi: sidebar orb dan menu nyata, pencarian header di luar
`<main>`, hero orb dari job SSE nyata, Status Sistem/import tus/Fitur Utama/
TrackLanes/Aktivitas Terbaru/Proses Aktif dari data nyata, semua halaman
konsisten, responsif dan reduced-motion, plus perbaikan race snapshot daftar
job yang ditemukan E2E. Elemen tanpa dukungan backend (metrik CPU/RAM/storage,
thumbnail, notifikasi, avatar, Pro, YouTube/TikTok khusus, AVI, pause job,
biaya/ETA, form rahasia, klaim suara natural) sengaja tidak ditampilkan.
Konfigurasi v0.8 tidak perlu diubah dan UI tetap menampilkan v0.8.0 sampai
tahap penutupan. Rincian: `V0.9-RELEASE-NOTES.md`, `docs/V0.9-CHANGES.md`;
hasil pengujian final hanya di `docs/V0.9-TEST-REPORT.md`.

**Batas jujur:** bahan lokal deterministik (fake/mock/yt-dlp palsu), satu Chrome
desktop; situs/model nyata, suara natural, Firefox/Safari/hls.js/perangkat
nyata, SBOM/CVE, MSRV Rust 1.75, dan rilis publik tidak diklaim. Downgrade kode
ke v0.8 kompatibel data, cadangan `storage/` tetap dianjurkan.

## Status v0.8

E2E browser penuh di atas `c4411ff`, tanpa migrasi dan tanpa fitur besar: smoke lama
plus HLS/relay dan CSP, gagal/retry/batal, Pustaka/navigasi/viewport sempit, pencabutan
sesi, diagnostik kegagalan, Playwright yang dipin, dan perbaikan snapshot status job basi
yang ditemukan E2E. Konfigurasi v0.7 tidak perlu diubah. Rincian:
`V0.8-RELEASE-NOTES.md`, `docs/V0.8-CHANGES.md`, `docs/E2E.md`; hasil pengujian final
hanya di `docs/V0.8-TEST-REPORT.md`.

**Batas jujur:** bahan lokal deterministik (fake/mock/yt-dlp palsu), satu Chromium
desktop; situs/model nyata, suara natural, Firefox/Safari/ponsel nyata, SBOM/CVE, MSRV
Rust 1.75, dan rilis publik tidak diklaim. Downgrade kode ke v0.7 kompatibel data,
cadangan `storage/` tetap dianjurkan.

## Status v0.7

Stabilisasi di atas `f9acbb7`, tanpa migrasi dan tanpa fitur besar: middleware Host/Origin
(`GENVORA_ALLOWED_HOSTS`), sesi terikat kata sandi, login atomik, cache health 60 detik,
header keamanan/CSP/cache statis, worker Python berbatas, batas probe (48 jam/16384/64
stream), hening mengalir, batas playlist relay, `-protocol_whitelist file`, rentang URL
khusus, validasi ulang URL yt-dlp + `source_url` tanpa query + penjaga disk impor, detail
error provider dibuang, maksimal 32 sesi tus + penjaga URL klien, memo transkrip, daftar
izin `lib-env.sh`, dan smoke E2E yang lebih tahan. Konfigurasi v0.6 tidak perlu diubah,
kecuali login ulang sekali dan `GENVORA_ALLOWED_HOSTS` di balik reverse proxy. Rincian:
`V0.7-RELEASE-NOTES.md`, `docs/V0.7-CHANGES.md`; hasil pengujian final hanya di
`docs/V0.7-TEST-REPORT.md`.

**Batas jujur:** yt-dlp mengikuti redirect sendiri; URL impor utuh tetap di `jobs.params`;
tidak ada timeout keseluruhan impor; suara TTS natural belum terkonfigurasi (`mock` nada
sinus); bukan rilis publik; E2E browser, versi Ubuntu tertentu, dan MSRV Rust 1.75 tidak
diklaim terverifikasi di sini. Downgrade kode ke v0.6 kompatibel data kecuali sesi, cadangan
`storage/` tetap dianjurkan.

## Status v0.6

Test penuh akhir lulus (EXIT:0): Rust 189/189, Python whisper 16/16 + NLLB 4/4, Vitest 95/95 (10 berkas), typecheck, production build, codegen OpenAPI idempoten, dan `py_compile` smoke; E2E browser tidak dijalankan. Rantai provider terjemahan/TTS, retry/fallback/circuit/riwayat, halaman Provider,
antrean berfilter/berhalaman, dan SSE `resync` berjalan di atas baseline `32b7211`; konfigurasi
tunggal lama tidak perlu diubah. Rincian: `V0.6-RELEASE-NOTES.md`, `docs/V0.6-CHANGES.md`,
`docs/V0.6-TEST-REPORT.md`.

**Yang belum terbukti / batas jujur:** suara TTS nyata belum ada (`mock` nada sinus, hanya tunggal;
`local`/`local2` diuji fake/stub — fallback nyata butuh worker kedua dan suara bisa berganti bila
worker berbeda); provider/model nyata, yt-dlp, E2E browser nyata (langkah Provider hanya
`py_compile`), dan MSRV Rust 1.75 belum diverifikasi; biaya/kuota tidak tersedia; health di-cache
~5 detik; downgrade database migrasi 0003/skema hasil 2 ke v0.5 tidak didukung (cadangkan
`storage/` dulu). Ditunda: delayed auto job retry, pilihan provider UI, cache generik/TTL,
Prometheus, dedupe konten, riwayat tontonan.

## Status v0.5

Dubbing v0.5 disesuaikan ke baseline v0.4 `b537faa` (impor URL, relay, whisper.cpp bawaan, mesin terjemahan lokal), sehingga satu pipeline utuh tersedia: unggah atau impor dari tautan → transkripsi (whisper.cpp/faster-whisper/`FakeTranscriber`) → terjemahan per segmen → dubbing per segmen dengan sinkronisasi audio dan pilihan Asli/Dubbing di pemutar; relay tetap opt-in untuk pemutaran langsung tanpa menyimpan. Kontrak OpenAPI 0.5.0 memuat kelima jenis job (`prepare_playback`, `transcribe`, `import_url`, `translate`, `dub`).

Hasil penyesuaian ke `b537faa` diuji langsung (13 Desember 2026): Rust 163/163, Python whisper 16/16 + NLLB 4/4, Vitest 65/65, typecheck, production build, dan codegen OpenAPI lulus; E2E browser nyata tidak dijalankan (Playwright/Chromium tidak tersedia). Rincian: `docs/V0.5-B537FAA-REPORT.md`.

**Yang belum terbukti / batas jujur:**
- **Bukan suara nyata.** `mock` menghasilkan nada sinus deterministik (ditandai tiruan di API/UI). `local` adalah adapter HTTP yang diuji terhadap stub; belum ada engine TTS sungguhan, model, atau suara yang dibundel, diunduh, atau diuji. Kualitas, bahasa, kecepatan, dan lisensi engine pilihan operator belum diketahui.
- **E2E browser belum terverifikasi untuk hasil merge ini di dokumen ini**, dan tidak dijalankan pada verifikasi cabang v0.5 sebelum merge: skenario fase dubbing ditulis dan lulus `py_compile`, dan asumsi datanya dibuktikan lewat API sungguhan dengan provider mock, tetapi unduhan Chromium Playwright gagal dan Chrome sistem menolak start di lingkungan verifikasi. Itu bukan hasil lulus browser.
- Trek dubbing adalah berkas audio terpisah yang disinkronkan pemutar, bukan video hasil mux/ekspor. Segmen yang tidak muat pada tempo maksimum 1,25x menjadi hening + subtitle; segmen tanpa terjemahan dilewati.
- Catatan baseline: ZIP v0.4/v0.5 asal bercabang dari v0.3, sehingga di ZIP itu tidak ada importer URL/ImportStatus, relay, dan whisper.cpp. **Itu tidak berlaku di hasil merge ini**: ketiganya ada dari sisi v0.3.1/relay dan dipertahankan (impor yt-dlp opt-in dengan `confirm_rights`, relay HLS/MP4 opt-in, ASR faster-whisper atau whisper.cpp plus `FakeTranscriber`). Keputusan dubbing yang di ZIP bernomor #33–#37 dinomori ulang #42–#46 di baseline ini karena #39–#41 dipakai mesin lokal/whisper.cpp/.env; pemetaannya di `docs/DECISIONS.md`. Lihat juga `docs/V0.4-AUDIT-FIX-REPORT.md`.
- Terjemahan nyata, model Whisper nyata, yt-dlp sungguhan, dan MSRV Rust 1.75 tetap belum terverifikasi otomatis.

## Status v0.4

Checkpoint itu menggabungkan dua cabang yang sama-sama berangkat dari v0.3: v0.3.1 di main (impor video dari URL lewat yt-dlp opt-in, relay HLS/MP4 opt-in, backend whisper.cpp di samping faster-whisper dan `FakeTranscriber`) dan terjemahan v0.4 (provider `mock`/`libretranslate`, job terjemahan per segmen, subtitle ganda, override per video). Video hasil impor karena itu media biasa yang ikut dapat ditranskripsi dan diterjemahkan. Saat checkpoint itu TTS, dubbing, dan audio sync **belum dikerjakan** (menyusul di v0.5 di atas); saklar dubbing baru tersimpan sebagai preferensi.

Angka historis cabang ZIP v0.4 ada di `docs/V0.4-TEST-REPORT.md`. Pada audit ulang 12 Desember 2026, ZIP v0.4 bersih lulus Rust 88/88, Python 12/12, Vitest 40/40, typecheck/build/codegen; E2E tidak dapat dijalankan di lingkungan itu (browser tidak tersedia), lalu cacat laten yang terbukti diperbaiki menjadi Rust 92/92 (v0.4-fixed) sebelum merge dan v0.5. Lihat `docs/V0.4-AUDIT-FIX-REPORT.md`.

Hasil merge ini diuji langsung (12 Desember 2026): Rust 123/123 lulus (60 unit + 63 integrasi, termasuk impor, relay, dan terjemahan), Python Whisper 16/16 (termasuk whisper.cpp), Vitest 41/41, typecheck dan production build lulus, OpenAPI 32 path dan tipe TypeScript hasil codegen sinkron. E2E Playwright di browser nyata tidak dijalankan pada verifikasi merge ini (Chromium tidak tersedia di lingkungan pemeriksaan; skenario hanya lulus `py_compile`).

**Yang belum terbukti (tiga hal):** (1) **terjemahan nyata**: alur diuji dengan provider `mock` (tiruan) dan adapter LibreTranslate terhadap server tiruan lokal; belum ada uji terhadap LibreTranslate/penyedia sungguhan, jadi kualitas, kecepatan, dan perilaku pada pasangan bahasa tertentu belum diketahui, dan provider cloud berbayar sengaja belum ditambahkan (butuh persetujuan Anda); (2) **yt-dlp asli** terhadap situs sungguhan (rincian di Status v0.3.1); (3) **mesin Whisper asli** dengan model nyata secara otomatis (rincian di Status v0.3.1; whisper.cpp dengan `large-v3-turbo` baru dicoba manual oleh pemilik).

Batasan yang disengaja: satu pengguna, rate limit login global, yt-dlp hanya memvalidasi URL awal (opt-in), relay HLS/MP4 hanya opt-in dan tidak mengatasi DRM/login/blokir IP, konversi menggandakan pemakaian disk, metadata media sidecar JSON, transkrip dan hasil terjemahan belum bisa diedit, terjemahan tidak otomatis setelah transkripsi, saat checkpoint v0.4 belum ada TTS/dubbing (kini v0.5, tanpa suara nyata), saat checkpoint v0.4 Provider Manager/fallback belum ada (kini v0.6, lihat Status v0.6), TeraBox tidak dikerjakan.

## Status v0.3.1

Berjalan dan teruji: semua fitur v0.2 ditambah transkripsi end-to-end. Impor dari tautan ditambahkan. Total test: 36 unit + 38 integration Rust, 12 Python, 23 Vitest, dan 10 skenario E2E di browser (termasuk subtitle yang dimuat browser, transkripsi di bawah login, dan impor → putar → transkripsi). Backend Rust berbicara dengan worker Python **sungguhan** lewat HTTP dalam test integrasi.

**Yang belum terbukti (dua hal):** (1) yt-dlp asli terhadap situs sungguhan: alur impor diuji dengan skrip yang meniru CLI yt-dlp, jadi kompatibilitas argumen, format keluaran progres, dan perilaku situs tertentu (termasuk YouTube) belum diverifikasi; (2) mesin Whisper asli dengan model nyata. Di lingkungan pengembangan model tidak bisa diunduh, jadi pipeline diuji dengan mesin `--fake` (protokol, pembatalan, keamanan, dan UI identik) dan adapter faster-whisper diuji terhadap modul palsu. Yang masih mungkin salah hanya hal yang bergantung pada model: kualitas hasil, kecepatan di perangkat Anda, memori, dan perilaku `vad_filter`. Coba satu video berbicara pendek lebih dulu.

Batasan yang disengaja: satu pengguna, rate limit login global, yt-dlp hanya memvalidasi URL awal (opt-in), konversi menggandakan pemakaian disk, metadata media sidecar JSON, transkrip belum bisa diedit, belum ada terjemahan/dubbing (v0.4–v0.5), TeraBox tidak dikerjakan; relay HLS hanya opt-in.
