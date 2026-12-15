"""Timeout, retry terbatas, dan pemetaan kode error layanan.

Retry hanya untuk operasi idempoten (metadata) yang gagal karena jaringan,
dengan batas dan jeda. Unduhan yang terputus tidak diulang diam-diam dan
tidak pernah ada retry untuk mengakali kuota atau batas layanan: error
frekuensi dari TeraBox diteruskan sebagai error, bukan dilawan.
"""
import time

from .protocol import CloudError

API_TIMEOUT_SECS = 15
DOWNLOAD_SOCKET_TIMEOUT_SECS = 30
MAX_API_RESPONSE_BYTES = 4 * 1024 * 1024
IDEMPOTENT_ATTEMPTS = 3


class UpstreamError(Exception):
    """``errno`` bukan nol dari Open Platform. Isi respons lain dibuang."""

    def __init__(self, errno):
        super().__init__(f"errno {errno}")
        self.errno = errno


# Kode yang benar-benar terdokumentasi di dokumentasi resmi Open Platform
# (diakses 15 Desember 2026). Kode lain tidak ditebak artinya.
_ERRNO_MAP = {
    -12: ("extraction_code_invalid", "Kode ekstraksi salah.", False),
    -9: ("not_found_or_expired", "Tautan tidak dapat dibuka (kode ekstraksi atau sesi tautan tidak cocok).", False),
    105: ("not_found_or_expired", "Tautan berbagi tidak ditemukan atau sudah kedaluwarsa.", False),
    2: ("invalid_response", "Layanan menolak permintaan modul (parameter kurang).", False),
    100001: ("auth_unavailable", "Kredensial aplikasi ditolak layanan. Periksa konfigurasi modul.", False),
    100002: ("auth_expired", "Kode otorisasi tidak valid atau sudah kedaluwarsa. Mulai login lagi.", False),
    200001: ("invalid_response", "Layanan menolak jenis otorisasi modul.", False),
    200002: ("auth_required", "Token tidak valid. Login lagi.", False),
    200003: ("auth_expired", "Token sudah kedaluwarsa. Login lagi.", False),
    200004: ("auth_required", "Token penyegar tidak valid. Login lagi.", False),
    200005: ("auth_expired", "Token penyegar sudah kedaluwarsa. Login lagi.", False),
    # Batas frekuensi tidak pernah di-retry otomatis: diteruskan apa adanya.
    300001: ("unavailable", "Layanan membatasi frekuensi permintaan. Coba lagi nanti.", False),
    500001: ("unavailable", "Layanan melaporkan kesalahan internal. Coba lagi nanti.", True),
}


def map_errno(errno):
    code, message, retryable = _ERRNO_MAP.get(
        errno, ("unavailable", "Layanan menolak permintaan. Coba lagi nanti.", True)
    )
    return CloudError(code, message, retryable)


def retry_idempotent(fn, attempts=IDEMPOTENT_ATTEMPTS, sleep=time.sleep):
    """Ulangi hanya kegagalan jaringan/timeout, maksimal ``attempts`` kali."""
    last = None
    for attempt in range(attempts):
        try:
            return fn()
        except CloudError as e:
            if e.code not in ("timeout", "unavailable") or not e.retryable:
                raise
            last = e
            if attempt + 1 < attempts:
                sleep(0.5 * (2 ** attempt))
    raise last
