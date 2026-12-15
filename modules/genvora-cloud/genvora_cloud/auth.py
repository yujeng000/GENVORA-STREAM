"""Autentikasi resmi Open Platform: device code, token, logout lokal.

Pilihan alur: **device code** (QR dipindai aplikasi TeraBox). Untuk worker
lokal ini paling masuk akal: tidak butuh iframe otorisasi di frontend
GenVora, URL scheme Android/iOS, atau callback publik, dan ``device_code``
tidak pernah meninggalkan modul. Mode authorization code terdokumentasi
untuk Web/WAP dan aplikasi native; contoh ``postMessage`` resminya tidak
memvalidasi origin, jadi tidak disalin ke sini.

Tanpa kredensial aplikasi sah dari TeraBox, statusnya ``unconfigured`` dan
tidak ada panggilan jaringan. Tidak ada password akun, cookie manual, atau
login palsu. Logout menghapus token lokal; dokumen resmi tidak memuat
endpoint revoke, jadi logout tidak diklaim mencabut token di server.
"""
import base64
import re
import threading
import time

from .api import valid_api_domain
from .protocol import CloudError, as_int
from .storage import permissions_too_open, read_json, write_private_json

ACCESS_TOKEN_SECS = 2 * 24 * 3600   # dokumen resmi: access token 2 hari
REFRESH_TOKEN_SECS = 30 * 24 * 3600  # dokumen resmi: refresh token 30 hari
DOMAIN_CACHE_SECS = 3600  # dokumen menyarankan cache domain maksimal 1 jam
REFRESH_MARGIN_SECS = 60
CREDENTIAL_FIELDS = ("client_id", "client_secret", "private_secret")
_QR_RE = re.compile(r"^data:image/(png|jpeg);base64,([A-Za-z0-9+/=]+)$")


