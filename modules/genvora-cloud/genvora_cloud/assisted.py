"""Unduhan terbantu resmi: pengguna mengunduh sendiri, modul menjemput berkasnya.

Alur gratis GenVora-Cloud v1.0.0, tanpa kredensial aplikasi dan tanpa
jaringan dari modul: tautan divalidasi ketat secara sintaktis
(``parse_assisted_share_link``; hostname berbagi persis pada allowlist modul,
yang selain situs resmi tidak diklaim resmi dan tidak pernah dihubungi atau
di-resolve DNS-nya), lalu kodenya dibangun ulang menjadi URL kanonis situs
resmi dan bentuk kanonisnya dikembalikan
sekali untuk dibuka pengguna sendiri di browsernya (login, kode ekstraksi,
dan klik unduh semuanya di situs resmi), lalu modul mengawasi folder unduhan
operator selama sesi itu saja. URL tidak pernah di-fetch, disimpan, atau
dilog; tidak ada cookie, password, token sesi, proxy, atau kode pihak
ketiga di jalur ini.

Pengawasan sengaja sempit: hanya folder yang dikonfigurasi operator (env,
XDG user-dirs, atau ``~/Downloads``), nonrekursif, dan tanpa thread
pengawas. Pemicu pemeriksaannya persis tiga: baseline saat sesi dibuat,
pemeriksaan penuh (termasuk FFprobe berbatas anggaran, di luar lock) saat
status sesi aktif diminta, dan cek ringan tanpa FFprobe sebelum klaim baru.
``cancel``/``complete``/``abort`` tidak memeriksa folder. Baseline nama + identitas
(dev, ino) diambil saat sesi mulai, jadi berkas lama dan inode yang sama
sengaja diabaikan — konsekuensinya berkas harus diunduh *sesudah* sesi
dimulai. Berkas baru wajib stabil dan tenang, lolos FFprobe lokal berbatas,
dan berada dalam batas ukuran/durasi Core sebelum menjadi kandidat.

Impornya dua langkah supaya sumber pengguna tidak pernah hilang pada
kegagalan: ``claim`` menyalin berkas terpilih secara aman ke ``tmp/`` modul
(sumber utuh), Core memfinalisasi salinan itu ke Pustaka, dan hanya
``complete`` sesudahnya yang menghapus sumber — itu pun hanya bila
identitasnya masih persis sama. ``abort`` membuang salinan dan melepas
klaim. Harga kejujurannya: selama impor berjalan ada dua salinan di disk.
"""
import json
import math
import os
import re
import secrets
import shutil
import stat
import subprocess
import threading
import time
from pathlib import Path

from .protocol import CloudError
from .resolver import parse_assisted_share_link

SESSION_TTL_SECS = 2 * 3600
DEFAULT_STABLE_SECS = 3.0
MAX_STABLE_SECS = 60.0
MAX_CANDIDATES = 32
MAX_SESSIONS = 8
CHUNK_BYTES = 256 * 1024
VIDEO_EXTENSIONS = (".mp4", ".mov", ".m4v", ".mkv", ".webm")
# Berkas sebagian browser/unduhan umum: Chrome/Edge .crdownload, Firefox
# .part, Safari .download, Opera .opdownload, dan bentuk generik lain.
PARTIAL_SUFFIXES = (".crdownload", ".part", ".partial", ".download", ".opdownload", ".tmp")
# Batas kewajaran probe sama dengan Core (core/src/media.rs): media normal
# yang panjang tetap lolos, metadata mustahil ditolak lebih awal.
PROBE_TIMEOUT_SECS = 15
# Anggaran probe baru per polling: paling banyak 4 berkas, dan probe baru
# tidak dimulai lagi sesudah 5 detik. Satu probe terburuk ~20 detik
# (timeout baca 15 + tunggu proses 5), jadi satu polling tidak pernah
# mendekati 32 x 15 detik dan tetap di bawah timeout soket server; sisa
# berkas diperiksa polling berikutnya dan menahan ready sampai jelas.
MAX_PROBES_PER_POLL = 4
PROBE_START_BUDGET_SECS = 5.0
# Kegagalan probe sementara (timeout, FFprobe tidak dapat dijalankan)
# dicoba lagi dengan backoff 5, 10, 20, 40, lalu 60 detik selama sesi
# hidup, tidak di-cache sebagai penolakan permanen.
PROBE_RETRY_BASE_SECS = 5.0
PROBE_RETRY_MAX_SECS = 60.0
MAX_PROBE_BYTES = 2 * 1024 * 1024
MAX_PROBE_DURATION_SECS = 48.0 * 3600.0
MAX_DIMENSION = 16_384
MAX_STREAMS = 64
CONTAINERS = {"mp4", "mov", "matroska", "webm"}
ACTIVE_STATES = ("waiting", "downloading", "ready", "choice_required")
# Folder unduhan tidak boleh root/sistem. Kebijakannya daftar tolak, bukan
# daftar izinkan, supaya disk terpasang operator (/mnt/..., /media/...,
# /data/...) tetap bisa dipakai:
# - pohon sistem di bawah ditolak seluruhnya, termasuk /var, /opt, /srv,
#   dan /root, plus bentuk macOS-nya (/private/..., /System, /Library);
# - induk bersama (/, /home, /Users, /mnt, /media) ditolak hanya persis
#   di situ, folder pengguna di bawahnya boleh;
# - pengecualian yang menang atas pohon sistem: /tmp dan /var/tmp (folder
#   sementara operator/test yang sah) dan rumah pengguna sendiri, di mana
#   pun ia berada (mis. /root untuk operator root, /var/home/<pengguna>).
_SYSTEM_TREES = ("/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64",
                 "/boot", "/proc", "/sys", "/dev", "/run", "/var", "/opt",
                 "/srv", "/root", "/private/etc", "/private/var",
                 "/System", "/Library")
