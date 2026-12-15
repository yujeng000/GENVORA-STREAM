"""Pengenalan tautan TeraBox dan metadata lewat API resmi.

Satu-satunya bentuk tautan yang eksplisit terdokumentasi resmi adalah
``https://www.terabox.com/s/1xxx`` dan ``https://www.terabox.com/s/1-xxx``
(dokumentasi Open Platform, diakses 15 Desember 2026). Batas charset,
panjang, query, fragmen, port, dan garis miring akhir di validator ini
adalah keputusan defensif produk, **bukan spesifikasi resmi**. Domain
mirror dan bentuk ``/sharing/link?surl=...`` tidak diterima karena tidak
terbukti resmi. URL pengguna tidak pernah di-fetch.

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


def parse_share_link(url):
    """Kembalikan bagian sesudah ``/s/`` (angka 1 ikut), atau tolak."""
    if not isinstance(url, str) or len(url) > 512:
        raise CloudError("invalid_link", "Tautan tidak valid.")
    parts = urllib.parse.urlsplit(url.strip())
    try:
        port = parts.port  # ValueError untuk port tidak valid/di luar rentang
    except ValueError:
        raise CloudError("invalid_link", "Tautan tidak valid.")
    if (parts.scheme != "https" or (parts.hostname or "") != "www.terabox.com"
            or parts.username or parts.password or port or parts.query or parts.fragment):
        raise CloudError(
            "invalid_link",
            "Hanya tautan berbagi resmi https://www.terabox.com/s/1... yang didukung.")
    match = _PATH_RE.match(parts.path)
    if not match:
        raise CloudError(
            "invalid_link",
            "Hanya tautan berbagi resmi https://www.terabox.com/s/1... yang didukung.")
    return match.group(1)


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
