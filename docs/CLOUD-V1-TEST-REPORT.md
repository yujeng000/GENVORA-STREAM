# Laporan test GenVora-Cloud v1.0.0 rev2

Tanggal: 15 Desember 2026 (Asia/Jakarta). Baseline
`9c34e1fad9f623ce5c12053461f3d6268629fdec`, tanpa tag. Sistem tetap
v0.10.0, modul 1.0.0, protokol aditif 1. Semua bahan lokal: fixture FFmpeg,
probe/stub berlabel, Whisper `--fake`, terjemahan `mock`. Tidak ada akun,
login, tautan yang di-fetch, atau unduhan TeraBox nyata.

## Hasil pohon kerja

`./scripts/test.sh` EXIT:0:

- Rust **223/223** (117 unit + integrasi; cloud 12).
- Python Whisper **23**, NLLB **6**, modul cloud **78**.
- Vitest **127/127** dalam 13 file, typecheck dan production build lulus.
  Peringatan chunk hls.js lama tetap ada.

Cakupan rev2: tiap hostname dari 22 hostname berbagi persis yang dikenali
diterima unduhan terbantu dengan kode yang sama, dan daftarnya diulang di
test supaya penambahan diam-diam gagal; Open Platform menolak 21 host
non-resmi itu pada parser-nya, dan `resolve` menolak alias sebelum
transport apa pun; sesi
fixture `terasharelink.com` menghasilkan `open_url` persis
`www.terabox.com` tanpa host alias atau kode di sesi internal, respons GET,
atau log; http, userinfo termasuk kosong, port `0`/`443`/kosong,
query/fragmen termasuk `?`/`#` kosong, subdomain, trailing dot,
lookalike/akhiran/awalan, punycode/homoglyph, domain tak dikenal,
`/sharing/link`, garis miring akhir, path salah, dan percent-encoding
ditolak; huruf besar skema/host dan bentuk `1-...` diterima; pesan galat
tidak menggemakan masukan. Semua kode tautan fixture buatan sendiri.

Cakupan baru: folder operator/XDG/sistem/overlap/FFprobe hilang; URL
kanonis tidak tersimpan/terlog; baseline/inode, hidden/symlink/direktori,
semua partial, stabil+tenang, timeout/cancel, satu/beberapa, bukan video,
batas ukuran/durasi, probe di luar lock/anggaran/backoff, claim/complete/
abort/idempotensi/karantina, upgrade/staging/rollback; Core proxy/ID/hak,
Pustaka, abort saat gagal, engine mati, rantai fake+mock, complete gagal
dan retry, cancel saat claim, modul lama/mati; UI auth belum terkonfigurasi,
anchor aman, polling, pilihan, cancel/reset, retry POST, mesin/provider/
saklar terjemahan mati, status sumber berubah.

## E2E browser

Playwright dengan Chrome for Testing 160.0.8195.19: **29 baris OK, E2E OK**.
Langkah lama tetap lulus. Langkah 26–28 menjalankan modul nyata dan folder
Downloads fixture; satu sesi dimulai dari tautan fixture
`terasharelink.com` buatan sendiri dan href-nya tetap persis kanonis
`www.terabox.com`: `.crdownload` menjadi satu MP4, otomatis masuk Pustaka
tanpa salinan ganda, transkrip fake + terjemahan mock otomatis; beberapa
berkas hanya pilihan yang diimpor; cancel bekerja. Anchor resmi tidak
diklik dan guard mencatat nol permintaan http/https browser bukan
127.0.0.1. Ini bukan bukti TeraBox nyata. Chrome memakai HLS native, jadi
hls.js tetap belum terlatih.

Dua percobaan E2E awal gagal lingkungan sebelum test: executable headless
shell Playwright tidak ada, lalu path socket Chrome terlalu panjang di
TMPDIR workspace. Run dengan Chrome terpasang dan TMPDIR normal lulus, dan
run final sesudah perbaikan review juga lulus.

## Review dan perbaikan

Review independen menemukan risiko retry complete, FFprobe di bawah lock,
UI macet sesudah restart, status sumber, partial saat claim, POST impor,
staging manage, cache probe sementara, cancel saat send, saklar terjemahan,
folder sistem/race hapus, dan ketidakcocokan dokumen. Semuanya diperbaiki
dengan test regresi sebelum hasil di atas.

## Verifikasi pengemasan

Ekstrak ZIP rev2 final menjalankan `./scripts/test.sh` EXIT:0 dengan
hitungan yang sama. Patch penuh rev2 lulus `git apply --check` dan
`git apply` pada clone bersih `9c34e1f`, tree source-nya identik dengan
ekstrak ZIP di luar `.git`, lalu test di clone itu EXIT:0 lagi. Patch
inkremental juga diuji pada skenario persis pengguna lama: clone baseline +
patch v1 lama, 33 file ter-stage, lalu `git apply --check`/`git apply`
inkremental di working tree, tree source identik rev2, 35 file ter-stage
sesudah stage ulang, dan test modulnya lulus; penyegaran salinan modul
terpasang 1.0.0 lama pada checklist disimulasikan di storage sementara dan
kode rev2 yang terpasang sesudahnya. ZIP lulus `unzip -t`, satu folder akar,
tanpa `.git`, `.env`, storage/models selain `.gitkeep`, target,
node_modules, dist, cache, atau berkas sementara. Ukuran dan SHA-256 final
ada di laporan penyerahan, bukan di dalam ZIP atau patch yang di-hash.

## Belum terverifikasi

Akun/tautan/login/kode/tombol unduh/nama berkas/unduhan TeraBox nyata,
termasuk kesetaraan kode nyata dari domain berbagi yang dikenali di situs
resmi (hanya `www.terabox.com` yang resmi terdokumentasi),
Open Platform nyata, Ubuntu dan browser pemilik proyek, streaming langsung,
Firefox/Safari/ponsel nyata, hls.js, model Whisper/terjemahan nyata pada
alur ini, suara natural, MSRV Rust 1.75, CVE/SBOM.
