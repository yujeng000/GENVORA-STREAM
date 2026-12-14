//! Impor dari tautan, diuji dengan yt-dlp PALSU (skrip shell) agar tidak butuh internet.
//! Yang diuji: seluruh alur Rust (validasi, job, progres, pembatalan, validasi isi, pembersihan).
//! Yang TIDAK teruji: yt-dlp asli terhadap situs sungguhan.
mod common;
use axum::{body::Body, http::{Request, StatusCode}};
use common::*;
use serde_json::{json, Value};
use std::{os::unix::fs::PermissionsExt, path::Path};

/// Skrip meniru yt-dlp: `--version`, `-J` (info), dan mode unduh (menyalin `fixture` ke path -o).
fn fake_ytdlp(dir: &Path, info_json: &str, fixture: Option<&Path>, steps: u32, delay: &str, fail_msg: Option<&str>) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("fake-yt-dlp");
    let copy = fixture.map(|f| format!("cp '{}' \"$out\"", f.display())).unwrap_or_default();
    let fail = fail_msg.map(|m| format!("echo 'ERROR: {m}' >&2; exit 1")).unwrap_or_default();
    let script = format!(
        r#"#!/bin/sh
mode=download; out=""; prev=""
for a in "$@"; do
  [ "$a" = "--version" ] && {{ echo 2099.01.01; exit 0; }}
  [ "$a" = "-J" ] && mode=info
  [ "$prev" = "-o" ] && out="$a"
  prev="$a"
done
if [ "$mode" = info ]; then echo '{info_json}'; exit 0; fi
{fail}
out=$(echo "$out" | sed 's/%(ext)s/mp4/')
i=0
while [ $i -lt {steps} ]; do i=$((i+1)); echo "dl:$((i*100))/$(({steps}*100))/NA"; sleep {delay}; done
{copy}
exit 0
"#
    );
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().to_string()
}

const INFO_OK: &str = r#"{"title":"Video Uji / Hebat","duration":5,"is_live":false}"#;
const URL_OK: &str = "https://93.184.216.34/watch?v=abc";

