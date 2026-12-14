mod common;
use axum::http::StatusCode;
use common::*;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

fn fake_ytdlp(dir: &std::path::Path, body: &str) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("fake-yt-dlp");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().to_string()
}

#[tokio::test]
async fn resolve_is_disabled_by_default() {
    let e = env().await;
    let (s, _, b) = send(&e.app, json_req("POST", "/api/sources/resolve", json!({"url": "https://93.184.216.34/v"}))).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(as_json(&b)["error"]["code"], "feature_disabled");
}

#[tokio::test]
async fn resolve_uses_ytdlp_and_still_blocks_private_targets() {
    let dir = std::env::temp_dir().join(format!("genvora-yt-{}", uuid::Uuid::new_v4()));
    let bin = fake_ytdlp(&dir, r#"echo '{"title":"Contoh","duration":42,"formats":[{"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"mp4a","height":720,"url":"https://93.184.216.34/v720.mp4"}]}'"#);
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;

    let (s, _, b) = send(&e.app, json_req("POST", "/api/sources/resolve", json!({"url": "https://93.184.216.34/watch?v=1"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let v = as_json(&b);
    assert_eq!((v["stream_url"].as_str(), v["kind"].as_str(), v["title"].as_str()), (Some("https://93.184.216.34/v720.mp4"), Some("direct"), Some("Contoh")));

    // SSRF: target privat ditolak SEBELUM yt-dlp dijalankan
    let (s, _, _) = send(&e.app, json_req("POST", "/api/sources/resolve", json!({"url": "http://169.254.169.254/latest"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn resolve_reports_ytdlp_failure_cleanly() {
    let dir = std::env::temp_dir().join(format!("genvora-yt-{}", uuid::Uuid::new_v4()));
    let bin = fake_ytdlp(&dir, "echo 'ERROR: Unsupported URL' >&2; exit 1");
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let (s, _, b) = send(&e.app, json_req("POST", "/api/sources/resolve", json!({"url": "https://93.184.216.34/x"}))).await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(!String::from_utf8_lossy(&b).contains("Unsupported URL"), "detail mentah yt-dlp tidak boleh bocor");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn resolve_rejects_private_stream_url_from_ytdlp() {
    let dir = std::env::temp_dir().join(format!("genvora-yt-{}", uuid::Uuid::new_v4()));
    // URL awal publik, tetapi stream hasil ekstraksi menunjuk ke loopback: harus ditolak.
    let bin = fake_ytdlp(&dir, r#"echo '{"title":"X","formats":[{"protocol":"https","ext":"mp4","vcodec":"avc1","acodec":"mp4a","height":720,"url":"http://127.0.0.1:8080/internal.mp4"}]}'"#);
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let (s, _, b) = send(&e.app, json_req("POST", "/api/sources/resolve", json!({"url": "https://93.184.216.34/watch?v=1"}))).await;
    assert_ne!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert!(!String::from_utf8_lossy(&b).contains("internal.mp4"));
    let _ = std::fs::remove_dir_all(dir);
}
