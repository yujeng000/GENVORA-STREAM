//! Kompatibilitas data lama v0.10.0 sesudah penghapusan TTS/dubbing
//! (v0.12.0, Pilihan A): field JSON lama inert dan tidak diekspos API, job
//! `dub` dan riwayat `tts` lama tidak tampil/tidak diubah, endpoint lama
//! 404, dan berkas lama hanya ikut hilang saat medianya dihapus.
mod common;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::*;
use genvora_core::db::Db;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const DUBBINGS: &str = r#"[{"target_language":"id","voice":"suara-lama","extra":{"x":1}}]"#;

/// Storage persis seperti ditinggalkan v0.10.0: settings/meta berfield lama,
/// manifest/trek/segmen lama, dan `audio.wav` transkripsi.
fn seed_legacy(dir: &Path) -> String {
    let storage = dir.join("storage");
    let id = Uuid::new_v4().to_string();
    std::fs::create_dir_all(storage.join("uploads").join(&id)).unwrap();
    std::fs::create_dir_all(storage.join("subtitles").join(&id)).unwrap();
    std::fs::create_dir_all(storage.join("audio").join(&id).join("dubbing.id")).unwrap();
    std::fs::create_dir_all(storage.join("audio").join(&id).join(".dubbing.id.tmp-lama")).unwrap();
    std::fs::write(
        storage.join("settings.json"),
        r#"{"translation_enabled":true,"dubbing_enabled":true,"subtitle_mode":"both","target_language":"ja","source_language":"auto"}"#,
    )
    .unwrap();
    let meta = json!({
        "id": id,
        "display_name": "lama.mp4",
        "size_bytes": 123,
        "created_at": 100,
        "file_name": "original.mp4",
        "info": {
            "container": "mov,mp4", "duration_secs": 2.0, "bit_rate": null,
            "video": {"codec": "h264", "width": 160, "height": 120, "fps": 10.0, "pix_fmt": "yuv420p"},
            "audio": [{"codec": "aac", "channels": 2, "sample_rate": 48000, "language": null}]
        },
        "browser_playable": true,
        "playback_note": null,
        "playback_file": null,
        "transcript": {"language": "en", "segment_count": 1, "duration": 2.0, "model": "lama", "created_at": 100},
        "source_url": null,
        "overrides": {"translation_enabled": true, "dubbing_enabled": false, "target_language": "en"},
        "translations": [{
            "source_language": "en", "target_language": "id", "provider": "hymt3", "providers": [],
            "segment_count": 1, "translated_count": 1, "failed_count": 0, "updated_at": 100
        }],
        "dubbings": serde_json::from_str::<Value>(DUBBINGS).unwrap()
    });
    std::fs::write(storage.join("uploads").join(&id).join("meta.json"), serde_json::to_vec_pretty(&meta).unwrap()).unwrap();
    std::fs::write(storage.join("uploads").join(&id).join("original.mp4"), b"video-lama").unwrap();
    std::fs::write(
        storage.join("subtitles").join(&id).join("transcript.json"),
        r#"{"language":"en","language_probability":0.9,"duration":2.0,"engine":"lama","model":"lama","created_at":100,"segments":[{"id":0,"start":0.0,"end":1.0,"text":"Halo"}]}"#,
    )
    .unwrap();
    std::fs::write(storage.join("subtitles").join(&id).join("translation.id.json"), b"{}").unwrap();
    let audio = storage.join("audio").join(&id);
    std::fs::write(audio.join("audio.wav"), b"wav-transkripsi").unwrap();
    std::fs::write(audio.join("dubbing.id.json"), b"manifest-lama").unwrap();
    std::fs::write(audio.join("dubbing.id.m4a"), b"trek-lama").unwrap();
    std::fs::write(audio.join("dubbing.id").join("seg-0.wav"), b"segmen-lama").unwrap();
    std::fs::write(audio.join(".dubbing.id.tmp-lama").join("seg-0.wav"), b"sementara-lama").unwrap();
    id
}

fn read_json(path: PathBuf) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn meta_of(e: &Env, id: &str) -> Value {
    read_json(e.dir.join("storage/uploads").join(id).join("meta.json"))
}

fn assert_inert_meta(e: &Env, id: &str, override_value: Value) {
    let meta = meta_of(e, id);
    assert_eq!(meta["dubbings"], serde_json::from_str::<Value>(DUBBINGS).unwrap(), "dubbings[] ditulis ulang apa adanya: {meta}");
    assert_eq!(meta["overrides"]["dubbing_enabled"], override_value, "override lama apa adanya: {meta}");
}

