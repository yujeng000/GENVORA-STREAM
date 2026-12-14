#!/usr/bin/env python3
"""Mesin transkripsi lokal GenVora-Stream (HTTP, hanya loopback).

  GET  /health      -> {"status","engine","model","loaded","audio_root"}
  POST /transcribe  -> NDJSON: {"type":"progress","value":0..1} ... lalu {"type":"result","data":{...}}
                       atau {"type":"error","message":...}. Menutup koneksi = membatalkan.

Keamanan: hanya bind ke loopback, header Host (bila ada) wajib loopback, POST wajib JSON,
koneksi/antrean job dibatasi, soket ber-timeout; audio_path wajib berada di dalam
--audio-root (setelah resolve symlink). audio_root di /health memang dibutuhkan backend
untuk memastikan mesin dan backend memakai folder audio yang sama.
"""
import argparse
import ipaddress
import json
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MAX_BODY = 64 * 1024
# Batas sumber daya (v0.7): backend maksimal 8 job serentak (GENVORA_JOB_CONCURRENCY),
# jadi 16 slot job (1 berjalan + antre) dan 32 koneksi tidak mengganggu pemakaian wajar,
# tetapi antrean/thread tidak bisa tumbuh tanpa batas. Health tidak memakai slot job.
MAX_CONNECTIONS = 32
MAX_JOBS = 16
SOCKET_TIMEOUT = 30  # detik per operasi baca/tulis soket (bukan batas lama transkripsi)
LANG_RE = re.compile(r"^[a-z]{2,3}(-[a-z0-9]{2,8})?$")
_GPU_LOCK = threading.Lock()  # satu transkripsi pada satu waktu


def is_loopback(host: str) -> bool:
    if host.lower() in ("localhost", "localhost."):
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def host_allowed(value) -> bool:
    """Header Host, bila ada, wajib loopback/localhost (menolak DNS rebinding).

    Absen diizinkan: klien HTTP/1.0 lama dan test tidak selalu mengirimnya, dan
    browser (sumber rebinding) selalu mengirim Host. Port, bila ada, wajib angka sah.
    """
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
        host = v  # tanpa port, atau IPv6 polos (mis. ::1)
    if port is not None and not 0 <= int(port) <= 65535:
        return False
    return is_loopback(host)


def is_json_content_type(value) -> bool:
    return (value or "").split(";", 1)[0].strip().lower() == "application/json"


class BoundedThreadingHTTPServer(ThreadingHTTPServer):
    """ThreadingHTTPServer dengan jumlah koneksi serentak dibatasi (503 bila penuh),
    agar banjir koneksi lokal tidak menumbuhkan thread tanpa batas."""

    daemon_threads = True
    request_queue_size = 32

    def __init__(self, *args, **kwargs):
        self._connections = threading.BoundedSemaphore(MAX_CONNECTIONS)
        super().__init__(*args, **kwargs)

    def process_request(self, request, client_address):
        if not self._connections.acquire(blocking=False):
            body = b'{"error": "terlalu banyak koneksi"}'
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
    protocol_version = "HTTP/1.0"  # akhir respons ditandai penutupan koneksi (mudah dibaca klien Rust)
    server_version = "GenVoraEngine/0.3"
    timeout = SOCKET_TIMEOUT

    def log_message(self, fmt, *args):
        sys.stderr.write("[engine] " + (fmt % args) + "\n")

    # ---- util ----
    def _json(self, status: int, obj) -> None:
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _error(self, status: int, message: str) -> None:
        self._json(status, {"error": message})

    def _line(self, obj) -> bool:
        """Kirim satu baris NDJSON. False bila klien sudah memutus koneksi."""
        try:
            self.wfile.write(json.dumps(obj, ensure_ascii=False).encode() + b"\n")
            self.wfile.flush()
            return True
        except (BrokenPipeError, ConnectionResetError, OSError):
            return False

    def _host_ok(self) -> bool:
        values = self.headers.get_all("Host", [])
        return len(values) <= 1 and host_allowed(values[0] if values else None)

    # ---- rute ----
    def do_GET(self):
        if not self._host_ok():
            return self._error(403, "Host tidak diizinkan")
        if self.path != "/health":
            return self._error(404, "tidak ditemukan")
        t = self.server.transcriber
        self._json(200, {
            "status": "ok", "engine": t.name, "model": t.model_name,
            "loaded": bool(t.loaded), "audio_root": str(self.server.audio_root),
        })

    def do_POST(self):
        if not self._host_ok():
            return self._error(403, "Host tidak diizinkan")
        if self.path != "/transcribe":
            return self._error(404, "tidak ditemukan")
        if not is_json_content_type(self.headers.get("Content-Type")):
            return self._error(415, "Content-Type harus application/json")
        try:
            length = int(self.headers.get("Content-Length", ""))
        except ValueError:
            return self._error(411, "Content-Length wajib ada")
        if length < 0 or length > MAX_BODY:
            return self._error(413, "Permintaan terlalu besar")
        try:
            req = json.loads(self.rfile.read(length) or b"{}")
        except (json.JSONDecodeError, UnicodeDecodeError):
            return self._error(400, "JSON tidak valid")
        if not isinstance(req, dict) or not isinstance(req.get("audio_path"), str):
            return self._error(400, "audio_path wajib berupa teks")

        language = req.get("language")
        if language is not None and (not isinstance(language, str) or not LANG_RE.match(language)):
            return self._error(400, "kode bahasa tidak valid")

        try:
            path = Path(req["audio_path"]).resolve(strict=True)
        except (OSError, RuntimeError):
            return self._error(404, "file audio tidak ditemukan")
        root = self.server.audio_root
        if root != path and root not in path.parents:
            return self._error(400, "audio_path di luar folder audio yang diizinkan")
        if not path.is_file():
            return self._error(400, "audio_path bukan file")

        if not self.server.job_slots.acquire(blocking=False):
            return self._error(503, "mesin sibuk: antrean transkripsi penuh")
        try:
            with _GPU_LOCK:
                self._run(path, language)
        finally:
            self.server.job_slots.release()

    def _run(self, path: Path, language):
        t = self.server.transcriber
        self.send_response(200)
        self.send_header("Content-Type", "application/x-ndjson")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        segments = None
        try:
            meta, segments = t.transcribe(str(path), language)
            duration = meta.get("duration") or 0.0
            out = []
            for start, end, text in segments:
                out.append({"start": start, "end": end, "text": text.strip()})
                value = min(0.99, end / duration) if duration > 0 else 0.0
                if not self._line({"type": "progress", "value": round(value, 4)}):
                    return  # klien memutus koneksi = dibatalkan; finally menutup generator
            self._line({"type": "result", "data": {**meta, "engine": t.name, "model": t.model_name, "segments": out}})
        except Exception as e:  # noqa: BLE001 - detail ke log, pesan ringkas ke klien
            sys.stderr.write(f"[engine] transkripsi gagal: {e!r}\n")
            self._line({"type": "error", "message": f"Transkripsi gagal: {type(e).__name__}"})
        finally:
            close = getattr(segments, "close", None)
            if close:
                close()


