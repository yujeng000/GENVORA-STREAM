//! Integration test terjemahan v0.4: transkrip v0.3 (worker Python --fake) -> job terjemahan -> subtitle ganda.
mod common;
use axum::{body::Body, http::{header, Request, StatusCode}};
use common::*;
use genvora_core::translation::{mock::MockProvider, BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

fn post(uri: &str) -> Request<Body> {
    Request::post(uri).body(Body::empty()).unwrap()
}
fn del(uri: &str) -> Request<Body> {
    Request::delete(uri).body(Body::empty()).unwrap()
}
fn done(j: &Value) -> bool {
    matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled"))
}
fn ready() -> bool {
    if !ffmpeg_ok() || !python_ok() {
        eprintln!("ffmpeg/python3 tidak ada, dilewati");
        return false;
    }
    true
}
fn mock() -> Option<Arc<dyn TranslationProvider>> {
    Some(Arc::new(MockProvider::new()))
}

/// Unggah video, buat transkrip (3 segmen dari mesin fake) dan tunggu selesai. Mengembalikan id media.
async fn media_with_transcript(e: &Env, name: &str) -> String {
    let video = make_clip(&e.dir.join("fx"), &format!("{name}.mp4"), 7, true);
    let (_, rec) = upload(&e.app, &format!("{name}.mp4"), &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    let (s, _, _) = send(&e.app, json_req("POST", &format!("/api/media/{id}/transcribe"), json!({}))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(wait_until(&e.app, &id, done).await["status"], "succeeded");
    id
}

async fn translate_and_wait(e: &Env, id: &str) -> Value {
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    let jid = as_json(&b)["id"].as_str().unwrap().to_string();
    wait_until(&e.app, id, |j| j["id"] == jid.as_str() && done(j)).await
}

async fn get_json(e: &Env, uri: &str) -> (StatusCode, Value) {
    let (s, _, b) = send(&e.app, get(uri)).await;
    (s, as_json(&b))
}

fn translate_jobs(jobs: &Value) -> usize {
    jobs["items"].as_array().unwrap().iter().filter(|j| j["kind"] == "translate").count()
}

// ---------- provider uji ----------

/// Gagal pada segmen yang mengandung `bad` selama `broken` true; mencatat semua teks yang diterima.
struct Flaky {
    info: ProviderInfo,
    broken: Arc<AtomicBool>,
    bad: &'static str,
    seen: Arc<Mutex<Vec<String>>>,
    unavailable: bool,
}
impl Flaky {
    fn new(bad: &'static str, unavailable: bool) -> (Self, Arc<AtomicBool>, Arc<Mutex<Vec<String>>>) {
        let broken = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let info = ProviderInfo { id: "flaky".into(), name: "Flaky".into(), kind: ProviderKind::Mock, supports_auto_detect: true, max_batch_items: 16, max_batch_chars: 8000, languages: vec![] };
        (Self { info, broken: broken.clone(), bad, seen: seen.clone(), unavailable }, broken, seen)
    }
}
impl TranslationProvider for Flaky {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        self.seen.lock().unwrap().extend(req.texts.iter().cloned());
        let broken = self.broken.load(Ordering::SeqCst);
        let hit = req.texts.iter().any(|t| t.contains(self.bad));
        let out: Result<Vec<String>, ProviderError> = if broken && self.unavailable {
            Err(ProviderError::Unavailable("provider mati".into()))
        } else if broken && hit && req.texts.len() > 1 {
            Err(ProviderError::Rejected("batch ditolak".into())) // memaksa engine mengisolasi per segmen
        } else if broken && hit {
            Err(ProviderError::Rejected("segmen ini ditolak".into()))
        } else {
            Ok(req.texts.iter().map(|t| format!("T:{t}")).collect())
        };
        Box::pin(async move { out })
    }
}

/// Lambat dan satu teks per permintaan: untuk menguji dedupe dan pembatalan.
struct Slow {
    info: ProviderInfo,
    calls: Arc<AtomicUsize>,
}
impl Slow {
    fn new() -> (Self, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let info = ProviderInfo { id: "slow".into(), name: "Slow".into(), kind: ProviderKind::Mock, supports_auto_detect: true, max_batch_items: 1, max_batch_chars: 8000, languages: vec![] };
        (Self { info, calls: calls.clone() }, calls)
    }
}
impl TranslationProvider for Slow {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        let out: Vec<String> = req.texts.iter().map(|t| format!("S:{t}")).collect();
        let calls = self.calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(600)).await;
            Ok(out)
        })
    }
}

