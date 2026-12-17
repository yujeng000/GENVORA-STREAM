# Cadangan dan Pemulihan

Seluruh keadaan aplikasi ada di satu folder `storage/` (`GENVORA_STORAGE_DIR`): media dan
`meta.json`, salinan playback, transkrip/terjemahan, `settings.json`, unggahan tus
yang belum selesai, dan database SQLite `genvora.db` (job, sesi, riwayat percobaan provider).
Model AI dan `.env` **tidak** ada di sana.

## Cadangan

1. **Hentikan backend dan worker dulu** (dan tunggu job berhenti). Menyalin SQLite yang
   sedang ditulis dapat menghasilkan cadangan yang tidak konsisten; cara yang didukung di
   sini adalah cadangan dingin, bukan salinan hidup.
2. Salin **seluruh** `storage/` apa adanya, termasuk `genvora.db`, `genvora.db-wal`, dan
   `genvora.db-shm` bila ada. Jangan hanya mengambil `genvora.db`: transaksi terbaru dapat
   masih berada di WAL.

   ```bash
   cp -a storage ../GenVora-Stream-storage-backup-$(date +%F)
   ```

3. Cadangkan `.env` (atau berkas environment systemd) **terpisah dan terenkripsi/terbatas
   izinnya**: isinya kata sandi dan mungkin kunci API. Jangan menaruhnya di arsip yang sama
   dengan cadangan yang dibagikan, dan jangan commit.
4. Model (whisper.cpp, GGUF, Ollama) dicadangkan atau diunduh ulang menurut
   sumbernya masing-masing; aplikasi tidak mengelolanya.

Perlakukan cadangan `storage/` sebagai data pribadi: isinya video, transkrip, hash sesi,
dan URL impor utuh di `jobs.params` (termasuk query), walaupun `source_url` metadata media
sudah tanpa query sejak v0.7.

## Pemulihan

1. Hentikan backend dan worker.
2. Pindahkan `storage/` yang sekarang ke samping (jangan langsung dihapus), lalu salin
   cadangan ke tempatnya dengan pemilik/izin yang sama seperti pengguna yang menjalankan
   backend.
3. Pulihkan `.env`/environment yang cocok, terutama `GENVORA_STORAGE_DIR` dan kata sandi.
   Kata sandi yang berbeda dari saat cadangan dibuat berarti sesi tersimpan tidak berlaku —
   login ulang, datanya tetap utuh.
4. Jalankan backend dan periksa `/api/health`, pustaka, dan satu video beserta transkripnya
   sebelum menghapus salinan lama.

Job yang berstatus `running` saat cadangan dibuat dilanjutkan dari awal saat start, sesuai
perilaku Job Manager; job impor yang folder sementaranya hilang dapat gagal dan perlu diulang.

Data dubbing lama dari sebelum v0.12.0 (manifest/trek/segmen `dubbing.<lang>.*` di
`storage/audio/<media-id>/`, job `dub`, riwayat provider `tts`, field JSON
`dubbings`/`dubbing_enabled`) tidak dihapus diam-diam saat upgrade dan ikut tercadangkan
bersama `storage/`; data itu inert dan tidak ditampilkan. `audio.wav` di folder yang sama
adalah ekstraksi transkripsi, bukan dubbing — jangan ikut dibersihkan. Pembersihan manual
data dubbing lama, bila diinginkan, dilakukan terpisah sesudah cadangan dan bukan bagian
upgrade.

## Versi dan downgrade

- **v0.12.0 tidak punya migrasi database** (skema tetap versi 3, migrasi `0001`–`0003`
  tidak diedit) dan modul GenVora-Cloud tetap v1.0.0 protokol 1, jadi tidak perlu dipasang
  ulang. Kembali ke v0.10.0 membuka `storage/` yang sama: field JSON lama dipertahankan
  inert (Pilihan A, `docs/DECISIONS.md` #60) sehingga ringkasan dubbing dan preferensi
  saklar lama tidak lenyap saat metadata ditulis ulang. Cadangan `storage/` sebelum
  memasang tetap dianjurkan.
- **v0.7 tidak punya migrasi database.** Menurunkan kode dari v0.7 kembali ke v0.6
  kompatibel dengan data yang sama, kecuali sesi: cookie v0.7 tidak dikenal v0.6 (dan
  sebaliknya), jadi login ulang. Cadangan sebelum memasang v0.7 tetap dianjurkan.
- **Downgrade ke v0.5 tidak didukung**: database migrasi `0003_provider_attempts` dan berkas
  hasil skema 2 tidak dijanjikan terbaca v0.5. Jalan kembali dari v0.6/v0.7 ke v0.5 hanya
  lewat cadangan `storage/` yang dibuat sebelum v0.6 dipasang, dan data sesudahnya hilang.
- Uji pemulihan sesekali di folder terpisah; cadangan yang belum pernah dipulihkan belum
  terbukti.