def make_server(transcriber, audio_root, host="127.0.0.1", port=8765) -> ThreadingHTTPServer:
    if not is_loopback(host):
        raise ValueError("mesin hanya boleh bind ke loopback (127.0.0.1 / ::1 / localhost)")
    root = Path(audio_root).resolve()
    root.mkdir(parents=True, exist_ok=True)
    srv = BoundedThreadingHTTPServer((host, port), Handler)
    srv.job_slots = threading.BoundedSemaphore(MAX_JOBS)
    srv.transcriber = transcriber
    srv.audio_root = root
    return srv


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--audio-root", required=True, help="folder audio sementara; HARUS sama dengan <storage>/audio milik backend")
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8765)
    p.add_argument("--model", default="small", help="tiny/base/small/medium/large-v3 atau path model lokal")
    p.add_argument("--model-dir", default=None, help="folder cache model (mis. ../../models/whisper)")
    p.add_argument("--device", default="auto", help="auto/cpu/cuda")
    p.add_argument("--compute-type", default="auto", help="auto/int8/float16/...")
    p.add_argument("--backend", default="faster-whisper", choices=["faster-whisper", "whisper.cpp"])
    p.add_argument("--whispercpp-bin", default="whisper-cli")
    p.add_argument("--vad-model", default=None, help="model VAD ggml (opsional, whisper.cpp)")
    p.add_argument("--threads", type=int, default=None, help="jumlah thread (whisper.cpp)")
    p.add_argument("--fake", action="store_true", help="mesin palsu untuk uji/demo tanpa model")
    p.add_argument("--fake-delay", type=float, default=0.0)
    a = p.parse_args(argv)

    if a.fake:
        from transcriber import FakeTranscriber
        t = FakeTranscriber(delay=a.fake_delay)
    elif a.backend == "whisper.cpp":
        from transcriber import WhisperCppTranscriber
        t = WhisperCppTranscriber(a.whispercpp_bin, a.model, a.vad_model, a.threads)
    else:
        from transcriber import FasterWhisperTranscriber
        print(f"[engine] memuat model '{a.model}' (unduhan pertama bisa lama)...", file=sys.stderr)
        t = FasterWhisperTranscriber(a.model, a.device, a.compute_type, a.model_dir)
    try:
        srv = make_server(t, a.audio_root, a.host, a.port)
    except ValueError as e:
        print(f"[engine] {e}", file=sys.stderr)
        return 2
    print(f"[engine] siap di http://{a.host}:{a.port} (engine={t.name}, model={t.model_name}, audio_root={srv.audio_root})", file=sys.stderr)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
