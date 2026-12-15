"""Bentuk protokol provider cloud v1: error terstruktur dan validasi masukan.

Kontrak lengkap ada di ``../PROTOCOL.md``. Pesan error di sini adalah pesan
untuk pengguna: bahasa Indonesia, tanpa URL bertanda tangan, token, kode
ekstraksi, atau detail respons layanan luar.
"""
import re

PROTOCOL_VERSION = 1

# Kode error protokol v1 (lihat PROTOCOL.md). Core hanya perlu mengenal
# bentuknya; kode asing dari modul yang lebih baru tetap ditampilkan sebagai
# pesan, bukan membuat Core gagal membaca respons.
ERROR_STATUS = {
    "invalid_link": 400,
    "invalid_request": 400,
    "unsupported": 415,
    "auth_unavailable": 501,
    "auth_required": 401,
    "auth_expired": 401,
    "extraction_code_invalid": 400,
    "not_found_or_expired": 404,
    "too_large": 413,
    "timeout": 504,
    "unavailable": 502,
    "invalid_response": 502,
    "cancelled": 409,
    "busy": 503,
    # Aditif protokol 1 untuk unduhan terbantu (modul v1.0.0).
    "assisted_unavailable": 501,
    "expired": 410,
    "not_ready": 409,
    "already_claimed": 409,
}

# Id item dibuat modul (token_urlsafe) dan id operasi dibuat Core (UUID job).
# Keduanya dibatasi ketat karena ikut membentuk nama berkas sementara.
ID_RE = re.compile(r"^[A-Za-z0-9_-]{8,80}$")


class CloudError(Exception):
    """Kegagalan yang aman dikirim ke Core apa adanya."""

    def __init__(self, code, message, retryable=False):
        super().__init__(message)
        self.code = code
        self.message = message
        self.retryable = bool(retryable)
        self.status = ERROR_STATUS.get(code, 502)

    def payload(self):
        return {"error": {"code": self.code, "message": self.message, "retryable": self.retryable}}


def valid_id(value):
    return isinstance(value, str) and bool(ID_RE.match(value))


def require_id(value, label="id"):
    if not valid_id(value):
        raise CloudError("invalid_request", f"{label} tidak valid")
    return value


def as_int(value, default=None):
    """Angka dari layanan luar bisa berupa int atau teks angka; selain itu tolak."""
    if isinstance(value, bool):
        return default
    if isinstance(value, int):
        return value
    if isinstance(value, str) and re.fullmatch(r"-?\d{1,19}", value.strip()):
        return int(value)
    return default
