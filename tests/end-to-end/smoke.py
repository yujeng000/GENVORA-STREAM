#!/usr/bin/env python3
"""Test E2E browser (Playwright + Chromium) untuk v0.7 (mencakup v0.1-v0.6; v0.7 stabilisasi, tanpa fitur baru).

Fase A (tanpa kata sandi): saklar terjemahan/dubbing, upload tus (termasuk koneksi diputus di tengah),
konversi MKV -> MP4, pemutaran URL langsung, halaman Antrean, impor dari tautan (yt-dlp palsu), transkripsi (subtitle di video, klik untuk lompat, unduh SRT).
Fase B (dengan kata sandi): login, sesi bertahan, transkripsi + subtitle di bawah autentikasi, logout.
Fase C (v0.4, provider terjemahan TIRUAN `mock`): terjemahkan dari UI, subtitle bilingual di video, override per video, bertahan setelah restart.
Fase D (v0.5, provider TTS TIRUAN `mock` = nada, bukan suara): buat dubbing dari UI, putar trek dubbing yang disinkronkan, kembali ke audio asli, bertahan setelah reload, hapus; lalu v0.6: halaman Provider (rantai mock ditandai tiruan, riwayat percobaan, saringan jenis) dan saringan riwayat Antrean.
Mesin transkripsi yang dipakai adalah worker Python sungguhan dalam mode --fake (tanpa model).

Prasyarat: pip install playwright && playwright install chromium; ffmpeg; dependensi web terpasang
(`npm install` di apps/web) dan toolchain Rust. Backend dibangun oleh skrip ini, dan apps/web/dist
dibangun ulang otomatis bila tidak ada atau lebih lama dari sumber web.
Variabel GENVORA_* warisan dari terminal sengaja dibuang agar konfigurasi pribadi tidak mengubah test.
Opsional: GENVORA_E2E_PORT / GENVORA_E2E_FILE_PORT / GENVORA_E2E_ENGINE_PORT (port lain),
GENVORA_E2E_CHROMIUM (path biner Chromium yang sudah ada, sebagai pengganti unduhan Playwright).
Log backend/mesin/server file disimpan sementara dan ekornya dicetak bila test gagal.
Jalankan: python3 tests/end-to-end/smoke.py
"""
import os, pathlib, shutil, subprocess, sys, tempfile, time, urllib.request
from playwright.sync_api import sync_playwright, expect

ROOT = pathlib.Path(__file__).resolve().parents[2]
PORT = int(os.environ.get("GENVORA_E2E_PORT", "18080"))
FILE_PORT = int(os.environ.get("GENVORA_E2E_FILE_PORT", "18081"))
ENGINE_PORT = int(os.environ.get("GENVORA_E2E_ENGINE_PORT", "18090"))
CHROMIUM = os.environ.get("GENVORA_E2E_CHROMIUM") or None
# Konfigurasi GENVORA_* pribadi (provider, kata sandi, storage, ...) tidak boleh bocor ke test;
# variabel E2E di atas sudah dibaca lebih dulu. Tiap fase memasang GENVORA_* miliknya sendiri.
BASE_ENV = {k: v for k, v in os.environ.items() if not k.startswith("GENVORA_")}
BASE = f"http://127.0.0.1:{PORT}"
tmp = pathlib.Path(tempfile.mkdtemp(prefix="genvora-e2e-"))
procs, log_paths, log_handles = [], [], []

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

def start_engine(name):
    p = spawn([sys.executable, str(ROOT / "engines/whisper/server.py"), "--fake", "--port", str(ENGINE_PORT),
               "--audio-root", str(tmp / name / "audio")], f"engine-{name}")
    return wait_ready(p, f"http://127.0.0.1:{ENGINE_PORT}/health", 40, "mesin")

def start_server(name, **extra):
    env = {**BASE_ENV, "GENVORA_BIND": f"127.0.0.1:{PORT}", "GENVORA_STORAGE_DIR": str(tmp / name),
           "GENVORA_WEB_DIR": str(ROOT / "apps/web/dist"), "GENVORA_ENGINE_URL": f"http://127.0.0.1:{ENGINE_PORT}", **extra}
    p = spawn([str(ROOT / "target/debug/genvora-core")], f"backend-{name}", env=env)
    return wait_ready(p, BASE + "/api/health", 80, "backend")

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
    return p.chromium.launch(**({"executable_path": CHROMIUM} if CHROMIUM else {}))

def cues_loaded(pg, timeout=15000):
    """Subtitle benar-benar dimuat browser dari /transcript.vtt (bukan sekadar elemen <track>)."""
    pg.wait_for_function("""() => { const t = document.querySelector('video')?.textTracks[0];
        if (!t) return false; if (t.mode === 'disabled') t.mode = 'hidden'; return !!t.cues && t.cues.length > 0; }""", timeout=timeout)
    return pg.evaluate("document.querySelector('video').textTracks[0].cues.length")

