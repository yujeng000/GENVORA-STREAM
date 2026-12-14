# Mesin terjemahan lokal (v0.4; rantai v0.6)

Terjemahan berjalan di mesin Anda sendiri; tidak ada layanan berbayar dan tidak ada teks yang dikirim ke internet.
Pilih satu lewat `GENVORA_TRANSLATION_PROVIDER` (di `.env`). Tanpa nilai itu, terjemahan mati.
Whisper tetap mesin transkripsi (suara ke teks); mesin di bawah ini hanya menerjemahkan teks transkrip.

| Provider | Model | Runtime | Port bawaan | Menjalankan |
|---|---|---|---|---|
| `hymt3` | Hy-MT3-1.8B (Tencent, Apache-2.0, 102 bahasa) | llama.cpp (`llama-server`, GGUF) | 8081 | `./scripts/translator.sh hymt3` |
| `nllb` | NLLB-200 distilled 600M (Meta, **CC-BY-NC 4.0, non-komersial**) | Transformers/PyTorch (CPU) | 8082 | `./scripts/translator.sh nllb` |
| `ollama` | model apa pun yang Anda unduh di Ollama | Ollama | 11434 | `ollama serve` (dijalankan sendiri) |
| `libretranslate` | server kompatibel LibreTranslate | - | 5000 | (opsional, tetap didukung) |
| `mock` | TIRUAN, bukan terjemahan | - | - | khusus pengujian |

Bahasa yang didukung adapter: id, en, ms, ja, ko, zh, es, fr, de, ar, pt, ru, hi, th, vi, tr, it, nl, pl, uk (tabel di `core/src/translation/lang.rs`).
Bahasa lain ditolak dengan pesan jelas.

## Hy-MT3-1.8B (llama.cpp)

1. Bangun llama.cpp (folder di luar repo): `git clone https://github.com/ggml-org/llama.cpp && cd llama.cpp && cmake -B build && cmake --build build --config Release --target llama-server -j`
2. Unduh model GGUF (sekitar 1 GB untuk Q4_K_M) dari `huggingface.co/tencent/Hy-MT3-1.8B-GGUF`.
3. Isi `.env`: `GENVORA_TRANSLATION_PROVIDER=hymt3`, `GENVORA_HYMT3_MODEL=/path/Hy-MT3-1.8B-Q4_K_M.gguf`, `GENVORA_LLAMA_SERVER_BIN=/path/llama.cpp/build/bin/llama-server`, `GENVORA_TRANSLATION_TIMEOUT_SECS=120`.
4. Jalankan `./scripts/translator.sh hymt3`, lalu `./scripts/dev.sh`.

Adapter memakai format perintah resmi Hy-MT3 (satu permintaan per segmen, tanpa system prompt) dan parameter sampling yang direkomendasikan Tencent untuk model 1.8B.

## NLLB-200 distilled 600M

`./scripts/translator.sh nllb` membuat virtualenv dan memasang `torch`, `transformers`, `sentencepiece` (sekali saja), lalu mengunduh model dari Hugging Face (sekitar 2,5 GB) saat pertama dijalankan.
Tanpa GPU NVIDIA, hemat ruang dengan torch versi CPU (lihat komentar di `scripts/translator.sh`).
NLLB tidak mendeteksi bahasa sumber, jadi bahasa sumber diambil dari transkrip.
Isi `.env`: `GENVORA_TRANSLATION_PROVIDER=nllb`. Pengujian alur tanpa model: `FAKE=1 ./scripts/translator.sh nllb`.

## Ollama

Ollama hanya runtime. Unduh model terjemahan yang Anda pilih, misalnya
`ollama pull hf.co/tencent/Hy-MT3-1.8B-GGUF:Q4_K_M`, lalu di `.env`:
`GENVORA_TRANSLATION_PROVIDER=ollama` dan `GENVORA_TRANSLATION_MODEL=hf.co/tencent/Hy-MT3-1.8B-GGUF:Q4_K_M` (sesuai `ollama list`).
Parameter sampling mengikuti Modelfile model itu. Status di UI memeriksa apakah model sudah diunduh.

## Keamanan dan batasan

- Hanya `http://` ke loopback. Host lain ditolak kecuali `GENVORA_TRANSLATION_ALLOW_REMOTE=1` (teks lalu lewat jaringan tanpa enkripsi).
- Dibatasi di backend: panjang teks, batas waktu, hasil kosong atau tidak wajar ditolak, segmen yang gagal tidak menghentikan yang lain.
- **Belum diuji dengan model asli.** Adapter diuji terhadap server tiruan yang mengikuti dokumentasi API masing-masing. Coba satu video pendek lebih dulu.
- Terjemahan tidak otomatis setelah transkripsi dan dijalankan per video dari panel Terjemahan.

## Rantai dan fallback (v0.6)

Sebagai ganti provider tunggal: `GENVORA_TRANSLATION_PROVIDERS=hymt3,nllb` (utama lebih dulu),
dengan env per provider seperti `GENVORA_TRANSLATION_HYMT3_URL`, `GENVORA_TRANSLATION_NLLB_URL`,
`*_MODEL`, `*_API_KEY`, `*_TIMEOUT_SECS`, `*_ALLOW_REMOTE` (lihat `.env.example`). Tunggal dan
rantai tidak boleh bersamaan; mock hanya boleh tunggal. Tiap mesin tetap harus Anda jalankan
sendiri. Retry hanya bila tidak tersedia, selain itu fallback; batch dibentuk ulang per provider
dan provenans per segmen dicatat. Health di-cache ~5 detik, biaya/kuota tidak tersedia, dan
rantai belum diuji dengan model asli (fake/stub saja).
