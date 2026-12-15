#!/usr/bin/env bash
# Menjalankan modul GenVora-Cloud lokal (worker Python stdlib, http://127.0.0.1:8780).
# Mati secara default di Core: set GENVORA_CLOUD_URL=http://127.0.0.1:8780 di .env
# lalu restart backend. Tanpa kredensial aplikasi resmi yang dikonfigurasi operator,
# modul menjawab status belum terkonfigurasi dan tidak membuat panggilan jaringan.
# Variabel (juga dibaca dari .env): GENVORA_STORAGE_DIR (harus sama dengan backend),
#   GENVORA_CLOUD_PORT, GENVORA_CLOUD_TOKEN (rahasia lokal opsional Core<->modul).
# Versi yang dijalankan adalah versi terpasang aktif (salinan terbundel dipasang pada
# pemakaian pertama); update/rollback: modules/genvora-cloud/manage.py. Lihat README modul.
set -euo pipefail
cd "$(dirname "$0")/.."
. "$(dirname "$0")/lib-env.sh"; load_env
STORAGE="${GENVORA_STORAGE_DIR:-./storage}"
PORT="${GENVORA_CLOUD_PORT:-8780}"
command -v python3 >/dev/null || { echo "python3 (3.9+) belum terpasang"; exit 1; }
ROOT="$STORAGE/modules/genvora-cloud"
CURRENT="$(python3 modules/genvora-cloud/manage.py --root "$ROOT" path)"
exec python3 "$CURRENT/server.py" --port "$PORT" --data-root "$ROOT/data"
