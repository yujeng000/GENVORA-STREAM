# Dubbing Engine (v0.5)

Kode: `core/src/dubbing.rs`, job kind `dub` melalui Job Manager/SSE yang ada (tanpa migrasi DB).
Masukan hanya terjemahan v0.4 yang masih segar; ID dan timestamp segmen asli dipertahankan.

Berkas di `storage/audio/<id>/`: manifest `dubbing.<lang>.json`, audio segmen
`dubbing.<lang>/seg-<id>.<ext>`, trek akhir `dubbing.<lang>.m4a`, plus ringkasan
`MediaRecord.dubbings`. Sidik jari mencakup isi terjemahan + provider + suara, jadi hasil basi
tidak disajikan. File asli dan `playback.mp4` tidak pernah ditimpa.

Status segmen: `pending`, `ok`, `failed`, `unsyncable` (audio ada tetapi tidak muat; hening di
trek + fallback subtitle), `skipped` (tanpa terjemahan valid). Hasil parsial selalu disimpan;
retry hanya segmen gagal/belum; trek dibangun dari segmen yang berhasil walau job kemudian
`failed` karena ada segmen gagal. `unsyncable`/`skipped` bukan kegagalan job. Pembatalan dan
dedupe mengikuti Job Manager; bahasa/suara aktif yang berbeda ditolak 409. Status job proyek
`succeeded` adalah "completed".

API: `POST /api/media/:id/dub`, `GET|DELETE /api/media/:id/dubbing?lang=`,
`GET /api/media/:id/dubbing/audio?lang=` (Range, di bawah auth `/api`), `GET /api/tts`.
Pemutar menyinkronkan trek terpisah dengan elemen `<audio>` (video di-mute saat Dubbed, koreksi
drift); tidak ada mux/ekspor video di v0.5. Suara nyata belum ada: lihat `engines/tts/README.md`.