// ---------- tes ----------

#[tokio::test]
async fn transcript_is_translated_segment_by_segment_and_survives_restart() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let id = media_with_transcript(&e, "a").await;
    let (_, tr) = get_json(&e, &format!("/api/media/{id}/transcript")).await;

    let job = translate_and_wait(&e, &id).await;
    assert_eq!((job["status"].as_str(), job["kind"].as_str()), (Some("succeeded"), Some("translate")), "{job}");

    let (s, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((t["source_language"].as_str(), t["target_language"].as_str(), t["provider"].as_str()), (Some("en"), Some("id"), Some("mock")), "bahasa sumber diambil dari transkrip");
    let (a, b) = (tr["segments"].as_array().unwrap(), t["segments"].as_array().unwrap());
    assert_eq!(a.len(), b.len());
    for (orig, seg) in a.iter().zip(b) {
        assert_eq!((seg["id"].clone(), seg["start"].clone(), seg["end"].clone(), seg["text"].clone()), (orig["id"].clone(), orig["start"].clone(), orig["end"].clone(), orig["text"].clone()), "urutan, timestamp, dan teks asli tetap");
        assert_eq!(seg["translation"], format!("[id] {}", orig["text"].as_str().unwrap()));
        assert_eq!((seg["status"].as_str(), seg["video_id"].as_str(), seg["source_language"].as_str(), seg["target_language"].as_str(), seg["provider"].as_str()), (Some("ok"), Some(id.as_str()), Some("en"), Some("id"), Some("mock")));
    }
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!((m["translations"][0]["translated_count"].as_u64(), m["translations"][0]["failed_count"].as_u64(), m["translations"][0]["target_language"].as_str()), (Some(3), Some(0), Some("id")));

    // sudah lengkap -> tidak membuat job kedua
    let (s, _, _) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // mulai ulang aplikasi di storage yang sama: hasil dimuat kembali
    let mut cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    cfg.engine_url = None;
    let app2 = genvora_core::build_app_with(cfg, mock()).await.unwrap();
    let (s, _, bytes) = send(&app2, get(&format!("/api/media/{id}/translation"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&bytes)["segments"][1]["translation"], "[id] Segmen uji 2");
}

#[tokio::test]
async fn bilingual_translated_original_and_off_subtitles_follow_effective_settings() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let id = media_with_transcript(&e, "b").await;
    assert_eq!(translate_and_wait(&e, &id).await["status"], "succeeded");

    let vtt = |q: &str| {
        let uri = format!("/api/media/{id}/subtitle.vtt{q}");
        let app = e.app.clone();
        async move {
            let (s, h, b) = send(&app, get(&uri)).await;
            (s, h, String::from_utf8_lossy(&b).to_string())
        }
    };
    // global: translation ON, mode both -> bilingual
    let (s, h, body) = vtt("").await;
    assert_eq!(s, StatusCode::OK);
    assert!(h[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/vtt"));
    assert!(body.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:03.000\nSegmen uji 1\n<c.tr>[id] Segmen uji 1</c>\n"), "{body}");
    // timestamp sama dengan subtitle asli (v0.3)
    let (_, _, orig_v03) = send(&e.app, get(&format!("/api/media/{id}/transcript.vtt"))).await;
    let o = String::from_utf8_lossy(&orig_v03).to_string();
    let times = |s: &str| s.lines().filter(|l| l.contains("-->")).map(String::from).collect::<Vec<_>>();
    assert_eq!(times(&o), times(&body));
    // eksplisit
    let (_, _, tr_only) = vtt("?mode=translated").await;
    assert!(tr_only.contains("00:00:00.000 --> 00:00:03.000\n[id] Segmen uji 1\n") && !tr_only.contains("<c.tr>"));
    let (_, _, orig_only) = vtt("?mode=original").await;
    assert_eq!(orig_only, o, "mode original identik dengan subtitle v0.3");
    assert_eq!(vtt("?mode=bogus").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(vtt("?lang=../x").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(vtt("?mode=translated&lang=en").await.0, StatusCode::NOT_FOUND, "tidak ada hasil untuk bahasa lain");
    // SRT ganda dapat diunduh
    let (s, h, b) = send(&e.app, get(&format!("/api/media/{id}/subtitle.srt?mode=both"))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().contains("b.id.bilingual.srt"));
    assert!(String::from_utf8_lossy(&b).starts_with("1\n00:00:00,000 --> 00:00:03,000\nSegmen uji 1\n[id] Segmen uji 1\n\n2\n"));

    // global mode "off" -> default tidak menghasilkan berkas; mode eksplisit tetap bisa
    send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "off", "id"))).await;
    assert_eq!(vtt("").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(vtt("?mode=original").await.0, StatusCode::OK);

    // translation OFF per video: default jatuh ke subtitle asli, subtitle asli tetap ada
    send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "both", "id"))).await;
    let (s, _) = {
        let (s, _, b) = send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"translation_enabled": false}))).await;
        (s, b)
    };
    assert_eq!(s, StatusCode::OK);
    let (_, _, fallback) = vtt("").await;
    assert_eq!(fallback, o, "translation OFF -> efektifnya subtitle asli");
}

