"""Unduhan sementara yang diizinkan, dengan pembatalan dan pembersihan.

Streaming langsung tidak diimplementasikan pada v0.10: M3U8 resmi memang
terdokumentasi, tetapi tanpa kredensial resmi jalur relay Core untuknya
tidak bisa dibuktikan nyata, dan unduhan sementara ke Pustaka adalah yang
memberi FFmpeg/Whisper/terjemahan/dubbing yang sudah ada. Capabilities
menyatakan ``stream: false`` apa adanya. HTTP Range tidak terdokumentasi
resmi, jadi unduhan terputus tidak dilanjutkan dari tengah.

``dlink`` dari layanan tidak pernah dikirim ke Core atau frontend dan tidak
dicatat: modul mengunduhnya sendiri ke ``tmp/`` lalu Core menerima hanya
path relatif, yang tetap divalidasi ulang Core (kurungan path, ukuran
nyata, FFprobe).
"""
import threading

from .protocol import CloudError, as_int
from .recovery import DOWNLOAD_SOCKET_TIMEOUT_SECS

CHUNK_BYTES = 256 * 1024
MAX_OPERATIONS = 64


class Downloads:
    def __init__(self, data, auth, client, resolver):
        self.data = data
        self.auth = auth
        self.client = client
        self.resolver = resolver
        self._lock = threading.Lock()
        self._operations = {}

    def status(self, operation_id):
        with self._lock:
            op = self._operations.get(operation_id)
            if op is None:
                raise CloudError("not_found_or_expired", "Operasi tidak dikenal.")
            return {"operation_id": operation_id, "state": op["state"], "progress": op["progress"]}

    def cancel(self, operation_id):
        with self._lock:
            op = self._operations.get(operation_id)
            if op is None:
                raise CloudError("not_found_or_expired", "Operasi tidak dikenal.")
            op["cancel"].set()
            return {"operation_id": operation_id, "state": op["state"], "progress": op["progress"]}

    def _register(self, operation_id):
        with self._lock:
            if self._operations.get(operation_id, {}).get("state") == "running":
                raise CloudError("busy", "Operasi ini sedang berjalan.")
            while len(self._operations) >= MAX_OPERATIONS:
                done = [k for k, v in self._operations.items() if v["state"] != "running"]
                if not done:
                    raise CloudError("busy", "Modul sibuk: terlalu banyak unduhan.")
                self._operations.pop(done[0])
            op = {"state": "running", "progress": 0.0, "cancel": threading.Event()}
            self._operations[operation_id] = op
            return op

    def download(self, item_id, operation_id, max_bytes, on_progress):
        """Unduh item ke tmp/. ``on_progress`` False berarti klien memutus."""
        item = self.resolver.get(item_id)
        if not isinstance(max_bytes, int) or isinstance(max_bytes, bool) or max_bytes <= 0:
            raise CloudError("invalid_request", "max_bytes tidak valid")
        if item["size_bytes"] > max_bytes:
            raise CloudError("too_large", "Berkas melebihi batas ukuran GenVora.")
        op = self._register(operation_id)
        target = self.data.tmp / f"{operation_id}.part"
        try:
            dlink = self._dlink(item)
            size = self._fetch(dlink, target, item["size_bytes"], max_bytes, op, on_progress)
        except BaseException as e:
            op["state"] = "cancelled" if isinstance(e, CloudError) and e.code == "cancelled" else "failed"
            _remove(target)
            raise
        op["state"] = "succeeded"
        op["progress"] = 1.0
        self.data.log("unduhan sementara selesai")
        return {"relative_path": target.name, "size_bytes": size, "display_name": item["title"]}

    def _dlink(self, item):
        token = self.auth.access_token()
        domain = self.auth.api_domain(token)
        info = self.client.share_download(domain, token, item["shareid"], item["fs_id"],
                                          item["uk"], item["sekey"])
        entries = info.get("list") if isinstance(info.get("list"), list) else []
        for entry in entries:
            if not isinstance(entry, dict):
                continue
            # Tabel dokumen menulis list.fid_id, contohnya fs_id; terima keduanya.
            fid = as_int(entry.get("fs_id"), as_int(entry.get("fid_id")))
            if fid == item["fs_id"] and isinstance(entry.get("dlink"), str) and entry["dlink"]:
                return entry["dlink"]
        raise CloudError("invalid_response", "Layanan tidak mengembalikan alamat unduhan berkas ini.")

    def _fetch(self, dlink, target, expected, max_bytes, op, on_progress):
        resp = self.client.open_download(dlink, DOWNLOAD_SOCKET_TIMEOUT_SECS)
        try:
            if getattr(resp, "status", 200) >= 400:
                raise CloudError("unavailable", "Alamat unduhan layanan menolak permintaan.", retryable=True)
            done = 0
            with open(target, "wb") as fh:
                while True:
                    if op["cancel"].is_set():
                        raise CloudError("cancelled", "Unduhan dibatalkan.")
                    try:
                        chunk = resp.read(CHUNK_BYTES)
                    except (TimeoutError, OSError):
                        raise CloudError("timeout", "Unduhan terputus atau timeout.", retryable=True)
                    if not chunk:
                        break
                    done += len(chunk)
                    if done > max_bytes:
                        raise CloudError("too_large", "Berkas melebihi batas ukuran GenVora.")
                    fh.write(chunk)
                    op["progress"] = min(0.99, done / expected) if expected else 0.0
                    if on_progress(op["progress"]) is False:
                        raise CloudError("cancelled", "Unduhan dibatalkan.")
            if done == 0:
                raise CloudError("invalid_response", "Layanan mengembalikan berkas kosong.")
            return done
        finally:
            close = getattr(resp, "close", None)
            if close:
                close()


def _remove(path):
    try:
        path.unlink()
    except OSError:
        pass
