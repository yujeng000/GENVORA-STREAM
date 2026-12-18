# Laporan Test CI Awal GitHub Actions

**Status: workflow dan dokumentasi selesai diverifikasi di lingkungan nana; CI belum
terbukti hijau di GitHub karena belum ada commit/push yang memicu run pertama.**

## Baseline dan batas tahap

- Baseline exact: `fd71d9fc61437dce9ae8b007dd331dc1cc50a924`.
- Tree baseline: `696ba24e1b5d197062f72afca66cb816077e7c6a`.
- Baseline diverifikasi ulang dari clone publik sebelum file diubah: HEAD dan tree
  cocok, 214 file terlacak.
- Sistem tetap v0.13.0; GenVora-Cloud tetap v1.0.0 rev2 protokol 1; tanpa migrasi
  database, tanpa pasang ulang Cloud, dan TTS/dubbing tetap terhapus.
- File tahap ini hanya:
  - `.github/workflows/ci.yml` (baru)
  - `docs/CI.md` (baru)
  - `docs/CI-TEST-REPORT.md` (baru)
  - `README.md` (badge CI dan koreksi prasyarat Node)
  - `docs/INSTALL-UBUNTU.md` (koreksi prasyarat Node)
- Tidak ada kode runtime Rust/Python/web, versi Cargo/package/OpenAPI, modul Cloud,
  migrasi, `scripts/test.sh`, atau smoke E2E yang diubah.
- Keribetan harian sesudah CI aktif: 0 terminal tambahan, 0 proses lokal tambahan,
  dan 0 klik wajib untuk push/pull request biasa.

## Workflow yang dibuat

- Trigger push branch apa pun, `pull_request`, dan `workflow_dispatch`; tanpa
  `pull_request_target`, schedule, atau path filter.
- Runner GitHub-hosted `ubuntu-24.04`, permissions `contents: read` saja, tanpa
  secret/write/self-hosted.
- Semua action resmi `actions/*` dipin full SHA dan diverifikasi ulang pada
  2026-12-17 lewat `git ls-remote` repository resmi:
  - `actions/checkout` v7.0.1 `3d3c42e5aac5ba805825da76410c181273ba90b1`
  - `actions/setup-node` v7.2.0 `8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce`
  - `actions/setup-python` v7.1.0 `6d4fd22b20465ccc0f7354476588e8df7c9ca0e0`
  - `actions/cache` v6.1.0 `55cc8345863c7cc4c66a329aec7e433d2d1c52a9`
  - `actions/upload-artifact` v7.0.2 `cf430e030ddbb5b0abf93d22962f4752f3646cd9`
- Job `test` timeout 30 menit: checkout `persist-credentials: false`, Python 3.12,
  Node 24 cache npm dari lockfile, FFmpeg apt + verifikasi `libx264`, cetak versi
  toolchain, cache registry/git Cargo saja, `cargo fetch --locked`, `npm ci`,
  `./scripts/test.sh`, lalu `npm run check:api`.
- Job `e2e` timeout 45 menit, `needs: test`, hanya push `main` atau
  `workflow_dispatch`, belum required check: setup yang sama, `npm ci` + build,
  Playwright dari requirements, `playwright install --with-deps chrome`, tentukan
  executable Chrome dan cetak versinya, jalankan smoke dengan
  `GENVORA_E2E_CHROMIUM` dan `python3 -u`, artifact hanya saat gagal dengan
  retensi 7 hari dan `if-no-files-found: ignore`.
- Concurrency per workflow + PR/branch; cancel-in-progress hanya untuk
  `pull_request`.
- Cache hanya unduhan npm dan registry/git Cargo. `target/`, `node_modules`,
  browser, storage, model, dan `.env` tidak di-cache.
- Dokumentasi Node tidak lagi menjanjikan Node 20 penuh: Node 22.12+ dengan Node 24
  terverifikasi CI, sesuai lockfile web.
- Badge README ditambahkan tanpa klaim hijau sebelum run GitHub nyata.

## Pemeriksaan statis workflow

- Parse YAML dengan PyYAML 6.0.1: lulus; job `test` dan `e2e` terbaca, trigger
  push branch `**`, `pull_request`, dan `workflow_dispatch` terbaca.
- actionlint resmi v1.7.12 diunduh dari rilis `rhysd/actionlint`; checksum
  `actionlint_1.7.12_linux_amd64.tar.gz` cocok dengan file checksums resmi.
  Percobaan ekstrak pertama gagal karena tar mencoba mengubah ownership ke
  uid/gid 1001; diulang dengan `--no-same-owner` dan berhasil. Itu kegagalan
  prasyarat lingkungan ekstrak, bukan workflow.
