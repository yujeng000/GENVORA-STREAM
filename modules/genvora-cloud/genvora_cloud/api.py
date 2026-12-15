"""Adapter TeraBox Open Platform resmi, dan hanya itu.

Sumber: dokumentasi resmi https://www.terabox.com/integrations/docs
(diakses 15 Desember 2026). Tidak ada endpoint tidak resmi, scraping,
cookie browser manual, password akun, atau layanan pihak ketiga di sini.
Tanpa kredensial aplikasi yang diberikan TeraBox, adapter ini tidak pernah
dipanggil (lihat ``auth.py``), dan tanpa kredensial itu pula tidak ada
bagian adapter ini yang terverifikasi terhadap layanan nyata: test memakai
mock lokal berlabel mock.

Ambiguitas dokumen resmi ditangani konservatif dan dicatat di README modul:

- Nama parameter token tidak konsisten (``access_token`` vs
  ``access_tokens``). Modul mengikuti **tabel parameter** tiap endpoint,
  bukan contoh curl-nya: ``access_tokens`` untuk verify/shorturlinfo,
  ``access_token`` untuk mediameta/share-download.
- Aturan tanda tangan ditulis ``md5("client_id"_"timestamp"_...)``;
  dibaca sebagai nilai-nilai yang digabung garis bawah. Belum terverifikasi.
- Contoh OAuth memakai ``curl --form`` (multipart), jadi OAuth dikirim
  multipart; ``pwd`` pada verify hanya disebut parameter body, dikirim
  sebagai form urlencoded.
- ``fid_list`` bertipe ``[]uint64`` tanpa contoh bentuk kawat; dikirim
  sebagai teks JSON array.
- ``/openapi/active`` tidak dipanggil otomatis: dokumen tidak menjelaskan
  syarat atau akibatnya selain ``errno`` 0.
- Tautan publik tanpa kode ekstraksi tidak dijelaskan; ``pwd`` dan
  ``spd``/``sekey`` ditandai wajib, jadi modul mewajibkan kode ekstraksi.
- Streaming M3U8 terdokumentasi tetapi tidak diimplementasikan pada
  v0.10 (lihat README); HTTP Range tidak terdokumentasi dan tidak dipakai.

URL tautan pengguna tidak pernah di-fetch: kode tautan diekstrak lokal lalu
API resmi dipanggil pada ``api_domain`` dari ``/oauth/tokeninfo``.
"""
import hashlib
import ipaddress
import json
import re
import socket
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

from .protocol import CloudError, as_int
from .recovery import API_TIMEOUT_SECS, MAX_API_RESPONSE_BYTES, UpstreamError, map_errno

OAUTH_HOST = "www.terabox.com"
_HOSTNAME_RE = re.compile(r"^(?=.{1,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$")


def valid_api_domain(value):
    """``api_domain`` dari tokeninfo harus nama host polos, bukan URL/IP."""
    return isinstance(value, str) and bool(_HOSTNAME_RE.match(value.strip().lower()))


def validate_public_https_url(url, resolve_dns=True):
    """URL unduhan dari layanan adalah data luar: hanya HTTPS publik.

    Menolak kredensial di URL, localhost, dan alamat privat/loopback/
    link-local (termasuk hasil DNS). Sisa risiko yang disadari: DNS bisa
    berubah antara pemeriksaan dan koneksi (rebinding); stdlib urllib tidak
    bisa memaku IP hasil resolve ke koneksi TLS.
    """
    if not isinstance(url, str) or len(url) > 8192:
        raise CloudError("invalid_response", "Layanan mengembalikan alamat unduhan yang tidak valid.")
    parts = urllib.parse.urlsplit(url)
    try:
        port = parts.port  # ValueError untuk port tidak valid/di luar rentang
    except ValueError:
        raise CloudError("invalid_response", "Layanan mengembalikan alamat unduhan yang tidak valid.")
    host = (parts.hostname or "").lower()
    if parts.scheme != "https" or not host or parts.username or parts.password:
        raise CloudError("invalid_response", "Layanan mengembalikan alamat unduhan yang tidak valid.")
    if host == "localhost" or host.endswith((".localhost", ".local", ".internal")):
        raise CloudError("invalid_response", "Layanan mengembalikan alamat unduhan lokal yang ditolak.")
    candidates = []
    try:
        candidates = [ipaddress.ip_address(host)]
    except ValueError:
        if resolve_dns:
            try:
                infos = socket.getaddrinfo(host, port or 443, proto=socket.IPPROTO_TCP)
            except OSError:
                raise CloudError("unavailable", "Alamat unduhan layanan tidak dapat ditemukan.", retryable=True)
            candidates = [ipaddress.ip_address(info[4][0]) for info in infos]
    for ip in candidates:
        if not ip.is_global:
            raise CloudError("invalid_response", "Layanan mengembalikan alamat unduhan privat yang ditolak.")
    return url


