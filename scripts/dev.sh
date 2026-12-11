#!/usr/bin/env bash
# Menjalankan backend (8080) dan web dev server (5173) bersamaan.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v ffprobe >/dev/null || echo "PERINGATAN: ffprobe belum terpasang (sudo apt install ffmpeg)"
[ -d apps/web/node_modules ] || (cd apps/web && npm install)
(curl -s -m 1 http://127.0.0.1:8765/health >/dev/null) || echo "Info: mesin transkripsi belum berjalan. Di terminal lain: ./scripts/engine.sh  (atau FAKE=1 ./scripts/engine.sh untuk mencoba tanpa model)"
cargo run -p genvora-core &
CORE=$!
trap 'kill $CORE 2>/dev/null' EXIT
cd apps/web && npm run dev
