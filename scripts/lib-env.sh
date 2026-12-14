# Dimuat (source) oleh skrip lain. Membaca .env (baris KEY=VALUE; komentar # diabaikan).
# Variabel yang sudah diekspor di terminal tetap menang atas isi .env.
# Hanya GENVORA_*, RUST_LOG, dan FAKE yang diterima: baris lain di .env (mis. PATH,
# LD_PRELOAD, atau nama tidak sah) diabaikan, bukan diekspor ke proses yang dijalankan.
load_env() {
  [ -f .env ] || return 0
  local l k
  while IFS= read -r l || [ -n "$l" ]; do
    case "$l" in ''|\#*) continue;; esac
    k="${l%%=*}"
    case "$l" in *=*) ;; *) continue;; esac
    case "$k" in
      GENVORA_[A-Z0-9_]*|RUST_LOG|FAKE) ;;
      *) continue;;
    esac
    case "$k" in *[!A-Z0-9_]*) continue;; esac
    [ -n "${!k+x}" ] || export "$l"
  done < .env
}
