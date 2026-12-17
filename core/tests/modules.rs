//! Fixture proses nyata v0.13.0: PID/port/health dibuktikan sebelum dan
//! sesudah aksi API, bukan sekadar status JSON.
mod common;

use axum::{body::Body, http::{header, Request, StatusCode}, Router};
use common::*;
use genvora_core::{
    build_app_with_state,
    config::{Config, Secret, TranslationProviderConfig},
    modules::{ModuleId, ModuleState},
    SharedState,
};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::TcpStream,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use uuid::Uuid;

struct Fixture {
    app: Router,
    state: SharedState,
    dir: PathBuf,
    whisper_port: u16,
    hymt3_port: u16,
    cloud_port: u16,
    hymt3_model: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/..")).canonicalize().unwrap()
}

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

const LLAMA_FIXTURE: &str = r#"#!/usr/bin/env python3
import argparse, json, os, signal, subprocess, sys, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

p = argparse.ArgumentParser()
p.add_argument('-m', dest='model', required=True)
p.add_argument('--host', default='127.0.0.1')
p.add_argument('--port', type=int, required=True)
p.add_argument('--jinja', action='store_true')
p.add_argument('-c', type=int, default=4096)
p.add_argument('-a', dest='alias', default='hy-mt3')
p.add_argument('-t', type=int, default=None)
a = p.parse_args()
marker = os.path.basename(a.model)
if 'log-many' in marker:
    for i in range(250):
        print(f'log-line-{i}', flush=True)
print('fixture model path=' + a.model, flush=True)
print('Authorization: Bearer fixture-secret-token', flush=True)
for key in ('GENVORA_PASSWORD', 'GENVORA_CLOUD_TOKEN', 'GENVORA_TRANSLATION_API_KEY'):
    print(f'ENV {key}=' + ('present' if key in os.environ else 'absent'), flush=True)
if 'ignore-term' in marker:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    child = subprocess.Popen(['sleep', '30'])
    with open(a.model + '.childpid', 'w') as f:
        f.write(str(child.pid))
if 'slow' in marker:
    time.sleep(1.0)
alias = 'wrong-alias' if 'wrong' in marker else a.alias
# llama-server asli mengikat port lebih dulu, lalu menjawab 503
# {"error": {"message": "Loading model"}} pada /health dan /v1/models
# selama model dimuat. 'loading' meniru fase itu (2,5 detik, melewati
# toleransi identitas-salah 1 detik supervisor); 'loading-wrong' selesai
# memuat lebih cepat tetapi dengan alias yang salah.
loading_secs = 2.5 if marker.startswith('loading-fixture') else 1.2 if 'loading' in marker else 0
ready_at = time.time() + loading_secs
class H(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass
    def send_json(self, status, value):
        body = json.dumps(value).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if time.time() < ready_at:
            self.send_json(503, {'error': {'message': 'Loading model'}})
        elif self.path == '/health':
            self.send_json(200, {'status': 'ok'})
        elif self.path == '/v1/models':
            self.send_json(200, {'data': [{'id': alias}]})
        else:
            self.send_json(404, {'error': 'not found'})
server = ThreadingHTTPServer((a.host, a.port), H)
if 'die-after-ready' in marker:
    threading.Timer(0.7, lambda: os._exit(3)).start()
print('fixture ready', flush=True)
server.serve_forever()
"#;

async fn fixture(model_name: &str, configure: impl FnOnce(&mut Config)) -> Fixture {
    let dir = std::env::temp_dir().join(format!("genvora-modules-{}", Uuid::new_v4()));
    let storage = dir.join("storage");
    std::fs::create_dir_all(storage.join("audio")).unwrap();
    std::fs::create_dir_all(dir.join("downloads")).unwrap();

    let whisper_bin = dir.join("whisper-cli");
    write_executable(&whisper_bin, "#!/bin/sh\nexit 0\n");
    let whisper_model = dir.join("ggml-fixture.bin");
    std::fs::write(&whisper_model, b"fixture").unwrap();

    let llama_bin = dir.join("llama-server");
    write_executable(&llama_bin, LLAMA_FIXTURE);
    let hymt3_model = dir.join(model_name);
    std::fs::write(&hymt3_model, b"fixture").unwrap();

    let cloud_root = storage.join("modules/genvora-cloud");
    copy_dir(&repo_root().join("modules/genvora-cloud"), &cloud_root.join("versions/1.0.0"));
    std::fs::write(
        cloud_root.join("state.json"),
        json!({"current": "1.0.0", "previous": null, "rolled_back_from": null}).to_string(),
    )
    .unwrap();

    let whisper_port = free_port();
    let hymt3_port = free_port();
    let cloud_port = free_port();
    let mut cfg = Config::local(storage);
    cfg.engine_url = Some(format!("http://127.0.0.1:{whisper_port}"));
    cfg.translation.provider = Some("hymt3".into());
    cfg.translation.url = Some(format!("http://127.0.0.1:{hymt3_port}"));
    cfg.translation.api_key = Some(Secret::new("translation-secret-fixture"));
    cfg.cloud_url = Some(format!("http://127.0.0.1:{cloud_port}"));
    cfg.cloud_token = Some(Secret::new("cloud-secret-fixture"));
    cfg.password = Some(Secret::new("password-secret-fixture"));
    cfg.supervisor.enabled = true;
    cfg.supervisor.repo_root = Some(repo_root());
    cfg.supervisor.whispercpp_bin = Some(whisper_bin.to_string_lossy().into_owned());
    cfg.supervisor.whispercpp_model = Some(whisper_model);
    cfg.supervisor.hymt3_bin = Some(llama_bin.to_string_lossy().into_owned());
    cfg.supervisor.hymt3_model = Some(hymt3_model.clone());
    cfg.supervisor.cloud_downloads_dir = Some(dir.join("downloads"));
    configure(&mut cfg);
    let (app, state) = build_app_with_state(cfg).await.unwrap();
    Fixture { app, state, dir, whisper_port, hymt3_port, cloud_port, hymt3_model }
}

async fn login(app: &Router) -> String {
    let (status, headers, _) = send(app, json_req("POST", "/api/auth/login", json!({"password": "password-secret-fixture"}))).await;
    assert_eq!(status, StatusCode::OK);
    headers.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string()
}

fn authed(method: &str, uri: &str, cookie: &str, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri).header(header::COOKIE, cookie);
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder.body(body.map(|v| Body::from(v.to_string())).unwrap_or_else(Body::empty)).unwrap()
}

