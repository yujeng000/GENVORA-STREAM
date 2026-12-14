#!/usr/bin/env python3
"""Worker terjemahan NLLB-200 (Meta, distilled 600M) via Transformers/PyTorch, HTTP lokal (hanya 127.0.0.1).

Protokol meniru subset LibreTranslate agar backend memakai adapter yang sama:
  GET  /health      -> {"status":"ok","model":...}
  GET  /languages   -> [{"code":"id","name":"Indonesian"}, ...]
  POST /translate   {"q":["teks",...]|"teks","source":"en","target":"id"} -> {"translatedText":[...]}
NLLB tidak mendeteksi bahasa sumber: "source" wajib berupa kode bahasa (backend mengisinya dari transkrip).
Lisensi model: CC-BY-NC 4.0 (non-komersial). Model diunduh dari Hugging Face saat pertama dipakai (~2,5 GB).
"""
import argparse
import ipaddress
import json
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

# kode aplikasi -> (nama, kode FLORES-200 untuk NLLB); samakan dengan core/src/translation/lang.rs
LANGS = {
    "id": ("Indonesian", "ind_Latn"), "en": ("English", "eng_Latn"), "ms": ("Malay", "zsm_Latn"),
    "ja": ("Japanese", "jpn_Jpan"), "ko": ("Korean", "kor_Hang"), "zh": ("Chinese", "zho_Hans"),
    "es": ("Spanish", "spa_Latn"), "fr": ("French", "fra_Latn"), "de": ("German", "deu_Latn"),
    "ar": ("Arabic", "arb_Arab"), "pt": ("Portuguese", "por_Latn"), "ru": ("Russian", "rus_Cyrl"),
    "hi": ("Hindi", "hin_Deva"), "th": ("Thai", "tha_Thai"), "vi": ("Vietnamese", "vie_Latn"),
    "tr": ("Turkish", "tur_Latn"), "it": ("Italian", "ita_Latn"), "nl": ("Dutch", "nld_Latn"),
    "pl": ("Polish", "pol_Latn"), "uk": ("Ukrainian", "ukr_Cyrl"),
}
MAX_BODY = 1024 * 1024
MAX_TEXTS = 64
MAX_CHARS = 4000
# Batas sumber daya (v0.7): backend maksimal 8 job serentak, jadi 16 slot job
# (1 berjalan + antre) dan 32 koneksi tidak mengganggu pemakaian wajar, tetapi
# antrean/thread tidak tumbuh tanpa batas. Health tidak memakai slot job.
MAX_CONNECTIONS = 32
MAX_JOBS = 16
SOCKET_TIMEOUT = 30  # detik per operasi baca/tulis soket (bukan batas lama terjemahan)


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


def primary(code):
    return str(code or "").strip().replace("_", "-").split("-")[0].lower()


class NllbTranslator:
    """Memuat model sekali; satu terjemahan pada satu waktu (CPU)."""
    name = "nllb-200-distilled-600M"

    def __init__(self, model="facebook/nllb-200-distilled-600M", threads=None):
        import torch
        from transformers import AutoModelForSeq2SeqLM, AutoTokenizer
        if threads:
            torch.set_num_threads(threads)
        self.torch = torch
        self.tok = AutoTokenizer.from_pretrained(model)
        self.model = AutoModelForSeq2SeqLM.from_pretrained(model).eval()

    def translate(self, texts, src, tgt):
        self.tok.src_lang = LANGS[src][1]
        enc = self.tok(texts, return_tensors="pt", padding=True, truncation=True, max_length=256)
        with self.torch.no_grad():
            out = self.model.generate(
                **enc,
                forced_bos_token_id=self.tok.convert_tokens_to_ids(LANGS[tgt][1]),
                num_beams=4,
                max_new_tokens=256,
            )
        return [s.strip() for s in self.tok.batch_decode(out, skip_special_tokens=True)]


class FakeTranslator:
    """Untuk uji alur tanpa model: BUKAN terjemahan nyata."""
    name = "fake"

    def translate(self, texts, src, tgt):
        return [f"[{tgt}] {t}" for t in texts]


