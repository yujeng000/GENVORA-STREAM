//! Test v0.6: rantai provider terjemahan/TTS, retry/fallback/circuit, skema 2,
//! riwayat percobaan, pemantauan, dan antrean job. Semua provider suntikan;
//! tidak ada engine nyata, model, atau jaringan keluar.
mod common;
use axum::{body::Body, http::{Request, StatusCode}};
use common::*;
use genvora_core::{
    db::Db,
    jobs::{JobKind, JobManager, JobStatus},
    providers::{CallResult, Capability, ProviderSession},
    translation::{mock::MockProvider, BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationEngine, TranslationNode, TranslationProvider},
    tts::{mock::tone_wav, SynthesizeRequest, SynthesizedAudio, TtsEngine, TtsError, TtsNode, TtsProvider, TtsProviderInfo},
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// ---------- provider uji ----------

type TrHandler = Arc<dyn Fn(&[String], usize) -> Result<Vec<String>, ProviderError> + Send + Sync>;

struct FakeTr {
    info: ProviderInfo,
    handler: TrHandler,
    calls: Arc<Mutex<Vec<Vec<String>>>>,
    health_calls: Arc<AtomicUsize>,
    health_delay: Duration,
    health_ok: bool,
    delay: Duration,
    delay_if: Option<(String, Duration)>,
    active: Arc<AtomicUsize>,
    max_active: Arc<AtomicUsize>,
}

fn fake_tr(id: &str, handler: impl Fn(&[String], usize) -> Result<Vec<String>, ProviderError> + Send + Sync + 'static) -> FakeTr {
    FakeTr {
        info: ProviderInfo { id: id.into(), name: format!("Fake {id}"), kind: ProviderKind::Local, supports_auto_detect: true, max_batch_items: 16, max_batch_chars: 8000, languages: vec![] },
        handler: Arc::new(handler),
        calls: Arc::new(Mutex::new(Vec::new())),
        health_calls: Arc::new(AtomicUsize::new(0)),
        health_delay: Duration::ZERO,
        health_ok: true,
        delay: Duration::ZERO,
        delay_if: None,
        active: Arc::new(AtomicUsize::new(0)),
        max_active: Arc::new(AtomicUsize::new(0)),
    }
}

fn ok_tr(prefix: &'static str) -> impl Fn(&[String], usize) -> Result<Vec<String>, ProviderError> {
    move |texts, _| Ok(texts.iter().map(|t| format!("{prefix}:{t}")).collect())
}

impl TranslationProvider for FakeTr {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(req.texts.to_vec());
            calls.len()
        };
        let result = (self.handler)(req.texts, call);
        let mut delay = self.delay;
        if let Some((needle, d)) = &self.delay_if {
            if req.texts.iter().any(|t| t.contains(needle)) {
                delay = *d;
            }
        }
        let (active, max_active) = (self.active.clone(), self.max_active.clone());
        Box::pin(async move {
            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            max_active.fetch_max(now, Ordering::SeqCst);
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            active.fetch_sub(1, Ordering::SeqCst);
            result
        })
    }
    fn health(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        self.health_calls.fetch_add(1, Ordering::SeqCst);
        let (delay, ok) = (self.health_delay, self.health_ok);
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if ok { Ok(()) } else { Err(ProviderError::Unavailable("mati".into())) }
        })
    }
}

type TtsHandler = Arc<dyn Fn(&str, usize) -> Result<Vec<u8>, TtsError> + Send + Sync>;

struct FakeTts {
    info: TtsProviderInfo,
    handler: TtsHandler,
    calls: Arc<Mutex<Vec<String>>>,
}

fn fake_tts(id: &str, handler: impl Fn(&str, usize) -> Result<Vec<u8>, TtsError> + Send + Sync + 'static) -> FakeTts {
    FakeTts {
        info: TtsProviderInfo { id: id.into(), name: format!("Fake {id}"), kind: ProviderKind::Local, languages: vec![], voices: vec![] },
        handler: Arc::new(handler),
        calls: Arc::new(Mutex::new(Vec::new())),
    }
}

impl TtsProvider for FakeTts {
    fn info(&self) -> &TtsProviderInfo {
        &self.info
    }
    fn synthesize<'a>(&'a self, req: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(req.text.to_string());
            calls.len()
        };
        let result = (self.handler)(req.text, call).map(|bytes| SynthesizedAudio { bytes, extension: "wav".into(), media_type: "audio/wav".into() });
        Box::pin(async move { result })
    }
}

fn node(fake: FakeTr, secs: u64) -> TranslationNode {
    TranslationNode::new(Arc::new(fake), Duration::from_secs(secs))
}

fn chain(nodes: Vec<TranslationNode>, retries: u32) -> TranslationEngine {
    TranslationEngine::chain(nodes, retries, Duration::ZERO).unwrap()
}

