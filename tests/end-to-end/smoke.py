#!/usr/bin/env python3
"""Test E2E browser penuh (Playwright + Chromium) untuk v0.8 (mencakup v0.1-v0.7).

Fase A (tanpa kata sandi): saklar terjemahan/dubbing, upload tus (termasuk koneksi diputus di tengah),
konversi MKV -> MP4, pemutaran URL langsung, halaman Antrean, impor dari tautan (yt-dlp palsu), transkripsi (subtitle di video, klik untuk lompat, unduh SRT).
Fase B (dengan kata sandi): login, sesi bertahan, transkripsi + subtitle di bawah autentikasi, logout.
Fase C (v0.4, provider terjemahan TIRUAN `mock`): terjemahkan dari UI, subtitle bilingual di video, override per video, bertahan setelah restart.
Fase D (v0.5, provider TTS TIRUAN `mock` = nada, bukan suara): buat dubbing dari UI, putar trek dubbing yang disinkronkan, kembali ke audio asli, bertahan setelah reload, hapus; lalu v0.6: halaman Provider (rantai mock ditandai tiruan, riwayat percobaan, saringan jenis) dan saringan riwayat Antrean.
Fase E (v0.8): HLS tanpa CORS lewat relay, MP4 lintas-origin langsung lalu relay, HLS langsung ber-CORS
tanpa relay; video harus benar-benar maju dan tidak boleh ada pelanggaran CSP.
Fase F (v0.8): job gagal lalu retry, pembatalan job berjalan, hapus media, 404, semua halaman utama,
viewport sempit. Fase B ditambah pencabutan sesi setelah kata sandi berubah.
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
Opsional: GENVORA_E2E_PORT / GENVORA_E2E_FILE_PORT / GENVORA_E2E_ENGINE_PORT / GENVORA_E2E_CLOUD_PORT (port lain),
GENVORA_E2E_CHROMIUM (path biner Chromium yang sudah ada, sebagai pengganti unduhan Playwright).
Log backend/mesin/server file disimpan sementara dan ekornya dicetak bila test gagal.
Jalankan: python3 tests/end-to-end/smoke.py
"""
import functools, http.server, json, os, pathlib, re, shutil, subprocess, sys, tempfile, threading, time, urllib.request
from playwright.sync_api import sync_playwright, expect

ROOT = pathlib.Path(__file__).resolve().parents[2]
PORT = int(os.environ.get("GENVORA_E2E_PORT", "18080"))
FILE_PORT = int(os.environ.get("GENVORA_E2E_FILE_PORT", "18081"))
ENGINE_PORT = int(os.environ.get("GENVORA_E2E_ENGINE_PORT", "18090"))
CLOUD_PORT = int(os.environ.get("GENVORA_E2E_CLOUD_PORT", "18091"))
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
    rec = {"fase": fase, "pageerror": [], "console": [], "requestfailed": [], "http": []}
    diagnostics.append(rec); open_pages.append(pg)
    pg.on("pageerror", lambda e: rec["pageerror"].append(str(e)))
    def on_console(m):
        if m.type == "error":
            rec["console"].append(f"{m.text} @ {(m.location or {}).get('url', '')}")
    pg.on("console", on_console)
    pg.on("requestfailed", lambda r: rec["requestfailed"].append(f"{r.method} {r.url} {r.failure}"))
    pg.on("response", lambda r: r.status >= 400 and rec["http"].append(f"{r.status} {r.request.method} {r.url}"))
    return rec

# Respons galat yang memang bagian dari alur normal: manifest dubbing yang belum
# ada dijawab 404 dan UI menafsirkannya sebagai "belum ada" (lihat Watch.tsx).
ALLOW_COMMON = ("404|/dubbing?lang=",)  # "a|b" = semua potongan harus ada

