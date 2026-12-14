# Provider TTS (v0.5; rantai v0.6)

Provider `mock`, `local`, dan `local2` (worker kedua) di `core/src/tts/`. Tanpa konfigurasi, dubbing mati.

## mock — tiruan

```bash
GENVORA_TTS_PROVIDER=mock ./scripts/dev.sh
```

Nada sinus deterministik, **bukan suara**, suara `mock-tone`. Untuk mencoba alur saja.

## local — worker HTTP operator

```bash
GENVORA_TTS_PROVIDER=local GENVORA_TTS_URL=http://127.0.0.1:8770 ./scripts/dev.sh
```

Protokol yang didefinisikan proyek (worker tidak disediakan repo ini):

- `GET /health` -> 200 bila siap.
- `POST /synthesize` JSON `{"text":"...","language":"id","voice":"nama"|null}` ->
  200 byte audio mentah dengan `Content-Type` `audio/wav`, `audio/mpeg`, `audio/ogg`, atau
  `audio/mp4`. Kesalahan: status non-200, opsional JSON `{"error":"..."}`.

Adapter ini **diuji terhadap stub HTTP saja, bukan engine TTS nyata**. Engine, model, suara,
kualitas, dan lisensinya pilihan serta tanggung jawab operator; tidak ada model besar atau
layanan cloud berbayar yang dipakai proyek.

Konfigurasi: `GENVORA_TTS_URL` (wajib untuk local), `GENVORA_TTS_API_KEY` (opsional, dikirim
sebagai Bearer hanya ke worker itu, dibersihkan dari pesan error, tidak pernah ke frontend/log),
`GENVORA_TTS_VOICE`, `GENVORA_TTS_TIMEOUT_SECS` (default 60, dijepit 1-600),
`GENVORA_TTS_ALLOW_REMOTE=1`. Hanya `http://`; loopback default, host lain hanya opt-in karena
teks terjemahan dikirim tanpa enkripsi. Daftar bahasa/suara local tidak dikarang backend
(kosong = worker yang menolak bila tidak mendukung). Fallback v0.6 ada di bawah.

## Rantai dan fallback (v0.6)

`GENVORA_TTS_PROVIDERS=local,local2` dengan `GENVORA_TTS_LOCAL_URL` dan
`GENVORA_TTS_LOCAL2_URL` (plus `*_API_KEY`/`*_TIMEOUT_SECS`/`*_ALLOW_REMOTE` per provider;
`GENVORA_TTS_VOICE` tetap global). Mock hanya boleh tunggal. Fallback nyata butuh **dua worker
yang benar-benar berjalan**; bila engine/suaranya berbeda, suara antar-segmen bisa berganti.
Audio yang gagal ffprobe ikut fallback; segmen `unsyncable` tetap hening + subtitle. Belum ada
engine/suara nyata yang dibundel atau teruji; biaya/kuota tidak tersedia.
