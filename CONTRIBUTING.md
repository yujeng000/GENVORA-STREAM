# Berkontribusi

Terima kasih sudah mempertimbangkan berkontribusi ke GenVora-Stream.

## Lisensi kontribusi

Proyek ini berlisensi **AGPL-3.0-only** sejak v1.0.0. Dengan mengirim
kontribusi, Anda setuju kontribusi itu dilisensikan di bawah
AGPL-3.0-only yang sama.

## Menjalankan test

Prasyarat: Rust 1.75+ (lihat catatan MSRV di
`docs/V1.0-TEST-REPORT.md`), Node.js 22.12+ (Node 24 terverifikasi di
CI), FFmpeg dengan `ffprobe` di PATH, Python 3.9+.

```bash
./scripts/test.sh            # Rust + Python + web (typecheck + build)
E2E=1 ./scripts/test.sh      # tambah E2E browser fixture
```

## Batas kontribusi

- Pertahankan arsitektur modular monolith yang ada: UI React/TypeScript,
  satu crate Rust/Axum, SQLite, worker Python lokal. Jangan mengganti
  arsitektur tanpa alasan teknis kuat yang didiskusikan dulu.
- Data yang ditampilkan UI harus data asli backend. Metrik yang tidak
  terbaca ditampilkan tidak tersedia, bukan dikarang.
- Jangan menambahkan bypass autentikasi, kuota, DRM/paywall/CAPTCHA,
  atau kontrol akses; jangan membaca cookie/sesi browser pengguna atau
  mengekstrak tautan tersembunyi di balik login.
- Jangan menghidupkan lagi TTS/dubbing atau Generic Media Connector
  v0.11.0 tanpa diskusi dan persetujuan pemilik.
- Jangan commit `.env`, API key, token, `storage/`, model, atau cache.
- Label UI memakai bahasa Indonesia yang sudah dikenal pengguna.
