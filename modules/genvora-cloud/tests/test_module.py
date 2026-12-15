"""Test modul GenVora-Cloud terhadap MOCK lokal (lihat mock_upstream.py).

Tidak ada test di sini yang membuktikan TeraBox nyata bekerja: tanpa
kredensial resmi, login/metadata/unduhan nyata belum terverifikasi.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from genvora_cloud.api import validate_public_https_url, valid_api_domain  # noqa: E402
from genvora_cloud.protocol import CloudError  # noqa: E402
from genvora_cloud.recovery import map_errno, retry_idempotent  # noqa: E402
from genvora_cloud.resolver import (  # noqa: E402
    ASSISTED_SHARE_HOSTS, parse_assisted_share_link, parse_share_link, validate_extraction_code,
)
from mock_upstream import (  # noqa: E402
    MOCK_CREDENTIALS, VIDEO_BYTES, MockTransport, json_response, login, make_service, mode_of,
)

LINK = "https://www.terabox.com/s/1MockKode_123"


class LinkTests(unittest.TestCase):
    def test_documented_link_shapes_are_accepted(self):
        self.assertEqual(parse_share_link(LINK), "1MockKode_123")
        self.assertEqual(parse_share_link("https://www.terabox.com/s/1-MockKode"), "1-MockKode")
        self.assertEqual(parse_share_link(f"  {LINK}  "), "1MockKode_123")

    def test_everything_else_is_rejected(self):
        for bad in [
            "http://www.terabox.com/s/1abc", "https://terabox.com/s/1abc",
            "https://www.1024tera.com/s/1abc", "https://www.terabox.com/sharing/link?surl=abc",
            "https://www.terabox.com/s/2abc", "https://www.terabox.com/s/1",
            "https://www.terabox.com/s/1abc/", "https://www.terabox.com/s/1abc?x=1",
            "https://www.terabox.com/s/1abc#f", "https://u:p@www.terabox.com/s/1abc",
            "https://www.terabox.com:8443/s/1abc", "https://www.terabox.com:99999/s/1abc", "https://www.terabox.com/s/1a%20b",
            "https://www.terabox.com/s/1" + "a" * 300, "", None, "bukan url",
        ]:
            with self.assertRaises(CloudError, msg=str(bad)):
                parse_share_link(bad)

    # Daftar persis yang disetujui: test ini sengaja mengulanginya supaya
    # penambahan host diam-diam gagal di sini, bukan lolos begitu saja.
    ASSISTED_HOSTS = {
        "terabox.com", "www.terabox.com", "terasharelink.com", "www.terasharelink.com",
        "1024terabox.com", "www.1024terabox.com", "1024tera.com", "www.1024tera.com",
        "teraboxapp.com", "www.teraboxapp.com", "terabox.app", "www.terabox.app",
        "teraboxshare.com", "www.teraboxshare.com", "terafileshare.com",
        "www.terafileshare.com", "terasharefile.com", "www.terasharefile.com",
        "freeterabox.com", "www.freeterabox.com", "teraboxlink.com", "www.teraboxlink.com",
    }

    def test_assisted_accepts_every_allowlisted_host_with_the_same_code(self):
        self.assertEqual(set(ASSISTED_SHARE_HOSTS), self.ASSISTED_HOSTS)
        self.assertEqual(len(ASSISTED_SHARE_HOSTS), 22)
        for host in sorted(self.ASSISTED_HOSTS):
            self.assertEqual(parse_assisted_share_link(f"https://{host}/s/1FixtureKode_123"),
                             "1FixtureKode_123", host)
        self.assertEqual(parse_assisted_share_link("HTTPS://WWW.TERASHARELINK.COM/s/1-FixtureKode"),
                         "1-FixtureKode", "huruf besar skema/host dan bentuk 1-... sah")
        self.assertEqual(parse_assisted_share_link(f"  {LINK}  "), "1MockKode_123")

    def test_open_platform_still_rejects_every_non_official_host(self):
        for host in sorted(self.ASSISTED_HOSTS - {"www.terabox.com"}):
            with self.assertRaises(CloudError, msg=host):
                parse_share_link(f"https://{host}/s/1FixtureKode")

    def test_assisted_rejects_everything_outside_the_exact_allowlist(self):
        for bad in [
            "http://terasharelink.com/s/1abc", "https://u:p@terasharelink.com/s/1abc",
            "https://@terasharelink.com/s/1abc", "https://:@terasharelink.com/s/1abc",
            "https://u@terasharelink.com/s/1abc", "https://terasharelink.com:0/s/1abc",
            "https://terasharelink.com:443/s/1abc", "https://terasharelink.com:/s/1abc",
            "https://terasharelink.com/s/1abc?x=1", "https://terasharelink.com/s/1abc?",
            "https://terasharelink.com/s/1abc#f", "https://terasharelink.com/s/1abc#",
            "https://dm.terasharelink.com/s/1abc", "https://m.www.terabox.com/s/1abc",
            "https://terasharelink.com./s/1abc", "https://www.terabox.com./s/1abc",
            "https://teraboxlinks.com/s/1abc", "https://teraboxlink.fun/s/1abc",
            "https://www.terabox.com.contoh.com/s/1abc",
            "https://terasharelink.com.contoh.com/s/1abc",
            "https://xwww.terabox.com/s/1abc", "https://palsu-terabox.com/s/1abc",
            "https://terabox-com.com/s/1abc", "https://xn--terabox-9ya.com/s/1abc",
            "https://ter\u0430box.com/s/1abc",  # homoglyph Kiril, bukan huruf a Latin
            "https://contoh.com/s/1abc", "https://4funbox.com/s/1abc",
            "https://127.0.0.1/s/1abc", "https://terasharelink.com/sharing/link?surl=abc",
            "https://terasharelink.com/sharing/link", "https://terasharelink.com/s/1abc/",
            "https://terasharelink.com/s/2abc", "https://terasharelink.com/s/1",
            "https://terasharelink.com/x/1abc", "https://terasharelink.com/s/1abc/lebih",
            "https://terasharelink.com/s/1a%20b", "https://terasharelink.com/s/1a%2Fb",
            "https://terasharelink.com/s/%31abc", "https://terasharelink.com/s/1a\tbc",
            "https://terasharelink.com/s/1" + "a" * 300, "", None, "bukan url",
        ]:
            with self.assertRaises(CloudError, msg=str(bad)):
                parse_assisted_share_link(bad)

    def test_empty_userinfo_port_zero_and_empty_query_fragment_are_rejected(self):
        # Celah truthiness validator lama, kini tertutup di kedua jalur.
        for parser in (parse_share_link, parse_assisted_share_link):
            for bad in ["https://@www.terabox.com/s/1abc", "https://:@www.terabox.com/s/1abc",
                        "https://www.terabox.com:0/s/1abc", "https://www.terabox.com:/s/1abc",
                        "https://www.terabox.com/s/1abc?", "https://www.terabox.com/s/1abc#"]:
                with self.assertRaises(CloudError, msg=bad):
                    parser(bad)

    def test_assisted_error_never_echoes_the_input(self):
        with self.assertRaises(CloudError) as caught:
            parse_assisted_share_link("https://contoh.com/s/1KodeRahasiaFixture")
        self.assertNotIn("KodeRahasiaFixture", str(caught.exception))
        self.assertNotIn("contoh.com", str(caught.exception))

    def test_extraction_code_follows_the_documented_shape(self):
        self.assertEqual(validate_extraction_code("a1b2"), "a1b2")
        for bad in ["", None, "abc", "abcde", "ABCD", "a b1"]:
            with self.assertRaises(CloudError):
                validate_extraction_code(bad)

    def test_rate_limit_is_never_retried_automatically(self):
        calls = []

        def limited():
            calls.append(1)
            raise map_errno(300001)

        with self.assertRaises(CloudError):
            retry_idempotent(limited, sleep=lambda _: None)
        self.assertEqual(len(calls), 1, "batas frekuensi layanan tidak boleh dilawan retry")

    def test_download_url_guard_rejects_private_and_plain_http(self):
        for bad in ["http://contoh.com/a", "https://127.0.0.1/a", "https://10.0.0.1/a",
                    "https://169.254.169.254/a", "https://localhost/a", "https://u:p@93.184.216.34/a", "https://93.184.216.34:99999/a"]:
            with self.assertRaises(CloudError, msg=bad):
                validate_public_https_url(bad, resolve_dns=False)
        self.assertTrue(validate_public_https_url("https://93.184.216.34/a", resolve_dns=False))
        self.assertTrue(valid_api_domain("www.terabox.com"))
        self.assertFalse(valid_api_domain("https://www.terabox.com"))
        self.assertFalse(valid_api_domain("127.0.0.1"))


class AuthTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def test_unconfigured_is_honest_and_makes_no_calls(self):
        service, transport, _ = make_service(self.tmp.name, credentials=False)
        self.assertEqual(service.auth.status()["state"], "unconfigured")
        caps = service.capabilities()
        self.assertEqual(caps["auth"], "unavailable")
        self.assertFalse(caps["resolve"] or caps["temp_download"] or caps["stream"])
        with self.assertRaises(CloudError) as caught:
            service.auth.start_device_login()
        self.assertEqual(caught.exception.code, "auth_unavailable")
        with self.assertRaises(CloudError):
            service.resolver.resolve(LINK, "a1b2")
        self.assertEqual(transport.calls, [], "tanpa kredensial tidak boleh ada panggilan jaringan")

    def test_open_credential_permissions_are_refused(self):
        if os.name != "posix":
            self.skipTest("izin POSIX")
        service, _, _ = make_service(self.tmp.name)
        os.chmod(service.auth.credentials_path, 0o644)
        self.assertEqual(service.auth.status()["state"], "unavailable")

    def test_device_login_pending_interval_success_and_logout(self):
        service, transport, clock = make_service(self.tmp.name)
        self.assertEqual(service.auth.status()["state"], "signed_out")
        started = service.auth.start_device_login()
        self.assertTrue(started["qrcode"].startswith("data:image/png;base64,"))
        self.assertNotIn("device_code", started, "device_code tidak boleh keluar modul")
        self.assertEqual(service.auth.poll_device_login()["state"], "pending")
        calls = len(transport.calls)
        self.assertEqual(service.auth.poll_device_login()["state"], "pending")
        self.assertEqual(len(transport.calls), calls, "interval polling layanan wajib dihormati")
        clock.now += 3
        self.assertEqual(service.auth.poll_device_login()["state"], "signed_in")
        token_call = [c for c in transport.calls if c["path"] == "/oauth/gettoken"][-1]
        self.assertEqual(token_call["multipart"]["grant_type"], "device_code")
        self.assertIn("sign", token_call["multipart"])
        if os.name == "posix":
            self.assertEqual(mode_of(service.auth.token_path), 0o600)
            self.assertEqual(mode_of(service.data.path("sessions")), 0o700)
            self.assertEqual(mode_of(service.data.path("credentials")), 0o700)
        self.assertEqual(service.auth.logout()["state"], "signed_out")
        self.assertFalse(service.auth.token_path.exists())

    def test_expired_access_token_refreshes_and_dead_session_expires(self):
        service, transport, clock = make_service(self.tmp.name)
        login(service, clock)
        before = json.loads(service.auth.token_path.read_text())
        clock.now += 2 * 24 * 3600 + 10
        self.assertEqual(service.auth.access_token(), "mock-access-token-baru")
        after = json.loads(service.auth.token_path.read_text())
        self.assertEqual(after["refresh_expires_at"], before["refresh_expires_at"],
                         "dokumen: kedaluwarsa refresh token baru tetap sama")
        clock.now += 31 * 24 * 3600
        self.assertEqual(service.auth.status()["state"], "expired")
        with self.assertRaises(CloudError) as caught:
            service.auth.access_token()
        self.assertEqual(caught.exception.code, "auth_expired")


class ResolveDownloadTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.service, self.transport, self.clock = make_service(self.tmp.name)
        login(self.service, self.clock)

    def test_resolve_uses_documented_endpoints_and_hides_secrets(self):
        item = self.service.resolver.resolve(LINK, "a1b2")
        self.assertEqual(item["metadata"]["title"], "video-mock.mp4")
        self.assertEqual(item["metadata"]["duration_secs"], 42)
        self.assertFalse(item["can_stream"])
        self.assertTrue(item["can_download"])
        text = json.dumps(item)
        for secret in ("mock-boxclnd", "mock-access-token", "a1b2", "terabox.com/s/", "shareid"):
            self.assertNotIn(secret, text)
        verify = [c for c in self.transport.calls if c["path"] == "/openapi/share/verify"][0]
        self.assertEqual(verify["params"]["surl"], "MockKode_123", "verify: bagian sesudah /s/1")
        self.assertIn("access_tokens", verify["params"])
        info = [c for c in self.transport.calls if c["path"] == "/openapi/api/shorturlinfo"][0]
        self.assertEqual(info["params"]["shorturl"], "1MockKode_123", "shorturlinfo: angka 1 ikut")
        self.assertEqual(info["params"]["root"], 1)
        meta = [c for c in self.transport.calls if c["path"] == "/openapi/share/mediameta"][0]
        self.assertIn("access_token", meta["params"], "tabel mediameta menulis access_token")

    def test_wrong_extraction_code_and_unsupported_shapes(self):
        self.transport.handlers["/openapi/share/verify"] = lambda call: json_response({"errno": -12})
        with self.assertRaises(CloudError) as caught:
            self.service.resolver.resolve(LINK, "a1b2")
        self.assertEqual(caught.exception.code, "extraction_code_invalid")
        del self.transport.handlers["/openapi/share/verify"]
        for entries, code in [
            ([], "unsupported"),
            ([{"category": "1", "fs_id": "1", "isdir": "1", "size": "1", "server_filename": "f"}], "unsupported"),
            ([{"category": "3", "fs_id": "1", "isdir": "0", "size": "1", "server_filename": "a.jpg"}], "unsupported"),
        ]:
            self.transport.handlers["/openapi/api/shorturlinfo"] = (
                lambda call, e=entries: json_response({"errno": 0, "shareid": 1, "uk": 2, "list": e}))
            with self.assertRaises(CloudError) as caught:
                self.service.resolver.resolve(LINK, "a1b2")
            self.assertEqual(caught.exception.code, code)

    def test_resolve_rejects_a_share_alias_before_any_transport(self):
        before = len(self.transport.calls)
        with self.assertRaises(CloudError) as caught:
            self.service.resolver.resolve("https://terasharelink.com/s/1FixtureKode", "a1b2")
        self.assertEqual(caught.exception.code, "invalid_link")
        self.assertEqual(len(self.transport.calls), before,
                         "alias ditolak lokal; tidak ada DNS/transport untuk host itu")

    def test_item_ttl(self):
        item = self.service.resolver.resolve(LINK, "a1b2")
        self.clock.now += 31 * 60
        with self.assertRaises(CloudError) as caught:
            self.service.item(item["item_id"])
        self.assertEqual(caught.exception.code, "not_found_or_expired")

    def test_temp_download_progress_and_result(self):
        item = self.service.resolver.resolve(LINK, "a1b2")
        seen = []
        result = self.service.downloads.download(
            item["item_id"], "operasi-mock-1", 10 * 1024 * 1024, seen.append)
        self.assertEqual(result["size_bytes"], len(VIDEO_BYTES))
        self.assertEqual(result["relative_path"], "operasi-mock-1.part")
        self.assertEqual((self.service.data.tmp / result["relative_path"]).read_bytes(), VIDEO_BYTES)
        self.assertTrue(seen)
        self.assertEqual(self.service.downloads.status("operasi-mock-1")["state"], "succeeded")
        download_call = [c for c in self.transport.calls if c["path"] == "/openapi/share/download"][0]
        self.assertEqual(download_call["params"]["fid_list"], "[333]")

    def test_size_limit_cancel_and_network_failure_clean_up(self):
        item = self.service.resolver.resolve(LINK, "a1b2")
        with self.assertRaises(CloudError) as caught:
            self.service.downloads.download(item["item_id"], "operasi-kecil", 10, lambda v: True)
        self.assertEqual(caught.exception.code, "too_large")

        # Klien memutus koneksi NDJSON = pembatalan, berkas sementara dibersihkan.
        with self.assertRaises(CloudError) as caught:
            self.service.downloads.download(item["item_id"], "operasi-batal", 10 ** 7, lambda v: False)
        self.assertEqual(caught.exception.code, "cancelled")
        self.assertEqual(list(self.service.data.tmp.iterdir()), [])
        self.assertEqual(self.service.downloads.status("operasi-batal")["state"], "cancelled")

        self.transport.stream_error = CloudError("timeout", "mock timeout", retryable=True)
        with self.assertRaises(CloudError) as caught:
            self.service.downloads.download(item["item_id"], "operasi-gagal", 10 ** 7, lambda v: True)
        self.assertEqual(caught.exception.code, "timeout")
        self.assertEqual(list(self.service.data.tmp.iterdir()), [])

    def test_oversized_stream_is_cut_even_if_metadata_lies(self):
        service, transport, clock = make_service(
            Path(self.tmp.name) / "lain", transport=MockTransport(video=b"x" * 100))
        login(service, clock)
        transport.handlers["/openapi/api/shorturlinfo"] = lambda call: json_response(
            {"errno": 0, "shareid": 111, "uk": 222, "list": [{
                "category": "1", "fs_id": "333", "isdir": "0", "size": "10",
                "server_filename": "video-mock.mp4"}]})
        transport.video = b"x" * 5000
        item = service.resolver.resolve(LINK, "a1b2")
        with self.assertRaises(CloudError) as caught:
            service.downloads.download(item["item_id"], "operasi-besar", 1000, lambda v: True)
        self.assertEqual(caught.exception.code, "too_large")
        self.assertEqual(list(service.data.tmp.iterdir()), [])

    def test_logs_never_contain_secrets(self):
        item = self.service.resolver.resolve(LINK, "a1b2")
        self.service.downloads.download(item["item_id"], "operasi-log", 10 ** 7, lambda v: True)
        log = (self.service.data.path("logs") / "genvora-cloud.log").read_text()
        for secret in (*MOCK_CREDENTIALS.values(), "mock-access-token", "mock-boxclnd",
                       "a1b2", "MockKode", "unduhan.mock"):
            self.assertNotIn(secret, log)


if __name__ == "__main__":
    unittest.main()
