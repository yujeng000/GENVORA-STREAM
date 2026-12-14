# Deployment (satu pengguna, di balik HTTPS)

GenVora-Stream adalah aplikasi **satu pengguna** tanpa akun/peran. Bentuk yang didukung:
backend loopback menyajikan API + UI hasil build, worker AI loopback, dan satu reverse proxy
HTTPS di depannya bila harus diakses dari jaringan. Ini bukan panduan layanan publik
multi-pengguna, dan v0.7 bukan rilis publik.

Aturan yang ditegakkan kode: bind non-loopback ditolak kecuali `GENVORA_ALLOW_REMOTE=1`
**dan** `GENVORA_PASSWORD` diisi; mesin transkripsi wajib loopback; provider terjemahan/TTS
loopback kecuali opt-in `*_ALLOW_REMOTE` (HTTP tanpa enkripsi — teks transkrip/terjemahan
lewat jaringan apa adanya). Rekomendasi: tetap bind `127.0.0.1:8080` dan biarkan proxy yang
menghadap jaringan.

## Build

```bash
(cd apps/web && npm ci && npm run build)
cargo build --release -p genvora-core
```

Backend **tidak membaca `.env`**; ia hanya membaca environment. Di systemd pakai
`EnvironmentFile` terpisah (formatnya bukan shell: satu `KUNCI=nilai` per baris, tanpa
`export`, hati-hati dengan tanda kutip dan `#` di dalam nilai), milik pengguna layanan dan
`chmod 600` karena berisi kata sandi/kunci API.

## Contoh unit systemd (backend)

Sesuaikan pengguna dan path; path absolut untuk storage dan web dir.

```ini
[Unit]
Description=GenVora-Stream
After=network.target

[Service]
User=genvora
WorkingDirectory=/opt/GenVora-Stream
EnvironmentFile=/etc/genvora/genvora.env
ExecStart=/opt/GenVora-Stream/target/release/genvora-core
Restart=on-failure
NoNewPrivileges=true
PrivateTmp=true

[Install]
WantedBy=multi-user.target
```

`/etc/genvora/genvora.env` (contoh; jangan commit berkas aslinya):

```text
GENVORA_BIND=127.0.0.1:8080
GENVORA_STORAGE_DIR=/var/lib/genvora/storage
GENVORA_WEB_DIR=/opt/GenVora-Stream/apps/web/dist
GENVORA_PASSWORD=ganti-dengan-kata-sandi-panjang
GENVORA_COOKIE_SECURE=1
GENVORA_ALLOWED_HOSTS=genvora.contoh.com
GENVORA_ENGINE_URL=http://127.0.0.1:8765
RUST_LOG=info
```

Worker (transkripsi :8765, Hy-MT3 :8081, NLLB :8082, Ollama :11434, LibreTranslate :5000,
TTS operator tanpa port bawaan) dijalankan sebagai unit sendiri-sendiri di loopback, dengan
storage/audio yang sama untuk mesin transkripsi. Skrip `scripts/engine.sh` dan
`translator.sh` membaca `.env` di root repo; di systemd lebih jelas memanggil perintahnya
langsung atau menyamakan environment-nya. Aplikasi tetap jalan tanpa worker: fitur terkait
melaporkan tidak tersedia.

## Reverse proxy HTTPS

Wajib diperhatikan, apa pun proxy-nya (contoh nginx di bawah):

- **HTTPS sungguhan** di proxy dan `GENVORA_COOKIE_SECURE=1`, kalau tidak cookie sesi tidak
  bertanda Secure. Kata sandi tetap wajib.
- **Host**: v0.7 menolak header Host asing. Teruskan Host asli (`proxy_set_header Host
  $host;`) dan isi nama publik di `GENVORA_ALLOWED_HOSTS` (host atau host:port, tanpa
  skema). Bila proxy mengganti Host, masukkan origin publiknya ke `GENVORA_CORS_ORIGINS`
  sebagai gantinya. Permintaan yang mengubah keadaan juga memeriksa `Origin`.
- **Unggahan besar**: naikkan batas body proxy di atas `GENVORA_MAX_UPLOAD_MB` (bawaan
  2048 MB) dan matikan buffering permintaan, kalau tidak unggahan tus/multipart besar
  ditolak atau ditampung proxy dulu.
- **SSE** (`/api/events`): matikan buffering respons dan beri timeout baca panjang, kalau
  tidak status job tidak mengalir.
- **Range**: jangan membuang header `Range`/`If-Range` dan jangan menyangga respons media;
  pemutaran dan lompat posisi bergantung pada 206 Partial Content dari backend.
- Aplikasi tidak memercayai `X-Forwarded-For` untuk rate limit: batas login tetap global
  (8 percobaan/10 menit), jadi pihak luar dapat memicu blokir sementara. Pertimbangkan
  membatasi akses di proxy/firewall (VPN, daftar izin IP) di samping kata sandi.

```nginx
server {
    listen 443 ssl;
    server_name genvora.contoh.com;
    # ssl_certificate ...; ssl_certificate_key ...;

    client_max_body_size 2100m;
    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_request_buffering off;   # unggahan besar mengalir
        proxy_buffering off;           # SSE dan media mengalir
        proxy_read_timeout 1h;         # SSE/unggahan panjang
        proxy_send_timeout 1h;
    }
}
```

## Firewall

Hanya port proxy (443) yang boleh masuk dari jaringan. Backend 8080 dan semua worker
(8765, 8081, 8082, 11434, 5000, TTS operator) tetap loopback dan tidak dibuka di firewall;
worker Python juga menolak Host non-loopback, tetapi itu pertahanan kedua, bukan alasan
membukanya. `GENVORA_ALLOW_PRIVATE_URLS` jangan pernah dipakai di deployment.

## Operasi

- Log backend ke journal (`RUST_LOG=info`); detail error provider dan rahasia tidak dicatat,
  tetapi log tetap dapat memuat path dan pesan yt-dlp — perlakukan sebagai data pribadi.
- Disk: media asli + salinan playback + trek dubbing; impor dibatasi penjaga folder
  sementara, tetapi tidak ada kuota total pustaka. Pantau ruang `storage/`.
- Cadangan dan pemulihan: `docs/BACKUP-RESTORE.md`. Pembaruan v0.7 membuat semua sesi lama
  tidak berlaku (login ulang sekali) dan dapat menjawab 403 sampai `GENVORA_ALLOWED_HOSTS`
  benar.
- yt-dlp/relay tetap opt-in. yt-dlp mengikuti redirect sendiri dan URL impor utuh tersimpan
  di `jobs.params`; jangan mengaktifkan keduanya di server yang tidak Anda kendalikan
  sepenuhnya.