fn import(url: &str, confirm: bool) -> Request<Body> {
    json_req("POST", "/api/sources/import", json!({"url": url, "confirm_rights": confirm}))
}
fn done(j: &Value) -> bool {
    matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled"))
}
async fn job_by_id(app: &axum::Router, id: &str, pred: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..300 {
        let (_, _, b) = send(app, get(&format!("/api/jobs/{id}"))).await;
        let j = as_json(&b);
        if pred(&j) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("job {id} tidak mencapai kondisi");
}
fn temp_import_dirs(e: &Env) -> usize {
    std::fs::read_dir(e.dir.join("storage/temp")).unwrap().filter_map(|x| x.ok()).filter(|x| x.file_name().to_string_lossy().starts_with("import-")).count()
}

#[tokio::test]
async fn disabled_by_default_and_requires_rights_confirmation() {
    let e = env().await;
    let (s, _, b) = send(&e.app, import(URL_OK, true)).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(as_json(&b)["error"]["code"], "feature_disabled");

    let dir = e.dir.join("yt");
    let bin = fake_ytdlp(&dir, INFO_OK, None, 1, "0", None);
    let e2 = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let (s, _, b) = send(&e2.app, import(URL_OK, false)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "tanpa konfirmasi hak harus ditolak");
    assert!(as_json(&b)["error"]["message"].as_str().unwrap().contains("berhak"));
    let (s, _, _) = send(&e2.app, json_req("POST", "/api/sources/import", json!({"url": URL_OK}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "confirm_rights default false");
}

#[tokio::test]
async fn private_and_invalid_urls_are_rejected_before_any_job() {
    let e0 = env().await;
    let bin = fake_ytdlp(&e0.dir.join("yt"), INFO_OK, None, 1, "0", None);
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    for u in ["http://169.254.169.254/latest", "http://127.0.0.1/v", "file:///etc/passwd", "ftp://93.184.216.34/x", "bukan url"] {
        let (s, _, _) = send(&e.app, import(u, true)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{u}");
    }
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn happy_path_imports_into_library_like_an_upload() {
    if !ffmpeg_ok() { return eprintln!("ffmpeg tidak ada, dilewati"); }
    let e0 = env().await;
    let video = mp4(&e0.dir.join("fx"));
    let fixture = e0.dir.join("fx/sample.mp4");
    let bin = fake_ytdlp(&e0.dir.join("yt"), INFO_OK, Some(&fixture), 4, "0.05", None);
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;

    let (_, _, b) = send(&e.app, get("/api/health")).await;
    let f = &as_json(&b)["features"];
    assert_eq!((f["ytdlp"].as_bool(), f["ytdlp_installed"].as_bool()), (Some(true), Some(true)));

    let (s, _, b) = send(&e.app, import(URL_OK, true)).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let job = as_json(&b);
    assert_eq!((job["kind"].as_str(), job["media_id"].is_null()), (Some("import_url"), true));
    assert_eq!(job["params"]["url"], URL_OK);

    let done_job = job_by_id(&e.app, job["id"].as_str().unwrap(), done).await;
    assert_eq!(done_job["status"], "succeeded", "{done_job}");
    let media_id = done_job["media_id"].as_str().expect("job harus terkait media hasil impor").to_string();

    let (s, _, b) = send(&e.app, get(&format!("/api/media/{media_id}"))).await;
    assert_eq!(s, StatusCode::OK);
    let m = as_json(&b);
    assert_eq!(m["display_name"], "Video Uji - Hebat.mp4", "pemisah path pada judul harus dinetralkan");
    assert_eq!(m["source_url"], "https://93.184.216.34/watch", "query tidak disimpan di metadata");
    assert_eq!((m["browser_playable"].as_bool(), m["info"]["video"]["width"].as_u64()), (Some(true), Some(160)));
    assert_eq!(std::fs::read(e.dir.join("storage/uploads").join(&media_id).join("original.mp4")).unwrap(), video);
    assert_eq!(temp_import_dirs(&e), 0, "folder unduhan sementara harus dibersihkan");

    // bisa diputar seperti upload, dan masuk daftar Pustaka
    let (s, _, body) = send(&e.app, get(&format!("/api/media/{media_id}/stream"))).await;
    assert_eq!((s, body.len()), (StatusCode::OK, video.len()));
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert_eq!(as_json(&b)["items"].as_array().unwrap().len(), 1);

    // menghapus media membersihkan jobnya juga
    assert_eq!(send(&e.app, Request::delete(format!("/api/media/{media_id}")).body(Body::empty()).unwrap()).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn same_url_is_deduplicated_but_different_urls_are_not() {
    let e0 = env().await;
    let bin = fake_ytdlp(&e0.dir.join("yt"), INFO_OK, None, 20, "0.2", None); // lambat agar job tetap aktif
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let id = |b: &[u8]| as_json(b)["id"].as_str().unwrap().to_string();
    let a = id(&send(&e.app, import(URL_OK, true)).await.2);
    let a2 = id(&send(&e.app, import(URL_OK, true)).await.2);
    let b = id(&send(&e.app, import("https://93.184.216.34/watch?v=lain", true)).await.2);
    assert_eq!(a, a2, "URL yang sama dan masih aktif tidak boleh membuat job ganda");
    assert_ne!(a, b, "URL berbeda harus menjadi job berbeda");
}

#[tokio::test]
async fn live_streams_and_overlong_videos_are_refused_before_downloading() {
    let e0 = env().await;
    let live = fake_ytdlp(&e0.dir.join("yt1"), r#"{"title":"Live","is_live":true}"#, None, 1, "0", None);
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = live.clone(); }).await;
    let (_, _, b) = send(&e.app, import(URL_OK, true)).await;
    let j = job_by_id(&e.app, as_json(&b)["id"].as_str().unwrap(), done).await;
    assert_eq!(j["status"], "failed");
    assert!(j["error"].as_str().unwrap().contains("langsung"), "{j}");

    let long = fake_ytdlp(&e0.dir.join("yt2"), r#"{"title":"Panjang","duration":99999}"#, None, 1, "0", None);
    let e2 = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = long.clone(); c.import_max_minutes = 60; }).await;
    let (_, _, b) = send(&e2.app, import(URL_OK, true)).await;
    let j = job_by_id(&e2.app, as_json(&b)["id"].as_str().unwrap(), done).await;
    assert_eq!(j["status"], "failed");
    assert!(j["error"].as_str().unwrap().contains("melebihi batas impor 60 menit"), "{j}");
    assert_eq!(temp_import_dirs(&e2), 0, "tidak ada unduhan yang dimulai");
}

#[tokio::test]
async fn ytdlp_errors_surface_a_helpful_message_and_clean_up() {
    let e0 = env().await;
    let bin = fake_ytdlp(&e0.dir.join("yt"), INFO_OK, None, 1, "0", Some("[youtube] abc: Video unavailable"));
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let (_, _, b) = send(&e.app, import(URL_OK, true)).await;
    let j = job_by_id(&e.app, as_json(&b)["id"].as_str().unwrap(), done).await;
    assert_eq!(j["status"], "failed");
    assert!(j["error"].as_str().unwrap().contains("Video unavailable"), "{j}");
    assert_eq!(temp_import_dirs(&e), 0);
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn downloaded_file_that_is_not_a_video_is_rejected() {
    if !ffmpeg_ok() { return; }
    let e0 = env().await;
    std::fs::create_dir_all(e0.dir.join("fx")).unwrap();
    let fake = e0.dir.join("fx/palsu.mp4");
    std::fs::write(&fake, b"ini bukan video, hanya teks biasa").unwrap();
    let bin = fake_ytdlp(&e0.dir.join("yt"), INFO_OK, Some(&fake), 1, "0", None);
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let (_, _, b) = send(&e.app, import(URL_OK, true)).await;
    let j = job_by_id(&e.app, as_json(&b)["id"].as_str().unwrap(), done).await;
    assert_eq!(j["status"], "failed", "{j}");
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
    assert_eq!(temp_import_dirs(&e), 0);
}

#[tokio::test]
async fn cancel_during_download_stops_process_and_cleans_up() {
    let e0 = env().await;
    let bin = fake_ytdlp(&e0.dir.join("yt"), INFO_OK, None, 100, "0.1", None); // ~10 detik
    let e = env_with(|c| { c.ytdlp_enabled = true; c.ytdlp_bin = bin.clone(); }).await;
    let (_, _, b) = send(&e.app, import(URL_OK, true)).await;
    let id = as_json(&b)["id"].as_str().unwrap().to_string();
    job_by_id(&e.app, &id, |j| j["status"] == "running" && j["progress"].as_f64().unwrap_or(0.0) > 0.05).await;
    assert_eq!(send(&e.app, Request::post(format!("/api/jobs/{id}/cancel")).body(Body::empty()).unwrap()).await.0, StatusCode::OK);
    let j = job_by_id(&e.app, &id, done).await;
    assert_eq!(j["status"], "cancelled", "{j}");
    assert_eq!(temp_import_dirs(&e), 0);
    let (_, _, b) = send(&e.app, get("/api/media")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
}
