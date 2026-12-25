#!/usr/bin/env python3
"""Test E2E browser penuh (Playwright + Chromium) untuk v1.0.0 (mencakup v0.1-v0.15.0 rev2 + penutupan rilis AGPL-3.0-only).

Fase A (tanpa kata sandi): saklar terjemahan (tanpa saklar/jalur dubbing sejak v0.12.0), upload tus (termasuk koneksi diputus di tengah),
konversi MKV -> MP4, pemutaran URL langsung, halaman Antrean, impor dari tautan (yt-dlp palsu), transkripsi (subtitle di video, klik untuk lompat, unduh SRT).
Fase B (dengan kata sandi): login, sesi bertahan, transkripsi + subtitle di bawah autentikasi, logout.
Fase C (v0.4, provider terjemahan TIRUAN `mock`): terjemahkan dari UI, subtitle bilingual di video, override per video, bertahan setelah restart.
Fase D (v0.12.0, ketiadaan TTS/dubbing): sesudah transkripsi + terjemahan mock, halaman tontonan tanpa panel/saklar/toggle dubbing, endpoint lama 404 dan tidak membuat job, UI tidak memanggil /dubbing atau /api/tts; lalu halaman Provider (rantai terjemahan saja, mock ditandai tiruan, riwayat percobaan tanpa saringan jenis) dan saringan riwayat Antrean.
Fase E (v0.8): HLS tanpa CORS lewat relay, MP4 lintas-origin langsung lalu relay, HLS langsung ber-CORS
tanpa relay; video harus benar-benar maju dan tidak boleh ada pelanggaran CSP.
Fase F (v0.8 + v0.14.0): job gagal lalu retry, pembatalan job berjalan, hapus riwayat dan batalkan+hapus dari Antrean tanpa menghapus video Pustaka, hapus media, 404, semua halaman utama,
dashboard monitoring resource asli + thumbnail frame asli + sidebar collapsed berlabel + status sistem/pekerjaan ringkas tanpa maskot + reduced-motion, viewport sempit. Fase B ditambah pencabutan sesi setelah kata sandi berubah.
Fase I (v0.15.0): Unggah Potong bagian dengan pratinjau lokal, rentang manual,
Putar potongan, mode potong+transkripsi+terjemahan mock, hanya potongan yang
tersisa/diproses, badge Pustaka/Watch, panel Watch potong saja, hapus riwayat
job potong tanpa menghapus media, dan viewport ponsel.
Fase H (v0.13.0): supervisor satu perintah dengan fixture Whisper/Hy-MT3/Cloud;
panel Provider membuktikan Matikan/Nyalakan/Restart lewat PID/port/health nyata,
konfirmasi sesi assisted aktif, port bentrok tidak membunuh proses asing, dan auth.
Fase G (GenVora-Cloud v1.0.0): modul cloud sungguhan dari repo ini dengan folder unduhan
fixture lokal; anchor situs resmi TIDAK diklik, tanpa akun, dan route guard memutus +
mencatat permintaan http/https browser yang bukan ke 127.0.0.1:<port> (hanya itu yang
dibuktikannya; skema lain dan jaringan proses server/modul tidak diawasinya). Satu berkas .crdownload yang menjadi .mp4
otomatis masuk Pustaka dan hilang dari folder unduhan, lalu transkripsi fake + terjemahan mock
otomatis; beberapa berkas menunggu pilihan; pemantauan bisa dibatalkan.
Setiap fase juga diperiksa bersih: tanpa pageerror, pelanggaran CSP, atau error console/jaringan
tak terduga (galat yang sengaja dipicu diizinkan sempit per fase). Bila gagal, screenshot,
diagnostik, dan log disimpan ke tests/end-to-end/artifacts/ (atau GENVORA_E2E_ARTIFACTS).
Mesin transkripsi yang dipakai adalah worker Python sungguhan dalam mode --fake (tanpa model).
Bahan HLS/MP4 dibuat lokal oleh FFmpeg; tidak ada situs, model, atau data pribadi yang disentuh.

Prasyarat: pip install -r tests/end-to-end/requirements.txt && playwright install chromium
(atau GENVORA_E2E_CHROMIUM ke Chrome/Chromium terpasang); ffmpeg; dependensi web terpasang
(`npm install` di apps/web) dan toolchain Rust. Backend dibangun oleh skrip ini, dan apps/web/dist
dibangun ulang otomatis bila tidak ada atau lebih lama dari sumber web.
Variabel GENVORA_* warisan dari terminal sengaja dibuang agar konfigurasi pribadi tidak mengubah test.
Opsional: GENVORA_E2E_PORT / GENVORA_E2E_FILE_PORT / GENVORA_E2E_ENGINE_PORT / GENVORA_E2E_CLOUD_PORT / GENVORA_E2E_HYMT3_PORT (port lain),
GENVORA_E2E_CHROMIUM (path biner Chromium yang sudah ada, sebagai pengganti unduhan Playwright).
Log backend/mesin/server file disimpan sementara dan ekornya dicetak bila test gagal.
Jalankan: python3 tests/end-to-end/smoke.py
"""
import functools, http.server, json, os, pathlib, re, shutil, socket, subprocess, sys, tempfile, threading, time, urllib.request
from playwright.sync_api import sync_playwright, expect

ROOT = pathlib.Path(__file__).resolve().parents[2]
PORT = int(os.environ.get("GENVORA_E2E_PORT", "18080"))
FILE_PORT = int(os.environ.get("GENVORA_E2E_FILE_PORT", "18081"))
ENGINE_PORT = int(os.environ.get("GENVORA_E2E_ENGINE_PORT", "18090"))
CLOUD_PORT = int(os.environ.get("GENVORA_E2E_CLOUD_PORT", "18091"))
HYMT3_PORT = int(os.environ.get("GENVORA_E2E_HYMT3_PORT", "18092"))
CHROMIUM = os.environ.get("GENVORA_E2E_CHROMIUM") or None
ARTIFACTS = pathlib.Path(os.environ.get("GENVORA_E2E_ARTIFACTS", ROOT / "tests/end-to-end/artifacts"))
# Konfigurasi GENVORA_* pribadi (provider, kata sandi, storage, ...) tidak boleh bocor ke test;
# variabel E2E di atas sudah dibaca lebih dulu. Tiap fase memasang GENVORA_* miliknya sendiri.
BASE_ENV = {k: v for k, v in os.environ.items() if not k.startswith("GENVORA_")}
BASE = f"http://127.0.0.1:{PORT}"
tmp = pathlib.Path(tempfile.mkdtemp(prefix="genvora-e2e-"))
procs, log_paths, log_handles = [], [], []
diagnostics, open_pages = [], []   # bukti per fase: pageerror, console, jaringan gagal, HTTP >= 400
browser_version = None

def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-y", "-v", "error", *args], check=True, env=BASE_ENV)

def ensure_web_dist():
    """dist harus ada dan tidak lebih lama dari sumber web, kalau tidak dibangun ulang."""
    web = ROOT / "apps/web"
    index = web / "dist/index.html"
    sources = [web / n for n in ("index.html", "package.json", "vite.config.ts", "tsconfig.json")]
    sources += [f for f in (web / "src").rglob("*") if f.is_file()]
    if index.is_file() and index.stat().st_mtime >= max(f.stat().st_mtime for f in sources if f.is_file()):
        return
    if not (web / "node_modules").is_dir():
        sys.exit("apps/web/dist tidak ada/basi dan node_modules belum terpasang; jalankan `npm install` di apps/web dulu")
    print("apps/web/dist tidak ada/basi; membangun ulang...")
    subprocess.run(["npm", "run", "build"], cwd=web, env=BASE_ENV, check=True)

def spawn(args, label, env=None):
    """Proses latar dengan stdout+stderr ke log sementara (dicetak ekornya bila gagal)."""
    path = tmp / f"{label}-{len(log_paths)}.log"
    handle = open(path, "wb")
    log_paths.append(path); log_handles.append(handle)
    p = subprocess.Popen(args, env=BASE_ENV if env is None else env, stdout=handle, stderr=subprocess.STDOUT)
    procs.append(p)
    return p

def wait_ready(p, url, tries, label):
    for _ in range(tries):
        if p.poll() is not None:
            break
        try:
            urllib.request.urlopen(url, timeout=2); return p
        except Exception: time.sleep(0.25)
    sys.exit(f"{label} tidak siap")

def start_engine(name, delay=0.0):
    p = spawn([sys.executable, str(ROOT / "engines/whisper/server.py"), "--fake", "--fake-delay", str(delay), "--port", str(ENGINE_PORT),
               "--audio-root", str(tmp / name / "audio")], f"engine-{name}")
    return wait_ready(p, f"http://127.0.0.1:{ENGINE_PORT}/health", 40, "mesin")

def start_server(name, **extra):
    env = {**BASE_ENV, "GENVORA_BIND": f"127.0.0.1:{PORT}", "GENVORA_STORAGE_DIR": str(tmp / name),
           "GENVORA_WEB_DIR": str(ROOT / "apps/web/dist"), "GENVORA_ENGINE_URL": f"http://127.0.0.1:{ENGINE_PORT}", **extra}
    p = spawn([str(ROOT / "target/debug/genvora-core")], f"backend-{name}", env=env)
    return wait_ready(p, BASE + "/api/health", 80, "backend")

