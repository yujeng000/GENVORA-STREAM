"""Test protokol mesin dengan FakeTranscriber (tanpa model). Jalankan: python3 -m unittest discover -s engines/whisper/tests"""
import http.client
import json
import os
import socket
import sys
import tempfile
import threading
import time
import unittest
import wave

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from server import make_server  # noqa: E402
from transcriber import FakeTranscriber  # noqa: E402


def write_wav(path, seconds, rate=16000):
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
        w.writeframes(b"\x00\x00" * int(rate * seconds))


class EngineTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "audio")
        os.makedirs(self.root)
        self.wav = os.path.join(self.root, "a.wav")
        write_wav(self.wav, 7)
        self.fake = FakeTranscriber()
        self.srv = make_server(self.fake, self.root, "127.0.0.1", 0)
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def tearDown(self):
        self.srv.shutdown(); self.srv.server_close(); self.tmp.cleanup()

    def post(self, body, raw=False):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        data = body if raw else json.dumps(body)
        c.request("POST", "/transcribe", body=data, headers={"Content-Type": "application/json"})
        r = c.getresponse()
        return r.status, r.read().decode()

    def events(self, body):
        status, text = self.post(body)
        return status, [json.loads(l) for l in text.splitlines() if l.strip()]

    def test_health(self):
        c = http.client.HTTPConnection("127.0.0.1", self.port)
        c.request("GET", "/health"); r = c.getresponse(); d = json.loads(r.read())
        self.assertEqual(r.status, 200)
        self.assertEqual((d["status"], d["engine"], d["loaded"]), ("ok", "fake", True))
        self.assertEqual(os.path.realpath(d["audio_root"]), os.path.realpath(self.root))

    def test_transcribe_streams_progress_then_result(self):
        status, ev = self.events({"audio_path": self.wav, "language": None})
        self.assertEqual(status, 200)
        progress = [e["value"] for e in ev if e["type"] == "progress"]
        self.assertEqual(len(progress), 3)  # 7 detik / 3 detik per segmen
        self.assertEqual(progress, sorted(progress))
        self.assertTrue(all(0 <= v <= 0.99 for v in progress))
        result = ev[-1]
        self.assertEqual(result["type"], "result")
        d = result["data"]
        self.assertEqual((d["language"], d["engine"], len(d["segments"])), ("en", "fake", 3))
        self.assertEqual(d["segments"][0], {"start": 0.0, "end": 3.0, "text": "Segmen uji 1"})
        self.assertAlmostEqual(d["duration"], 7.0, places=2)

    def test_language_is_passed_through(self):
        _, ev = self.events({"audio_path": self.wav, "language": "id"})
        self.assertEqual(ev[-1]["data"]["language"], "id")

    def test_rejects_paths_outside_audio_root(self):
        outside = os.path.join(self.tmp.name, "luar.wav"); write_wav(outside, 1)
        link = os.path.join(self.root, "tautan.wav"); os.symlink(outside, link)
        for p in ["/etc/passwd", outside, os.path.join(self.root, "..", "luar.wav"), link, self.root]:
            status, text = self.post({"audio_path": p})
            self.assertIn(status, (400, 404), f"{p} harus ditolak, dapat {status}")
            self.assertIn("error", json.loads(text))
        self.assertEqual(self.fake.started, 0, "transkriber tidak boleh dipanggil untuk path terlarang")

    def test_rejects_bad_requests(self):
        self.assertEqual(self.post("{bukan json", raw=True)[0], 400)
        self.assertEqual(self.post({"tanpa": "audio_path"})[0], 400)
        self.assertEqual(self.post({"audio_path": 123})[0], 400)
        self.assertEqual(self.post({"audio_path": self.wav, "language": "../x"})[0], 400)
        self.assertEqual(self.post({"audio_path": self.wav, "language": 5})[0], 400)
        self.assertEqual(self.post({"audio_path": os.path.join(self.root, "tidak-ada.wav")})[0], 404)
        self.assertEqual(self.post("x" * (70 * 1024), raw=True)[0], 413)

    def test_unknown_routes(self):
        c = http.client.HTTPConnection("127.0.0.1", self.port)
        c.request("GET", "/transcribe"); self.assertEqual(c.getresponse().status, 404)

    def test_engine_failure_is_reported_without_leaking_details(self):
        class Boom(FakeTranscriber):
            def transcribe(self, *a, **k):
                raise RuntimeError("/rahasia/jalur/internal gagal")
        self.srv.transcriber = Boom()
        status, ev = self.events({"audio_path": self.wav})
        self.assertEqual(status, 200)
        self.assertEqual(ev[-1]["type"], "error")
        self.assertNotIn("rahasia", ev[-1]["message"])
        # server tetap hidup
        self.srv.transcriber = self.fake
        self.assertEqual(self.events({"audio_path": self.wav})[1][-1]["type"], "result")

    def test_client_disconnect_stops_transcription(self):
        long_wav = os.path.join(self.root, "panjang.wav"); write_wav(long_wav, 60)
        slow = FakeTranscriber(delay=0.15, step=1.0)  # 60 segmen x 0,15 dtk
        self.srv.transcriber = slow
        body = json.dumps({"audio_path": long_wav}).encode()
        s = socket.create_connection(("127.0.0.1", self.port), timeout=10)
        s.sendall(b"POST /transcribe HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
        buf = b""
        while b'"progress"' not in buf:          # tunggu progres pertama
            buf += s.recv(4096)
        s.close()                                 # = pembatalan dari backend
        deadline = time.time() + 5
        while time.time() < deadline and slow.closed == 0:
            time.sleep(0.05)
        self.assertEqual(slow.closed, 1, "generator harus ditutup setelah klien memutus koneksi")
        self.assertEqual(slow.finished, 0, "transkripsi tidak boleh dilanjutkan sampai selesai")

    def test_refuses_non_loopback_bind(self):
        for host in ["0.0.0.0", "192.168.1.10", "example.com", ""]:
            with self.assertRaises(ValueError):
                make_server(self.fake, self.root, host, 0)


if __name__ == "__main__":
    unittest.main()
