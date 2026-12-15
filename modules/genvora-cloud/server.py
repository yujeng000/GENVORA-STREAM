#!/usr/bin/env python3
"""GenVora-Cloud: worker HTTP loopback protokol provider cloud v1.

Dijalankan operator (``scripts/cloud.sh``), persis pola worker Whisper dan
NLLB: Core tidak men-spawn modul, jadi crash modul tidak menjatuhkan Core.
Kontrak lengkap di ``PROTOCOL.md``.

Keamanan: hanya bind loopback, header Host (bila ada) wajib loopback, POST
wajib JSON berbatas, koneksi dan unduhan serentak dibatasi, soket
ber-timeout. Bila ``GENVORA_CLOUD_TOKEN`` diset, setiap permintaan wajib
membawa ``Authorization: Bearer <token lokal itu>``; token itu rahasia
lokal Core<->modul, bukan kunci TeraBox. Log tidak memuat URL, kode
ekstraksi, kredensial, atau token.
"""
import argparse
import hmac
import ipaddress
import json
import os
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from genvora_cloud.protocol import CloudError, require_id  # noqa: E402
from genvora_cloud.service import CloudService  # noqa: E402

MAX_BODY = 64 * 1024
MAX_CONNECTIONS = 32
MAX_DOWNLOADS = 4
SOCKET_TIMEOUT = 30
_ITEM_RE = re.compile(r"^/v1/items/([^/]+)$")
_DOWNLOAD_RE = re.compile(r"^/v1/items/([^/]+)/download$")
_OPERATION_RE = re.compile(r"^/v1/operations/([^/]+)$")
_CANCEL_RE = re.compile(r"^/v1/operations/([^/]+)/cancel$")
_ASSISTED_RE = re.compile(r"^/v1/assisted/sessions/([^/]+)$")
_ASSISTED_ACTION_RE = re.compile(r"^/v1/assisted/sessions/([^/]+)/(cancel|claim|complete|abort)$")


def is_loopback(host):
    if host.lower() in ("localhost", "localhost."):
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def host_allowed(value):
    """Header Host, bila ada, wajib loopback/localhost (menolak DNS rebinding)."""
    if value is None:
        return True
    v = value.strip()
    if not v or any(c in v for c in " \t/@\\,"):
        return False
    port = None
    if v.startswith("["):
        m = re.fullmatch(r"\[([^\]]+)\](?::(\d{1,5}))?", v)
        if not m:
            return False
        host, port = m.groups()
    elif v.count(":") == 1:
        host, port = v.rsplit(":", 1)
        if not port.isdigit():
            return False
    else:
        host = v
    if port is not None and not 0 <= int(port) <= 65535:
        return False
    return is_loopback(host)


