"""MOCK lokal untuk test modul. BUKAN TeraBox dan tidak bisa diaktifkan
sebagai fitur produksi: berkas ini hanya ada di tests/ dan transport mock
hanya disuntikkan test. Semua kredensial/token di sini karangan berlabel
mock, dan tidak ada jaringan luar yang disentuh.
"""
import base64
import io
import json
import os
import sys
import urllib.parse
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from genvora_cloud.api import OpenPlatformClient, Response  # noqa: E402
from genvora_cloud.service import CloudService  # noqa: E402
from genvora_cloud.storage import write_private_json  # noqa: E402

MOCK_CREDENTIALS = {
    "client_id": "mock-client-id-bukan-nyata",
    "client_secret": "mock-client-secret-bukan-nyata",
    "private_secret": "mock-private-secret-bukan-nyata",
}
MOCK_QR = "data:image/png;base64," + base64.b64encode(b"\x89PNG\r\n\x1a\nmock").decode()
VIDEO_BYTES = b"mock-video-bytes-" * 64


def json_response(obj, status=200, headers=None):
    return Response(status, headers or {}, json.dumps(obj).encode())


class MockTransport:
    """Transport mock: menjawab dari tabel, mencatat panggilan, tanpa jaringan."""

    def __init__(self, video=VIDEO_BYTES):
        self.calls = []
        self.video = video
        self.pending_polls = 1
        self.handlers = {}
        self.stream_error = None

    def request(self, method, url, params=None, form=None, multipart=None, timeout=None):
        path = urllib.parse.urlsplit(url).path
        self.calls.append({"method": method, "url": url, "path": path,
                           "params": params or {}, "form": form, "multipart": multipart})
        if path in self.handlers:
            return self.handlers[path](self.calls[-1])
        if path == "/oauth/devicecode":
            return json_response({"errno": 0, "data": {
                "device_code": "mock-device-code", "qrcode_url": MOCK_QR,
                "expires_in": 300, "interval": 2}})
        if path == "/oauth/gettoken":
            if self.pending_polls > 0:
                self.pending_polls -= 1
                return json_response({"errno": 400001})
            return json_response({"errno": 0, "data": {
                "access_token": "mock-access-token", "refresh_token": "mock-refresh-token",
                "expires_in": 172800}})
        if path == "/oauth/refreshtoken":
            return json_response({"errno": 0, "data": {
                "access_token": "mock-access-token-baru", "refresh_token": "mock-refresh-token-baru",
                "expires_in": 172800}})
        if path == "/oauth/tokeninfo":
            return json_response({"errno": 0, "data": {"api_domain": "www.terabox.com"}})
        if path == "/openapi/share/verify":
            return json_response({"errno": 0},
                                 headers={"set-cookie": ["BOXCLND=mock-boxclnd; Path=/; HttpOnly"]})
        if path == "/openapi/api/shorturlinfo":
            return json_response({"errno": 0, "shareid": 111, "uk": 222, "list": [{
                "category": "1", "fs_id": "333", "isdir": "0", "size": str(len(self.video)),
                "server_filename": "video-mock.mp4", "path": "/video-mock.mp4"}]})
        if path == "/openapi/share/mediameta":
            return json_response({"errno": 0, "duration": 42, "width": 1280, "height": 720})
        if path == "/openapi/share/download":
            return json_response({"errno": 0, "list": [{
                "fs_id": "333", "dlink": "https://unduhan.mock.invalid/berkas?tanda=mock"}]})
        return json_response({"errno": 40404}, status=404)

    def open_stream(self, url, timeout):
        self.calls.append({"method": "STREAM", "url": url, "path": "stream"})
        if self.stream_error:
            raise self.stream_error
        stream = io.BytesIO(self.video)
        stream.status = 200
        return stream


class FakeClock:
    def __init__(self, now=1_800_000_000.0):
        self.now = now

    def __call__(self):
        return self.now


def make_service(tmp, transport=None, credentials=True, clock=None):
    transport = transport or MockTransport()
    clock = clock or FakeClock()
    service = CloudService(Path(tmp) / "data",
                           client=OpenPlatformClient(transport=transport, clock=clock),
                           clock=clock)
    if credentials:
        write_private_json(service.auth.credentials_path, MOCK_CREDENTIALS)
    return service, transport, clock


def login(service, clock):
    service.auth.start_device_login()
    clock.now += 3
    service.auth.poll_device_login()  # mock: masih pending
    clock.now += 3
    return service.auth.poll_device_login()


def mode_of(path):
    return os.stat(path).st_mode & 0o777
