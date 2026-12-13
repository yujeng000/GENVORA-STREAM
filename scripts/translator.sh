#!/usr/bin/env bash
# Menjalankan mesin terjemahan lokal. Pilih salah satu (atau isi GENVORA_TRANSLATION_PROVIDER di .env):
#   ./scripts/translator.sh hymt3    Hy-MT3-1.8B lewat llama-server (llama.cpp), http://127.0.0.1:8081
#   ./scripts/translator.sh nllb     NLLB-200 distilled 600M (Transformers/PyTorch), http://127.0.0.1:8082
#   (ollama: jalankan sendiri `ollama serve`; model diunduh dengan `ollama pull ...`)
# hymt3: GENVORA_HYMT3_MODEL (WAJIB, path .gguf), GENVORA_LLAMA_SERVER_BIN (bawaan llama-server), GENVORA_HYMT3_PORT, GENVORA_HYMT3_CTX, GENVORA_HYMT3_THREADS
# nllb : GENVORA_NLLB_MODEL (bawaan facebook/nllb-200-distilled-600M), GENVORA_NLLB_PORT; FAKE=1 untuk uji alur tanpa model.
# Tidak ada unduhan model otomatis untuk hymt3. nllb mengunduh model (~2,5 GB) dari Hugging Face saat pertama dijalankan.
set -euo pipefail
cd "$(dirname "$0")/.."
. "$(dirname "$0")/lib-env.sh"; load_env
MODE="${1:-${GENVORA_TRANSLATION_PROVIDER:-}}"
case "$MODE" in
  hymt3)
    BIN="${GENVORA_LLAMA_SERVER_BIN:-llama-server}"
    command -v "$BIN" >/dev/null || { echo "llama-server tidak ditemukan. Bangun llama.cpp (cmake --build build --target llama-server) lalu isi GENVORA_LLAMA_SERVER_BIN di .env"; exit 1; }
    [ -n "${GENVORA_HYMT3_MODEL:-}" ] && [ -f "$GENVORA_HYMT3_MODEL" ] || { echo "Isi GENVORA_HYMT3_MODEL dengan path file .gguf (Hy-MT3-1.8B-GGUF, mis. Q4_K_M dari huggingface.co/tencent/Hy-MT3-1.8B-GGUF)"; exit 1; }
    exec "$BIN" -m "$GENVORA_HYMT3_MODEL" --host 127.0.0.1 --port "${GENVORA_HYMT3_PORT:-8081}" --jinja -c "${GENVORA_HYMT3_CTX:-4096}" -a hy-mt3 ${GENVORA_HYMT3_THREADS:+-t "$GENVORA_HYMT3_THREADS"}
    ;;
  nllb)
    PORT="${GENVORA_NLLB_PORT:-8082}"
    if [ "${FAKE:-0}" = "1" ]; then exec python3 providers/translation/nllb/server.py --fake --port "$PORT"; fi
    V=providers/translation/nllb/.venv
    if [ ! -d "$V" ]; then
      echo "Membuat virtualenv dan memasang torch, transformers, sentencepiece (sekali saja; torch cukup besar)..."
      python3 -m venv "$V"
      "$V/bin/pip" install --upgrade pip >/dev/null
      # Hemat ruang di laptop tanpa GPU NVIDIA: pip install torch --index-url https://download.pytorch.org/whl/cpu
      "$V/bin/pip" install torch transformers sentencepiece
    fi
    exec "$V/bin/python" providers/translation/nllb/server.py --port "$PORT" --model "${GENVORA_NLLB_MODEL:-facebook/nllb-200-distilled-600M}"
    ;;
  ollama)
    echo "Ollama dijalankan sendiri: 'ollama serve'. Unduh model dengan 'ollama pull <model>' lalu isi GENVORA_TRANSLATION_MODEL di .env."
    ;;
  *)
    echo "Pemakaian: ./scripts/translator.sh hymt3|nllb|ollama"; exit 1
    ;;
esac