#[tokio::test]
async fn translation_off_creates_no_job_and_missing_transcript_or_provider_are_rejected() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let video = make_clip(&e.dir.join("fx"), "n.mp4", 3, true);
    let (_, rec) = upload(&e.app, "n.mp4", &video).await;
    let nid = rec["id"].as_str().unwrap().to_string();
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{nid}/translate"))).await;
    assert_eq!(s, StatusCode::CONFLICT, "tanpa transkrip");
    assert!(String::from_utf8_lossy(&b).contains("Transkrip belum tersedia"));

    let id = media_with_transcript(&e, "c").await;
    // global OFF
    send(&e.app, json_req("PUT", "/api/settings", settings(false, false, "both", "id"))).await;
    let (s, _, _) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    // per-video ON menimpa global OFF
    send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"translation_enabled": true}))).await;
    let (s, _, _) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    wait_until(&e.app, &id, |j| j["kind"] == "translate" && done(j)).await;
    // global ON, per-video OFF
    send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "both", "id"))).await;
    let id2 = media_with_transcript(&e, "d").await;
    send(&e.app, json_req("PUT", &format!("/api/media/{id2}/settings"), json!({"translation_enabled": false}))).await;
    let (s, _, _) = send(&e.app, post(&format!("/api/media/{id2}/translate"))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (_, jobs) = get_json(&e, "/api/jobs").await;
    let for_id2 = jobs["items"].as_array().unwrap().iter().filter(|j| j["media_id"] == id2.as_str() && j["kind"] == "translate").count();
    assert_eq!(for_id2, 0, "OFF tidak boleh membuat job");

    // provider tidak dikonfigurasi -> 501 dan tidak ada job
    let (e2, _eng2) = env_translation(None, |_| {}).await;
    let id3 = media_with_transcript(&e2, "e").await;
    let (s, _, _) = send(&e2.app, post(&format!("/api/media/{id3}/translate"))).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);
    let (_, st) = get_json(&e2, "/api/translation").await;
    assert_eq!((st["configured"].as_bool(), st["provider"].is_null()), (Some(false), true));
    assert_eq!(translate_jobs(&get_json(&e2, "/api/jobs").await.1), 0);
}

