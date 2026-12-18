# Instalasi di Ubuntu

Panduan pemasangan lokal satu pengguna. **Versi Ubuntu tertentu tidak diklaim terverifikasi**
oleh proyek, begitu pula MSRV Rust 1.75 yang tertulis di `core/Cargo.toml`; yang dipakai
pemilik adalah Ubuntu dengan toolchain yang lebih baru. Tidak ada paket .deb, kontainer
resmi, atau rilis publik — aplikasi dibangun dari sumber.

## Prasyarat

- Rust (edisi 2021; `rust-version = "1.75"` dinyatakan, belum diverifikasi ulang di v0.7),
  misalnya lewat rustup.
- Node.js 22.12+ dan npm (Node 24 terverifikasi di CI; lockfile web saat ini
  mensyaratkan Node 22.12+ untuk sebagian tool test).
- FFmpeg beserta `ffprobe`, **termasuk encoder `libx264`** (dipakai konversi yang butuh
  encode ulang; remux tidak membutuhkannya):

  ```bash
  sudo apt update && sudo apt install ffmpeg python3 python3-venv curl build-essential
  ffprobe -version
  ffmpeg -hide_banner -encoders | grep libx264   # harus ada baris libx264
  ```

  Bila `libx264` tidak ada, upload dan remux tetap jalan tetapi konversi MKV/HEVC/AC3 yang
  butuh encode akan gagal. Build FFmpeg dengan libx264 adalah build GPL — lihat
  `THIRD_PARTY_NOTICES.md`.
- Python 3.9+ hanya bila memakai worker transkripsi/NLLB.
- Opsional dan disiapkan sendiri: yt-dlp, whisper.cpp (`whisper-cli` + model ggml),
  llama.cpp (`llama-server` + model GGUF), Ollama, LibreTranslate.
  Proyek tidak membundel atau mengunduh model apa pun secara diam-diam; pengecualian yang
  dinyatakan terang-terangan di skrip: jalur faster-whisper dan NLLB memasang virtualenv
  dan mengunduh model saat pertama dijalankan.

## Pasang dan jalankan (pengembangan/lokal)

```bash
cd GenVora-Stream
cp .env.example .env        # lalu sunting; jangan commit .env
(cd apps/web && npm ci)     # persis package-lock.json
./scripts/genvora.sh        # satu terminal: web Vite :5173 + backend :8080 + modul
```

Buka <http://localhost:5173>. Catatan penting soal `.env`: **backend sendiri tidak membaca
`.env`** — ia hanya membaca environment variable. Yang memuat `.env` adalah
`scripts/genvora.sh`, `dev.sh`, `engine.sh`, `translator.sh`, dan `cloud.sh` (lewat `lib-env.sh`, yang hanya menerima
`GENVORA_*`, `RUST_LOG`, `FAKE`; variabel yang sudah diekspor di terminal menang).
Menjalankan `cargo run` atau biner langsung berarti Anda harus mengekspor variabelnya
sendiri (lihat `docs/DEPLOYMENT.md` untuk systemd).

Mode satu proses (backend menyajikan UI hasil build di :8080):

```bash
(cd apps/web && npm ci && npm run build)
cargo build --release -p genvora-core
GENVORA_WEB_DIR=./apps/web/dist ./target/release/genvora-core
```

Test: `./scripts/test.sh` (Rust, Python Whisper, Python NLLB, typecheck + Vitest + build
web; E2E browser hanya bila `E2E=1` dan butuh Playwright + Chromium).

## Port bawaan

Semua worker loopback; jangan membuka port worker ke jaringan.

| Layanan | Bawaan | Cara jalan |
|---|---|---|
| Backend | `127.0.0.1:8080` (`GENVORA_BIND`) | `genvora.sh` / biner |
| Web dev (Vite) | `:5173` | `genvora.sh` |
| Mesin transkripsi | `127.0.0.1:8765` (`GENVORA_ENGINE_URL`) | supervisor `genvora.sh`; manual `engine.sh` |
| Hy-MT3 (llama.cpp) | `127.0.0.1:8081` | supervisor `genvora.sh`; manual `translator.sh hymt3` |
| NLLB | `127.0.0.1:8082` | supervisor bila venv+model lokal siap; manual `translator.sh nllb` |
| Ollama | `127.0.0.1:11434` | `ollama serve` (sendiri) |
| LibreTranslate | `127.0.0.1:5000` | sendiri |

