# E2E browser penuh

`tests/end-to-end/smoke.py` menjalankan aplikasi sungguhan (backend Rust hasil
build, web produksi, worker Python `--fake`) di Chromium/Chrome nyata lewat
Playwright. Semua data sementara: storage, media, kata sandi uji, dan log ada
di folder temporer yang dihapus sesudahnya, dan variabel `GENVORA_*` dari
terminal sengaja dibuang agar `.env` serta `storage/` pribadi tidak tersentuh.

Yang dibuktikan adalah alur pengguna utama pada Chromium desktop dengan bahan
lokal deterministik (MP4/MKV/HLS dibuat FFmpeg; transkripsi fake; terjemahan
mock yang ditandai tiruan; yt-dlp palsu). Ini bukan bukti situs
eksternal, model AI nyata, Firefox/Safari, atau ponsel nyata.

## Cakupan

- Langkah 1–17 plus 6b: saklar terjemahan (tanpa saklar/jalur dubbing), unggah
  TUS dan resume sesudah koneksi diputus, konversi MKV, Antrean, URL MP4
  langsung, impor tautan, transkripsi dan subtitle, terjemahan mock,
  ketiadaan TTS/dubbing v0.12.0 (tanpa panel/saklar/toggle di halaman tontonan,
  endpoint lama `/dub`, `/dubbing`, `/dubbing/audio`, `/api/tts` menjawab 404
  dan tidak membuat job, UI tidak memanggil `/dubbing` atau `/api/tts` —
  pengecualian error manifest lama sudah dihapus sehingga panggilan apa pun
  membuat fase gagal), Provider rantai terjemahan saja, saringan riwayat
  Antrean.
- 18–20: HLS tanpa CORS lewat relay, MP4 lintas-origin langsung lalu relay,
  HLS langsung ber-CORS tanpa relay. Video harus benar-benar maju.
- 21–24: job gagal lalu retry, pembatalan job berjalan, hapus media dua
  langkah, halaman tidak ditemukan, semua halaman utama, viewport 390px.
- 9 dan 25: login, sesi bertahan, transkripsi terautentikasi, sesi lama
  dicabut sesudah kata sandi berubah, login baru, logout.
- 26–28 (GenVora-Cloud v1.0.0): modul cloud sungguhan dari repo ini
  (`modules/genvora-cloud/server.py`, data di
  `<storage>/modules/genvora-cloud/data`) dengan folder unduhan fixture lokal
  lewat `GENVORA_CLOUD_DOWNLOADS_DIR` dan masa stabil test 1 detik. Satu sesi
  dimulai dari tautan fixture domain berbagi buatan sendiri dan href-nya
  tetap wajib kanonis di situs resmi. Anchor
  situs resmi hanya diperiksa atributnya (`target=_blank`,
  `rel=noopener noreferrer`), tidak diklik, dan tanpa akun. Route guard
  Playwright-nya terbatas: ia hanya memutus dan mencatat permintaan
  `http`/`https` browser yang bukan ke `127.0.0.1:<port>`, jadi yang
  dibuktikannya hanya tidak ada permintaan http/https browser seperti itu
  selama fase ini — ia tidak mengawasi skema lain (mis. WebSocket) atau
  jaringan proses server/modul. Satu `.crdownload` yang menjadi `.mp4`
  otomatis masuk Pustaka, hilang dari folder unduhan, lalu transkripsi fake +
  terjemahan mock otomatis; berkas lama tidak disentuh. Beberapa berkas baru
  menunggu pilihan radio, dan pemantauan bisa dibatalkan. Ini membuktikan
  alur lokalnya, bukan perilaku situs/akun TeraBox nyata.
- 29–34 (v0.13.0): supervisor Core dengan fixture Whisper (worker Python sungguhan,
  biner/model dummy), Hy-MT3 (executable fixture `/health` + `/v1/models`), dan salinan
  GenVora-Cloud terpasang dari repo. Panel Provider membuktikan start otomatis,
  Matikan/Nyalakan/Restart lewat PID/port/health nyata, konfirmasi sesi assisted aktif,
  port bentrok tanpa membunuh proses asing, auth, dan shutdown Core menghentikan modul.
  Ini bukan bukti model asli atau Firefox/Ubuntu pemilik.
- Setiap fase diperiksa bersih: tanpa `pageerror`, pelanggaran CSP, atau error
  console/jaringan tak terduga. Galat yang sengaja dipicu (mis. unggahan yang
  diputus, kata sandi salah) diizinkan sempit per fase di dalam skrip.

## Menjalankan di Ubuntu

Prasyarat yang sama dengan aplikasi (Rust, Node, FFmpeg, dependensi
`apps/web`), ditambah Python 3 dan Chrome/Chromium.

```bash
cd ~/Projects/web-ai-video/GenVora-Stream
python3 -m venv ~/.venvs/genvora-e2e
~/.venvs/genvora-e2e/bin/pip install -r tests/end-to-end/requirements.txt
```

Lalu pilih salah satu browser:

```bash
# A. Chrome/Chromium yang sudah terpasang (disarankan; codec H.264/AAC sistem)
GENVORA_E2E_CHROMIUM="$(command -v google-chrome || command -v chromium || command -v chromium-browser)" \
  ~/.venvs/genvora-e2e/bin/python tests/end-to-end/smoke.py

# B. Chromium unduhan Playwright
~/.venvs/genvora-e2e/bin/playwright install chromium
~/.venvs/genvora-e2e/bin/python tests/end-to-end/smoke.py
```

Seluruh test plus E2E dalam satu perintah (venv harus lebih dulu di `PATH`,
karena `scripts/test.sh` memakai `python3` dari `PATH`):

```bash
PATH="$HOME/.venvs/genvora-e2e/bin:$PATH" E2E=1 ./scripts/test.sh
```

Tambahkan `GENVORA_E2E_CHROMIUM=...` pada perintah itu bila memakai browser
terpasang. Port dapat diganti lewat `GENVORA_E2E_PORT`,
`GENVORA_E2E_FILE_PORT`, `GENVORA_E2E_ENGINE_PORT`, dan
`GENVORA_E2E_CLOUD_PORT`, dan `GENVORA_E2E_HYMT3_PORT` bila 18080/18081/18090/18091/18092
sedang dipakai.

Catatan codec: bahan uji MP4/HLS adalah H.264/AAC dengan sengaja. Bila browser
pilihan tidak mendukung codec itu, test akan gagal pada pemutaran — itu hasil
yang jujur tentang browser tersebut, bukan alasan mengganti bahan uji. Pakai
Chrome terpasang atau Chromium unduhan Playwright.

HLS dapat diputar native atau lewat hls.js tergantung browser; langkah 20
mencetak jalur yang terjadi. Keduanya sah selama video maju tanpa pelanggaran
CSP.

## Bila gagal

Skrip mencetak langkah terakhir yang lulus, ekor log backend/mesin, dan path
artefak di `tests/end-to-end/artifacts/<waktu>/` (screenshot halaman yang
masih terbuka, `diagnostics.json` berisi versi browser serta pageerror,
console, permintaan gagal, dan HTTP >= 400 per fase, plus log proses).
Folder artefak diabaikan Git. Lokasinya dapat diganti dengan
`GENVORA_E2E_ARTIFACTS`.

Tidak ada retry otomatis: satu run gagal adalah gagal. Perbaiki akar
masalahnya, lalu jalankan ulang seluruh suite.
