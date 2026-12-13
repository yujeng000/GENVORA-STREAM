# whisper: mesin transkripsi lokal (v0.3)

Worker Python kecil berbasis stdlib (tanpa framework web) yang membungkus **whisper.cpp** (bawaan) atau **faster-whisper** (cadangan).
Backend Rust memanggilnya lewat HTTP di loopback; keputusan desainnya ada di `docs/DECISIONS.md` (#2, #19).

## Menjalankan

```bash
./scripts/engine.sh            # asli: whisper.cpp (butuh GENVORA_WHISPERCPP_MODEL; lihat bagian whisper.cpp di bawah)
GENVORA_WHISPER_BACKEND=faster-whisper ./scripts/engine.sh   # cadangan: memasang faster-whisper di .venv, model diunduh saat pertama dipakai
FAKE=1 ./scripts/engine.sh     # palsu: segmen uji tiap 3 detik, untuk mencoba alur tanpa model
```

- Berlaku untuk backend cadangan faster-whisper: Python 3.9+. Model `small` (~460 MB) diunduh dari HuggingFace pada pemakaian pertama dan disimpan di `models/whisper/`.
  Tanpa internet, taruh model hasil konversi CTranslate2 di folder lokal dan set `GENVORA_WHISPER_MODEL=/path/ke/model`.
- `--device auto` memakai GPU CUDA bila ada, selain itu CPU. Di CPU, `tiny`/`base` cepat, `small` kira-kira beberapa kali lebih lambat dari waktu nyata pada laptop biasa, `medium`+ tidak praktis tanpa GPU.
- **`--audio-root` harus sama dengan `<GENVORA_STORAGE_DIR>/audio`** milik backend. Backend memeriksanya lewat `/health` dan menolak transkripsi bila berbeda.

## Protokol (HTTP/1.0, hanya `127.0.0.1`)

| Permintaan | Respons |
|---|---|
| `GET /health` | `{"status":"ok","engine":"faster-whisper","model":"small","loaded":true,"audio_root":"/abs/path"}` |
| `POST /transcribe` `{"audio_path":"/abs/audio.wav","language":null\|"en"}` | NDJSON: `{"type":"progress","value":0.42}` berulang, lalu `{"type":"result","data":{language,language_probability,duration,engine,model,segments:[{start,end,text}]}}` atau `{"type":"error","message":...}` |

- **Membatalkan = menutup koneksi.** Mesin berhenti pada segmen berikutnya.
- `audio_path` ditolak bila (setelah resolve symlink) berada di luar `--audio-root`.
- Hanya satu transkripsi pada satu waktu; server menolak bind selain loopback.

## Test

```bash
python3 -m unittest discover -s engines/whisper/tests
```

- `test_server.py`: protokol, keamanan path, pembatalan, dengan `FakeTranscriber`.
- `test_adapter.py`: adapter terhadap modul `faster_whisper` **palsu** (memastikan argumen dan pemetaan hasil benar).
- **Belum ada test otomatis dengan model Whisper sungguhan** (butuh unduhan model). Cobalah sekali secara manual: `./scripts/engine.sh`, unggah video berbicara, klik "Buat transkrip".

## Backend whisper.cpp (bawaan)

Bangun sendiri (folder di luar repo):

    git clone https://github.com/ggml-org/whisper.cpp
    cd whisper.cpp
    cmake -B build -DCMAKE_BUILD_TYPE=Release   # GPU AMD: tambahkan -DGGML_VULKAN=1 (butuh paket Vulkan)
    cmake --build build -j
    sh ./models/download-ggml-model.sh small     # mengunduh model

Lalu dari folder proyek:

    GENVORA_WHISPERCPP_BIN=/path/whisper.cpp/build/bin/whisper-cli \
    GENVORA_WHISPERCPP_MODEL=/path/whisper.cpp/models/ggml-small.bin \
    ./scripts/engine.sh

Opsional: GENVORA_WHISPERCPP_VAD_MODEL, GENVORA_WHISPERCPP_THREADS.