_SYSTEM_EXACT = {"/", "/home", "/Users", "/mnt", "/media"}
_TEMP_TREES = ("/tmp", "/var/tmp", "/private/tmp", "/private/var/tmp")
_XDG_LINE_RE = re.compile(r'^XDG_DOWNLOAD_DIR=(?:"([^"\n]*)"|([^\s#"\']+))$')
_EXPIRED_MESSAGE = ("Mulai sesi baru lalu unduh ulang berkasnya; berkas yang sudah "
                    "ada di folder unduhan sengaja diabaikan.")


class ProbeRejected(Exception):
    """Berkas baru bukan kandidat; pesannya alasan singkat untuk pengguna.

    Penolakan isi (container, track, dimensi, durasi, output raksasa,
    FFprobe keluar bukan nol) bersifat tetap untuk potret berkas itu.
    """


class ProbeTransient(ProbeRejected):
    """Pemeriksaan gagal sementara (timeout, FFprobe tidak dapat dijalankan).

    Bukan vonis atas berkasnya: tidak di-cache permanen, dicoba lagi
    dengan backoff berbatas selama sesi hidup.
    """


def _clean_text(text, limit=255):
    """Teks filesystem yang aman untuk JSON/UI: tanpa kontrol/surogat."""
    cleaned = "".join(
        "�" if ord(c) < 32 or ord(c) == 127 or 0xD800 <= ord(c) <= 0xDFFF else c
        for c in str(text))
    return cleaned[:limit]


def _positive_int(value, label, maximum):
    if isinstance(value, bool) or not isinstance(value, int) or not 0 < value <= maximum:
        raise CloudError("invalid_request", f"{label} tidak valid")
    return value


def parse_probe(raw):
    """Validasi hasil FFprobe: container, video bukan cover, batas kewajaran.

    Durasi yang tidak diketahui tetap diterima sebagai ``None`` (perilaku
    Core yang sama); yang ditolak hanya durasi mustahil. Ekstensi berkas
    tidak dicocokkan dengan container: isi yang menentukan, dan Core memilih
    ekstensi internal dari isinya lagi saat finalisasi.
    """
    if not isinstance(raw, dict):
        raise ProbeRejected("hasil FFprobe tidak valid")
    streams = raw.get("streams")
    if not isinstance(streams, list) or len(streams) > MAX_STREAMS:
        raise ProbeRejected("bukan media yang dapat dibaca")
    fmt = raw.get("format") if isinstance(raw.get("format"), dict) else {}
    parts = set(str(fmt.get("format_name") or "").split(","))
    if not parts & CONTAINERS:
        raise ProbeRejected("container bukan MP4/MOV/Matroska/WebM")
    video = None
    for stream in streams:
        if not isinstance(stream, dict) or stream.get("codec_type") != "video":
            continue
        disposition = stream.get("disposition")
        attached = disposition.get("attached_pic") if isinstance(disposition, dict) else 0
        if attached in (0, None, False):
            video = stream
            break
    if video is None:
        raise ProbeRejected("tidak memiliki track video")
    width, height = video.get("width"), video.get("height")
    if (isinstance(width, bool) or isinstance(height, bool)
            or not isinstance(width, int) or not isinstance(height, int)
            or not 0 < width <= MAX_DIMENSION or not 0 < height <= MAX_DIMENSION):
        raise ProbeRejected("dimensi video tidak wajar")
    duration = None
    raw_duration = fmt.get("duration")
    if isinstance(raw_duration, (str, int, float)) and not isinstance(raw_duration, bool):
        try:
            duration = float(raw_duration)
        except ValueError:
            duration = None
    if duration is not None and (not math.isfinite(duration)
                                 or duration < 0 or duration > MAX_PROBE_DURATION_SECS):
        raise ProbeRejected("durasi media tidak wajar")
    return {"duration_secs": duration, "width": width, "height": height}


