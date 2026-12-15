# GenVora-Cloud v1.0.0 — daftar perubahan

Baseline `9c34e1fad9f623ce5c12053461f3d6268629fdec`. Sistem GenVora-Stream
tetap **v0.10.0**; hanya modul GenVora-Cloud naik **0.1.0 → 1.0.0**.
Protokol tetap **1**: endpoint dan field capability baru bersifat aditif,
Core baru memberi default untuk modul lama, dan rollback modul ke 0.1.0
tetap satu protokol. Tanpa migrasi database, dependensi baru, MissAV,
dubbing baru, suara natural, atau rilis sistem v1.

## Alur resmi gratis

1. Di Streaming online, pengguna menempel tautan berbagi, menyatakan
   berhak mengunduh, memilih bahasa tujuan, dan boleh menyalakan transkrip
   + terjemahan otomatis.
2. Modul memvalidasi `https://www.terabox.com/s/1...` atau bentuk yang sama
   pada hostname berbagi persis yang dikenali (daftar dan batas buktinya di
   README modul; selain situs resmi tidak ada yang diklaim resmi) secara
   lokal, tanpa fetch/DNS server-side ke host mana pun, lalu membangun ulang
   dan mengembalikan URL kanonis `www.terabox.com` sekali. URL utuh tidak
   disimpan di sesi, DB, metadata, atau log. Jalur Open Platform tetap hanya
   `www.terabox.com`, karena jalur resolve Core me-resolve DNS hostname
   masukan sebelum modul sedangkan unduhan terbantu sengaja tidak.
3. Pengguna membuka TeraBox resmi di tab baru dan login, memasukkan kode,
   memilih, serta mengunduh sendiri. GenVora tidak membaca kata sandi,
   cookie, NDUS, token/sesi/riwayat browser, dan tidak mengakali
   autentikasi, verifikasi, kuota, premium, atau kontrol akses.
4. Selama sesi aktif (batas menunggu 2 jam), modul memindai secara lazy
   tingkat atas folder unduhan operator: `GENVORA_CLOUD_DOWNLOADS_DIR`,
   lalu XDG, lalu `~/Downloads`. Folder tidak dapat ditentukan permintaan
   HTTP. Berkas lama, hidden, symlink, direktori, dan partial browser
   diabaikan/ditahan; berkas baru harus stabil dan tenang, lalu lolos
   FFprobe serta batas ukuran/durasi Core.
5. Satu video valid diimpor otomatis; beberapa meminta pilihan. Berkas
   terpilih di-stage aman ke tmp modul, Core memeriksa ulang kurungan path,
   ukuran nyata, FFprobe, dan durasi, lalu memakai finalisasi Pustaka yang
   sama. Sumber Downloads baru dihapus sesudah Pustaka berhasil, jadi tidak
   ada salinan ganda dan kegagalan tidak menghilangkan unduhan. Berkas yang
   tidak dipilih tidak disentuh. Lintas filesystem tentu menyalin isi selama
   transfer, tetapi hasil akhirnya satu berkas.
6. Bahasa tujuan disimpan sebagai override video. Pemrosesan otomatis hanya
   menjadwalkan transkripsi bila ada audio dan Whisper benar-benar sehat,
   lalu terjemahan bila provider layak dan sehat. Mesin/provider mati
   dilaporkan UI dan tidak menggagalkan impor.

Adapter Open Platform resmi yang belum terkonfigurasi dipertahankan apa
adanya. Tidak ada TeraBox-SIN atau kode pihak ketiga TeraBox, API key palsu,
proxy, reverse engineering, streaming langsung baru, atau klaim asal berkas:
modul hanya tahu ada video lokal baru selama sesi, bukan membuktikan browser
mengunduhnya dari TeraBox.

Revisi domain berbagi ini (rev2, sebelum commit pertama tahap ini) juga
menutup celah truthiness validator lama di kedua jalur: userinfo kosong,
port `0` atau kosong, dan `?`/`#` kosong kini ditolak. Aturan lain tidak
dilonggarkan — http, userinfo, port eksplisit, query/fragmen, subdomain,
trailing dot, lookalike/akhiran/awalan, punycode/homoglyph, domain tak
dikenal, `/sharing/link`, garis miring akhir, path salah, dan
percent-encoding tetap ditolak, dan Core Rust tidak berubah.

## Wilayah file

- Modul: `genvora_cloud/assisted.py` baru, validator `resolver.py`,
  perakitan/rute/protokol/storage,
  manifest 1.0.0, pengelola update/rollback, README/PROTOCOL, test assisted.
- Core generik: rute sesi di `cloud.rs`/`api.rs`, varian finalisasi minimal
  di `upload.rs`, rantai `auto_translate` di `transcribe.rs`, test cloud.
  Tidak ada domain atau logika TeraBox di Core.
- UI/kontrak: panel `AssistedDownload`, CloudPanel, API/types/OpenAPI,
  catatan Streaming, Vitest.
- E2E/dokumen: fase fixture lokal di `tests/end-to-end/smoke.py`,
  `docs/E2E.md`, README, `.env.example`, `scripts/cloud.sh`, dokumen ini,
  laporan test dan checklist Cloud v1.

Daftar file persis dan statistik diff ada di laporan penyerahan/patch.

## Upgrade dan rollback

`cloud.sh` kini memasang sekali bundel lebih baru yang belum pernah
terpasang, dengan health check pengelola yang sama, sehingga instalasi
0.1.0 tidak diam-diam terus berjalan. Rollback sengaja ke 0.1.0 dihormati
dan tidak dinaikkan lagi pada start berikutnya. Data modul tidak disentuh.
Job `import_cloud` bersesi yang belum selesai tidak dipahami kode lama dan
dapat gagal bila kode diturunkan di tengah jalan; selesaikan/batalkan impor
aktif sebelum downgrade. Cadangan `storage/` tetap dianjurkan.

## Belum terverifikasi

Akun, tautan, login, kode ekstraksi, tombol unduh, nama/sufiks berkas, dan
unduhan TeraBox nyata, termasuk kesetaraan kode nyata dari domain berbagi
yang dikenali di situs resmi; Open Platform nyata; Ubuntu/browser pemilik proyek;
streaming langsung; Firefox/Safari/ponsel nyata; hls.js; suara natural;
MSRV Rust 1.75; CVE/SBOM.
