import http.client
import json
import sys
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import server  # noqa: E402


class Echo:
    name = "echo"

    def __init__(self):
        self.calls = []

    def translate(self, texts, src, tgt):
        self.calls.append((texts, src, tgt))
        return [f"{tgt}:{t}" for t in texts]


class Boom:
    name = "boom"

    def translate(self, texts, src, tgt):
        raise RuntimeError("/rahasia/jalur gagal")


class NllbServerTest(unittest.TestCase):
    def start(self, tr):
        srv = server.serve(tr, 0)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.shutdown)
        self.addCleanup(srv.server_close)
        return srv.server_address[1]

    def call(self, port, method, path, body=None, raw=None):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        data = raw if raw is not None else (json.dumps(body) if body is not None else None)
        c.request(method, path, data, {"Content-Type": "application/json"})
        r = c.getresponse()
        return r.status, json.loads(r.read() or b"null")

    def test_health_languages_and_translate(self):
        tr = Echo()
        port = self.start(tr)
        self.assertEqual(self.call(port, "GET", "/health")[1]["status"], "ok")
        langs = self.call(port, "GET", "/languages")[1]
        self.assertIn({"code": "id", "name": "Indonesian"}, langs)
        s, v = self.call(port, "POST", "/translate", {"q": ["a", "b"], "source": "en", "target": "id"})
        self.assertEqual((s, v), (200, {"translatedText": ["id:a", "id:b"]}))
        s, v = self.call(port, "POST", "/translate", {"q": "satu", "source": "en-US", "target": "id"})
        self.assertEqual(v["translatedText"], ["id:satu"])
        self.assertEqual(tr.calls[-1][1], "en")

    def test_rejects_auto_source_and_unknown_languages(self):
        port = self.start(Echo())
        for body in [
            {"q": ["x"], "source": "auto", "target": "id"},
            {"q": ["x"], "target": "id"},
            {"q": ["x"], "source": "en", "target": "xx"},
            {"q": [], "source": "en", "target": "id"},
            {"q": [1], "source": "en", "target": "id"},
            {"q": ["x" * 4001], "source": "en", "target": "id"},
            {"q": ["x"] * 65, "source": "en", "target": "id"},
        ]:
            self.assertEqual(self.call(port, "POST", "/translate", body)[0], 400, body)
        self.assertEqual(self.call(port, "POST", "/translate", raw="bukan json")[0], 400)

    def test_internal_errors_do_not_leak(self):
        port = self.start(Boom())
        s, v = self.call(port, "POST", "/translate", {"q": ["x"], "source": "en", "target": "id"})
        self.assertEqual(s, 500)
        self.assertNotIn("rahasia", json.dumps(v))

    def test_binds_loopback_only_and_languages_match_backend(self):
        with self.assertRaises(SystemExit):
            server.serve(Echo(), 0, host="0.0.0.0")
        rust = (Path(__file__).resolve().parents[4] / "core/src/translation/lang.rs").read_text()
        for code, (_, nllb) in server.LANGS.items():
            self.assertIn(f'("{code}", ', rust)
            self.assertIn(f'"{nllb}"', rust, code)


if __name__ == "__main__":
    unittest.main()
