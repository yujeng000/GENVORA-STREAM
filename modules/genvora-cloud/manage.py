#!/usr/bin/env python3
"""Pengelola lokal GenVora-Cloud: install, update, rollback, status.

Sengaja sekecil mungkin dan **tanpa pengunduh online**: tidak ada sumber
rilis atau tanda tangan yang terbukti, jadi update hanya dari direktori
lokal yang diberikan operator, dan hanya seaman direktori itu. Kandidat
divalidasi lalu benar-benar dijalankan di port loopback sementara dengan
data-root sementara (health + capabilities) sebelum diaktifkan; kegagalan
di langkah mana pun meninggalkan versi aktif lama utuh. Data di ``data/``
tidak pernah disentuh update/rollback, dan Core tidak dibangun ulang:
operator cukup me-restart modul.

Tata letak di bawah ``<storage>/modules/genvora-cloud/``::

    data/                 konfigurasi, kredensial, sesi, cache, tmp, log
    versions/<versi>/     salinan kode terpasang
    state.json            {"current": ..., "previous": ...,
                           "rolled_back_from": ...}
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from genvora_cloud.protocol import PROTOCOL_VERSION  # noqa: E402
from genvora_cloud.storage import read_json, write_json_atomic  # noqa: E402

MODULE_NAME = "genvora-cloud"
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")
REQUIRED_FILES = (
    "manifest.json", "server.py", "manage.py", "README.md", "PROTOCOL.md",
    "genvora_cloud/__init__.py", "genvora_cloud/protocol.py", "genvora_cloud/auth.py",
    "genvora_cloud/api.py", "genvora_cloud/resolver.py", "genvora_cloud/streaming.py",
    "genvora_cloud/recovery.py", "genvora_cloud/storage.py", "genvora_cloud/service.py",
    "genvora_cloud/assisted.py",
)


def _version_tuple(version):
    return tuple(int(part) for part in str(version).split("."))


def _required_files(version):
    # Modul sebelum 1.0.0 belum punya unduhan terbantu; rollback ke versi
    # terpasang itu harus tetap bisa, jadi berkas wajibnya mengikuti versi
    # kandidat, bukan versi pengelola ini.
    if _version_tuple(version) < (1, 0, 0):
        return tuple(name for name in REQUIRED_FILES if name != "genvora_cloud/assisted.py")
    return REQUIRED_FILES


IGNORED = {"__pycache__", ".git"}


class ManageError(Exception):
    pass


def validate_candidate(source):
    source = Path(source).resolve()
    manifest = read_json(source / "manifest.json")
    if not isinstance(manifest, dict):
        raise ManageError("manifest.json kandidat tidak ada atau tidak valid")
    if manifest.get("name") != MODULE_NAME:
        raise ManageError("kandidat bukan modul genvora-cloud")
    if not VERSION_RE.match(str(manifest.get("version", ""))):
        raise ManageError("versi kandidat tidak valid (harus x.y.z)")
    if manifest.get("protocol") != PROTOCOL_VERSION:
        raise ManageError(
            f"protokol kandidat {manifest.get('protocol')} tidak didukung pengelola ini ({PROTOCOL_VERSION})")
    for name in _required_files(manifest["version"]):
        if not (source / name).is_file():
            raise ManageError(f"berkas wajib kandidat hilang: {name}")
    for path in source.rglob("*"):
        if path.is_symlink():
            raise ManageError("kandidat memuat symlink, ditolak")
    return manifest


def _tree_hash(root):
    digest = hashlib.sha256()
    for path in sorted(p for p in Path(root).rglob("*") if p.is_file()
                       and not IGNORED.intersection(p.parts)):
        digest.update(str(path.relative_to(root)).encode())
        digest.update(path.read_bytes())
    return digest.hexdigest()


def _free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def health_check(module_dir, manifest):
    """Jalankan kandidat sungguhan sebentar; tuntut health + capabilities."""
    port = _free_port()
    with tempfile.TemporaryDirectory(prefix="genvora-cloud-check-") as tmp:
        env = {k: v for k, v in os.environ.items() if k != "GENVORA_CLOUD_TOKEN"}
        proc = subprocess.Popen(
            [sys.executable, str(Path(module_dir) / "server.py"),
             "--data-root", str(Path(tmp) / "data"), "--port", str(port)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
        try:
            deadline = time.time() + 10
            last = None
            while time.time() < deadline:
                if proc.poll() is not None:
                    raise ManageError("kandidat berhenti sebelum health check")
                try:
                    with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as resp:
                        health = json.loads(resp.read())
                    with urllib.request.urlopen(f"http://127.0.0.1:{port}/v1/capabilities", timeout=1) as resp:
                        caps = json.loads(resp.read())
                    break
                except (OSError, ValueError) as e:
                    last = e
                    time.sleep(0.1)
            else:
                raise ManageError(f"health check kandidat gagal: {type(last).__name__}")
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
    if (health.get("module") != MODULE_NAME or health.get("version") != manifest["version"]
            or health.get("protocol") != PROTOCOL_VERSION or not caps.get("provider")):
        raise ManageError("health/capabilities kandidat tidak cocok dengan manifestnya")


class Manager:
    def __init__(self, root):
        self.root = Path(root).resolve()
        self.versions = self.root / "versions"
        self.state_path = self.root / "state.json"

    def state(self):
        obj = read_json(self.state_path)
        base = {"current": None, "previous": None, "rolled_back_from": None}
        return {**base, **obj} if isinstance(obj, dict) else base

    def status(self):
        names = sorted(p.name for p in self.versions.iterdir()) if self.versions.exists() else []
        return {**self.state(),
                "installed": [n for n in names if VERSION_RE.match(n)],
                # Sisa salinan yang terputus di tengah jalan dilaporkan apa
                # adanya, tidak dihapus atau diaktifkan diam-diam.
                "incomplete_staging": [n for n in names if n.startswith(".staging-")],
                "protocol": PROTOCOL_VERSION}

    def _stage(self, source, manifest):
        target = self.versions / manifest["version"]
        if target.exists():
            # Direktori versi yang sudah ada (mis. staging yang selesai
            # disalin tetapi proses mati sebelum state ditulis) tidak
            # dipercaya begitu saja dan tidak pula dianggap rollback:
            # manifest/berkas wajibnya divalidasi, isinya wajib persis
            # kandidat, dan health check dijalankan sebelum boleh aktif.
            existing = validate_candidate(target)
            if existing["version"] != manifest["version"] \
                    or _tree_hash(target) != _tree_hash(source):
                raise ManageError(
                    f"versi {manifest['version']} sudah ada di versions/ dengan isi berbeda "
                    "dari kandidat; periksa direktori itu secara manual (mungkin sisa staging "
                    "atau salinan rusak), modul lama tetap aktif")
            health_check(target, manifest)
            return target
        self.versions.mkdir(parents=True, exist_ok=True)
        staging = Path(tempfile.mkdtemp(prefix=".staging-", dir=self.versions))
        try:
            shutil.copytree(source, staging, dirs_exist_ok=True,
                            ignore=shutil.ignore_patterns("__pycache__", ".git", "*.pyc"))
            health_check(staging, manifest)
            os.replace(staging, target)
        except BaseException:
            shutil.rmtree(staging, ignore_errors=True)
            raise
        return target

    def install_or_update(self, source):
        manifest = validate_candidate(source)
        self._stage(Path(source).resolve(), manifest)
        state = self.state()
        if state.get("current") == manifest["version"]:
            return self.status()
        # Mengaktifkan sendiri versi yang pernah di-rollback menghapus
        # penandanya; memasang versi lain tidak menghapus keputusan itu.
        marker = state.get("rolled_back_from")
        write_json_atomic(self.state_path,
                          {"current": manifest["version"], "previous": state.get("current"),
                           "rolled_back_from": None if marker == manifest["version"] else marker})
        return self.status()

    def rollback(self):
        state = self.state()
        previous = state.get("previous")
        if not previous or not (self.versions / previous).is_dir():
            raise ManageError("tidak ada versi sebelumnya untuk rollback")
        manifest = validate_candidate(self.versions / previous)
        health_check(self.versions / previous, manifest)
        # Penanda eksplisit keputusan operator: inilah yang dihormati start
        # berikutnya, bukan sekadar adanya direktori versi itu.
        write_json_atomic(self.state_path,
                          {"current": previous, "previous": state.get("current"),
                           "rolled_back_from": state.get("current")})
        return self.status()

    def current_dir(self, bundled):
        state = self.state()
        current = state.get("current")
        if not current:
            self.install_or_update(bundled)
        else:
            # Salinan terbundel yang lebih baru adalah update yang dibawa
            # repository: pasang dan aktifkan sekali (dengan health check
            # yang sama), kalau tidak operator diam-diam terus menjalankan
            # modul lama sesudah memperbarui GenVora. Direktori versi itu
            # yang sudah ada BUKAN bukti rollback — itu juga bentuk staging
            # yang selesai disalin lalu prosesnya mati sebelum state
            # ditulis — jadi staging seperti itu divalidasi lalu
            # dilanjutkan aktivasinya, atau dilaporkan bila isinya berbeda/
            # rusak. Yang dihormati hanya keputusan rollback yang tercatat:
            # penanda rolled_back_from, atau untuk state lama sebelum
            # penanda itu ada, previous yang sama (previous hanya pernah
            # diisi versi yang benar-benar pernah aktif). Bundel yang lebih
            # lama dari versi aktif tidak pernah menurunkan versi.
            manifest = read_json(Path(bundled) / "manifest.json")
            version = manifest.get("version") if isinstance(manifest, dict) else None
            rolled_back = version in (state.get("rolled_back_from"), state.get("previous"))
            if version and VERSION_RE.match(str(version)) and VERSION_RE.match(str(current)) \
                    and _version_tuple(version) > _version_tuple(current) and not rolled_back:
                self.install_or_update(bundled)
        return self.versions / self.state()["current"]


def main(argv=None):
    here = Path(__file__).resolve().parent
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--root", required=True, help="<storage>/modules/genvora-cloud")
    p.add_argument("command", choices=("status", "install", "update", "rollback", "path"))
    p.add_argument("--from", dest="source", help="direktori lokal kandidat (update)")
    a = p.parse_args(argv)
    manager = Manager(a.root)
    try:
        if a.command == "status":
            print(json.dumps(manager.status(), indent=2))
        elif a.command == "install":
            print(json.dumps(manager.install_or_update(here), indent=2))
        elif a.command == "update":
            if not a.source:
                raise ManageError("update butuh --from <direktori-lokal>")
            print(json.dumps(manager.install_or_update(a.source), indent=2))
        elif a.command == "rollback":
            print(json.dumps(manager.rollback(), indent=2))
        else:
            print(manager.current_dir(here))
    except ManageError as e:
        print(f"[cloud] {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
