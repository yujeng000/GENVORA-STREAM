"""Test server HTTP modul (mock lokal) dan update/rollback lokal nyata."""
import json
import shutil
import sys
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import manage as manage_module  # noqa: E402
import server as server_module  # noqa: E402
from mock_upstream import login, make_service  # noqa: E402

MODULE_DIR = Path(__file__).resolve().parent.parent
LINK = "https://www.terabox.com/s/1MockKode_123"


class ServerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.service, self.transport, self.clock = make_service(self.tmp.name)
        self.server = server_module.make_server(self.service, port=0, local_token="mock-token-lokal")
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def call(self, method, path, body=None, token="mock-token-lokal", host=None):
        req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}{path}",
            data=json.dumps(body).encode() if body is not None else None,
            headers={"Content-Type": "application/json",
                     **({"Authorization": f"Bearer {token}"} if token else {}),
                     **({"Host": host} if host else {})},
            method=method)
        try:
            with urllib.request.urlopen(req, timeout=5) as resp:
                return resp.status, resp.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    def test_protocol_health_capabilities_and_guards(self):
        status, body = self.call("GET", "/health")
        health = json.loads(body)
        self.assertEqual((status, health["module"], health["protocol"]), (200, "genvora-cloud", 1))
        self.assertEqual(json.loads(self.call("GET", "/v1/capabilities")[1])["provider"], "terabox")
        self.assertEqual(self.call("GET", "/health", token=None)[0], 401)
        self.assertEqual(self.call("GET", "/health", host="jahat.contoh.com")[0], 400)
        status, body = self.call("GET", "/tidak-ada")
        self.assertEqual(json.loads(body)["error"]["code"], "not_found_or_expired")
        with self.assertRaises(ValueError):
            server_module.make_server(self.service, host="0.0.0.0", port=0)

    def test_resolve_download_ndjson_and_crash_isolation_shape(self):
        login(self.service, self.clock)
        status, body = self.call("POST", "/v1/resolve", {"url": LINK, "extraction_code": "a1b2"})
        self.assertEqual(status, 200)
        item = json.loads(body)
        status, body = self.call("POST", f"/v1/items/{item['item_id']}/download",
                                 {"operation_id": "operasi-http-1", "max_bytes": 10 ** 7})
        lines = [json.loads(line) for line in body.splitlines()]
        self.assertEqual(lines[-1]["type"], "result")
        self.assertEqual(lines[-1]["data"]["relative_path"], "operasi-http-1.part")
        self.assertNotIn("mock.invalid", body, "dlink tidak boleh sampai ke Core")
        # Error internal modul menjadi error terstruktur, bukan koneksi putus.
        self.transport.handlers["/openapi/share/verify"] = lambda call: (_ for _ in ()).throw(RuntimeError("mock"))
        status, body = self.call("POST", "/v1/resolve", {"url": LINK, "extraction_code": "a1b2"})
        self.assertEqual(json.loads(body)["error"]["code"], "unavailable")
        self.assertEqual(self.call("GET", "/health")[0], 200)


class ManageTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "genvora-cloud"
        self.manager = manage_module.Manager(self.root)

    def candidate(self, version, mutate=None):
        target = Path(self.tmp.name) / f"kandidat-{version}-{len(list(Path(self.tmp.name).iterdir()))}"
        shutil.copytree(MODULE_DIR, target, ignore=shutil.ignore_patterns("__pycache__"))
        manifest = json.loads((target / "manifest.json").read_text())
        manifest["version"] = version
        (target / "manifest.json").write_text(json.dumps(manifest))
        if mutate:
            mutate(target, manifest)
        return target

    def test_install_update_rollback_and_data_survives(self):
        self.assertEqual(self.manager.install_or_update(MODULE_DIR)["current"], "0.1.0")
        marker = self.root / "data" / "config" / "penanda.txt"
        marker.parent.mkdir(parents=True)
        marker.write_text("data operator")
        state = self.manager.install_or_update(self.candidate("0.2.0"))
        self.assertEqual((state["current"], state["previous"]), ("0.2.0", "0.1.0"))
        state = self.manager.rollback()
        self.assertEqual((state["current"], state["previous"]), ("0.1.0", "0.2.0"))
        self.assertEqual(marker.read_text(), "data operator")

    def test_broken_candidates_never_replace_current(self):
        self.manager.install_or_update(MODULE_DIR)

        def wrong_protocol(target, manifest):
            manifest["protocol"] = 99
            (target / "manifest.json").write_text(json.dumps(manifest))

        def crash(target, manifest):
            (target / "server.py").write_text("raise SystemExit(3)\n")

        def missing(target, manifest):
            (target / "genvora_cloud" / "api.py").unlink()

        for version, mutate in [("0.3.0", wrong_protocol), ("0.4.0", crash), ("0.5.0", missing)]:
            with self.assertRaises(manage_module.ManageError):
                self.manager.install_or_update(self.candidate(version, mutate))
            self.assertEqual(self.manager.state()["current"], "0.1.0")
        with self.assertRaises(manage_module.ManageError):
            self.manager.rollback()


if __name__ == "__main__":
    unittest.main()
