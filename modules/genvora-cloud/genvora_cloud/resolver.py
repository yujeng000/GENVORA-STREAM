"""Pengenalan tautan TeraBox dan metadata lewat API resmi.

Satu-satunya bentuk tautan yang eksplisit terdokumentasi resmi adalah
``https://www.terabox.com/s/1xxx`` dan ``https://www.terabox.com/s/1-xxx``
(dokumentasi Open Platform, diakses 15 Desember 2026), dan jalur Open
Platform (``parse_share_link``) tetap hanya menerima host persis itu.
Batas charset, panjang, query, fragmen, port, dan garis miring akhir di
validator ini adalah keputusan defensif produk, **bukan spesifikasi
resmi**. Bentuk ``/sharing/link?surl=...`` tidak diterima di jalur mana pun.

Unduhan terbantu (``parse_assisted_share_link``) satu-satunya kelonggaran:
hostname berbagi persis pada ``ASSISTED_SHARE_HOSTS`` diterima secara
sintaktis saja. Selain ``www.terabox.com`` tidak ada host di daftar itu yang
terbukti atau diklaim resmi (batas buktinya di README modul). Modul tidak
pernah me-resolve DNS, menghubungi, atau membuka host berbagi itu; hanya
kode ``/s/1...`` yang lolos validasi diambil, lalu pemanggil membangun ulang
URL kanonis di ``www.terabox.com``. Kode yang tidak dikenal karena itu gagal
di situs resmi, dan kesetaraan kode nyata lintas domain belum terverifikasi.
URL pengguna tidak pernah di-fetch di jalur mana pun.

Item hasil resolve hanya hidup di memori modul dengan TTL: URL utuh, kode
ekstraksi, dan sesi tautan (BOXCLND) tidak ditulis ke disk, DB Core, atau
log. Restart modul membuat item kedaluwarsa dan pengguna resolve ulang.
"""
import re
import secrets
import threading
import time
import urllib.parse

from .protocol import CloudError, as_int
from .recovery import retry_idempotent

ITEM_TTL_SECS = 30 * 60
MAX_ITEMS = 64
# Defensif, bukan spesifikasi resmi: kode sesudah /s/1 boleh diawali tanda
# hubung (1-xxx), lalu huruf/angka/garis bawah/tanda hubung, total terbatas.
_PATH_RE = re.compile(r"^/s/(1-?[A-Za-z0-9][A-Za-z0-9_-]{0,120})$")
_EXTRACTION_RE = re.compile(r"^[0-9a-z]{4}$")  # dokumen: 4 karakter angka + huruf kecil


# Hostname persis, tanpa wildcard/akhiran/subdomain lain. Apex + www untuk
# tiap domain berbagi yang lolos audit teknis 15 Desember 2026 (README modul);
# hanya www.terabox.com yang resmi terdokumentasi.
ASSISTED_SHARE_HOSTS = frozenset({
    "terabox.com", "www.terabox.com",
    "terasharelink.com", "www.terasharelink.com",
    "1024terabox.com", "www.1024terabox.com",
    "1024tera.com", "www.1024tera.com",
    "teraboxapp.com", "www.teraboxapp.com",
    "terabox.app", "www.terabox.app",
    "teraboxshare.com", "www.teraboxshare.com",
    "terafileshare.com", "www.terafileshare.com",
    "terasharefile.com", "www.terasharefile.com",
    "freeterabox.com", "www.freeterabox.com",
    "teraboxlink.com", "www.teraboxlink.com",
})
_OFFICIAL_MESSAGE = "Hanya tautan berbagi resmi https://www.terabox.com/s/1... yang didukung."
_ASSISTED_MESSAGE = (
    "Hanya tautan berbagi https /s/1... dari domain berbagi yang dikenali "
    "yang didukung; tautan itu akan dibuka di situs resmi.")


def _parse_share_link(url, allowed_hosts, error_message):
    if not isinstance(url, str) or len(url) > 512:
        raise CloudError("invalid_link", "Tautan tidak valid.")
    text = url.strip()
    # Pembatas diperiksa pada teksnya, bukan hasil parse: "?" dan "#" kosong
    # menghasilkan query/fragment kosong. Spasi/kontrol di dalam tautan juga
    # ditolak, karena urlsplit membuang tab dan baris baru diam-diam.
    if "?" in text or "#" in text or any(c.isspace() or ord(c) < 32 or ord(c) == 127 for c in text):
        raise CloudError("invalid_link", error_message)
    parts = urllib.parse.urlsplit(text)
    try:
        port = parts.port  # ValueError untuk port tidak valid/di luar rentang
    except ValueError:
        raise CloudError("invalid_link", "Tautan tidak valid.")
    # "is not None", bukan truthiness: username kosong ("https://@host/..."),
    # kata sandi kosong, dan port 0 semuanya harus ditolak. Netloc utuh juga
    # wajib persis hostname yang diizinkan, jadi port kosong ("host:"),
    # trailing dot, dan bentuk netloc lain tidak lolos.
    if (parts.scheme != "https" or parts.netloc.lower() not in allowed_hosts
            or (parts.hostname or "") not in allowed_hosts
            or parts.username is not None or parts.password is not None
            or port is not None or parts.query or parts.fragment):
        raise CloudError("invalid_link", error_message)
    match = _PATH_RE.match(parts.path)
    if not match:
        raise CloudError("invalid_link", error_message)
    return match.group(1)