def video_plays(pg, timeout=15000):
    pg.wait_for_selector("video", timeout=timeout)
    pg.wait_for_function("document.querySelector('video').readyState>=1", timeout=timeout)
    assert not pg.evaluate("!!document.querySelector('video').error"), "elemen video melaporkan error"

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
    files = spawn([sys.executable, "-m", "http.server", str(FILE_PORT), "--bind", "127.0.0.1", "--directory", str(tmp)], "files")
    time.sleep(0.6)

    with sync_playwright() as p:
        b = launch(p); ctx = b.new_context(); pg = ctx.new_page()
        errors = []; pg.on("pageerror", lambda e: errors.append(str(e)))

        # 1. saklar terjemahan/dubbing
        pg.request.put(BASE + "/api/settings", data={"translation_enabled": True, "dubbing_enabled": True, "subtitle_mode": "both", "target_language": "id"})
        pg.goto(BASE + "/settings"); pg.wait_for_selector(".lanes")
        sw = lambda n: pg.locator(f'.lanes [role=switch][aria-label^="{n}"]')
        assert sw("Terjemahan").get_attribute("aria-checked") == "true"
        sw("Terjemahan").click(); pg.wait_for_timeout(400)
        assert sw("Dubbing").get_attribute("aria-checked") == "false" and sw("Dubbing").is_disabled()
        sw("Terjemahan").click(); pg.wait_for_timeout(400)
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
        pg.wait_for_function("Math.abs(document.querySelector('video').currentTime - 6) < 0.6")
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

        assert not errors, errors
        b.close()
    stop(files); stop(srv); stop(eng)


    # ===== FASE C: terjemahan v0.4 (provider mock; bukan terjemahan nyata) =====
    eng = start_engine("c")
    srv = start_server("c", GENVORA_TRANSLATION_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        errors = []; pg.on("pageerror", lambda e: errors.append(str(e)))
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
        pg.wait_for_function("document.querySelector('video').textTracks[0]?.label.includes('+')", timeout=15000)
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
        pg.goto(BASE + f"/watch/{vid}"); pg.wait_for_selector("#tr-target")
        assert pg.locator("#tr-target").input_value() == "en", "override harus bertahan setelah restart"
        pg.select_option("#tr-target", "__follow__"); pg.wait_for_timeout(500)
        pg.wait_for_selector(".tr-result"); assert "Indonesia" in pg.locator(".tr-result").inner_text(), "hasil terjemahan dimuat kembali setelah restart"
        cues_loaded(pg)
        print("OK 13 override dan hasil terjemahan bertahan setelah reload dan restart")
        assert not errors, errors
        b.close()
    stop(srv); stop(eng)

    # ===== FASE D: dubbing v0.5 (TTS mock = nada tiruan, bukan suara) =====
    eng = start_engine("d")
    srv = start_server("d", GENVORA_TRANSLATION_PROVIDER="mock", GENVORA_TTS_PROVIDER="mock")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
        errors = []; pg.on("pageerror", lambda e: errors.append(str(e)))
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
        pg.wait_for_selector("audio")
        pg.wait_for_function("document.querySelector('audio').readyState >= 1 && document.querySelector('video').muted", timeout=15000)
        assert "/dubbing/audio?lang=id" in pg.evaluate("document.querySelector('audio').src")
        assert pg.locator("track").count() == 1 and cues_loaded(pg) == 5, "subtitle mengikuti pengaturan pengguna, bukan pilihan audio"
        pg.evaluate("document.querySelector('video').currentTime = 6")
        pg.wait_for_function("Math.abs(document.querySelector('audio').currentTime - 6) < 0.6", timeout=10000)
        pg.evaluate("document.querySelector('video').play()")
        pg.wait_for_function("!document.querySelector('video').paused && !document.querySelector('audio').paused", timeout=10000)
        pg.wait_for_function("document.querySelector('video').currentTime > 6.5", timeout=10000)
        drift = pg.evaluate("Math.abs(document.querySelector('video').currentTime - document.querySelector('audio').currentTime)")
        assert drift < 0.75, f"trek dubbing melenceng {drift} dtk dari video"
        pg.evaluate("document.querySelector('video').pause()")
        pg.wait_for_function("document.querySelector('audio').paused", timeout=10000)
        pg.click(".dub-panel button:has-text('Kembali ke audio asli')")
        pg.wait_for_function("!document.querySelector('audio') && !document.querySelector('video').muted", timeout=10000)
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
        pg.wait_for_function("!document.querySelector('.dub-result')", timeout=10000)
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
        assert not errors, errors
        b.close()
    stop(srv); stop(eng)

    # ===== FASE B: autentikasi =====
    eng = start_engine("b")
    srv = start_server("b", GENVORA_PASSWORD="kata-sandi-kuat")
    with sync_playwright() as p:
        b = launch(p); pg = b.new_page()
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
        pg.goto(BASE + "/"); pg.wait_for_selector(".rail")
        pg.click("text=Keluar"); pg.wait_for_selector("input[type=password]")
        status = pg.evaluate("fetch('/api/media').then(r=>r.status)"); assert status == 401
        print("OK 9  login, sesi bertahan, transkripsi terautentikasi, logout")
        b.close()
    stop(srv); stop(eng)
    print("E2E OK")
except BaseException:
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
