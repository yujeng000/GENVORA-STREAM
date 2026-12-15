//! Integration test modul cloud generik terhadap STUB modul lokal.
//!
//! Stub ini bukan TeraBox dan bukan modul produksi: ia hanya berbicara
//! protokol v1 dengan bahan fixture, untuk membuktikan Core mengurung path,
//! memvalidasi isi lewat FFprobe, dan tidak menyimpan URL. Login/metadata/
//! unduhan layanan nyata tidak terverifikasi di sini.
mod common;
use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
enum Mode {
    File { bytes: Vec<u8>, relative: String, name: String },
    Slow,
    Crash,
}

/// Keadaan stub unduhan terbantu: sesi/kandidat fixture dan berkas sumber
/// sungguhan di folder uji, agar complete/abort bisa dibuktikan dari
/// filesystem. Bukan modul produksi dan tidak menyentuh layanan mana pun.
struct Assisted {
    legacy: bool,
    candidates: usize,
    bytes: Vec<u8>,
    name: String,
    source: Option<PathBuf>,
    create_body: Value,
    claim_body: Value,
    abort_body: Value,
    completed: bool,
    aborted: bool,
    claim_calls: usize,
    complete_calls: usize,
    abort_calls: usize,
    /// Kode error complete berikutnya, mis. `cleanup_failed` atau
    /// `not_found_or_expired`; kosong berarti complete sukses.
    complete_error: Option<String>,
    /// Pesan sesi pada complete sukses (mis. sumber berubah, jadi stub
    /// sengaja tidak menghapus berkas sumbernya).
    complete_message: Option<String>,
    health_down: bool,
    /// Claim menggantung sebelum header apa pun dikirim, sampai abort tiba:
    /// Core masih berada di dalam pengiriman permintaannya saat dibatalkan.
    claim_hang: bool,
}

impl Default for Assisted {
    fn default() -> Self {
        Self { legacy: false, candidates: 1, bytes: Vec::new(), name: "unduhan-stub.mp4".into(),
               source: None, create_body: Value::Null, claim_body: Value::Null, abort_body: Value::Null,
               completed: false, aborted: false, claim_calls: 0, complete_calls: 0, abort_calls: 0,
               complete_error: None, complete_message: None, health_down: false, claim_hang: false }
    }
}

fn assisted_session(a: &Assisted, state: &str, count: usize, open: bool) -> Value {
    json!({
        "session_id": "session-stub-1234", "state": state,
        "open_url": if open { json!("https://provider.example/s/kanonis") } else { Value::Null },
        "downloads_dir": "/folder/unduhan-uji", "expires_at": 1800000000, "in_progress": 0,
        "candidates": (1..=count).map(|i| json!({
            "candidate_id": format!("candidate-stub-{i:04}"), "name": if i == 1 { a.name.clone() } else { format!("lain-{i}.mkv") },
            "size_bytes": a.bytes.len(), "duration_secs": 2.0, "width": 64, "height": 48 })).collect::<Vec<_>>(),
        "message": if state == "completed" { json!(a.complete_message) } else { Value::Null } })
}

struct Stub {
    port: u16,
    mode: Arc<Mutex<Mode>>,
    cancelled: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    assisted: Arc<Mutex<Assisted>>,
}

fn respond(stream: &mut TcpStream, content_type: &str, body: &str) {
    let _ = write!(stream, "HTTP/1.0 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn respond_error(stream: &mut TcpStream, code: &str, message: &str) {
    let status = if code == "not_found_or_expired" { "404 Not Found" } else { "502 Bad Gateway" };
    let body = json!({ "error": { "code": code, "message": message, "retryable": false } }).to_string();
    let _ = write!(stream, "HTTP/1.0 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn start_stub(data_root: &Path, mode: Mode) -> Stub {
    std::fs::create_dir_all(data_root.join("tmp")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mode = Arc::new(Mutex::new(mode));
    let cancelled = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let assisted = Arc::new(Mutex::new(Assisted::default()));
    let (m, c, s, a, root) = (mode.clone(), cancelled.clone(), started.clone(), assisted.clone(), data_root.to_path_buf());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (m, c, s, a, root) = (m.clone(), c.clone(), s.clone(), a.clone(), root.clone());
            std::thread::spawn(move || handle(stream, &root, &m, &c, &s, &a));
        }
    });
    Stub { port, mode, cancelled, started, assisted }
}