#[tokio::test]
async fn per_video_overrides_are_independent_persistent_and_validated() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let mk = |n: &str| {
        let v = make_clip(&e.dir.join("fx"), &format!("{n}.mp4"), 2, true);
        let app = e.app.clone();
        let n = n.to_string();
        async move { upload(&app, &format!("{n}.mp4"), &v).await.1["id"].as_str().unwrap().to_string() }
    };
    let (a, b, c) = (mk("a").await, mk("b").await, mk("c").await);
    send(&e.app, json_req("PUT", "/api/settings", json!({"translation_enabled": true, "dubbing_enabled": false, "subtitle_mode": "both", "target_language": "id", "source_language": "auto"}))).await;

    let put = |id: &str, v: Value| {
        let (app, id) = (e.app.clone(), id.to_string());
        async move {
            let (s, _, bytes) = send(&app, json_req("PUT", &format!("/api/media/{id}/settings"), v)).await;
            (s, as_json(&bytes))
        }
    };
    let (s, rb) = put(&b, json!({"translation_enabled": true, "target_language": "EN"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((rb["effective"]["target_language"].as_str(), rb["overrides"]["target_language"].as_str(), rb["global"]["target_language"].as_str()), (Some("en"), Some("en"), Some("id")), "kode dinormalisasi, global utuh");
    let (s, rc) = put(&c, json!({"translation_enabled": false})).await;
    assert_eq!((s, rc["effective"]["translation_enabled"].as_bool(), rc["effective"]["target_language"].as_str()), (StatusCode::OK, Some(false), Some("id")), "hanya nilai yang diubah yang menimpa");

    // A mengikuti global; global tidak berubah oleh perubahan video
    let (_, ra) = get_json(&e, &format!("/api/media/{a}/settings")).await;
    assert!(ra["overrides"]["target_language"].is_null() && ra["effective"]["translation_enabled"] == true && ra["effective"]["target_language"] == "id");
    let (_, g) = get_json(&e, "/api/settings").await;
    assert_eq!((g["options"]["target_language"].as_str(), g["options"]["translation_enabled"].as_bool()), (Some("id"), Some(true)));

    // global berubah -> A ikut, B tetap English
    send(&e.app, json_req("PUT", "/api/settings", json!({"translation_enabled": true, "dubbing_enabled": false, "subtitle_mode": "both", "target_language": "ja", "source_language": "auto"}))).await;
    let eff = |id: &str| {
        let (app, id) = (e.app.clone(), id.to_string());
        async move { as_json(&send(&app, get(&format!("/api/media/{id}/settings"))).await.2)["effective"].clone() }
    };
    assert_eq!(eff(&a).await["target_language"], "ja");
    assert_eq!(eff(&b).await["target_language"], "en");

    // validasi ketat di backend
    for bad in [json!({"target_language": "../etc"}), json!({"source_language": "x"}), json!({"target_language": "auto"}), json!({"subtitle_mode": "bogus"})] {
        let (s, _) = put(&b, bad.clone()).await;
        assert!(s == StatusCode::BAD_REQUEST || s == StatusCode::UNPROCESSABLE_ENTITY, "{bad} -> {s}");
    }
    assert_eq!(eff(&b).await["target_language"], "en", "request tidak valid tidak mengubah apa pun");
    let (s, _, _) = send(&e.app, json_req("PUT", "/api/settings", json!({"translation_enabled": true, "dubbing_enabled": false, "subtitle_mode": "both", "target_language": "id", "source_language": "../x"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "bahasa sumber global divalidasi di backend");
    assert_eq!(send(&e.app, get("/api/media/00000000-0000-0000-0000-000000000000/settings")).await.0, StatusCode::NOT_FOUND);

    // bertahan setelah mulai ulang
    let mut cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    cfg.engine_url = None;
    let app2 = genvora_core::build_app(cfg).await.unwrap();
    let r = as_json(&send(&app2, get(&format!("/api/media/{b}/settings"))).await.2);
    assert_eq!((r["effective"]["target_language"].as_str(), r["global"]["target_language"].as_str(), r["global"]["source_language"].as_str()), (Some("en"), Some("ja"), Some("auto")));
    let r = as_json(&send(&app2, get(&format!("/api/media/{c}/settings"))).await.2);
    assert_eq!(r["effective"]["translation_enabled"], false);

    // DELETE mengembalikan ke global; override kosong disimpan sebagai tidak ada
    let (_, _, bytes) = send(&e.app, del(&format!("/api/media/{b}/settings"))).await;
    assert_eq!(as_json(&bytes)["effective"]["target_language"], "ja");
    let (_, rb) = put(&c, json!({})).await;
    assert_eq!(rb["effective"]["translation_enabled"], true);
}

#[tokio::test]
async fn failed_segments_are_isolated_partial_results_kept_and_retry_only_redoes_failures() {
    if !ready() { return; }
    let (flaky, broken, seen) = Flaky::new("uji 2", false);
    let (e, _eng) = env_translation(Some(Arc::new(flaky)), |_| {}).await;
    let id = media_with_transcript(&e, "f").await;

    let job = translate_and_wait(&e, &id).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert!(job["error"].as_str().unwrap().contains("1 dari 3 segmen gagal"), "{job}");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    let st: Vec<_> = t["segments"].as_array().unwrap().iter().map(|s| s["status"].as_str().unwrap().to_string()).collect();
    assert_eq!(st, ["ok", "failed", "ok"], "hasil parsial yang valid tersimpan; kegagalan per segmen");
    assert_eq!(t["segments"][1]["translation"], Value::Null);
    assert_eq!(t["segments"][1]["text"], "Segmen uji 2", "teks asli tidak hilang");
    assert!(t["segments"][1]["error"].as_str().unwrap().contains("ditolak"));
    assert_eq!(t["segments"][0]["translation"], "T:Segmen uji 1");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!(m["translations"][0]["failed_count"], 1);

    // perbaiki provider lalu coba ulang job yang sama: hanya segmen gagal yang dikirim
    broken.store(false, Ordering::SeqCst);
    seen.lock().unwrap().clear();
    let jid = job["id"].as_str().unwrap();
    let (s, _, _) = send(&e.app, post(&format!("/api/jobs/{jid}/retry"))).await;
    assert_eq!(s, StatusCode::OK);
    let job2 = wait_until(&e.app, &id, |j| j["id"] == jid && j["status"] == "succeeded").await;
    assert_eq!(job2["attempts"], 2);
    assert_eq!(*seen.lock().unwrap(), vec!["Segmen uji 2".to_string()], "segmen valid tidak diterjemahkan ulang");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(t["segments"][1]["translation"], "T:Segmen uji 2");
    assert_eq!(t["segments"][0]["translation"], "T:Segmen uji 1");
}

#[tokio::test]
async fn provider_outage_fails_job_with_clear_error_and_retry_recovers() {
    if !ready() { return; }
    let (flaky, broken, _seen) = Flaky::new("", true);
    let (e, _eng) = env_translation(Some(Arc::new(flaky)), |_| {}).await;
    let id = media_with_transcript(&e, "g").await;
    let job = translate_and_wait(&e, &id).await;
    assert_eq!(job["status"], "failed");
    let msg = job["error"].as_str().unwrap();
    assert!(msg.contains("provider mati") || msg.contains("segmen gagal") || msg.contains("provider gagal"), "{msg}");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!(m["translations"][0]["translated_count"], 0);
    // status provider tersedia untuk UI
    let (_, st) = get_json(&e, "/api/translation").await;
    assert_eq!((st["configured"].as_bool(), st["provider"]["id"].as_str()), (Some(true), Some("flaky")));

    broken.store(false, Ordering::SeqCst);
    let jid = job["id"].as_str().unwrap();
    send(&e.app, post(&format!("/api/jobs/{jid}/retry"))).await;
    assert_eq!(wait_until(&e.app, &id, |j| j["id"] == jid && j["status"] == "succeeded").await["status"], "succeeded");
}

#[tokio::test]
async fn duplicate_requests_share_one_job_other_language_conflicts_and_cancel_keeps_partial_work() {
    if !ready() { return; }
    let (slow, calls) = Slow::new();
    let (e, _eng) = env_translation(Some(Arc::new(slow)), |_| {}).await;
    let id = media_with_transcript(&e, "h").await;

    let (s1, _, b1) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    let (s2, _, b2) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!((s1, s2), (StatusCode::ACCEPTED, StatusCode::ACCEPTED));
    assert_eq!(as_json(&b1)["id"], as_json(&b2)["id"], "job duplikat dihindari");
    assert_eq!(translate_jobs(&get_json(&e, "/api/jobs").await.1), 1);

    // bahasa tujuan lain saat job aktif -> konflik yang jelas
    send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"target_language": "en"}))).await;
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{}", String::from_utf8_lossy(&b));

    // batalkan setelah segmen pertama selesai: hasil parsial tersimpan
    let jid = as_json(&b1)["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        if calls.load(Ordering::SeqCst) >= 2 { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(send(&e.app, post(&format!("/api/jobs/{jid}/cancel"))).await.0, StatusCode::OK);
    let j = wait_until(&e.app, &id, |j| j["id"] == jid.as_str() && done(j)).await;
    assert_eq!(j["status"], "cancelled");
    let (s, t) = get_json(&e, &format!("/api/media/{id}/translation?lang=id")).await;
    assert_eq!(s, StatusCode::OK);
    let ok = t["segments"].as_array().unwrap().iter().filter(|s| s["status"] == "ok").count();
    assert!((1..3).contains(&ok), "sebagian selesai, sisanya pending: {ok}");
    assert_eq!(t["segments"][0]["translation"], "S:Segmen uji 1");
    // ringkasan di meta.json ikut diperbarui saat pembatalan menyimpan hasil parsial,
    // bukan hanya di akhir job yang selesai normal
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!(m["translations"].as_array().unwrap().len(), 1, "ringkasan hasil parsial harus ada: {m}");
    assert_eq!(
        (m["translations"][0]["segment_count"].as_u64(), m["translations"][0]["translated_count"].as_u64(), m["translations"][0]["failed_count"].as_u64(), m["translations"][0]["target_language"].as_str()),
        (Some(3), Some(ok as u64), Some(0), Some("id")),
        "ringkasan cocok dengan berkas terjemahan"
    );
}

#[tokio::test]
async fn stale_translation_is_never_served_after_the_transcript_changes() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let id = media_with_transcript(&e, "s").await;
    assert_eq!(translate_and_wait(&e, &id).await["status"], "succeeded");
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation")).await.0, StatusCode::OK);

    // transkrip diubah di disk (simulasi versi transkrip lain): terjemahan lama tidak boleh dipakai
    let path = e.dir.join("storage/subtitles").join(&id).join("transcript.json");
    let mut tr: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    tr["segments"][0]["text"] = json!("Teks berubah");
    std::fs::write(&path, serde_json::to_vec(&tr).unwrap()).unwrap();
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation")).await.0, StatusCode::NOT_FOUND);
    let (s, _, _) = send(&e.app, get(&format!("/api/media/{id}/subtitle.vtt?mode=translated"))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, _, b) = send(&e.app, get(&format!("/api/media/{id}/subtitle.vtt?mode=both"))).await;
    assert!(!String::from_utf8_lossy(&b).contains("[id]"), "mode both tidak memakai terjemahan basi");
    // dapat diterjemahkan ulang dari awal dengan transkrip baru
    let job = translate_and_wait(&e, &id).await;
    assert_eq!(job["status"], "succeeded");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(t["segments"][0]["translation"], "[id] Teks berubah");

    // menghapus transkrip menghapus terjemahannya
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/transcript"))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation")).await.0, StatusCode::NOT_FOUND);
    assert!(get_json(&e, &format!("/api/media/{id}")).await.1["translations"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn unsupported_or_identical_languages_and_explicit_delete() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let id = media_with_transcript(&e, "l").await;
    let put = |v: Value| send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), v));
    put(json!({"target_language": "xx"})).await;
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::CONFLICT, "bahasa tidak didukung provider");
    assert!(String::from_utf8_lossy(&b).contains("tidak mendukung"));
    put(json!({"target_language": "en"})).await; // sumber (en dari transkrip) == tujuan
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/translate"))).await.0, StatusCode::CONFLICT);
    put(json!({"source_language": "ja", "target_language": "en"})).await; // sumber eksplisit menimpa bahasa transkrip
    assert_eq!(translate_and_wait(&e, &id).await["status"], "succeeded");
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation?lang=en")).await.1["source_language"], "ja");
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/translation?lang=en"))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/translation?lang=en"))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation?lang=en")).await.0, StatusCode::NOT_FOUND);
}