class _RedirectGuard(urllib.request.HTTPRedirectHandler):
    """Setiap redirect divalidasi ulang sebagai URL HTTPS publik."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        validate_public_https_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


class Response:
    def __init__(self, status, headers, body):
        self.status = status
        # nama huruf kecil -> daftar nilai (Set-Cookie bisa lebih dari satu)
        self.headers = headers
        self.body = body


class UrllibTransport:
    """Transport HTTPS stdlib. Test menggantinya dengan mock lokal."""

    def __init__(self):
        self._opener = urllib.request.build_opener(_RedirectGuard())

    def _open(self, request, timeout):
        try:
            return self._opener.open(request, timeout=timeout)
        except urllib.error.HTTPError as e:
            return e  # status dan body tetap dibaca pemanggil
        except (TimeoutError, socket.timeout):
            raise CloudError("timeout", "Layanan tidak merespons (timeout).", retryable=True)
        except (urllib.error.URLError, OSError):
            raise CloudError("unavailable", "Layanan tidak dapat dihubungi.", retryable=True)

    def request(self, method, url, params=None, form=None, multipart=None, timeout=API_TIMEOUT_SECS):
        if params:
            url = url + "?" + urllib.parse.urlencode(params)
        data, headers = None, {"Accept": "application/json"}
        if multipart is not None:
            boundary = "genvora-" + uuid.uuid4().hex
            chunks = []
            for key, value in multipart.items():
                chunks.append(
                    f"--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n".encode()
                )
            chunks.append(f"--{boundary}--\r\n".encode())
            data = b"".join(chunks)
            headers["Content-Type"] = f"multipart/form-data; boundary={boundary}"
        elif form is not None:
            data = urllib.parse.urlencode(form).encode()
            headers["Content-Type"] = "application/x-www-form-urlencoded"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        with self._open(req, timeout) as resp:
            body = resp.read(MAX_API_RESPONSE_BYTES + 1)
            if len(body) > MAX_API_RESPONSE_BYTES:
                raise CloudError("invalid_response", "Respons layanan terlalu besar.")
            collected = {}
            for key, value in resp.headers.items():
                collected.setdefault(key.lower(), []).append(value)
            return Response(resp.status, collected, body)

    def open_stream(self, url, timeout):
        validate_public_https_url(url)
        req = urllib.request.Request(url, headers={"Accept": "*/*"}, method="GET")
        return self._open(req, timeout)


def _json_body(resp):
    if resp.status >= 400:
        raise CloudError("unavailable", "Layanan menolak permintaan. Coba lagi nanti.", retryable=resp.status >= 500)
    try:
        obj = json.loads(resp.body.decode("utf-8"))
    except (ValueError, UnicodeDecodeError):
        raise CloudError("invalid_response", "Respons layanan tidak dapat dibaca.")
    if not isinstance(obj, dict):
        raise CloudError("invalid_response", "Respons layanan tidak dapat dibaca.")
    errno = as_int(obj.get("errno"), 0)
    if errno:
        raise UpstreamError(errno)
    return obj


def sign(credentials, timestamp):
    """md5 client_id_timestamp_client_secret_private_secret (lihat catatan modul)."""
    raw = f"{credentials['client_id']}_{timestamp}_{credentials['client_secret']}_{credentials['private_secret']}"
    return hashlib.md5(raw.encode()).hexdigest()


class OpenPlatformClient:
    """Endpoint resmi yang dipakai modul. Kredensial tidak pernah dicatat."""

    def __init__(self, transport=None, clock=time.time):
        self.transport = transport or UrllibTransport()
        self.clock = clock

    def _call(self, *args, **kwargs):
        try:
            return _json_body(self.transport.request(*args, **kwargs))
        except UpstreamError as e:
            raise map_errno(e.errno)

    # ---- OAuth (host tetap www.terabox.com menurut dokumen) ----

    def device_code(self, credentials):
        obj = self._call("GET", f"https://{OAUTH_HOST}/oauth/devicecode",
                         params={"client_id": credentials["client_id"]})
        return obj.get("data") or {}

    def get_token(self, credentials, grant_type, code):
        """Mengembalikan data token, atau None bila pengguna belum menyetujui
        (errno 400001, hanya mode device code menurut dokumen)."""
        ts = int(self.clock())
        try:
            obj = _json_body(self.transport.request(
                "POST", f"https://{OAUTH_HOST}/oauth/gettoken",
                multipart={
                    "client_id": credentials["client_id"],
                    "client_secret": credentials["client_secret"],
                    "grant_type": grant_type,
                    "code": code,
                    "timestamp": ts,
                    "sign": sign(credentials, ts),
                }))
        except UpstreamError as e:
            if e.errno == 400001:
                return None
            raise map_errno(e.errno)
        return obj.get("data") or {}

    def token_info(self, access_token):
        obj = self._call("POST", f"https://{OAUTH_HOST}/oauth/tokeninfo",
                         multipart={"access_token": access_token})
        return obj.get("data") or {}

    def refresh_token(self, credentials, refresh_token):
        ts = int(self.clock())
        obj = self._call("POST", f"https://{OAUTH_HOST}/oauth/refreshtoken",
                         multipart={
                             "client_id": credentials["client_id"],
                             "client_secret": credentials["client_secret"],
                             "refresh_token": refresh_token,
                             "timestamp": ts,
                             "sign": sign(credentials, ts),
                         })
        return obj.get("data") or {}

    # ---- tautan berbagi (api_domain dari tokeninfo) ----

    def verify_share(self, domain, access_token, surl, pwd):
        """Verifikasi kode ekstraksi; mengembalikan nilai BOXCLND resmi.

        ``surl`` adalah bagian sesudah ``/s/1`` menurut dokumen. BOXCLND
        adalah hasil verifikasi resmi ini, bukan cookie browser manual,
        dan hanya disimpan di memori selama item hidup.
        """
        try:
            resp = self.transport.request(
                "POST", f"https://{domain}/openapi/share/verify",
                params={"access_tokens": access_token, "surl": surl},
                form={"pwd": pwd})
            _json_body(resp)
        except UpstreamError as e:
            raise map_errno(e.errno)
        for header in resp.headers.get("set-cookie", []):
            match = re.search(r"(?:^|;\s*)BOXCLND=([^;]+)", header)
            if match:
                return urllib.parse.unquote(match.group(1).strip())
        raise CloudError("invalid_response", "Layanan tidak mengembalikan sesi tautan hasil verifikasi.")

    def short_url_info(self, domain, access_token, shorturl, spd):
        """``shorturl`` adalah bagian sesudah ``/s/`` (angka 1 ikut)."""
        return self._call("GET", f"https://{domain}/openapi/api/shorturlinfo",
                          params={"access_tokens": access_token, "shorturl": shorturl,
                                  "root": 1, "spd": spd})

    def media_meta(self, domain, access_token, uk, shareid, fid, sekey):
        return self._call("GET", f"https://{domain}/openapi/share/mediameta",
                          params={"access_token": access_token, "clienttype": 0, "uk": uk,
                                  "shareid": shareid, "fid": fid, "sekey": sekey})

    def share_download(self, domain, access_token, shareid, fid, uk, sekey):
        return self._call("GET", f"https://{domain}/openapi/share/download",
                          params={"access_token": access_token, "shareid": shareid,
                                  "fid_list": json.dumps([fid]), "uk": uk, "sekey": sekey})

    def open_download(self, dlink, timeout):
        # Transport nyata memvalidasi URL ini sebagai HTTPS publik sebelum koneksi.
        return self.transport.open_stream(dlink, timeout)
