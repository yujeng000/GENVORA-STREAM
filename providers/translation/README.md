# Provider terjemahan (v0.4)

Kode provider ada di `core/src/translation/` (modular monolith, lihat DECISIONS #1). Folder ini hanya dokumentasi.

## Memilih provider

Tanpa konfigurasi, terjemahan **tidak aktif** dan tidak ada data yang dikirim ke mana pun.

| `GENVORA_TRANSLATION_PROVIDER` | Keterangan |
|---|---|
| (kosong) / `off` | Terjemahan tidak dikonfigurasi. UI menampilkan alasannya; tombol terjemah nonaktif. |
| `mock` | **Tiruan** untuk pengembangan/test. Hasil `[<bahasa>] <teks asli>`; BUKAN terjemahan nyata. UI menandainya. |
| `libretranslate` | Server kompatibel LibreTranslate (`POST /translate`, `GET /languages`). Wajib `GENVORA_TRANSLATION_URL`. |

Variabel lain: `GENVORA_TRANSLATION_API_KEY` (opsional, hanya di server, tidak pernah dicatat/ditampilkan),
`GENVORA_TRANSLATION_TIMEOUT_SECS` (default 30, 1-300), `GENVORA_TRANSLATION_ALLOW_REMOTE=1`.

### LibreTranslate (gratis bila dijalankan sendiri)

```bash
pip install libretranslate && libretranslate --host 127.0.0.1 --port 5000   # atau Docker
GENVORA_TRANSLATION_PROVIDER=libretranslate GENVORA_TRANSLATION_URL=http://127.0.0.1:5000 ./scripts/dev.sh
```

**Status pengujian jujur:** adapter diuji otomatis terhadap server tiruan lokal (format permintaan/respons, error, penyembunyian API key).
**Belum diuji terhadap server LibreTranslate sungguhan** dan kualitas terjemahan nyata belum dievaluasi.

Batasan yang disengaja:
- Hanya `http://` (tanpa TLS). Host non-loopback ditolak kecuali `GENVORA_TRANSLATION_ALLOW_REMOTE=1`, karena teks transkrip lalu dikirim lewat jaringan tanpa enkripsi.
- Layanan cloud berbayar/HTTPS (DeepL, Google, dsb.) **belum ada**. Menambahkannya butuh keputusan biaya, privasi, dan dependensi TLS dari Anda.

## Menambah provider baru

Implementasikan trait `TranslationProvider` (`core/src/translation/mod.rs`):

- `info()` -> `ProviderInfo` (id, nama, jenis `mock|local|remote`, dukungan deteksi otomatis, batas batch, daftar bahasa).
- `translate(TranslateRequest { texts, source, target })` -> hasil sepanjang `texts`, berurutan sama.
- `health()` (opsional).

Engine yang membungkusnya sudah menangani: timeout, batas jumlah/panjang input, jumlah hasil tidak sama, hasil kosong/terlalu panjang (per segmen),
isolasi segmen bermasalah, dan penghentian setelah 3 kegagalan provider berturut-turut. Daftarkan di `build_provider`.
Untuk test, suntikkan provider lewat `build_app_with(config, Some(provider))` (lihat `core/tests/translate.rs`).
