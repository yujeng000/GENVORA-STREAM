# TTS Engine (v0.5)

Kode ada di Rust: `core/src/tts/{mod,mock,local}.rs` (bukan worker Python di folder ini).
`TtsEngine` membungkus trait `TtsProvider` dan menjaga batas panjang teks, timeout,
bahasa/suara yang didukung, serta ukuran dan jenis audio hasil (wav/mp3/ogg/m4a, maks. 32 MiB
per segmen). Provider baru cukup mengimplementasikan trait itu.

**Tidak ada engine atau suara TTS nyata yang dibundel, diunduh, atau teruji di v0.5.**

- `mock` (`GENVORA_TTS_PROVIDER=mock`): WAV nada sinus deterministik, durasi mengikuti panjang
  teks, suara tunggal `mock-tone`. Ditandai `kind: "mock"` di API/UI. **Bukan suara**; hanya
  membuktikan pipeline.
- `local`: adapter HTTP ke worker TTS milik operator. Diuji terhadap stub saja, bukan engine
  sungguhan. Protokol dan konfigurasi: `providers/tts/README.md`.

Tanpa `GENVORA_TTS_PROVIDER`, dubbing tidak dikonfigurasi: tidak ada teks dikirim dan tidak ada
layanan berbayar dipakai. API key hanya di backend, tidak pernah ke log/respons/frontend.
Status: `GET /api/tts`. Provider Manager/fallback antarprovider bukan bagian v0.5.