#[tokio::test]
async fn legacy_settings_and_meta_round_trip_inert_and_hidden_from_api() {
    let dir = std::env::temp_dir().join(format!("genvora-legacy-{}", Uuid::new_v4()));
    let id = seed_legacy(&dir);
    let e = env_at(dir, |_| {}).await;

    // Settings lama terbaca, field lama tidak diekspos, perilaku tidak berubah.
    let (_, _, b) = send(&e.app, get("/api/settings")).await;
    let v = as_json(&b);
    assert_eq!((v["options"]["target_language"].as_str(), v["effective"]["playback_mode"].as_str()), (Some("ja"), Some("subtitled")));
    assert!(!v.to_string().contains("dubbing"), "{v}");

    // Payload baru tanpa field lama tidak menghapusnya dari berkas.
    let (s, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(true, "both", "id"))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!as_json(&b).to_string().contains("dubbing"));
    let file = read_json(e.dir.join("storage/settings.json"));
    assert_eq!((file["dubbing_enabled"].as_bool(), file["target_language"].as_str()), (Some(true), Some("id")), "{file}");

    // Payload lama yang memuat field itu diterima dan disimpan inert.
    let (s, _, _) = send(
        &e.app,
        json_req("PUT", "/api/settings", json!({"translation_enabled": true, "dubbing_enabled": false, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(read_json(e.dir.join("storage/settings.json"))["dubbing_enabled"], false);

    // Media/list/settings per video tidak mengekspos field lama.
    for uri in [format!("/api/media/{id}"), "/api/media".to_string(), format!("/api/media/{id}/settings")] {
        let (s, _, b) = send(&e.app, get(&uri)).await;
        assert_eq!(s, StatusCode::OK, "{uri}");
        let raw = String::from_utf8_lossy(&b);
        assert!(!raw.contains("dubbing") && !raw.contains("dubbings"), "{uri}: {raw}");
    }
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{id}/settings"))).await;
    assert_eq!(as_json(&b)["effective"]["target_language"], "en", "override aktif lama tetap berlaku");

    // Tulis ulang meta lewat override baru: field inert utuh apa adanya.
    let (s, _, b) = send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"target_language": "ja"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&b).contains("dubbing"));
    assert_inert_meta(&e, &id, json!(false));
    assert_eq!(meta_of(&e, &id)["overrides"]["target_language"], "ja");

    // Payload override lama hanya berisi field inert: diterima, tersimpan,
    // dan tidak menjadi override aktif.
    let (s, _, b) = send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"dubbing_enabled": true}))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(as_json(&b)["overrides"]["target_language"].is_null());
    assert_inert_meta(&e, &id, json!(true));

    // Reset override aktif tidak menghapus field inert dari berkas.
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}/settings")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert_inert_meta(&e, &id, json!(true));

    // Cascade terjemahan/transkrip tidak lagi menyentuh berkas/field lama;
    // audio.wav transkripsi juga utuh.
    let audio = e.dir.join("storage/audio").join(&id);
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}/translation?lang=id")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(audio.join("dubbing.id.json").is_file() && audio.join("dubbing.id.m4a").is_file() && audio.join("audio.wav").is_file());
    assert_inert_meta(&e, &id, json!(true));
    assert!(meta_of(&e, &id)["translations"].as_array().unwrap().is_empty());

    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}/transcript")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!e.dir.join("storage/subtitles").join(&id).exists());
    assert!(audio.join("dubbing.id").join("seg-0.wav").is_file() && audio.join("audio.wav").is_file());
    assert_inert_meta(&e, &id, json!(true));

    // Berkas lama ikut hilang hanya saat medianya dihapus (folder audio utuh).
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!audio.exists() && !e.dir.join("storage/uploads").join(&id).exists());
}