def make_handler(translator):
    lock = threading.Lock()

    class H(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.0"  # tanpa chunked encoding
        timeout = SOCKET_TIMEOUT

        def log_message(self, fmt, *args):
            print("[nllb]", fmt % args, flush=True)

        def _send(self, status, obj):
            body = json.dumps(obj, ensure_ascii=False).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _host_ok(self) -> bool:
            values = self.headers.get_all("Host", [])
            return len(values) <= 1 and host_allowed(values[0] if values else None)

        def do_GET(self):
            if not self._host_ok():
                return self._send(403, {"error": "Host tidak diizinkan"})
            if self.path == "/health":
                self._send(200, {"status": "ok", "model": translator.name})
            elif self.path == "/languages":
                self._send(200, [{"code": c, "name": n[0]} for c, n in LANGS.items()])
            else:
                self._send(404, {"error": "tidak ditemukan"})

        def do_POST(self):
            if not self._host_ok():
                return self._send(403, {"error": "Host tidak diizinkan"})
            if self.path != "/translate":
                return self._send(404, {"error": "tidak ditemukan"})
            if not is_json_content_type(self.headers.get("Content-Type")):
                return self._send(415, {"error": "Content-Type harus application/json"})
            try:
                n = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                return self._send(400, {"error": "Content-Length tidak valid"})
            if n <= 0 or n > MAX_BODY:
                return self._send(413 if n > MAX_BODY else 400, {"error": "ukuran permintaan tidak valid"})
            try:
                req = json.loads(self.rfile.read(n))
            except ValueError:
                return self._send(400, {"error": "bukan JSON"})
            if not isinstance(req, dict):
                return self._send(400, {"error": "JSON harus berupa objek"})
            q = req.get("q")
            texts = [q] if isinstance(q, str) else q
            if not isinstance(texts, list) or not texts or len(texts) > MAX_TEXTS or not all(isinstance(t, str) for t in texts):
                return self._send(400, {"error": f"q harus teks atau daftar 1-{MAX_TEXTS} teks"})
            if any(len(t) > MAX_CHARS for t in texts):
                return self._send(400, {"error": f"teks maksimal {MAX_CHARS} karakter"})
            src, tgt = primary(req.get("source")), primary(req.get("target"))
            if req.get("source") in (None, "", "auto"):
                return self._send(400, {"error": "source wajib berupa kode bahasa; NLLB tidak mendeteksi bahasa otomatis"})
            if src not in LANGS or tgt not in LANGS:
                return self._send(400, {"error": f"bahasa tidak didukung: {src if src not in LANGS else tgt}"})
            if not self.server.job_slots.acquire(blocking=False):
                return self._send(503, {"error": "worker sibuk: antrean terjemahan penuh"})
            try:
                with lock:
                    try:
                        out = translator.translate(texts, src, tgt)
                    except Exception as e:  # pesan internal tidak dibocorkan ke klien
                        print("[nllb] gagal:", repr(e), flush=True)
                        return self._send(500, {"error": "terjemahan gagal"})
            finally:
                self.server.job_slots.release()
            self._send(200, {"translatedText": out})

    return H


def serve(translator, port, host="127.0.0.1"):
    if host != "127.0.0.1":
        raise SystemExit("worker hanya boleh bind ke 127.0.0.1")
    srv = BoundedThreadingHTTPServer((host, port), make_handler(translator))
    srv.job_slots = threading.BoundedSemaphore(MAX_JOBS)
    return srv


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--port", type=int, default=8082)
    p.add_argument("--model", default="facebook/nllb-200-distilled-600M")
    p.add_argument("--threads", type=int, default=None)
    p.add_argument("--fake", action="store_true", help="tanpa model (hanya uji alur)")
    a = p.parse_args()
    t = FakeTranslator() if a.fake else NllbTranslator(a.model, a.threads)
    srv = serve(t, a.port)
    print(f"[nllb] siap di http://127.0.0.1:{a.port} (model: {t.name})", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
