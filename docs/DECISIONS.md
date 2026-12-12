# Keputusan Arsitektur (ADR ringkas)

Status: **revisi 1, diperbarui saat v0.3**. Boleh diubah, tetapi ubah di sini dan di README sekaligus.

| # | Keputusan | Alasan | Ditinjau ulang |
|---|---|---|---|
| 1 | Backend = satu crate Rust, modul di dalam `core/src/` | Selaras dengan "modular monolith"; menghindari 8 crate kosong | Bila tim/ukuran kode menuntut workspace multi-crate |
| 2 | Rust ↔ Python lewat **worker HTTP lokal** (127.0.0.1) yang dipanggil Job Manager (diterapkan v0.3) | Model Whisper/TTS mahal dimuat; proses panjang hidup menghemat detik per job. Crash terisolasi | Ukur waktu muat model nyata; alternatif subprocess CLI per job |
| 3 | `shared/contracts/openapi.yaml` sebagai sumber kebenaran; codegen TS dan Pydantic | Tiga bahasa butuh satu skema | v0.2 |
| 4 | ASR = faster-whisper (Python), dipasang v0.3. whisper.cpp tetap kandidat | Konsisten dengan engine Python; GPU/CPU didukung | Benchmark dengan model nyata di perangkat target |
| 5 | SQLite (rusqlite, bundled) **hanya untuk job dan sesi** di v0.2; metadata media tetap sidecar `meta.json` | File media dan metadatanya hidup bersama (hapus satu folder = bersih); DB menyimpan state yang memang relasional/antre. Migrasi berversi di `database/migrations/` (PRAGMA user_version) | Pindahkan metadata ke SQLite bila perlu pencarian/riwayat lanjutan |
| 6 | Job Manager dimajukan ke v0.2 (selesai) | Whisper lambat dan harus background job sejak v0.3. Antrean persisten, job `running` yang terputus dilanjutkan dari awal saat start, dedupe per media | - |
| 7 | Autentikasi kata sandi tunggal + sesi cookie (selesai v0.2). Bind non-loopback wajib `GENVORA_PASSWORD` | Cookie HttpOnly/SameSite=Strict agar `<video>` dan `EventSource` ikut terautentikasi tanpa header kustom; token acak disimpan sebagai hash SHA-256 | Multi-user (akun, peran) bila ada kebutuhan nyata |
| 8 | Preferensi saklar disimpan apa adanya; nilai efektif dihitung (`effective()`) | Mematikan terjemahan tidak menghapus pilihan dubbing; satu aturan di Rust dan dicerminkan di TS dengan test | Override per video (v0.4) |
| 9 | v0.1 tidak transcode; file ditandai `browser_playable` | Jujur soal kompatibilitas browser tanpa menambah pipeline FFmpeg dulu | v0.2 remux/transcode |
| 10 | Upload resumable = protokol tus | Standar terbuka, klien tersedia | v0.2 |
| 11 | E2E = Playwright | Standar untuk uji browser | `tests/end-to-end/smoke.py` sudah memakainya (Python) |
| 12 | `.env.example` di root | Konvensi umum; bukan `env/` | - |
| 13 | Nama `api` (bukan `api-gateway`) | Bukan microservice | - |
| 14 | Status job real-time memakai **SSE**, bukan WebSocket (mengubah rencana awal) | Aliran satu arah server->klien sudah cukup; reconnect otomatis, lewat HTTP biasa dan cookie yang sama, tanpa dependensi tambahan | WebSocket bila kelak butuh pesan dua arah |
| 15 | tus diimplementasikan sendiri (creation + termination), klien tus ditulis sendiri | Protokolnya kecil; menghindari dependensi dan memberi kontrol progres per-byte (XHR) dan auto-resume | Checksum/concatenation bila dibutuhkan |
| 16 | Konversi: remux (`-c copy`) bila H.264 8-bit + AAC/MP3, selain itu encode H.264/AAC; hasil `playback.mp4` berdampingan dengan asli | File asli tidak pernah diubah; hasil diverifikasi ulang dengan ffprobe sebelum dipakai | Opsi hapus asli, preset kualitas |
| 17 | yt-dlp opt-in (`GENVORA_YTDLP_ENABLED`), hanya memilih URL yang bisa diputar langsung browser; tanpa unduhan | Meminimalkan risiko hukum dan SSRF; yt-dlp mengikuti redirect sendiri sehingga validasi hanya mencakup URL awal | Pin IP/validasi redirect bila fetch sisi-server dibutuhkan |
| 18 | Tipe TS di-generate dari OpenAPI (`npm run gen:api`); test Rust memastikan setiap rute terdokumentasi | Kontrak tidak boleh menyimpang dari implementasi | Pydantic codegen di v0.3 |
| 19 | Protokol mesin = HTTP/1.0 + **NDJSON** (progres lalu hasil); membatalkan = menutup koneksi; klien Rust ditulis sendiri di atas TCP | Tanpa dependensi HTTP/framework di kedua sisi; streaming progres alami; pembatalan tidak butuh endpoint tambahan. Python hanya stdlib | Bila protokol perlu dua arah atau banyak endpoint, pindah ke FastAPI/gRPC |
| 20 | Mesin hanya loopback (ditolak saat konfigurasi di Rust dan saat bind di Python); `audio_path` terkurung di `--audio-root`; backend memverifikasi `audio_root` lewat `/health` | Mesin AI tidak boleh terbuka di jaringan atau membaca file sembarang | Bila mesin dipindah ke host lain, perlu transfer audio dan autentikasi |
| 21 | Audio sementara diekstrak ke `storage/audio/<id>/` lalu **dihapus** setelah job; bukan cache | 1 jam audio 16 kHz mono = ~115 MB; mengekstrak ulang murah | Cache bila terjemahan/dubbing sering memakainya |
| 22 | Transkrip disimpan sebagai JSON di `storage/subtitles/<id>/`; ringkasannya ada di `MediaRecord.transcript`; SRT/VTT dibuat saat diminta | Satu sumber kebenaran, tanpa berkas turunan yang bisa tidak sinkron | Simpan hasil edit pengguna terpisah dari keluaran mesin |
| 23 | Transkripsi bukan bagian dari saklar terjemahan/dubbing: dijalankan saat diminta (atau otomatis hanya bila `GENVORA_AUTO_TRANSCRIBE=1` **dan** subtitle tidak "off") | Mahal di CPU; pengguna yang memutuskan. Saklar tetap menentukan apa yang ditampilkan | - |
| 24 | Parameter job disimpan di kolom `params` (JSON) lewat migrasi 0002 | Retry harus memakai bahasa yang sama; migrasi berversi terbukti dipakai | - |
| 25 | Impor dari tautan = job `import_url` (tanpa media_id saat dibuat; terisi setelah selesai). Dedupe job tanpa media memakai parameternya | Media baru lahir dari job ini; dua tautan berbeda tidak boleh saling menggantikan, tautan sama tidak boleh dobel | - |
| 26 | Impor memakai metadata dulu (`-J`) lalu unduh; filter durasi dan `!is_live` juga dipasang di yt-dlp (`--match-filter`), `--max-filesize`, dan tinggi maksimum | Menolak lebih awal dengan pesan jelas; batas ganda karena durasi/ukuran bisa tidak diketahui | Cookie/login tidak didukung: menyangkut kredensial akun dan ketentuan layanan |
| 27 | Konfirmasi hak mengunduh wajib di API (`confirm_rights`), bukan hanya di UI | Pernyataan eksplisit tercatat per permintaan; tidak bisa dilewati lewat curl tanpa sengaja | Tidak menggantikan tanggung jawab hukum pengguna |
| 28 | Hasil unduhan masuk lewat `finalize_upload` yang sama dengan upload | Satu jalur validasi (FFprobe), penamaan aman, dan penjadwalan konversi/transkripsi otomatis | - |