fn handle(mut stream: TcpStream, root: &Path, mode: &Mutex<Mode>, cancelled: &AtomicBool, started: &AtomicBool, assisted: &Mutex<Assisted>) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    // Baca header lalu body sesuai Content-Length (permintaan Core kecil).
    let head_end = loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
        if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if raw.len() > 65536 {
            return;
        }
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let length: usize = head.lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
        .unwrap_or(0);
    while raw.len() < head_end + length {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    }
    let mut parts = head.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("").to_string());
    let body: Value = serde_json::from_slice(&raw[head_end..]).unwrap_or(Value::Null);
    match (method, path.as_str()) {
        ("GET", "/health") => {
            if assisted.lock().unwrap().health_down {
                respond_error(&mut stream, "unavailable", "stub: health mati");
            } else {
                respond(&mut stream, "application/json", &json!({
                    "status": "ok", "module": "stub-cloud", "version": "0.0.0-stub", "protocol": 1,
                    "data_root": root.to_string_lossy() }).to_string());
            }
        }
        ("GET", "/v1/capabilities") => {
            let mut caps = json!({ "provider": "stub", "display_name": "Stub", "auth": "device_code",
                "resolve": true, "metadata": true, "stream": false, "temp_download": true });
            if !assisted.lock().unwrap().legacy {
                caps["assisted_download"] = json!(true);
                caps["downloads_dir"] = json!("/folder/unduhan-uji");
                caps["assisted_reason"] = Value::Null;
            }
            respond(&mut stream, "application/json", &caps.to_string());
        }
        ("GET", "/v1/auth/status") => respond(&mut stream, "application/json",
            &json!({ "state": "signed_in", "expires_at": 1800000000, "reason": null }).to_string()),
        ("POST", "/v1/resolve") => respond(&mut stream, "application/json", &json!({
            "item_id": "item-stub-1234", "provider": "stub",
            "metadata": { "title": "video-stub.mp4", "size_bytes": 1234, "duration_secs": 2,
                          "width": 160, "height": 120, "media_kind": "video" },
            "can_stream": false, "can_download": true, "expires_at": 1800000000 }).to_string()),
        ("POST", "/v1/assisted/sessions") => {
            let mut a = assisted.lock().unwrap();
            a.create_body = body.clone();
            let session = assisted_session(&a, "waiting", 0, true);
            respond(&mut stream, "application/json", &session.to_string());
        }
        ("GET", p) if p.starts_with("/v1/assisted/sessions/") => {
            let a = assisted.lock().unwrap();
            let state = if a.completed { "completed" } else { match a.candidates { 0 => "waiting", 1 => "ready", _ => "choice_required" } };
            let session = assisted_session(&a, state, a.candidates, false);
            respond(&mut stream, "application/json", &session.to_string());
        }
        ("POST", p) if p.starts_with("/v1/assisted/sessions/") && p.ends_with("/claim") => {
            // Kunci dilepas sebelum menggantung/menjawab, agar abort yang
            // datang di koneksi lain benar-benar bisa dilayani.
            let (bytes, name, hang) = {
                let mut a = assisted.lock().unwrap();
                a.claim_body = body.clone();
                a.claim_calls += 1;
                (a.bytes.clone(), a.name.clone(), a.claim_hang)
            };
            std::fs::write(root.join("tmp").join("klaim-stub.part"), &bytes).unwrap();
            started.store(true, Ordering::SeqCst);
            if hang {
                // Tanpa header apa pun: Core masih menunggu di pengiriman
                // permintaannya sampai abort tiba (atau uji menyerah).
                for _ in 0..400 {
                    if assisted.lock().unwrap().aborted {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                return;
            }
            let _ = write!(stream, "HTTP/1.0 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n");
            let _ = writeln!(stream, "{}", json!({ "type": "progress", "value": 0.5 }));
            let _ = writeln!(stream, "{}", json!({ "type": "result", "data": {
                "relative_path": "klaim-stub.part", "size_bytes": bytes.len(), "display_name": name } }));
        }
        ("POST", p) if p.starts_with("/v1/assisted/sessions/") => {
            let mut a = assisted.lock().unwrap();
            if p.ends_with("/complete") {
                a.complete_calls += 1;
                if let Some(code) = a.complete_error.clone() {
                    respond_error(&mut stream, &code, "stub: complete gagal");
                } else {
                    a.completed = true;
                    // Berpesan = sumber berubah: sengaja tidak dihapus.
                    if a.complete_message.is_none() {
                        if let Some(source) = &a.source { let _ = std::fs::remove_file(source); }
                    }
                    let session = assisted_session(&a, "completed", 0, false);
                    respond(&mut stream, "application/json", &session.to_string());
                }
            } else if p.ends_with("/abort") {
                a.aborted = true;
                a.abort_calls += 1;
                a.abort_body = body.clone();
                let _ = std::fs::remove_file(root.join("tmp").join("klaim-stub.part"));
                let session = assisted_session(&a, "ready", a.candidates, false);
                respond(&mut stream, "application/json", &session.to_string());
            } else {
                let session = assisted_session(&a, "cancelled", 0, false);
                respond(&mut stream, "application/json", &session.to_string());
            }
        }
        ("POST", p) if p.ends_with("/cancel") => {
            cancelled.store(true, Ordering::SeqCst);
            respond(&mut stream, "application/json", &json!({ "operation_id": "x", "state": "running", "progress": 0.1 }).to_string());
        }
        ("POST", p) if p.ends_with("/download") => {
            started.store(true, Ordering::SeqCst);
            let op = body["operation_id"].as_str().unwrap_or("operasi").to_string();
            let _ = write!(stream, "HTTP/1.0 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n");
            let _ = writeln!(stream, "{}", json!({ "type": "progress", "value": 0.5 }));
            let _ = stream.flush();
            match mode.lock().unwrap().clone() {
                Mode::Crash => {} // koneksi ditutup di tengah job
                Mode::Slow => {
                    let part = root.join("tmp").join(format!("{op}.part"));
                    std::fs::write(&part, b"sebagian").unwrap();
                    for _ in 0..200 {
                        if cancelled.load(Ordering::SeqCst) {
                            let _ = std::fs::remove_file(&part);
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                Mode::File { bytes, relative, name } => {
                    let target = if let Some(rest) = relative.strip_prefix("../") {
                        root.join(rest)
                    } else {
                        root.join("tmp").join(&relative)
                    };
                    std::fs::write(&target, &bytes).unwrap();
                    let _ = writeln!(stream, "{}", json!({ "type": "result", "data": {
                        "relative_path": relative, "size_bytes": bytes.len(), "display_name": name } }));
                }
            }
        }
        _ => {
            let body = json!({ "error": { "code": "not_found_or_expired", "message": "stub: tidak ada", "retryable": false } }).to_string();
            let _ = write!(stream, "HTTP/1.0 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    }
}

async fn wait_job_id(app: &axum::Router, id: &str) -> Value {
    for _ in 0..240 {
        let (_, _, b) = send(app, get(&format!("/api/jobs/{id}"))).await;
        let job = as_json(&b);
        if matches!(job["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled")) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("job cloud tidak selesai");
}

fn cloud_dir() -> PathBuf {
    std::env::temp_dir().join(format!("genvora-test-{}", uuid::Uuid::new_v4()))
}

async fn env_stub(mode: Mode, f: impl FnOnce(&mut genvora_core::config::Config)) -> (Env, Stub) {
    let dir = cloud_dir();
    let stub = start_stub(&dir.join("storage/modules/genvora-cloud/data"), mode);
    let url = format!("http://127.0.0.1:{}", stub.port);
    let env = env_at(dir, move |c| {
        c.cloud_url = Some(url);
        c.allow_private_urls = true; // test saja: validator tidak mencari DNS
        f(c);
    })
    .await;
    (env, stub)
}

async fn resolve_and_import(e: &Env) -> Value {
    let (s, _, b) = send(&e.app, json_req("POST", "/api/cloud/resolve",
        json!({ "url": "https://www.terabox.com/s/1KodeStubRahasia", "extraction_code": "a1b2" }))).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let item = as_json(&b);
    let (s, _, b) = send(&e.app, json_req("POST", "/api/cloud/import",
        json!({ "item_id": item["item_id"], "confirm_rights": true }))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    as_json(&b)
}

#[tokio::test]
async fn disabled_or_down_module_never_breaks_core() {
    let e = env().await;
    let (s, _, b) = send(&e.app, get("/api/cloud")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((as_json(&b)["configured"].as_bool(), as_json(&b)["available"].as_bool()), (Some(false), Some(false)));
    let (s, _, _) = send(&e.app, json_req("POST", "/api/cloud/resolve", json!({ "url": "https://www.terabox.com/s/1x" }))).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);

    let port = free_port();
    let e = env_with(move |c| c.cloud_url = Some(format!("http://127.0.0.1:{port}"))).await;
    let (s, _, b) = send(&e.app, get("/api/cloud")).await;
    assert_eq!(s, StatusCode::OK);
    let v = as_json(&b);
    assert_eq!((v["configured"].as_bool(), v["available"].as_bool()), (Some(true), Some(false)), "{v}");
    assert_eq!(send(&e.app, get("/api/health")).await.0, StatusCode::OK);
    assert_eq!(send(&e.app, get("/api/media")).await.0, StatusCode::OK);
}

#[tokio::test]
async fn fixture_enters_library_then_fake_whisper_works() {
    if !ffmpeg_ok() || !python_ok() {
        eprintln!("ffmpeg/python3 tidak ada, dilewati");
        return;
    }
    let dir = cloud_dir();
    let video = make_clip(&dir.join("fx"), "stub.mp4", 2, true);
    let stub = start_stub(&dir.join("storage/modules/genvora-cloud/data"),
        Mode::File { bytes: video, relative: "unduhan.part".into(), name: "video-stub.mp4".into() });
    // Worker Whisper sungguhan mode --fake (BUKAN model nyata).
    let engine = start_engine(&dir.join("storage/audio"), 0.0).await;
    let (cloud_url, engine_url) = (format!("http://127.0.0.1:{}", stub.port), engine.url());
    let e = env_at(dir, move |c| {
        c.cloud_url = Some(cloud_url);
        c.engine_url = Some(engine_url);
        c.allow_private_urls = true;
    })
    .await;

    let (_, _, b) = send(&e.app, get("/api/cloud")).await;
    assert_eq!(as_json(&b)["available"], true, "{}", as_json(&b));

    // Konfirmasi hak wajib di API.
    let (s, _, _) = send(&e.app, json_req("POST", "/api/cloud/import",
        json!({ "item_id": "item-stub-1234", "confirm_rights": false }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let job = resolve_and_import(&e).await;
    assert_eq!(job["kind"], "import_cloud");
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "succeeded", "{job}");
    let params = job["params"].to_string();
    assert!(!params.contains("KodeStubRahasia") && !params.contains("a1b2") && !params.contains("terabox"),
        "URL utuh/kode ekstraksi tidak boleh ke DB: {params}");
    let media_id = job["media_id"].as_str().unwrap().to_string();
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{media_id}"))).await;
    let media = as_json(&b);
    assert_eq!(media["display_name"], "video-stub.mp4");
    assert!(media["source_url"].is_null(), "tautan sensitif tidak disimpan: {media}");
    assert!(media["info"]["video"]["codec"].is_string(), "FFprobe wajib memvalidasi isi");

    let (s, _, _) = send(&e.app, json_req("POST", &format!("/api/media/{media_id}/transcribe"), json!({}))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let job = wait_until(&e.app, &media_id, |j| {
        j["kind"] == "transcribe" && matches!(j["status"].as_str(), Some("succeeded") | Some("failed"))
    })
    .await;
    assert_eq!(job["status"], "succeeded", "Whisper --fake: {job}");
}

#[tokio::test]
async fn untrusted_module_results_are_rejected() {
    if !ffmpeg_ok() {
        eprintln!("ffmpeg tidak ada, dilewati");
        return;
    }
    // Path keluar kurungan.
    let (e, _stub) = env_stub(Mode::File { bytes: b"x".repeat(64), relative: "../rahasia.part".into(), name: "x.mp4".into() }, |_| {}).await;
    let job = resolve_and_import(&e).await;
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "failed", "{job}");

    // Bukan video.
    let (e, _stub) = env_stub(Mode::File { bytes: b"bukan video".repeat(64), relative: "a.part".into(), name: "x.mp4".into() }, |_| {}).await;
    let job = resolve_and_import(&e).await;
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "failed", "{job}");
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert_eq!(as_json(&b)["items"].as_array().unwrap().len(), 0);

    // Terlalu besar menurut ukuran nyata, walau modul mengklaim kecil.
    let (e, _stub) = env_stub(Mode::File { bytes: b"x".repeat(8192), relative: "a.part".into(), name: "x.mp4".into() },
        |c| c.max_upload_bytes = 1024).await;
    let job = resolve_and_import(&e).await;
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert!(job["error"].as_str().unwrap().contains("batas ukuran"), "{job}");
}

#[tokio::test]
async fn cancel_cleans_up_and_module_crash_fails_clearly() {
    let (e, stub) = env_stub(Mode::Slow, |_| {}).await;
    let job = resolve_and_import(&e).await;
    let id = job["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        if stub.started.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(stub.started.load(Ordering::SeqCst));
    let (s, _, _) = send(&e.app, json_req("POST", &format!("/api/jobs/{id}/cancel"), json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let job = wait_job_id(&e.app, &id).await;
    assert_eq!(job["status"], "cancelled", "{job}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let tmp = e.dir.join("storage/modules/genvora-cloud/data/tmp");
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "berkas sementara wajib dibersihkan");

    *stub.mode.lock().unwrap() = Mode::Crash;
    stub.cancelled.store(false, Ordering::SeqCst);
    let job = resolve_and_import(&e).await;
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert!(job["error"].as_str().unwrap().contains("Modul cloud"), "{job}");
    assert_eq!(send(&e.app, get("/api/health")).await.0, StatusCode::OK, "Core tetap melayani");
}

// ---------- unduhan terbantu (stub lokal, tanpa layanan nyata) ----------

async fn assisted_start(e: &Env) -> Value {
    // URL loopback yang pasti ditolak url_guard: lolos di sini membuktikan
    // Core tidak menjalankan url_guard/DNS/fetch untuk jalur terbantu;
    // validasi ketat tautan adalah tugas modul (stub menerimanya).
    let (s, _, b) = send(&e.app, json_req("POST", "/api/cloud/assisted/sessions",
        json!({ "url": "https://127.0.0.1/s/RahasiaStub", "confirm_rights": true }))).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    as_json(&b)
}

async fn assisted_import(e: &Env, auto: bool) -> Value {
    let (s, _, b) = send(&e.app, json_req("POST", "/api/cloud/assisted/sessions/session-stub-1234/import",
        json!({ "candidate_id": "candidate-stub-0001", "confirm_rights": true,
                "target_language": "ID", "auto_process": auto }))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    as_json(&b)
}

/// Fixture video sungguhan sebagai berkas sumber unduhan stub.
fn assisted_source(e: &Env, stub: &Stub) -> PathBuf {
    let video = make_clip(&e.dir.join("fx"), "unduhan.mp4", 2, true);
    let source = e.dir.join("unduhan-uji").join("unduhan-stub.mp4");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, &video).unwrap();
    let mut a = stub.assisted.lock().unwrap();
    a.bytes = video;
    a.source = Some(source.clone());
    source
}

async fn retry_job(e: &Env, id: &str) -> Value {
    let (s, _, b) = send(&e.app, json_req("POST", &format!("/api/jobs/{id}/retry"), json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    wait_job_id(&e.app, id).await
}

async fn wait_kind(app: &axum::Router, media_id: &str, kind: &str) -> Value {
    for _ in 0..300 {
        let (_, _, b) = send(app, get("/api/jobs")).await;
        if let Some(j) = as_json(&b)["items"].as_array()
            .and_then(|a| a.iter().find(|j| j["media_id"] == media_id && j["kind"] == kind))
        {
            if matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled")) {
                return j.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("job {kind} tidak selesai");
}

#[tokio::test]
async fn assisted_session_proxy_rights_and_invalid_ids() {
    let (e, stub) = env_stub(Mode::Crash, |c| c.allow_private_urls = false).await;
    stub.assisted.lock().unwrap().candidates = 2;

    let (_, _, b) = send(&e.app, get("/api/cloud")).await;
    let caps = &as_json(&b)["capabilities"];
    assert_eq!(caps["assisted_download"], true);
    assert_eq!(caps["downloads_dir"], "/folder/unduhan-uji");
    assert!(caps["assisted_reason"].is_null());

    // Konfirmasi hak wajib sebelum modul disentuh.
    let (s, _, _) = send(&e.app, json_req("POST", "/api/cloud/assisted/sessions",
        json!({ "url": "https://127.0.0.1/s/RahasiaStub", "confirm_rights": false }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(stub.assisted.lock().unwrap().create_body.is_null(), "modul belum boleh dipanggil");

    let session = assisted_start(&e).await;
    assert_eq!(session["state"], "waiting");
    assert_eq!(session["open_url"], "https://provider.example/s/kanonis");
    assert_eq!(session["candidates"].as_array().unwrap().len(), 0);
    {
        let a = stub.assisted.lock().unwrap();
        assert_eq!(a.create_body["url"], "https://127.0.0.1/s/RahasiaStub", "URL diteruskan apa adanya ke modul loopback");
        assert_eq!(a.create_body["max_bytes"], 20 * 1024 * 1024);
        assert_eq!(a.create_body["max_duration_secs"], 180 * 60);
    }

    // Banyak kandidat = pilihan pengguna; satu = siap. open_url tidak
    // pernah muncul lagi sesudah pembuatan sesi.
    let (_, _, b) = send(&e.app, get("/api/cloud/assisted/sessions/session-stub-1234")).await;
    let v = as_json(&b);
    assert_eq!(v["state"], "choice_required", "{v}");
    assert_eq!(v["candidates"].as_array().unwrap().len(), 2);
    assert!(v["open_url"].is_null());
    stub.assisted.lock().unwrap().candidates = 1;
    let (_, _, b) = send(&e.app, get("/api/cloud/assisted/sessions/session-stub-1234")).await;
    assert_eq!(as_json(&b)["state"], "ready");

    // Id tidak valid, hak, dan bahasa ditolak di Core sebelum job/modul.
    for (method, uri, body) in [
        ("GET", "/api/cloud/assisted/sessions/bad.id", Value::Null),
        ("GET", "/api/cloud/assisted/sessions/pendek", Value::Null),
        ("POST", "/api/cloud/assisted/sessions/bad.id/cancel", json!({})),
        ("POST", "/api/cloud/assisted/sessions/session-stub-1234/import",
            json!({ "candidate_id": "../rahasia", "confirm_rights": true, "target_language": "id", "auto_process": false })),
        ("POST", "/api/cloud/assisted/sessions/session-stub-1234/import",
            json!({ "candidate_id": "candidate-stub-0001", "confirm_rights": false, "target_language": "id", "auto_process": false })),
        ("POST", "/api/cloud/assisted/sessions/session-stub-1234/import",
            json!({ "candidate_id": "candidate-stub-0001", "confirm_rights": true, "target_language": "../x", "auto_process": false })),
        ("POST", "/api/cloud/assisted/sessions/session-stub-1234/import",
            json!({ "candidate_id": "candidate-stub-0001", "confirm_rights": true, "target_language": "auto", "auto_process": false })),
    ] {
        let req = if method == "GET" { get(uri) } else { json_req(method, uri, body) };
        assert_eq!(send(&e.app, req).await.0, StatusCode::BAD_REQUEST, "{method} {uri}");
    }
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert_eq!(as_json(&b)["items"].as_array().unwrap().len(), 0, "tidak ada job dari permintaan tidak valid");

    let (s, _, b) = send(&e.app, json_req("POST", "/api/cloud/assisted/sessions/session-stub-1234/cancel", json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["state"], "cancelled");
    assert!(as_json(&b)["open_url"].is_null());
}

#[tokio::test]
async fn assisted_claim_enters_library_and_dead_engine_still_imports() {
    if !ffmpeg_ok() {
        eprintln!("ffmpeg tidak ada, dilewati");
        return;
    }
    let dead = free_port();
    // Mesin mati + transkripsi otomatis global HIDUP: impor tetap sukses,
    // dan tidak ada job transkripsi (global ditekan, health tidak sehat).
    let (e, stub) = env_stub(Mode::Crash, move |c| {
        c.allow_private_urls = false;
        c.auto_transcribe = true;
        c.engine_url = Some(format!("http://127.0.0.1:{dead}"));
    }).await;
    let video = make_clip(&e.dir.join("fx"), "unduhan.mp4", 2, true);
    let source = e.dir.join("unduhan-uji").join("unduhan-stub.mp4");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, &video).unwrap();
    {
        let mut a = stub.assisted.lock().unwrap();
        a.bytes = video;
        a.source = Some(source.clone());
    }
    assisted_start(&e).await;
    let job = assisted_import(&e, true).await;
    assert_eq!(job["kind"], "import_cloud");
    assert_eq!(job["params"], json!({ "session_id": "session-stub-1234", "candidate_id": "candidate-stub-0001",
        "target_language": "id", "auto_process": true }), "parameter job hanya empat field, tanpa URL/path");
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "succeeded", "mesin mati tidak menggagalkan impor: {job}");
    assert_eq!(job["media_id"], job["id"], "id media = id job (idempoten)");
    {
        let a = stub.assisted.lock().unwrap();
        assert!(a.completed && !a.aborted, "complete sesudah finalisasi");
        assert_eq!(a.claim_body["candidate_id"], "candidate-stub-0001");
        assert_eq!(a.claim_body["operation_id"], job["id"]);
        assert_eq!(a.claim_body["max_bytes"], 20 * 1024 * 1024);
    }
    assert!(!source.exists(), "sumber dihapus modul pada complete, tanpa salinan ganda");
    let media_id = job["id"].as_str().unwrap();
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{media_id}"))).await;
    let media = as_json(&b);
    assert_eq!(media["display_name"], "unduhan-stub.mp4");
    assert!(media["source_url"].is_null(), "tautan tidak disimpan: {media}");
    assert_eq!(media["overrides"]["target_language"], "id");
    assert!(media["info"]["video"]["codec"].is_string(), "FFprobe Core memvalidasi isi");
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().iter().all(|j| j["kind"] != "transcribe"),
        "mesin mati: tidak ada transkripsi yang dijadwalkan");
}

#[tokio::test]
async fn assisted_probe_failure_aborts_and_source_stays() {
    if !ffmpeg_ok() {
        eprintln!("ffmpeg tidak ada, dilewati");
        return;
    }
    let (e, stub) = env_stub(Mode::Crash, |c| c.allow_private_urls = false).await;
    let source = e.dir.join("unduhan-uji").join("unduhan-stub.mp4");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, b"bukan video".repeat(64)).unwrap();
    {
        let mut a = stub.assisted.lock().unwrap();
        a.bytes = b"bukan video".repeat(64);
        a.source = Some(source.clone());
    }
    assisted_start(&e).await;
    let job = assisted_import(&e, false).await;
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "failed", "FFprobe Core menolak isi: {job}");
    {
        let a = stub.assisted.lock().unwrap();
        assert!(a.aborted && !a.completed, "gagal = abort, bukan complete");
    }
    assert!(source.exists(), "berkas sumber pengguna utuh");
    assert!(!e.dir.join("storage/modules/genvora-cloud/data/tmp/klaim-stub.part").exists(), "tmp klaim dibersihkan");
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert_eq!(as_json(&b)["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn assisted_auto_process_chains_fake_whisper_and_mock_translation() {
    if !ffmpeg_ok() || !python_ok() {
        eprintln!("ffmpeg/python3 tidak ada, dilewati");
        return;
    }
    let dir = cloud_dir();
    let video = make_clip(&dir.join("fx"), "unduhan.mp4", 2, true);
    let stub = start_stub(&dir.join("storage/modules/genvora-cloud/data"), Mode::Crash);
    let source = dir.join("unduhan-uji").join("unduhan-stub.mp4");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, &video).unwrap();
    {
        let mut a = stub.assisted.lock().unwrap();
        a.bytes = video;
        a.source = Some(source);
    }
    // Worker Whisper mode --fake + provider terjemahan mock: BUKAN model
    // atau terjemahan nyata, hanya membuktikan rantainya.
    let engine = start_engine(&dir.join("storage/audio"), 0.0).await;
    let mut cfg = genvora_core::config::Config::local(dir.join("storage"));
    cfg.max_upload_bytes = 20 * 1024 * 1024;
    cfg.cloud_url = Some(format!("http://127.0.0.1:{}", stub.port));
    cfg.engine_url = Some(engine.url());
    let app = genvora_core::build_app_with(cfg,
        Some(Arc::new(genvora_core::translation::mock::MockProvider::new()))).await.unwrap();
    let e = Env { app, dir };

    assisted_start(&e).await;
    let job = assisted_import(&e, true).await;
    let job = wait_job_id(&e.app, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "succeeded", "{job}");
    let media_id = job["id"].as_str().unwrap().to_string();
    let tr = wait_kind(&e.app, &media_id, "transcribe").await;
    assert_eq!(tr["status"], "succeeded", "Whisper --fake: {tr}");
    assert_eq!(tr["params"]["auto_translate"]["target_language"], "id");
    let tl = wait_kind(&e.app, &media_id, "translate").await;
    assert_eq!(tl["status"], "succeeded", "mock translation berantai: {tl}");
    assert_eq!(tl["params"], json!({ "source": "en", "target": "id" }));
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{media_id}"))).await;
    let media = as_json(&b);
    assert!(media["transcript"].is_object(), "{media}");
    assert_eq!(media["translations"].as_array().unwrap().len(), 1, "{media}");
    assert_eq!(media["translations"][0]["target_language"], "id");
}

#[tokio::test]
async fn assisted_complete_failure_retry_only_ignores_missing_session() {
    if !ffmpeg_ok() {
        eprintln!("ffmpeg tidak ada, dilewati");
        return;
    }
    let (e, stub) = env_stub(Mode::Crash, |c| c.allow_private_urls = false).await;
    let source = assisted_source(&e, &stub);
    stub.assisted.lock().unwrap().complete_error = Some("cleanup_failed".into());
    assisted_start(&e).await;
    let job = assisted_import(&e, false).await;
    let id = job["id"].as_str().unwrap().to_string();
    let job = wait_job_id(&e.app, &id).await;
    assert_eq!(job["status"], "failed", "complete gagal sesudah finalisasi: {job}");
    let unfinished = |j: &Value| {
        let err = j["error"].as_str().unwrap_or("");
        err.contains("Video sudah masuk Pustaka") && err.contains("pembersihan") && err.contains("belum selesai")
    };
    assert!(unfinished(&job), "{job}");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK, "video sudah di Pustaka");
    assert!(source.exists(), "sumber belum dibersihkan");

    // Retry bermedia: error complete lain tetap menggagalkan job yang sama,
    // tanpa mengklaim berkas kedua.
    let job = retry_job(&e, &id).await;
    assert_eq!(job["status"], "failed", "error lain tidak boleh ditelan: {job}");
    assert!(unfinished(&job), "{job}");
    {
        let a = stub.assisted.lock().unwrap();
        assert_eq!((a.claim_calls, a.complete_calls, a.abort_calls), (1, 2, 0), "tanpa claim/abort kedua");
    }

    // Health gagal/modul tidak terjangkau juga gagal, complete tidak dicoba.
    stub.assisted.lock().unwrap().health_down = true;
    let job = retry_job(&e, &id).await;
    assert_eq!(job["status"], "failed", "health mati tidak boleh ditelan: {job}");
    assert!(unfinished(&job), "{job}");
    assert_eq!(stub.assisted.lock().unwrap().complete_calls, 2);

    // Hanya sesi yang sudah hilang dari memori modul yang diabaikan.
    {
        let mut a = stub.assisted.lock().unwrap();
        a.health_down = false;
        a.complete_error = Some("not_found_or_expired".into());
    }
    let job = retry_job(&e, &id).await;
    assert_eq!(job["status"], "succeeded", "not_found_or_expired saja yang diabaikan: {job}");
    {
        let a = stub.assisted.lock().unwrap();
        assert_eq!((a.claim_calls, a.complete_calls), (1, 3));
    }
    assert!(source.exists(), "sesi hilang: sumber tidak disentuh Core");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK);
}

#[tokio::test]
async fn assisted_complete_success_with_message_still_succeeds() {
    if !ffmpeg_ok() {
        eprintln!("ffmpeg tidak ada, dilewati");
        return;
    }
    let (e, stub) = env_stub(Mode::Crash, |c| c.allow_private_urls = false).await;
    let source = assisted_source(&e, &stub);
    // Sumber berubah sejak klaim: modul menyelesaikan sesi tanpa menghapus
    // berkasnya dan menjelaskannya lewat pesan sesi.
    stub.assisted.lock().unwrap().complete_message =
        Some("Berkas sumber berubah sejak klaim, jadi tidak dihapus.".into());
    assisted_start(&e).await;
    let job = assisted_import(&e, false).await;
    let id = job["id"].as_str().unwrap().to_string();
    let job = wait_job_id(&e.app, &id).await;
    assert_eq!(job["status"], "succeeded", "complete sukses berpesan bukan kegagalan: {job}");
    assert!(source.exists(), "berkas yang berubah tetap milik pengguna");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK);
    // Pesannya sampai ke UI lewat GET sesi, bukan lewat error job.
    let (s, _, b) = send(&e.app, get("/api/cloud/assisted/sessions/session-stub-1234")).await;
    assert_eq!(s, StatusCode::OK);
    let session = as_json(&b);
    assert_eq!(session["state"], "completed", "{session}");
    assert_eq!(session["message"], "Berkas sumber berubah sejak klaim, jadi tidak dihapus.");
    let a = stub.assisted.lock().unwrap();
    assert!(a.completed && !a.aborted);
}

#[tokio::test]
async fn assisted_cancel_during_claim_send_still_aborts_the_job_operation() {
    let (e, stub) = env_stub(Mode::Crash, |c| c.allow_private_urls = false).await;
    let source = e.dir.join("unduhan-uji").join("unduhan-stub.mp4");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, b"video pengguna").unwrap();
    {
        let mut a = stub.assisted.lock().unwrap();
        a.bytes = b"sebagian".to_vec();
        a.source = Some(source.clone());
        a.claim_hang = true; // claim diterima, header tidak pernah dikirim
    }
    assisted_start(&e).await;
    let job = assisted_import(&e, false).await;
    let id = job["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        if stub.started.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(stub.started.load(Ordering::SeqCst), "claim harus sedang dikirim/menunggu header");
    let (s, _, _) = send(&e.app, json_req("POST", &format!("/api/jobs/{id}/cancel"), json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let job = wait_job_id(&e.app, &id).await;
    assert_eq!(job["status"], "cancelled", "{job}");
    {
        let a = stub.assisted.lock().unwrap();
        assert!(a.aborted, "cancel saat send tetap mengirim abort");
        assert_eq!((a.claim_calls, a.abort_calls, a.complete_calls), (1, 1, 0));
        assert_eq!(a.abort_body["operation_id"], id, "abort untuk operation job ini");
    }
    assert!(source.exists(), "berkas sumber pengguna utuh");
    assert!(!e.dir.join("storage/modules/genvora-cloud/data/tmp/klaim-stub.part").exists(), "tmp klaim dibersihkan abort");
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert_eq!(as_json(&b)["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn legacy_and_down_modules_stay_readable() {
    // Modul protokol 1 lama: tanpa field assisted sama sekali.
    let (e, stub) = env_stub(Mode::Crash, |_| {}).await;
    stub.assisted.lock().unwrap().legacy = true;
    let (s, _, b) = send(&e.app, get("/api/cloud")).await;
    assert_eq!(s, StatusCode::OK);
    let v = as_json(&b);
    assert_eq!(v["available"], true, "modul lama tetap tersedia: {v}");
    assert_eq!(v["capabilities"]["assisted_download"], false);
    assert!(v["capabilities"]["downloads_dir"].is_null());
    assert!(v["capabilities"]["assisted_reason"].is_null());
    assert_eq!(v["capabilities"]["temp_download"], true, "field lama tetap");

    // Modul mati: jalur terbantu gagal jelas, Core tetap melayani.
    let port = free_port();
    let e = env_with(move |c| c.cloud_url = Some(format!("http://127.0.0.1:{port}"))).await;
    let (s, _, _) = send(&e.app, json_req("POST", "/api/cloud/assisted/sessions",
        json!({ "url": "https://127.0.0.1/s/x", "confirm_rights": true }))).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    assert_eq!(send(&e.app, get("/api/cloud/assisted/sessions/session-stub-1234")).await.0, StatusCode::BAD_GATEWAY);
    assert_eq!(send(&e.app, get("/api/health")).await.0, StatusCode::OK);
    assert_eq!(send(&e.app, get("/api/media")).await.0, StatusCode::OK);
}