def run_ffprobe(path, binary="ffprobe", timeout=PROBE_TIMEOUT_SECS):
    """FFprobe lokal tanpa shell: protokol file saja, timeout, output berbatas.

    Stdout dibaca paling banyak batas + 1 byte di thread terpisah, jadi
    metadata raksasa tidak pernah seluruhnya masuk memori dan proses yang
    menggantung dibunuh saat timeout.
    """
    try:
        proc = subprocess.Popen(
            [binary, "-v", "error", "-protocol_whitelist", "file",
             "-print_format", "json", "-show_format", "-show_streams",
             "-i", str(path)],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError:
        raise ProbeTransient("FFprobe tidak dapat dijalankan")
    chunks = []

    def read_bounded():
        try:
            chunks.append(proc.stdout.read(MAX_PROBE_BYTES + 1))
        except OSError:
            chunks.append(b"")

    reader = threading.Thread(target=read_bounded, daemon=True)
    reader.start()
    reader.join(timeout)
    if reader.is_alive() or (chunks and len(chunks[0]) > MAX_PROBE_BYTES):
        timed_out = reader.is_alive()
        proc.kill()
        proc.wait()
        proc.stdout.close()
        if timed_out:
            raise ProbeTransient("FFprobe terlalu lama memeriksa berkas ini")
        raise ProbeRejected("output FFprobe terlalu besar")
    try:
        status = proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
        raise ProbeTransient("FFprobe terlalu lama memeriksa berkas ini")
    finally:
        proc.stdout.close()
    if status != 0:
        raise ProbeRejected("bukan media yang dapat dibaca")
    try:
        return json.loads(chunks[0] if chunks else b"")
    except (ValueError, UnicodeDecodeError):
        raise ProbeRejected("hasil FFprobe tidak valid")


def _stable_secs(value, default=DEFAULT_STABLE_SECS):
    try:
        secs = float(value)
    except (TypeError, ValueError):
        return default
    if not math.isfinite(secs):
        return default
    return min(MAX_STABLE_SECS, max(0.0, secs))


def _xdg_downloads(config_home, home):
    """``XDG_DOWNLOAD_DIR`` dari user-dirs.dirs, di-parse tanpa shell.

    Hanya ``$HOME/...`` atau path absolut polos yang diterima; nilai yang
    memuat variabel lain, backtick, atau backslash diabaikan, bukan
    dievaluasi. ``$HOME`` saja berarti direktori itu dimatikan menurut
    konvensi xdg-user-dirs, jadi dianggap tidak ada entri.
    """
    try:
        with open(Path(config_home) / "user-dirs.dirs", "rb") as fh:
            data = fh.read(64 * 1024 + 1)
    except OSError:
        return None
    if len(data) > 64 * 1024:
        return None
    value = None
    for line in data.decode("utf-8", errors="replace").splitlines():
        match = _XDG_LINE_RE.match(line.strip())
        if match:
            value = match.group(1) if match.group(1) is not None else match.group(2)
    if not value or value == "$HOME" or any(c in value for c in "`\\") or \
            any(ord(c) < 32 for c in value):
        return None
    if value.startswith("$HOME/") and home is not None:
        rest = value[len("$HOME/"):]
        return Path(home) / rest if "$" not in rest else None
    if value.startswith("/") and "$" not in value:
        return Path(value)
    return None


class AssistedDownloads:
    """Satu sesi unduhan terbantu aktif di memori; restart modul mengakhirinya.

    ``probe`` dapat disuntikkan test (mengembalikan JSON FFprobe mentah,
    tetap divalidasi ``parse_probe``); produksi selalu FFprobe nyata.
    ``environ``/``home`` disuntikkan test supaya folder pengguna sungguhan
    tidak pernah disentuh test.
    """

    def __init__(self, data, clock=time.time, environ=None, home=None,
                 probe=None, ffprobe_bin="ffprobe", stable_secs=None):
        self.data = data
        self.clock = clock
        self.environ = os.environ if environ is None else environ
        if home is not None:
            self.home = Path(home)
        elif self.environ.get("HOME"):
            self.home = Path(self.environ["HOME"])
        else:
            try:
                self.home = Path.home()
            except RuntimeError:
                self.home = None
        self._probe = probe
        self.ffprobe_bin = ffprobe_bin
        self.stable_secs = _stable_secs(
            stable_secs if stable_secs is not None
            else self.environ.get("GENVORA_CLOUD_ASSISTED_STABLE_SECS"))
        self._lock = threading.RLock()
        self._sessions = {}

    # ---- folder unduhan operator ----

    def _configured_dir(self):
        configured = (self.environ.get("GENVORA_CLOUD_DOWNLOADS_DIR") or "").strip()
        if configured:
            if (configured == "~" or configured.startswith("~/")) and self.home is not None:
                return self.home / configured[2:] if len(configured) > 1 else self.home
            return Path(configured)
        if self.home is None:
            return None
        config_home = self.environ.get("XDG_CONFIG_HOME") or ""
        config_home = Path(config_home) if Path(config_home).is_absolute() \
            else self.home / ".config"
        return _xdg_downloads(config_home, self.home) or self.home / "Downloads"

    def _is_system_dir(self, resolved):
        """Kebijakan daftar tolak di ``_SYSTEM_TREES``; path sudah ter-resolve.

        Induk bersama ditolak persis di situ. Selain itu /tmp, /var/tmp, dan
        rumah pengguna sendiri menang atas pohon sistem, jadi operator root
        (/root/Downloads) atau rumah di /var/home tetap bekerja, sedangkan
        /var/log, /opt/..., dan /root milik orang lain ditolak.
        """
        if str(resolved) in _SYSTEM_EXACT:
            return True

        def within(trees):
            return any(resolved == Path(p) or Path(p) in resolved.parents for p in trees)

        if within(_TEMP_TREES):
            return False
        if self.home is not None:
            try:
                home = self.home.resolve()
            except (OSError, RuntimeError):
                home = None
            # Rumah yang menyimpang ke induk bersama tidak mengizinkan semua.
            if home is not None and str(home) not in _SYSTEM_EXACT and within((home,)):
                return False
        return within(_SYSTEM_TREES)

    def _downloads_dir(self):
        """(folder tervalidasi, None) atau (None, alasan untuk pengguna).

        Folder eksplisit yang salah tidak diam-diam diganti folder lain:
        operator melihat alasannya, bukan mengawasi folder yang keliru.
        """
        raw = self._configured_dir()
        hint = "Set GENVORA_CLOUD_DOWNLOADS_DIR ke folder unduhan browser Anda."
        if raw is None:
            return None, f"Folder unduhan pengguna tidak dapat ditentukan. {hint}"
        if not raw.is_absolute():
            return None, f"Folder unduhan harus path absolut. {hint}"
        try:
            resolved = raw.resolve()
        except (OSError, RuntimeError):
            return None, f"Folder unduhan tidak dapat dibaca. {hint}"
        shown = _clean_text(resolved, 512)
        if not resolved.is_dir():
            return None, f"Folder unduhan {shown} tidak ditemukan. {hint}"
        if self._is_system_dir(resolved):
            return None, f"Folder unduhan {shown} adalah folder sistem, ditolak. {hint}"
        data_root = self.data.root
        if resolved == data_root or data_root in resolved.parents or resolved in data_root.parents:
            return None, f"Folder unduhan {shown} tumpang tindih dengan data modul, ditolak. {hint}"
        if not os.access(resolved, os.R_OK | os.W_OK | os.X_OK):
            return None, f"Folder unduhan {shown} tidak dapat dibaca/ditulis modul. {hint}"
        return resolved, None

    def _availability(self):
        directory, reason = self._downloads_dir()
        if directory is not None and self._probe is None and not shutil.which(self.ffprobe_bin):
            reason = "FFprobe tidak ditemukan di PATH; unduhan terbantu membutuhkannya untuk memeriksa berkas."
        return directory, reason

    def capabilities(self):
        directory, reason = self._availability()
        return {
            "assisted_download": directory is not None and reason is None,
            # Folder yang sah tetap ditampilkan walau FFprobe hilang;
            # alasannya ada di assisted_reason.
            "downloads_dir": str(directory) if directory is not None else None,
            "assisted_reason": reason,
        }

    def _require_available(self):
        directory, reason = self._availability()
        if reason is not None:
            raise CloudError("assisted_unavailable", reason)
        return directory

    # ---- sesi ----

    def start(self, url, max_bytes, max_duration_secs):
        code = parse_assisted_share_link(url)
        max_bytes = _positive_int(max_bytes, "max_bytes", 2 ** 63 - 1)
        max_duration_secs = _positive_int(max_duration_secs, "max_duration_secs", 366 * 24 * 3600)
        with self._lock:
            directory = self._require_available()
            now = self.clock()
            for old in self._sessions.values():
                self._refresh_expiry(old, now)
                if old["state"] == "claimed":
                    raise CloudError(
                        "busy", "Impor unduhan terbantu sedang berjalan. Tunggu sampai selesai.",
                        retryable=True)
                if old["state"] in ACTIVE_STATES:
                    # Satu sesi aktif: sesi baru menggantikan sesi menunggu
                    # lama (mis. halaman dimuat ulang), bukan mengunci
                    # pengguna sampai TTL habis. Klaim di atas tidak pernah
                    # digantikan.
                    old.update(state="cancelled", candidates=[], in_progress=0,
                               message="Sesi ini digantikan sesi unduhan terbantu yang baru.")
            try:
                baseline = self._snapshot(directory)
            except OSError:
                raise CloudError(
                    "assisted_unavailable",
                    f"Folder unduhan {_clean_text(directory, 512)} tidak dapat dibaca.")
            session = {
                "session_id": secrets.token_urlsafe(24),
                "state": "waiting",
                "directory": directory,
                "expires_at": int(now) + SESSION_TTL_SECS,
                "max_bytes": max_bytes,
                "max_duration_secs": max_duration_secs,
                "baseline": baseline,
                "baseline_ids": set(baseline.values()),
                "seen": {},
                "candidates": [],
                "in_progress": 0,
                "message": None,
                "claim": None,
                "completed_operation": None,
            }
            self._sessions[session["session_id"]] = session
            while len(self._sessions) > MAX_SESSIONS:
                done = [k for k, v in self._sessions.items()
                        if v["state"] not in ACTIVE_STATES and v["state"] != "claimed"]
                if not done:
                    break
                self._sessions.pop(done[0])
            self.data.log("sesi unduhan terbantu dimulai")
            # URL kanonis hanya pada respons ini; tidak disimpan di sesi/log.
            return self._public(session, open_url=f"https://www.terabox.com/s/{code}")

    @staticmethod
    def _snapshot(directory):
        baseline = {}
        with os.scandir(directory) as entries:
            for entry in entries:
                try:
                    st = entry.stat(follow_symlinks=False)
                except OSError:
                    continue
                baseline[entry.name] = (st.st_dev, st.st_ino)
        return baseline

    def _find(self, session_id):
        session = self._sessions.get(session_id)
        if session is None:
            raise CloudError(
                "not_found_or_expired",
                "Sesi unduhan terbantu tidak dikenal atau modul pernah dimulai ulang. "
                "Mulai lagi dari tautannya.")
        return session

    def _refresh_expiry(self, session, now=None):
        # TTL adalah batas menunggu unduhan; klaim yang sedang diimpor tidak
        # kedaluwarsa di tengah jalan, complete/abort yang mengakhirinya.
        if session["state"] in ACTIVE_STATES and (self.clock() if now is None else now) >= session["expires_at"]:
            session.update(state="expired", candidates=[], in_progress=0,
                           message=_EXPIRED_MESSAGE)

    def get(self, session_id):
        """Status sesi; satu-satunya pemicu pemeriksaan penuh + FFprobe.

        FFprobe berjalan di luar lock, jadi cancel/claim/sesi lain tidak
        pernah menunggu probe, dan anggaran per polling membatasi berapa
        probe baru yang dimulai satu permintaan. Hasilnya hanya dipakai
        sesudah revalidasi di bawah lock: sesi masih aktif, potret yang
        diprobe masih potret yang tercatat, dan berkas di disk masih
        identitas/ukuran/mtime yang sama.
        """
        with self._lock:
            session = self._find(session_id)
            self._refresh_expiry(session)
            if session["state"] not in ACTIVE_STATES:
                return self._public(session)
            jobs = self._scan(session, reserve_probes=True)
            if not jobs:
                return self._public(session)
        results, unrun = self._run_probes(jobs)
        with self._lock:
            self._refresh_expiry(session)
            if session["state"] in ACTIVE_STATES:
                for job, outcome in results:
                    self._apply_probe(session, job, outcome)
                for job in unrun:
                    self._release_probe(session, job)
                # Cek ringan terakhir supaya respons mencerminkan folder
                # sekarang, bukan sebelum probe; probe baru menunggu
                # polling berikutnya.
                self._scan(session)
            else:
                # Dibatalkan/digantikan/kedaluwarsa selama probe: hasilnya
                # dibuang, tanda probe dibersihkan.
                for job in jobs:
                    self._release_probe(session, job)
            return self._public(session)

    def cancel(self, session_id):
        with self._lock:
            session = self._find(session_id)
            self._refresh_expiry(session)
            if session["state"] == "claimed":
                raise CloudError(
                    "already_claimed",
                    "Berkas sesi ini sedang diimpor. Batalkan job impornya bila perlu.")
            if session["state"] in ACTIVE_STATES:
                session.update(state="cancelled", candidates=[], in_progress=0, message=None)
            return self._public(session)

    # ---- pemeriksaan folder (lazy; pemicunya persis di docstring modul) ----

    def _scan(self, session, reserve_probes=False):
        """Cek ringan di bawah lock: scandir + stat saja, tidak pernah FFprobe.

        Mengembalikan pekerjaan probe yang dipesan untuk polling ini (kosong
        kecuali ``reserve_probes``), paling banyak ``MAX_PROBES_PER_POLL``.
        Berkas stabil yang belum jelas hasil probenya — sedang diprobe
        permintaan lain, menunggu anggaran polling berikutnya, atau jatuh
        tempo dicoba lagi — menahan ready; yang gagal sementara dan masih
        dalam backoff dilaporkan, bukan diabaikan permanen.
        """
        directory = session["directory"]
        try:
            with os.scandir(directory) as it:
                entries = sorted(it, key=lambda e: e.name.casefold())
        except OSError:
            session.update(state="waiting", candidates=[], in_progress=0,
                           message="Folder unduhan saat ini tidak dapat dibaca; sesi tetap menunggu.")
            return []
        lower_names = {e.name.lower() for e in entries}
        now = self.clock()
        in_progress = 0
        videos = []
        for entry in entries:
            name = entry.name
            if name.startswith("."):
                continue
            try:
                st = entry.stat(follow_symlinks=False)
            except OSError:
                continue
            identity = (st.st_dev, st.st_ino)
            # Lama atau inode yang sama (termasuk berkas lama yang diganti
            # namanya dan unduhan yang sudah berjalan sebelum sesi mulai)
            # bukan hasil sesi ini. Nama lama dengan inode baru adalah baru.
            if identity in session["baseline_ids"] or stat.S_ISLNK(st.st_mode):
                continue
            lower = name.lower()
            if lower.endswith(PARTIAL_SUFFIXES):
                if stat.S_ISREG(st.st_mode) or stat.S_ISDIR(st.st_mode):
                    in_progress += 1
                continue
            if not stat.S_ISREG(st.st_mode) or not lower.endswith(VIDEO_EXTENSIONS):
                continue
            if f"{lower}.part" in lower_names:
                continue  # final Firefox yang .part-nya masih ada
            if st.st_size == 0:
                continue  # placeholder kosong belum berarti apa-apa
            videos.append((name, identity, st))

        session["seen"] = {k: v for k, v in session["seen"].items()
                           if k in {identity for _, identity, _ in videos}}
        candidates, rejected, retrying, notes, jobs = [], [], [], [], []
        pending = 0
        if len(videos) > MAX_CANDIDATES:
            notes.append(f"hanya {MAX_CANDIDATES} berkas video baru pertama yang diperiksa")
            videos = videos[:MAX_CANDIDATES]
        for name, identity, st in videos:
            if st.st_size > session["max_bytes"]:
                rejected.append((name, "melebihi batas ukuran GenVora"))
                continue
            seen = self._observe(session, name, identity, st, now)
            if seen is None:
                continue  # belum stabil/tenang
            if seen["probed"]:
                if seen["rejected"]:
                    rejected.append((name, seen["rejected"]))
                else:
                    candidates.append({
                        "candidate_id": seen["candidate_id"],
                        "name": name,
                        "identity": identity,
                        "size_bytes": st.st_size,
                        "mtime_ns": st.st_mtime_ns,
                        **seen["info"],
                    })
                continue
            if seen["probing"] is None and seen["transient"] and now < seen["retry_at"]:
                retrying.append((name, seen["transient"]))
                continue
            pending += 1
            if reserve_probes and seen["probing"] is None and len(jobs) < MAX_PROBES_PER_POLL:
                seen["probing"] = secrets.token_urlsafe(12)
                jobs.append({"name": name, "identity": identity,
                             "snapshot": seen["snapshot"], "token": seen["probing"],
                             "path": session["directory"] / name,
                             "max_duration_secs": session["max_duration_secs"]})
        session["candidates"] = candidates
        session["in_progress"] = in_progress
        session["message"] = self._scan_message(rejected, retrying, pending, notes)
        # Berkas sebagian baru menahan ready: berkas kedua yang masih
        # diunduh tidak boleh membuat berkas pertama terimpor sendiri.
        # Berkas stabil yang belum selesai diprobe juga menahan, dengan
        # alasan yang sama: pilihannya belum tentu hanya satu.
        session["state"] = ("downloading" if in_progress else
                            "waiting" if pending else
                            "ready" if len(candidates) == 1 else
                            "choice_required" if candidates else "waiting")
        return jobs

    @staticmethod
    def _scan_message(rejected, retrying, pending, notes):
        def shown(items):
            text = "; ".join(f"{_clean_text(name)}: {reason}" for name, reason in items[:3])
            return text + (f" dan {len(items) - 3} lainnya" if len(items) > 3 else "")

        parts = []
        if rejected:
            parts.append(f"{len(rejected)} berkas baru diabaikan ({shown(rejected)}).")
        if retrying:
            parts.append(f"{len(retrying)} berkas menunggu pemeriksaan ulang FFprobe "
                         f"({shown(retrying)}).")
        if pending:
            parts.append(f"{pending} berkas video baru masih diperiksa.")
        parts.extend(note[0].upper() + note[1:] + "." for note in notes)
        return " ".join(parts) or None

    def _observe(self, session, name, identity, st, now):
        """Pengamatan stabil+tenang satu berkas; None bila belum waktunya.

        Stabil berarti nama/ukuran/mtime tidak berubah antar-pemeriksaan
        selama jeda itu, tenang berarti mtime-nya sendiri sudah setua itu.
        Hasil probe tetap (termasuk penolakan isi) di-cache per potret berkas
        supaya polling 1 detik tidak menjalankan FFprobe berulang-ulang;
        kegagalan sementara hanya mencatat backoff-nya.
        """
        snapshot = (name, st.st_size, st.st_mtime_ns)
        seen = session["seen"].get(identity)
        if seen is None or seen["snapshot"] != snapshot:
            seen = {"snapshot": snapshot, "since": now,
                    "candidate_id": seen["candidate_id"] if seen else secrets.token_urlsafe(24),
                    "info": None, "rejected": None, "probed": False,
                    "transient": None, "failures": 0, "retry_at": 0.0, "probing": None}
            session["seen"][identity] = seen
        if now - seen["since"] < self.stable_secs or now - st.st_mtime < self.stable_secs:
            return None
        return seen

    def _run_probes(self, jobs):
        """Probe yang dipesan, di luar lock, dalam anggaran satu polling.

        Probe pertama selalu berjalan; probe berikutnya hanya dimulai bila
        anggaran waktu mulai belum habis. Yang tidak sempat berjalan
        dikembalikan untuk dilepas, bukan ditandai gagal.
        """
        started = time.monotonic()
        results = []
        for index, job in enumerate(jobs):
            if index and time.monotonic() - started >= PROBE_START_BUDGET_SECS:
                return results, jobs[index:]
            results.append((job, self._probe_one(job)))
        return results, []

    def _probe_one(self, job):
        try:
            raw = (self._probe(job["path"]) if self._probe
                   else run_ffprobe(job["path"], self.ffprobe_bin))
            info = parse_probe(raw)
            if info["duration_secs"] is not None and \
                    info["duration_secs"] > job["max_duration_secs"]:
                raise ProbeRejected("lebih panjang dari batas impor GenVora")
            return "info", info
        except ProbeTransient as e:
            return "transient", str(e)
        except ProbeRejected as e:
            return "rejected", str(e)
        except Exception:  # noqa: BLE001 - berkas aneh tidak menjatuhkan polling
            return "transient", "tidak dapat diperiksa FFprobe"

    @staticmethod
    def _release_probe(session, job):
        seen = session["seen"].get(job["identity"])
        if seen is not None and seen["probing"] == job["token"]:
            seen["probing"] = None

    def _apply_probe(self, session, job, outcome):
        """Pakai hasil probe hanya untuk potret persis yang diprobe.

        Berkas yang berubah/hilang selama probe dibuang catatannya dan
        diamati ulang dari awal; hasil untuk potret lama tidak pernah
        ditempelkan ke berkas yang sekarang.
        """
        seen = session["seen"].get(job["identity"])
        if seen is None or seen["probing"] != job["token"] or seen["snapshot"] != job["snapshot"]:
            return
        seen["probing"] = None
        try:
            after = os.lstat(job["path"])
        except OSError:
            session["seen"].pop(job["identity"], None)
            return
        if (after.st_dev, after.st_ino) != job["identity"] or \
                (job["name"], after.st_size, after.st_mtime_ns) != job["snapshot"]:
            session["seen"].pop(job["identity"], None)
            return
        kind, value = outcome
        if kind == "transient":
            seen["failures"] += 1
            seen["transient"] = value
            seen["retry_at"] = self.clock() + min(
                PROBE_RETRY_MAX_SECS, PROBE_RETRY_BASE_SECS * 2 ** (seen["failures"] - 1))
            return
        seen.update(probed=True, transient=None,
                    info=value if kind == "info" else None,
                    rejected=value if kind == "rejected" else None)

    # ---- claim / complete / abort ----

    def claim(self, session_id, candidate_id, operation_id, max_bytes, on_progress):
        """Salin kandidat ke tmp modul; sumber belum disentuh.

        ``on_progress`` False berarti klien memutus koneksi NDJSON. Klaim
        yang sama boleh diulang (salinan yang masih ada dipakai lagi,
        salinan yang hilang dibuat ulang dari sumber yang utuh).
        """
        max_bytes = _positive_int(max_bytes, "max_bytes", 2 ** 63 - 1)
        with self._lock:
            session = self._find(session_id)
            self._refresh_expiry(session)
            if session["state"] == "expired":
                raise CloudError("expired", f"Sesi unduhan terbantu kedaluwarsa. {_EXPIRED_MESSAGE}")
            if session["state"] in ("cancelled", "completed"):
                raise CloudError("not_ready", "Sesi unduhan terbantu ini sudah berakhir. Mulai lagi dari tautannya.")
            claim = session["claim"]
            if claim is not None:
                if claim["operation_id"] != operation_id or claim["candidate_id"] != candidate_id:
                    raise CloudError("already_claimed", "Berkas sesi ini sudah diklaim operasi lain.")
                if claim["copying"]:
                    raise CloudError("busy", "Klaim ini sedang menyalin berkas.", retryable=True)
                if claim["candidate"]["size_bytes"] > min(session["max_bytes"], max_bytes):
                    raise CloudError("too_large", "Berkas melebihi batas ukuran GenVora.")
                target = self.data.tmp / claim["relative_path"]
                if target.is_file() and target.stat().st_size == claim["candidate"]["size_bytes"]:
                    return self._claim_result(claim)
                _remove(target)  # sisa salinan klaim ini sendiri yang tidak utuh
                claim.update(copying=True, cancel=threading.Event(), done=threading.Event())
            else:
                # Klaim baru tidak memercayai polling terakhir: cek ringan
                # (scandir + stat, tanpa FFprobe) supaya berkas sebagian
                # yang muncul sesudahnya, kandidat yang berubah/hilang,
                # atau berkas stabil yang belum diprobe menahan klaim.
                # Hanya ready/choice_required yang boleh diklaim; pengulangan
                # klaim yang sama di atas tidak melewati gerbang ini.
                self._scan(session)
                if session["state"] not in ("ready", "choice_required"):
                    raise CloudError(
                        "not_ready",
                        "Unduhan sesi ini belum siap diimpor atau sudah berubah. "
                        "Muat ulang status sesi.", retryable=True)
                candidate = next((c for c in session["candidates"]
                                  if c["candidate_id"] == candidate_id), None)
                if candidate is None:
                    raise CloudError(
                        "not_found_or_expired",
                        "Pilihan berkas tidak dikenal atau sudah berubah. Muat ulang status sesi.")
                if candidate["size_bytes"] > min(session["max_bytes"], max_bytes):
                    raise CloudError("too_large", "Berkas melebihi batas ukuran GenVora.")
                claim = {"operation_id": operation_id, "candidate_id": candidate_id,
                         "candidate": dict(candidate), "copying": True,
                         "cancel": threading.Event(), "done": threading.Event(),
                         "quarantine": None,
                         "relative_path": f"{operation_id}.assisted.part"}
                session["claim"] = claim
            session["state"] = "claimed"
            limit = min(session["max_bytes"], max_bytes)
        try:
            self._stage(session, claim, limit, on_progress)
        except BaseException:
            with self._lock:
                if session["claim"] is claim:
                    session["claim"] = None
                    session["state"] = "waiting"
                claim["copying"] = False
                claim["done"].set()
            raise
        with self._lock:
            claim["copying"] = False
            claim["done"].set()
            self.data.log("berkas unduhan terbantu diklaim ke tmp modul")
            return self._claim_result(claim)

    @staticmethod
    def _claim_result(claim):
        return {"relative_path": claim["relative_path"],
                "size_bytes": claim["candidate"]["size_bytes"],
                "display_name": _clean_text(claim["candidate"]["name"]) or "video"}

    def _stage(self, session, claim, limit, on_progress):
        candidate = claim["candidate"]
        source = session["directory"] / candidate["name"]
        target = self.data.tmp / claim["relative_path"]
        changed = CloudError(
            "not_ready",
            "Berkas pilihan sudah tidak ada atau berubah sejak diperiksa. "
            "Muat ulang status sesi.", retryable=True)
        try:
            # O_NOFOLLOW menolak symlink pengganti; O_NONBLOCK mencegah
            # FIFO pengganti menggantungkan modul sebelum fstat menolaknya.
            src_fd = os.open(source, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
                             | getattr(os, "O_NONBLOCK", 0))
        except OSError:
            raise changed
        created = False
        try:
            st = os.fstat(src_fd)
            if not stat.S_ISREG(st.st_mode) or (st.st_dev, st.st_ino) != candidate["identity"] \
                    or st.st_size != candidate["size_bytes"] or st.st_mtime_ns != candidate["mtime_ns"]:
                raise changed
            try:
                dst_fd = os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL
                                 | getattr(os, "O_NOFOLLOW", 0), 0o600)
            except FileExistsError:
                raise CloudError("busy", "Berkas sementara operasi ini sudah ada di modul.",
                                 retryable=True)
            except OSError:
                raise CloudError("unavailable", "Modul tidak dapat membuat berkas sementara.",
                                 retryable=True)
            created = True
            done = 0
            with os.fdopen(src_fd, "rb") as src, os.fdopen(dst_fd, "wb") as dst:
                src_fd = None
                while True:
                    if claim["cancel"].is_set():
                        raise CloudError("cancelled", "Impor unduhan terbantu dibatalkan.")
                    chunk = src.read(CHUNK_BYTES)
                    if not chunk:
                        break
                    done += len(chunk)
                    if done > limit:
                        raise CloudError("too_large", "Berkas melebihi batas ukuran GenVora.")
                    if done > candidate["size_bytes"]:
                        raise changed
                    dst.write(chunk)
                    if on_progress(min(0.99, done / candidate["size_bytes"])) is False:
                        raise CloudError("cancelled", "Impor unduhan terbantu dibatalkan.")
                if done != candidate["size_bytes"]:
                    raise changed
                after = os.fstat(src.fileno())
                if (after.st_dev, after.st_ino) != candidate["identity"] \
                        or after.st_size != candidate["size_bytes"] \
                        or after.st_mtime_ns != candidate["mtime_ns"]:
                    raise changed
                dst.flush()
                os.fsync(dst.fileno())
        except CloudError:
            if created:
                _remove(target)
            raise
        except OSError:
            if created:
                _remove(target)
            raise CloudError(
                "unavailable",
                "Gagal menyalin berkas unduhan ke modul. Periksa ruang disk lalu coba lagi.",
                retryable=True)
        finally:
            if src_fd is not None:
                os.close(src_fd)

    def complete(self, session_id, operation_id):
        with self._lock:
            session = self._find(session_id)
            if session["state"] == "completed":
                if session["completed_operation"] == operation_id:
                    return self._public(session)
                raise CloudError("already_claimed", "Sesi ini sudah diselesaikan operasi lain.")
            claim = session["claim"]
            if claim is None:
                self._refresh_expiry(session)
                raise CloudError("not_ready", "Sesi ini tidak punya klaim untuk diselesaikan.")
            if claim["operation_id"] != operation_id:
                raise CloudError("already_claimed", "Berkas sesi ini sudah diklaim operasi lain.")
            if claim["copying"]:
                raise CloudError("busy", "Klaim ini masih menyalin berkas.", retryable=True)
            message = self._delete_source(session, claim)
            _remove(self.data.tmp / claim["relative_path"])
            session.update(state="completed", candidates=[], in_progress=0,
                           message=message, claim=None, completed_operation=operation_id)
            self.data.log("sesi unduhan terbantu selesai")
            return self._public(session)

    @staticmethod
    def _same_file(st, candidate):
        return (stat.S_ISREG(st.st_mode) and (st.st_dev, st.st_ino) == candidate["identity"]
                and st.st_size == candidate["size_bytes"]
                and st.st_mtime_ns == candidate["mtime_ns"])

    def _delete_source(self, session, claim):
        """Hapus sumber complete lewat karantina atomik; pesan atau None.

        Hanya FileNotFound yang berarti sumber sudah hilang; OSError lain
        (izin, I/O, folder berubah) adalah ``unavailable`` yang dapat dicoba
        lagi dengan klaim tetap utuh, bukan diam-diam dianggap selesai.
        Berkas yang cocok dipindah ``os.rename`` (atomik, folder yang sama)
        ke nama karantina acak tersembunyi, identitasnya diverifikasi lagi
        di sana, baru di-unlink: berkas pengganti yang menyelinap di antara
        lstat dan penghapusan tidak pernah ikut terhapus. Stdlib tidak punya
        rename-no-replace portabel, jadi nama karantina acak 128-bit yang
        dicek belum ada adalah batas jujurnya. Nama karantina dicatat di
        klaim, jadi complete yang dicoba lagi sesudah unlink gagal
        melanjutkan karantina yang sama, bukan menyatakan sumber hilang.
        """
        candidate = claim["candidate"]
        directory = session["directory"]
        source = directory / candidate["name"]
        changed = ("Video sudah masuk Pustaka, tetapi berkas di folder unduhan "
                   "berubah sejak diimpor jadi tidak dihapus.")
        unavailable = CloudError(
            "unavailable", "Berkas asli di folder unduhan tidak dapat dihapus modul.",
            retryable=True)
        if claim["quarantine"] is None:
            try:
                st = os.lstat(source)
            except FileNotFoundError:
                return None  # sumber sudah hilang: tujuan complete tercapai
            except OSError:
                raise unavailable
            if not self._same_file(st, candidate):
                return changed
            for _ in range(8):
                name = f".genvora-cloud-hapus-{secrets.token_hex(16)}"
                if not os.path.lexists(directory / name):
                    break
            else:
                raise unavailable
            claim["quarantine"] = name
            try:
                os.rename(source, directory / name)
            except FileNotFoundError:
                claim["quarantine"] = None
                return None
            except OSError:
                claim["quarantine"] = None
                raise unavailable
        quarantine = directory / claim["quarantine"]
        try:
            st = os.lstat(quarantine)
        except FileNotFoundError:
            claim["quarantine"] = None
            return None  # karantina sudah hilang; sumber tidak ada lagi
        except OSError:
            raise unavailable
        if not self._same_file(st, candidate):
            # Yang terkarantina ternyata berkas lain (bertukar di tengah
            # jalan): kembalikan ke namanya bila nama itu masih bebas.
            if self._restore(quarantine, source, st):
                claim["quarantine"] = None
                return changed
            return (f"{changed} Berkas itu tertinggal sebagai "
                    f"{_clean_text(claim['quarantine'])} di folder unduhan.")
        try:
            os.unlink(quarantine)
        except FileNotFoundError:
            pass
        except OSError:
            raise unavailable  # karantina tetap tercatat untuk dicoba lagi
        claim["quarantine"] = None
        return None

    @staticmethod
    def _restore(quarantine, source, st):
        """Kembalikan karantina ke nama asal tanpa menimpa berkas yang ada."""
        try:
            if stat.S_ISREG(st.st_mode):
                os.link(quarantine, source)  # gagal bila nama asal terisi lagi
                os.unlink(quarantine)
            elif not os.path.lexists(source):
                os.rename(quarantine, source)
            else:
                return False
        except OSError:
            return False
        return True

    def _restore_quarantine(self, session, claim):
        """Abort sesudah complete yang gagal: sumber terkarantina dikembalikan."""
        if not claim["quarantine"]:
            return
        quarantine = session["directory"] / claim["quarantine"]
        try:
            st = os.lstat(quarantine)
        except OSError:
            return
        self._restore(quarantine, session["directory"] / claim["candidate"]["name"], st)

    def abort(self, session_id, operation_id):
        while True:
            with self._lock:
                session = self._find(session_id)
                claim = session["claim"]
                if claim is not None and claim["operation_id"] != operation_id:
                    raise CloudError("already_claimed", "Berkas sesi ini sudah diklaim operasi lain.")
                if claim is None or not claim["copying"]:
                    if claim is not None:
                        _remove(self.data.tmp / claim["relative_path"])
                        self._restore_quarantine(session, claim)
                        # Tanpa pemeriksaan folder: abort hanya melepas klaim
                        # dan harus cepat. Status/kandidat lama dibuang;
                        # permintaan status berikutnya yang memeriksa lagi
                        # (cache probe per potret tetap dipakai).
                        session.update(claim=None, state="waiting", candidates=[],
                                       in_progress=0, message=None)
                    self._refresh_expiry(session)
                    return self._public(session)
                # Core membatalkan job dengan memutus NDJSON lalu abort:
                # hentikan salinan yang berjalan dan tunggu pembersihannya,
                # jangan menjawab sibuk lalu meninggalkan klaim menggantung.
                claim["cancel"].set()
                done = claim["done"]
            if not done.wait(30):
                raise CloudError("busy", "Klaim ini masih menyalin berkas.", retryable=True)

    @staticmethod
    def _public(session, open_url=None):
        return {
            "session_id": session["session_id"],
            "state": session["state"],
            "open_url": open_url,
            "downloads_dir": str(session["directory"]),
            "expires_at": session["expires_at"],
            "in_progress": session["in_progress"],
            "candidates": [{
                "candidate_id": c["candidate_id"],
                "name": _clean_text(c["name"]) or "video",
                "size_bytes": c["size_bytes"],
                "duration_secs": c["duration_secs"],
                "width": c["width"],
                "height": c["height"],
            } for c in session["candidates"]],
            "message": session["message"],
        }


def _remove(path):
    try:
        path.unlink()
    except OSError:
        pass
