#!/usr/bin/env bash
# Menjalankan semua test (Rust, Python, web). Tambahkan E2E=1 untuk test browser penuh
# (butuh tests/end-to-end/requirements.txt + Chromium/Chrome + ffmpeg; lihat docs/E2E.md).
# python3 yang dipakai adalah yang ada di PATH, jadi aktifkan venv E2E lebih dulu bila memakainya.
set -euo pipefail
cd "$(dirname "$0")/.."
echo "== Rust =="; cargo test
echo "== Python (mesin) =="; python3 -m unittest discover -s engines/whisper/tests
echo "== Python (worker NLLB) =="; python3 -m unittest discover -s providers/translation/nllb/tests
echo "== Python (modul cloud) =="; python3 -m unittest discover -s modules/genvora-cloud/tests
echo "== Web =="; (cd apps/web && npm run typecheck && npm test && npm run build)
if [ "${E2E:-0}" = "1" ]; then echo "== E2E =="; python3 tests/end-to-end/smoke.py; else echo "(lewati E2E; jalankan dengan E2E=1)"; fi
