# CI GitHub Actions

Workflow CI awal GenVora-Stream ada di `.github/workflows/ci.yml`. CI ini adalah
infrastruktur pengembangan: sistem tetap v0.13.0, GenVora-Cloud tetap v1.0.0 rev2
protokol 1, tidak ada migrasi database, dan tidak ada perubahan perilaku runtime.

Badge di README menampilkan status workflow pada branch bawaan. Badge dan workflow
yang valid secara YAML **belum membuktikan CI hijau**; bukti hijau hanya run
GitHub Actions nyata yang selesai sukses pada commit yang sama.

## Kapan CI berjalan

- Push ke branch apa pun: job `test`.
- Pull request: job `test`.
- Push ke `main`: job `test`, lalu job `e2e` bila `test` lulus.
- `workflow_dispatch`: job `test`, lalu job `e2e` bila `test` lulus. Workflow baru
  umumnya baru dapat dijalankan manual sesudah masuk branch bawaan.

Tidak ada jadwal otomatis dan tidak ada path filter pada CI awal.

## Job `test`

Job `test` berjalan di runner GitHub-hosted `ubuntu-24.04` dengan timeout 30 menit.
Langkahnya:

1. Checkout tanpa menyimpan kredensial.
2. Python 3.12 dan Node 24.
3. FFmpeg dari apt Ubuntu, dengan verifikasi encoder `libx264`.
4. Cetak versi Rust, Cargo, Python, Node, npm, FFmpeg, dan FFprobe.
5. Cache hanya registry/git Cargo dan unduhan npm.
6. `cargo fetch --locked` untuk memastikan `Cargo.lock` sinkron.
7. `npm ci` di `apps/web` agar persis `package-lock.json`.
8. `./scripts/test.sh` yang sama dengan test lokal.
9. `npm run check:api` untuk memastikan tipe OpenAPI hasil generate tidak basi.

Rust memakai stable bawaan runner dan versinya dicetak di log. Karena itu CI awal
tidak membuktikan MSRV Rust 1.75. Node 24 adalah versi Node yang diverifikasi CI;
lockfile web saat ini mensyaratkan Node 22.12+ untuk sebagian tool test.

## Job `e2e`

Job `e2e` berjalan di `ubuntu-24.04` dengan timeout 45 menit, hanya sesudah job
`test` lulus, dan pada awalnya hanya untuk push `main` atau `workflow_dispatch`.
Job ini belum menjadi required check.

Job memasang dependensi web, membangun web produksi, memasang Playwright dari
`tests/end-to-end/requirements.txt`, memasang Google Chrome beserta dependensi
sistemnya lewat Playwright, mencetak executable dan versi Chrome, lalu menjalankan:

```bash
GENVORA_E2E_CHROMIUM=<executable-chrome> python3 -u tests/end-to-end/smoke.py
```

E2E memakai fixture lokal: worker transkripsi fake, terjemahan mock berlabel
tiruan, yt-dlp palsu, Cloud fixture, dan Hy-MT3 fixture. CI tidak menghubungi
TeraBox, situs video, provider terjemahan nyata, atau model AI nyata, dan tidak
membutuhkan secret.

Bila E2E gagal, workflow meng-upload `tests/end-to-end/artifacts/` sebagai artifact
`e2e-failure-artifacts` dengan retensi 7 hari. Bila folder itu tidak ada, upload
diabaikan. Job `test` tidak meng-upload artifact.

## Keamanan workflow

- Permissions hanya `contents: read`.
- Trigger pull request memakai `pull_request`, bukan `pull_request_target`.
- Tidak ada secret, write permission, atau self-hosted runner.
- Semua action adalah action resmi `actions/*` yang dipin ke full commit SHA dengan
  komentar versi.
- Checkout memakai `persist-credentials: false`.
- Cache hanya unduhan npm dan registry/git Cargo. `target/`, `node_modules`,
  browser, storage, model, dan `.env` tidak di-cache.
- Run pull request lama dibatalkan bila ada run baru untuk PR yang sama; run push
  branch/`main` dibiarkan selesai.

## Membaca kegagalan

1. Buka tab **Actions** di GitHub dan pilih run dengan commit yang dimaksud.
2. Buka job yang merah (`Test` atau `E2E fixture`).
3. Baca langkah pertama yang gagal dan log versi toolchain di awal job.
4. Untuk kegagalan E2E, unduh artifact `e2e-failure-artifacts` bila tersedia.
5. Perbaiki akar masalahnya; jangan menganggap CI hijau dari test lokal saja.

Kegagalan dapat berasal dari kode, lockfile, browser/codec, atau perubahan image
runner. Log run adalah sumber kebenaran untuk versi toolchain saat run itu.

## Checklist pasang lokal tahap CI awal

Alur patch biasa, berhenti sebelum commit:

1. Pastikan checkout lokal berada di `main` bersih pada baseline `fd71d9f`.
2. Verifikasi ukuran dan SHA-256 patch yang terunduh.
3. Buat branch baru dari `main`.
4. Jalankan `git apply --check` sebelum `git apply`.
5. Jalankan `./scripts/test.sh` dan tunggu `EXIT:0`.
6. Stage perubahan dan periksa tepat lima file tahap ini; pastikan tidak ada file
   terlarang ter-stage.
7. Berhenti sebelum commit. Commit, merge, push branch, membuka PR, push `main`,
   branch protection/required checks, tag, dan rilis masing-masing menunggu
   instruksi terpisah.

Cadangan `storage/` tidak wajib untuk tahap ini karena tidak ada migrasi database
dan tidak ada perubahan runtime.

## Rollback

Bila workflow menyebabkan masalah, revert commit CI atau hapus
`.github/workflows/ci.yml` lewat commit terpisah atas instruksi pemilik. Sesuaikan
badge README dalam rollback yang sama. Rollback CI tidak mengubah data aplikasi,
storage, modul Cloud, atau versi sistem. Cache dan artifact GitHub lama kedaluwarsa
sesuai retensinya.

## Yang belum dibuktikan CI awal

- Run GitHub Actions nyata belum terbukti sampai workflow dipush dan run selesai.
- MSRV Rust 1.75, Python 3.9, dan seluruh rentang Node 22.12+ belum dibuktikan;
  CI memakai Rust stable runner, Python 3.12, dan Node 24.
- `cargo fmt`, clippy, audit CVE, coverage, SBOM lengkap, Dependabot, CodeQL, dan
  branch protection/required checks belum menjadi bagian CI awal.
- Dukungan H.264/AAC Google Chrome hasil install Playwright di runner GitHub baru
  terbukti sesudah job `e2e` benar-benar hijau di GitHub.
