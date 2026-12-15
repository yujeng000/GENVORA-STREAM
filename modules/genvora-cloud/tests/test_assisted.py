"""Test unduhan terbantu GenVora-Cloud v1.0.0, seluruhnya fixture lokal.

Tidak ada jaringan, akun, atau tautan TeraBox nyata di sini: tautan hanya
berbentuk tautan untuk validator dan tidak pernah di-fetch, folder unduhan
selalu direktori sementara, dan probe yang disuntikkan diberi label jelas
(mengembalikan JSON FFprobe mentah yang tetap divalidasi kode produksi).
Satu kelas test memakai FFprobe sungguhan atas video fixture yang dibuat
ffmpeg lokal bila keduanya ada. Test ini tidak membuktikan unduhan dari
situs TeraBox nyata; itu tindakan pengguna di browsernya sendiri.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import unittest.mock
import urllib.error
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import server as server_module  # noqa: E402
from genvora_cloud import assisted as assisted_module  # noqa: E402
from genvora_cloud.assisted import (  # noqa: E402
    AssistedDownloads, ProbeRejected, ProbeTransient, parse_probe, run_ffprobe)
from genvora_cloud.protocol import CloudError  # noqa: E402
from genvora_cloud.service import CloudService  # noqa: E402
from genvora_cloud.storage import DataRoot  # noqa: E402
from mock_upstream import FakeClock  # noqa: E402

LINK = "https://www.terabox.com/s/1MockKode_123"
SESSION_KEYS = {"session_id", "state", "open_url", "downloads_dir", "expires_at",
                "in_progress", "candidates", "message"}


def probe_json(container="mov,mp4,m4a,3gp,3g2,mj2", duration="12.5", width=1280, height=720,
               streams=None):
    fmt = {"format_name": container}
    if duration is not None:
        fmt["duration"] = duration
    return {"streams": streams if streams is not None else [
        {"codec_type": "video", "codec_name": "h264", "width": width, "height": height,
         "disposition": {"attached_pic": 0}},
        {"codec_type": "audio", "codec_name": "aac"},
    ], "format": fmt}


class FakeProbe:
    """Probe suntikan test: JSON mentah per nama berkas, bukan FFprobe."""

    def __init__(self):
        self.by_name = {}
        self.calls = []

    def __call__(self, path):
        self.calls.append(Path(path).name)
        return self.by_name.get(Path(path).name, probe_json())


class AssistedCase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.home = self.root / "home"
        self.downloads = self.root / "downloads"
        self.home.mkdir()
        self.downloads.mkdir()
        self.clock = FakeClock()
        self.probe = FakeProbe()
        self.data = DataRoot(self.root / "data")
        self.assisted = self.make()

    def make(self, **kwargs):
        options = {"clock": self.clock, "home": self.home, "probe": self.probe,
                   "stable_secs": 0,
                   "environ": {"GENVORA_CLOUD_DOWNLOADS_DIR": str(self.downloads)}}
        options.update(kwargs)
        return AssistedDownloads(self.data, **options)

    def start(self, assisted=None, max_bytes=10 ** 7, max_duration_secs=3 * 3600, url=LINK):
        return (assisted or self.assisted).start(url, max_bytes, max_duration_secs)

    def write(self, name, data=b"x" * 100, directory=None, mtime=None):
        path = (directory or self.downloads) / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        stamp = self.clock.now if mtime is None else mtime
        os.utime(path, (stamp, stamp))
        return path

    def ready(self, name="film.mp4", data=b"x" * 100, assisted=None):
        assisted = assisted or self.assisted
        session = self.start(assisted)
        self.write(name, data)
        got = assisted.get(session["session_id"])
        self.assertEqual(got["state"], "ready", got)
        return got


class DownloadsDirTests(AssistedCase):
    def test_env_dir_wins_and_capabilities_are_exact(self):
        caps = self.assisted.capabilities()
        self.assertEqual(caps, {"assisted_download": True,
                                "downloads_dir": str(self.downloads.resolve()),
                                "assisted_reason": None})

    def test_xdg_user_dirs_then_default_home_downloads(self):
        unduhan = self.home / "Unduhan Saya"
        unduhan.mkdir()
        (self.home / "Downloads").mkdir()
        config = self.home / ".config"
        config.mkdir()
        (config / "user-dirs.dirs").write_text(
            '# komentar\nXDG_DESKTOP_DIR="$HOME/Desktop"\n'
            'XDG_DOWNLOAD_DIR="$HOME/Unduhan Saya"\n')
        caps = self.make(environ={}).capabilities()
        self.assertEqual(caps["downloads_dir"], str(unduhan.resolve()))

        (config / "user-dirs.dirs").write_text('XDG_DOWNLOAD_DIR="$HOME/$(perintah-jahat)"\n')
        caps = self.make(environ={}).capabilities()
        self.assertEqual(caps["downloads_dir"], str((self.home / "Downloads").resolve()),
                         "nilai XDG tidak pernah dievaluasi sebagai shell")

    def test_wrong_explicit_dir_is_not_silently_replaced(self):
        (self.home / "Downloads").mkdir()
        for value, fragment in [
            (str(self.root / "tidak-ada"), "tidak ditemukan"),
            ("relatif/downloads", "path absolut"),
            ("/", "folder sistem"),
            ("/etc", "folder sistem"),
            ("/home", "folder sistem"),
            (str(self.data.root), "tumpang tindih"),
            (str(self.data.tmp), "tumpang tindih"),
            (str(self.root), "tumpang tindih"),
        ]:
            caps = self.make(environ={"GENVORA_CLOUD_DOWNLOADS_DIR": value}).capabilities()
            self.assertFalse(caps["assisted_download"], value)
            self.assertIsNone(caps["downloads_dir"], value)
            self.assertIn(fragment, caps["assisted_reason"], value)
            self.assertIn("GENVORA_CLOUD_DOWNLOADS_DIR", caps["assisted_reason"])

    def test_unwritable_dir_and_missing_ffprobe_keep_server_honest(self):
        if hasattr(os, "geteuid") and os.geteuid() != 0:
            os.chmod(self.downloads, 0o500)
            self.addCleanup(os.chmod, self.downloads, 0o700)
            caps = self.assisted.capabilities()
            self.assertFalse(caps["assisted_download"])
            self.assertIn("tidak dapat dibaca/ditulis", caps["assisted_reason"])
            os.chmod(self.downloads, 0o700)
        assisted = self.make(probe=None, ffprobe_bin="ffprobe-tidak-ada-genvora")
        caps = assisted.capabilities()
        self.assertFalse(caps["assisted_download"])
        self.assertEqual(caps["downloads_dir"], str(self.downloads.resolve()))
        self.assertIn("FFprobe", caps["assisted_reason"])
        with self.assertRaises(CloudError) as caught:
            self.start(assisted)
        self.assertEqual(caught.exception.code, "assisted_unavailable")

    def test_stable_secs_env_is_clamped(self):
        for value, expected in [("-5", 0.0), ("999", 60.0), ("1.5", 1.5),
                                ("bukan-angka", 3.0), ("nan", 3.0), (None, 3.0)]:
            environ = {"GENVORA_CLOUD_DOWNLOADS_DIR": str(self.downloads)}
            if value is not None:
                environ["GENVORA_CLOUD_ASSISTED_STABLE_SECS"] = value
            self.assertEqual(self.make(environ=environ, stable_secs=None).stable_secs, expected)


class ProbeTests(unittest.TestCase):
    def test_containers_cover_art_and_unknown_duration(self):
        for container in ("mov,mp4,m4a", "matroska,webm", "webm", "mov"):
            self.assertEqual(parse_probe(probe_json(container=container))["width"], 1280)
        info = parse_probe(probe_json(duration=None, streams=[
            {"codec_type": "video", "codec_name": "mjpeg", "width": 64, "height": 64,
             "disposition": {"attached_pic": 1}},
            {"codec_type": "video", "codec_name": "h264", "width": 640, "height": 360,
             "disposition": {"attached_pic": 0}},
        ]))
        self.assertEqual((info["width"], info["duration_secs"]), (640, None))

    def test_implausible_or_unsupported_probe_is_rejected(self):
        bad = [
            probe_json(container="avi"),
            probe_json(streams=[{"codec_type": "audio"}]),
            probe_json(streams=[{"codec_type": "video", "width": 64, "height": 64,
                                 "disposition": {"attached_pic": 1}}]),
            probe_json(width=0), probe_json(height=16_385), probe_json(width=True),
            probe_json(duration="999999999"), probe_json(duration="nan"),
            probe_json(duration="-1"),
            probe_json(streams=[{"codec_type": "audio"}] * 65),
            {"streams": "bukan-list", "format": {}}, "bukan-dict",
        ]
        for raw in bad:
            with self.assertRaises(ProbeRejected, msg=str(raw)[:80]):
                parse_probe(raw)


class SessionTests(AssistedCase):
    def test_canonical_url_once_and_never_stored_or_logged(self):
        session = self.start(url=f"  {LINK}  ")
        self.assertEqual(set(session), SESSION_KEYS)
        self.assertEqual(session["open_url"], LINK)
        self.assertEqual(session["state"], "waiting")
        self.assertEqual(session["expires_at"], int(self.clock.now) + 2 * 3600)
        self.assertEqual(session["downloads_dir"], str(self.downloads.resolve()))
        got = self.assisted.get(session["session_id"])
        self.assertIsNone(got["open_url"])
        self.assertNotIn("MockKode", json.dumps(got))
        log = (self.data.path("logs") / "genvora-cloud.log").read_text()
        self.assertNotIn("MockKode", log)

    def test_share_alias_is_canonicalized_and_never_stored_or_logged(self):
        # Fixture buatan sendiri; host alias tidak pernah dihubungi modul.
        session = self.start(url="https://terasharelink.com/s/1FixtureMirror_123")
        self.assertEqual(session["open_url"], "https://www.terabox.com/s/1FixtureMirror_123")
        got = self.assisted.get(session["session_id"])
        self.assertIsNone(got["open_url"])
        log = (self.data.path("logs") / "genvora-cloud.log").read_text()
        internal = repr(self.assisted._sessions[session["session_id"]])
        for text in (json.dumps(got), log, internal):
            self.assertNotIn("terasharelink", text)
            self.assertNotIn("FixtureMirror", text)

    def test_invalid_link_and_limits_are_rejected(self):
        for kwargs in ({"url": "https://contoh.com/s/1abc"}, {"url": None},
                       {"max_bytes": 0}, {"max_bytes": True}, {"max_bytes": "100"},
                       {"max_duration_secs": 0}, {"max_duration_secs": 1.5}):
            with self.assertRaises(CloudError, msg=str(kwargs)):
                self.start(**kwargs)

    def test_one_active_session_new_start_replaces_waiting(self):
        first = self.start()
        second = self.start()
        self.assertNotEqual(first["session_id"], second["session_id"])
        old = self.assisted.get(first["session_id"])
        self.assertEqual(old["state"], "cancelled")
        self.assertIn("digantikan", old["message"])
        self.assertEqual(self.assisted.get(second["session_id"])["state"], "waiting")

    def test_ttl_cancel_and_unknown_session(self):
        session = self.ready()
        candidate = session["candidates"][0]["candidate_id"]
        self.clock.now += 2 * 3600
        expired = self.assisted.get(session["session_id"])
        self.assertEqual((expired["state"], expired["candidates"]), ("expired", []))
        self.assertIn("unduh ulang", expired["message"])
        with self.assertRaises(CloudError) as caught:
            self.assisted.claim(session["session_id"], candidate, "operasi-1", 10 ** 7, lambda v: True)
        self.assertEqual(caught.exception.code, "expired")

        session = self.start()
        self.assertEqual(self.assisted.cancel(session["session_id"])["state"], "cancelled")
        self.assertEqual(self.assisted.cancel(session["session_id"])["state"], "cancelled")
        with self.assertRaises(CloudError) as caught:
            self.assisted.get("sesi-tidak-dikenal")
        self.assertEqual(caught.exception.code, "not_found_or_expired")


class ScanTests(AssistedCase):
    def test_old_files_and_same_inode_are_ignored(self):
        self.write("lama.mp4")
        self.write("lama.mp4.crdownload")
        session = self.start()
        got = self.assisted.get(session["session_id"])
        self.assertEqual((got["state"], got["in_progress"], got["candidates"]), ("waiting", 0, []))
        (self.downloads / "lama.mp4").rename(self.downloads / "kelihatan-baru.mp4")
        self.assertEqual(self.assisted.get(session["session_id"])["state"], "waiting",
                         "inode lama yang diganti nama bukan unduhan sesi ini")

    def test_same_name_with_new_inode_is_new(self):
        self.write("film.mp4", b"lama" * 10)
        session = self.start()
        self.write("pengganti.bin", b"baru" * 30)
        os.replace(self.downloads / "pengganti.bin", self.downloads / "film.mp4")
        got = self.assisted.get(session["session_id"])
        self.assertEqual(got["state"], "ready")
        self.assertEqual(got["candidates"][0]["size_bytes"], 120)

    def test_hidden_symlink_directory_nested_and_empty_are_ignored(self):
        session = self.start()
        self.write(".sembunyi.mp4")
        self.write("di-luar.mp4", directory=self.root)
        (self.downloads / "tautan.mp4").symlink_to(self.root / "di-luar.mp4")
        (self.downloads / "folder.mp4").mkdir()
        self.write("sub/film.mp4")
        self.write("catatan.txt")
        self.write("kosong.mp4", b"")
        self.write("NYATA.MP4")
        got = self.assisted.get(session["session_id"])
        self.assertEqual(got["state"], "ready")
        self.assertEqual([c["name"] for c in got["candidates"]], ["NYATA.MP4"])
        self.assertEqual(set(got["candidates"][0]),
                         {"candidate_id", "name", "size_bytes", "duration_secs", "width", "height"})

    def test_new_partial_holds_ready_and_part_sibling_holds_final(self):
        session = self.start()
        self.write("satu.mp4")
        partial = self.write("dua.mp4.crdownload")
        got = self.assisted.get(session["session_id"])
        self.assertEqual((got["state"], got["in_progress"], len(got["candidates"])),
                         ("downloading", 1, 1))
        partial.unlink()
        self.assertEqual(self.assisted.get(session["session_id"])["state"], "ready")

        session = self.start()
        self.write("firefox.mp4")
        part = self.write("firefox.mp4.part")
        got = self.assisted.get(session["session_id"])
        self.assertEqual((got["state"], got["candidates"]), ("downloading", []))
        part.unlink()
        self.assertEqual(self.assisted.get(session["session_id"])["state"], "ready")

    def test_all_partial_suffixes_count_as_in_progress(self):
        session = self.start()
        for i, suffix in enumerate((".crdownload", ".part", ".partial", ".opdownload", ".tmp")):
            self.write(f"berkas-{i}{suffix}")
        (self.downloads / "safari.download").mkdir()  # bundel direktori Safari
        got = self.assisted.get(session["session_id"])
        self.assertEqual((got["state"], got["in_progress"]), ("downloading", 6))

    def test_stable_and_quiet_before_ready(self):
        assisted = self.make(stable_secs=3)
        session = self.start(assisted)
        path = self.write("film.mp4")
        self.assertEqual(assisted.get(session["session_id"])["state"], "waiting")
        self.clock.now += 2
        self.assertEqual(assisted.get(session["session_id"])["state"], "waiting")
        with open(path, "ab") as fh:  # masih tumbuh: jeda stabil mulai lagi
            fh.write(b"y" * 50)
        os.utime(path, (self.clock.now, self.clock.now))
        self.assertEqual(assisted.get(session["session_id"])["state"], "waiting")
        self.clock.now += 2
        self.assertEqual(assisted.get(session["session_id"])["state"], "waiting")
        self.clock.now += 1
        self.assertEqual(assisted.get(session["session_id"])["state"], "ready")

    def test_recent_mtime_is_not_quiet_yet(self):
        assisted = self.make(stable_secs=3)
        session = self.start(assisted)
        self.write("film.mp4", mtime=self.clock.now + 10)
        assisted.get(session["session_id"])
        self.clock.now += 12  # stabil teramati, tetapi mtime baru berumur 2 detik
        self.assertEqual(assisted.get(session["session_id"])["state"], "waiting")
        self.clock.now += 1
        self.assertEqual(assisted.get(session["session_id"])["state"], "ready")

    def test_choice_sorted_stable_ids_and_probe_cache(self):
        session = self.start()
        self.write("b.mp4")
        self.write("a.mkv")
        first = self.assisted.get(session["session_id"])
        second = self.assisted.get(session["session_id"])
        self.assertEqual(first["state"], "choice_required")
        self.assertEqual([c["name"] for c in first["candidates"]], ["a.mkv", "b.mp4"])
        self.assertEqual([c["candidate_id"] for c in first["candidates"]],
                         [c["candidate_id"] for c in second["candidates"]])
        self.assertEqual(len(self.probe.calls), 2, "polling tidak menjalankan probe berulang")

    def test_rejected_new_files_explain_themselves(self):
        session = self.start(max_bytes=1000)
        self.write("besar.mp4", b"x" * 2000)
        self.probe.by_name["rusak.mp4"] = probe_json(container="avi")
        self.probe.by_name["panjang.mp4"] = probe_json(duration="20000")
        self.write("rusak.mp4")
        self.write("panjang.mp4")
        got = self.assisted.get(session["session_id"])
        self.assertEqual((got["state"], got["candidates"]), ("waiting", []))
        for fragment in ("3 berkas baru diabaikan", "besar.mp4", "batas ukuran",
                         "rusak.mp4", "panjang.mp4", "batas impor"):
            self.assertIn(fragment, got["message"])
        self.assisted.get(session["session_id"])
        self.assertEqual(self.probe.calls.count("rusak.mp4"), 1)

    def test_unknown_duration_and_control_characters_in_name(self):
        session = self.start()
        self.probe.by_name["film\nbaru.mp4"] = probe_json(duration=None)
        self.write("film\nbaru.mp4")
        got = self.assisted.get(session["session_id"])
        self.assertEqual(got["state"], "ready")
        self.assertIsNone(got["candidates"][0]["duration_secs"])
        self.assertNotIn("\n", got["candidates"][0]["name"])

    def test_folder_vanishing_mid_session_keeps_waiting(self):
        session = self.start()
        shutil.rmtree(self.downloads)
        got = self.assisted.get(session["session_id"])
        self.assertEqual(got["state"], "waiting")
        self.assertIn("tidak dapat dibaca", got["message"])


class ClaimTests(AssistedCase):
    def claim(self, session, operation="operasi-1", max_bytes=10 ** 7, on_progress=None):
        return self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                                   operation, max_bytes, on_progress or (lambda v: True))

    def test_claim_copies_source_intact_then_complete_removes_it(self):
        session = self.ready(data=b"isi-video" * 40)
        seen = []
        result = self.claim(session, on_progress=lambda v: seen.append(v) or True)
        self.assertEqual(set(result), {"relative_path", "size_bytes", "display_name"})
        self.assertEqual(result["display_name"], "film.mp4")
        self.assertEqual((self.data.tmp / result["relative_path"]).read_bytes(), b"isi-video" * 40)
        self.assertTrue((self.downloads / "film.mp4").exists(), "sumber belum boleh disentuh")
        self.assertTrue(seen and all(0 < v <= 0.99 for v in seen))
        self.assertEqual(self.assisted.get(session["session_id"])["state"], "claimed")

        done = self.assisted.complete(session["session_id"], "operasi-1")
        self.assertEqual(done["state"], "completed")
        self.assertFalse((self.downloads / "film.mp4").exists())
        self.assertEqual(self.assisted.complete(session["session_id"], "operasi-1")["state"],
                         "completed", "complete idempoten")
        with self.assertRaises(CloudError) as caught:
            self.assisted.complete(session["session_id"], "operasi-lain")
        self.assertEqual(caught.exception.code, "already_claimed")

    def test_abort_removes_copy_keeps_source_and_releases_claim(self):
        session = self.ready()
        result = self.claim(session)
        got = self.assisted.abort(session["session_id"], "operasi-1")
        self.assertEqual((got["state"], got["candidates"], got["in_progress"]),
                         ("waiting", [], 0), "abort tidak memeriksa folder")
        self.assertFalse((self.data.tmp / result["relative_path"]).exists())
        self.assertTrue((self.downloads / "film.mp4").exists())
        self.assertEqual(self.assisted.abort(session["session_id"], "operasi-1")["state"], "waiting",
                         "abort tanpa klaim adalah no-op untuk pembersihan Core")
        got = self.assisted.get(session["session_id"])
        self.assertEqual(got["state"], "ready", "status berikutnya yang memeriksa lagi")
        self.assertTrue(self.claim(got, operation="operasi-2"))

    def test_claim_is_exclusive_and_claimed_session_is_locked(self):
        session = self.ready()
        self.claim(session)
        with self.assertRaises(CloudError) as caught:
            self.claim(session, operation="operasi-lain")
        self.assertEqual(caught.exception.code, "already_claimed")
        with self.assertRaises(CloudError) as caught:
            self.assisted.cancel(session["session_id"])
        self.assertEqual(caught.exception.code, "already_claimed")
        with self.assertRaises(CloudError) as caught:
            self.start()
        self.assertEqual(caught.exception.code, "busy")
        with self.assertRaises(CloudError) as caught:
            self.assisted.abort(session["session_id"], "operasi-lain")
        self.assertEqual(caught.exception.code, "already_claimed")

    def test_same_claim_can_be_repeated_and_restaged(self):
        session = self.ready()
        first = self.claim(session)
        self.assertEqual(self.claim(session), first)
        (self.data.tmp / first["relative_path"]).unlink()  # mis. salinan hilang
        again = self.claim(session)
        self.assertEqual(again, first)
        self.assertTrue((self.data.tmp / again["relative_path"]).exists())

    def test_claimed_session_does_not_expire_mid_import(self):
        session = self.ready()
        self.claim(session)
        self.clock.now += 3 * 3600
        self.assertEqual(self.assisted.get(session["session_id"])["state"], "claimed")
        self.assertEqual(self.assisted.complete(session["session_id"], "operasi-1")["state"],
                         "completed")

    def test_complete_never_deletes_changed_or_missing_source(self):
        session = self.ready()
        self.claim(session)
        with open(self.downloads / "film.mp4", "ab") as fh:
            fh.write(b"berubah")
        done = self.assisted.complete(session["session_id"], "operasi-1")
        self.assertEqual(done["state"], "completed")
        self.assertTrue((self.downloads / "film.mp4").exists())
        self.assertIn("tidak dihapus", done["message"])

        session = self.ready(name="kedua.mp4")
        self.claim(session, operation="operasi-2")
        (self.downloads / "kedua.mp4").unlink()
        self.assertEqual(self.assisted.complete(session["session_id"], "operasi-2")["state"],
                         "completed")

    def test_changed_or_symlink_candidate_is_refused(self):
        session = self.ready()
        path = self.downloads / "film.mp4"
        with open(path, "ab") as fh:
            fh.write(b"y" * 10)
        os.utime(path, (self.clock.now, self.clock.now))
        with self.assertRaises(CloudError) as caught:
            self.claim(session)
        self.assertEqual(caught.exception.code, "not_ready")
        self.assertEqual(list(self.data.tmp.iterdir()), [])
        got = self.assisted.get(session["session_id"])  # diperiksa ulang apa adanya
        self.assertEqual(got["candidates"][0]["size_bytes"], 110)

        path.unlink()
        self.write("di-luar.mp4", directory=self.root)
        path.symlink_to(self.root / "di-luar.mp4")
        with self.assertRaises(CloudError) as caught:
            self.claim(got, operation="operasi-2")
        self.assertEqual(caught.exception.code, "not_ready")
        self.assertEqual(list(self.data.tmp.iterdir()), [])

    def test_claim_limits_unknown_candidate_and_exclusive_tmp(self):
        session = self.ready()
        with self.assertRaises(CloudError) as caught:
            self.claim(session, max_bytes=10)
        self.assertEqual(caught.exception.code, "too_large")
        with self.assertRaises(CloudError) as caught:
            self.assisted.claim(session["session_id"], "kandidat-asing", "operasi-1",
                                10 ** 7, lambda v: True)
        self.assertEqual(caught.exception.code, "not_found_or_expired")
        stale = self.data.tmp / "operasi-1.assisted.part"
        stale.write_bytes(b"sisa-lama")
        with self.assertRaises(CloudError) as caught:
            self.claim(session)
        self.assertEqual(caught.exception.code, "busy")
        self.assertEqual(stale.read_bytes(), b"sisa-lama",
                         "berkas yang bukan dibuat klaim ini tidak dihapus")
        self.assertTrue((self.downloads / "film.mp4").exists())

    def test_disconnect_cancels_copy_and_cleans_tmp(self):
        session = self.ready(data=b"x" * (600 * 1024))
        with self.assertRaises(CloudError) as caught:
            self.claim(session, on_progress=lambda v: False)
        self.assertEqual(caught.exception.code, "cancelled")
        self.assertEqual(list(self.data.tmp.iterdir()), [])
        self.assertTrue((self.downloads / "film.mp4").exists())
        self.assertTrue(self.claim(self.assisted.get(session["session_id"])))

    def test_abort_during_copy_stops_it_instead_of_leaving_claim(self):
        session = self.ready(data=b"x" * (600 * 1024))
        started, release = threading.Event(), threading.Event()
        outcome = {}

        def on_progress(value):
            started.set()
            release.wait(5)
            return True

        def run_claim():
            try:
                outcome["claim"] = self.claim(session, on_progress=on_progress)
            except CloudError as e:
                outcome["claim"] = e.code

        def run_abort():
            outcome["abort"] = self.assisted.abort(session["session_id"], "operasi-1")["state"]

        claim_thread = threading.Thread(target=run_claim)
        claim_thread.start()
        self.assertTrue(started.wait(5))
        abort_thread = threading.Thread(target=run_abort)
        abort_thread.start()
        claim = self.assisted._sessions[session["session_id"]]["claim"]
        self.assertTrue(claim["cancel"].wait(5), "abort memasang tanda batal lebih dulu")
        release.set()
        claim_thread.join(5)
        abort_thread.join(5)
        self.assertEqual(outcome, {"claim": "cancelled", "abort": "waiting"})
        self.assertEqual(list(self.data.tmp.iterdir()), [])
        self.assertTrue((self.downloads / "film.mp4").exists())


class ReviewFixTests(AssistedCase):
    """Temuan review: anggaran/lock probe, backoff, gerbang klaim, karantina."""

    def test_probe_count_budget_per_poll_holds_ready(self):
        session = self.start()
        for name in "abcdef":
            self.write(f"{name}.mp4")
        first = self.assisted.get(session["session_id"])
        self.assertEqual(len(self.probe.calls), assisted_module.MAX_PROBES_PER_POLL)
        self.assertEqual(first["state"], "waiting",
                         "berkas stabil yang belum diprobe menahan ready/choice")
        self.assertIn("masih diperiksa", first["message"])
        second = self.assisted.get(session["session_id"])
        self.assertEqual((second["state"], len(second["candidates"])), ("choice_required", 6))
        self.assertEqual(len(self.probe.calls), 6)

    def test_probe_time_budget_stops_starting_new_probes(self):
        calls = []

        def slow(path):
            calls.append(Path(path).name)
            time.sleep(0.12)
            return probe_json()

        assisted = self.make(probe=slow)
        session = self.start(assisted)
        for name in "abc":
            self.write(f"{name}.mp4")
        with unittest.mock.patch.object(assisted_module, "PROBE_START_BUDGET_SECS", 0.05):
            got = assisted.get(session["session_id"])
        self.assertEqual(len(calls), 1, "probe pertama jalan, sisanya menunggu polling berikut")
        self.assertEqual(got["state"], "waiting")

    def test_probe_runs_outside_lock_and_cancel_wins(self):
        started, release = threading.Event(), threading.Event()
        calls = []

        def blocking(path):
            calls.append(Path(path).name)
            started.set()
            release.wait(5)
            return probe_json()

        assisted = self.make(probe=blocking)
        session = self.start(assisted)
        self.write("film.mp4")
        outcome = {}
        poll = threading.Thread(
            target=lambda: outcome.update(poll=assisted.get(session["session_id"])))
        poll.start()
        self.assertTrue(started.wait(5))
        # Polling lain dan cancel tidak menunggu probe; probe tidak didobel.
        other = threading.Thread(
            target=lambda: outcome.update(other=assisted.get(session["session_id"])))
        other.start()
        other.join(5)
        self.assertFalse(other.is_alive(), "get lain tidak boleh terkunci probe")
        self.assertEqual((outcome["other"]["state"], len(calls)), ("waiting", 1))
        self.assertEqual(assisted.cancel(session["session_id"])["state"], "cancelled")
        release.set()
        poll.join(5)
        self.assertEqual(outcome["poll"]["state"], "cancelled",
                         "hasil probe sesi yang sudah batal dibuang sesudah revalidasi")
        self.assertEqual(outcome["poll"]["candidates"], [])

    def test_transient_probe_failure_backs_off_then_retries(self):
        calls = []

        def flaky(path):
            calls.append(Path(path).name)
            if len(calls) <= 2:
                raise ProbeTransient("FFprobe terlalu lama memeriksa berkas ini")
            return probe_json()

        assisted = self.make(probe=flaky)
        session = self.start(assisted)
        self.write("film.mp4")
        got = assisted.get(session["session_id"])
        self.assertEqual(got["state"], "waiting")
        self.assertIn("menunggu pemeriksaan ulang FFprobe", got["message"])
        self.clock.now += 4
        assisted.get(session["session_id"])
        self.assertEqual(len(calls), 1, "backoff pertama 5 detik dihormati")
        self.clock.now += 1
        assisted.get(session["session_id"])
        self.assertEqual(len(calls), 2)
        self.clock.now += 9
        assisted.get(session["session_id"])
        self.assertEqual(len(calls), 2, "backoff kedua 10 detik")
        self.clock.now += 1
        self.assertEqual(assisted.get(session["session_id"])["state"], "ready",
                         "kegagalan sementara tidak pernah jadi penolakan permanen")

    def test_transient_backoff_does_not_hold_other_candidate(self):
        def probe(path):
            if Path(path).name == "lambat.mp4":
                raise ProbeTransient("FFprobe terlalu lama memeriksa berkas ini")
            return probe_json()

        assisted = self.make(probe=probe)
        session = self.start(assisted)
        self.write("film.mp4")
        self.write("lambat.mp4")
        got = assisted.get(session["session_id"])
        self.assertEqual((got["state"], [c["name"] for c in got["candidates"]]),
                         ("ready", ["film.mp4"]))
        self.assertIn("lambat.mp4", got["message"])

    def test_ffprobe_timeout_and_spawn_failure_are_transient(self):
        script = self.root / "ffprobe-lambat"
        script.write_text("#!/bin/sh\nexec sleep 5\n")
        script.chmod(0o755)
        with self.assertRaises(ProbeTransient):
            run_ffprobe(self.downloads / "film.mp4", binary=str(script), timeout=0.2)
        with self.assertRaises(ProbeTransient):
            run_ffprobe(self.downloads / "film.mp4", binary="ffprobe-tidak-ada-genvora")
        script.write_text("#!/bin/sh\nexit 1\n")
        with self.assertRaises(ProbeRejected) as caught:
            run_ffprobe(self.downloads / "film.mp4", binary=str(script), timeout=5)
        self.assertNotIsInstance(caught.exception, ProbeTransient,
                                 "keluar bukan nol adalah vonis isi, bukan kegagalan sementara")

    def test_new_claim_light_check_requires_ready_or_choice(self):
        session = self.ready()
        partial = self.write("lain.mp4.crdownload")
        with self.assertRaises(CloudError) as caught:
            self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                                "operasi-1", 10 ** 7, lambda v: True)
        self.assertEqual((caught.exception.code, caught.exception.retryable), ("not_ready", True))
        self.assertEqual(list(self.data.tmp.iterdir()), [])
        partial.unlink()
        self.write("belum-diprobe.mp4")
        calls = len(self.probe.calls)
        with self.assertRaises(CloudError) as caught:
            self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                                "operasi-1", 10 ** 7, lambda v: True)
        self.assertEqual(caught.exception.code, "not_ready")
        self.assertEqual(len(self.probe.calls), calls, "cek klaim ringan, tanpa FFprobe")
        got = self.assisted.get(session["session_id"])
        self.assertEqual(got["state"], "choice_required")
        self.assertTrue(self.assisted.claim(
            session["session_id"], session["candidates"][0]["candidate_id"],
            "operasi-1", 10 ** 7, lambda v: True))

    def test_abort_does_not_scan_or_probe(self):
        session = self.ready()
        self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                            "operasi-1", 10 ** 7, lambda v: True)
        self.write("baru.mp4")
        self.write("jalan.mp4.crdownload")
        calls = len(self.probe.calls)
        got = self.assisted.abort(session["session_id"], "operasi-1")
        self.assertEqual((got["state"], got["candidates"], got["in_progress"]), ("waiting", [], 0))
        self.assertEqual(len(self.probe.calls), calls)
        got = self.assisted.get(session["session_id"])
        self.assertEqual((got["state"], got["in_progress"]), ("downloading", 1))

    def test_complete_lstat_error_is_unavailable_not_missing(self):
        session = self.ready()
        self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                            "operasi-1", 10 ** 7, lambda v: True)
        with unittest.mock.patch.object(assisted_module.os, "lstat",
                                        side_effect=PermissionError("mock")):
            with self.assertRaises(CloudError) as caught:
                self.assisted.complete(session["session_id"], "operasi-1")
        self.assertEqual((caught.exception.code, caught.exception.retryable),
                         ("unavailable", True))
        self.assertEqual(self.assisted.get(session["session_id"])["state"], "claimed",
                         "klaim utuh untuk dicoba lagi")
        self.assertTrue((self.downloads / "film.mp4").exists())
        self.assertEqual(self.assisted.complete(session["session_id"], "operasi-1")["state"],
                         "completed")
        self.assertEqual(list(self.downloads.iterdir()), [], "tidak ada sisa karantina")

    def test_complete_quarantine_never_deletes_swapped_file(self):
        session = self.ready()
        self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                            "operasi-1", 10 ** 7, lambda v: True)
        real_rename = os.rename

        def swap_then_rename(source, target):
            Path(source).unlink()
            Path(source).write_bytes(b"berkas-pengganti" * 20)
            return real_rename(source, target)

        with unittest.mock.patch.object(assisted_module.os, "rename", swap_then_rename):
            done = self.assisted.complete(session["session_id"], "operasi-1")
        self.assertEqual(done["state"], "completed")
        self.assertIn("tidak dihapus", done["message"])
        self.assertEqual((self.downloads / "film.mp4").read_bytes(), b"berkas-pengganti" * 20,
                         "pengganti yang menyelinap dikembalikan ke namanya")
        self.assertEqual([p.name for p in self.downloads.iterdir()], ["film.mp4"])

    def test_complete_quarantine_unlink_failure_is_retryable(self):
        session = self.ready()
        self.assisted.claim(session["session_id"], session["candidates"][0]["candidate_id"],
                            "operasi-1", 10 ** 7, lambda v: True)
        with unittest.mock.patch.object(assisted_module.os, "unlink",
                                        side_effect=PermissionError("mock")):
            with self.assertRaises(CloudError) as caught:
                self.assisted.complete(session["session_id"], "operasi-1")
        self.assertEqual(caught.exception.code, "unavailable")
        names = [p.name for p in self.downloads.iterdir()]
        self.assertEqual(len(names), 1)
        self.assertTrue(names[0].startswith(".genvora-cloud-hapus-"))
        self.assertEqual(self.assisted.complete(session["session_id"], "operasi-1")["state"],
                         "completed", "percobaan lagi melanjutkan karantina yang sama")
        self.assertEqual(list(self.downloads.iterdir()), [])

    def test_system_folder_policy(self):
        assisted = self.make(home="/home/pengguna")
        for denied in ("/", "/home", "/Users", "/mnt", "/media", "/etc", "/etc/unduhan",
                       "/usr/local", "/var", "/var/log", "/var/www", "/opt/app", "/srv/x",
                       "/root", "/root/Downloads", "/proc", "/sys", "/run/user",
                       "/private/var/log", "/Library/x"):
            self.assertTrue(assisted._is_system_dir(Path(denied)), denied)
        for allowed in ("/tmp", "/tmp/unduhan", "/var/tmp", "/var/tmp/unduhan",
                        "/home/pengguna", "/home/pengguna/Downloads", "/home/lain/Downloads",
                        "/Users/pengguna/Downloads", "/mnt/disk/Downloads",
                        "/media/pengguna/usb", "/data/Downloads"):
            self.assertFalse(assisted._is_system_dir(Path(allowed)), allowed)
        self.assertFalse(self.make(home="/root")._is_system_dir(Path("/root/Downloads")),
                         "rumah operator root sendiri boleh")
        var_home = self.make(home="/var/home/pengguna")
        self.assertFalse(var_home._is_system_dir(Path("/var/home/pengguna/Downloads")))
        self.assertTrue(var_home._is_system_dir(Path("/var/home/lain/Downloads")))


@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"),
                     "butuh ffmpeg + ffprobe lokal untuk fixture nyata")
class RealFfprobeTests(AssistedCase):
    def test_real_ffprobe_accepts_fixture_video_and_rejects_garbage(self):
        fixture = self.root / "fixture.mp4"
        subprocess.run(
            ["ffmpeg", "-v", "error", "-f", "lavfi",
             "-i", "testsrc=duration=1:size=128x72:rate=10",
             "-c:v", "mpeg4", "-y", str(fixture)],
            check=True, timeout=60, stdin=subprocess.DEVNULL)
        assisted = self.make(clock=time.time, probe=None)
        self.assertTrue(assisted.capabilities()["assisted_download"])
        session = self.start(assisted)
        shutil.copy(fixture, self.downloads / "film.mp4")
        (self.downloads / "rusak.mp4").write_bytes(b"ini bukan video sama sekali" * 10)
        got = assisted.get(session["session_id"])
        self.assertEqual(got["state"], "ready", got)
        candidate = got["candidates"][0]
        self.assertEqual((candidate["name"], candidate["width"], candidate["height"]),
                         ("film.mp4", 128, 72))
        self.assertAlmostEqual(candidate["duration_secs"], 1.0, delta=0.3)
        self.assertIn("rusak.mp4", got["message"])
        result = assisted.claim(session["session_id"], candidate["candidate_id"],
                                "operasi-nyata", 10 ** 7, lambda v: True)
        self.assertEqual(result["size_bytes"], fixture.stat().st_size)
        assisted.complete(session["session_id"], "operasi-nyata")
        self.assertFalse((self.downloads / "film.mp4").exists())
        self.assertTrue((self.downloads / "rusak.mp4").exists())


class HttpTests(AssistedCase):
    def setUp(self):
        super().setUp()
        # Tanpa kredensial Open Platform: unduhan terbantu tetap bekerja.
        self.service = CloudService(
            self.root / "data-http", clock=self.clock,
            assisted_options={"home": self.home, "probe": self.probe, "stable_secs": 0,
                              "environ": {"GENVORA_CLOUD_DOWNLOADS_DIR": str(self.downloads)}})
        self.server = server_module.make_server(self.service, port=0)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def call(self, method, path, body=None):
        req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}{path}",
            data=json.dumps(body).encode() if body is not None else None,
            headers={"Content-Type": "application/json"}, method=method)
        try:
            with urllib.request.urlopen(req, timeout=5) as resp:
                return resp.status, resp.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    def test_assisted_protocol_over_http_without_credentials(self):
        caps = json.loads(self.call("GET", "/v1/capabilities")[1])
        self.assertEqual(caps["auth"], "unavailable")
        self.assertTrue(caps["assisted_download"])
        self.assertEqual(caps["downloads_dir"], str(self.downloads.resolve()))
        self.assertIsNone(caps["assisted_reason"])
        self.assertFalse(caps["resolve"] or caps["stream"] or caps["temp_download"])
        health = json.loads(self.call("GET", "/health")[1])
        self.assertEqual((health["version"], health["protocol"]), ("1.0.0", 1))

        status, body = self.call("POST", "/v1/assisted/sessions",
                                 {"url": LINK, "max_bytes": 10 ** 7, "max_duration_secs": 10800})
        self.assertEqual(status, 200)
        session = json.loads(body)
        self.assertEqual(session["open_url"], LINK)
        sid = session["session_id"]
        self.assertEqual(json.loads(self.call("GET", f"/v1/assisted/sessions/{sid}")[1])["state"],
                         "waiting")
        self.write("film.mp4", b"isi" * 50)
        got = json.loads(self.call("GET", f"/v1/assisted/sessions/{sid}")[1])
        self.assertEqual(got["state"], "ready")
        self.assertIsNone(got["open_url"])

        status, body = self.call("POST", f"/v1/assisted/sessions/{sid}/claim",
                                 {"candidate_id": "kandidat-asing", "operation_id": "operasi-x",
                                  "max_bytes": 10 ** 7})
        lines = [json.loads(line) for line in body.splitlines()]
        self.assertEqual(lines[-1]["type"], "error")
        self.assertEqual(lines[-1]["error"]["code"], "not_found_or_expired")

        status, body = self.call("POST", f"/v1/assisted/sessions/{sid}/claim",
                                 {"candidate_id": got["candidates"][0]["candidate_id"],
                                  "operation_id": "operasi-http", "max_bytes": 10 ** 7})
        lines = [json.loads(line) for line in body.splitlines()]
        self.assertEqual(lines[0]["type"], "progress")
        self.assertEqual(lines[-1]["type"], "result")
        self.assertEqual(lines[-1]["data"]["display_name"], "film.mp4")
        self.assertTrue((self.downloads / "film.mp4").exists())
        done = json.loads(self.call("POST", f"/v1/assisted/sessions/{sid}/complete",
                                    {"operation_id": "operasi-http"})[1])
        self.assertEqual(done["state"], "completed")
        self.assertFalse((self.downloads / "film.mp4").exists())

        session = json.loads(self.call("POST", "/v1/assisted/sessions",
                                       {"url": LINK, "max_bytes": 10 ** 7,
                                        "max_duration_secs": 10800})[1])
        cancelled = json.loads(self.call(
            "POST", f"/v1/assisted/sessions/{session['session_id']}/cancel", {})[1])
        self.assertEqual(cancelled["state"], "cancelled")
        status, body = self.call("POST", "/v1/assisted/sessions",
                                 {"url": "https://contoh.com/s/1abc", "max_bytes": 10 ** 7,
                                  "max_duration_secs": 10800})
        self.assertEqual((status, json.loads(body)["error"]["code"]), (400, "invalid_link"))


if __name__ == "__main__":
    unittest.main()
