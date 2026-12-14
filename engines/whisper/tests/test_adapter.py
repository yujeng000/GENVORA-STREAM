"""Menguji adapter FasterWhisperTranscriber terhadap modul faster_whisper PALSU (stub).

Tujuannya memastikan cara memanggil API faster-whisper (argumen, pemetaan hasil) benar tanpa model.
Ini BUKAN pengganti uji dengan model sungguhan (lihat README engines/whisper)."""
import os
import sys
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


class StubSeg:
    def __init__(self, start, end, text):
        self.start, self.end, self.text = start, end, text


class StubInfo:
    language, language_probability, duration = "id", 0.93, 12.5


class StubModel:
    last = None

    def __init__(self, model_size_or_path, device="auto", compute_type="default", download_root=None):
        self.init_args = (model_size_or_path, device, compute_type, download_root)
        self.calls = []
        StubModel.last = self

    def transcribe(self, audio, language=None, vad_filter=False, beam_size=5, **kw):
        self.calls.append({"audio": audio, "language": language, "vad_filter": vad_filter, "beam_size": beam_size})
        return iter([StubSeg(0.0, 2.5, " Halo dunia"), StubSeg(2.5, 5.0, " Apa kabar")]), StubInfo()


class AdapterTest(unittest.TestCase):
    def setUp(self):
        self._saved = sys.modules.get("faster_whisper")
        mod = types.ModuleType("faster_whisper")
        mod.WhisperModel = StubModel
        sys.modules["faster_whisper"] = mod
        sys.modules.pop("transcriber", None)

    def tearDown(self):
        if self._saved is None:
            sys.modules.pop("faster_whisper", None)
        else:
            sys.modules["faster_whisper"] = self._saved
        sys.modules.pop("transcriber", None)

    def test_passes_model_options_and_maps_results(self):
        from transcriber import FasterWhisperTranscriber
        t = FasterWhisperTranscriber("small", "cpu", "int8", "/models/whisper")
        self.assertEqual(StubModel.last.init_args, ("small", "cpu", "int8", "/models/whisper"))
        self.assertEqual((t.name, t.model_name, t.loaded), ("faster-whisper", "small", True))

        meta, segs = t.transcribe("/audio/a.wav", "id")
        self.assertEqual(meta, {"language": "id", "language_probability": 0.93, "duration": 12.5})
        self.assertEqual(list(segs), [(0.0, 2.5, " Halo dunia"), (2.5, 5.0, " Apa kabar")])
        call = StubModel.last.calls[0]
        self.assertEqual((call["audio"], call["language"], call["vad_filter"]), ("/audio/a.wav", "id", True))

    def test_auto_language_is_none(self):
        from transcriber import FasterWhisperTranscriber
        t = FasterWhisperTranscriber()
        t.transcribe("/audio/a.wav", None)
        self.assertIsNone(StubModel.last.calls[0]["language"], "bahasa otomatis harus diteruskan sebagai None")

    def test_works_through_the_real_server(self):
        import json, http.client, tempfile, threading, wave
        from server import make_server
        from transcriber import FasterWhisperTranscriber
        with tempfile.TemporaryDirectory() as d:
            wav = os.path.join(d, "a.wav")
            with wave.open(wav, "wb") as w:
                w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(b"\0\0" * 16000)
            srv = make_server(FasterWhisperTranscriber("tiny"), d, "127.0.0.1", 0)
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            try:
                c = http.client.HTTPConnection("127.0.0.1", srv.server_address[1], timeout=10)
                c.request("POST", "/transcribe", body=json.dumps({"audio_path": wav, "language": None}),
                          headers={"Content-Type": "application/json"})
                lines = [json.loads(x) for x in c.getresponse().read().decode().splitlines() if x.strip()]
                data = lines[-1]["data"]
                self.assertEqual((lines[-1]["type"], data["engine"], data["model"], data["language"]), ("result", "faster-whisper", "tiny", "id"))
                self.assertEqual([s["text"] for s in data["segments"]], ["Halo dunia", "Apa kabar"])
            finally:
                srv.shutdown(); srv.server_close()


if __name__ == "__main__":
    unittest.main()
