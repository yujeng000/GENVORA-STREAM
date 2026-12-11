//! Integration test transkripsi: backend Rust <-> worker Python sungguhan (mode --fake) lewat HTTP.
mod common;
use axum::{body::Body, http::{header, Request, StatusCode}};
use common::*;
use serde_json::json;

fn post_json(uri: &str, v: serde_json::Value) -> Request<Body> {
    json_req("POST", uri, v)
}
fn del(uri: &str) -> Request<Body> {
    Request::delete(uri).body(Body::empty()).unwrap()
}
fn done(j: &serde_json::Value) -> bool {
    matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled"))
}
fn ready() -> bool {
    if !ffmpeg_ok() || !python_ok() {
        eprintln!("ffmpeg/python3 tidak ada, dilewati");
        return false;
    }
    true
}

#[tokio::test]
async fn full_pipeline_transcript_vtt_srt_delete_and_rerun() {
    if !ready() { return; }
    let (e, _engine) = env_engine(0.0, |_| {}).await;
    let video = make_clip(&e.dir.join("fx"), "a.mp4", 7, true);
    let (_, rec) = upload(&e.app, "Film Saya.mp4", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();

    // health melaporkan mesin siap
    let (_, _, b) = send(&e.app, get("/api/health")).await;
    let t = &as_json(&b)["features"]["transcription"];
    assert_eq!((t["available"].as_bool(), t["engine"].as_str()), (Some(true), Some("fake")), "{t}");

    let (s, _, b) = send(&e.app, post_json(&format!("/api/media/{id}/transcribe"), json!({}))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(as_json(&b)["kind"], "transcribe");
    let job = wait_until(&e.app, &id, done).await;
    assert_eq!(job["status"], "succeeded", "{job}");

    // ringkasan di metadata media + transkrip lengkap
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{id}"))).await;
    let m = as_json(&b);
    assert_eq!((m["transcript"]["language"].as_str(), m["transcript"]["segment_count"].as_u64()), (Some("en"), Some(3)));
    let (s, _, b) = send(&e.app, get(&format!("/api/media/{id}/transcript"))).await;
    assert_eq!(s, StatusCode::OK);
    let tr = as_json(&b);
    assert_eq!(tr["segments"].as_array().unwrap().len(), 3);
    assert_eq!(tr["segments"][0]["text"], "Segmen uji 1");

    // VTT untuk <track>, SRT untuk unduhan
    let (s, h, b) = send(&e.app, get(&format!("/api/media/{id}/transcript.vtt"))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/vtt"));
    assert!(String::from_utf8_lossy(&b).starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:03.000\nSegmen uji 1"));
    let (_, h, b) = send(&e.app, get(&format!("/api/media/{id}/transcript.srt"))).await;
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().contains("filename=\"Film_Saya.srt\""));
    assert!(String::from_utf8_lossy(&b).starts_with("1\n00:00:00,000 --> 00:00:03,000\nSegmen uji 1\n\n2\n"));

    // audio sementara dibersihkan; file asli utuh
    assert!(!e.dir.join("storage/audio").join(&id).exists());
    assert_eq!(std::fs::read(e.dir.join("storage/uploads").join(&id).join("original.mp4")).unwrap(), video);

    // sudah ada -> 409; hapus -> bisa dibuat ulang dengan bahasa lain
    let (s, _, _) = send(&e.app, post_json(&format!("/api/media/{id}/transcribe"), json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/transcript"))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/transcript"))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/transcript.vtt"))).await.0, StatusCode::NOT_FOUND);
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{id}"))).await;
    assert!(as_json(&b)["transcript"].is_null());

    let (s, _, _) = send(&e.app, post_json(&format!("/api/media/{id}/transcribe"), json!({"language": "id"}))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(wait_until(&e.app, &id, |j| j["status"] == "succeeded" && j["params"]["language"] == "id").await["status"], "succeeded");
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{id}/transcript"))).await;
    assert_eq!(as_json(&b)["language"], "id", "bahasa dari parameter job harus sampai ke mesin");

    // menghapus media membersihkan transkripnya
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}"))).await.0, StatusCode::NO_CONTENT);
    assert!(!e.dir.join("storage/subtitles").join(&id).exists());
}

#[tokio::test]
async fn request_validation() {
    if !ready() { return; }
    let (e, _engine) = env_engine(0.0, |_| {}).await;
    let (_, rec) = upload(&e.app, "a.mp4", &make_clip(&e.dir.join("fx"), "a.mp4", 2, true)).await;
    let id = rec["id"].as_str().unwrap();
    let (s, _, _) = send(&e.app, post_json(&format!("/api/media/{id}/transcribe"), json!({"language": "../etc"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = send(&e.app, post_json("/api/media/00000000-0000-0000-0000-000000000000/transcribe", json!({}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = send(&e.app, post_json("/api/media/bukan-uuid/transcribe", json!({}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/transcript"))).await.0, StatusCode::NOT_FOUND);

    // video tanpa audio ditolak sejak awal
    let (_, silent) = upload(&e.app, "senyap.mp4", &make_clip(&e.dir.join("fx"), "s.mp4", 2, false)).await;
    let (s, _, b) = send(&e.app, post_json(&format!("/api/media/{}/transcribe", silent["id"].as_str().unwrap()), json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{}", String::from_utf8_lossy(&b));
}

#[tokio::test]
async fn not_configured_means_501_and_health_explains() {
    if !ffmpeg_ok() { return; }
    let e = env().await; // engine_url = None
    let (_, rec) = upload(&e.app, "a.mp4", &make_clip(&e.dir.join("fx"), "a.mp4", 1, true)).await;
    let (s, _, b) = send(&e.app, post_json(&format!("/api/media/{}/transcribe", rec["id"].as_str().unwrap()), json!({}))).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(as_json(&b)["error"]["code"], "feature_disabled");
    let (_, _, b) = send(&e.app, get("/api/health")).await;
    let t = &as_json(&b)["features"]["transcription"];
    assert_eq!((t["configured"].as_bool(), t["available"].as_bool()), (Some(false), Some(false)));
}

#[tokio::test]
async fn engine_down_fails_job_with_actionable_message() {
    if !ffmpeg_ok() { return; }
    let dead = free_port();
    let e = env_with(|c| c.engine_url = Some(format!("http://127.0.0.1:{dead}"))).await;
    let (_, rec) = upload(&e.app, "a.mp4", &make_clip(&e.dir.join("fx"), "a.mp4", 1, true)).await;
    let id = rec["id"].as_str().unwrap().to_string();
    let (_, _, b) = send(&e.app, get("/api/health")).await;
    let t = &as_json(&b)["features"]["transcription"];
    assert_eq!((t["configured"].as_bool(), t["available"].as_bool()), (Some(true), Some(false)));

    send(&e.app, post_json(&format!("/api/media/{id}/transcribe"), json!({}))).await;
    let job = wait_until(&e.app, &id, done).await;
    assert_eq!(job["status"], "failed");
    assert!(job["error"].as_str().unwrap().contains("tidak berjalan"), "{job}");
    assert!(!e.dir.join("storage/audio").join(&id).exists(), "audio sementara harus dibersihkan walau gagal");
}

#[tokio::test]
async fn mismatched_audio_root_is_detected() {
    if !ready() { return; }
    let other = std::env::temp_dir().join(format!("genvora-other-{}", uuid::Uuid::new_v4()));
    let engine = start_engine(&other, 0.0).await; // audio-root berbeda dari storage backend
    let url = engine.url();
    let e = env_with(move |c| c.engine_url = Some(url)).await;
    let (_, _, b) = send(&e.app, get("/api/health")).await;
    let t = &as_json(&b)["features"]["transcription"];
    assert_eq!(t["available"], false);
    assert!(t["reason"].as_str().unwrap().contains("berbeda"), "{t}");

    let (_, rec) = upload(&e.app, "a.mp4", &make_clip(&e.dir.join("fx"), "a.mp4", 1, true)).await;
    let id = rec["id"].as_str().unwrap().to_string();
    send(&e.app, post_json(&format!("/api/media/{id}/transcribe"), json!({}))).await;
    let job = wait_until(&e.app, &id, done).await;
    assert_eq!(job["status"], "failed");
    assert!(job["error"].as_str().unwrap().contains("Folder audio"), "{job}");
    let _ = std::fs::remove_dir_all(other);
}

#[tokio::test]
async fn cancel_midway_stops_engine_and_frees_it_for_next_job() {
    if !ready() { return; }
    let (e, _engine) = env_engine(0.4, |_| {}).await; // 30 dtk audio = 10 segmen x 0,4 dtk
    let (_, long) = upload(&e.app, "panjang.mp4", &make_clip(&e.dir.join("fx"), "l.mp4", 30, true)).await;
    let lid = long["id"].as_str().unwrap().to_string();
    let (_, _, b) = send(&e.app, post_json(&format!("/api/media/{lid}/transcribe"), json!({}))).await;
    let job_id = as_json(&b)["id"].as_str().unwrap().to_string();

    wait_until(&e.app, &lid, |j| j["status"] == "running" && j["progress"].as_f64().unwrap_or(0.0) > 0.2).await;
    let (s, _, _) = send(&e.app, Request::post(format!("/api/jobs/{job_id}/cancel")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    let j = wait_until(&e.app, &lid, done).await;
    assert_eq!(j["status"], "cancelled", "{j}");
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{lid}"))).await;
    assert!(as_json(&b)["transcript"].is_null(), "pembatalan tidak boleh meninggalkan transkrip sebagian");
    assert!(!e.dir.join("storage/audio").join(&lid).exists());

    // mesin dan gerbang bebas lagi: video lain selesai normal
    let (_, short) = upload(&e.app, "pendek.mp4", &make_clip(&e.dir.join("fx"), "p.mp4", 2, true)).await;
    let sid = short["id"].as_str().unwrap().to_string();
    send(&e.app, post_json(&format!("/api/media/{sid}/transcribe"), json!({}))).await;
    assert_eq!(wait_until(&e.app, &sid, done).await["status"], "succeeded");
}

#[tokio::test]
async fn auto_transcribe_respects_subtitle_setting() {
    if !ready() { return; }
    let (e, _engine) = env_engine(0.0, |c| c.auto_transcribe = true).await;
    let (_, rec) = upload(&e.app, "otomatis.mp4", &make_clip(&e.dir.join("fx"), "o.mp4", 2, true)).await;
    let id = rec["id"].as_str().unwrap().to_string();
    assert_eq!(wait_until(&e.app, &id, done).await["status"], "succeeded", "job dibuat otomatis tanpa POST");

    // subtitle dimatikan pengguna -> tidak ada job otomatis
    send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "off", "id"))).await;
    let (_, rec2) = upload(&e.app, "tanpa.mp4", &make_clip(&e.dir.join("fx"), "t.mp4", 2, true)).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().iter().all(|j| j["media_id"] != rec2["id"]));
}
