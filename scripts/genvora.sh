#!/usr/bin/env bash
# Satu perintah harian GenVora (v0.13.0): aplikasi/web + supervisor modul
# Whisper, Hy-MT3/NLLB terkonfigurasi, dan GenVora-Cloud dalam satu terminal.
# Ctrl+C sekali menutup web, Core, dan semua modul milik supervisor.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
ROOT="$(pwd -P)"
. "$(dirname "$0")/lib-env.sh"; load_env

export GENVORA_SUPERVISOR=1
export GENVORA_REPO_ROOT="$ROOT"

# Cloud ikut menyala otomatis hanya bila variabelnya belum diset sama sekali.
# Nilai eksplisit off/none (atau URL lain) dari operator selalu dihormati.
if [ -z "${GENVORA_CLOUD_URL+x}" ]; then
  CLOUD_PORT="${GENVORA_CLOUD_PORT:-8780}"
  case "$CLOUD_PORT" in
    ''|*[!0-9]*)
      echo "GENVORA_CLOUD_PORT harus angka 1-65535." >&2
      exit 2
      ;;
  esac
  if [ "$CLOUD_PORT" -lt 1 ] || [ "$CLOUD_PORT" -gt 65535 ]; then
    echo "GENVORA_CLOUD_PORT harus angka 1-65535." >&2
    exit 2
  fi
  export GENVORA_CLOUD_URL="http://127.0.0.1:$CLOUD_PORT"
fi

# Port script lama tetap dihormati dengan menyamakannya ke URL yang dihubungi
# Core, hanya bila URL eksplisit belum diset. Supervisor tidak menyalakan port
# berbeda dari yang dipakai aplikasi.
validate_port() {
  local name="$1" value="$2"
  case "$value" in
    ''|*[!0-9]*)
      echo "$name harus angka 1-65535." >&2
      exit 2
      ;;
  esac
  if [ "$value" -lt 1 ] || [ "$value" -gt 65535 ]; then
    echo "$name harus angka 1-65535." >&2
    exit 2
  fi
}
if [ -z "${GENVORA_ENGINE_URL+x}" ] && [ -n "${GENVORA_ENGINE_PORT:-}" ]; then
  validate_port GENVORA_ENGINE_PORT "$GENVORA_ENGINE_PORT"
  export GENVORA_ENGINE_URL="http://127.0.0.1:$GENVORA_ENGINE_PORT"
fi
CHAIN_NOSPACE="${GENVORA_TRANSLATION_PROVIDERS:-}"; CHAIN_NOSPACE="${CHAIN_NOSPACE//[[:space:]]/}"
case ",$CHAIN_NOSPACE," in
  *,hymt3,*)
    if [ -z "${GENVORA_TRANSLATION_HYMT3_URL+x}" ] && [ -n "${GENVORA_HYMT3_PORT:-}" ]; then
      validate_port GENVORA_HYMT3_PORT "$GENVORA_HYMT3_PORT"
      export GENVORA_TRANSLATION_HYMT3_URL="http://127.0.0.1:$GENVORA_HYMT3_PORT"
    fi
    ;;
esac
case ",$CHAIN_NOSPACE," in
  *,nllb,*)
    if [ -z "${GENVORA_TRANSLATION_NLLB_URL+x}" ] && [ -n "${GENVORA_NLLB_PORT:-}" ]; then
      validate_port GENVORA_NLLB_PORT "$GENVORA_NLLB_PORT"
      export GENVORA_TRANSLATION_NLLB_URL="http://127.0.0.1:$GENVORA_NLLB_PORT"
    fi
    ;;