def start_cloud(name, downloads):
    """Modul GenVora-Cloud sungguhan, langsung dari repo (bukan tiruan): data di
    <storage>/modules/genvora-cloud/data, folder unduhan fixture dari operator,
    masa stabil dipendekkan khusus test. Tanpa kredensial layanan apa pun."""
    env = {**BASE_ENV, "GENVORA_CLOUD_DOWNLOADS_DIR": str(downloads), "GENVORA_CLOUD_ASSISTED_STABLE_SECS": "1"}
    p = spawn([sys.executable, str(ROOT / "modules/genvora-cloud/server.py"),
               "--data-root", str(tmp / name / "modules/genvora-cloud/data"), "--port", str(CLOUD_PORT)],
              f"cloud-{name}", env=env)
    return wait_ready(p, f"http://127.0.0.1:{CLOUD_PORT}/health", 40, "modul cloud")

def terminate(p):
    if p.poll() is None:
        p.terminate()
        try: p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            p.kill(); p.wait(timeout=5)

def stop(p):
    terminate(p)
    if p in procs: procs.remove(p)

def dump_logs():
    for path in log_paths:
        try: text = path.read_text(errors="replace")
        except OSError: continue
        if text.strip():
            print(f"--- ekor log {path.name} ---", file=sys.stderr)
            print("\n".join(text.splitlines()[-40:]), file=sys.stderr)

def launch(p):
    global browser_version
    b = p.chromium.launch(**({"executable_path": CHROMIUM} if CHROMIUM else {}))
    if browser_version is None:
        browser_version = b.version
        print(f"browser: Chromium/Chrome {browser_version} ({CHROMIUM or 'unduhan Playwright'})")
    return b

def cues_loaded(pg, timeout=15000):
    """Subtitle benar-benar dimuat browser dari /transcript.vtt (bukan sekadar elemen <track>)."""
    pg.wait_for_function("""() => { const t = document.querySelector('video')?.textTracks[0];
        if (!t) return false; if (t.mode === 'disabled') t.mode = 'hidden'; return !!t.cues && t.cues.length > 0; }""", timeout=timeout)
    return pg.evaluate("document.querySelector('video').textTracks[0].cues.length")

def video_plays(pg, timeout=15000):
    pg.wait_for_selector("video", timeout=timeout)
    pg.wait_for_function("() => document.querySelector('video').readyState>=1", timeout=timeout)
    assert not pg.evaluate("!!document.querySelector('video').error"), "elemen video melaporkan error"

def watch(pg, fase):
    """Catat semua sinyal kegagalan browser satu fase; diperiksa check_clean()."""
    rec = {"fase": fase, "pageerror": [], "console": [], "requestfailed": [], "http": [], "forbidden": []}
    diagnostics.append(rec); open_pages.append(pg)
    pg.on("pageerror", lambda e: rec["pageerror"].append(str(e)))
    def on_console(m):
        if m.type == "error":
            rec["console"].append(f"{m.text} @ {(m.location or {}).get('url', '')}")
    pg.on("console", on_console)
    pg.on("requestfailed", lambda r: rec["requestfailed"].append(f"{r.method} {r.url} {r.failure}"))
    pg.on("response", lambda r: r.status >= 400 and rec["http"].append(f"{r.status} {r.request.method} {r.url}"))
    # v0.12.0: UI tidak boleh memanggil endpoint TTS/dubbing lama sama sekali.
    # Probe 404 yang disengaja memakai pg.request (bukan permintaan halaman), jadi tidak tercatat di sini.
    pg.on("request", lambda r: re.search(r"/api/tts($|[/?])|/dubbing($|[/?])|/dub($|[/?])", r.url)
          and rec["forbidden"].append(f"{r.method} {r.url}"))
    return rec

def check_clean(rec, allow=()):
    """Tidak ada pageerror, pelanggaran CSP, atau error console/jaringan tak terduga.

    `allow` adalah potongan URL yang sempit untuk galat yang sengaja dipicu fase
    itu (mis. kata sandi salah, unggahan yang diputus); CSP tidak pernah diizinkan.
    """
    allowed = tuple(allow)  # "a|b" = semua potongan harus ada; tanpa pengecualian umum (v0.12.0)
    bad = []
    bad += [f"pageerror: {x}" for x in rec["pageerror"]]
    bad += [f"panggilan TTS/dubbing terlarang: {x}" for x in rec["forbidden"]]
    for kind in ("console", "requestfailed", "http"):
        for x in rec[kind]:
            # ERR_ABORTED = permintaan panjang (SSE, media) yang ditutup browser saat navigasi.
            if kind == "requestfailed" and x.endswith("net::ERR_ABORTED"):
                continue
            if "Content Security Policy" in x or not any(all(part in x for part in a.split("|")) for a in allowed):
                bad.append(f"{kind}: {x}")
    assert not bad, f"fase {rec['fase']} tidak bersih:\n" + "\n".join(bad)

def save_artifacts():
    """Screenshot + diagnostik + log saat gagal, agar kegagalan bisa didiagnosis."""
    try:
        dest = ARTIFACTS / time.strftime("%Y%m%d-%H%M%S")
        dest.mkdir(parents=True, exist_ok=True)
        (dest / "diagnostics.json").write_text(json.dumps({"browser": browser_version, "fases": diagnostics}, indent=2))
        for i, pg in enumerate(open_pages):
            try:
                if not pg.is_closed():
                    pg.screenshot(path=str(dest / f"page-{i}.png"))
                    (dest / f"page-{i}.url.txt").write_text(pg.url)
            except Exception:
                pass
        for path in log_paths:
            try: shutil.copy(path, dest / path.name)
            except OSError: pass
        print(f"artefak kegagalan: {dest}", file=sys.stderr)
    except Exception as e:
        print(f"gagal menyimpan artefak: {e}", file=sys.stderr)

class FileHandler(http.server.SimpleHTTPRequestHandler):
    """Server sumber lokal. /cors/... memberi Access-Control-Allow-Origin (sumber
    yang ramah CORS); jalur lain tidak, seperti sumber HLS pada umumnya."""
    def log_message(self, *a):
        pass
    def translate_path(self, path):
        self._cors = path.startswith("/cors/")
        return super().translate_path(path[5:] if self._cors else path)
    def end_headers(self):
        if getattr(self, "_cors", False):
            self.send_header("Access-Control-Allow-Origin", "*")
        super().end_headers()

def serve_files():
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", FILE_PORT), functools.partial(FileHandler, directory=str(tmp)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv

def video_advances(pg, timeout=20000):
    """Video benar-benar maju, bukan hanya metadata terbaca."""
    pg.wait_for_selector("video", timeout=timeout)
    pg.wait_for_function("() => document.querySelector('video').readyState >= 2", timeout=timeout)
    assert not pg.evaluate("!!document.querySelector('video').error"), "elemen video melaporkan error"
    pg.evaluate("() => { const v = document.querySelector('video'); v.muted = true; return v.play(); }")
    pg.wait_for_function("() => document.querySelector('video').currentTime > 0.5", timeout=timeout)
    at = pg.evaluate("document.querySelector('video').currentTime")
    pg.evaluate("document.querySelector('video').pause()")
    return at


