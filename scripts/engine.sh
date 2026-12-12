#!/usr/bin/env bash
# Menjalankan mesin transkripsi lokal (worker Python, http://127.0.0.1:8765).
#   ./scripts/engine.sh            mesin asli (faster-whisper; install otomatis di engines/whisper/.venv)
#   FAKE=1 ./scripts/engine.sh     mesin palsu untuk mencoba alur tanpa model
# Variabel: GENVORA_STORAGE_DIR (harus sama dengan backend), GENVORA_ENGINE_PORT, GENVORA_WHISPER_MODEL
#           (tiny/base/small/medium/large-v3, bawaan small), GENVORA_WHISPER_DEVICE (auto/cpu/cuda), GENVORA_WHISPER_COMPUTE.
set -euo pipefail
cd "$(dirname "$0")/.."
STORAGE="${GENVORA_STORAGE_DIR:-./storage}"
PORT="${GENVORA_ENGINE_PORT:-8765}"
command -v python3 >/dev/null || { echo "python3 (3.9+) belum terpasang"; exit 1; }
if [ "${FAKE:-0}" = "1" ]; then
  exec python3 engines/whisper/server.py --fake --port "$PORT" --audio-root "$STORAGE/audio"
fi
if [ "${GENVORA_WHISPER_BACKEND:-faster-whisper}" = "whisper.cpp" ]; then
  # Biner dan model disiapkan sendiri (lihat engines/whisper/README.md); tidak ada unduhan otomatis.
  exec python3 engines/whisper/server.py --backend whisper.cpp --port "$PORT" --audio-root "$STORAGE/audio" \
    --whispercpp-bin "${GENVORA_WHISPERCPP_BIN:-whisper-cli}" \
    --model "${GENVORA_WHISPERCPP_MODEL:?isi dengan path file model ggml}" \
    ${GENVORA_WHISPERCPP_VAD_MODEL:+--vad-model "$GENVORA_WHISPERCPP_VAD_MODEL"} \
    ${GENVORA_WHISPERCPP_THREADS:+--threads "$GENVORA_WHISPERCPP_THREADS"}
fi
VENV=engines/whisper/.venv
if [ ! -d "$VENV" ]; then
  echo "Membuat virtualenv dan memasang faster-whisper (sekali saja)..."
  python3 -m venv "$VENV"
  "$VENV/bin/pip" install --upgrade pip >/dev/null
  "$VENV/bin/pip" install -r engines/whisper/requirements.txt
fi
mkdir -p models/whisper
exec "$VENV/bin/python" engines/whisper/server.py --port "$PORT" --audio-root "$STORAGE/audio" \
  --model "${GENVORA_WHISPER_MODEL:-small}" --model-dir models/whisper \
  --device "${GENVORA_WHISPER_DEVICE:-auto}" --compute-type "${GENVORA_WHISPER_COMPUTE:-auto}"
