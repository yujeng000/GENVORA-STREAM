#![allow(dead_code)]
use axum::{
    body::Body,
    http::{header, HeaderMap, Request, StatusCode},
    Router,
};
use genvora_core::{build_app, config::Config};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, process::Command, time::Duration};
use tower::ServiceExt;
use uuid::Uuid;

pub struct Env {
    pub app: Router,
    pub dir: PathBuf,
}
impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub async fn env() -> Env {
    env_with(|_| {}).await
}

pub async fn env_with(f: impl FnOnce(&mut Config)) -> Env {
    env_at(std::env::temp_dir().join(format!("genvora-test-{}", Uuid::new_v4())), f).await
}

pub async fn env_at(dir: PathBuf, f: impl FnOnce(&mut Config)) -> Env {
    let mut cfg = Config::local(dir.join("storage"));
    cfg.max_upload_bytes = 20 * 1024 * 1024;
    f(&mut cfg);
    Env { app: build_app(cfg).await.unwrap(), dir }
}

pub fn ffmpeg_ok() -> bool {
    Command::new("ffmpeg").arg("-version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Membuat video uji 1 detik dengan argumen codec/container yang diberikan.
pub fn make_video(dir: &Path, name: &str, codec_args: &[&str]) -> Vec<u8> {
    std::fs::create_dir_all(dir).unwrap();
    let out = dir.join(name);
    let ok = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc=size=160x120:rate=10:duration=1", "-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
        .args(codec_args)
        .args(["-shortest"])
        .arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "ffmpeg gagal membuat {name} dengan {codec_args:?}");
    std::fs::read(&out).unwrap()
}

pub fn mp4(dir: &Path) -> Vec<u8> {
    make_video(dir, "sample.mp4", &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
}

pub fn multipart(filename: &str, data: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----genvoratest";
    let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub async fn send(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let res = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

pub fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

pub fn json_req(method: &str, uri: &str, v: Value) -> Request<Body> {
    Request::builder().method(method).uri(uri).header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap()
}

pub fn as_json(b: &[u8]) -> Value {
    serde_json::from_slice(b).unwrap_or(Value::Null)
}

pub async fn upload(app: &Router, name: &str, data: &[u8]) -> (StatusCode, Value) {
    let (ct, body) = multipart(name, data);
    let req = Request::post("/api/uploads").header(header::CONTENT_TYPE, ct).body(Body::from(body)).unwrap();
    let (s, _, b) = send(app, req).await;
    (s, as_json(&b))
}

/// Menunggu job selesai (succeeded/failed/cancelled), maksimal 60 detik.
pub async fn wait_job(app: &Router, media_id: &str) -> Value {
    for _ in 0..240 {
        let (_, _, b) = send(app, get("/api/jobs")).await;
        let jobs = as_json(&b);
        if let Some(j) = jobs["items"].as_array().and_then(|a| a.iter().find(|j| j["media_id"] == media_id)) {
            if matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled")) {
                return j.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("job tidak selesai dalam 60 detik");
}

pub fn settings(t: bool, d: bool, mode: &str, lang: &str) -> Value {
    json!({"translation_enabled": t, "dubbing_enabled": d, "subtitle_mode": mode, "target_language": lang})
}

/// Video uji dengan durasi `secs` (kecil: 64x48, 5 fps). `with_audio=false` untuk video tanpa suara.
pub fn make_clip(dir: &Path, name: &str, secs: u32, with_audio: bool) -> Vec<u8> {
    std::fs::create_dir_all(dir).unwrap();
    let out = dir.join(name);
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-v", "error", "-f", "lavfi", "-i"]).arg(format!("testsrc=size=64x48:rate=5:duration={secs}"));
    if with_audio {
        cmd.args(["-f", "lavfi", "-i"]).arg(format!("sine=frequency=330:duration={secs}")).args(["-c:a", "aac", "-shortest"]);
    }
    let ok = cmd.args(["-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&out).status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "ffmpeg gagal membuat {name}");
    std::fs::read(&out).unwrap()
}

pub fn python_ok() -> bool {
    Command::new("python3").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Worker Python sungguhan dalam mode --fake; dimatikan otomatis saat di-drop.
pub struct Engine {
    child: std::process::Child,
    pub port: u16,
}
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Engine {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

pub async fn start_engine(audio_root: &Path, delay: f64) -> Engine {
    let port = free_port();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../engines/whisper/server.py");
    let child = Command::new("python3")
        .args([script, "--fake", "--port", &port.to_string(), "--fake-delay", &delay.to_string(), "--audio-root"])
        .arg(audio_root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("python3 tidak dapat dijalankan");
    for _ in 0..50 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Engine { child, port };
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("mesin tidak siap");
}

/// Env dengan mesin Python fake yang audio-root-nya cocok dengan storage backend.
pub async fn env_engine(delay: f64, f: impl FnOnce(&mut Config)) -> (Env, Engine) {
    let dir = std::env::temp_dir().join(format!("genvora-test-{}", Uuid::new_v4()));
    let engine = start_engine(&dir.join("storage/audio"), delay).await;
    let url = engine.url();
    let env = env_at(dir, move |c| {
        c.engine_url = Some(url);
        f(c);
    })
    .await;
    (env, engine)
}

/// Menunggu job tertentu mencapai predikat (maks 60 dtk) dan mengembalikannya.
pub async fn wait_until(app: &Router, media_id: &str, pred: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..240 {
        let (_, _, b) = send(app, get("/api/jobs")).await;
        if let Some(j) = as_json(&b)["items"].as_array().and_then(|a| a.iter().find(|j| j["media_id"] == media_id)) {
            if pred(j) {
                return j.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("kondisi job tidak tercapai dalam 60 detik");
}

/// Seperti `env_engine`, tetapi dengan provider terjemahan yang disuntikkan (None = ikuti konfigurasi).
pub async fn env_translation(
    provider: Option<std::sync::Arc<dyn genvora_core::translation::TranslationProvider>>,
    f: impl FnOnce(&mut Config),
) -> (Env, Engine) {
    let dir = std::env::temp_dir().join(format!("genvora-test-{}", Uuid::new_v4()));
    let engine = start_engine(&dir.join("storage/audio"), 0.0).await;
    let mut cfg = Config::local(dir.join("storage"));
    cfg.max_upload_bytes = 20 * 1024 * 1024;
    cfg.engine_url = Some(engine.url());
    f(&mut cfg);
    let app = genvora_core::build_app_with(cfg, provider).await.unwrap();
    (Env { app, dir }, engine)
}

/// Seperti `env_translation`, ditambah provider TTS yang disuntikkan (v0.5; None = ikuti konfigurasi).
pub async fn env_providers(
    provider: Option<std::sync::Arc<dyn genvora_core::translation::TranslationProvider>>,
    tts: Option<std::sync::Arc<dyn genvora_core::tts::TtsProvider>>,
    f: impl FnOnce(&mut Config),
) -> (Env, Engine) {
    let dir = std::env::temp_dir().join(format!("genvora-test-{}", Uuid::new_v4()));
    let engine = start_engine(&dir.join("storage/audio"), 0.0).await;
    let mut cfg = Config::local(dir.join("storage"));
    cfg.max_upload_bytes = 20 * 1024 * 1024;
    cfg.engine_url = Some(engine.url());
    f(&mut cfg);
    let app = genvora_core::build_app_with_providers(cfg, provider, tts).await.unwrap();
    (Env { app, dir }, engine)
}