async fn modules(app: &Router, cookie: &str) -> Value {
    let (status, _, body) = send(app, authed("GET", "/api/modules", cookie, None)).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    as_json(&body)
}

fn module<'a>(response: &'a Value, id: &str) -> &'a Value {
    response["modules"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("modul {id} tidak ada: {response}"))
}

fn pid_alive(pid: u64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_millis(300)).is_ok()
}

fn health_ok(port: u16, path: &str) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    if stream.write_all(format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).is_err() {
        return false;
    }
    let mut text = String::new();
    stream.read_to_string(&mut text).is_ok() && text.contains(" 200 ")
}

async fn action(app: &Router, cookie: &str, id: &str, action: &str, body: Value) -> (StatusCode, Value) {
    let (status, _, bytes) = send(app, authed("POST", &format!("/api/modules/{id}/{action}"), cookie, Some(body))).await;
    (status, as_json(&bytes))
}

#[tokio::test]
async fn start_stop_restart_prove_pid_port_and_health() {
    if !python_ok() {
        return;
    }
    let fx = fixture("hy-mt3-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;

    let before = modules(&fx.app, &cookie).await;
    assert_eq!(before["supervisor_active"], true);
    for id in ["whisper", "hymt3", "cloud"] {
        assert_eq!(module(&before, id)["state"], "stopped", "{id}: {before}");
        assert_eq!(module(&before, id)["control"], "managed");
    }
    assert!(!port_open(fx.whisper_port) && !health_ok(fx.whisper_port, "/health"));

    let (status, _, body) = send(&fx.app, authed("POST", "/api/modules/start-all", &cookie, Some(json!({})))).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let started = as_json(&body);
    let mut pids = std::collections::HashMap::new();
    for (id, port, path) in [
        ("whisper", fx.whisper_port, "/health"),
        ("hymt3", fx.hymt3_port, "/health"),
        ("cloud", fx.cloud_port, "/health"),
    ] {
        let item = module(&started, id);
        assert_eq!(item["state"], "ready", "{id}: {item}");
        assert_eq!(item["ready"], true);
        let pid = item["pid"].as_u64().unwrap();
        assert!(pid_alive(pid), "PID {id} harus hidup");
        assert!(port_open(port), "port {id} harus menerima koneksi");
        if id != "cloud" {
            assert!(health_ok(port, path), "health {id} harus 200");
        }
        pids.insert(id, pid);
    }
    let serialized = started.to_string();
    for secret in ["password-secret-fixture", "cloud-secret-fixture", "translation-secret-fixture"] {
        assert!(!serialized.contains(secret), "respons modul membocorkan secret");
    }
    assert!(!serialized.contains(&fx.hymt3_model.to_string_lossy().to_string()), "respons membocorkan path model");

    // Start idempoten tidak spawn proses kedua.
    let (status, again) = action(&fx.app, &cookie, "whisper", "start", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["pid"].as_u64().unwrap(), pids["whisper"]);

    // Matikan: PID hilang, port menolak, health gagal sebelum status stopped.
    let (status, stopped) = action(&fx.app, &cookie, "whisper", "stop", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["state"], "stopped");
    assert!(!pid_alive(pids["whisper"]));
    assert!(!port_open(fx.whisper_port));
    assert!(!health_ok(fx.whisper_port, "/health"));

    // Nyalakan lagi: PID baru + port + health.
    let (status, restarted) = action(&fx.app, &cookie, "whisper", "start", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{restarted}");
    let new_pid = restarted["pid"].as_u64().unwrap();
    assert_ne!(new_pid, pids["whisper"]);
    assert!(pid_alive(new_pid) && port_open(fx.whisper_port) && health_ok(fx.whisper_port, "/health"));

    // Restart Hy-MT3: PID lama berhenti, PID baru sehat.
    let (status, restarted) = action(&fx.app, &cookie, "hymt3", "restart", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{restarted}");
    assert!(!pid_alive(pids["hymt3"]));
    assert_ne!(restarted["pid"].as_u64().unwrap(), pids["hymt3"]);
    assert!(port_open(fx.hymt3_port) && health_ok(fx.hymt3_port, "/v1/models"));

    // Cloud stop juga membuktikan port mati.
    let (status, stopped) = action(&fx.app, &cookie, "cloud", "stop", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert!(!pid_alive(pids["cloud"]) && !port_open(fx.cloud_port));

    fx.state.supervisor.shutdown().await;
    assert!(!port_open(fx.whisper_port) && !port_open(fx.hymt3_port));
}

#[tokio::test]
async fn external_and_conflict_processes_are_never_killed() {
    if !python_ok() {
        return;
    }
    let fx = fixture("hy-mt3-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;

    // Whisper eksternal identitas cocok dari terminal lama.
    let mut external = Command::new("python3")
        .arg(repo_root().join("engines/whisper/server.py"))
        .args(["--backend", "whisper.cpp", "--host", "127.0.0.1", "--port", &fx.whisper_port.to_string(), "--audio-root"])
        .arg(fx.dir.join("storage/audio"))
        .args(["--whispercpp-bin", "/bin/true", "--model"])
        .arg(fx.dir.join("ggml-fixture.bin"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Hy-MT3 bentrok: fixture yang sama tetapi alias salah.
    let wrong_model = fx.dir.join("wrong-fixture.gguf");
    std::fs::write(&wrong_model, b"fixture").unwrap();
    let mut conflict = Command::new(fx.dir.join("llama-server"))
        .args(["-m"])
        .arg(&wrong_model)
        .args(["--host", "127.0.0.1", "--port", &fx.hymt3_port.to_string(), "--jinja", "-c", "4096", "-a", "hy-mt3"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..50 {
        if health_ok(fx.whisper_port, "/health") && health_ok(fx.hymt3_port, "/health") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let status = modules(&fx.app, &cookie).await;
    assert_eq!(module(&status, "whisper")["state"], "external", "{status}");
    assert_eq!(module(&status, "whisper")["ready"], true);
    assert!(module(&status, "whisper")["pid"].is_null(), "PID asing tidak boleh tampil");
    assert_eq!(module(&status, "hymt3")["state"], "conflict", "{status}");
    assert!(module(&status, "hymt3")["pid"].is_null());

    let (code, _) = action(&fx.app, &cookie, "whisper", "stop", json!({"confirm_active": true})).await;
    assert_eq!(code, StatusCode::CONFLICT);
    let (code, _) = action(&fx.app, &cookie, "whisper", "start", json!({})).await;
    assert_eq!(code, StatusCode::CONFLICT);
    let (code, _) = action(&fx.app, &cookie, "hymt3", "start", json!({})).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert!(pid_alive(external.id() as u64) && health_ok(fx.whisper_port, "/health"));
    assert!(pid_alive(conflict.id() as u64) && health_ok(fx.hymt3_port, "/health"));

    let _ = external.kill();
    let _ = external.wait();
    let _ = conflict.kill();
    let _ = conflict.wait();
    fx.state.supervisor.shutdown().await;
}

#[tokio::test]
async fn auth_host_origin_body_and_status_only_are_enforced() {
    let fx = fixture("hy-mt3-fixture.gguf", |_| {}).await;
    for (method, uri) in [
        ("GET", "/api/modules"),
        ("POST", "/api/modules/whisper/start"),
        ("POST", "/api/modules/whisper/stop"),
        ("POST", "/api/modules/whisper/restart"),
        ("POST", "/api/modules/start-all"),
        ("GET", "/api/modules/whisper/logs"),
    ] {
        let body = (method == "POST").then(|| json!({}));
        let (status, _, _) = send(&fx.app, authed(method, uri, "", body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    let cookie = login(&fx.app).await;

    // Body asing tidak pernah menjadi command/path/port.
    let (status, _) = action(&fx.app, &cookie, "whisper", "start", json!({"command": "rm", "path": "/tmp", "port": 1})).await;
    assert!(status.is_client_error(), "body asing harus ditolak: {status}");
    assert!(!port_open(fx.whisper_port));

    // Host asing dan Origin lintas situs ditolak middleware yang sama.
    let req = Request::post("/api/modules/whisper/start")
        .header(header::HOST, "jahat.contoh.com")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(send(&fx.app, req).await.0, StatusCode::FORBIDDEN);
    let req = Request::post("/api/modules/whisper/start")
        .header(header::HOST, "127.0.0.1:8080")
        .header(header::ORIGIN, "https://jahat.contoh.com")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(send(&fx.app, req).await.0, StatusCode::FORBIDDEN);

    for id in ["application", "tools"] {
        let (status, _) = action(&fx.app, &cookie, id, "stop", json!({"confirm_active": true})).await;
        assert_eq!(status, StatusCode::CONFLICT, "{id}");
    }
    let (status, _) = action(&fx.app, &cookie, "ollama", "stop", json!({"confirm_active": true})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "provider yang tidak terkonfigurasi tidak ada di katalog");
    let (status, _) = action(&fx.app, &cookie, "tidak-ada", "start", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    fx.state.supervisor.shutdown().await;
}

#[tokio::test]
async fn active_jobs_and_assisted_session_require_confirmation() {
    if !python_ok() {
        return;
    }
    let fx = fixture("hy-mt3-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    for id in ["whisper", "hymt3", "cloud"] {
        let (status, value) = action(&fx.app, &cookie, id, "start", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{id}: {value}");
    }
    for (index, kind) in ["transcribe", "translate", "import_cloud"].into_iter().enumerate() {
        fx.state.db.call(move |c| {
            c.execute(
                "INSERT INTO jobs (id, kind, media_id, status, progress, attempts, created_at, updated_at, params) VALUES (?1, ?2, NULL, 'running', 0, 0, 1, 1, NULL)",
                rusqlite::params![format!("00000000-0000-4000-8000-00000000000{}", index + 1), kind],
            )?;
            Ok(())
        }).await.unwrap();
    }
    fx.state.assisted_sessions.record_import("session-fixture");

    for id in ["whisper", "hymt3", "cloud"] {
        let (status, value) = action(&fx.app, &cookie, id, "stop", json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT, "{id}: {value}");
        assert_eq!(value["requires_confirmation"], true);
        assert_eq!(value["error"]["code"], "confirmation_required");
        assert!(value["active_work"]["running"].as_u64().unwrap() >= 1);
    }
    let cloud = modules(&fx.app, &cookie).await;
    assert_eq!(module(&cloud, "cloud")["active_work"]["assisted_sessions"], 1);

    let (status, value) = action(&fx.app, &cookie, "whisper", "stop", json!({"confirm_active": true})).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(!port_open(fx.whisper_port));
    fx.state.supervisor.shutdown().await;
}

#[tokio::test]
async fn slow_start_die_itself_logs_and_env_whitelist() {
    if !python_ok() {
        return;
    }
    let fx = fixture("slow-log-many-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    let app = fx.app.clone();
    let cookie2 = cookie.clone();
    let start = tokio::spawn(async move { action(&app, &cookie2, "hymt3", "start", json!({})).await });
    tokio::time::sleep(Duration::from_millis(250)).await;
    let during = modules(&fx.app, &cookie).await;
    assert_eq!(module(&during, "hymt3")["state"], "starting", "{during}");
    assert_eq!(module(&during, "hymt3")["ready"], false);
    let (status, value) = start.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{value}");

    let (status, _, body) = send(&fx.app, authed("GET", "/api/modules/hymt3/logs?limit=200", &cookie, None)).await;
    assert_eq!(status, StatusCode::OK);
    let logs = as_json(&body);
    let lines = logs["lines"].as_array().unwrap();
    assert!(lines.len() <= 200, "ring buffer harus terbatas: {}", lines.len());
    let text = logs.to_string();
    assert!(!text.contains("fixture-secret-token"), "token log harus disensor");
    assert!(!text.contains(&fx.hymt3_model.to_string_lossy().to_string()), "path model log harus disensor");
    assert!(text.contains("ENV GENVORA_PASSWORD=absent"), "{text}");
    assert!(text.contains("ENV GENVORA_CLOUD_TOKEN=absent"), "{text}");
    assert!(text.contains("ENV GENVORA_TRANSLATION_API_KEY=absent"), "{text}");
    fx.state.supervisor.shutdown().await;

    let fx = fixture("die-after-ready-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    let (status, value) = action(&fx.app, &cookie, "hymt3", "start", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let pid = value["pid"].as_u64().unwrap();
    for _ in 0..40 {
        let status = modules(&fx.app, &cookie).await;
        if module(&status, "hymt3")["state"] == "failed" {
            assert!(!pid_alive(pid));
            assert!(!port_open(fx.hymt3_port));
            fx.state.supervisor.shutdown().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("proses yang mati sendiri tetap mengaku siap");
}

#[tokio::test]
async fn ignore_sigterm_kills_owned_process_group() {
    if !python_ok() {
        return;
    }
    let fx = fixture("ignore-term-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    let (status, value) = action(&fx.app, &cookie, "hymt3", "start", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let pid = value["pid"].as_u64().unwrap();
    let child_pid: u64 = std::fs::read_to_string(format!("{}.childpid", fx.hymt3_model.display())).unwrap().trim().parse().unwrap();
    assert!(pid_alive(pid) && pid_alive(child_pid));

    let app = fx.app.clone();
    let cookie2 = cookie.clone();
    let stopping = tokio::spawn(async move { action(&app, &cookie2, "hymt3", "stop", json!({})).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let during = modules(&fx.app, &cookie).await;
    assert_eq!(module(&during, "hymt3")["state"], "stopping", "stop gagal/slow tidak boleh mengaku Mati: {during}");
    assert!(pid_alive(pid) && port_open(fx.hymt3_port));
    let (overlap_status, _) = action(&fx.app, &cookie, "hymt3", "start", json!({})).await;
    assert_eq!(overlap_status, StatusCode::CONFLICT, "transisi tumpang tindih ditolak");
    let (status, value) = stopping.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["state"], "stopped");
    assert!(!pid_alive(pid), "induk harus ter-reap");
    assert!(!pid_alive(child_pid), "anak dalam grup harus ikut berhenti");
    assert!(!port_open(fx.hymt3_port) && !health_ok(fx.hymt3_port, "/health"));
    fx.state.supervisor.shutdown().await;
}

#[tokio::test]
async fn start_all_partial_failure_and_catalog_status_only() {
    if !python_ok() {
        return;
    }
    let fx = fixture("wrong-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    let (status, _, body) = send(&fx.app, authed("POST", "/api/modules/start-all", &cookie, Some(json!({})))).await;
    assert_eq!(status, StatusCode::OK);
    let response = as_json(&body);
    assert_eq!(module(&response, "whisper")["state"], "ready");
    assert_eq!(module(&response, "hymt3")["state"], "failed");
    assert_eq!(module(&response, "cloud")["state"], "ready");
    assert!(!port_open(fx.hymt3_port), "proses identitas salah milik supervisor harus dibersihkan");
    fx.state.supervisor.shutdown().await;

    // Katalog: NLLB belum siap lokal tidak dapat dimulai; Ollama/Libre/mock
    // hanya status. Supervisor mati tidak men-spawn apa pun.
    let fx = fixture("hy-mt3-fixture.gguf", |cfg| {
        cfg.supervisor.enabled = false;
        cfg.translation.provider = None;
        cfg.translation.url = None;
        cfg.translation.providers = vec![
            TranslationProviderConfig { id: "nllb".into(), url: Some("http://127.0.0.1:18082".into()), api_key: None, model: None, timeout_secs: 30, allow_remote: false, env_prefix: "GENVORA_TRANSLATION_NLLB".into() },
            TranslationProviderConfig { id: "ollama".into(), url: Some("http://127.0.0.1:18134".into()), api_key: None, model: Some("fixture".into()), timeout_secs: 30, allow_remote: false, env_prefix: "GENVORA_TRANSLATION_OLLAMA".into() },
            TranslationProviderConfig { id: "libretranslate".into(), url: Some("http://127.0.0.1:15000".into()), api_key: None, model: None, timeout_secs: 30, allow_remote: false, env_prefix: "GENVORA_TRANSLATION_LIBRETRANSLATE".into() },
        ];
    }).await;
    let statuses = fx.state.supervisor.statuses(&std::collections::HashMap::new()).await;
    assert!(!statuses.supervisor_active);
    for id in [ModuleId::Whisper, ModuleId::Nllb, ModuleId::Ollama, ModuleId::LibreTranslate, ModuleId::Cloud] {
        let item = statuses.modules.iter().find(|m| m.id == id.as_str()).unwrap();
        assert!(!item.can_start && !item.can_stop && !item.can_restart, "{id:?}: {item:?}");
        assert_ne!(item.state, ModuleState::Ready);
    }
    assert!(!port_open(fx.whisper_port) && !port_open(fx.cloud_port));
}

#[tokio::test]
async fn hymt3_loading_503_phase_waits_for_same_process() {
    if !python_ok() {
        return;
    }
    // Regresi kasus nyata Akbar: llama-server menjawab 503 pada /health dan
    // /v1/models selama model dimuat (2,5 detik di fixture ini). Supervisor
    // harus menunggu proses yang sama sampai siap, bukan menolak identitas
    // lalu membunuhnya.
    let fx = fixture("loading-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    let app = fx.app.clone();
    let cookie2 = cookie.clone();
    let started = std::time::Instant::now();
    let start = tokio::spawn(async move { action(&app, &cookie2, "hymt3", "start", json!({})).await });
    tokio::time::sleep(Duration::from_millis(700)).await;
    let during = modules(&fx.app, &cookie).await;
    assert_eq!(module(&during, "hymt3")["state"], "starting", "{during}");
    assert_eq!(module(&during, "hymt3")["ready"], false);
    let pid_during = module(&during, "hymt3")["pid"].as_u64().unwrap();
    assert!(pid_alive(pid_during), "proses yang masih memuat model tidak boleh dibunuh");
    assert!(port_open(fx.hymt3_port));
    assert!(!health_ok(fx.hymt3_port, "/health"), "health masih 503 selama loading");

    let (status, value) = start.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(started.elapsed() >= Duration::from_millis(2000), "start harus menunggu fase loading selesai");
    assert_eq!(value["state"], "ready");
    assert_eq!(value["pid"].as_u64().unwrap(), pid_during, "proses yang sama menjadi siap tanpa restart");
    assert!(pid_alive(pid_during));
    assert!(health_ok(fx.hymt3_port, "/health") && health_ok(fx.hymt3_port, "/v1/models"));
    fx.state.supervisor.shutdown().await;
    assert!(!port_open(fx.hymt3_port));
}

#[tokio::test]
async fn hymt3_wrong_alias_after_loading_still_fails() {
    if !python_ok() {
        return;
    }
    // Fase loading ditoleransi, tetapi alias salah sesudah daftar model 200
    // tetap identitas salah: start gagal dan proses milik supervisor
    // dibersihkan sampai port terbukti mati.
    let fx = fixture("loading-wrong-fixture.gguf", |_| {}).await;
    let cookie = login(&fx.app).await;
    let (status, value) = action(&fx.app, &cookie, "hymt3", "start", json!({})).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{value}");
    let after = modules(&fx.app, &cookie).await;
    assert_eq!(module(&after, "hymt3")["state"], "failed", "{after}");
    assert!(module(&after, "hymt3")["pid"].is_null());
    assert!(!port_open(fx.hymt3_port), "proses identitas salah harus dibersihkan");
    assert!(!health_ok(fx.hymt3_port, "/health"));
    fx.state.supervisor.shutdown().await;
}