try:
    ensure_web_dist()
    subprocess.run(["cargo", "build", "-q", "-p", "genvora-core"], cwd=ROOT, check=True, env=BASE_ENV)
    # --- bahan uji ---
    mp4 = tmp / "kecil.mp4"
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=320x180:rate=15:duration=2", "-f", "lavfi", "-i", "sine=duration=2",
           "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart", "-shortest", str(mp4))
    mkv = tmp / "film.mkv"
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=320x180:rate=15:duration=2", "-f", "lavfi", "-i", "sine=duration=2",
           "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", str(mkv))
    besar = tmp / "besar.mp4"   # > 8 MB agar upload terbagi minimal 2 potongan
    ffmpeg("-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=14", "-c:v", "libx264", "-b:v", "14M",
           "-maxrate", "14M", "-bufsize", "14M", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(besar))
    assert besar.stat().st_size > 9 * 1024 * 1024, "file uji terlalu kecil untuk menguji potongan"

    panjang = tmp / "panjang.mp4"   # 14 dtk -> mesin fake menghasilkan 5 segmen (tiap 3 dtk)
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=160x90:rate=10:duration=14", "-f", "lavfi", "-i", "sine=duration=14",
           "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart", "-shortest", str(panjang))

    hls_dir = tmp / "hls"; hls_dir.mkdir()
    ffmpeg("-f", "lavfi", "-i", "testsrc=size=320x180:rate=15:duration=8", "-f", "lavfi", "-i", "sine=duration=8",
           "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "30", "-keyint_min", "30", "-sc_threshold", "0",
           "-c:a", "aac", "-shortest", "-hls_time", "2", "-hls_playlist_type", "vod",
           "-hls_segment_filename", str(hls_dir / "seg%03d.ts"), str(hls_dir / "stream.m3u8"))
    assert (hls_dir / "stream.m3u8").is_file() and len(list(hls_dir.glob("seg*.ts"))) >= 3

    # yt-dlp PALSU: `--version`, `-J` (info), dan unduh (menyalin kecil.mp4 ke path -o). yt-dlp asli tidak diuji di sini.
    fake = tmp / "fake-yt-dlp"
    fake.write_text(f"""#!/bin/sh
mode=download; out=""; prev=""
for a in "$@"; do
  [ "$a" = "--version" ] && {{ echo 2099.01.01; exit 0; }}
  [ "$a" = "-J" ] && mode=info
  [ "$prev" = "-o" ] && out="$a"
  prev="$a"
done
if [ "$mode" = info ]; then echo '{{"title":"Impor Uji","duration":2}}'; exit 0; fi
out=$(echo "$out" | sed 's/%(ext)s/mp4/')
i=0; while [ $i -lt 5 ]; do i=$((i+1)); echo "dl:$((i*100))/500/NA"; sleep 0.15; done
cp '{mp4}' "$out"
""")
    fake.chmod(0o755)

    # ===== FASE A =====
    eng = start_engine("a")
    srv = start_server("a", GENVORA_ALLOW_PRIVATE_URLS="1", GENVORA_YTDLP_ENABLED="1", GENVORA_YTDLP_BIN=str(fake))
    files = serve_files()

    with sync_playwright() as p:
        b = launch(p); ctx = b.new_context(); pg = ctx.new_page()
        rec = watch(pg, "A")

        # 1. saklar terjemahan; tidak ada saklar/jalur dubbing (dihapus v0.12.0)
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "subtitle_mode": "both", "target_language": "id"})
        pg.goto(BASE + "/settings"); pg.wait_for_selector(".lanes")
        sw = lambda n: pg.locator(f'.lanes [role=switch][aria-label^="{n}"]')
        assert sw("Terjemahan").get_attribute("aria-checked") == "true"
        assert sw("Dubbing").count() == 0, "saklar dubbing harus sudah dihapus"
        assert pg.locator(".lanes .lane").count() == 2, "jalur hanya audio asli + terjemahan"
        sw("Terjemahan").click()
        expect(sw("Terjemahan")).to_have_attribute("aria-checked", "false")
        sw("Terjemahan").click()
        expect(sw("Terjemahan")).to_have_attribute("aria-checked", "true")
        mode = pg.locator(".lanes-foot strong").inner_text()
        assert mode in ("Audio asli", "Subtitle terjemahan"), mode
        assert "Dubbing" not in pg.locator("main").inner_text()
        opts = pg.request.get(BASE + "/api/settings").json()
        assert "dubbing_enabled" not in opts["options"] and "dubbing_enabled" not in opts["effective"]
        assert opts["effective"]["playback_mode"] in ("original", "subtitled")
        print("OK 1  saklar terjemahan, tanpa saklar/jalur dubbing")

        # 2. upload tus + pemutaran
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(mp4))
        pg.click("text=Tonton sekarang"); video_plays(pg)
        print("OK 2  upload tus + putar MP4")

        # 3. upload besar dengan koneksi diputus di PATCH kedua -> otomatis dilanjutkan
        seen = {"patch": 0, "aborted": 0}
        def flaky(route):
            if route.request.method == "PATCH":
                seen["patch"] += 1
                if seen["patch"] == 2:
                    seen["aborted"] += 1; return route.abort("connectionreset")
            route.continue_()
        pg.route("**/api/tus/*", flaky)
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(besar))
        pg.wait_for_selector("text=Tonton sekarang", timeout=60000)
        pg.unroute("**/api/tus/*")
        assert seen["aborted"] == 1 and seen["patch"] >= 3, seen
        pg.click("text=Tonton sekarang"); video_plays(pg)
        print(f"OK 3  upload dilanjutkan otomatis setelah koneksi putus (PATCH={seen['patch']})")

        # 4. MKV: dikonversi otomatis, pemutar muncul sendiri setelah selesai
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(mkv))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang")
        video_plays(pg, timeout=60000)
        assert "film.mkv" in pg.locator("h1").inner_text()
        print("OK 4  MKV dikonversi lalu diputar")

        # 5. Antrean
        pg.goto(BASE + "/queue"); pg.wait_for_selector(".chip")
        assert "Selesai" in pg.locator(".chip").first.inner_text()
        print("OK 5  halaman Antrean")

        # 6. URL langsung (kriteria v0.1 #8)
        pg.goto(BASE + "/stream"); pg.fill("#url", f"http://127.0.0.1:{FILE_PORT}/kecil.mp4"); pg.click("text=Periksa & putar")
        video_plays(pg)
        print("OK 6  streaming URL langsung")

        # 6b. impor dari tautan -> Pustaka -> bisa diputar dan ditranskripsi seperti video unggahan
        pg.goto(BASE + "/stream"); pg.fill("#url", f"http://127.0.0.1:{FILE_PORT}/watch?v=impor")
        btn = pg.locator("button:has-text('Impor ke Pustaka')")
        assert btn.is_disabled(), "tombol impor harus nonaktif sebelum hak dikonfirmasi"
        pg.check(".check input"); assert btn.is_enabled()
        btn.click(); pg.wait_for_selector("text=Buka video", timeout=30000)
        pg.click("text=Buka video"); video_plays(pg)
        assert "Impor Uji.mp4" in pg.locator("h1").inner_text()
        pg.click("button:has-text('Buat transkrip')"); pg.wait_for_selector(".tp-list li", timeout=30000)
        pg.goto(BASE + "/library"); pg.wait_for_selector("text=Impor Uji.mp4"); assert "dari 127.0.0.1" in pg.locator("li:has-text('Impor Uji.mp4')").inner_text()
        print("OK 6b impor dari tautan: unduh, putar, transkripsi")

        # 7. transkripsi: buat, subtitle muncul di video, klik segmen = lompat, unduh SRT
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        pg.wait_for_selector("text=Buat transkrip")
        assert pg.locator("track").count() == 0, "tanpa transkrip tidak boleh ada track"
        pg.click("button:has-text('Buat transkrip')")
        pg.wait_for_selector(".tp-list li", timeout=30000)
        assert pg.locator(".tp-list li").count() == 5
        assert "Segmen uji 1" in pg.locator(".tp-list li").first.inner_text()
        n = cues_loaded(pg); assert n == 5, n
        pg.locator(".tp-list li").nth(2).locator("button").click()                  # segmen ke-3 mulai di 6 dtk
        pg.wait_for_function("() => Math.abs(document.querySelector('video').currentTime - 6) < 0.6")
        pg.wait_for_selector(".tp-list li[data-active='true']")
        pg.wait_for_timeout(500)
        active = pg.evaluate("Array.from(document.querySelector('video').textTracks[0].activeCues).map(c => c.text.trim())")
        assert active == ['Segmen uji 3'], f"hanya satu cue boleh aktif setelah lompat, dapat {active}"
        srt = pg.evaluate("fetch(document.querySelector('a[download]').href).then(async r => [r.status, await r.text()])")
        assert srt[0] == 200 and srt[1].startswith("1\n00:00:00,000 --> 00:00:03,000\nSegmen uji 1"), srt
        pg.goto(BASE + "/subtitles"); pg.wait_for_selector("text=5 segmen")
        print("OK 7  transkripsi: subtitle di video, lompat, SRT, halaman Subtitle")

        # 8. saklar subtitle "tanpa subtitle" menyembunyikan track
        pg.goto(BASE + "/settings"); pg.wait_for_selector(".lanes")
        pg.click("label:has-text('Tanpa subtitle') input"); pg.wait_for_timeout(500)
        pg.goto(BASE + "/library"); pg.click("text=panjang.mp4"); video_plays(pg)
        assert pg.locator("track").count() == 0, "mode tanpa subtitle harus menyembunyikan track"
        pg.goto(BASE + "/settings"); pg.wait_for_selector(".lanes"); pg.click("label:has-text('Asli + terjemahan') input"); pg.wait_for_timeout(400)
        print("OK 8  mode subtitle mengatur tampilan di video")

        check_clean(rec, allow=("/api/tus/",))   # PATCH yang sengaja diputus pada langkah 3
        b.close()
    files.shutdown(); files.server_close(); stop(srv); stop(eng)


    # ===== FASE C: terjemahan v0.4 (provider mock; bukan terjemahan nyata) =====
    eng = start_engine("c")
    srv = start_server("c", GENVORA_TRANSLATION_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "C")
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        vid = pg.url.rstrip("/").split("/")[-1]
        pg.wait_for_selector("text=Buat transkrip")
        assert pg.locator(".tr-panel button:has-text('Terjemahkan')").is_disabled(), "tanpa transkrip tombol terjemah harus nonaktif"
        pg.click("button:has-text('Buat transkrip')"); pg.wait_for_selector(".tp-list li", timeout=30000)
        assert cues_loaded(pg) == 5

        # 10. terjemahkan dari UI -> progres/selesai -> subtitle bilingual dimuat browser
        assert "tiruan" in pg.locator(".tr-panel").inner_text(), "provider mock harus ditandai tiruan"
        pg.click(".tr-panel button:has-text('Terjemahkan')")
        pg.wait_for_selector(".tr-result", timeout=30000)
        assert "5 dari 5 segmen diterjemahkan ke Indonesia" in pg.locator(".tr-result").inner_text()
        pg.wait_for_selector(".tp-list .tr-line", timeout=10000)
        pg.wait_for_function("() => document.querySelector('video').textTracks[0]?.label.includes('+')", timeout=15000)
        texts = pg.evaluate("""() => { const t = document.querySelector('video').textTracks[0]; t.mode = 'hidden';
            return Array.from(t.cues).map(c => c.text); }""")
        assert len(texts) == 5 and texts[0].startswith("Segmen uji 1") and "[id] Segmen uji 1" in texts[0], texts
        starts = pg.evaluate("Array.from(document.querySelector('video').textTracks[0].cues).map(c => c.startTime)")
        assert starts == [0, 3, 6, 9, 12], starts
        print("OK 10 terjemahkan dari UI, subtitle bilingual dengan timestamp asli")

        # 11. empat mode subtitle lewat override per video
        def mode(label, expect_cues, expect_in=None, absent=None):
            pg.select_option("#tr-mode", label); pg.wait_for_timeout(600)
            if expect_cues == 0:
                assert pg.locator("track").count() == 0, "tanpa subtitle: tidak boleh ada track"; return
            n = cues_loaded(pg); assert n == expect_cues, n
            t = pg.evaluate("Array.from(document.querySelector('video').textTracks[0].cues).map(c => c.text).join('|')")
            if expect_in: assert expect_in in t, t
            if absent: assert absent not in t, t
        mode("original", 5, "Segmen uji 1", "[id]")
        mode("translated", 5, "[id] Segmen uji 1", "Segmen uji 1\n")
        mode("both", 5, "[id] Segmen uji 1")
        mode("off", 0)
        pg.select_option("#tr-mode", "__follow__"); pg.wait_for_timeout(500)
        g = pg.request.get(BASE + "/api/settings").json()["options"]
        assert g["subtitle_mode"] == "both" and g["target_language"] == "id", "override video tidak boleh mengubah global"
        print("OK 11 asli / terjemahan / bilingual / tanpa subtitle; global tidak berubah")

        # 12. translation OFF per video: subtitle asli tetap ada, tombol nonaktif, tidak ada job baru
        jobs_before = len(pg.request.get(BASE + "/api/jobs").json()["items"])
        pg.select_option("#tr-enabled", "off"); pg.wait_for_timeout(600)
        assert cues_loaded(pg) == 5
        t = pg.evaluate("Array.from(document.querySelector('video').textTracks[0].cues).map(c => c.text).join('|')")
        assert "[id]" not in t and "Segmen uji 1" in t, t
        assert pg.locator(".tr-panel button:has-text('Terjemahkan')").is_disabled()
        eff = pg.request.get(BASE + f"/api/media/{vid}/settings").json()["effective"]
        assert eff["translation_enabled"] is False
        assert pg.request.post(BASE + f"/api/media/{vid}/translate").status == 409
        assert len(pg.request.get(BASE + "/api/jobs").json()["items"]) == jobs_before, "OFF tidak boleh membuat job"
        pg.select_option("#tr-enabled", "__follow__"); pg.wait_for_timeout(400)
        print("OK 12 translation OFF per video: subtitle asli tetap, tanpa job")

        # 13. target English khusus video ini + bertahan setelah reload dan restart backend
        pg.select_option("#tr-target", "en"); pg.wait_for_timeout(600)
        pg.reload(); pg.wait_for_selector("#tr-target")
        assert pg.locator("#tr-target").input_value() == "en"
        assert pg.request.get(BASE + "/api/settings").json()["options"]["target_language"] == "id"
        b.close()
    stop(srv)
    srv = start_server("c", GENVORA_TRANSLATION_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec_c2 = watch(pg, "C-restart")
        pg.goto(BASE + f"/watch/{vid}"); pg.wait_for_selector("#tr-target")
        assert pg.locator("#tr-target").input_value() == "en", "override harus bertahan setelah restart"
        pg.select_option("#tr-target", "__follow__"); pg.wait_for_timeout(500)
        pg.wait_for_selector(".tr-result"); assert "Indonesia" in pg.locator(".tr-result").inner_text(), "hasil terjemahan dimuat kembali setelah restart"
        cues_loaded(pg)
        print("OK 13 override dan hasil terjemahan bertahan setelah reload dan restart")
        check_clean(rec); check_clean(rec_c2)
        b.close()
    stop(srv); stop(eng)

    # ===== FASE D: ketiadaan TTS/dubbing v0.12.0 (terjemahan mock tetap jalan) =====
    eng = start_engine("d")
    srv = start_server("d", GENVORA_TRANSLATION_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "D")
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        vid = pg.url.rstrip("/").split("/")[-1]
        assert pg.locator(".rail a[href='/providers']").count() == 1, "Provider adalah halaman nyata di navigasi utama"
        pg.click("button:has-text('Buat transkrip')"); pg.wait_for_selector(".tp-list li", timeout=30000)
        pg.click(".tr-panel button:has-text('Terjemahkan')"); pg.wait_for_selector(".tr-result", timeout=30000)
        assert "5 dari 5 segmen diterjemahkan ke Indonesia" in pg.locator(".tr-result").inner_text()

        # 14. tidak ada panel/saklar/toggle dubbing di halaman tontonan sesudah terjemahan selesai
        assert pg.locator(".dub-panel").count() == 0
        assert pg.locator("#dub-enabled").count() == 0 and pg.locator("#dub-voice").count() == 0
        assert pg.locator("[data-audio='dubbed']").count() == 0
        assert pg.locator("audio").count() == 0, "tidak boleh ada elemen audio dubbing terpisah"
        assert not pg.evaluate("document.querySelector('video').muted"), "video tidak boleh dibisukan trek dubbing"
        body = pg.locator("main").inner_text()
        assert "Dubbing" not in body and "TTS" not in body, body
        media = pg.request.get(BASE + f"/api/media/{vid}").json()
        assert "dubbings" not in media, list(media)
        eff = pg.request.get(BASE + f"/api/media/{vid}/settings").json()
        assert "dubbing_enabled" not in (eff["overrides"] or {}) and "dubbing_enabled" not in eff["effective"]
        assert eff["effective"]["playback_mode"] in ("original", "subtitled")
        print("OK 14 halaman tontonan tanpa panel/saklar/toggle dubbing")

        # 15. endpoint lama 404 (bukan SPA 200/501) dan tidak membuat job; payload settings lama tetap diterima
        jobs_before = len(pg.request.get(BASE + "/api/jobs").json()["items"])
        for method, path in (("post", f"/api/media/{vid}/dub"), ("get", f"/api/media/{vid}/dubbing?lang=id"),
                             ("delete", f"/api/media/{vid}/dubbing?lang=id"), ("get", f"/api/media/{vid}/dubbing/audio?lang=id"),
                             ("get", "/api/tts")):
            status = getattr(pg.request, method)(BASE + path).status
            assert status == 404, f"{method.upper()} {path} -> {status}, harus 404"
        assert len(pg.request.get(BASE + "/api/jobs").json()["items"]) == jobs_before, "endpoint lama tidak boleh membuat job"
        lama = pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "dubbing_enabled": True, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
        assert lama.status == 200 and "dubbing_enabled" not in lama.json()["options"], "field lama diterima tetapi tidak diekspos"
        print("OK 15 endpoint dubbing/TTS lama 404 tanpa job baru, payload lama diterima inert")

        # 16. audio asli + subtitle tetap, bertahan setelah reload, Antrean tanpa label/saringan dubbing
        assert cues_loaded(pg) == 5
        assert pg.locator("track").count() == 1
        pg.reload(); pg.wait_for_selector(".tr-result", timeout=15000)
        assert pg.locator(".dub-panel").count() == 0 and pg.locator("audio").count() == 0
        assert cues_loaded(pg) == 5
        pg.goto(BASE + "/queue"); pg.wait_for_selector(".rows-jobs")
        assert "Dubbing" not in pg.locator(".rows-jobs").inner_text(), "Antrean tidak boleh berlabel Dubbing"
        kinds = pg.eval_on_selector_all("#queue-kind option", "els => els.map(e => e.value)")
        assert "dub" not in kinds, kinds
        print("OK 16 audio asli + subtitle bertahan setelah reload, Antrean tanpa dubbing")

        # 17. halaman Provider: rantai terjemahan saja + riwayat; saringan Antrean terjemahan
        pg.click(".rail a[href='/providers']"); pg.wait_for_selector("text=Rantai terjemahan", timeout=15000)
        pg.wait_for_selector("section[aria-label='Riwayat percobaan provider'] .rows li", timeout=15000)
        body = pg.locator("main").inner_text()
        assert "Rantai TTS" not in body and "nada tiruan" not in body, "rantai TTS harus sudah dihapus"
        assert "bukan terjemahan sungguhan" in body, "mock terjemahan harus ditandai tiruan"
        assert "Sehat" in body and "Biaya dan kuota tidak tersedia" in body, "health tampil, biaya tidak dikarang"
        assert pg.locator("main input").count() == 0, "tidak ada form kunci API"
        assert pg.locator("#history-capability").count() == 0, "saringan jenis riwayat (termasuk TTS) harus sudah dihapus"
        rows = pg.locator("section[aria-label='Riwayat percobaan provider'] .rows").inner_text()
        assert "Terjemahan ·" in rows and "TTS" not in rows, rows
        providers = pg.request.get(BASE + "/api/providers").json()
        assert "tts" not in providers and "translation" in providers, list(providers)
        assert pg.request.get(BASE + "/api/providers/history?capability=tts").status == 400
        pg.goto(BASE + "/queue"); pg.wait_for_selector("#queue-kind")
        pg.select_option("#queue-kind", "translate"); pg.select_option("#queue-status", "succeeded")
        pg.wait_for_selector(".rows-jobs", timeout=10000)
        assert "Terjemahan" in pg.locator(".rows-jobs").inner_text(), "saringan riwayat harus menemukan job terjemahan"
        assert "Halaman riwayat dari server" in pg.locator("main").inner_text(), "halaman query tidak boleh mengaku langsung"
        print("OK 17 halaman Provider terjemahan saja, riwayat, saringan Antrean")
        check_clean(rec)   # termasuk: UI tidak pernah memanggil /dubbing atau /api/tts
        b.close()
    stop(srv); stop(eng)

    # ===== FASE E: HLS, relay, dan CSP (bahan lokal; sumber tanpa CORS kecuali /cors/) =====
    files = serve_files()
    srv = start_server("e", GENVORA_ALLOW_PRIVATE_URLS="1", GENVORA_RELAY_ENABLED="1")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "E")
        # 18. HLS tanpa CORS diputar lewat relay (pilihan otomatis UI) dan benar-benar maju
        pg.goto(BASE + "/stream"); pg.fill("#url", f"http://127.0.0.1:{FILE_PORT}/hls/stream.m3u8"); pg.click("text=Periksa & putar")
        pg.wait_for_selector("text=Diputar lewat relay server", timeout=15000)
        at = video_advances(pg)
        print(f"OK 18 HLS tanpa CORS lewat relay maju ({at:.2f} dtk)")

        # 19. MP4 lintas-origin langsung, lalu dipindah ke relay dari UI
        pg.goto(BASE + "/stream"); pg.fill("#url", f"http://127.0.0.1:{FILE_PORT}/panjang.mp4"); pg.click("text=Periksa & putar")
        video_advances(pg)
        pg.click("button:has-text('Putar lewat relay server')")
        pg.wait_for_selector("text=Diputar lewat relay server", timeout=15000)
        video_advances(pg)
        print("OK 19 MP4 lintas-origin langsung lalu lewat relay")
        check_clean(rec)
        b.close()
    stop(srv)

    # Relay mati: HLS langsung dari sumber ber-CORS (hls.js atau native, tergantung browser)
    srv = start_server("e2", GENVORA_ALLOW_PRIVATE_URLS="1")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "E2")
        pg.goto(BASE + "/stream"); pg.fill("#url", f"http://127.0.0.1:{FILE_PORT}/cors/hls/stream.m3u8"); pg.click("text=Periksa & putar")
        at = video_advances(pg)
        assert pg.locator("text=Diputar lewat relay server").count() == 0
        native = pg.evaluate("!!document.createElement('video').canPlayType('application/vnd.apple.mpegurl')")
        print(f"OK 20 HLS langsung ber-CORS maju ({at:.2f} dtk, {'native' if native else 'hls.js'}), tanpa pelanggaran CSP")
        check_clean(rec)
        b.close()
    stop(srv); files.shutdown()

    # ===== FASE F: gagal/retry, batal, Pustaka/navigasi, viewport sempit =====
    eng = start_engine("f")
    srv = start_server("f")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "F")
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        vid = pg.url.rstrip("/").split("/")[-1]
        # Mesin mati setelah halaman menyatakan siap: job harus gagal jelas, bukan menggantung.
        expect(pg.locator("button:has-text('Buat transkrip')")).to_be_enabled(timeout=10000)
        stop(eng)
        pg.click("button:has-text('Buat transkrip')")
        pg.goto(BASE + "/queue")
        pg.wait_for_selector(".chip[data-status='failed']", timeout=60000)
        # Rev4: tanpa maskot; strip status Antrean berlabel teks nyata.
        assert pg.locator(".nana-mascot").count() == 0, "maskot tidak boleh tampil di rev4"
        assert "Status pekerjaan" in pg.locator(".queue-status").inner_text()
        err = pg.locator(".job-error").first.inner_text()
        assert err and "Segmen uji" not in err, f"error job harus terlihat tanpa teks segmen: {err!r}"
        eng = start_engine("f")
        pg.locator("li:has(.chip[data-status='failed']) button:has-text('Ulangi')").first.click()
        pg.wait_for_selector(".chip[data-status='succeeded']", timeout=60000)
        assert "berhasil" in pg.locator(".queue-status").inner_text().lower() or "selesai" in pg.locator(".queue-status").inner_text().lower()
        pg.goto(BASE + "/"); pg.wait_for_selector(".rail-system")
        assert "Status sistem" in pg.locator(".rail-system").inner_text()
        assert pg.locator(".nana-mascot").count() == 0
        pg.goto(BASE + f"/watch/{vid}"); pg.wait_for_selector(".tp-list li", timeout=30000)
        assert cues_loaded(pg) == 5
        print("OK 21 job gagal terlihat di Antrean, retry setelah mesin hidup berhasil")
        stop(eng)

        # 22. pembatalan deterministik: mesin fake lambat, batalkan saat berjalan
        eng = start_engine("f", delay=2.0)
        kedua = tmp / "kedua.mp4"; shutil.copy(panjang, kedua)
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(kedua))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        vid2 = pg.url.rstrip("/").split("/")[-1]
        pg.click("button:has-text('Buat transkrip')")
        pg.goto(BASE + "/queue")
        pg.wait_for_selector(".chip[data-status='running']", timeout=30000)
        # Transkripsi berjalan: strip status menyebut hitungan berjalan nyata.
        pg.wait_for_function("document.querySelector('.queue-status')?.textContent.includes('1 berjalan')")
        pg.locator("li:has(.chip[data-status='running']) button:has-text('Batalkan')").first.click()
        pg.wait_for_selector(".chip[data-status='cancelled']", timeout=30000)
        pg.wait_for_function("document.querySelector('.queue-status')?.textContent.includes('0 berjalan')")
        assert pg.request.get(BASE + f"/api/media/{vid2}").json().get("transcript") is None
        print("OK 22 job berjalan dibatalkan dari Antrean, tanpa transkrip setengah")
        stop(eng)

        # 22b. hapus antrean (digabung v0.14.0): hapus riwayat terminal, lalu batalkan+hapus job berjalan lambat.
        pg.goto(BASE + "/queue")
        cancelled_row = pg.locator("li:has(.chip[data-status='cancelled'])").first
        cancelled_row.locator("button:text-is('Hapus riwayat')").click()
        pg.wait_for_selector("text=Video di Pustaka tidak ikut dihapus")
        cancelled_row.locator("button:text-is('Ya, hapus')").click()
        expect(pg.locator(".chip[data-status='cancelled']")).to_have_count(0)
        assert pg.request.get(BASE + f"/api/media/{vid2}").status == 200, "hapus riwayat tidak boleh menghapus video"
        eng = start_engine("f", delay=3.0)
        pg.goto(BASE + f"/watch/{vid2}")
        pg.click("button:has-text('Buat transkrip')")
        pg.goto(BASE + "/queue")
        pg.wait_for_selector(".chip[data-status='running']", timeout=30000)
        running_jobs = [j for j in pg.request.get(BASE + "/api/jobs").json()["items"] if j["status"] == "running"]
        assert len(running_jobs) == 1, running_jobs
        running_id = running_jobs[0]["id"]
        running_row = pg.locator("li:has(.chip[data-status='running'])").first
        running_row.locator("button:text-is('Batalkan & hapus')").click()
        pg.wait_for_selector("text=Batalkan pekerjaan ini dan hapus dari Antrean")
        running_row.locator("button:text-is('Ya, hapus')").click()
        expect(pg.locator(".chip[data-status='running']")).to_have_count(0, timeout=30000)
        assert pg.request.get(BASE + f"/api/jobs/{running_id}").status == 404, "baris job berjalan harus hilang"
        assert pg.request.get(BASE + f"/api/media/{vid2}").status == 200, "batalkan+hapus tidak boleh menghapus video"
        pg.reload(); pg.wait_for_selector(".rows-jobs")
        assert pg.request.get(BASE + f"/api/jobs/{running_id}").status == 404
        print("OK 22b hapus riwayat + batalkan&hapus Antrean, video Pustaka tetap, reload tidak menghidupkan")
        stop(eng)

        # 23. hapus media dua langkah, rute tak dikenal, semua halaman utama
        pg.goto(BASE + "/library"); pg.wait_for_selector(".rows-lib li")
        sebelum = pg.locator(".rows-lib li").count()
        row = pg.locator(".rows-lib li").first
        row.locator("button:has-text('Hapus')").click()
        assert pg.locator(".rows-lib li").count() == sebelum, "hapus butuh konfirmasi"
        pg.locator("button:has-text('Ya, hapus')").click()
        expect(pg.locator(".rows-lib li")).to_have_count(sebelum - 1)
        pg.goto(BASE + "/halaman-yang-tidak-ada")
        pg.wait_for_selector("text=Halaman tidak ditemukan")
        for path in ("/", "/stream", "/upload", "/library", "/subtitles", "/queue", "/providers", "/settings"):
            pg.goto(BASE + path); pg.wait_for_selector(".rail"); pg.wait_for_selector("main h1")
        print("OK 23 hapus media dua langkah, 404, semua halaman utama terbuka")

        # 23b. v0.14.0 rev4: dashboard padat (KPI/grafik/Aktivitas Langsung/
        # panel bawah), monitoring asli, thumbnail frame asli, sidebar
        # collapsed berlabel, reduced-motion mematikan animasi.
        pg.set_viewport_size({"width": 1440, "height": 1000})
        pg.goto(BASE + "/"); pg.wait_for_selector(".resource-panel")
        assert pg.locator(".orb-hero").count() == 0, "hero raksasa rev2 harus hilang di rev3"
        assert pg.locator(".kpi-card").count() == 4, "empat KPI sejajar"
        for teks in ("Total Video", "Pekerjaan Selesai", "Transkrip & Terjemahan", "Rata-rata Selesai",
                     "Aktivitas Pemrosesan", "Aktivitas Langsung", "Alur Teratas", "Mesin AI", "Monitoring", "Penyimpanan"):
            assert teks in pg.locator("main").inner_text(), f"panel dashboard padat {teks} harus tampil"
        assert pg.locator(".activity-chart polyline").count() == 4, "grafik transkripsi/terjemahan/impor/gagal"
        assert pg.locator(".stat-ring").count() == 3, "ring modul/CPU/disk"
        panel_text = pg.locator(".resource-panel").inner_text()
        assert "Monitoring" in panel_text and "CPU" in panel_text and "GPU" in panel_text
        for palsu in ("health %", "token", "akurasi", "Rendering", "Universal", "Upgrade"):
            assert palsu.lower() not in pg.locator("main").inner_text().lower(), f"data/fitur palsu {palsu} tidak boleh tampil"
        res = pg.request.get(BASE + "/api/system/resources")
        assert res.status == 200
        body = res.json()
        assert set(body) >= {"cpu", "memory", "gpu", "disk", "network", "modules"}
        assert "/home/" not in res.text(), "monitoring tidak boleh membocorkan path pribadi"
        stats_res = pg.request.get(BASE + "/api/dashboard/stats?days=30")
        assert stats_res.status == 200
        stats_body = stats_res.json()
        assert set(stats_body) >= {"totals", "by_kind", "daily"}
        assert stats_body["totals"]["succeeded"] >= 1, "statistik harus menghitung job fixture nyata"
        assert "/home/" not in stats_res.text(), "statistik tidak boleh membocorkan path pribadi"
        pg.goto(BASE + "/library"); pg.wait_for_selector(".rows-lib li img")
        pg.wait_for_function("() => { const img = document.querySelector('.rows-lib li img'); return img && img.complete && img.naturalWidth > 0; }")
        pg.click("button[aria-label='Perkecil menu']")
        assert pg.locator(".shell").get_attribute("data-collapsed") == "true"
        for label in ("Beranda", "Streaming online", "Unggah video", "Pustaka", "Subtitle", "Antrean", "Provider", "Pengaturan"):
            expect(pg.locator(f".rail a[aria-label='{label}']")).to_be_visible()
        pg.click("button[aria-label='Perluas menu']")
        assert pg.locator(".shell").get_attribute("data-collapsed") == "false"
        pg.goto(BASE + "/"); pg.wait_for_selector(".rail-system")
        pg.emulate_media(reduced_motion="reduce")
        anim = pg.evaluate("getComputedStyle(document.querySelector('.orb-svg')).animationName")
        assert anim == "none", f"reduced-motion harus mematikan animasi orb, dapat {anim}"
        assert pg.locator(".nana-mascot").count() == 0, "maskot tidak boleh tampil di rev4"
        assert "nana" not in pg.locator("body").inner_text().lower(), "teks maskot tidak boleh tampil di rev4"
        assert "Status sistem" in pg.locator(".rail-system").inner_text()
        pg.emulate_media(reduced_motion="no-preference")
        print("OK 23b dashboard padat rev4 tanpa maskot, monitoring/statistik asli, thumbnail frame asli, sidebar collapsed berlabel, status sistem, reduced-motion")

        # 24. viewport sempit: navigasi dan pemutar tetap bisa dipakai tanpa overflow mendatar
        pg.set_viewport_size({"width": 390, "height": 844})
        pg.goto(BASE + "/"); pg.wait_for_selector(".kpi-card")
        overflow_dash = pg.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
        assert overflow_dash <= 1, f"dashboard ponsel overflow mendatar {overflow_dash}px"
        pg.goto(BASE + "/library"); pg.wait_for_selector(".rows-lib li")
        pg.locator(".rows-lib li a").first.click(); video_plays(pg)
        overflow = pg.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
        assert overflow <= 1, f"overflow mendatar {overflow}px pada lebar 390"
        expect(pg.locator(".rail a[href='/library']")).to_be_visible()
        expect(pg.locator("video")).to_be_visible()
        print("OK 24 viewport 390px: navigasi dan pemutar terlihat, tanpa overflow mendatar")
        check_clean(rec)
        b.close()
    stop(srv)

    # ===== FASE I: potong video offline v0.15.0 =====
    eng = start_engine("i")
    srv = start_server("i", GENVORA_TRANSLATION_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "I")
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
        pg.goto(BASE + "/upload")
        pg.click("button:has-text('Potong bagian')")
        pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector(".trim-preview")
        pg.wait_for_function("() => document.querySelector('.trim-preview')?.readyState >= 1")
        assert "Potongan 0:14 dari video 0:14" in pg.locator(".trim-summary").inner_text()
        pg.fill("#upload-trim-start-text", "0:03"); pg.locator("#upload-trim-start-text").blur()
        pg.fill("#upload-trim-end-text", "0:09"); pg.locator("#upload-trim-end-text").blur()
        assert "Potongan 0:06 dari video 0:14" in pg.locator(".trim-summary").inner_text()
        assert pg.locator("input[name='upload-trim-mode'][value='trim_transcribe_translate']").is_checked()
        assert "Simpan potongan saja" in pg.locator("main").inner_text()
        pg.click("button:has-text('Putar potongan')")
        pg.wait_for_function("() => document.querySelector('.trim-preview').currentTime >= 3")
        pg.wait_for_function("() => document.querySelector('.trim-preview').paused && document.querySelector('.trim-preview').currentTime >= 8.8", timeout=15000)
        pg.click("button:has-text('Unggah dan proses potongan')")
        pg.wait_for_selector("text=Unggahan selesai, potongan masuk Antrean", timeout=30000)
        pg.click("text=Lihat Antrean"); pg.wait_for_selector("text=Potong video")
        assert "0:03–0:09" in pg.locator("main").inner_text()
        clip = None
        for _ in range(240):
            items = pg.request.get(BASE + "/api/media").json()["items"]
            jobs = pg.request.get(BASE + "/api/jobs?limit=500").json()["items"]
            clips = [m for m in items if m.get("clip")]
            if len(items) == 1 and clips and clips[0].get("transcript") and clips[0].get("translations"):
                if any(j["kind"] == "trim_video" and j["status"] == "succeeded" for j in jobs):
                    clip = clips[0]; break
            pg.wait_for_timeout(250)
        assert clip, "potongan + transkripsi + terjemahan tidak selesai / sumber tidak hilang"
        assert clip["clip"]["start_ms"] == 3000 and clip["clip"]["end_ms"] == 9000
        assert abs(clip["info"]["duration_secs"] - 6) < 0.8, clip["info"]
        jobs = pg.request.get(BASE + "/api/jobs?limit=500").json()["items"]
        assert [j for j in jobs if j["kind"] in ("transcribe", "translate") and j["media_id"] != clip["id"]] == [], jobs
        pg.goto(BASE + "/library"); pg.wait_for_selector("text=Potongan 0:03–0:09")
        pg.locator(".rows-lib li a").first.click(); video_plays(pg)
        assert "Potongan 0:03–0:09" in pg.locator("main").inner_text()
        pg.wait_for_selector(".tp-list li", timeout=30000)
        starts = pg.evaluate("Array.from(document.querySelector('video').textTracks[0].cues).map(c => c.startTime)") if cues_loaded(pg) else []
        assert starts and starts[0] == 0, starts
        print("OK 35 unggah potong 0:03-0:09: hanya potongan tersisa, ditranskripsi, diterjemahkan, badge tampil")

        # Panel Watch: potong saja dari potongan yang ada; sumber lama hilang sesudah sukses.
        pg.fill("#watch-trim-start-text", "0:01"); pg.locator("#watch-trim-start-text").blur()
        pg.fill("#watch-trim-end-text", "0:04"); pg.locator("#watch-trim-end-text").blur()
        pg.check("input[name='watch-trim-mode'][value='trim_only']")
        pg.click("button:has-text('Potong video ini')")
        pg.wait_for_selector("text=Pekerjaan Potong video masuk Antrean")
        for _ in range(240):
            items = pg.request.get(BASE + "/api/media").json()["items"]
            if len(items) == 1 and items[0]["id"] != clip["id"] and items[0].get("clip", {}).get("start_ms") == 1000:
                clip = items[0]; break
            pg.wait_for_timeout(250)
        assert clip["clip"]["end_ms"] == 4000, clip
        # Hapus riwayat job potong terminal tidak menghapus media.
        pg.goto(BASE + "/queue"); pg.select_option("#queue-kind", "trim_video")
        pg.wait_for_selector("button:has-text('Hapus riwayat')")
        pg.locator("button:has-text('Hapus riwayat')").first.click()
        pg.click("button:has-text('Ya, hapus')"); pg.wait_for_timeout(700)
        assert len(pg.request.get(BASE + "/api/media").json()["items"]) == 1
        print("OK 36 panel Watch potong saja + hapus riwayat job potong, media tetap")

        pg.set_viewport_size({"width": 390, "height": 844})
        pg.goto(BASE + "/upload"); pg.click("button:has-text('Potong bagian')")
        pg.set_input_files("input[type=file]", str(panjang)); pg.wait_for_selector(".trim-preview")
        overflow = pg.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
        assert overflow <= 1, f"Unggah potong ponsel overflow mendatar {overflow}px"
        expect(pg.locator("button:has-text('Unggah dan proses potongan')")).to_be_visible()
        print("OK 37 Unggah potong viewport 390px tanpa overflow")
        check_clean(rec)
        b.close()
    stop(srv); stop(eng)

    # ===== FASE B: autentikasi =====
    eng = start_engine("b")
    srv = start_server("b", GENVORA_PASSWORD="kata-sandi-kuat")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "B")
        pg.goto(BASE + "/"); pg.wait_for_selector("input[type=password]")
        assert pg.locator(".rail").count() == 0, "aplikasi tidak boleh tampil sebelum login"
        pg.fill("#pw", "salah-salah"); pg.click("button:has-text('Masuk')")
        pg.wait_for_selector(".alert"); assert "salah" in pg.locator(".alert").inner_text().lower()
        pg.fill("#pw", "kata-sandi-kuat"); pg.click("button:has-text('Masuk')")
        pg.wait_for_selector(".rail"); pg.wait_for_selector(".resource-panel")
        pg.reload(); pg.wait_for_selector(".rail")                       # sesi bertahan setelah reload
        status = pg.evaluate("fetch('/api/media').then(r=>r.status)"); assert status == 200
        # transkripsi + subtitle di bawah autentikasi (cookie harus ikut terkirim untuk /transcript.vtt dan SSE)
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        pg.click("button:has-text('Buat transkrip')"); pg.wait_for_selector(".tp-list li", timeout=30000)
        assert cues_loaded(pg) == 5
        print("OK 9  login, sesi bertahan, transkripsi terautentikasi")
        # 25. kata sandi diganti (restart backend): cookie lama harus ditolak, login baru bisa
        stop(srv)
        srv = start_server("b", GENVORA_PASSWORD="kata-sandi-baru")
        status = pg.evaluate("fetch('/api/media').then(r=>r.status)"); assert status == 401, status
        pg.goto(BASE + "/"); pg.wait_for_selector("input[type=password]")
        assert pg.locator(".rail").count() == 0, "sesi lama tidak boleh membuka aplikasi"
        pg.fill("#pw", "kata-sandi-baru"); pg.click("button:has-text('Masuk')")
        pg.wait_for_selector(".rail")
        pg.click("text=Keluar"); pg.wait_for_selector("input[type=password]")
        status = pg.evaluate("fetch('/api/media').then(r=>r.status)"); assert status == 401
        print("OK 25 sesi lama dicabut saat kata sandi berubah, login baru, logout")
        check_clean(rec, allow=("401|/api/", "ERR_INCOMPLETE_CHUNKED_ENCODING|/api/events"))  # kata sandi salah, sesi dicabut, SSE terputus saat backend dihentikan
        b.close()
    stop(srv); stop(eng)

    # ===== FASE G: unduh terbantu GenVora-Cloud v1.0.0 (modul sungguhan, fixture lokal) =====
    # Situs resmi tidak pernah disentuh: anchor-nya hanya diperiksa atributnya, tidak
    # diklik, dan route guard di bawah memutus + mencatat permintaan http/https browser
    # yang bukan ke 127.0.0.1:<port> saja (bukan skema lain, bukan jaringan proses
    # server/modul). Yang meniru unduhan browser adalah berkas lokal di folder fixture.
    unduhan = tmp / "g-downloads"; unduhan.mkdir()
    shutil.copy(mp4, unduhan / "lama.mp4")   # sudah ada sebelum sesi: wajib diabaikan dan tidak disentuh
    eng = start_engine("g")
    cloud = start_cloud("g", unduhan)
    srv = start_server("g", GENVORA_CLOUD_URL=f"http://127.0.0.1:{CLOUD_PORT}", GENVORA_TRANSLATION_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); ctx = b.new_context(); pg = ctx.new_page()
        rec = watch(pg, "G")
        eksternal = []
        def jaga(route):
            eksternal.append(route.request.url); route.abort()
        ctx.route(re.compile(r"^https?://(?!127\.0\.0\.1:)"), jaga)
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
        status = pg.request.get(BASE + "/api/cloud").json()
        assert status["available"] and status["capabilities"]["assisted_download"], status
        assert status["auth"]["state"] == "unconfigured", status   # assisted tidak bergantung Open Platform

        def mulai_sesi(auto=False, url="https://www.terabox.com/s/1KodeUjiE2E"):
            pg.goto(BASE + "/stream"); pg.wait_for_selector("#cloud-assisted-url", timeout=15000)
            pg.fill("#cloud-assisted-url", url)
            checks = pg.locator(".assisted-box .check input")
            if auto: checks.nth(0).check()       # transkrip + terjemahan otomatis
            checks.nth(1).check()                # pernyataan hak, sesudah tautan diisi
            pg.click("button:has-text('Mulai unduh terbantu')")
            a = pg.locator("a:has-text('Buka TeraBox resmi di tab baru')")
            a.wait_for(timeout=15000)
            assert a.get_attribute("href") == "https://www.terabox.com/s/1KodeUjiE2E", a.get_attribute("href")
            assert a.get_attribute("target") == "_blank" and "noopener" in a.get_attribute("rel") and "noreferrer" in a.get_attribute("rel")
            return a   # sengaja TIDAK diklik

        # 26. satu berkas: .crdownload -> .mp4 -> otomatis Pustaka, hilang dari unduhan, auto fake+mock
        pg.goto(BASE + "/stream"); pg.wait_for_selector("#cloud-assisted-url", timeout=15000)
        assert pg.locator("#cloud-assisted-language").input_value() == "id", "bahasa tujuan awal mengikuti global"
        assert "Open Platform belum terkonfigurasi" in pg.locator("section[aria-label^='Modul cloud']").inner_text()
        # Fixture domain berbagi buatan sendiri: href di mulai_sesi tetap wajib kanonis
        # www.terabox.com, anchor tidak diklik, dan guard di bawah mencatat nol eksternal.
        mulai_sesi(auto=True, url="https://terasharelink.com/s/1KodeUjiE2E")
        pg.wait_for_selector("text=Menunggu berkas video baru", timeout=15000)
        shutil.copy(panjang, unduhan / "terbantu.mp4.crdownload")
        pg.wait_for_selector("text=Unduhan browser terlihat", timeout=20000)
        assert "%" not in pg.locator(".assisted-box").inner_text(), "unduhan browser tidak boleh diberi persen karangan"
        (unduhan / "terbantu.mp4.crdownload").rename(unduhan / "terbantu.mp4")
        pg.wait_for_selector(".assisted-box a:has-text('Buka video')", timeout=60000)
        assert not (unduhan / "terbantu.mp4").exists(), "salinan di folder unduhan harus hilang sesudah impor (tanpa dobel)"
        assert (unduhan / "lama.mp4").is_file(), "berkas lama tidak boleh disentuh"
        items = pg.request.get(BASE + "/api/media").json()["items"]
        rec_media = next((m for m in items if m["display_name"] == "terbantu.mp4"), None)
        assert rec_media, [m["display_name"] for m in items]
        vid = rec_media["id"]
        batas = time.time() + 90
        while time.time() < batas:
            m = pg.request.get(BASE + f"/api/media/{vid}").json()
            if m.get("transcript") and m.get("translations"): break
            time.sleep(0.5)
        assert m.get("transcript") and m.get("translations"), f"transkripsi fake + terjemahan mock otomatis tidak selesai: {m.get('transcript')} {m.get('translations')}"
        pg.goto(BASE + "/library"); pg.wait_for_selector("text=terbantu.mp4")
        pg.goto(BASE + f"/watch/{vid}"); video_plays(pg); pg.wait_for_selector(".tp-list li", timeout=30000)
        print("OK 26 unduh terbantu satu berkas: Pustaka, tanpa salinan ganda, transkrip+terjemahan otomatis")

        # 27. beberapa berkas baru sekaligus: pengguna memilih, yang lain tetap di folder unduhan
        mulai_sesi()
        tahap = tmp / "g-stage"; tahap.mkdir(exist_ok=True)
        shutil.copy(mp4, tahap / "pilihan-satu.mp4"); shutil.copy(mp4, tahap / "pilihan-dua.mp4")
        (tahap / "pilihan-satu.mp4").rename(unduhan / "pilihan-satu.mp4"); (tahap / "pilihan-dua.mp4").rename(unduhan / "pilihan-dua.mp4")
        pg.wait_for_selector("text=Beberapa video baru", timeout=30000)
        pg.locator(".assisted-box label:has-text('pilihan-dua.mp4') input[type=radio]").check()
        pg.click("button:has-text('Impor berkas terpilih')")
        pg.wait_for_selector(".assisted-box a:has-text('Buka video')", timeout=60000)
        assert not (unduhan / "pilihan-dua.mp4").exists() and (unduhan / "pilihan-satu.mp4").is_file()
        names = [m["display_name"] for m in pg.request.get(BASE + "/api/media").json()["items"]]
        assert "pilihan-dua.mp4" in names and "pilihan-satu.mp4" not in names, names
        print("OK 27 beberapa berkas: hanya pilihan pengguna yang diimpor")

        # 28. pemantauan dibatalkan; sepanjang fase tidak ada permintaan http/https browser bukan-127.0.0.1
        mulai_sesi()
        pg.click("button:has-text('Batalkan pemantauan')")
        pg.wait_for_selector("text=Pemantauan dibatalkan", timeout=15000)
        assert (unduhan / "pilihan-satu.mp4").is_file() and (unduhan / "lama.mp4").is_file()
        assert eksternal == [], f"permintaan http/https browser bukan-127.0.0.1: {eksternal}"
        print("OK 28 pemantauan dibatalkan, nol permintaan http/https browser bukan-127.0.0.1")
        check_clean(rec)
        b.close()
    stop(srv); stop(cloud); stop(eng)

    # ===== FASE H: satu perintah + kontrol modul nyata v0.13.0 =====
    h_storage = tmp / "h"; h_downloads = tmp / "h-downloads"; h_downloads.mkdir()
    (h_storage / "audio").mkdir(parents=True)
    whisper_bin = tmp / "h-whisper-cli"; whisper_bin.write_text("#!/bin/sh\nexit 0\n"); whisper_bin.chmod(0o755)
    whisper_model = tmp / "ggml-fixture.bin"; whisper_model.write_bytes(b"fixture")
    llama_bin = tmp / "h-llama-server"
    llama_bin.write_text("""#!/usr/bin/env python3
import argparse, json, os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
p = argparse.ArgumentParser(); p.add_argument('-m', dest='model', required=True); p.add_argument('--host', default='127.0.0.1'); p.add_argument('--port', type=int, required=True); p.add_argument('--jinja', action='store_true'); p.add_argument('-c', type=int, default=4096); p.add_argument('-a', dest='alias', default='hy-mt3'); p.add_argument('-t', type=int, default=None)
a = p.parse_args(); alias = 'wrong-alias' if 'wrong' in os.path.basename(a.model) else a.alias
class H(BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        value = {'status': 'ok'} if self.path == '/health' else {'data': [{'id': alias}]} if self.path == '/v1/models' else {'error': 'not found'}
        body = json.dumps(value).encode(); self.send_response(200 if self.path in ('/health', '/v1/models') else 404); self.send_header('Content-Type', 'application/json'); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body)
print('fixture llama ready', flush=True)
ThreadingHTTPServer((a.host, a.port), H).serve_forever()
""")
    llama_bin.chmod(0o755)
    hymt3_model = tmp / "hy-mt3-fixture.gguf"; hymt3_model.write_bytes(b"fixture")
    cloud_installed = h_storage / "modules/genvora-cloud/versions/1.0.0"
    shutil.copytree(ROOT / "modules/genvora-cloud", cloud_installed)
    (h_storage / "modules/genvora-cloud/state.json").write_text(json.dumps({"current": "1.0.0", "previous": None, "rolled_back_from": None}))
    srv = start_server(
        "h",
        GENVORA_SUPERVISOR="1", GENVORA_REPO_ROOT=str(ROOT), GENVORA_PASSWORD="kata-sandi-e2e",
        GENVORA_TRANSLATION_PROVIDER="hymt3", GENVORA_TRANSLATION_URL=f"http://127.0.0.1:{HYMT3_PORT}",
        GENVORA_CLOUD_URL=f"http://127.0.0.1:{CLOUD_PORT}",
        GENVORA_WHISPERCPP_BIN=str(whisper_bin), GENVORA_WHISPERCPP_MODEL=str(whisper_model),
        GENVORA_LLAMA_SERVER_BIN=str(llama_bin), GENVORA_HYMT3_MODEL=str(hymt3_model),
        GENVORA_CLOUD_DOWNLOADS_DIR=str(h_downloads), GENVORA_CLOUD_ASSISTED_STABLE_SECS="1",
    )
    def pid_alive(pid):
        return pathlib.Path(f"/proc/{pid}").exists()
    def port_open(port):
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.3): return True
        except OSError:
            return False
    def health_ok(port, path="/health"):
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=1); return True
        except Exception:
            return False
    with sync_playwright() as p:
        b = launch(p); ctx = b.new_context(); pg = ctx.new_page()
        rec = watch(pg, "H")
        assert pg.request.get(BASE + "/api/modules").status == 401, "panel modul harus terautentikasi"
        pg.goto(BASE + "/providers"); pg.wait_for_selector("input[type=password]", timeout=15000)
        pg.fill("input[type=password]", "kata-sandi-e2e"); pg.click("button:has-text('Masuk')")
        pg.wait_for_selector("text=Modul & mesin", timeout=15000)
        def get_module(module_id):
            data = pg.request.get(BASE + "/api/modules").json()
            return next(m for m in data["modules"] if m["id"] == module_id)
        def wait_module(module_id, state, timeout=30):
            batas = time.time() + timeout
            while time.time() < batas:
                item = get_module(module_id)
                if item["state"] == state: return item
                time.sleep(0.25)
            raise AssertionError(f"modul {module_id} tidak menjadi {state}: {get_module(module_id)}")
        def row(module_id):
            return pg.locator(f"[data-module-id='{module_id}']")
        def wait_chip(module_id, label):
            pg.wait_for_function(
                "([id, label]) => document.querySelector(`[data-module-id='${id}'] .chip`)?.textContent === label",
                arg=[module_id, label], timeout=30000,
            )
        initial = {module_id: wait_module(module_id, "ready") for module_id in ("whisper", "hymt3", "cloud")}
        for module_id, port in (("whisper", ENGINE_PORT), ("hymt3", HYMT3_PORT), ("cloud", CLOUD_PORT)):
            assert pid_alive(initial[module_id]["pid"]) and port_open(port), module_id
            wait_chip(module_id, "Siap")
        assert health_ok(ENGINE_PORT) and health_ok(HYMT3_PORT, "/v1/models")
        print("OK 29 supervisor menyalakan Whisper, Hy-MT3, Cloud; panel Siap sesudah PID/port/health")

        old_whisper_pid = initial["whisper"]["pid"]
        row("whisper").locator("button:has-text('Matikan')").click()
        wait_chip("whisper", "Mati")
        stopped = get_module("whisper")
        assert stopped["state"] == "stopped" and not pid_alive(old_whisper_pid)
        assert not port_open(ENGINE_PORT) and not health_ok(ENGINE_PORT)
        row("whisper").locator("button:has-text('Nyalakan')").click()
        wait_chip("whisper", "Siap")
        started = get_module("whisper")
        assert started["pid"] != old_whisper_pid and pid_alive(started["pid"])
        assert port_open(ENGINE_PORT) and health_ok(ENGINE_PORT)
        print("OK 30 Matikan/Nyalakan Whisper dari panel membuktikan PID hilang/baru, port, dan health")

        old_hymt3_pid = get_module("hymt3")["pid"]
        row("hymt3").locator("button:has-text('Restart')").click()
        batas = time.time() + 30
        while time.time() < batas:
            item = get_module("hymt3")
            if item["state"] == "ready" and item["pid"] != old_hymt3_pid: break
            time.sleep(0.25)
        assert item["state"] == "ready" and item["pid"] != old_hymt3_pid and not pid_alive(old_hymt3_pid)
        assert port_open(HYMT3_PORT) and health_ok(HYMT3_PORT, "/v1/models")
        wait_chip("hymt3", "Siap")
        print("OK 31 Restart Hy-MT3 membuktikan PID lama berhenti dan PID baru sehat")

        # Sesi assisted aktif: konfirmasi spesifik, Batal tidak mematikan.
        session = pg.request.post(BASE + "/api/cloud/assisted/sessions", data={"url": "https://www.terabox.com/s/1KodeUjiE2E", "confirm_rights": True})
        assert session.status == 200, session.text()
        pg.reload(); pg.wait_for_selector("text=Modul & mesin", timeout=15000); wait_chip("cloud", "Siap")
        cloud_pid = get_module("cloud")["pid"]
        row("cloud").locator("button:has-text('Matikan')").click()
        pg.wait_for_selector("button:has-text('Matikan tetap')", timeout=15000)
        assert "sesi unduhan terbantu" in pg.locator("main").inner_text().lower()
        pg.click("button:has-text('Batal')")
        assert get_module("cloud")["state"] == "ready" and pid_alive(cloud_pid) and port_open(CLOUD_PORT)
        row("cloud").locator("button:has-text('Matikan')").click()
        pg.wait_for_selector("button:has-text('Matikan tetap')", timeout=15000)
        pg.click("button:has-text('Matikan tetap')")
        wait_chip("cloud", "Mati")
        assert not pid_alive(cloud_pid) and not port_open(CLOUD_PORT)
        row("cloud").locator("button:has-text('Nyalakan')").click()
        wait_chip("cloud", "Siap")
        assert get_module("cloud")["pid"] != cloud_pid and port_open(CLOUD_PORT)
        print("OK 32 sesi assisted aktif meminta konfirmasi; Cloud mati/nyala terbukti dari PID dan port")

        # Port bentrok: proses asing identitas salah tidak dibunuh panel.
        row("hymt3").locator("button:has-text('Matikan')").click(); wait_chip("hymt3", "Mati")
        wrong_model = tmp / "wrong-fixture.gguf"; wrong_model.write_bytes(b"fixture")
        foreign = subprocess.Popen([str(llama_bin), "-m", str(wrong_model), "--host", "127.0.0.1", "--port", str(HYMT3_PORT), "--jinja", "-c", "4096", "-a", "hy-mt3"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            batas = time.time() + 15
            while time.time() < batas and not health_ok(HYMT3_PORT): time.sleep(0.2)
            assert health_ok(HYMT3_PORT)
            conflict = wait_module("hymt3", "conflict")
            assert conflict["pid"] is None
            pg.reload(); pg.wait_for_selector("text=Modul & mesin", timeout=15000); wait_chip("hymt3", "Port bentrok")
            assert row("hymt3").locator("button:has-text('Nyalakan')").count() == 0
            assert foreign.poll() is None and pid_alive(foreign.pid) and health_ok(HYMT3_PORT)
        finally:
            foreign.terminate()
            try: foreign.wait(timeout=5)
            except subprocess.TimeoutExpired: foreign.kill(); foreign.wait(timeout=5)
        assert wait_module("hymt3", "stopped")["state"] == "stopped"
        print("OK 33 port bentrok tampil apa adanya dan proses asing tidak dibunuh")
        check_clean(rec, allow=("401|/api/modules", "409|/api/modules/cloud/stop"))
        b.close()
    stop(srv)
    assert not port_open(ENGINE_PORT) and not port_open(HYMT3_PORT) and not port_open(CLOUD_PORT), "shutdown Core harus menghentikan modul milik supervisor"
    print("OK 34 shutdown Core menghentikan semua modul milik supervisor")

    print("E2E OK")
except BaseException:
    save_artifacts()
    for pr in list(procs):
        terminate(pr)
    dump_logs()
    raise
finally:
    for pr in list(procs):
        terminate(pr)
    for h in log_handles:
        h.close()
    shutil.rmtree(tmp, ignore_errors=True)
