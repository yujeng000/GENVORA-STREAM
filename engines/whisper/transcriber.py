"""Backend transkripsi. Antarmuka: transcribe(path, language) -> (info, iterator of (start, end, text))."""
import re
import shutil
import subprocess
import tempfile
import time
import wave
from pathlib import Path
from typing import Iterator, Optional, Tuple

Segment = Tuple[float, float, str]

LOG_LIMIT = 64 * 1024  # byte stderr whisper-cli yang paling banyak dibaca ke memori


def _read_log_ends(err, limit: int = LOG_LIMIT) -> str:
    """Baca awal+akhir log stderr saja (total <= limit byte).

    Awal memuat baris deteksi bahasa, akhir memuat sebab kegagalan; bagian tengah
    log proses yang sangat panjang tidak perlu masuk memori.
    """
    err.seek(0, 2)
    size = err.tell()
    if size <= limit:
        err.seek(0)
        data = err.read()
    else:
        half = limit // 2
        err.seek(0)
        head = err.read(half)
        err.seek(size - (limit - half))
        data = head + err.read(limit - half)
    return data.decode("utf-8", "replace")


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


class WhisperCppTranscriber:
    """ASR memakai biner `whisper-cli` dari whisper.cpp. Satu proses per job; model tidak diunduh otomatis."""

    name = "whisper.cpp"
    loaded = True
    LINE = re.compile(r"^\[(\d+):(\d\d):(\d\d\.\d+) --> (\d+):(\d\d):(\d\d\.\d+)\]\s*(.*)$")
    DETECTED = re.compile(r"auto-detected language: (\w+) \(p = ([\d.]+)\)")

    def __init__(self, binary: str, model: str, vad_model: Optional[str] = None, threads: Optional[int] = None):
        found = shutil.which(binary)
        if not found:
            raise SystemExit(f"whisper-cli tidak ditemukan: {binary}")
        for path in filter(None, (model, vad_model)):
            if not Path(path).is_file():
                raise SystemExit(f"file model tidak ditemukan: {path}")
        self.binary, self.model, self.vad_model, self.threads = found, model, vad_model, threads
        self.model_name = Path(model).stem

    def command(self, audio_path: str, language: Optional[str]):
        # bawaan whisper-cli adalah "en", jadi deteksi otomatis harus diminta eksplisit
        lang = language.split("-")[0] if language else "auto"
        cmd = [self.binary, "-m", self.model, "-f", audio_path, "-l", lang]
        if self.vad_model:
            cmd += ["--vad", "-vm", self.vad_model]
        if self.threads:
            cmd += ["-t", str(self.threads)]
        return cmd

    def transcribe(self, audio_path: str, language: Optional[str]):
        with wave.open(audio_path, "rb") as w:
            duration = w.getnframes() / float(w.getframerate())
        # "und" diganti setelah proses selesai bila deteksi otomatis dipakai
        meta = {"language": language or "und", "language_probability": None, "duration": duration}

        def gen() -> Iterator[Segment]:
            # stderr ke file agar pipa tidak penuh dan membuat proses macet
            with tempfile.TemporaryFile() as err:
                proc = subprocess.Popen(self.command(audio_path, language), stdout=subprocess.PIPE, stderr=err)
                try:
                    for raw in proc.stdout:
                        m = self.LINE.match(raw.decode("utf-8", "replace").strip())
                        if m:
                            h1, m1, s1, h2, m2, s2, text = m.groups()
                            yield (int(h1) * 3600 + int(m1) * 60 + float(s1),
                                   int(h2) * 3600 + int(m2) * 60 + float(s2), text)
                    code = proc.wait()
                    log = _read_log_ends(err)
                    if code != 0:
                        raise RuntimeError(f"whisper-cli keluar dengan kode {code}: {log[-500:]}")
                    found = self.DETECTED.search(log)
                    if found and not language:
                        meta["language"], meta["language_probability"] = found.group(1), float(found.group(2))
                finally:
                    if proc.poll() is None:  # dibatalkan
                        proc.kill()
                        proc.wait()
                    proc.stdout.close()

        return meta, gen()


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
