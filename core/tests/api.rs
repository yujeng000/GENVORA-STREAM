//! Integration test: alur HTTP dasar (media, saklar, validasi). Tanpa membuka port.
mod common;
use axum::{body::Body, http::{header, Request, StatusCode}};
use common::*;
use serde_json::json;

#[tokio::test]
async fn health_is_ok_and_reports_features() {
    let e = env().await;
    let (s, _, b) = send(&e.app, get("/api/health")).await;
    assert_eq!(s, StatusCode::OK);
    let v = as_json(&b);
    assert_eq!(v["status"], "ok");
    assert_eq!(v["features"]["ytdlp"], false);
    assert_eq!(v["features"]["auth_required"], false);
}

#[tokio::test]
async fn translation_and_dubbing_toggles_persist_and_cascade() {
    let e = env().await;
    let (_, _, b) = send(&e.app, get("/api/settings")).await;
    assert_eq!(as_json(&b)["effective"]["playback_mode"], "subtitled");

    let (s, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(true, true, "both", "id"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["effective"]["playback_mode"], "dubbed");

    let (_, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(false, true, "both", "id"))).await;
    let v = as_json(&b);
    assert_eq!(v["options"]["dubbing_enabled"], true);
    assert_eq!(v["effective"]["dubbing_enabled"], false);
    assert_eq!(v["effective"]["playback_mode"], "original");

    let (_, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "off", "../x"))).await;
    assert_eq!(as_json(&b)["options"]["target_language"], "id");

    let (s, _, _) = send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "bogus", "id"))).await;
    assert!(s.is_client_error());
}

#[tokio::test]
async fn upload_probe_stream_range_delete_and_original_untouched() {
    if !ffmpeg_ok() { return eprintln!("ffmpeg tidak ada, dilewati"); }
    let e = env().await;
    let video = mp4(&e.dir.join("fx"));

    let (s, rec) = upload(&e.app, "../../evil name.mp4", &video).await;
    assert_eq!(s, StatusCode::CREATED, "{rec}");
    assert_eq!(rec["display_name"], "evil name.mp4");
    assert_eq!(rec["file_name"], "original.mp4");
    assert_eq!(rec["browser_playable"], true);
    assert_eq!(rec["info"]["video"]["width"], 160);
    let id = rec["id"].as_str().unwrap().to_string();

    let stored = std::fs::read(e.dir.join("storage/uploads").join(&id).join("original.mp4")).unwrap();
    assert_eq!(stored, video, "file asli harus identik byte-per-byte");

    let (s, h, b) = send(&e.app, get(&format!("/api/media/{id}/stream"))).await;
    assert_eq!((s, b.len()), (StatusCode::OK, video.len()));
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let req = Request::get(format!("/api/media/{id}/stream")).header(header::RANGE, "bytes=0-99").body(Body::empty()).unwrap();
    let (s, h, b) = send(&e.app, req).await;
    assert_eq!((s, b.len()), (StatusCode::PARTIAL_CONTENT, 100));
    assert!(h.contains_key(header::CONTENT_RANGE));

    // video yang sudah bisa diputar tidak membuat job konversi, dan /prepare ditolak
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
    let (s, _, _) = send(&e.app, Request::post(format!("/api/media/{id}/prepare")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = send(&e.app, get(&format!("/api/media/{id}/stream"))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rejects_non_video_and_oversized_uploads() {
    if !ffmpeg_ok() { return; }
    let e = env().await;
    let (s, v) = upload(&e.app, "fake.mp4", b"ini bukan video, hanya teks biasa").await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{v}");
    assert_eq!(std::fs::read_dir(e.dir.join("storage/temp")).unwrap().count(), 0);

    let (s, _) = upload(&e.app, "big.mp4", &vec![0u8; 22 * 1024 * 1024]).await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn ids_must_be_uuid_and_source_validation_blocks_ssrf() {
    let e = env().await;
    let (s, _, _) = send(&e.app, get("/api/media/..%2F..%2Fetc/stream")).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "http://169.254.169.254/latest"}))).await;
    assert_eq!(as_json(&b)["ok"], false);
    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "http://127.0.0.1:9/a.mp4"}))).await;
    assert_eq!(as_json(&b)["ok"], false, "loopback harus diblokir secara default");
    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "https://93.184.216.34/a.m3u8"}))).await;
    assert_eq!((as_json(&b)["ok"].as_bool(), as_json(&b)["kind"].as_str()), (Some(true), Some("hls")));
}

#[tokio::test]
async fn dev_flag_allows_loopback_urls() {
    let e = env_with(|c| c.allow_private_urls = true).await;
    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "http://127.0.0.1:9000/a.mp4"}))).await;
    assert_eq!(as_json(&b)["ok"], true);
}

/// Menjaga kontrak: setiap rute yang dipasang harus terdokumentasi di OpenAPI.
#[tokio::test]
async fn openapi_documents_every_route() {
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/contracts/openapi.yaml")).unwrap();
    for path in [
        "/api/health", "/api/auth/login", "/api/auth/logout", "/api/auth/me", "/api/settings", "/api/sources/validate",
        "/api/sources/resolve", "/api/sources/import", "/api/uploads", "/api/tus", "/api/tus/{id}", "/api/media", "/api/media/{id}",
        "/api/media/{id}/stream", "/api/media/{id}/prepare", "/api/media/{id}/transcribe", "/api/media/{id}/transcript",
        "/api/media/{id}/transcript.vtt", "/api/media/{id}/transcript.srt", "/api/jobs", "/api/jobs/{id}", "/api/jobs/{id}/cancel",
        "/api/jobs/{id}/retry", "/api/events", "/api/relay", "/api/relay/{id}/x",
        "/api/media/{id}/settings", "/api/media/{id}/translate", "/api/media/{id}/translation",
        "/api/media/{id}/subtitle.vtt", "/api/media/{id}/subtitle.srt", "/api/translation",
        "/api/media/{id}/dub", "/api/media/{id}/dubbing", "/api/media/{id}/dubbing/audio", "/api/tts",
    ] {
        assert!(spec.contains(&format!("\n  {path}:")), "OpenAPI belum mendokumentasikan {path}");
    }
}