def parse_share_link(url):
    """Open Platform: hanya host resmi terdokumentasi, ``www.terabox.com``.

    Kembalikan bagian sesudah ``/s/`` (angka 1 ikut), atau tolak.
    """
    return _parse_share_link(url, frozenset({"www.terabox.com"}), _OFFICIAL_MESSAGE)


def parse_assisted_share_link(url):
    """Unduhan terbantu: hostname berbagi persis pada allowlist, sintaktis saja.

    Host masukan tidak pernah dihubungi; yang dikembalikan hanya kode
    sesudah ``/s/`` (angka 1 ikut) untuk dikanonisasi pemanggil ke situs
    resmi. Pesan galat tidak menggemakan masukan.
    """
    return _parse_share_link(url, ASSISTED_SHARE_HOSTS, _ASSISTED_MESSAGE)


def validate_extraction_code(value):
    if not isinstance(value, str) or not _EXTRACTION_RE.match(value.strip()):
        raise CloudError(
            "invalid_request",
            "Kode ekstraksi wajib diisi: 4 karakter angka dan huruf kecil. "
            "Dokumentasi resmi menandainya wajib, jadi tautan tanpa kode belum didukung.")
    return value.strip()


class Resolver:
    def __init__(self, data, auth, client, clock=time.time):
        self.data = data
        self.auth = auth
        self.client = client
        self.clock = clock
        self._lock = threading.Lock()
        self._items = {}

    def resolve(self, url, extraction_code):
        shorturl = parse_share_link(url)
        pwd = validate_extraction_code(extraction_code)
        token = self.auth.access_token()
        domain = self.auth.api_domain(token)
        # Verify tidak di-retry: kode ekstraksi salah tidak boleh dicoba berulang.
        sekey = self.client.verify_share(domain, token, shorturl[1:], pwd)
        info = retry_idempotent(lambda: self.client.short_url_info(domain, token, shorturl, sekey))
        item = self._item_from_info(info, sekey)
        self._add_media_meta(domain, token, item)
        with self._lock:
            self._prune()
            self._items[item["item_id"]] = item
        self.data.log("tautan berhasil di-resolve menjadi satu item video")
        return public_item(item)

    def _item_from_info(self, info, sekey):
        entries = info.get("list")
        shareid, uk = as_int(info.get("shareid")), as_int(info.get("uk"))
        if not isinstance(entries, list) or shareid is None or uk is None:
            raise CloudError("invalid_response", "Metadata tautan dari layanan tidak lengkap.")
        if len(entries) != 1:
            raise CloudError(
                "unsupported",
                "Hanya tautan berisi tepat satu berkas video yang didukung tahap ini.")
        entry = entries[0] if isinstance(entries[0], dict) else {}
        fs_id, size = as_int(entry.get("fs_id")), as_int(entry.get("size"))
        name = entry.get("server_filename")
        if as_int(entry.get("isdir"), 1) != 0:
            raise CloudError("unsupported", "Tautan folder belum didukung.")
        # Kategori resmi: 1 = video. Isi berkas tetap divalidasi FFprobe di Core.
        if as_int(entry.get("category")) != 1:
            raise CloudError("unsupported", "Berkas pada tautan ini bukan video menurut layanan.")
        if fs_id is None or not size or size <= 0 or not isinstance(name, str) or not name.strip():
            raise CloudError("invalid_response", "Metadata tautan dari layanan tidak lengkap.")
        return {
            "item_id": secrets.token_urlsafe(24),
            "shareid": shareid, "uk": uk, "fs_id": fs_id, "sekey": sekey,
            "title": name.strip()[:200], "size_bytes": size,
            "duration_secs": None, "width": None, "height": None,
            "expires_at": int(self.clock()) + ITEM_TTL_SECS,
        }

    def _add_media_meta(self, domain, token, item):
        """Durasi/dimensi bila layanan memberikannya; kegagalan tidak fatal."""
        try:
            meta = self.client.media_meta(domain, token, item["uk"], item["shareid"],
                                          item["fs_id"], item["sekey"])
        except CloudError:
            return
        for field, key in (("duration_secs", "duration"), ("width", "width"), ("height", "height")):
            value = as_int(meta.get(key))
            item[field] = value if value and value > 0 else None

    def _prune(self):
        now = self.clock()
        self._items = {k: v for k, v in self._items.items() if v["expires_at"] > now}
        while len(self._items) >= MAX_ITEMS:
            self._items.pop(min(self._items, key=lambda k: self._items[k]["expires_at"]))

    def get(self, item_id):
        with self._lock:
            item = self._items.get(item_id)
            if item is None or item["expires_at"] <= self.clock():
                self._items.pop(item_id, None)
                raise CloudError(
                    "not_found_or_expired",
                    "Item sudah kedaluwarsa atau modul pernah dimulai ulang. Resolve tautannya lagi.")
            return dict(item)


def public_item(item):
    """Bentuk standar GenVora: tanpa shareid/uk/fs_id/sekey/URL apa pun."""
    return {
        "item_id": item["item_id"],
        "provider": "terabox",
        "metadata": {
            "title": item["title"],
            "size_bytes": item["size_bytes"],
            "duration_secs": item["duration_secs"],
            "width": item["width"],
            "height": item["height"],
            "media_kind": "video",
        },
        # Jujur: M3U8 resmi terdokumentasi tetapi jalur stream Core tidak
        # diimplementasikan pada v0.10 (lihat README modul).
        "can_stream": False,
        "can_download": True,
        "expires_at": item["expires_at"],
    }
