"""Backend transkripsi. Antarmuka: transcribe(path, language) -> (info, iterator of (start, end, text))."""
import time
import wave
from typing import Iterator, Optional, Tuple

Segment = Tuple[float, float, str]


class FasterWhisperTranscriber:
    """ASR sungguhan memakai faster-whisper (CTranslate2). Model diunduh otomatis saat pertama dipakai."""

    name = "faster-whisper"

    def __init__(self, model: str = "small", device: str = "auto", compute_type: str = "auto", model_dir: Optional[str] = None):
        try:
            from faster_whisper import WhisperModel
        except ImportError as e:  # pragma: no cover - tergantung lingkungan
            raise SystemExit("faster-whisper belum terpasang. Jalankan: pip install -r requirements.txt") from e
        self.model_name = model
        self._model = WhisperModel(model, device=device, compute_type=compute_type, download_root=model_dir)
        self.loaded = True

    def transcribe(self, audio_path: str, language: Optional[str]):
        segments, info = self._model.transcribe(audio_path, language=language, vad_filter=True, beam_size=5)
        meta = {
            "language": info.language,
            "language_probability": float(info.language_probability),
            "duration": float(info.duration),
        }
        return meta, ((float(s.start), float(s.end), s.text) for s in segments)


class FakeTranscriber:
    """Pengganti deterministik untuk test dan demo tanpa model: satu segmen setiap `step` detik."""

    name = "fake"
    model_name = "fake"
    loaded = True

    def __init__(self, delay: float = 0.0, step: float = 3.0):
        self.delay, self.step = delay, step
        self.started = 0
        self.finished = 0
        self.closed = 0  # generator ditutup sebelum selesai (mis. klien memutus koneksi)

    def transcribe(self, audio_path: str, language: Optional[str]):
        with wave.open(audio_path, "rb") as w:
            duration = w.getnframes() / float(w.getframerate())
        self.started += 1
        meta = {"language": language or "en", "language_probability": 0.99, "duration": duration}

        def gen() -> Iterator[Segment]:
            completed = False
            try:
                t, i = 0.0, 0
                while t < duration:
                    if self.delay:
                        time.sleep(self.delay)
                    end = min(t + self.step, duration)
                    i += 1
                    yield (t, end, f" Segmen uji {i}")
                    t = end
                completed = True
                self.finished += 1
            finally:
                if not completed:
                    self.closed += 1

        return meta, gen()
