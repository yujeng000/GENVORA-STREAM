#!/usr/bin/env python3
"""Mesin transkripsi lokal GenVora-Stream (HTTP, hanya loopback).

  GET  /health      -> {"status","engine","model","loaded","audio_root"}
  POST /transcribe  -> NDJSON: {"type":"progress","value":0..1} ... lalu {"type":"result","data":{...}}
                       atau {"type":"error","message":...}. Menutup koneksi = membatalkan.

Keamanan: hanya bind ke loopback; audio_path wajib berada di dalam --audio-root (setelah resolve symlink).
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
LANG_RE = re.compile(r"^[a-z]{2,3}(-[a-z0-9]{2,8})?$")
_GPU_LOCK = threading.Lock()  # satu transkripsi pada satu waktu


def is_loopback(host: str) -> bool:
    if host == "localhost":
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"  # akhir respons ditandai penutupan koneksi (mudah dibaca klien Rust)
    server_version = "GenVoraEngine/0.3"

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

    # ---- rute ----
    def do_GET(self):
        if self.path != "/health":
            return self._error(404, "tidak ditemukan")
        t = self.server.transcriber
        self._json(200, {
            "status": "ok", "engine": t.name, "model": t.model_name,
            "loaded": bool(t.loaded), "audio_root": str(self.server.audio_root),
        })

    def do_POST(self):
        if self.path != "/transcribe":
            return self._error(404, "tidak ditemukan")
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

        with _GPU_LOCK:
            self._run(path, language)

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
    srv = ThreadingHTTPServer((host, port), Handler)
    srv.daemon_threads = True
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