#[tokio::test]
async fn legacy_endpoints_are_404_with_and_without_auth_and_create_no_job() {
    let dir = std::env::temp_dir().join(format!("genvora-legacy-{}", Uuid::new_v4()));
    let id = seed_legacy(&dir);
    let web = dir.join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>GenVora</title>").unwrap();
    let locked = env_at(dir.clone(), |c| {
        c.password = Some("kata-sandi-kuat".into());
        c.web_dir = Some(web.clone());
    })
    .await;
    let open = env_at(dir, |c| c.web_dir = Some(web)).await;

    let legacy: Vec<(&str, String)> = vec![
        ("POST", format!("/api/media/{id}/dub")),
        ("GET", format!("/api/media/{id}/dubbing")),
        ("DELETE", format!("/api/media/{id}/dubbing")),
        ("GET", format!("/api/media/{id}/dubbing/audio")),
        ("GET", "/api/tts".to_string()),
    ];
    for (label, app) in [("tanpa login", &locked.app), ("tanpa kata sandi", &open.app)] {
        for (method, uri) in &legacy {
            let req = Request::builder().method(*method).uri(uri).body(Body::empty()).unwrap();
            let (s, _, b) = send(app, req).await;
            assert_eq!(s, StatusCode::NOT_FOUND, "{label} {method} {uri}");
            assert!(!String::from_utf8_lossy(&b).contains("<title>"), "bukan fallback SPA: {method} {uri}");
        }
    }
    // Rute yang masih ada tetap terlindungi; SPA tetap dilayani.
    assert_eq!(send(&locked.app, get("/api/media")).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(send(&locked.app, get("/")).await.0, StatusCode::OK);
    // Endpoint lama tidak membuat job; filter kind lama = kind tidak dikenal.
    let (_, _, b) = send(&open.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty(), "tidak ada job baru");
    assert_eq!(send(&open.app, get("/api/jobs?kind=dub")).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn legacy_dub_jobs_and_tts_history_are_inert_and_hidden() {
    let dir = std::env::temp_dir().join(format!("genvora-legacy-{}", Uuid::new_v4()));
    let id = seed_legacy(&dir);
    let e = env_at(dir.clone(), |_| {}).await;

    let dub_ids: Vec<String> = (0..5).map(|_| Uuid::new_v4().to_string()).collect();
    let known_id = Uuid::new_v4().to_string();
    let db = Db::open(&e.dir.join("storage/genvora.db")).unwrap();
    let (insert_dub, insert_known, media) = (dub_ids.clone(), known_id.clone(), id.clone());
    db.call(move |c| {
        for (i, status) in ["queued", "running", "succeeded", "failed", "cancelled"].iter().enumerate() {
            c.execute(
                "INSERT INTO jobs (id, kind, media_id, status, progress, error, attempts, created_at, updated_at, params) \
                 VALUES (?1, 'dub', ?2, ?3, 0.5, 'lama', 2, ?4, ?4, '{\"target\":\"id\",\"voice\":\"suara-lama\"}')",
                rusqlite::params![insert_dub[i], media, status, 10 + i as i64],
            )?;
        }
        c.execute(
            "INSERT INTO jobs (id, kind, media_id, status, progress, attempts, created_at, updated_at, params) \
             VALUES (?1, 'translate', ?2, 'succeeded', 1.0, 1, 99, 99, '{\"target\":\"id\"}')",
            rusqlite::params![insert_known, media],
        )?;
        c.execute(
            "INSERT INTO provider_attempts (created_at, capability, provider, attempt, outcome, items, succeeded, duration_ms) \
             VALUES (1, 'tts', 'local', 1, 'succeeded', 1, 1, 5), (2, 'translation', 'hymt3', 1, 'succeeded', 1, 1, 5)",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    drop(db);

    // Mulai ulang di atas storage yang sama: recover/worker tidak menyentuh
    // job lama, daftar hanya berisi job yang dikenal.
    let e2 = env_at(dir, |_| {}).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (_, _, b) = send(&e2.app, get("/api/jobs")).await;
    let jobs = as_json(&b);
    assert_eq!(jobs["total"], 1, "{jobs}");
    assert_eq!(jobs["items"][0]["id"], known_id.as_str());
    for dub in &dub_ids {
        assert_eq!(send(&e2.app, get(&format!("/api/jobs/{dub}"))).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send(&e2.app, Request::post(format!("/api/jobs/{dub}/cancel")).body(Body::empty()).unwrap()).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send(&e2.app, Request::post(format!("/api/jobs/{dub}/retry")).body(Body::empty()).unwrap()).await.0, StatusCode::NOT_FOUND);
    }

    let (_, _, b) = send(&e2.app, get("/api/providers")).await;
    let providers = as_json(&b);
    assert_eq!(providers["version"], "0.12.0");
    assert!(providers.get("tts").is_none(), "{providers}");
    assert_eq!(
        (providers["jobs"]["queued"].as_u64(), providers["jobs"]["running"].as_u64(), providers["jobs"]["succeeded"].as_u64()),
        (Some(0), Some(0), Some(1)),
        "hitungan job mengabaikan baris lama: {providers}"
    );

    // Riwayat hanya terjemahan, dengan dan tanpa filter; tts = 400.
    for uri in ["/api/providers/history", "/api/providers/history?capability=translation"] {
        let (s, _, b) = send(&e2.app, get(uri)).await;
        assert_eq!(s, StatusCode::OK, "{uri}");
        let items = as_json(&b)["items"].as_array().unwrap().clone();
        assert_eq!(items.len(), 1, "{uri}");
        assert_eq!((items[0]["capability"].as_str(), items[0]["provider"].as_str()), (Some("translation"), Some("hymt3")));
    }
    assert_eq!(send(&e2.app, get("/api/providers/history?capability=tts")).await.0, StatusCode::BAD_REQUEST);

    // Baris lama utuh persis di database (tidak diubah, tidak dihapus).
    let db = Db::open(&e2.dir.join("storage/genvora.db")).unwrap();
    let rows: Vec<(String, String, f64, i64, i64)> = db
        .call(|c| {
            let mut st = c.prepare("SELECT kind, status, progress, attempts, updated_at FROM jobs WHERE kind='dub' ORDER BY created_at")?;
            let rows = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
        .unwrap();
    assert_eq!(
        rows,
        ["queued", "running", "succeeded", "failed", "cancelled"]
            .iter()
            .enumerate()
            .map(|(i, s)| ("dub".to_string(), s.to_string(), 0.5, 2, 10 + i as i64))
            .collect::<Vec<_>>()
    );
    let tts_rows: i64 = db.call(|c| c.query_row("SELECT COUNT(*) FROM provider_attempts WHERE capability='tts'", [], |r| r.get(0))).await.unwrap();
    assert_eq!(tts_rows, 1, "riwayat lama tetap di DB, hanya disembunyikan");
}