def check_clean(rec, allow=()):
    """Tidak ada pageerror, pelanggaran CSP, atau error console/jaringan tak terduga.

    `allow` adalah potongan URL yang sempit untuk galat yang sengaja dipicu fase
    itu (mis. kata sandi salah, unggahan yang diputus); CSP tidak pernah diizinkan.
    """
    allowed = ALLOW_COMMON + tuple(allow)
    bad = []
    bad += [f"pageerror: {x}" for x in rec["pageerror"]]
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

        # 1. saklar terjemahan/dubbing
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "dubbing_enabled": True, "subtitle_mode": "both", "target_language": "id"})
        pg.goto(BASE + "/settings"); pg.wait_for_selector(".lanes")
        sw = lambda n: pg.locator(f'.lanes [role=switch][aria-label^="{n}"]')
        assert sw("Terjemahan").get_attribute("aria-checked") == "true"
        sw("Terjemahan").click()
        expect(sw("Dubbing")).to_have_attribute("aria-checked", "false")
        expect(sw("Dubbing")).to_be_disabled()
        sw("Terjemahan").click()
        expect(sw("Terjemahan")).to_have_attribute("aria-checked", "true")
        assert pg.locator(".lanes-foot strong").inner_text() == "Dubbing AI"
        print("OK 1  saklar terjemahan/dubbing")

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
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "dubbing_enabled": False, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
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

    # ===== FASE D: dubbing v0.5 (TTS mock = nada tiruan, bukan suara) =====
    eng = start_engine("d")
    srv = start_server("d", GENVORA_TRANSLATION_PROVIDER="mock", GENVORA_TTS_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        rec = watch(pg, "D")
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "dubbing_enabled": False, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
        pg.goto(BASE + "/upload"); pg.set_input_files("input[type=file]", str(panjang))
        pg.wait_for_selector("text=Tonton sekarang"); pg.click("text=Tonton sekarang"); video_plays(pg)
        vid = pg.url.rstrip("/").split("/")[-1]
        assert pg.locator(".rail a[href='/providers']").count() == 1, "Provider adalah halaman nyata di navigasi utama"
        pg.wait_for_selector(".dub-panel")
        buat = pg.locator(".dub-panel button:has-text('Buat dubbing')")
        assert buat.is_disabled(), "tanpa transkrip/terjemahan dan saklar mati, dubbing harus nonaktif"
        pg.click("button:has-text('Buat transkrip')"); pg.wait_for_selector(".tp-list li", timeout=30000)
        pg.click(".tr-panel button:has-text('Terjemahkan')"); pg.wait_for_selector(".tr-result", timeout=30000)

        # 14. buat dubbing dari UI: saklar per video, suara mock, selesai dengan trek terkonfirmasi
        assert "nada tiruan, bukan suara" in pg.locator(".dub-panel").inner_text(), "TTS mock wajib ditandai nada tiruan"
        assert buat.is_disabled(), "dubbing global mati dan belum dinyalakan per video"
        pg.select_option("#dub-enabled", "on")
        expect(buat).to_be_enabled(timeout=10000)
        assert pg.request.get(BASE + "/api/settings").json()["options"]["dubbing_enabled"] is False, "override video tidak boleh mengubah global"
        pg.select_option("#dub-voice", "mock-tone")
        assert pg.locator(".dub-panel [data-audio='dubbed']").is_disabled(), "tanpa trek terkonfirmasi, Dubbing tidak boleh ditawarkan"
        buat.click()
        pg.wait_for_selector(".dub-result", timeout=60000)
        assert "5 dari 5 segmen didubbing ke Indonesia" in pg.locator(".dub-result").inner_text()
        manifest = pg.request.get(BASE + f"/api/media/{vid}/dubbing?lang=id").json()
        assert manifest["provider_kind"] == "mock" and manifest["voice"] == "mock-tone" and manifest["track_file"], manifest
        assert [x["status"] for x in manifest["segments"]] == ["ok"] * 5, manifest["segments"]
        assert pg.request.get(BASE + f"/api/media/{vid}/dubbing/audio?lang=id").status == 200
        print("OK 14 buat dubbing mock dari UI, trek terkonfirmasi")

        # 15. audio Dubbing disinkronkan (video dibisukan, subtitle tetap), lalu kembali ke Asli
        assert cues_loaded(pg) == 5
        pg.click(".dub-panel [data-audio='dubbed']")
        pg.wait_for_selector("audio", state="attached")  # elemen audio dubbing memang tidak ditampilkan
        pg.wait_for_function("() => document.querySelector('audio').readyState >= 1 && document.querySelector('video').muted", timeout=15000)
        assert "/dubbing/audio?lang=id" in pg.evaluate("document.querySelector('audio').src")
        assert pg.locator("track").count() == 1 and cues_loaded(pg) == 5, "subtitle mengikuti pengaturan pengguna, bukan pilihan audio"
        pg.evaluate("document.querySelector('video').currentTime = 6")
        pg.wait_for_function("() => Math.abs(document.querySelector('audio').currentTime - 6) < 0.6", timeout=10000)
        pg.evaluate("document.querySelector('video').play()")
        pg.wait_for_function("() => !document.querySelector('video').paused && !document.querySelector('audio').paused", timeout=10000)
        pg.wait_for_function("() => document.querySelector('video').currentTime > 6.5", timeout=10000)
        drift = pg.evaluate("Math.abs(document.querySelector('video').currentTime - document.querySelector('audio').currentTime)")
        assert drift < 0.75, f"trek dubbing melenceng {drift} dtk dari video"
        pg.evaluate("document.querySelector('video').pause()")
        pg.wait_for_function("() => document.querySelector('audio').paused", timeout=10000)
        pg.click(".dub-panel button:has-text('Kembali ke audio asli')")
        pg.wait_for_function("() => !document.querySelector('audio') && !document.querySelector('video').muted", timeout=10000)
        print(f"OK 15 trek dubbing disinkronkan (drift {drift:.2f} dtk), kembali ke audio asli")

        # 16. bertahan setelah reload, tampil di Antrean, lalu dihapus dua langkah
        pg.reload(); pg.wait_for_selector(".dub-result", timeout=15000)
        assert pg.locator("#dub-enabled").input_value() == "on"
        expect(pg.locator(".dub-panel [data-audio='dubbed']")).to_be_enabled(timeout=10000)
        pg.goto(BASE + "/queue"); pg.wait_for_selector(".rows-jobs")
        assert "Dubbing" in pg.locator(".rows-jobs").inner_text(), "job dub harus berlabel Dubbing di Antrean"
        pg.goto(BASE + f"/watch/{vid}"); pg.wait_for_selector(".dub-result", timeout=15000)
        pg.click(".dub-panel button:has-text('Hapus dubbing')")
        assert pg.locator(".dub-result").count() == 1, "hapus butuh konfirmasi"
        pg.click(".dub-panel button:has-text('Ya, hapus dubbing')")
        pg.wait_for_function("() => !document.querySelector('.dub-result')", timeout=10000)
        assert pg.locator(".dub-panel [data-audio='dubbed']").is_disabled()
        assert pg.request.get(BASE + f"/api/media/{vid}/dubbing?lang=id").status == 404
        print("OK 16 dubbing bertahan setelah reload, ada di Antrean, terhapus")

        # 17. v0.6: halaman Provider nyata (mock tetap ditandai tiruan) + riwayat, lalu saringan Antrean
        pg.click(".rail a[href='/providers']"); pg.wait_for_selector("text=Rantai terjemahan", timeout=15000)
        pg.wait_for_selector("section[aria-label='Riwayat percobaan provider'] .rows li", timeout=15000)
        body = pg.locator("main").inner_text()
        assert "nada tiruan, bukan suara" in body and "bukan terjemahan sungguhan" in body, "mock harus ditandai tiruan"
        assert "Sehat" in body and "Biaya dan kuota tidak tersedia" in body, "health tampil, biaya tidak dikarang"
        assert pg.locator("main input").count() == 0, "tidak ada form kunci API"
        pg.select_option("#history-capability", "tts")
        pg.wait_for_function("() => { const r = document.querySelector(\"section[aria-label='Riwayat percobaan provider'] .rows\"); return r && r.innerText.includes('TTS') && !r.innerText.includes('Terjemahan ·'); }", timeout=10000)
        pg.goto(BASE + "/queue"); pg.wait_for_selector("#queue-kind")
        pg.select_option("#queue-kind", "dub"); pg.select_option("#queue-status", "succeeded")
        pg.wait_for_selector(".rows-jobs", timeout=10000)
        assert "Dubbing" in pg.locator(".rows-jobs").inner_text(), "saringan riwayat harus menemukan job dub"
        assert "Halaman riwayat dari server" in pg.locator("main").inner_text(), "halaman query tidak boleh mengaku langsung"
        print("OK 17 halaman Provider, riwayat percobaan, saringan Antrean")
        check_clean(rec)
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
        err = pg.locator(".job-error").first.inner_text()
        assert err and "Segmen uji" not in err, f"error job harus terlihat tanpa teks segmen: {err!r}"
        eng = start_engine("f")
        pg.locator("li:has(.chip[data-status='failed']) button:has-text('Ulangi')").first.click()
        pg.wait_for_selector(".chip[data-status='succeeded']", timeout=60000)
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
        pg.locator("li:has(.chip[data-status='running']) button:has-text('Batalkan')").first.click()
        pg.wait_for_selector(".chip[data-status='cancelled']", timeout=30000)
        assert pg.request.get(BASE + f"/api/media/{vid2}").json().get("transcript") is None
        print("OK 22 job berjalan dibatalkan dari Antrean, tanpa transkrip setengah")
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

        # 24. viewport sempit: navigasi dan pemutar tetap bisa dipakai tanpa overflow mendatar
        pg.set_viewport_size({"width": 390, "height": 844})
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
        pg.wait_for_selector(".rail"); pg.wait_for_selector(".lanes")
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
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "dubbing_enabled": False, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})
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
