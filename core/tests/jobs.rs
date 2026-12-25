mod common;
use axum::{body::Body, http::{Request, StatusCode}};
use common::*;
use genvora_core::{db::Db, error::ApiError, jobs::{JobEvent, JobKind, JobManager, JobStatus}};
use std::{sync::{atomic::{AtomicBool, Ordering}, Arc}, time::Duration};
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
    assert!(matches!(rx.recv().await.unwrap(), JobEvent::Updated(j) if j.id == a.id), "event 'queued' harus dipancarkan");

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

#[tokio::test]
async fn retry_is_rejected_while_another_job_of_the_same_kind_and_media_is_active() {
    use genvora_core::error::ApiError;
    let (m, dir) = manager();
    let media = Uuid::new_v4();

    // job lama gagal, lalu job baru yang sama masuk antrean: retry job lama harus 409,
    // bukan mengantrekan dua job yang sama (dedupe enqueue tidak boleh dilewati retry).
    let old = m.enqueue(JobKind::Translate, Some(media)).await.unwrap();
    m.finish(old.id, JobStatus::Failed, Some("provider mati".into())).await.unwrap();
    let active = m.enqueue(JobKind::Translate, Some(media)).await.unwrap();
    assert_ne!(old.id, active.id);
    assert!(matches!(m.retry(old.id).await, Err(ApiError::Conflict(_))), "retry saat job sama aktif harus konflik");
    assert_eq!(m.get(old.id).await.unwrap().unwrap().status, JobStatus::Failed, "job lama tidak berubah");

    // jenis lain untuk media yang sama tidak menghalangi; setelah job aktif selesai, retry boleh.
    m.finish(active.id, JobStatus::Succeeded, None).await.unwrap();
    let _other = m.enqueue(JobKind::Transcribe, Some(media)).await.unwrap();
    assert_eq!(m.retry(old.id).await.unwrap().status, JobStatus::Queued);

    // job tanpa media: NULL juga harus dianggap sama oleh dedupe retry.
    let a = m.enqueue(JobKind::PreparePlayback, None).await.unwrap();
    m.cancel(a.id).await.unwrap();
    let b = m.enqueue(JobKind::PreparePlayback, None).await.unwrap();
    assert_ne!(a.id, b.id);
    assert!(matches!(m.retry(a.id).await, Err(ApiError::Conflict(_))), "job tanpa media yang sama juga tidak boleh ganda");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn unknown_job_kinds_from_another_version_are_skipped_and_left_untouched() {
    let dir = std::env::temp_dir().join(format!("genvora-jobs-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Db::open(&dir.join("t.db")).unwrap();
    let m = JobManager::new(db.clone());
    let media = Uuid::new_v4();
    let (queued, running) = (Uuid::new_v4(), Uuid::new_v4());

    // Baris asing seperti dari cabang/versi lain (kind yang tidak dikenal versi ini),
    // satu antre paling tua dan satu tertahan "running".
    let (q, r, med) = (queued.to_string(), running.to_string(), media.to_string());
    db.call(move |c| {
        c.execute(
            "INSERT INTO jobs (id, kind, media_id, status, progress, attempts, created_at, updated_at) VALUES \
             (?1, 'provider_sync', ?3, 'queued', 0, 0, 1, 1), (?2, 'provider_sync', ?3, 'running', 0.5, 1, 2, 2)",
            rusqlite::params![q, r, med],
        )
    })
    .await
    .unwrap();

    m.recover().await.unwrap(); // tidak boleh mengantrekan ulang job asing yang "running"
    let known = m.enqueue(JobKind::Translate, Some(media)).await.unwrap();
    let list = m.list(10).await.unwrap();
    assert_eq!(list.len(), 1, "daftar job tidak gagal dan hanya berisi job yang dikenal");
    assert_eq!(list[0].id, known.id);
    assert!(m.get(queued).await.unwrap().is_none());
    assert!(m.retry(queued).await.is_err());
    assert!(m.cancel(queued).await.is_err());
    assert!(matches!(m.delete(queued).await, Err(genvora_core::error::ApiError::NotFound)), "jenis asing tidak boleh dihapus");
    // worker mengambil job yang dikenal, bukan baris asing yang lebih tua
    assert_eq!(m.claim_next().await.unwrap().unwrap().id, known.id);
    assert!(m.claim_next().await.unwrap().is_none());

    // data asing utuh persis seperti semula
    let rows: Vec<(String, String)> = db
        .call(move |c| {
            let mut st = c.prepare("SELECT kind, status FROM jobs WHERE kind='provider_sync' ORDER BY created_at")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
        .unwrap();
    assert_eq!(rows, vec![("provider_sync".to_string(), "queued".to_string()), ("provider_sync".to_string(), "running".to_string())]);
    // Kind yang dikenal versi ini tetap bisa diantre, terdaftar, dan diklaim worker.
    let known2 = m.enqueue(JobKind::Transcribe, Some(media)).await.unwrap();
    assert_eq!(known2.kind, JobKind::Transcribe);
    assert!(m.list(10).await.unwrap().iter().any(|j| j.id == known2.id));
    assert_eq!(m.claim_next().await.unwrap().unwrap().id, known2.id);
    let _ = std::fs::remove_dir_all(dir);
}

/// Gabungan v0.3.1 + v0.4: `import_url` harus jenis yang dikenal (terlihat, diambil worker,
/// dipulihkan), dan dedupe retry job tanpa media mengikuti parameternya seperti enqueue —
/// bukan "semua job tanpa media dianggap sama".
#[tokio::test]
async fn import_jobs_are_known_and_retry_dedupe_follows_params() {
    use genvora_core::error::ApiError;
    let (m, dir) = manager();
    let url = |u: &str| Some(serde_json::json!({ "url": u }));

    let a = m.enqueue_with(JobKind::ImportUrl, None, url("https://x.test/a")).await.unwrap();
    assert_eq!(m.get(a.id).await.unwrap().unwrap().kind, JobKind::ImportUrl);
    assert_eq!(m.list(10).await.unwrap().len(), 1, "job impor harus terlihat di daftar");
    // URL sama = dedupe, URL lain = job tersendiri
    assert_eq!(m.enqueue_with(JobKind::ImportUrl, None, url("https://x.test/a")).await.unwrap().id, a.id);
    let b = m.enqueue_with(JobKind::ImportUrl, None, url("https://x.test/b")).await.unwrap();
    assert_ne!(a.id, b.id);

    // worker mengambilnya; proses mati saat running -> recover mengantrekan ulang (bukan dilewati)
    assert_eq!(m.claim_next().await.unwrap().unwrap().id, a.id);
    m.recover().await.unwrap();
    assert_eq!(m.get(a.id).await.unwrap().unwrap().status, JobStatus::Queued);

    // impor a gagal sementara impor b (URL lain) masih aktif: retry a TIDAK boleh terhalang
    m.finish(a.id, JobStatus::Failed, Some("jaringan putus".into())).await.unwrap();
    assert_eq!(m.retry(a.id).await.unwrap().status, JobStatus::Queued);

    // tetapi bila URL yang sama sudah aktif sebagai job lain, retry job lama tetap konflik
    m.finish(a.id, JobStatus::Failed, Some("jaringan putus".into())).await.unwrap();
    let again = m.enqueue_with(JobKind::ImportUrl, None, url("https://x.test/a")).await.unwrap();
    assert_ne!(again.id, a.id);
    assert!(matches!(m.retry(a.id).await, Err(ApiError::Conflict(_))), "impor URL sama tidak boleh ganda");
    let _ = std::fs::remove_dir_all(dir);
}


fn manager_with_db() -> (JobManager, Db, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("genvora-jobs-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Db::open(&dir.join("t.db")).unwrap();
    (JobManager::new(db.clone()), db, dir)
}

#[tokio::test]
async fn delete_terminal_and_queued_jobs_only_removes_the_row() {
    let (m, db, dir) = manager_with_db();
    let media = Uuid::new_v4();
    // Berkas yang mewakili video/transkrip/playback Pustaka: delete job tidak boleh menyentuhnya.
    let media_dir = dir.join("uploads").join(media.to_string());
    let sub_dir = dir.join("subtitles").join(media.to_string());
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::write(media_dir.join("original.mp4"), b"video").unwrap();
    std::fs::write(media_dir.join("playback.mp4"), b"playback").unwrap();
    std::fs::write(sub_dir.join("transcript.json"), b"{}").unwrap();
    std::fs::write(sub_dir.join("translation-id.json"), b"{}").unwrap();

    for status in [JobStatus::Succeeded, JobStatus::Failed, JobStatus::Cancelled] {
        let j = m.enqueue(JobKind::Translate, Some(media)).await.unwrap();
        m.finish(j.id, status, (status == JobStatus::Failed).then(|| "gagal".into())).await.unwrap();
        let (jid, mid) = (j.id.to_string(), media.to_string());
        db.call(move |c| {
            c.execute(
                "INSERT INTO provider_attempts (created_at, job_id, media_id, capability, provider, attempt, outcome, items, succeeded, duration_ms) VALUES (1, ?1, ?2, 'translation', 'mock', 1, 'succeeded', 1, 1, 1)",
                rusqlite::params![jid, mid],
            )
        })
        .await
        .unwrap();
        let mut rx = m.subscribe();
        m.delete(j.id).await.unwrap();
        assert!(m.get(j.id).await.unwrap().is_none(), "baris {status:?} harus hilang");
        assert!(matches!(rx.try_recv(), Ok(JobEvent::Deleted { id }) if id == j.id), "event job_deleted sesudah delete");
        assert!(matches!(m.delete(j.id).await, Err(ApiError::NotFound)), "delete ganda harus 404");
    }

    let queued = m.enqueue(JobKind::Transcribe, Some(media)).await.unwrap();
    m.delete(queued.id).await.unwrap();
    assert!(m.claim_next().await.unwrap().is_none(), "job queued yang dihapus tidak pernah jalan");

    let attempts: i64 = db.call(|c| c.query_row("SELECT COUNT(*) FROM provider_attempts", [], |r| r.get(0))).await.unwrap();
    assert_eq!(attempts, 3, "riwayat provider attempts tetap");
    assert_eq!(std::fs::read(media_dir.join("original.mp4")).unwrap(), b"video");
    assert_eq!(std::fs::read(media_dir.join("playback.mp4")).unwrap(), b"playback");
    assert!(sub_dir.join("transcript.json").exists() && sub_dir.join("translation-id.json").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn delete_running_waits_for_worker_cleanup_and_times_out_honestly() {
    let (m, dir) = manager();
    let m = Arc::new(m);
    let j = m.enqueue(JobKind::Transcribe, Some(Uuid::new_v4())).await.unwrap();
    let claimed = m.claim_next().await.unwrap().unwrap();
    let token = m.register(&claimed);
    let cleaned = Arc::new(AtomicBool::new(false));
    let worker = {
        let (m, cleaned) = (m.clone(), cleaned.clone());
        tokio::spawn(async move {
            token.cancelled().await;
            tokio::time::sleep(Duration::from_millis(150)).await; // cleanup runner lambat
            cleaned.store(true, Ordering::SeqCst);
            m.finish(j.id, JobStatus::Cancelled, None).await.unwrap();
            m.unregister(j.id);
        })
    };
    let mut rx = m.subscribe();
    m.delete(j.id).await.unwrap();
    worker.await.unwrap();
    assert!(cleaned.load(Ordering::SeqCst), "baris hanya hilang sesudah cleanup selesai");
    assert!(m.get(j.id).await.unwrap().is_none());
    let mut events = Vec::new();
    while let Ok(e) = rx.try_recv() { events.push(e); }
    assert!(matches!(events.last(), Some(JobEvent::Deleted { id }) if *id == j.id), "job_deleted paling akhir: {events:?}");

    // Worker yang tidak berhenti: 409 dan baris tetap ada, tanpa event deleted.
    let stuck = m.enqueue(JobKind::Translate, Some(Uuid::new_v4())).await.unwrap();
    let claimed = m.claim_next().await.unwrap().unwrap();
    let _token = m.register(&claimed);
    let mut rx = m.subscribe();
    assert!(matches!(m.delete_with_timeout(stuck.id, Duration::from_millis(100)).await, Err(ApiError::Conflict(_))));
    assert_eq!(m.get(stuck.id).await.unwrap().unwrap().status, JobStatus::Running);
    assert!(rx.try_recv().is_err(), "tidak ada event deleted saat delete gagal");
    m.finish(stuck.id, JobStatus::Cancelled, None).await.unwrap();
    m.unregister(stuck.id);
    m.delete(stuck.id).await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn delete_races_with_claim_and_retry_have_one_consistent_winner() {
    let (m, dir) = manager();
    let m = Arc::new(m);

    // Claim vs delete queued: siapa pun menang, hasil akhir konsisten dan tidak ada job hantu.
    let j = m.enqueue(JobKind::Transcribe, Some(Uuid::new_v4())).await.unwrap();
    let claim = {
        let m = m.clone();
        tokio::spawn(async move {
            if let Some(claimed) = m.claim_next().await.unwrap() {
                let token = m.register(&claimed);
                token.cancelled().await;
                m.finish(claimed.id, JobStatus::Cancelled, None).await.unwrap();
                m.unregister(claimed.id);
                Some(claimed.id)
            } else { None }
        })
    };
    let delete = { let m = m.clone(); tokio::spawn(async move { m.delete(j.id).await }) };
    let (claimed, deleted) = tokio::join!(claim, delete);
    assert!(deleted.unwrap().is_ok());
    let claimed = claimed.unwrap();
    assert!(claimed.is_none() || claimed == Some(j.id));
    assert!(m.get(j.id).await.unwrap().is_none());

    // Retry vs delete terminal: tepat satu menang; bila retry menang job aktif tidak ikut terhapus.
    let j = m.enqueue(JobKind::Translate, Some(Uuid::new_v4())).await.unwrap();
    m.finish(j.id, JobStatus::Failed, Some("gagal".into())).await.unwrap();
    let retry = { let m = m.clone(); tokio::spawn(async move { m.retry(j.id).await }) };
    let delete = { let m = m.clone(); tokio::spawn(async move { m.delete_expected(j.id, Some(JobStatus::Failed)).await }) };
    let (retried, deleted) = tokio::join!(retry, delete);
    match (retried.unwrap(), deleted.unwrap()) {
        (Ok(job), Err(ApiError::Conflict(_))) => assert_eq!(job.status, JobStatus::Queued),
        (Err(ApiError::NotFound), Ok(())) => assert!(m.get(j.id).await.unwrap().is_none()),
        other => panic!("hasil race retry/delete tidak konsisten: {other:?}"),
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn delete_job_endpoint_auth_unknown_and_double_delete() {
    // Tanpa login: 401 seperti endpoint job lain.
    let e = env_with(|c| c.password = Some("kata-sandi-kuat".into())).await;
    let id = Uuid::new_v4();
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/jobs/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let e = env_with(|c| c.auto_prepare = false).await;
    if !ffmpeg_ok() { return; }
    let video = make_video(&e.dir.join("fx"), "film.mkv", &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
    let (_, rec) = upload(&e.app, "film.mkv", &video).await;
    let media_id = rec["id"].as_str().unwrap().to_string();
    let (s, _, b) = send(&e.app, Request::post(format!("/api/media/{media_id}/prepare")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b:?}");
    let job_id = as_json(&b)["id"].as_str().unwrap().to_string();
    assert_eq!(wait_job(&e.app, &media_id).await["status"], "succeeded");

    let (s, _, _) = send(&e.app, Request::delete(format!("/api/jobs/{job_id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/jobs/{job_id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "delete ganda 404");
    let (s, _, _) = send(&e.app, Request::delete("/api/jobs/bukan-uuid").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "UUID tidak valid ditolak seperti endpoint job lain");
    // Video Pustaka tetap ada.
    let (s, _, _) = send(&e.app, get(&format!("/api/media/{media_id}"))).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn dashboard_stats_aggregate_real_jobs_and_ignore_unknown_kinds() {
    let (m, db, dir) = manager_with_db();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let rows: Vec<(String, &str, &str, i64, i64)> = vec![
        (Uuid::new_v4().to_string(), "transcribe", "succeeded", now - 3600, now - 3540),
        (Uuid::new_v4().to_string(), "translate", "succeeded", now - 7200, now - 7080),
        (Uuid::new_v4().to_string(), "translate", "failed", now - 1800, now - 1790),
        (Uuid::new_v4().to_string(), "import_url", "queued", now - 60, now - 60),
        // Di luar jendela 30 hari: masuk total, tidak masuk harian.
        (Uuid::new_v4().to_string(), "transcribe", "succeeded", now - 40 * 86400, now - 40 * 86400 + 30),
        // Jenis asing versi lain tidak boleh dihitung.
        (Uuid::new_v4().to_string(), "dub", "succeeded", now - 30, now - 20),
    ];
    db.call(move |c| {
        for (id, kind, status, created, updated) in rows {
            c.execute(
                "INSERT INTO jobs (id, kind, status, progress, attempts, created_at, updated_at) VALUES (?1, ?2, ?3, 0, 0, ?4, ?5)",
                rusqlite::params![id, kind, status, created, updated],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let stats = m.dashboard_stats(30).await.unwrap();
    assert_eq!((stats.totals.succeeded, stats.totals.failed, stats.totals.queued), (3, 1, 1));
    assert_eq!(stats.totals.avg_completion_secs, Some(70.0));
    let translate = stats.by_kind.iter().find(|k| k.kind == JobKind::Translate).unwrap();
    assert_eq!((translate.total, translate.succeeded, translate.failed), (2, 1, 1));
    let daily_total: u64 = stats.daily.iter().map(|d| d.total).sum();
    let daily_failed: u64 = stats.daily.iter().map(|d| d.failed).sum();
    assert_eq!((daily_total, daily_failed), (4, 1), "job lama di luar jendela dan jenis asing tidak masuk harian");
    assert!(stats.daily.iter().all(|d| d.day.len() == 10));
    let _ = std::fs::remove_dir_all(dir);
}