// ---------- engine langsung ----------

#[tokio::test]
async fn retry_is_unavailable_only_and_exactly_bounded() {
    let cancel = CancellationToken::new();
    let texts = vec!["Halo".to_string()];

    let fake = fake_tr("p", |t, call| if call <= 2 { Err(ProviderError::Unavailable("sibuk".into())) } else { Ok(t.iter().map(|x| format!("T:{x}")).collect()) });
    let calls = fake.calls.clone();
    let e = chain(vec![node(fake, 5)], 2);
    let s = ProviderSession::detached(Capability::Translation);
    assert!(matches!(e.call_batch(&s, 0, &texts, "en", "id", &cancel).await, CallResult::Done(Ok(_))));
    assert_eq!(calls.lock().unwrap().len(), 3, "1 panggilan + 2 retry");

    let fake = fake_tr("p", |_, _| Err(ProviderError::Unavailable("mati".into())));
    let calls = fake.calls.clone();
    let e = chain(vec![node(fake, 5)], 1);
    let s = ProviderSession::detached(Capability::Translation);
    assert!(matches!(e.call_batch(&s, 0, &texts, "en", "id", &cancel).await, CallResult::Done(Err(ProviderError::Unavailable(_)))));
    assert_eq!(calls.lock().unwrap().len(), 2);

    // Timeout, rejected, dan invalid tidak pernah di-retry di provider yang sama.
    let mut slow = fake_tr("p", ok_tr("T"));
    slow.delay = Duration::from_millis(400);
    let calls = slow.calls.clone();
    let e = chain(vec![TranslationNode::new(Arc::new(slow), Duration::from_millis(50))], 3);
    let s = ProviderSession::detached(Capability::Translation);
    assert!(matches!(e.call_batch(&s, 0, &texts, "en", "id", &cancel).await, CallResult::Done(Err(ProviderError::Timeout))));
    assert_eq!(calls.lock().unwrap().len(), 1, "timeout langsung fallback");
    for handler in [
        Box::new(|_: &[String], _: usize| Err(ProviderError::Rejected("tidak".into()))) as Box<dyn Fn(&[String], usize) -> Result<Vec<String>, ProviderError> + Send + Sync>,
        Box::new(|_: &[String], _: usize| Ok(vec![])),
    ] {
        let fake = fake_tr("p", move |t, c| handler(t, c));
        let calls = fake.calls.clone();
        let e = chain(vec![node(fake, 5)], 3);
        let s = ProviderSession::detached(Capability::Translation);
        assert!(matches!(e.call_batch(&s, 0, &texts, "en", "id", &cancel).await, CallResult::Done(Err(_))));
        assert_eq!(calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn circuit_resets_on_success_then_opens_for_the_rest_of_the_job() {
    let fake = fake_tr("p", |t, call| {
        if call == 3 { Ok(t.iter().map(|x| format!("T:{x}")).collect()) } else { Err(ProviderError::Unavailable("mati".into())) }
    });
    let calls = fake.calls.clone();
    let e = chain(vec![node(fake, 5)], 0);
    let s = ProviderSession::detached(Capability::Translation);
    let cancel = CancellationToken::new();
    for _ in 0..6 {
        e.call_batch(&s, 0, &["x".to_string()], "en", "id", &cancel).await;
    }
    assert_eq!(calls.lock().unwrap().len(), 6, "sukses di panggilan 3 mengembalikan hitungan");
    assert!(matches!(e.call_batch(&s, 0, &["x".to_string()], "en", "id", &cancel).await, CallResult::CircuitOpen));
    assert_eq!(calls.lock().unwrap().len(), 6, "circuit terbuka tidak memanggil lagi");
    // Job lain (sesi lain) mulai bersih.
    let s2 = ProviderSession::detached(Capability::Translation);
    e.call_batch(&s2, 0, &["x".to_string()], "en", "id", &cancel).await;
    assert_eq!(calls.lock().unwrap().len(), 7);
}

#[tokio::test]
async fn one_call_per_provider_and_health_is_parallel_and_cached() {
    let mut slow = fake_tr("p", ok_tr("T"));
    slow.delay = Duration::from_millis(250);
    let max_active = slow.max_active.clone();
    let e = Arc::new(chain(vec![node(slow, 5)], 0));
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let e = e.clone();
        tasks.push(tokio::spawn(async move {
            let s = ProviderSession::detached(Capability::Translation);
            e.call_batch(&s, 0, &["x".to_string()], "en", "id", &CancellationToken::new()).await;
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(max_active.load(Ordering::SeqCst), 1, "semaphore 1 per provider");

    let mut a = fake_tr("a", ok_tr("A"));
    a.health_delay = Duration::from_millis(300);
    let mut b = fake_tr("b", ok_tr("B"));
    b.health_delay = Duration::from_millis(300);
    b.health_ok = false;
    let (ha, hb) = (a.health_calls.clone(), b.health_calls.clone());
    let e = chain(vec![node(a, 5), node(b, 5)], 0);
    let started = Instant::now();
    let status = e.health_all().await;
    assert!(started.elapsed() < Duration::from_millis(560), "health paralel, bukan berurutan: {:?}", started.elapsed());
    assert_eq!(status.iter().map(|s| (s.priority, s.role.as_str(), s.available)).collect::<Vec<_>>(), [(1, "primary", true), (2, "fallback", false)]);
    e.health_all().await;
    assert_eq!((ha.load(Ordering::SeqCst), hb.load(Ordering::SeqCst)), (1, 1), "cache health sekitar 5 detik");
}

#[test]
fn eligibility_covers_auto_language_and_voice_on_the_same_provider() {
    let mut a = fake_tr("a", ok_tr("A"));
    a.info.supports_auto_detect = false;
    a.info.languages = vec!["ja".into(), "id".into()];
    let mut b = fake_tr("b", ok_tr("B"));
    b.info.languages = vec!["en".into(), "id".into()];
    let e = chain(vec![node(a, 5), node(b, 5)], 0);
    assert_eq!(e.eligible("auto", "id"), [1], "hanya cadangan yang bisa auto");
    assert_eq!(e.eligible("en", "id"), [1]);
    assert_eq!(e.eligible("ja", "id"), [0]);
    assert!(e.check_languages("xx", "id").is_err());
    assert!(e.check_languages("auto", "id").is_ok());

    let mut local = fake_tts("local", |t, _| Ok(tone_wav(t, "id", None)));
    local.info.languages = vec!["id".into()];
    local.info.voices = vec!["satu".into()];
    let mut local2 = fake_tts("local2", |t, _| Ok(tone_wav(t, "id", None)));
    local2.info.languages = vec!["en".into()];
    local2.info.voices = vec!["dua".into()];
    let e = TtsEngine::chain(
        vec![TtsNode::new(Arc::new(local), Duration::from_secs(5)), TtsNode::new(Arc::new(local2), Duration::from_secs(5))],
        0,
        Duration::ZERO,
        None,
    )
    .unwrap();
    assert_eq!(e.eligible("id", Some("satu")), [0]);
    assert!(e.check("id", Some("dua")).is_err(), "bahasa dan suara harus dilayani provider yang sama");
    assert!(e.check("pt-br", None).is_err());

    // Rantai suntikan mengikuti aturan konfigurasi.
    let mut mock = fake_tr("mock", ok_tr("M"));
    mock.info.kind = ProviderKind::Mock;
    assert!(TranslationEngine::chain(vec![node(mock, 5), node(fake_tr("a", ok_tr("A")), 5)], 0, Duration::ZERO).is_err(), "mock campur nyata");
    assert!(TranslationEngine::chain(vec![], 0, Duration::ZERO).is_err());
}

#[tokio::test]
async fn history_retention_is_bounded_and_write_failure_never_fails_a_job() {
    let dir = std::env::temp_dir().join(format!("genvora-history-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Db::open(&dir.join("t.db")).unwrap();
    db.call(|c| {
        let tx = c.transaction()?;
        for i in 0..5005 {
            tx.execute(
                "INSERT INTO provider_attempts (created_at, capability, provider, attempt, outcome, items, succeeded, duration_ms) VALUES (?1, 'tts', 'lama', 1, 'succeeded', 1, 1, 1)",
                [i],
            )?;
        }
        tx.commit()
    })
    .await
    .unwrap();
    let s = ProviderSession::new(Capability::Translation, Uuid::new_v4(), Uuid::new_v4(), db.clone());
    s.record("baru", 1, None, 2, 2, Duration::from_millis(3), None).await;
    let rows = genvora_core::providers::history(&db, 200, None).await.unwrap();
    assert_eq!(rows[0].provider, "baru");
    let n: i64 = db.call(|c| c.query_row("SELECT COUNT(*) FROM provider_attempts", [], |r| r.get(0))).await.unwrap();
    assert_eq!(n, 5000, "retensi terbatas, terbaru menang");
    db.call(|c| c.execute("DROP TABLE provider_attempts", [])).await.unwrap();
    s.record("baru", 1, Some("timeout"), 1, 0, Duration::ZERO, Some("x".into())).await; // tidak panik, tidak menggagalkan
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn job_pages_keep_old_active_jobs_first_and_filter_with_total() {
    let dir = std::env::temp_dir().join(format!("genvora-jobs-page-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Db::open(&dir.join("t.db")).unwrap();
    let rows: Vec<(Uuid, &str, &str, i64)> = vec![
        (Uuid::new_v4(), "dub", "queued", 1),
        (Uuid::new_v4(), "translate", "queued", 2),
        (Uuid::new_v4(), "translate", "running", 10),
        (Uuid::new_v4(), "translate", "succeeded", 100),
        (Uuid::new_v4(), "translate", "succeeded", 101),
        (Uuid::new_v4(), "dub", "failed", 102),
        (Uuid::new_v4(), "transcribe", "succeeded", 103),
    ];
    let insert = rows.iter().map(|(id, k, s, at)| (id.to_string(), k.to_string(), s.to_string(), *at)).collect::<Vec<_>>();
    db.call(move |c| {
        for (id, kind, status, at) in insert {
            c.execute(
                "INSERT INTO jobs (id, kind, status, progress, attempts, created_at, updated_at) VALUES (?1, ?2, ?3, 0, 0, ?4, ?4)",
                rusqlite::params![id, kind, status, at],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let m = JobManager::new(db);
    let (page, total) = m.list_page(3, 0, None, None).await.unwrap();
    assert_eq!(total, 7);
    assert_eq!(page.iter().map(|j| j.id).collect::<Vec<_>>(), [rows[2].0, rows[0].0, rows[1].0], "running, lalu queued terlama; job aktif lama tidak hilang");
    let (page, _) = m.list_page(2, 3, None, None).await.unwrap();
    assert_eq!(page.iter().map(|j| j.id).collect::<Vec<_>>(), [rows[6].0, rows[5].0], "selesai terbaru dulu");
    let (page, total) = m.list_page(200, 0, Some(JobStatus::Succeeded), Some(JobKind::Translate)).await.unwrap();
    assert_eq!((total, page.len()), (2, 2));
    assert_eq!(m.counts().await.unwrap()["queued"], 2);
    let _ = std::fs::remove_dir_all(dir);
}

// ---------- integrasi API/job ----------

fn post(uri: &str) -> Request<Body> {
    Request::post(uri).body(Body::empty()).unwrap()
}
fn done(j: &Value) -> bool {
    matches!(j["status"].as_str(), Some("succeeded") | Some("failed") | Some("cancelled"))
}
fn ready() -> bool {
    ffmpeg_ok() && python_ok()
}

async fn env_engines(tr: Option<TranslationEngine>, tts: Option<TtsEngine>) -> (Env, Engine) {
    let dir = std::env::temp_dir().join(format!("genvora-test-{}", Uuid::new_v4()));
    let engine = start_engine(&dir.join("storage/audio"), 0.0).await;
    let mut cfg = genvora_core::config::Config::local(dir.join("storage"));
    cfg.max_upload_bytes = 20 * 1024 * 1024;
    cfg.engine_url = Some(engine.url());
    cfg.provider_retry_backoff_ms = 0;
    let app = genvora_core::build_app_with_engines(cfg, tr, tts).await.unwrap();
    (Env { app, dir }, engine)
}

async fn media_with_transcript(e: &Env, name: &str, secs: u32) -> String {
    let video = make_clip(&e.dir.join("fx"), &format!("{name}.mp4"), secs, true);
    let (_, rec) = upload(&e.app, &format!("{name}.mp4"), &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    assert_eq!(send(&e.app, json_req("POST", &format!("/api/media/{id}/transcribe"), json!({}))).await.0, StatusCode::ACCEPTED);
    assert_eq!(wait_until(&e.app, &id, done).await["status"], "succeeded");
    id
}

/// Transkrip dengan segmen bernama terkendali (2 detik per segmen).
fn set_segments(e: &Env, id: &str, prefix: &str, n: usize) {
    let path = e.dir.join("storage/subtitles").join(id).join("transcript.json");
    let mut tr: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    tr["segments"] = Value::Array(
        (0..n).map(|i| json!({"id": i, "start": i as f64 * 2.0, "end": i as f64 * 2.0 + 1.0, "text": format!("{prefix} {}", i + 1)})).collect(),
    );
    std::fs::write(&path, serde_json::to_vec(&tr).unwrap()).unwrap();
}

async fn get_json(e: &Env, uri: &str) -> (StatusCode, Value) {
    let (s, _, b) = send(&e.app, get(uri)).await;
    (s, as_json(&b))
}

async fn run_job(e: &Env, id: &str, uri: &str) -> Value {
    let (s, _, b) = send(&e.app, post(uri)).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    let jid = as_json(&b)["id"].as_str().unwrap().to_string();
    wait_until(&e.app, id, |j| j["id"] == jid.as_str() && done(j)).await
}

fn segment_providers(v: &Value) -> Vec<Option<String>> {
    v["segments"].as_array().unwrap().iter().map(|s| s["provider"].as_str().map(str::to_string)).collect()
}

#[tokio::test]
async fn chain_retry_per_item_fallback_history_monitoring_and_auth() {
    if !ready() { return; }
    let primary = fake_tr("p1", |texts, call| {
        if call == 1 {
            Err(ProviderError::Unavailable("mati untuk Baris 1 di http://127.0.0.1:9999/x".into()))
        } else {
            Ok(texts.iter().map(|t| if t == "Baris 2" { String::new() } else { format!("P:{t}") }).collect())
        }
    });
    let (p_calls, p_health) = (primary.calls.clone(), primary.health_calls.clone());
    let fallback = fake_tr("p2", ok_tr("F"));
    let (f_calls, f_health) = (fallback.calls.clone(), fallback.health_calls.clone());
    let engine = TranslationEngine::chain(vec![node(primary, 7), node(fallback, 9)], 1, Duration::ZERO).unwrap();
    let (e, _eng) = env_engines(Some(engine), None).await;
    let id = media_with_transcript(&e, "a", 7).await;
    set_segments(&e, &id, "Baris", 6);

    let job = run_job(&e, &id, &format!("/api/media/{id}/translate")).await;
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(p_calls.lock().unwrap().len(), 2, "unavailable di-retry sekali");
    assert_eq!(*f_calls.lock().unwrap(), vec![vec!["Baris 2".to_string()]], "hanya item invalid yang fallback");

    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(t["schema_version"], 2);
    assert_eq!(t["provider"], "p1");
    assert_eq!(t["providers"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect::<Vec<_>>(), ["p1", "p2"]);
    assert_eq!(segment_providers(&t), [Some("p1".into()), Some("p2".into()), Some("p1".into()), Some("p1".into()), Some("p1".into()), Some("p1".into())]);
    assert_eq!(t["segments"][1]["translation"], "F:Baris 2");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!(m["translations"][0]["providers"].as_array().unwrap().len(), 2, "ringkasan ikut membawa rantai");

    let (_, h) = get_json(&e, "/api/providers/history?capability=translation&limit=999").await;
    assert_eq!(h["limit"], 200, "limit dibatasi");
    let items = h["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "health tidak dicatat: {h}");
    assert_eq!((items[0]["provider"].as_str(), items[0]["items"].as_u64()), (Some("p2"), Some(1)));
    assert_eq!((items[1]["attempt"].as_u64(), items[1]["outcome"].as_str(), items[1]["items"].as_u64(), items[1]["succeeded"].as_u64()), (Some(2), Some("succeeded"), Some(6), Some(5)));
    assert_eq!((items[2]["attempt"].as_u64(), items[2]["error_class"].as_str()), (Some(1), Some("unavailable")));
    assert_eq!(items[2]["job_id"], job["id"]);
    assert_eq!(items[2]["media_id"], id.as_str());
    let raw = h.to_string();
    assert!(!raw.contains("Baris") && !raw.contains("9999"), "riwayat tanpa teks dan URL: {raw}");
    assert_eq!(get_json(&e, "/api/providers/history?capability=video").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(get_json(&e, "/api/providers/history?limit=banyak").await.0, StatusCode::BAD_REQUEST);

    let (_, st) = get_json(&e, "/api/translation").await;
    assert_eq!((st["available"].as_bool(), st["provider"]["id"].as_str(), st["retries"].as_u64()), (Some(true), Some("p1"), Some(1)));
    assert_eq!(st["providers"][0]["role"], "primary");
    assert_eq!((st["providers"][1]["priority"].as_u64(), st["providers"][1]["role"].as_str(), st["providers"][1]["timeout_secs"].as_u64()), (Some(2), Some("fallback"), Some(9)));
    assert!(st["providers"][0]["checked_at"].as_u64().unwrap() > 0);
    let (_, all) = get_json(&e, "/api/providers").await;
    assert_eq!(all["version"], "0.10.0");
    assert_eq!(all["job_concurrency"], 1);
    assert!(all["jobs"]["succeeded"].as_u64().unwrap() >= 2);
    assert_eq!((all["tts"]["configured"].as_bool(), all["tts"]["providers"].as_array().unwrap().len()), (Some(false), 0));
    get_json(&e, "/api/translation").await;
    assert_eq!((p_health.load(Ordering::SeqCst), f_health.load(Ordering::SeqCst)), (1, 1), "cache health dipakai semua status");

    let (_, jobs) = get_json(&e, "/api/jobs?kind=translate&status=succeeded&limit=9999").await;
    assert_eq!((jobs["total"].as_u64(), jobs["limit"].as_u64(), jobs["items"].as_array().unwrap().len()), (Some(1), Some(500), 1));
    for uri in ["/api/jobs?status=hilang", "/api/jobs?kind=hilang", "/api/jobs?offset=x"] {
        assert_eq!(get_json(&e, uri).await.0, StatusCode::BAD_REQUEST, "{uri}");
    }

    // Terautentikasi; health publik tidak membawa detail provider.
    let mut cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    cfg.password = Some("kata-sandi-kuat".into());
    let locked = genvora_core::build_app(cfg).await.unwrap();
    for uri in ["/api/providers", "/api/providers/history", "/api/translation"] {
        assert_eq!(send(&locked, get(uri)).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (s, _, b) = send(&locked, get("/api/health")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&b).contains("p1"));
}

#[tokio::test]
async fn dynamic_batches_resplit_for_fallback_and_isolation_precedes_fallback() {
    if !ready() { return; }
    let mut primary = fake_tr("p1", |texts, _| {
        if texts.iter().any(|t| t.starts_with("Turun")) {
            Err(ProviderError::Unavailable("mati".into()))
        } else if texts.len() > 1 {
            Err(ProviderError::Rejected("batch ditolak".into()))
        } else if texts[0] == "Tolak 2" {
            Err(ProviderError::Rejected("segmen ini".into()))
        } else {
            Ok(texts.iter().map(|t| format!("P:{t}")).collect())
        }
    });
    primary.info.max_batch_items = 6;
    let p_calls = primary.calls.clone();
    let mut fallback = fake_tr("p2", ok_tr("F"));
    fallback.info.max_batch_items = 2;
    let f_calls = fallback.calls.clone();
    let (e, _eng) = env_engines(Some(chain(vec![node(primary, 5), node(fallback, 5)], 0)), None).await;

    let id = media_with_transcript(&e, "b", 7).await;
    set_segments(&e, &id, "Turun", 6);
    assert_eq!(run_job(&e, &id, &format!("/api/media/{id}/translate")).await["status"], "succeeded");
    assert_eq!(p_calls.lock().unwrap().iter().map(|c| c.len()).collect::<Vec<_>>(), [6], "batch menurut provider layak pertama");
    assert_eq!(f_calls.lock().unwrap().iter().map(|c| c.len()).collect::<Vec<_>>(), [2, 2, 2], "sub-batch menurut batas cadangan");

    p_calls.lock().unwrap().clear();
    f_calls.lock().unwrap().clear();
    let id = media_with_transcript(&e, "c", 7).await;
    set_segments(&e, &id, "Tolak", 3);
    assert_eq!(run_job(&e, &id, &format!("/api/media/{id}/translate")).await["status"], "succeeded");
    assert_eq!(p_calls.lock().unwrap().iter().map(|c| c.len()).collect::<Vec<_>>(), [3, 1, 1, 1], "isolasi v0.4 dipertahankan");
    assert_eq!(*f_calls.lock().unwrap(), vec![vec!["Tolak 2".to_string()]], "hanya segmen yang ditolak yang fallback");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(segment_providers(&t), [Some("p1".into()), Some("p2".into()), Some("p1".into())]);
}

#[tokio::test]
async fn circuit_skips_dead_primary_and_timeout_falls_back() {
    if !ready() { return; }
    let mut primary = fake_tr("p1", |texts, _| {
        if texts[0].starts_with("Mati") { Err(ProviderError::Unavailable("mati".into())) } else { Ok(texts.iter().map(|t| format!("P:{t}")).collect()) }
    });
    primary.info.max_batch_items = 1;
    primary.delay_if = Some(("Lambat".into(), Duration::from_millis(600)));
    let p_calls = primary.calls.clone();
    let fallback = fake_tr("p2", ok_tr("F"));
    let f_calls = fallback.calls.clone();
    let engine = TranslationEngine::chain(
        vec![TranslationNode::new(Arc::new(primary), Duration::from_millis(100)), node(fallback, 5)],
        0,
        Duration::ZERO,
    )
    .unwrap();
    let (e, _eng) = env_engines(Some(engine), None).await;

    let id = media_with_transcript(&e, "d", 7).await;
    set_segments(&e, &id, "Mati", 6);
    assert_eq!(run_job(&e, &id, &format!("/api/media/{id}/translate")).await["status"], "succeeded");
    assert_eq!(p_calls.lock().unwrap().len(), 3, "circuit terbuka sesudah 3 panggilan gagal");
    assert_eq!(f_calls.lock().unwrap().iter().map(|c| c.len()).sum::<usize>(), 6, "cadangan melayani semuanya");

    p_calls.lock().unwrap().clear();
    let id = media_with_transcript(&e, "e", 7).await;
    set_segments(&e, &id, "Lambat", 2);
    assert_eq!(run_job(&e, &id, &format!("/api/media/{id}/translate")).await["status"], "succeeded");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(segment_providers(&t), [Some("p2".into()), Some("p2".into())], "timeout fallback per segmen");
    let (_, h) = get_json(&e, "/api/providers/history?capability=translation&limit=10").await;
    assert!(h["items"].as_array().unwrap().iter().any(|i| i["error_class"] == "timeout"));
}

#[tokio::test]
async fn cancel_during_backoff_is_prompt_and_keeps_pending_work() {
    if !ready() { return; }
    let primary = fake_tr("p1", |_, _| Err(ProviderError::Unavailable("mati".into())));
    let p_calls = primary.calls.clone();
    let fallback = fake_tr("p2", ok_tr("F"));
    let f_calls = fallback.calls.clone();
    let engine = TranslationEngine::chain(vec![node(primary, 5), node(fallback, 5)], 3, Duration::from_secs(10)).unwrap();
    let (e, _eng) = env_engines(Some(engine), None).await;
    let id = media_with_transcript(&e, "f", 7).await;

    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let jid = as_json(&b)["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        if !p_calls.lock().unwrap().is_empty() { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let started = Instant::now();
    assert_eq!(send(&e.app, post(&format!("/api/jobs/{jid}/cancel"))).await.0, StatusCode::OK);
    let job = wait_until(&e.app, &id, |j| j["id"] == jid.as_str() && done(j)).await;
    assert_eq!(job["status"], "cancelled");
    assert!(started.elapsed() < Duration::from_secs(4), "pembatalan tidak menunggu backoff 10 detik: {:?}", started.elapsed());
    assert!(f_calls.lock().unwrap().is_empty());
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert!(t["segments"].as_array().unwrap().iter().all(|s| s["status"] == "pending"));
}

#[tokio::test]
async fn v1_translation_resumes_without_redoing_ok_and_complete_cache_survives_chain_change() {
    if !ready() { return; }
    let primary = fake_tr("hymt3", |texts, _| {
        if texts.len() > 1 || texts[0] == "Baris 2" {
            Err(ProviderError::Rejected("ditolak".into()))
        } else {
            Ok(texts.iter().map(|t| format!("P:{t}")).collect())
        }
    });
    let p_calls = primary.calls.clone();
    let (e, _eng) = env_engines(Some(chain(vec![node(primary, 5), node(fake_tr("nllb", ok_tr("F")), 5)], 0)), None).await;
    let id = media_with_transcript(&e, "g", 7).await;
    set_segments(&e, &id, "Baris", 3);

    // Berkas persis bentuk v1: tanpa providers, satu ok, satu gagal, satu pending.
    let dir = e.dir.join("storage/subtitles").join(&id);
    let transcript: genvora_core::transcript::Transcript = serde_json::from_slice(&std::fs::read(dir.join("transcript.json")).unwrap()).unwrap();
    let mut t = genvora_core::translate::Translation::new(Uuid::parse_str(&id).unwrap(), &transcript, "en", "id", "hymt3", 1);
    t.schema_version = 1;
    t.providers.clear();
    t.segments[0].status = genvora_core::translate::SegmentStatus::Ok;
    t.segments[0].translation = Some("Lama".into());
    t.segments[1].status = genvora_core::translate::SegmentStatus::Failed;
    t.segments[1].error = Some("gagal lama".into());
    let mut v1 = serde_json::to_value(&t).unwrap();
    v1.as_object_mut().unwrap().remove("providers");
    let path = dir.join("translation.id.json");
    std::fs::write(&path, serde_json::to_vec(&v1).unwrap()).unwrap();
    let (s, read) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!((s, read["schema_version"].as_u64()), (StatusCode::OK, Some(1)), "v1 tetap dibaca");

    // ok tanpa teks tidak pernah sah.
    let mut bad = v1.clone();
    bad["segments"][0]["translation"] = Value::Null;
    std::fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation")).await.0, StatusCode::NOT_FOUND);
    std::fs::write(&path, serde_json::to_vec(&v1).unwrap()).unwrap();

    assert_eq!(run_job(&e, &id, &format!("/api/media/{id}/translate")).await["status"], "succeeded");
    assert!(!p_calls.lock().unwrap().iter().flatten().any(|t| t == "Baris 1"), "segmen ok lama tidak diulang saat cadangan ditambah");
    let (_, t) = get_json(&e, &format!("/api/media/{id}/translation")).await;
    assert_eq!(t["schema_version"], 2);
    assert_eq!(t["segments"][0]["translation"], "Lama");
    assert_eq!(segment_providers(&t), [Some("hymt3".into()), Some("nllb".into()), Some("hymt3".into())]);

    // Lengkap segar tetap konflik dengan rantai nyata lain...
    let cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    let app2 = genvora_core::build_app_with_engines(cfg, Some(chain(vec![node(fake_tr("nllb", ok_tr("X")), 5)], 0)), None).await.unwrap();
    assert_eq!(send(&app2, post(&format!("/api/media/{id}/translate"))).await.0, StatusCode::CONFLICT);
    // ...tetapi mock tidak mengakui hasil nyata (dan sebaliknya tidak campur).
    let cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    let mock = TranslationEngine::new(Arc::new(MockProvider::new()), Duration::from_secs(5));
    let app3 = genvora_core::build_app_with_engines(cfg, Some(mock), None).await.unwrap();
    let (s, _, b) = send(&app3, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    let jid = as_json(&b)["id"].as_str().unwrap().to_string();
    assert_eq!(wait_until(&app3, &id, |j| j["id"] == jid.as_str() && done(j)).await["status"], "succeeded");
    let t = as_json(&send(&app3, get(&format!("/api/media/{id}/translation"))).await.2);
    assert!(segment_providers(&t).iter().all(|p| p.as_deref() == Some("mock")), "mulai baru, bukan campur: {t}");
}

#[tokio::test]
async fn dubbing_ffprobe_fallback_unsyncable_stays_and_voice_invalidates_cache() {
    if !ready() { return; }
    let local = fake_tts("local", |text, _| {
        if text.contains("uji 1") {
            Ok(vec![1, 2, 3]) // lolos byte, gagal ffprobe
        } else if text.contains("uji 2") {
            Ok(tone_wav(&"kata ".repeat(30), "id", None))
        } else {
            Ok(tone_wav(text, "id", None))
        }
    });
    let local2 = fake_tts("local2", |text, _| Ok(tone_wav(text, "id", None)));
    let f_calls = local2.calls.clone();
    let tts = TtsEngine::chain(
        vec![TtsNode::new(Arc::new(local), Duration::from_secs(5)), TtsNode::new(Arc::new(local2), Duration::from_secs(5))],
        1,
        Duration::ZERO,
        None,
    )
    .unwrap();
    let tr = TranslationEngine::new(Arc::new(MockProvider::new()), Duration::from_secs(5));
    let (e, _eng) = env_engines(Some(tr), Some(tts)).await;
    let id = media_with_transcript(&e, "h", 8).await;
    assert_eq!(run_job(&e, &id, &format!("/api/media/{id}/translate")).await["status"], "succeeded");
    send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"dubbing_enabled": true}))).await;

    let job = run_job(&e, &id, &format!("/api/media/{id}/dub")).await;
    assert_eq!(job["status"], "succeeded", "{job}");
    let (_, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!(d["schema_version"], 2);
    assert_eq!(d["segments"].as_array().unwrap().iter().map(|s| s["status"].as_str().unwrap()).collect::<Vec<_>>(), ["ok", "unsyncable", "ok"], "{d}");
    assert_eq!(segment_providers(&d), [Some("local2".into()), Some("local".into()), Some("local".into())]);
    assert_eq!(f_calls.lock().unwrap().len(), 1, "ffprobe gagal fallback; unsyncable tidak fallback");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::OK);
    let (_, h) = get_json(&e, "/api/providers/history?capability=tts").await;
    assert!(h["items"].as_array().unwrap().iter().any(|i| i["provider"] == "local" && i["error_class"] == "invalid"), "{h}");
    let (_, st) = get_json(&e, "/api/tts").await;
    assert_eq!(st["providers"].as_array().unwrap().iter().map(|p| p["provider"]["id"].as_str().unwrap()).collect::<Vec<_>>(), ["local", "local2"]);

    // Rantai berubah saja tidak membuang dubbing selesai; suara berubah iya.
    let cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    let only2 = TtsEngine::chain(vec![TtsNode::new(Arc::new(fake_tts("local2", |t, _| Ok(tone_wav(t, "id", None)))), Duration::from_secs(5))], 0, Duration::ZERO, None).unwrap();
    let app2 = genvora_core::build_app_with_engines(cfg, None, Some(only2)).await.unwrap();
    assert_eq!(send(&app2, post(&format!("/api/media/{id}/dub"))).await.0, StatusCode::CONFLICT);
    let (s, _, b) = send(&app2, post(&format!("/api/media/{id}/dub?voice=baru"))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    let jid = as_json(&b)["id"].as_str().unwrap().to_string();
    assert_eq!(wait_until(&app2, &id, |j| j["id"] == jid.as_str() && done(j)).await["status"], "succeeded");
    let d = as_json(&send(&app2, get(&format!("/api/media/{id}/dubbing"))).await.2);
    assert_eq!(d["voice"], "baru");
    assert!(segment_providers(&d).iter().all(|p| p.as_deref() == Some("local2")));
}

#[test]
fn openapi_documents_every_v06_route_and_schema() {
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/contracts/openapi.yaml")).unwrap();
    assert!(spec.contains("version: 0.10.0"));
    for path in ["/api/providers", "/api/providers/history"] {
        assert!(spec.contains(&format!("\n  {path}:")), "OpenAPI belum mendokumentasikan {path}");
    }
    for schema in ["ProviderRef", "TranslationProviderStatus", "TtsProviderStatus", "ProvidersResponse", "ProviderAttempt", "JobPage", "JobCounts"] {
        assert!(spec.contains(&format!("\n    {schema}:")), "skema {schema} belum ada");
    }
    assert!(spec.contains("resync"), "event SSE resync terdokumentasi");
    assert!(spec.contains("local2"));
}