class BoundedThreadingHTTPServer(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 32

    def __init__(self, *args, **kwargs):
        self._connections = threading.BoundedSemaphore(MAX_CONNECTIONS)
        super().__init__(*args, **kwargs)

    def process_request(self, request, client_address):
        if not self._connections.acquire(blocking=False):
            body = b'{"error": {"code": "busy", "message": "Modul sibuk", "retryable": true}}'
            try:
                request.sendall(b"HTTP/1.0 503 Service Unavailable\r\nContent-Type: application/json\r\n"
                                b"Content-Length: %d\r\nConnection: close\r\n\r\n" % len(body) + body)
            except OSError:
                pass
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except BaseException:
            self._connections.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._connections.release()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    server_version = "GenVoraCloud/1.0.0"
    timeout = SOCKET_TIMEOUT

    def log_message(self, fmt, *args):
        pass  # path bisa memuat id item; log modul ditulis layanan sendiri

    @property
    def service(self):
        return self.server.service

    def _json(self, status, obj):
        body = json.dumps(obj, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _line(self, obj):
        try:
            self.wfile.write(json.dumps(obj, ensure_ascii=False).encode() + b"\n")
            self.wfile.flush()
            return True
        except OSError:
            return False

    def _guard(self):
        hosts = self.headers.get_all("Host", [])
        if len(hosts) > 1 or not host_allowed(hosts[0] if hosts else None):
            raise CloudError("invalid_request", "Host tidak diizinkan")
        token = self.server.local_token
        if token:
            given = self.headers.get("Authorization", "")
            if not hmac.compare_digest(given, f"Bearer {token}"):
                raise CloudError("auth_required", "Token lokal modul tidak cocok")

    def _body(self):
        if (self.headers.get("Content-Type") or "").split(";", 1)[0].strip().lower() != "application/json":
            raise CloudError("invalid_request", "Content-Type harus application/json")
        try:
            length = int(self.headers.get("Content-Length", ""))
        except ValueError:
            raise CloudError("invalid_request", "Content-Length wajib ada")
        if length < 0 or length > MAX_BODY:
            raise CloudError("too_large", "Permintaan terlalu besar")
        try:
            obj = json.loads(self.rfile.read(length) or b"{}")
        except (json.JSONDecodeError, UnicodeDecodeError):
            raise CloudError("invalid_request", "JSON tidak valid")
        if not isinstance(obj, dict):
            raise CloudError("invalid_request", "Body harus objek JSON")
        return obj

    def do_GET(self):
        try:
            self._guard()
            if self.path == "/health":
                return self._json(200, self.service.health())
            if self.path == "/v1/capabilities":
                return self._json(200, self.service.capabilities())
            if self.path == "/v1/auth/status":
                return self._json(200, self.service.auth.status())
            match = _ITEM_RE.match(self.path)
            if match:
                return self._json(200, self.service.item(require_id(match.group(1), "item_id")))
            match = _OPERATION_RE.match(self.path)
            if match:
                return self._json(200, self.service.downloads.status(require_id(match.group(1), "operation_id")))
            match = _ASSISTED_RE.match(self.path)
            if match:
                return self._json(200, self.service.assisted.get(require_id(match.group(1), "session_id")))
            raise CloudError("not_found_or_expired", "Tidak ditemukan")
        except CloudError as e:
            self._json(e.status, e.payload())
        except Exception:  # noqa: BLE001 - detail tidak dibocorkan ke klien
            self.service.data.log("kesalahan internal modul pada GET")
            e = CloudError("unavailable", "Modul mengalami kesalahan internal.", retryable=True)
            self._json(e.status, e.payload())

    def do_POST(self):
        try:
            self._guard()
            body = self._body()
            if self.path == "/v1/auth/logout":
                return self._json(200, self.service.auth.logout())
            if self.path == "/v1/auth/device/start":
                return self._json(200, self.service.auth.start_device_login())
            if self.path == "/v1/auth/device/poll":
                return self._json(200, self.service.auth.poll_device_login())
            if self.path == "/v1/resolve":
                return self._json(200, self.service.resolver.resolve(body.get("url"), body.get("extraction_code")))
            if self.path == "/v1/assisted/sessions":
                return self._json(200, self.service.assisted.start(
                    body.get("url"), body.get("max_bytes"), body.get("max_duration_secs")))
            match = _ASSISTED_ACTION_RE.match(self.path)
            if match:
                session_id = require_id(match.group(1), "session_id")
                action = match.group(2)
                if action == "cancel":
                    return self._json(200, self.service.assisted.cancel(session_id))
                operation_id = require_id(body.get("operation_id"), "operation_id")
                if action == "claim":
                    candidate_id = require_id(body.get("candidate_id"), "candidate_id")
                    return self._ndjson(lambda on_progress: self.service.assisted.claim(
                        session_id, candidate_id, operation_id, body.get("max_bytes"), on_progress))
                if action == "complete":
                    return self._json(200, self.service.assisted.complete(session_id, operation_id))
                return self._json(200, self.service.assisted.abort(session_id, operation_id))
            match = _CANCEL_RE.match(self.path)
            if match:
                return self._json(200, self.service.downloads.cancel(require_id(match.group(1), "operation_id")))
            match = _DOWNLOAD_RE.match(self.path)
            if match:
                return self._download(require_id(match.group(1), "item_id"), body)
            raise CloudError("not_found_or_expired", "Tidak ditemukan")
        except CloudError as e:
            self._json(e.status, e.payload())
        except Exception:  # noqa: BLE001
            self.service.data.log("kesalahan internal modul pada POST")
            e = CloudError("unavailable", "Modul mengalami kesalahan internal.", retryable=True)
            self._json(e.status, e.payload())

    def _download(self, item_id, body):
        operation_id = require_id(body.get("operation_id"), "operation_id")
        return self._ndjson(lambda on_progress: self.service.downloads.download(
            item_id, operation_id, body.get("max_bytes"), on_progress))

    def _ndjson(self, produce):
        """Satu operasi berkas berbatas: progres NDJSON lalu hasil/error."""
        if not self.server.download_slots.acquire(blocking=False):
            raise CloudError("busy", "Modul sibuk: terlalu banyak unduhan.", retryable=True)
        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/x-ndjson")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            try:
                result = produce(
                    lambda value: self._line({"type": "progress", "value": round(value, 4)}))
                self._line({"type": "result", "data": result})
            except CloudError as e:
                self._line({"type": "error", **e.payload()})
            except Exception:  # noqa: BLE001
                self.service.data.log("kesalahan internal modul pada unduhan")
                e = CloudError("unavailable", "Modul mengalami kesalahan internal.", retryable=True)
                self._line({"type": "error", **e.payload()})
        finally:
            self.server.download_slots.release()


def make_server(service, host="127.0.0.1", port=8780, local_token=None):
    if not is_loopback(host):
        raise ValueError("modul hanya boleh bind ke loopback (127.0.0.1 / ::1 / localhost)")
    srv = BoundedThreadingHTTPServer((host, port), Handler)
    srv.service = service
    srv.local_token = local_token or None
    srv.download_slots = threading.BoundedSemaphore(MAX_DOWNLOADS)
    return srv


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--data-root", required=True,
                   help="direktori data modul; HARUS <storage>/modules/genvora-cloud/data milik backend")
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8780)
    a = p.parse_args(argv)
    service = CloudService(a.data_root)
    try:
        srv = make_server(service, a.host, a.port, os.environ.get("GENVORA_CLOUD_TOKEN") or None)
    except ValueError as e:
        print(f"[cloud] {e}", file=sys.stderr)
        return 2
    state = service.auth.status()["state"]
    assisted = service.assisted.capabilities()
    assisted_state = assisted["downloads_dir"] if assisted["assisted_download"] else "nonaktif"
    print(f"[cloud] GenVora-Cloud {service.manifest['version']} siap di http://{a.host}:{a.port} "
          f"(auth={state}, unduhan_terbantu={assisted_state}, data_root={service.data.root})",
          file=sys.stderr)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
