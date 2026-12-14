#!/usr/bin/env bash
# Menjalankan backend (8080) dan web dev server (5173) bersamaan.
set -euo pipefail
cd "$(dirname "$0")/.."
. "$(dirname "$0")/lib-env.sh"; load_env
command -v ffprobe >/dev/null || echo "PERINGATAN: ffprobe belum terpasang (sudo apt install ffmpeg)"
[ -d apps/web/node_modules ] || (cd apps/web && npm install)
(curl -s -m 1 http://127.0.0.1:8765/health >/dev/null) || echo "Info: mesin transkripsi belum berjalan. Di terminal lain: ./scripts/engine.sh  (atau FAKE=1 ./scripts/engine.sh untuk mencoba tanpa model)"
# v0.6: rantai (GENVORA_TRANSLATION_PROVIDERS) tidak dicek satu per satu di sini;
# kesehatan tiap provider tampil di halaman Provider UI. Jangan mengaku belum dikonfigurasi.
if [ -n "${GENVORA_TRANSLATION_PROVIDERS:-}" ]; then
  echo "Info: rantai terjemahan ($GENVORA_TRANSLATION_PROVIDERS). Pastikan tiap mesin berjalan; statusnya di halaman Provider."
  P=""
else
case "${GENVORA_TRANSLATION_PROVIDER:-}" in
  hymt3)  P="${GENVORA_TRANSLATION_URL:-http://127.0.0.1:8081}/health"; H="./scripts/translator.sh hymt3" ;;
  nllb)   P="${GENVORA_TRANSLATION_URL:-http://127.0.0.1:8082}/health"; H="./scripts/translator.sh nllb" ;;
  ollama) P="${GENVORA_TRANSLATION_URL:-http://127.0.0.1:11434}/api/tags"; H="ollama serve" ;;
  ""|off|none) P=""; echo "Info: terjemahan belum dikonfigurasi. Isi GENVORA_TRANSLATION_PROVIDER (hymt3, nllb, atau ollama) di .env; lihat providers/translation/README.md" ;;
  *) P="" ;;
esac
fi
[ -z "$P" ] || (curl -s -m 1 "$P" >/dev/null) || echo "Info: mesin terjemahan ($GENVORA_TRANSLATION_PROVIDER) belum berjalan. Di terminal lain: $H"
cargo run -p genvora-core &
CORE=$!
trap 'kill $CORE 2>/dev/null' EXIT
cd apps/web && npm run dev
