//! Integration test potong video offline v0.15.0.
mod common;
use axum::{body::Body, http::{header, Request, StatusCode}, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use common::*;
use genvora_core::translation::{mock::MockProvider, TranslationProvider};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

fn done(j: &Value) -> bool {
    matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled"))
}

async fn jobs(e: &Env) -> Vec<Value> {
    let (_, _, b) = send(&e.app, get("/api/jobs?limit=500")).await;
    as_json(&b)["items"].as_array().cloned().unwrap_or_default()
}

async fn wait_job_id(e: &Env, id: &str) -> Value {
    for _ in 0..240 {
        if let Some(j) = jobs(e).await.into_iter().find(|j| j["id"] == id) {
            if done(&j) {
                return j;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("job {id} tidak selesai");
}

async fn media_items(e: &Env) -> Vec<Value> {
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    as_json(&b)["items"].as_array().cloned().unwrap_or_default()
}

async fn post_trim(e: &Env, id: &str, body: Value) -> (StatusCode, Value) {
    let (s, _, b) = send(&e.app, json_req("POST", &format!("/api/media/{id}/trim"), body)).await;
    (s, as_json(&b))
}

#[tokio::test]
async fn trim_only_reencodes_exact_range_and_deletes_source_after_commit() {
    if !ffmpeg_ok() {
        return eprintln!("ffmpeg tidak ada, dilewati");
    }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "panjang.mp4", 6, true);
    let (s, rec) = upload(&e.app, "panjang.mp4", &video).await;
    assert_eq!(s, StatusCode::CREATED, "{rec}");
    let source_id = rec["id"].as_str().unwrap().to_string();

    let (s, job) = post_trim(&e, &source_id, json!({"start_ms":2000,"end_ms":5000,"mode":"trim_only","keep_original":false})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{job}");
    assert_eq!(job["kind"], "trim_video");
    let job = wait_job_id(&e, job["id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "succeeded", "{job}");

    assert_eq!(send(&e.app, get(&format!("/api/media/{source_id}"))).await.0, StatusCode::NOT_FOUND, "sumber dihapus sesudah potongan sah");
    let items = media_items(&e).await;
    assert_eq!(items.len(), 1, "{items:?}");
    let clip = &items[0];
    assert_eq!(clip["clip"]["start_ms"], 2000);
    assert_eq!(clip["clip"]["end_ms"], 5000);
    assert_eq!(clip["clip"]["source_media_id"], Value::Null);
    assert_eq!(clip["clip"]["source_kept"], false);
    assert!(clip["display_name"].as_str().unwrap().contains("(0:02–0:05)"), "{clip}");
    let duration = clip["info"]["duration_secs"].as_f64().unwrap();
    assert!((duration - 3.0).abs() < 0.6, "durasi potongan {duration}");
    assert_eq!(clip["info"]["video"]["codec"], "h264");
    assert_eq!(clip["info"]["audio"][0]["codec"], "aac");
    assert_eq!(clip["browser_playable"], true);

    let clip_id = clip["id"].as_str().unwrap();
    let (s, h, b) = send(&e.app, get(&format!("/api/media/{clip_id}/thumbnail"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CONTENT_TYPE], "image/jpeg");
    assert!(b.starts_with(&[0xFF, 0xD8, 0xFF]));
    let req = Request::get(format!("/api/media/{clip_id}/stream")).header(header::RANGE, "bytes=0-99").body(Body::empty()).unwrap();
    let (s, _, b) = send(&e.app, req).await;
    assert_eq!((s, b.len()), (StatusCode::PARTIAL_CONTENT, 100));

    let (_, _, b) = send(&e.app, get("/api/dashboard/stats?days=30")).await;
    let stats = as_json(&b);
    assert!(stats["by_kind"].as_array().unwrap().iter().any(|k| k["kind"] == "trim_video" && k["total"] == 1), "{stats}");
    assert_eq!(stats["daily"].as_array().unwrap().iter().map(|d| d["trim_video"].as_u64().unwrap()).sum::<u64>(), 1);
}

#[tokio::test]
async fn invalid_range_and_no_audio_transcription_keep_source() {
    if !ffmpeg_ok() {
        return;
    }
    let e = env().await;
    let silent = make_clip(&e.dir.join("fx"), "senyap.mp4", 4, false);
    let (_, rec) = upload(&e.app, "senyap.mp4", &silent).await;
    let id = rec["id"].as_str().unwrap().to_string();

    for body in [
        json!({"start_ms":-1,"end_ms":2000,"mode":"trim_only"}),
        json!({"start_ms":2000,"end_ms":2000,"mode":"trim_only"}),
        json!({"start_ms":0,"end_ms":999,"mode":"trim_only"}),
        json!({"start_ms":0,"end_ms":9000,"mode":"trim_only"}),
        json!({"start_ms":0,"end_ms":2000,"mode":"trim_transcribe_translate","target_language":"../x"}),
    ] {
        assert_eq!(post_trim(&e, &id, body).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK);
    }
    let (s, v) = post_trim(&e, &id, json!({"start_ms":0,"end_ms":2000,"mode":"trim_transcribe"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK);

    let (s, job) = post_trim(&e, &id, json!({"start_ms":1000,"end_ms":3000,"mode":"trim_only","keep_original":false})).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(wait_job_id(&e, job["id"].as_str().unwrap()).await["status"], "succeeded");
    let items = media_items(&e).await;
    assert_eq!(items.len(), 1);
    assert!(items[0]["info"]["audio"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn active_trim_conflicts_and_guards_source() {
    if !ffmpeg_ok() {
        return;
    }
    // Tanpa worker job tetap queued sehingga guard dapat diuji deterministik.
    let e = env_with(|c| c.job_concurrency = 0).await;
    let video = make_clip(&e.dir.join("fx"), "antre.mp4", 5, true);
    let (_, rec) = upload(&e.app, "antre.mp4", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    let (s, job) = post_trim(&e, &id, json!({"start_ms":0,"end_ms":2000,"mode":"trim_only","keep_original":false})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{job}");
    let job_id = job["id"].as_str().unwrap().to_string();

    assert_eq!(post_trim(&e, &id, json!({"start_ms":1000,"end_ms":3000,"mode":"trim_only"})).await.0, StatusCode::CONFLICT, "rentang berbeda tidak diam-diam memakai job lama");
    assert_eq!(send(&e.app, Request::delete(format!("/api/media/{id}")).body(Body::empty()).unwrap()).await.0, StatusCode::CONFLICT);
    assert_eq!(send(&e.app, Request::post(format!("/api/media/{id}/prepare")).body(Body::empty()).unwrap()).await.0, StatusCode::CONFLICT);
    assert_eq!(send(&e.app, json_req("POST", &format!("/api/media/{id}/transcribe"), json!({}))).await.0, StatusCode::CONFLICT);

    // Batalkan & hapus job queued: sumber tetap ada.
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/jobs/{job_id}?expected_status=queued")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK);
    assert!(jobs(&e).await.iter().all(|j| j["id"] != job_id.as_str()));
}

#[tokio::test]
async fn failed_trim_keeps_source_and_retry_succeeds_without_duplicate() {
    if !ffmpeg_ok() {
        return;
    }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "retry.mp4", 5, true);
    let (_, rec) = upload(&e.app, "retry.mp4", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    let stored = e.dir.join("storage/uploads").join(&id).join("original.mp4");
    std::fs::write(&stored, b"bukan video").unwrap();

    let (s, job) = post_trim(&e, &id, json!({"start_ms":1000,"end_ms":3000,"mode":"trim_only","keep_original":false})).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let job_id = job["id"].as_str().unwrap().to_string();
    assert_eq!(wait_job_id(&e, &job_id).await["status"], "failed");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}"))).await.0, StatusCode::OK, "gagal encode mempertahankan sumber");
    assert_eq!(media_items(&e).await.len(), 1, "tidak ada potongan setengah jadi");

    std::fs::write(&stored, &video).unwrap();
    let (s, _, _) = send(&e.app, Request::post(format!("/api/jobs/{job_id}/retry")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(wait_job_id(&e, &job_id).await["status"], "succeeded");
    let items = media_items(&e).await;
    assert_eq!(items.len(), 1);
    assert!(items[0]["clip"].is_object());

    // Hapus riwayat job tidak menghapus potongan.
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/jobs/{job_id}?expected_status=succeeded")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(media_items(&e).await.len(), 1);
}

fn tus(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder().method(method).uri(uri).header("tus-resumable", "1.0.0")
}

fn trim_metadata(name: &str, start: i64, end: i64, mode: &str) -> String {
    [
        ("filename", name.to_string()),
        ("trim_start_ms", start.to_string()),
        ("trim_end_ms", end.to_string()),
        ("trim_mode", mode.to_string()),
        ("keep_original", "false".to_string()),
    ]
    .iter()
    .map(|(k, v)| format!("{k} {}", STANDARD.encode(v)))
    .collect::<Vec<_>>()
    .join(",")
}

async fn tus_trim_upload(app: &Router, video: &[u8], metadata: String) -> (String, axum::http::HeaderMap) {
    let req = tus("POST", "/api/tus").header("upload-length", video.len().to_string()).header("upload-metadata", metadata).body(Body::empty()).unwrap();
    let (s, h, b) = send(app, req).await;
    assert_eq!(s, StatusCode::CREATED, "{}", String::from_utf8_lossy(&b));
    let loc = h["location"].to_str().unwrap().to_string();
    let cut = video.len() / 2;
    let req = tus("PATCH", &loc).header("content-type", "application/offset+octet-stream").header("upload-offset", "0").body(Body::from(video[..cut].to_vec())).unwrap();
    assert_eq!(send(app, req).await.0, StatusCode::NO_CONTENT);
    let req = tus("PATCH", &loc).header("content-type", "application/offset+octet-stream").header("upload-offset", cut.to_string()).body(Body::from(video[cut..].to_vec())).unwrap();
    let (s, h, b) = send(app, req).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(&b));
    (loc, h)
}

#[tokio::test]
async fn tus_trim_upload_is_resumable_idempotent_and_clip_only() {
    if !ffmpeg_ok() {
        return;
    }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "tus-potong.mp4", 6, true);
    let (loc, h) = tus_trim_upload(&e.app, &video, trim_metadata("tus-potong.mp4", 2000, 5000, "trim_only")).await;
    let source_id = h["x-genvora-media-id"].to_str().unwrap().to_string();
    let job_id = h["x-genvora-trim-job-id"].to_str().unwrap().to_string();
    assert_eq!(wait_job_id(&e, &job_id).await["status"], "succeeded");
    assert_eq!(send(&e.app, get(&format!("/api/media/{source_id}"))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(media_items(&e).await.len(), 1);

    // HEAD berulang mengembalikan job yang sama, tidak membuat potongan ganda.
    for _ in 0..2 {
        let (_, h, _) = send(&e.app, tus("HEAD", &loc).body(Body::empty()).unwrap()).await;
        assert_eq!(h["x-genvora-trim-job-id"].to_str().unwrap(), job_id);
    }
    assert_eq!(jobs(&e).await.iter().filter(|j| j["kind"] == "trim_video").count(), 1);
    assert_eq!(media_items(&e).await.len(), 1);
}

#[tokio::test]
async fn tus_trim_range_mismatch_keeps_source_for_watch_fix() {
    if !ffmpeg_ok() {
        return;
    }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "salah-rentang.mp4", 4, true);
    let (_loc, h) = tus_trim_upload(&e.app, &video, trim_metadata("salah-rentang.mp4", 0, 30_000, "trim_only")).await;
    assert_eq!(h["x-genvora-trim-error"], "1");
    assert!(!h.contains_key("x-genvora-trim-job-id"));
    let source_id = h["x-genvora-media-id"].to_str().unwrap().to_string();
    assert_eq!(send(&e.app, get(&format!("/api/media/{source_id}"))).await.0, StatusCode::OK, "sumber dipertahankan untuk diperbaiki di Watch");
    assert!(jobs(&e).await.iter().all(|j| j["kind"] != "trim_video"));

    let (s, job) = post_trim(&e, &source_id, json!({"start_ms":1000,"end_ms":3000,"mode":"trim_only","keep_original":false})).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(wait_job_id(&e, job["id"].as_str().unwrap()).await["status"], "succeeded");
    assert_eq!(media_items(&e).await.len(), 1);
}

#[tokio::test]
async fn trim_transcribe_translate_only_processes_clip() {
    if !ffmpeg_ok() || !python_ok() {
        return eprintln!("ffmpeg/python3 tidak ada, dilewati");
    }
    let provider: Option<Arc<dyn TranslationProvider>> = Some(Arc::new(MockProvider::new()));
    let (e, _eng) = env_translation(provider, |c| c.auto_transcribe = true).await;
    let video = make_clip(&e.dir.join("fx"), "rantai.mp4", 7, true);
    let (_, rec) = upload(&e.app, "rantai.mp4", &video).await;
    let source_id = rec["id"].as_str().unwrap().to_string();
    // Tunggu transkripsi otomatis video utuh selesai agar tidak menghalangi trim;
    // jalur TUS potong menekan ini, endpoint Watch memang menolak saat aktif.
    for _ in 0..100 {
        if jobs(&e).await.iter().all(|j| done(j)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let before_ids: std::collections::HashSet<String> = jobs(&e).await.iter().filter_map(|j| j["id"].as_str().map(String::from)).collect();

    let (s, job) = post_trim(
        &e,
        &source_id,
        json!({"start_ms":2000,"end_ms":5000,"mode":"trim_transcribe_translate","keep_original":false,"target_language":"id"}),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{job}");
    assert_eq!(wait_job_id(&e, job["id"].as_str().unwrap()).await["status"], "succeeded");
    let items = media_items(&e).await;
    assert_eq!(items.len(), 1, "hanya potongan yang tersisa");
    let clip_id = items[0]["id"].as_str().unwrap().to_string();

    for _ in 0..240 {
        let all = jobs(&e).await;
        let clip_jobs: Vec<_> = all.iter().filter(|j| j["media_id"] == clip_id.as_str()).collect();
        if clip_jobs.iter().any(|j| j["kind"] == "translate" && j["status"] == "succeeded") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let all = jobs(&e).await;
    let new_transcribe: Vec<_> = all.iter().filter(|j| j["kind"] == "transcribe" && !before_ids.contains(j["id"].as_str().unwrap_or_default())).collect();
    assert_eq!(new_transcribe.len(), 1, "{all:?}");
    assert_eq!(new_transcribe[0]["media_id"], clip_id.as_str());
    assert!(all.iter().any(|j| j["kind"] == "translate" && j["media_id"] == clip_id.as_str() && j["status"] == "succeeded"), "{all:?}");
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{clip_id}/transcript"))).await;
    let transcript = as_json(&b);
    assert!(transcript["segments"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "{transcript}");
    assert!(transcript["segments"][0]["start"].as_f64().unwrap() < 1.0, "timestamp mulai dari awal potongan: {transcript}");
}