- `actionlint -verbose .github/workflows/ci.yml`: **0 error**, exit 0. Aturan
  shellcheck dan pyflakes nonaktif karena executable-nya tidak ada di PATH
  lingkungan nana; jadi shellcheck/pyflakes tidak diklaim lulus.
- Audit statis tambahan lulus: tidak ada `pull_request_target`, konteks `secrets.`,
  write permission, self-hosted, schedule, path filter, action tak ter-pin,
  cache `target`, atau artifact selain kegagalan E2E. `contents: read` ada di
  level workflow dan kedua job; checkout `persist-credentials: false` ada di
  kedua job; kedua job memakai `ubuntu-24.04`.

## Test di lingkungan nana

Toolchain yang dipakai:

- rustc 1.100.1, cargo 1.100.1
- Python 3.12.3
- Node v24.22.1, npm 10.9.4
- FFmpeg/FFprobe 8.1.2 dengan encoder `libx264`

Hasil persis:

| Pemeriksaan | Hasil |
|---|---|
| `cargo fetch --locked` | exit 0 |
| `npm ci` di `apps/web` | exit 0, 125 package terpasang |
| `./scripts/test.sh` | exit 0 |
| Rust unit + integrasi | 208 lulus, 0 gagal, 0 ignored |
| Python Whisper | 23 test, OK |
| Python NLLB | 6 test, OK |
| Python GenVora-Cloud | 78 test, OK |
| Typecheck web | lulus |
| Vitest | 103 lulus dalam 13 file |
| Production build web | lulus; peringatan lama chunk hls.js >500 kB |
| `npm run check:api` | exit 0; tipe OpenAPI hasil generate tidak berubah |
| E2E fixture | 35 baris OK (1–34 plus 6b), `E2E OK`, exit 0 |

E2E lokal memakai Playwright 1.66.0 di virtualenv terpisah dan Google Chrome for
Testing 160.0.8195.19 yang sudah tersedia di cache Playwright lingkungan nana,
ditunjuk lewat `GENVORA_E2E_CHROMIUM`. Smoke membangun ulang web produksi karena
dist dianggap tidak ada/basi, lalu semua fase fixture lulus. E2E ini tidak
menghubungi TeraBox, situs nyata, provider nyata, atau model AI nyata.

## Packaging dan verifikasi deliverable

- ZIP lengkap satu root `GenVora-Stream-CI-awal/` dibuat dari tree tahap ini,
  berisi source lengkap termasuk workflow, `docs/CI.md`, laporan ini, daftar
  perubahan, dan checklist pasang lokal berhenti sebelum commit di `docs/CI.md`.
- Patch terhadap baseline `fd71d9f` dibuat dari diff lima file tahap ini.
- Ekstrak ZIP ke folder bersih, `npm ci`, lalu `./scripts/test.sh`: lulus exit 0.
- Clone bersih baseline exact `fd71d9f`, `git apply --check`, apply patch, reverse
  check, bandingkan tree hasil patch dengan ekstrak ZIP, lalu test ulang:
  lulus exit 0 dan tree identik di luar `.git`, `target`, `node_modules`, `dist`,
  dan cache Python.
- Scan ZIP dan diff: tidak ada `.git`, `.env` rahasia, secret, `target`,
  `node_modules`, `dist`, storage runtime selain `storage/.gitkeep`, cache, model,
  atau artefak E2E.
- Ukuran dan SHA-256 ZIP/patch dilaporkan di chat penyerahan, bukan di dokumen ini,
  agar laporan tidak mengubah hash deliverable yang memuatnya.

## Belum terverifikasi

- **CI belum terbukti hijau di GitHub.** Belum ada commit, merge, push branch/PR,
  push `main`, branch protection/required checks, Dependabot, CodeQL, tag, atau
  rilis pada tahap ini.
- Versi persis Rust stable, FFmpeg, Chrome, dan paket apt di runner
  `ubuntu-24.04` saat run pertama belum dibuktikan; baca dari log run itu.
- Dukungan H.264/AAC Google Chrome hasil `playwright install chrome` di
  GitHub-hosted runner belum dibuktikan sampai job `e2e` hijau di GitHub.
- Durasi job dan cache hit/miss di GitHub belum diukur; timeout 30/45 menit adalah
  rekomendasi awal.
- MSRV Rust 1.75, Python 3.9, dan seluruh rentang Node 22.12+ belum dibuktikan;
  CI memakai Rust stable runner, Python 3.12, dan Node 24.
- `cargo fmt`, clippy, audit CVE, coverage, dan SBOM lengkap belum menjadi gerbang
  CI.
- Setting GitHub Actions dan branch protection/ruleset akun pemilik belum
  diperiksa dan tidak diasumsikan.
