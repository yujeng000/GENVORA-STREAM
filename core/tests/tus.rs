mod common;
use axum::{body::Body, http::{Request, StatusCode}, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use common::*;

fn tus(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder().method(method).uri(uri).header("tus-resumable", "1.0.0")
}

async fn create(app: &Router, length: usize, name: &str) -> (StatusCode, String) {
    let req = tus("POST", "/api/tus").header("upload-length", length.to_string()).header("upload-metadata", format!("filename {}", STANDARD.encode(name))).body(Body::empty()).unwrap();
    let (s, h, _) = send(app, req).await;
    (s, h.get("location").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default())
}

async fn patch(app: &Router, loc: &str, offset: usize, data: &[u8]) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let req = tus("PATCH", loc).header("content-type", "application/offset+octet-stream").header("upload-offset", offset.to_string()).body(Body::from(data.to_vec())).unwrap();
    send(app, req).await
}

async fn head_offset(app: &Router, loc: &str) -> (StatusCode, Option<usize>) {
    let (s, h, _) = send(app, tus("HEAD", loc).body(Body::empty()).unwrap()).await;
    (s, h.get("upload-offset").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()))
}

#[tokio::test]
async fn options_advertises_capabilities() {
    let e = env().await;
    let (s, h, _) = send(&e.app, Request::builder().method("OPTIONS").uri("/api/tus").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(h["tus-version"], "1.0.0");
    assert!(h["tus-extension"].to_str().unwrap().contains("creation"));
    assert_eq!(h["tus-max-size"].to_str().unwrap(), (20 * 1024 * 1024).to_string());
}

#[tokio::test]
async fn resumable_upload_survives_interruption_and_produces_identical_media() {
    if !ffmpeg_ok() { return eprintln!("ffmpeg tidak ada, dilewati"); }
    let e = env().await;
    let video = mp4(&e.dir.join("fx"));
    let (s, loc) = create(&e.app, video.len(), "resumable.mp4").await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(loc.starts_with("/api/tus/"));
    assert_eq!(head_offset(&e.app, &loc).await, (StatusCode::OK, Some(0)));

    // potongan pertama, lalu "koneksi putus": klien menanyakan offset sebelum lanjut
    let cut = video.len() / 3;
    let (s, h, _) = patch(&e.app, &loc, 0, &video[..cut]).await;
    assert_eq!((s, h["upload-offset"].to_str().unwrap()), (StatusCode::NO_CONTENT, cut.to_string().as_str()));
    assert_eq!(head_offset(&e.app, &loc).await.1, Some(cut));

    // offset salah ditolak (409), jangan merusak data
    let (s, _, _) = patch(&e.app, &loc, cut + 5, &video[cut..]).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(head_offset(&e.app, &loc).await.1, Some(cut));

    // lanjutkan sisanya -> media jadi
    let (s, h, _) = patch(&e.app, &loc, cut, &video[cut..]).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let media_id = h["x-genvora-media-id"].to_str().unwrap().to_string();
    let stored = std::fs::read(e.dir.join("storage/uploads").join(&media_id).join("original.mp4")).unwrap();
    assert_eq!(stored, video, "hasil upload resumable harus identik");

    // HEAD setelah selesai tetap memberi id media (klien yang reload tidak kehilangan hasil)
    let (_, h, _) = send(&e.app, tus("HEAD", &loc).body(Body::empty()).unwrap()).await;
    assert_eq!(h["x-genvora-media-id"].to_str().unwrap(), media_id);
    let (s, _, _) = patch(&e.app, &loc, video.len(), b"x").await;
    assert_eq!(s, StatusCode::CONFLICT, "upload selesai tidak bisa ditimpa");

    let (s, _, b) = send(&e.app, get(&format!("/api/media/{media_id}"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["display_name"], "resumable.mp4");
}

#[tokio::test]
async fn protocol_errors() {
    let e = env().await;
    // tanpa Tus-Resumable
    let (s, _, _) = send(&e.app, Request::post("/api/tus").header("upload-length", "10").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::PRECONDITION_FAILED);
    // melebihi batas
    assert_eq!(create(&e.app, 21 * 1024 * 1024, "x.mp4").await.0, StatusCode::PAYLOAD_TOO_LARGE);
    // ukuran 0
    assert_eq!(create(&e.app, 0, "x.mp4").await.0, StatusCode::BAD_REQUEST);

    let (_, loc) = create(&e.app, 10, "x.mp4").await;
    // content-type salah
    let req = tus("PATCH", &loc).header("content-type", "text/plain").header("upload-offset", "0").body(Body::from("12345")).unwrap();
    assert_eq!(send(&e.app, req).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // data melebihi Upload-Length -> ditolak dan tidak ada yang tersimpan
    let (s, _, _) = patch(&e.app, &loc, 0, &[0u8; 11]).await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(head_offset(&e.app, &loc).await.1, Some(0));
    // id bukan UUID
    assert_eq!(head_offset(&e.app, "/api/tus/../../etc").await.0, StatusCode::NOT_FOUND);
    // terminate
    let (s, _, _) = send(&e.app, tus("DELETE", &loc).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(head_offset(&e.app, &loc).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn non_video_via_tus_is_rejected_and_cleaned_up() {
    if !ffmpeg_ok() { return; }
    let e = env().await;
    let data = b"bukan video sama sekali, hanya teks";
    let (_, loc) = create(&e.app, data.len(), "palsu.mp4").await;
    let (s, _, _) = patch(&e.app, &loc, 0, data).await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(head_offset(&e.app, &loc).await.0, StatusCode::NOT_FOUND);
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn active_session_cap_rejects_the_33rd_and_frees_on_terminate() {
    let e = env().await;
    let mut locs = Vec::new();
    for _ in 0..32 {
        let (s, loc) = create(&e.app, 10, "v.mp4").await;
        assert_eq!(s, StatusCode::CREATED);
        locs.push(loc);
    }
    let (s, _) = create(&e.app, 10, "v.mp4").await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "sesi aktif ke-33 ditolak");
    let (s, _, _) = send(&e.app, tus("DELETE", &locs[0]).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = create(&e.app, 10, "v.mp4").await;
    assert_eq!(s, StatusCode::CREATED, "slot bebas setelah dibatalkan");
}
