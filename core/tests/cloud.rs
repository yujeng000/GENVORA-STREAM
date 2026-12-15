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

struct Stub {
    port: u16,
    mode: Arc<Mutex<Mode>>,
    cancelled: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
}

fn respond(stream: &mut TcpStream, content_type: &str, body: &str) {
    let _ = write!(stream, "HTTP/1.0 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn start_stub(data_root: &Path, mode: Mode) -> Stub {
    std::fs::create_dir_all(data_root.join("tmp")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mode = Arc::new(Mutex::new(mode));
    let cancelled = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let (m, c, s, root) = (mode.clone(), cancelled.clone(), started.clone(), data_root.to_path_buf());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (m, c, s, root) = (m.clone(), c.clone(), s.clone(), root.clone());
            std::thread::spawn(move || handle(stream, &root, &m, &c, &s));
        }
    });
    Stub { port, mode, cancelled, started }
}

fn handle(mut stream: TcpStream, root: &Path, mode: &Mutex<Mode>, cancelled: &AtomicBool, started: &AtomicBool) {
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
        ("GET", "/health") => respond(&mut stream, "application/json", &json!({
            "status": "ok", "module": "stub-cloud", "version": "0.0.0-stub", "protocol": 1,
            "data_root": root.to_string_lossy() }).to_string()),
        ("GET", "/v1/capabilities") => respond(&mut stream, "application/json", &json!({
            "provider": "stub", "display_name": "Stub", "auth": "device_code",
            "resolve": true, "metadata": true, "stream": false, "temp_download": true }).to_string()),
        ("GET", "/v1/auth/status") => respond(&mut stream, "application/json",
            &json!({ "state": "signed_in", "expires_at": 1800000000, "reason": null }).to_string()),
        ("POST", "/v1/resolve") => respond(&mut stream, "application/json", &json!({
            "item_id": "item-stub-1234", "provider": "stub",
            "metadata": { "title": "video-stub.mp4", "size_bytes": 1234, "duration_secs": 2,
                          "width": 160, "height": 120, "media_kind": "video" },
            "can_stream": false, "can_download": true, "expires_at": 1800000000 }).to_string()),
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
