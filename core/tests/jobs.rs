mod common;
use axum::{body::Body, http::{Request, StatusCode}};
use common::*;
use genvora_core::{db::Db, jobs::{JobKind, JobManager, JobStatus}};
use uuid::Uuid;

fn manager() -> (JobManager, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("genvora-jobs-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    (JobManager::new(Db::open(&dir.join("t.db")).unwrap()), dir)
}

#[tokio::test]
async fn job_lifecycle_cancel_retry_dedupe_and_recover() {
    let (m, dir) = manager();
    let media = Uuid::new_v4();
    let mut rx = m.subscribe();

    let a = m.enqueue(JobKind::PreparePlayback, Some(media)).await.unwrap();
    assert_eq!(a.status, JobStatus::Queued);
    let dup = m.enqueue(JobKind::PreparePlayback, Some(media)).await.unwrap();
    assert_eq!(a.id, dup.id, "job aktif untuk media yang sama tidak boleh ganda");
    assert_eq!(rx.recv().await.unwrap().id, a.id, "event 'queued' harus dipancarkan");

    // batalkan job yang masih antre, lalu ulangi
    assert_eq!(m.cancel(a.id).await.unwrap().status, JobStatus::Cancelled);
    assert_eq!(m.retry(a.id).await.unwrap().status, JobStatus::Queued);
    assert!(m.retry(a.id).await.is_err(), "retry pada job queued harus ditolak");

    // klaim -> running (atomik, hanya sekali)
    let claimed = m.claim_next().await.unwrap().unwrap();
    assert_eq!((claimed.id, claimed.status, claimed.attempts), (a.id, JobStatus::Running, 1));
    assert!(m.claim_next().await.unwrap().is_none());

    // proses mati saat running -> recover mengantrekan ulang
    m.recover().await.unwrap();
    assert_eq!(m.get(a.id).await.unwrap().unwrap().status, JobStatus::Queued);

    // selesai
    let c = m.claim_next().await.unwrap().unwrap();
    assert_eq!(c.attempts, 2);
    m.finish(c.id, JobStatus::Succeeded, None).await.unwrap();
    let done = m.get(a.id).await.unwrap().unwrap();
    assert_eq!((done.status, done.progress), (JobStatus::Succeeded, 1.0));
    assert!(m.cancel(a.id).await.is_err(), "job selesai tidak bisa dibatalkan");

    // setelah selesai, job baru untuk media yang sama diperbolehkan
    let b = m.enqueue(JobKind::PreparePlayback, Some(media)).await.unwrap();
    assert_ne!(a.id, b.id);
    m.purge_media(media).await.unwrap();
    assert!(m.list(10).await.unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn jobs_are_processed_fifo() {
    let (m, dir) = manager();
    let (m1, m2) = (Uuid::new_v4(), Uuid::new_v4());
    let j1 = m.enqueue(JobKind::PreparePlayback, Some(m1)).await.unwrap();
    let j2 = m.enqueue(JobKind::PreparePlayback, Some(m2)).await.unwrap();
    assert_eq!(m.claim_next().await.unwrap().unwrap().id, j1.id);
    assert_eq!(m.claim_next().await.unwrap().unwrap().id, j2.id);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn mkv_h264_is_remuxed_to_playable_mp4_without_touching_original() {
    if !ffmpeg_ok() { return eprintln!("ffmpeg tidak ada, dilewati"); }
    let e = env().await;
    let video = make_video(&e.dir.join("fx"), "a.mkv", &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
    let (s, rec) = upload(&e.app, "film.mkv", &video).await;
    assert_eq!(s, StatusCode::CREATED, "{rec}");
    assert_eq!((rec["browser_playable"].as_bool(), rec["file_name"].as_str()), (Some(false), Some("original.mkv")));
    let id = rec["id"].as_str().unwrap().to_string();

    let job = wait_job(&e.app, &id).await;
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["progress"], 1.0);

    let (_, _, b) = send(&e.app, get(&format!("/api/media/{id}"))).await;
    assert_eq!(as_json(&b)["playback_file"], "playback.mp4");

    // streaming sekarang menyajikan MP4 hasil konversi
    let (s, h, body) = send(&e.app, get(&format!("/api/media/{id}/stream"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "video/mp4");
    assert_ne!(body.len(), video.len());
    let dir = e.dir.join("storage/uploads").join(&id);
    assert_eq!(std::fs::read(dir.join("original.mkv")).unwrap(), video, "file asli tidak boleh berubah");
    assert!(!dir.join("playback.tmp.mp4").exists());
}

#[tokio::test]
async fn unsupported_codecs_are_transcoded_to_h264_aac() {
    if !ffmpeg_ok() { return; }
    let e = env().await;
    let video = make_video(&e.dir.join("fx"), "b.mkv", &["-c:v", "mpeg4", "-c:a", "ac3"]);
    let (_, rec) = upload(&e.app, "lama.mkv", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    assert_eq!(wait_job(&e.app, &id).await["status"], "succeeded");
    let out = e.dir.join("storage/uploads").join(&id).join("playback.mp4");
    let probe = genvora_core::media::probe(&out).await.unwrap();
    assert_eq!(probe.video.codec, "h264");
    assert_eq!(probe.audio[0].codec, "aac");
}

#[tokio::test]
async fn auto_prepare_can_be_disabled_and_prepare_endpoint_works() {
    if !ffmpeg_ok() { return; }
    let e = env_with(|c| c.auto_prepare = false).await;
    let video = make_video(&e.dir.join("fx"), "c.mkv", &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
    let (_, rec) = upload(&e.app, "manual.mkv", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());

    let (s, _, b) = send(&e.app, Request::post(format!("/api/media/{id}/prepare")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(as_json(&b)["kind"], "prepare_playback");
    assert_eq!(wait_job(&e.app, &id).await["status"], "succeeded");

    // menghapus media membersihkan job-nya
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn job_params_survive_cancel_and_retry() {
    let (m, dir) = manager();
    let media = Uuid::new_v4();
    let j = m.enqueue_with(JobKind::Transcribe, Some(media), Some(serde_json::json!({"language": "ja"}))).await.unwrap();
    assert_eq!(j.params.as_ref().unwrap()["language"], "ja");
    m.cancel(j.id).await.unwrap();
    let again = m.retry(j.id).await.unwrap();
    assert_eq!(again.params.as_ref().unwrap()["language"], "ja", "retry harus memakai parameter yang sama");
    // jenis berbeda untuk media yang sama tidak saling menggantikan
    let other = m.enqueue(JobKind::PreparePlayback, Some(media)).await.unwrap();
    assert_ne!(other.id, j.id);
    let _ = std::fs::remove_dir_all(dir);
}
