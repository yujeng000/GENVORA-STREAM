"""Perakitan modul: satu objek layanan di balik protokol v1."""
import json
from pathlib import Path

from .api import OpenPlatformClient
from .assisted import AssistedDownloads
from .auth import AuthManager
from .protocol import PROTOCOL_VERSION
from .resolver import Resolver, public_item
from .storage import DataRoot
from .streaming import Downloads


def load_manifest(module_dir=None):
    root = Path(module_dir) if module_dir else Path(__file__).resolve().parent.parent
    return json.loads((root / "manifest.json").read_text(encoding="utf-8"))


class CloudService:
    def __init__(self, data_root, manifest=None, client=None, clock=None, assisted_options=None):
        self.manifest = manifest or load_manifest()
        self.data = DataRoot(data_root)
        self.data.cleanup_stale_tmp()
        self.client = client or OpenPlatformClient()
        kwargs = {"clock": clock} if clock else {}
        self.auth = AuthManager(self.data, self.client, **kwargs)
        self.resolver = Resolver(self.data, self.auth, self.client, **kwargs)
        self.downloads = Downloads(self.data, self.auth, self.client, self.resolver)
        # Unduhan terbantu tidak butuh kredensial atau jaringan; opsinya
        # hanya disuntikkan test (folder/probe fixture lokal).
        self.assisted = AssistedDownloads(self.data, **kwargs, **(assisted_options or {}))

    def health(self):
        return {
            "status": "ok",
            "module": self.manifest["name"],
            "version": self.manifest["version"],
            "protocol": PROTOCOL_VERSION,
            "data_root": str(self.data.root),
        }

    def capabilities(self):
        configured = self.auth.credentials() is not None
        return {
            "provider": "terabox",
            "display_name": "TeraBox",
            # Kemampuan nyata, bukan target: tanpa kredensial resmi tidak ada
            # login/resolve/unduhan Open Platform, dan stream Core tidak
            # diimplementasikan. Unduhan terbantu berdiri sendiri: pengguna
            # mengunduh di situs resmi, modul hanya menjemput berkas lokal.
            "auth": "device_code" if configured else "unavailable",
            "resolve": configured,
            "metadata": configured,
            "stream": False,
            "temp_download": configured,
            **self.assisted.capabilities(),
        }

    def item(self, item_id):
        return public_item(self.resolver.get(item_id))