esac
if [ -z "${GENVORA_TRANSLATION_URL+x}" ]; then
  case "${GENVORA_TRANSLATION_PROVIDER:-}" in
    hymt3)
      if [ -n "${GENVORA_HYMT3_PORT:-}" ]; then
        validate_port GENVORA_HYMT3_PORT "$GENVORA_HYMT3_PORT"
        export GENVORA_TRANSLATION_URL="http://127.0.0.1:$GENVORA_HYMT3_PORT"
      fi
      ;;
    nllb)
      if [ -n "${GENVORA_NLLB_PORT:-}" ]; then
        validate_port GENVORA_NLLB_PORT "$GENVORA_NLLB_PORT"
        export GENVORA_TRANSLATION_URL="http://127.0.0.1:$GENVORA_NLLB_PORT"
      fi
      ;;
  esac
fi

missing=0
for tool in cargo npm python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Prasyarat belum ada: $tool tidak ditemukan di PATH." >&2
    missing=1
  fi
done
if [ ! -d apps/web/node_modules ]; then
  echo "Dependensi web belum terpasang. Jalankan sekali: (cd apps/web && npm ci)" >&2
  echo "Launcher tidak memasang paket diam-diam." >&2
  missing=1
fi
if [ "$missing" -ne 0 ]; then
  exit 2
fi
command -v ffprobe >/dev/null 2>&1 || echo "PERINGATAN: ffprobe belum terpasang (sudo apt install ffmpeg)"

CORE_PID=""
WEB_PID=""
STOPPING=0

stop_group() {
  local pid="$1"
  [ -n "$pid" ] || return 0
  if kill -0 "$pid" 2>/dev/null; then
    kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
  fi
}

stop_all() {
  [ "$STOPPING" -eq 0 ] || return 0
  STOPPING=1
  stop_group "$WEB_PID"
  stop_group "$CORE_PID"
  # Beri Core waktu menghentikan modul miliknya secara bersih, lalu paksa
  # grup yang masih tersisa. Proses asing di port modul tidak disentuh.
  local i
  for i in $(seq 1 100); do
    local alive=0
    [ -n "$WEB_PID" ] && kill -0 "$WEB_PID" 2>/dev/null && alive=1
    [ -n "$CORE_PID" ] && kill -0 "$CORE_PID" 2>/dev/null && alive=1
    [ "$alive" -eq 0 ] && break
    sleep 0.2
  done
  [ -n "$WEB_PID" ] && kill -KILL -- "-$WEB_PID" 2>/dev/null || true
  [ -n "$CORE_PID" ] && kill -KILL -- "-$CORE_PID" 2>/dev/null || true
  [ -n "$WEB_PID" ] && wait "$WEB_PID" 2>/dev/null || true
  [ -n "$CORE_PID" ] && wait "$CORE_PID" 2>/dev/null || true
}

trap 'stop_all; exit 130' INT
trap 'stop_all; exit 143' TERM
trap 'stop_all' EXIT

echo "Menyalakan GenVora dalam satu terminal..."
echo "Web: http://localhost:5173  ·  Panel modul: Provider → Modul & mesin"
echo "Ctrl+C sekali menutup aplikasi/web dan semua modul milik GenVora."

setsid cargo run -p genvora-core &
CORE_PID=$!
setsid bash -c 'cd apps/web && exec npm run dev' &
WEB_PID=$!

while true; do
  if ! kill -0 "$CORE_PID" 2>/dev/null; then
    wait "$CORE_PID" 2>/dev/null
    status=$?
    echo "Core berhenti (status $status); web ditutup agar tidak berjalan sendirian." >&2
    stop_all
    trap - EXIT
    if [ "$status" -eq 0 ]; then exit 1; fi
    exit "$status"
  fi
  if ! kill -0 "$WEB_PID" 2>/dev/null; then
    wait "$WEB_PID" 2>/dev/null
    status=$?
    echo "Web berhenti (status $status); Core dan modul ditutup agar tidak berjalan sendirian." >&2
    stop_all
    trap - EXIT
    if [ "$status" -eq 0 ]; then exit 1; fi
    exit "$status"
  fi
  sleep 0.2
done
