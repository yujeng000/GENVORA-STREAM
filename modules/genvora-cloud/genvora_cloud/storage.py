"""Direktori data modul, izin berkas rahasia, tulis atomik, dan log modul.

Data modul tinggal di bawah storage Core
(``storage/modules/genvora-cloud/data/``) agar cadangan ``storage/`` tetap
satu kesatuan dan berkas sementara satu filesystem dengan Pustaka. Satu-
satunya sentuhan modul di luar direktori ini adalah unduhan terbantu:
membaca folder unduhan operator selama sesi dan menghapus berkas terpilih
di sana hanya sesudah Core memastikan videonya masuk Pustaka.

Jujur soal batas: stdlib Python tidak memberi enkripsi at-rest yang layak
dan modul ini tidak mengarang kripto sendiri. Kredensial dan token
dilindungi izin sistem operasi (direktori 0700, berkas 0600) dan loopback.
"""
import json
import os
import threading
import time
from pathlib import Path

SUBDIRS = ("config", "credentials", "sessions", "cache", "tmp", "logs")
PRIVATE_DIRS = ("credentials", "sessions")
MAX_LOG_BYTES = 1024 * 1024


class DataRoot:
    def __init__(self, root):
        self.root = Path(root).resolve()
        for name in SUBDIRS:
            path = self.root / name
            path.mkdir(parents=True, exist_ok=True)
            if name in PRIVATE_DIRS:
                os.chmod(path, 0o700)
        self._log_lock = threading.Lock()

    def path(self, *parts):
        return self.root.joinpath(*parts)

    @property
    def tmp(self):
        return self.root / "tmp"

    def cleanup_stale_tmp(self, older_than_secs=24 * 3600):
        """Hapus sisa unduhan lama saat modul start; data lain tidak disentuh."""
        now = time.time()
        for entry in self.tmp.iterdir():
            try:
                if entry.is_file() and now - entry.stat().st_mtime > older_than_secs:
                    entry.unlink()
            except OSError:
                pass

    def log(self, message):
        """Satu baris log modul. Pemanggil wajib tidak memasukkan rahasia/URL.

        Log dibatasi: sesudah 1 MB berkas lama digeser menjadi ``.1``
        (satu generasi), jadi log tidak tumbuh tanpa batas.
        """
        line = f"{time.strftime('%Y-%m-%dT%H:%M:%S')} {message}\n"
        target = self.root / "logs" / "genvora-cloud.log"
        with self._log_lock:
            try:
                if target.exists() and target.stat().st_size > MAX_LOG_BYTES:
                    os.replace(target, target.with_suffix(".log.1"))
                with open(target, "a", encoding="utf-8") as fh:
                    fh.write(line)
            except OSError:
                pass  # log gagal tidak boleh menjatuhkan modul


def write_private_json(path, obj):
    """Tulis JSON rahasia secara atomik dengan izin 0600 sejak awal."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + f".tmp{os.getpid()}")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(obj, fh)
            fh.write("\n")
        os.chmod(tmp, 0o600)
        os.replace(tmp, path)
    except BaseException:
        try:
            tmp.unlink()
        except OSError:
            pass
        raise


def write_json_atomic(path, obj):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + f".tmp{os.getpid()}")
    tmp.write_text(json.dumps(obj, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def read_json(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def permissions_too_open(path):
    """True bila berkas rahasia bisa dibaca grup/pengguna lain (POSIX)."""
    if os.name != "posix":
        return False
    try:
        return bool(Path(path).stat().st_mode & 0o077)
    except OSError:
        return False
