import os
import sys
import tempfile
import unittest
import wave
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from transcriber import WhisperCppTranscriber, _read_log_ends  # noqa: E402


class WhisperCppTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        d = Path(self.tmp.name)
        self.model = d / "ggml-small.bin"
        self.model.write_bytes(b"x")
        self.wav = str(d / "a.wav")
        with wave.open(self.wav, "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(16000)
            w.writeframes(b"\0\0" * 16000)
        self.dir = d

    def tearDown(self):
        self.tmp.cleanup()

    def engine(self, body):
        cli = self.dir / "whisper-cli"
        cli.write_text(f"#!{sys.executable}\nimport sys, time\n{body}\n")
        os.chmod(cli, 0o755)
        return WhisperCppTranscriber(str(cli), str(self.model))

    def test_parses_segments_and_detected_language(self):
        e = self.engine(
            'print("[00:00:00.000 --> 00:00:01.500]   Halo")\n'
            'print("[01:00:02.000 --> 01:00:03.000]   dunia")\n'
            'print("x: auto-detected language: ja (p = 0.900000)", file=sys.stderr)'
        )
        meta, segs = e.transcribe(self.wav, None)
        self.assertEqual(list(segs), [(0.0, 1.5, "Halo"), (3602.0, 3603.0, "dunia")])
        self.assertEqual((meta["language"], meta["language_probability"], meta["duration"]), ("ja", 0.9, 1.0))

    def test_stderr_read_is_capped_to_head_and_tail(self):
        with tempfile.TemporaryFile() as err:
            err.write(b"AWAL" + b"x" * 500_000 + b"AKHIR")
            log = _read_log_ends(err, limit=1024)
        self.assertLessEqual(len(log.encode()), 1024)
        self.assertTrue(log.startswith("AWAL") and log.endswith("AKHIR"))
        with tempfile.TemporaryFile() as err:
            err.write("pendek".encode())
            self.assertEqual(_read_log_ends(err, limit=1024), "pendek")

    def test_huge_stderr_still_detects_language_and_reports_tail(self):
        e = self.engine(
            'print("x: auto-detected language: ja (p = 0.900000)", file=sys.stderr)\n'
            'sys.stderr.write("x" * 500000)\n'
            'print("[00:00:00.000 --> 00:00:01.000]   Halo")'
        )
        meta, segs = e.transcribe(self.wav, None)
        self.assertEqual(list(segs), [(0.0, 1.0, "Halo")])
        self.assertEqual(meta["language"], "ja", "deteksi di awal log tidak boleh hilang oleh batas baca")
        _, segs = self.engine('sys.stderr.write("x" * 500000 + "SEBAB-GAGAL")\nsys.exit(2)').transcribe(self.wav, None)
        with self.assertRaises(RuntimeError) as cm:
            list(segs)
        self.assertIn("SEBAB-GAGAL", str(cm.exception))

    def test_language_flag(self):
        e = self.engine("")
        self.assertEqual(e.command("a", None)[-1], "auto")
        self.assertEqual(e.command("a", "pt-br")[-1], "pt")

    def test_failure_raises(self):
        _, segs = self.engine("sys.exit(2)").transcribe(self.wav, None)
        with self.assertRaises(RuntimeError):
            list(segs)

    def test_close_kills_process(self):
        e = self.engine('print("[00:00:00.000 --> 00:00:01.000] a", flush=True)\ntime.sleep(60)')
        _, segs = e.transcribe(self.wav, "en")
        next(segs)
        segs.close()  # harus kembali segera, bukan menunggu 60 detik


if __name__ == "__main__":
    unittest.main()