class AuthManager:
    def __init__(self, data, client, clock=time.time):
        self.data = data
        self.client = client
        self.clock = clock
        self._lock = threading.Lock()
        self._pending = None  # device code yang menunggu, hanya di memori
        self._domain = None   # (api_domain, kapan diambil)

    # ---- kredensial aplikasi milik operator ----

    @property
    def credentials_path(self):
        return self.data.path("credentials", "app.json")

    @property
    def token_path(self):
        return self.data.path("sessions", "token.json")

    def credentials(self):
        """Kredensial sah operator, atau None. Alasan rinci ada di status()."""
        creds, _ = self._load_credentials()
        return creds

    def _load_credentials(self):
        if not self.credentials_path.exists():
            return None, "Kredensial aplikasi Open Platform belum dikonfigurasi operator."
        if permissions_too_open(self.credentials_path):
            return None, "Berkas kredensial modul dapat dibaca pengguna lain; perketat izinnya menjadi 0600."
        obj = read_json(self.credentials_path)
        if not isinstance(obj, dict) or any(not isinstance(obj.get(f), str) or not obj[f].strip() for f in CREDENTIAL_FIELDS):
            return None, "Berkas kredensial modul tidak valid (butuh client_id, client_secret, private_secret)."
        return {f: obj[f].strip() for f in CREDENTIAL_FIELDS}, None

    def _require_credentials(self):
        creds, reason = self._load_credentials()
        if creds is None:
            raise CloudError("auth_unavailable", reason)
        return creds

    # ---- token ----

    def _tokens(self):
        obj = read_json(self.token_path)
        if not isinstance(obj, dict) or not isinstance(obj.get("access_token"), str):
            return None
        return obj

    def _save_tokens(self, data, refresh_expires_at=None):
        now = int(self.clock())
        access = data.get("access_token")
        refresh = data.get("refresh_token")
        if not isinstance(access, str) or not access:
            raise CloudError("invalid_response", "Layanan tidak mengembalikan token.")
        expires_in = as_int(data.get("expires_in"), ACCESS_TOKEN_SECS)
        tokens = {
            "access_token": access,
            "refresh_token": refresh if isinstance(refresh, str) else None,
            "access_expires_at": now + max(60, min(expires_in, ACCESS_TOKEN_SECS)),
            # Dokumen: sesudah refresh, waktu kedaluwarsa refresh token baru
            # tetap sama seperti yang lama.
            "refresh_expires_at": refresh_expires_at or now + REFRESH_TOKEN_SECS,
        }
        write_private_json(self.token_path, tokens)
        self._domain = None
        return tokens

    def status(self):
        creds, reason = self._load_credentials()
        if creds is None:
            state = "unconfigured" if not self.credentials_path.exists() else "unavailable"
            return {"state": state, "expires_at": None, "reason": reason}
        tokens = self._tokens()
        if tokens is None:
            return {"state": "signed_out", "expires_at": None, "reason": None}
        now = self.clock()
        if now >= (tokens.get("refresh_expires_at") or 0) and now >= (tokens.get("access_expires_at") or 0):
            return {"state": "expired", "expires_at": tokens.get("access_expires_at"),
                    "reason": "Sesi sudah kedaluwarsa. Login lagi."}
        return {"state": "signed_in", "expires_at": tokens.get("access_expires_at"), "reason": None}

    def logout(self):
        with self._lock:
            self._pending = None
            self._domain = None
            try:
                self.token_path.unlink()
            except OSError:
                pass
        self.data.log("logout lokal: token modul dihapus")
        return self.status()

    # ---- device code ----

    def start_device_login(self):
        creds = self._require_credentials()
        data = self.client.device_code(creds)
        code = data.get("device_code")
        qrcode = _normalize_qrcode(data.get("qrcode_url"))
        expires_in = as_int(data.get("expires_in"), 300)
        interval = as_int(data.get("interval"), 5)
        if not isinstance(code, str) or not code or qrcode is None:
            raise CloudError("invalid_response", "Layanan tidak mengembalikan kode perangkat yang valid.")
        expires_at = int(self.clock()) + max(30, min(expires_in, 1800))
        interval = max(1, min(interval, 60))
        with self._lock:
            self._pending = {"device_code": code, "expires_at": expires_at,
                             "interval": interval, "last_poll": 0.0}
        self.data.log("login device code dimulai")
        # device_code sengaja tidak ikut: frontend hanya butuh QR-nya.
        return {"qrcode": qrcode, "expires_at": expires_at, "interval_secs": interval}

    def poll_device_login(self):
        creds = self._require_credentials()
        with self._lock:
            pending = self._pending
            if pending is None:
                return {"state": self.status()["state"], "expires_at": self.status()["expires_at"], "reason": None}
            now = self.clock()
            if now >= pending["expires_at"]:
                self._pending = None
                raise CloudError("auth_expired", "Kode perangkat sudah kedaluwarsa. Mulai login lagi.")
            if now - pending["last_poll"] < pending["interval"]:
                # Interval polling dari layanan dihormati, bukan dilawan.
                return {"state": "pending", "expires_at": pending["expires_at"], "reason": None}
            pending["last_poll"] = now
            code = pending["device_code"]
        data = self.client.get_token(creds, "device_code", code)
        if data is None:
            return {"state": "pending", "expires_at": pending["expires_at"], "reason": None}
        with self._lock:
            self._pending = None
            self._save_tokens(data)
        self.data.log("login device code berhasil")
        return self.status()

    # ---- token siap pakai + domain ----

    def access_token(self):
        creds = self._require_credentials()
        with self._lock:
            tokens = self._tokens()
            if tokens is None:
                raise CloudError("auth_required", "Belum login. Login dulu lewat panel cloud.")
            now = self.clock()
            if now + REFRESH_MARGIN_SECS < (tokens.get("access_expires_at") or 0):
                return tokens["access_token"]
            if not tokens.get("refresh_token") or now >= (tokens.get("refresh_expires_at") or 0):
                raise CloudError("auth_expired", "Sesi sudah kedaluwarsa. Login lagi.")
            data = self.client.refresh_token(creds, tokens["refresh_token"])
            return self._save_tokens(data, refresh_expires_at=tokens["refresh_expires_at"])["access_token"]

    def api_domain(self, access_token):
        with self._lock:
            if self._domain and self.clock() - self._domain[1] < DOMAIN_CACHE_SECS:
                return self._domain[0]
        info = self.client.token_info(access_token)
        domain = (info.get("api_domain") or "").strip().lower()
        if not valid_api_domain(domain):
            raise CloudError("invalid_response", "Layanan tidak mengembalikan domain API yang valid.")
        with self._lock:
            self._domain = (domain, self.clock())
        return domain


def _normalize_qrcode(value):
    """QR resmi adalah teks Base64; terima data URI gambar atau Base64 polos."""
    if not isinstance(value, str) or not value or len(value) > 512 * 1024:
        return None
    match = _QR_RE.match(value.strip())
    raw = match.group(2) if match else value.strip()
    try:
        decoded = base64.b64decode(raw, validate=True)
    except (ValueError, base64.binascii.Error):
        return None
    if decoded[:8] == b"\x89PNG\r\n\x1a\n":
        kind = "png"
    elif decoded[:3] == b"\xff\xd8\xff":
        kind = "jpeg"
    else:
        return None
    return f"data:image/{kind};base64,{raw}"