Transkripsi harian: `./scripts/genvora.sh` (manual lama `./scripts/engine.sh`) (whisper.cpp bawaan, wajib `GENVORA_WHISPERCPP_MODEL`;
`FAKE=1` untuk mesin palsu tanpa model; `GENVORA_WHISPER_BACKEND=faster-whisper` untuk
cadangan). Folder storage/audio mesin harus sama dengan backend. Terjemahan mati tanpa
konfigurasi; lihat `providers/translation/README.md` dan `.env.example`. Sejak v0.12.0
tidak ada TTS/dubbing: variabel `GENVORA_TTS_*` lama di `.env` diabaikan (peringatan hanya
menyebut nama variabel, tidak pernah nilainya) dan boleh dihapus manual nanti — itu bukan
langkah pemasangan wajib, dan tidak ada terminal yang hilang karena worker TTS memang
tidak pernah wajib.

## Memasang pembaruan (patch)

Alur yang dipakai pemilik: cadangkan `storage/` dulu (`docs/BACKUP-RESTORE.md`), pastikan
pohon bersih, `git apply --check` sebelum `git apply`, lalu `./scripts/test.sh`, baru stage
dan commit sendiri. Untuk v0.13.0 (satu perintah dan kontrol modul): tidak ada migrasi database, modul
GenVora-Cloud tetap v1.0.0 rev2 sehingga tidak perlu dipasang ulang, dan sesudah test
jalankan checklist proses nyata per modul di `docs/V0.13-INSTALL-CHECKLIST.md` sebelum
commit. Untuk v0.12.0 (hapus TTS/dubbing): tidak ada migrasi database dan data dubbing
lama tidak dihapus diam-diam (inert, lihat `docs/DECISIONS.md` #60). Untuk v0.7 khusus: tidak ada migrasi database, tetapi **semua sesi lama
tidak berlaku lagi** — login ulang satu kali itu normal, bukan kerusakan. Bila aplikasi di
balik reverse proxy dan tiba-tiba menjawab 403 "Host tidak diizinkan", isi
`GENVORA_ALLOWED_HOSTS` (lihat `docs/DEPLOYMENT.md`).

## Masalah umum

- `ffprobe belum terpasang` / konversi gagal: periksa `ffmpeg` dan `libx264` di atas.
- Pengaturan `.env` tidak berlaku: backend dijalankan langsung tanpa skrip — ekspor
  variabelnya, atau jalankan lewat `genvora.sh`.
- Mesin transkripsi "folder audio berbeda": samakan `GENVORA_STORAGE_DIR` backend dan mesin.
- Terjemahan "belum dikonfigurasi": memang mati secara bawaan; isi provider di `.env`
  dan jalankan mesinnya. Halaman Provider menampilkan health tiap provider.
- Impor tautan gagal dari situs tertentu: wajar, yt-dlp perlu diperbarui dan situs berubah;
  fitur opt-in (`GENVORA_YTDLP_ENABLED=1`) dan wajib konfirmasi hak.

## Satu perintah dan panel modul (v0.13.0)

Sesudah dependensi web terpasang sekali dan `.env` berisi path biner/model lokal yang
sudah ada, harian cukup:

```bash
cd ~/Projects/web-ai-video/GenVora-Stream
./scripts/genvora.sh
```

Buka <http://localhost:5173>, lalu **Provider → Modul & mesin**. Whisper, Hy-MT3, dan
GenVora-Cloud terpasang dapat dimatikan, dinyalakan lagi, dan di-restart dari panel.
**Siap** berarti proses hidup + port menerima koneksi + health identitas lulus; **Mati**
berarti proses berhenti + port menolak koneksi + health gagal. Pilihan mati hanya selama
sesi itu. `Ctrl+C` sekali di terminal launcher menutup web, Core, dan modul milik
supervisor. Bila modul masih jalan dari terminal lama, panel menampilkannya sebagai
**Jalan dari luar GenVora** dan tidak mematikannya; tutup terminal lama itu sekali.
Supervisor tidak memasang paket/virtualenv, mengunduh model, memperbarui Cloud, atau
menjalankan `npm install`; prasyarat yang belum siap tampil apa adanya di panel.
