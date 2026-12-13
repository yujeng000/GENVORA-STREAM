# Dimuat (source) oleh skrip lain. Membaca .env (baris KEY=VALUE; komentar # diabaikan).
# Variabel yang sudah diekspor di terminal tetap menang atas isi .env.
load_env() {
  [ -f .env ] || return 0
  local l k
  while IFS= read -r l || [ -n "$l" ]; do
    case "$l" in ''|\#*) continue;; esac
    k="${l%%=*}"
    [ -n "${!k+x}" ] || export "$l"
  done < .env
}
