# Keputusan Arsitektur (ADR ringkas)

Status: **revisi 1, diperbarui saat v0.4**. Boleh diubah, tetapi ubah di sini dan di README sekaligus.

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
| 25 | v0.4: provider terjemahan = trait Rust `TranslationProvider` + `TranslationEngine` pembungkus (timeout, batas, validasi hasil per segmen). Provider: `mock` (tiruan) dan `libretranslate` (http, loopback default) | Engine tidak terikat satu provider; tidak ada layanan berbayar yang dipakai tanpa persetujuan; tanpa dependensi HTTP/TLS baru | Provider cloud/HTTPS setelah keputusan biaya + privasi |
| 26 | Terjemahan disimpan di `storage/subtitles/<id>/translation.<lang>.json` + ringkasan `translations` di `meta.json`; **tanpa migrasi DB baru** (job memakai tabel `jobs` yang ada, kind `translate`) | Konsisten dengan DECISIONS #5 dan #22 | Pindah ke SQLite bila perlu pencarian lintas video |
| 27 | Terjemahan hanya berlaku bila `transcript_fingerprint` (SHA-256 isi transkrip) + bahasa sumber/tujuan + provider sama; selain itu dianggap basi (404, tidak dipakai di subtitle) | Cache tidak boleh memakai hasil dari bahasa/versi transkrip lain | - |
| 28 | Override per video = `meta.json -> overrides` (translation_enabled, source_language, target_language, subtitle_mode; null = ikuti global). Dubbing sengaja tidak ada. Nilai efektif dihitung backend (`with_overrides().effective()`), dicerminkan di TS | Mewarisi DECISIONS #8; global tidak pernah diubah oleh override | Dubbing per video di v0.5 |
| 29 | Validasi bahasa: target global tetap diperbaiki diam-diam ke `id` (perilaku v0.3 dipertahankan); `source_language` global dan semua override ditolak 400 bila tidak valid | Tidak merusak kontrak lama, field baru ketat | - |
| 30 | Job terjemahan dilanjutkan, bukan diulang: segmen `ok` tidak dikirim ulang; kegagalan per segmen dicatat; job `failed` bila ada segmen gagal tetapi hasil valid tersimpan; berhenti setelah 3 kegagalan provider berturut-turut | Hemat biaya/kuota provider; retry murah | - |
| 31 | Subtitle ganda: `GET /api/media/:id/subtitle.{vtt,srt}?mode=original|translated|both&lang=`; `translated` hanya berisi segmen yang punya hasil; `both` menampilkan teks asli saja untuk segmen tanpa hasil; terjemahan di VTT dibungkus `<c.tr>`. Route v0.3 `transcript.{vtt,srt}` tidak diubah | Timestamp selalu dari transkrip asli | - |
| 32 | Terjemahan tidak otomatis setelah transkripsi (tidak ada `AUTO_TRANSLATE`) | Mengirim transkrip ke provider harus keputusan pengguna | Tambahkan opt-in bila diminta |

