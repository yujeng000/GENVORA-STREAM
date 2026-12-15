# Checklist pasang GenVora-Cloud v1.0.0 rev2 (dari 9c34e1f)

Sistem tetap v0.10.0, modul 1.0.0, protokol 1, tanpa migrasi database.
Konfigurasi lama tetap bisa dipakai; modul mati tanpa `GENVORA_CLOUD_URL`.
Cadangkan `storage/` karena itu data Pustaka dan modul, dan cadangan dapat
memuat kredensial/token modul sehingga harus diperlakukan sebagai rahasia.

Artefak rev2 (revisi domain berbagi sebelum commit pertama tahap ini):

- `GenVora-Stream-v0.10.0-Cloud-v1.0.0-rev2.zip` — source lengkap.
- `genvora-cloud-v1.0.0-rev2-9c34e1f.patch` — patch penuh dari baseline,
  **35 file**.
- `genvora-cloud-v1.0.0-mirror-fix.patch` — patch inkremental **16 file**
  hanya untuk tree yang sudah memasang Cloud v1.0.0 lama persis
  (baseline + `genvora-cloud-v1.0.0-9c34e1f.patch`, 33 file).

SHA-256 final ada di laporan penyerahan, bukan di dokumen ini: patch memuat
dokumen ini, jadi hash patch di dalamnya tidak akan pernah konsisten.

## Pasang baru dari baseline

1. Hentikan backend, modul cloud, dan worker yang menulis storage. Masuk ke
   proyek dan pastikan tree bersih di `main`, HEAD `9c34e1f`. Berhenti bila
   berbeda.
2. Periksa SHA-256 `genvora-cloud-v1.0.0-rev2-9c34e1f.patch` terhadap laporan
   penyerahan.
3. Cadangkan storage ke tujuan yang belum ada, misalnya
   `cp -a storage ../GenVora-Stream-storage-backup-pre-cloud-v1`.
4. Buat branch `cloud-v1-assisted`, jalankan `git apply --check` pada patch
   di `~/Downloads`, lanjut hanya bila 0, lalu `git apply`. Hasilnya 35 file.
5. Jalankan `./scripts/test.sh; echo EXIT:$?`; lanjut hanya bila `EXIT:0`.
   Test hanya fixture lokal, tanpa akun atau jaringan TeraBox.
6. Periksa jumlah file dan pastikan tidak ada `.env`, `storage/` selain
   `.gitkeep`, `target/`, `node_modules/`, `dist/`, cache, atau rahasia.
   Stage bila diminta, lalu **berhenti sebelum commit** sampai pemilik
   proyek memerintahkan commit, merge, dan push masing-masing.

## Sudah memasang Cloud v1.0.0 lama (33 file ter-stage)

Jangan pasang patch penuh di atasnya; pakai patch inkremental.

1. Hentikan modul cloud, backend, dan dev server lebih dulu. Modul Python
   memang harus dimulai ulang, dan salinan modul terpasang di storage juga
   harus disegarkan (langkah 5), karena versinya tetap 1.0.0 sedangkan
   `cloud.sh` hanya memasang bundel yang *lebih baru* — restart saja akan
   tetap menjalankan kode 1.0.0 lama.
2. Pastikan branch `cloud-v1-assisted`, HEAD `9c34e1f`, tepat 33 file
   ter-stage, dan tidak ada file tak ter-stage atau tak terlacak. Berhenti
   bila berbeda. Periksa SHA-256 `genvora-cloud-v1.0.0-mirror-fix.patch`
   terhadap laporan penyerahan.
3. `git apply --check ~/Downloads/genvora-cloud-v1.0.0-mirror-fix.patch`,
   lanjut hanya bila 0, lalu `git apply` patch yang sama. Patch diterapkan
   ke working tree; index lama tidak disentuh langkah ini.
4. Jalankan `./scripts/test.sh; echo EXIT:$?`; lanjut hanya bila `EXIT:0`.
   Lalu stage ulang file tahap ini dan periksa: tepat **35 file ter-stage**,
   tidak ada yang tak ter-stage/tak terlacak, dan tidak ada path terlarang
   pada langkah 6 di atas. Berhenti sebelum commit.
5. Segarkan salinan modul terpasang, hanya bila
   `storage/modules/genvora-cloud/versions/1.0.0` ada dan modul sedang mati:
   pindahkan direktori itu ke cadangan di luar `versions/` yang belum ada,
   misalnya `storage/modules/genvora-cloud/versions-1.0.0-pre-mirror-fix`,
   lalu jalankan
   `python3 modules/genvora-cloud/manage.py --root storage/modules/genvora-cloud install`.
   Pengelola menyalin bundel rev2, menjalankan health check-nya, dan tidak
   menyentuh `data/` modul. Bila `GENVORA_STORAGE_DIR` di `.env` bukan
   `./storage`, pakai storage itu di kedua path. Jangan menghapus cadangan
   atau `data/` untuk langkah ini.
6. Jalankan lagi `./scripts/cloud.sh`, backend, dan dev server, lalu periksa
   `/api/cloud` dan panelnya seperti di bawah.

## Cek fungsi sebelum commit (bila dipilih)

Pastikan browser dan GenVora berada di komputer yang sama. Folder unduhan
bawaan adalah XDG atau `~/Downloads`; bila browser memakai folder lain, set
path absolutnya sebagai `GENVORA_CLOUD_DOWNLOADS_DIR` di `.env`. Set
`GENVORA_CLOUD_URL=http://127.0.0.1:8780`, jalankan `./scripts/cloud.sh`,
lalu backend. Start pertama memasang modul 1.0.0 yang belum pernah
terpasang; log harus menyebut GenVora-Cloud 1.0.0.

Uji hanya tautan video milik sendiri atau yang jelas diizinkan: mulai sesi
di Streaming online, buka TeraBox resmi, login dan unduh sendiri, lalu
periksa video masuk Pustaka dan tidak dobel di Downloads. Tautan dari domain
berbagi yang dikenali dibuka di `www.terabox.com`, bukan di domain itu;
jangan login di domain berbagi. Bila situs resmi tidak mengenal kodenya, atau
TeraBox memaksa aplikasi/premium atau tidak memberi unduhan, catat apa
adanya; GenVora tidak mengakali batas itu.
