# Changelog

Semua perubahan penting GenVora-Stream dicatat di sini. Format mengikuti
[Keep a Changelog](https://keepachangelog.com/id/1.1.0/) secara longgar;
penomoran versi sistem mengikuti Semantic Versioning sejak v1.0.0.
Versi modul GenVora-Cloud dan protokol cloud dinomori terpisah.

## [1.0.0] - 2026-12-25

Penutupan resmi garis 0.x. Rilis ini menggabungkan seluruh pekerjaan
v0.14.0–v0.15.0 rev2 yang belum pernah dirilis terpisah, ditambah
penutupan dokumentasi dan lisensi. Tidak ada fitur baru di luar yang
sudah ada di v0.15.0 rev2.

### Berubah

- Versi sistem naik dari 0.15.0 menjadi **1.0.0** di Core, web, OpenAPI,
  dan lockfile. UI menampilkan versi dari `/api/health`.
- **Lisensi proyek berubah dari MIT menjadi AGPL-3.0-only** mulai rilis
  ini. Salinan versi sebelum v1.0.0 yang sudah diperoleh di bawah MIT
  tetap berlisensi MIT. SPDX yang dipakai adalah `AGPL-3.0-only`
  (bukan `AGPL-3.0-or-later`), karena pilihan pemilik adalah AGPL versi 3
  tanpa izin otomatis ke versi lisensi berikutnya.
- UI menampilkan tautan **Kode sumber (AGPL-3.0)** di sidebar, sesuai
  kewajiban penawaran kode sumber AGPL-3.0 bagian 13 untuk pengguna
  jaringan.
- README diperbarui sebagai halaman depan v1.0.0; ditambah
  `CHANGELOG.md`, `SECURITY.md`, `CONTRIBUTING.md`, dan
  `V1.0.0-RELEASE-NOTES.md`.

### Termasuk dari v0.15.0 rev2 (belum dirilis terpisah)

- Dashboard padat satu layar tema **Biru Neon Antariksa** (latar
  `#050914`, panel `#0d1930`/`#0a1428`, aksen `#2563eb`/`#38bdf8`/
  `#67e8f9`), tanpa gambar/emot/maskot pendamping; panel **Status
  sistem** dan strip **Status pekerjaan** dari data asli.
- Monitoring CPU/RAM/GPU/disk/network dan statistik dashboard dari data
  asli backend; metrik yang tidak terbaca ditampilkan tidak tersedia.
- Thumbnail Pustaka dari frame video asli dengan fallback jujur.
- Hapus dari Antrean: **Hapus riwayat** dan **Batalkan & hapus** tanpa
  menghapus video Pustaka.
- Fitur **Potong bagian** pada Unggah video dan halaman Tonton:
  pratinjau lokal/garis waktu atau ketik waktu manual, pilihan Potong
  saja / +transkripsi / +transkripsi+terjemahan, encode ulang FFmpeg
  pada titik mulai tepat, **simpan potongan saja** (salinan sumber
  sementara di GenVora dihapus hanya sesudah potongan terverifikasi;
  file asli di komputer pengguna tidak dihapus).

### Tetap

- GenVora-Cloud modul **v1.0.0 rev2 protokol 1**, tanpa pasang ulang.
- Satu perintah `./scripts/genvora.sh` dan kontrol modul di panel.
- Tanpa migrasi database, dependensi baru, Tauri, atau TTS/dubbing.

### Batas yang jujur

- Fitur potong dengan video panjang pemilik, codec/pratinjau Firefox,
  waktu encode, dan unduhan TeraBox nyata masuk Pustaka belum
  terverifikasi lokal saat rilis ini disiapkan.
- Inventaris pihak ketiga di `THIRD_PARTY_NOTICES.md` bukan SBOM lengkap
  dan bukan klaim aman komersial. Model dan biner eksternal (FFmpeg,
  yt-dlp, whisper.cpp, llama.cpp, Ollama, model terjemahan) tidak
  dibundel dan lisensinya masing-masing berlaku; NLLB-200 adalah
  CC-BY-NC-4.0 (riset, bukan produksi/komersial).

## [0.13.0] - 2026-12-17

Baseline ter-push terakhir sebelum v1.0.0 (`d3fe7f4`, termasuk CI awal
GitHub Actions tanpa naik versi).

- Satu perintah `./scripts/genvora.sh` menyalakan web/Core, Whisper,
  Hy-MT3, dan GenVora-Cloud terpasang dalam satu terminal.
- Panel **Modul & mesin** dapat Matikan/Nyalakan/Restart Whisper,
  Hy-MT3, dan Cloud dengan bukti proses/port/health nyata.
- GenVora-Cloud v1.0.0 rev2: unduhan TeraBox resmi terbantu browser,
  termasuk normalisasi domain mirror ke `www.terabox.com`.

## [0.12.0] - 2026-12-17

- TTS/dubbing dihapus total atas keputusan pemilik. Field JSON lama
  dipertahankan inert untuk rollback bersih; tanpa migrasi database.

## [0.10.0] - 2026-12-15

- Modul mandiri GenVora-Cloud (TeraBox) terisolasi dari Core, mati
  secara default tanpa konfigurasi operator.

## [0.9.0] - 2026-12-15

- UI dark emerald glassmorphism; orb dan panel dari status job nyata.

## [0.8.0] - 2026-12-14

- E2E browser penuh (Playwright + Chromium) dan perbaikan race
  snapshot HTTP vs SSE.

## [0.7.0] - 2026-12-14

- Stabilisasi keamanan, batas sumber daya, privasi, dan dokumentasi
  lisensi pihak ketiga.

## [0.6.0] - 2026-12-14

- Provider Manager dengan rantai prioritas/fallback terjemahan,
  provenans skema 2, migrasi `0003_provider_attempts`.

## [0.5.0] - 2026-12-14

- Pipeline dubbing modular (kemudian dihapus di v0.12.0).

Catatan per tahap yang lebih rinci ada di `docs/V*-CHANGES.md` dan
`V*-RELEASE-NOTES.md`. v0.11.0 Generic Media Connector pernah dibangun
dan diuji lokal, lalu dibatalkan dan di-rollback total sebelum commit;
nomornya tidak dipakai ulang.
