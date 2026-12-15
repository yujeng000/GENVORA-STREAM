#!/usr/bin/env bash
# Menjalankan modul GenVora-Cloud lokal (worker Python stdlib, http://127.0.0.1:8780).
# Mati secara default di Core: set GENVORA_CLOUD_URL=http://127.0.0.1:8780 di .env
# lalu restart backend. Unduhan terbantu gratis bekerja tanpa kredensial: pengguna
# mengunduh sendiri di situs resmi, modul menjemput berkas baru dari folder unduhannya
# (butuh FFprobe di PATH). Tanpa kredensial aplikasi resmi Open Platform, jalur API itu
# menjawab belum terkonfigurasi dan tidak membuat panggilan jaringan.
# Variabel (juga dibaca dari .env): GENVORA_STORAGE_DIR (harus sama dengan backend),
#   GENVORA_CLOUD_PORT, GENVORA_CLOUD_TOKEN (rahasia lokal opsional Core<->modul),
#   GENVORA_CLOUD_DOWNLOADS_DIR (kosong = folder unduhan XDG atau ~/Downloads),
#   GENVORA_CLOUD_ASSISTED_STABLE_SECS (bawaan 3, dibatasi 0-60).
# Versi yang dijalankan adalah versi terpasang aktif; salinan terbundel yang lebih baru
# dipasang+diaktifkan sekali (health check dulu; staging belum aktif divalidasi lalu
# dilanjutkan/dilaporkan), rollback yang tercatat dihormati. Update/rollback manual:
# modules/genvora-cloud/manage.py. Lihat README modul.
set -euo pipefail
cd "$(dirname "$0")/.."
. "$(dirname "$0")/lib-env.sh"; load_env
STORAGE="${GENVORA_STORAGE_DIR:-./storage}"
PORT="${GENVORA_CLOUD_PORT:-8780}"
command -v python3 >/dev/null || { echo "python3 (3.9+) belum terpasang"; exit 1; }
ROOT="$STORAGE/modules/genvora-cloud"
CURRENT="$(python3 modules/genvora-cloud/manage.py --root "$ROOT" path)"
exec python3 "$CURRENT/server.py" --port "$PORT" --data-root "$ROOT/data"
