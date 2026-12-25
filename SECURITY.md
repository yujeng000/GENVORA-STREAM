# Keamanan

GenVora-Stream adalah aplikasi **lokal satu pengguna**. Model ancaman
utamanya adalah komputer dan jaringan rumah pemiliknya sendiri, bukan
layanan publik multi-pengguna.

## Batas pemakaian yang aman

- Jalankan di `localhost`/loopback. Jangan mengekspos Core atau web ke
  internet tanpa reverse proxy, TLS, dan autentikasi yang benar-benar
  Anda pahami.
- Hostname LAN/publik atau bind `0.0.0.0` membutuhkan
  `GENVORA_ALLOWED_HOSTS`; kata sandi (`GENVORA_PASSWORD`) sangat
  disarankan begitu aplikasi dapat dijangkau perangkat lain.
  Mengganti kata sandi mencabut sesi yang ada.
- GenVora tidak pernah meminta cookie, token sesi, atau kata sandi
  layanan pihak ketiga. Alur TeraBox adalah unduhan resmi terbantu
  browser: pengguna login dan mengunduh sendiri di situs resmi, lalu
  GenVora mengimpor berkas selesai dari folder unduhan.
- Impor tautan lewat yt-dlp bersifat opt-in. Lisensi alat tidak memberi
  hak mengunduh konten orang lain; pengguna bertanggung jawab atas hak
  konten yang diprosesnya.
- Cadangkan `storage/` sebelum upgrade. Downgrade melewati migrasi
  database v0.6 (`0003`/skema 2) tidak didukung.

## Melaporkan masalah

Laporkan kerentanan lewat issue GitHub di repository ini, tanpa
menyertakan kata sandi, token, cookie, tautan berbagi, atau data
pribadi. Bila laporan membutuhkan detail sensitif, tulis dulu garis
besarnya di issue dan minta jalur privat dari pemilik repository.

## Lisensi

Kode proyek berlisensi AGPL-3.0-only sejak v1.0.0 (lihat `LICENSE`).
Komponen pihak ketiga dan model eksternal mempunyai lisensi
masing-masing; lihat `THIRD_PARTY_NOTICES.md`.