// ---------- adapter LibreTranslate terhadap server tiruan lokal ----------

async fn stub_libre(captured: Arc<Mutex<Vec<Value>>>, fail_with_key_echo: bool) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let cap = captured.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 { return; }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                        let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                        if buf.len() >= p + 4 + len { break; }
                    }
                }
                let p = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let first = String::from_utf8_lossy(&buf[..p]).lines().next().unwrap_or("").to_string();
                let body: Value = serde_json::from_slice(&buf[p + 4..]).unwrap_or(Value::Null);
                let (status, resp) = if first.starts_with("GET /languages") {
                    ("200 OK", json!([{"code": "en"}]))
                } else if fail_with_key_echo {
                    let key = body["api_key"].as_str().unwrap_or("").to_string();
                    ("400 Bad Request", json!({"error": format!("Invalid API key: {key}")}))
                } else {
                    cap.lock().unwrap().push(body.clone());
                    let out: Vec<String> = body["q"].as_array().unwrap().iter().map(|t| format!("ID({})", t.as_str().unwrap())).collect();
                    ("200 OK", json!({"translatedText": out}))
                };
                let payload = resp.to_string();
                let _ = sock.write_all(format!("HTTP/1.0 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}", payload.len()).as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn libretranslate_adapter_translates_over_http_and_never_leaks_the_api_key() {
    if !ready() { return; }
    let cap = Arc::new(Mutex::new(Vec::new()));
    let port = stub_libre(cap.clone(), false).await;
    let (e, _eng) = env_translation(None, move |c| {
        c.translation.provider = Some("libretranslate".into());
        c.translation.url = Some(format!("http://127.0.0.1:{port}"));
        c.translation.api_key = Some(genvora_core::config::Secret::new("S3CRET-KEY"));
    })
    .await;
    let id = media_with_transcript(&e, "x").await;
    assert_eq!(translate_and_wait(&e, &id).await["status"], "succeeded");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!((t["provider"].as_str(), t["segments"][0]["translation"].as_str()), (Some("libretranslate"), Some("ID(Segmen uji 1)")));
    let seen = cap.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert_eq!((seen[0]["source"].as_str(), seen[0]["target"].as_str(), seen[0]["format"].as_str(), seen[0]["api_key"].as_str()), (Some("en"), Some("id"), Some("text"), Some("S3CRET-KEY")));
    assert_eq!(seen[0]["q"].as_array().unwrap().len(), 3, "satu permintaan batch untuk 3 segmen");
    let (_, st) = get_json(&e, "/api/translation").await;
    assert_eq!((st["available"].as_bool(), st["provider"]["kind"].as_str()), (Some(true), Some("local")));
    for uri in ["/api/translation".to_string(), format!("/api/media/{id}/translation"), "/api/jobs".to_string(), "/api/health".to_string()] {
        let (_, _, b) = send(&e.app, get(&uri)).await;
        assert!(!String::from_utf8_lossy(&b).contains("S3CRET-KEY"), "{uri} membocorkan API key");
    }
}

#[tokio::test]
async fn provider_error_text_is_scrubbed_of_the_api_key() {
    if !ready() { return; }
    let port = stub_libre(Arc::new(Mutex::new(Vec::new())), true).await;
    let (e, _eng) = env_translation(None, move |c| {
        c.translation.provider = Some("libretranslate".into());
        c.translation.url = Some(format!("http://127.0.0.1:{port}"));
        c.translation.api_key = Some(genvora_core::config::Secret::new("S3CRET-KEY"));
    })
    .await;
    let id = media_with_transcript(&e, "y").await;
    let job = translate_and_wait(&e, &id).await;
    assert_eq!(job["status"], "failed");
    let msg = job["error"].as_str().unwrap();
    assert!(!msg.contains("S3CRET") && !msg.contains("Invalid API key"), "detail provider dibuang utuh: {msg}");
    assert!(!get_json(&e, &format!("/api/media/{id}/translation")).await.1.to_string().contains("S3CRET-KEY"));
}

/// Menjaga kontrak v0.4: setiap rute baru harus terdokumentasi di OpenAPI (test lama hanya mencakup rute v0.1-v0.3).
#[test]
fn openapi_documents_every_v04_route() {
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/contracts/openapi.yaml")).unwrap();
    for path in ["/api/media/{id}/settings", "/api/media/{id}/translate", "/api/media/{id}/translation", "/api/media/{id}/subtitle.vtt", "/api/media/{id}/subtitle.srt", "/api/translation"] {
        assert!(spec.contains(&format!("\n  {path}:")), "OpenAPI belum mendokumentasikan {path}");
    }
    for schema in ["VideoOverrides", "VideoSettingsResponse", "Translation", "TranslatedSegment", "TranslationStatus", "TranslationInfo"] {
        assert!(spec.contains(&format!("\n    {schema}:")), "skema {schema} belum ada");
    }
    // Enum gabungan: kelima jenis job (impor v0.3.1 + terjemahan v0.4 + dubbing v0.5) harus ada
    // di baris JobKind, urutannya bebas.
    let job_kind = spec.lines().find(|l| l.trim_start().starts_with("JobKind:")).expect("skema JobKind belum ada");
    for kind in ["prepare_playback", "transcribe", "import_url", "translate", "dub"] {
        assert!(job_kind.contains(kind), "enum JobKind belum memuat {kind}: {job_kind}");
    }
}

#[tokio::test]
async fn tampered_or_foreign_translation_files_are_never_served() {
    if !ready() { return; }
    let (e, _eng) = env_translation(mock(), |_| {}).await;
    let id = media_with_transcript(&e, "t").await;
    assert_eq!(translate_and_wait(&e, &id).await["status"], "succeeded");
    let path = e.dir.join("storage/subtitles").join(&id).join("translation.id.json");
    let orig: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let other = "00000000-0000-4000-8000-000000000001";

    // Sidik jari dihitung dari transkrip, jadi semua perubahan di bawah ini lolos dari
    // pemeriksaan lama (tujuan + jumlah segmen + sidik jari). Tidak satu pun boleh disajikan.
    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut v = orig.clone();
    v["schema_version"] = json!(999);
    cases.push(("versi skema lain", v));
    let mut v = orig.clone();
    v["video_id"] = json!(other);
    cases.push(("milik video lain", v));
    let mut v = orig.clone();
    v["target_language"] = json!("ja");
    cases.push(("bahasa tujuan tidak cocok dengan berkasnya", v));
    let mut v = orig.clone();
    v["segments"][0]["text"] = json!("Teks asli diganti");
    cases.push(("teks asli segmen diubah", v));
    let mut v = orig.clone();
    v["segments"][0]["start"] = json!(99.0);
    cases.push(("timestamp segmen diubah", v));
    let mut v = orig.clone();
    v["segments"][1]["id"] = v["segments"][0]["id"].clone();
    cases.push(("id segmen ganda", v));
    let mut v = orig.clone();
    v["segments"][0]["video_id"] = json!(other);
    cases.push(("segmen milik video lain", v));
    let mut v = orig.clone();
    v["segments"][0]["provider"] = json!("provider-lain");
    cases.push(("provider segmen tidak sama dengan kepala berkas", v));

    for (name, v) in cases {
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert_eq!(get_json(&e, &format!("/api/media/{id}/translation?lang=id")).await.0, StatusCode::NOT_FOUND, "{name} tidak boleh disajikan");
        let (s, _, _) = send(&e.app, get(&format!("/api/media/{id}/subtitle.vtt?mode=translated&lang=id"))).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{name} tidak boleh dipakai di subtitle");
    }

    // berkas utuh disajikan lagi
    std::fs::write(&path, serde_json::to_vec(&orig).unwrap()).unwrap();
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation?lang=id")).await.0, StatusCode::OK);

    // Hasil lama yang konsisten tidak hilang hanya karena provider terkonfigurasi sekarang
    // berbeda: jalur baca tidak menerima parameter sumber/provider (provider bahkan bisa
    // tidak dikonfigurasi). Pencocokan sumber+provider ditegakkan saat job memakai ulang hasil.
    let mut v = orig.clone();
    v["provider"] = json!("provider-lama");
    v["providers"] = json!([{"id": "provider-lama", "name": "Provider Lama", "kind": "local"}]);
    for seg in v["segments"].as_array_mut().unwrap() {
        seg["provider"] = json!("provider-lama");
    }
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let (s, t) = get_json(&e, &format!("/api/media/{id}/translation?lang=id")).await;
    assert_eq!((s, t["provider"].as_str()), (StatusCode::OK, Some("provider-lama")));
}

#[tokio::test]
async fn isolation_progress_counts_only_attempted_segments_and_summary_matches_the_partial_file() {
    if !ready() { return; }
    // batch ditolak dan tiap segmen pun ditolak. v0.6: circuit menghitung panggilan,
    // jadi batch + 2 isolasi = 3 kegagalan berturut-turut dan sisanya belum dicoba.
    let (flaky, _broken, _seen) = Flaky::new("", false);
    let (e, _eng) = env_translation(Some(Arc::new(flaky)), |_| {}).await;
    let id = media_with_transcript(&e, "p").await;

    // transkrip 10 segmen dalam satu batch, agar berhenti di tengah batch benar-benar teramati
    let path = e.dir.join("storage/subtitles").join(&id).join("transcript.json");
    let mut tr: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    tr["segments"] = Value::Array((0..10).map(|i| json!({"id": i, "start": i as f64 * 2.0, "end": i as f64 * 2.0 + 1.0, "text": format!("Baris {i}")})).collect());
    std::fs::write(&path, serde_json::to_vec(&tr).unwrap()).unwrap();

    let job = translate_and_wait(&e, &id).await;
    assert_eq!(job["status"], "failed", "{job}");
    let progress = job["progress"].as_f64().unwrap();
    assert!((progress - 0.2).abs() < 1e-9, "hanya 2 dari 10 segmen ditentukan, bukan seluruh batch: {progress}");

    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    let count = |st: &str| t["segments"].as_array().unwrap().iter().filter(|s| s["status"] == st).count();
    assert_eq!((count("failed"), count("pending"), count("ok")), (2, 8, 0), "segmen yang tak sempat dicoba tetap pending");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!(
        (m["translations"][0]["segment_count"].as_u64(), m["translations"][0]["translated_count"].as_u64(), m["translations"][0]["failed_count"].as_u64()),
        (Some(10), Some(0), Some(2)),
        "ringkasan cocok dengan hasil parsial"
    );
}
