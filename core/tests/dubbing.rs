//! Integration test dubbing v0.5: transkrip v0.3 -> terjemahan v0.4 -> TTS per segmen ->
//! sinkronisasi -> trek m4a. Provider TTS mock/suntikan dan worker HTTP tiruan lokal;
//! tidak ada engine TTS nyata dan tidak ada jaringan keluar.
mod common;
use axum::{body::Body, http::{header, Request, StatusCode}};
use common::*;
use genvora_core::{
    translation::{mock::MockProvider, BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider},
    tts::{mock::{tone_wav, MockTtsProvider}, SynthesizeRequest, SynthesizedAudio, TtsError, TtsProvider, TtsProviderInfo},
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tower::ServiceExt;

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
fn mock_translation() -> Option<Arc<dyn TranslationProvider>> {
    Some(Arc::new(MockProvider::new()))
}
fn mock_tts() -> Option<Arc<dyn TtsProvider>> {
    Some(Arc::new(MockTtsProvider::new()))
}

async fn get_json(e: &Env, uri: &str) -> (StatusCode, Value) {
    let (s, _, b) = send(&e.app, get(uri)).await;
    (s, as_json(&b))
}

/// Video 8 detik (3 segmen fake: slot 3, 3, 2 detik) + transkrip. Mengembalikan (id, byte asli).
async fn media_with_transcript(e: &Env, name: &str) -> (String, Vec<u8>) {
    media_with_transcript_secs(e, name, 8).await
}

async fn media_with_transcript_secs(e: &Env, name: &str, secs: u32) -> (String, Vec<u8>) {
    let video = make_clip(&e.dir.join("fx"), &format!("{name}.mp4"), secs, true);
    let (_, rec) = upload(&e.app, &format!("{name}.mp4"), &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    assert_eq!(send(&e.app, json_req("POST", &format!("/api/media/{id}/transcribe"), json!({}))).await.0, StatusCode::ACCEPTED);
    assert_eq!(wait_until(&e.app, &id, done).await["status"], "succeeded");
    (id, video)
}

async fn translate(e: &Env, id: &str) -> Value {
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/translate"))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    wait_until(&e.app, id, |j| j["kind"] == "translate" && done(j)).await
}

/// Dubbing mati secara default: nyalakan per video (override v0.5), bukan global.
async fn enable_dubbing(e: &Env, id: &str) {
    let (s, _, b) = send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"dubbing_enabled": true}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["effective"]["dubbing_enabled"], true);
    assert_eq!(as_json(&b)["global"]["dubbing_enabled"], false, "global tidak berubah");
}

async fn ready_media(e: &Env, name: &str) -> (String, Vec<u8>) {
    let (id, video) = media_with_transcript(e, name).await;
    assert_eq!(translate(e, &id).await["status"], "succeeded");
    enable_dubbing(e, &id).await;
    (id, video)
}

async fn dub_and_wait(e: &Env, id: &str) -> Value {
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/dub"))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&b));
    let jid = as_json(&b)["id"].as_str().unwrap().to_string();
    wait_until(&e.app, id, |j| j["id"] == jid.as_str() && done(j)).await
}

fn statuses(d: &Value) -> Vec<String> {
    d["segments"].as_array().unwrap().iter().map(|s| s["status"].as_str().unwrap().to_string()).collect()
}

// ---------- provider uji ----------

/// TTS suntikan: nada mock, dengan kegagalan/kelebihan durasi/keterlambatan yang dapat diatur.
struct FakeTts {
    info: TtsProviderInfo,
    seen: Arc<Mutex<Vec<String>>>,
    calls: Arc<AtomicUsize>,
    broken: Arc<AtomicBool>,
    fail_text: Option<&'static str>,
    long_text: Option<&'static str>,
    stretch_text: Option<&'static str>,
    delay: Duration,
}
impl FakeTts {
    fn new() -> Self {
        Self {
            info: TtsProviderInfo { id: "fake-tts".into(), name: "Fake TTS".into(), kind: ProviderKind::Mock, languages: vec![], voices: vec![] },
            seen: Arc::new(Mutex::new(Vec::new())),
            calls: Arc::new(AtomicUsize::new(0)),
            broken: Arc::new(AtomicBool::new(true)),
            fail_text: None,
            long_text: None,
            stretch_text: None,
            delay: Duration::ZERO,
        }
    }
}
impl TtsProvider for FakeTts {
    fn info(&self) -> &TtsProviderInfo {
        &self.info
    }
    fn synthesize<'a>(&'a self, req: SynthesizeRequest<'a>) -> BoxFuture<'a, Result<SynthesizedAudio, TtsError>> {
        self.seen.lock().unwrap().push(req.text.to_string());
        self.calls.fetch_add(1, Ordering::SeqCst);
        let fails = self.broken.load(Ordering::SeqCst) && self.fail_text.map(|t| req.text.contains(t)).unwrap_or(false);
        let bytes = if self.stretch_text.map(|t| req.text.contains(t)).unwrap_or(false) {
            tone_wav(&"x".repeat(50), req.language, req.voice) // ~3,53 detik: muat di slot 3 detik setelah dipercepat
        } else if self.long_text.map(|t| req.text.contains(t)).unwrap_or(false) {
            tone_wav(&"kata ".repeat(30), req.language, req.voice) // jauh lebih panjang dari slot mana pun di fixture
        } else {
            tone_wav(req.text, req.language, req.voice)
        };
        let delay = self.delay;
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if fails {
                Err(TtsError::Unavailable("worker TTS mati".into()))
            } else {
                Ok(SynthesizedAudio { bytes, extension: "wav".into(), media_type: "audio/wav".into() })
            }
        })
    }
}

/// Terjemahan yang selalu gagal pada segmen 2 (satu teks per permintaan agar terisolasi).
struct OneBadTranslation(ProviderInfo);
impl TranslationProvider for OneBadTranslation {
    fn info(&self) -> &ProviderInfo {
        &self.0
    }
    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        let out = if req.texts.iter().any(|t| t.contains("uji 2")) {
            Err(ProviderError::Rejected("segmen ini ditolak".into()))
        } else {
            Ok(req.texts.iter().map(|t| format!("T:{t}")).collect())
        };
        Box::pin(async move { out })
    }
}

// ---------- tes ----------

#[tokio::test]
async fn mock_pipeline_builds_a_synced_track_streams_it_and_survives_restart() {
    if !ready() { return; }
    let (e, _eng) = env_providers(mock_translation(), mock_tts(), |_| {}).await;
    let (id, video) = ready_media(&e, "a").await;

    let (_, st) = get_json(&e, "/api/tts").await;
    assert_eq!((st["configured"].as_bool(), st["available"].as_bool(), st["provider"]["id"].as_str(), st["provider"]["kind"].as_str()), (Some(true), Some(true), Some("mock"), Some("mock")));
    assert!(st["provider"]["name"].as_str().unwrap().contains("bukan suara"), "mock ditandai jujur: {st}");
    assert_eq!(st["provider"]["voices"], json!(["mock-tone"]));
    assert_eq!(get_json(&e, &format!("/api/media/{id}/dubbing")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::NOT_FOUND);

    // berlangganan SSE sebelum job dibuat
    let res = e.app.clone().oneshot(get("/api/events")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut events = res.into_body();

    let job = dub_and_wait(&e, &id).await;
    assert_eq!((job["status"].as_str(), job["kind"].as_str(), job["params"]["target"].as_str()), (Some("succeeded"), Some("dub"), Some("id")), "{job}");
    assert!(job["params"]["voice"].is_null());

    // event job dub benar-benar disiarkan lewat SSE
    let mut sse = String::new();
    for _ in 0..80 {
        if sse.contains("\"kind\":\"dub\"") && sse.contains("\"succeeded\"") { break; }
        match tokio::time::timeout(Duration::from_millis(500), events.frame()).await {
            Ok(Some(Ok(f))) => if let Ok(d) = f.into_data() { sse.push_str(&String::from_utf8_lossy(&d)); },
            _ => break,
        }
    }
    assert!(sse.contains("event: job") && sse.contains("\"kind\":\"dub\""), "SSE tidak memuat job dub: {sse}");

    let (s, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((d["provider"].as_str(), d["provider_kind"].as_str(), d["target_language"].as_str(), d["track_file"].as_str()), (Some("mock"), Some("mock"), Some("id"), Some("dubbing.id.m4a")));
    assert_eq!(statuses(&d), ["ok", "ok", "ok"], "{d}");
    let (_, tr) = get_json(&e, &format!("/api/media/{id}/transcript")).await;
    for (orig, seg) in tr["segments"].as_array().unwrap().iter().zip(d["segments"].as_array().unwrap()) {
        assert_eq!((seg["id"].clone(), seg["start"].clone(), seg["end"].clone(), seg["text"].clone()), (orig["id"].clone(), orig["start"].clone(), orig["end"].clone(), orig["text"].clone()), "timestamp dan teks asli tetap");
        assert_eq!(seg["translation"], format!("[id] {}", orig["text"].as_str().unwrap()));
        assert_eq!(seg["tempo"], 1.0, "nada mock muat tanpa dipercepat");
        assert!(seg["audio_duration_secs"].as_f64().unwrap() > 0.5);
    }
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    let info = &m["dubbings"][0];
    assert_eq!((info["dubbed_count"].as_u64(), info["failed_count"].as_u64(), info["has_track"].as_bool(), info["provider_kind"].as_str()), (Some(3), Some(0), Some(true), Some("mock")), "{info}");
    let media_secs = m["info"]["duration_secs"].as_f64().unwrap();
    assert!((d["track_duration_secs"].as_f64().unwrap() - media_secs).abs() < 0.6, "trek {} vs media {media_secs}", d["track_duration_secs"]);

    // berkas di disk sesuai rencana, sementara dibersihkan, asli utuh byte-per-byte
    let audio = e.dir.join("storage/audio").join(&id);
    assert!(audio.join("dubbing.id.json").is_file() && audio.join("dubbing.id.m4a").is_file());
    assert_eq!(std::fs::read_dir(audio.join("dubbing.id")).unwrap().count(), 3);
    assert!(std::fs::read_dir(&audio).unwrap().flatten().all(|x| !x.file_name().to_string_lossy().contains(".tmp")), "sisa sementara");
    assert_eq!(std::fs::read(e.dir.join("storage/uploads").join(&id).join("original.mp4")).unwrap(), video, "file asli tidak ditimpa");
    let probed = genvora_core::media::probe_duration(&audio.join("dubbing.id.m4a")).await.unwrap();
    assert!((probed - media_secs).abs() < 0.6, "ffprobe trek {probed} vs media {media_secs}");

    // unduh penuh + Range
    let (s, h, b) = send(&e.app, get(&format!("/api/media/{id}/dubbing/audio?lang=id"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CONTENT_TYPE], "audio/mp4");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(b.len() as u64, std::fs::metadata(audio.join("dubbing.id.m4a")).unwrap().len());
    let req = Request::get(format!("/api/media/{id}/dubbing/audio")).header(header::RANGE, "bytes=0-99").body(Body::empty()).unwrap();
    let (s, h, b) = send(&e.app, req).await;
    assert_eq!((s, b.len()), (StatusCode::PARTIAL_CONTENT, 100));
    assert!(h.contains_key(header::CONTENT_RANGE));
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio?lang=../x"))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio?lang=en"))).await.0, StatusCode::NOT_FOUND);

    // sudah lengkap untuk sidik jari yang sama -> tidak ada job kedua
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/dub"))).await.0, StatusCode::CONFLICT);

    // mulai ulang tanpa provider apa pun: manifest, ringkasan, dan trek tetap ada
    let app2 = genvora_core::build_app(genvora_core::config::Config::local(e.dir.join("storage"))).await.unwrap();
    let (s, _, b) = send(&app2, get(&format!("/api/media/{id}/dubbing"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["segments"][1]["status"], "ok");
    assert_eq!(as_json(&send(&app2, get(&format!("/api/media/{id}"))).await.2)["dubbings"][0]["dubbed_count"], 3);
    assert_eq!(send(&app2, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::OK);

    // rute dubbing di bawah auth /api yang sama: tanpa sesi tidak ada manifest/trek/status
    let mut cfg = genvora_core::config::Config::local(e.dir.join("storage"));
    cfg.password = Some("kata-sandi-kuat".into());
    let locked = genvora_core::build_app(cfg).await.unwrap();
    for uri in ["/api/tts".to_string(), format!("/api/media/{id}/dubbing"), format!("/api/media/{id}/dubbing/audio")] {
        assert_eq!(send(&locked, get(&uri)).await.0, StatusCode::UNAUTHORIZED, "{uri} harus butuh login");
    }
    assert_eq!(send(&locked, post(&format!("/api/media/{id}/dub"))).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn failed_segments_keep_a_partial_track_and_retry_only_redoes_failures() {
    if !ready() { return; }
    let mut fake = FakeTts::new();
    fake.fail_text = Some("uji 2");
    let (seen, broken) = (fake.seen.clone(), fake.broken.clone());
    let (e, _eng) = env_providers(mock_translation(), Some(Arc::new(fake)), |_| {}).await;
    let (id, _) = ready_media(&e, "b").await;

    let job = dub_and_wait(&e, &id).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert!(job["error"].as_str().unwrap().contains("1 dari 3 segmen gagal"), "{job}");
    let (_, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!(statuses(&d), ["ok", "failed", "ok"], "hasil parsial tersimpan");
    assert!(d["segments"][1]["error"].as_str().unwrap().contains("worker TTS mati"));
    assert_eq!(d["segments"][1]["text"], "Segmen uji 2", "teks asli tidak hilang");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::OK, "trek parsial dari segmen berhasil");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!((m["dubbings"][0]["dubbed_count"].as_u64(), m["dubbings"][0]["failed_count"].as_u64()), (Some(2), Some(1)));

    broken.store(false, Ordering::SeqCst);
    seen.lock().unwrap().clear();
    let jid = job["id"].as_str().unwrap().to_string();
    assert_eq!(send(&e.app, post(&format!("/api/jobs/{jid}/retry"))).await.0, StatusCode::OK);
    let job2 = wait_until(&e.app, &id, |j| j["id"] == jid.as_str() && j["status"] == "succeeded").await;
    assert_eq!(job2["attempts"], 2);
    assert_eq!(*seen.lock().unwrap(), vec!["[id] Segmen uji 2".to_string()], "hanya segmen gagal yang disintesis ulang");
    let (_, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!(statuses(&d), ["ok", "ok", "ok"]);
    assert_eq!(std::fs::read_dir(e.dir.join("storage/audio").join(&id).join("dubbing.id")).unwrap().count(), 3, "tidak ada berkas segmen ganda");
}

#[tokio::test]
async fn untranslated_segments_are_skipped_and_unsyncable_ones_fall_back_to_subtitles() {
    if !ready() { return; }
    let mut fake = FakeTts::new();
    fake.long_text = Some("uji 3");
    fake.stretch_text = Some("uji 1");
    let bad = OneBadTranslation(ProviderInfo { id: "one-bad".into(), name: "OneBad".into(), kind: ProviderKind::Mock, supports_auto_detect: true, max_batch_items: 1, max_batch_chars: 8000, languages: vec![] });
    let (e, _eng) = env_providers(Some(Arc::new(bad)), Some(Arc::new(fake)), |_| {}).await;
    let (id, _) = media_with_transcript(&e, "c").await;
    assert_eq!(translate(&e, &id).await["status"], "failed", "segmen 2 tidak punya terjemahan");
    enable_dubbing(&e, &id).await;

    let job = dub_and_wait(&e, &id).await;
    assert_eq!(job["status"], "succeeded", "skipped/unsyncable bukan kegagalan job: {job}");
    let (_, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!(statuses(&d), ["ok", "skipped", "unsyncable"], "{d}");
    let tempo = d["segments"][0]["tempo"].as_f64().unwrap();
    assert!((1.1..=1.25).contains(&tempo), "audio lebih panjang dipercepat secukupnya, bukan dipotong: {tempo}");
    assert!(d["segments"][1]["translation"].is_null() && d["segments"][1]["error"].as_str().unwrap().contains("subtitle"));
    assert!(d["segments"][2]["error"].as_str().unwrap().contains("1.25"), "alasan jelas: {}", d["segments"][2]["error"]);
    assert!(d["segments"][2]["audio_duration_secs"].as_f64().unwrap() > 5.0 && d["segments"][2]["tempo"].is_null(), "tidak dipotong, tidak masuk trek");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::OK, "trek tetap ada, hening di slot yang tidak muat");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!((m["dubbings"][0]["skipped_count"].as_u64(), m["dubbings"][0]["unsyncable_count"].as_u64()), (Some(1), Some(1)));
}

#[tokio::test]
async fn duplicate_requests_share_one_job_other_voice_conflicts_and_cancel_keeps_partial_work() {
    if !ready() { return; }
    let mut fake = FakeTts::new();
    fake.delay = Duration::from_millis(700);
    fake.info.voices = vec!["satu".into(), "dua".into()];
    let calls = fake.calls.clone();
    let (e, _eng) = env_providers(mock_translation(), Some(Arc::new(fake)), |_| {}).await;
    let (id, _) = ready_media(&e, "d").await;

    let (s1, _, b1) = send(&e.app, post(&format!("/api/media/{id}/dub?voice=satu"))).await;
    let (s2, _, b2) = send(&e.app, post(&format!("/api/media/{id}/dub?voice=satu"))).await;
    assert_eq!((s1, s2), (StatusCode::ACCEPTED, StatusCode::ACCEPTED));
    assert_eq!(as_json(&b1)["id"], as_json(&b2)["id"], "job duplikat dihindari");
    assert_eq!(as_json(&b1)["params"]["voice"], "satu");
    assert_eq!(get_json(&e, "/api/jobs").await.1["items"].as_array().unwrap().iter().filter(|j| j["kind"] == "dub").count(), 1);
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/dub?voice=dua"))).await.0, StatusCode::CONFLICT, "suara lain saat job aktif");
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/dub?voice=tiga"))).await.0, StatusCode::BAD_REQUEST, "suara tidak dikenal provider");

    let jid = as_json(&b1)["id"].as_str().unwrap().to_string();
    for _ in 0..100 {
        if calls.load(Ordering::SeqCst) >= 2 { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(send(&e.app, post(&format!("/api/jobs/{jid}/cancel"))).await.0, StatusCode::OK);
    assert_eq!(wait_until(&e.app, &id, |j| j["id"] == jid.as_str() && done(j)).await["status"], "cancelled");
    let (s, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!(s, StatusCode::OK, "manifest parsial tersimpan saat dibatalkan");
    assert_eq!(statuses(&d), ["ok", "pending", "pending"], "{d}");
    assert!(d["track_file"].is_null(), "trek belum dibangun");
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert_eq!((m["dubbings"][0]["dubbed_count"].as_u64(), m["dubbings"][0]["pending_count"].as_u64()), (Some(1), Some(2)), "ringkasan meta ikut diperbarui saat cancel");
}

#[tokio::test]
async fn switches_missing_or_stale_translation_and_missing_provider_are_rejected() {
    if !ready() { return; }
    let (e, _eng) = env_providers(mock_translation(), mock_tts(), |_| {}).await;
    let (id, _) = media_with_transcript(&e, "e").await;
    enable_dubbing(&e, &id).await;
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/dub"))).await;
    assert_eq!(s, StatusCode::CONFLICT, "tanpa terjemahan");
    assert!(String::from_utf8_lossy(&b).contains("Terjemahan belum tersedia"));
    assert_eq!(translate(&e, &id).await["status"], "succeeded");

    // dubbing OFF per video, lalu terjemahan OFF (dubbing efektif ikut mati)
    send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"dubbing_enabled": false}))).await;
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/dub"))).await.0, StatusCode::CONFLICT);
    send(&e.app, json_req("PUT", &format!("/api/media/{id}/settings"), json!({"translation_enabled": false, "dubbing_enabled": true}))).await;
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/dub"))).await.0, StatusCode::CONFLICT);
    enable_dubbing(&e, &id).await;
    assert_eq!(send(&e.app, post(&format!("/api/media/{id}/dub?voice=suara-asli"))).await.0, StatusCode::BAD_REQUEST, "suara mock hanya mock-tone");
    assert_eq!(send(&e.app, post("/api/media/00000000-0000-0000-0000-000000000000/dub")).await.0, StatusCode::NOT_FOUND);

    // transkrip berubah di disk: terjemahan basi tidak boleh didubbing
    let path = e.dir.join("storage/subtitles").join(&id).join("transcript.json");
    let mut tr: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    tr["segments"][0]["text"] = json!("Teks berubah");
    std::fs::write(&path, serde_json::to_vec(&tr).unwrap()).unwrap();
    let (s, _, b) = send(&e.app, post(&format!("/api/media/{id}/dub"))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(String::from_utf8_lossy(&b).contains("basi"), "{}", String::from_utf8_lossy(&b));
    assert_eq!(get_json(&e, "/api/jobs").await.1["items"].as_array().unwrap().iter().filter(|j| j["kind"] == "dub").count(), 0, "penolakan tidak membuat job");

    // provider TTS tidak dikonfigurasi -> 501
    let (e2, _eng2) = env_providers(mock_translation(), None, |_| {}).await;
    let video = make_clip(&e2.dir.join("fx"), "f.mp4", 3, true);
    let (_, rec) = upload(&e2.app, "f.mp4", &video).await;
    let id2 = rec["id"].as_str().unwrap();
    assert_eq!(send(&e2.app, post(&format!("/api/media/{id2}/dub"))).await.0, StatusCode::NOT_IMPLEMENTED);
    let (_, st) = get_json(&e2, "/api/tts").await;
    assert_eq!((st["configured"].as_bool(), st["provider"].is_null()), (Some(false), true));
}

#[tokio::test]
async fn deleting_dubbing_translation_or_transcript_cascades() {
    if !ready() { return; }
    let (e, _eng) = env_providers(mock_translation(), mock_tts(), |_| {}).await;
    let (id, _) = ready_media(&e, "g").await;
    let audio = e.dir.join("storage/audio").join(&id);
    assert_eq!(dub_and_wait(&e, &id).await["status"], "succeeded");

    // terjemahan berubah (masih segar terhadap transkrip): sidik jari dubbing tidak lagi cocok
    let tpath = e.dir.join("storage/subtitles").join(&id).join("translation.id.json");
    let original = std::fs::read(&tpath).unwrap();
    let mut tr: Value = serde_json::from_slice(&original).unwrap();
    tr["segments"][0]["translation"] = json!("[id] Teks yang lain sama sekali");
    std::fs::write(&tpath, serde_json::to_vec(&tr).unwrap()).unwrap();
    assert_eq!(get_json(&e, &format!("/api/media/{id}/translation?lang=id")).await.0, StatusCode::OK, "terjemahannya sendiri masih segar");
    assert_eq!(get_json(&e, &format!("/api/media/{id}/dubbing")).await.0, StatusCode::NOT_FOUND, "dubbing basi tidak disajikan");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::NOT_FOUND, "trek basi tidak disajikan");
    std::fs::write(&tpath, &original).unwrap();
    assert_eq!(get_json(&e, &format!("/api/media/{id}/dubbing")).await.0, StatusCode::OK);

    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/dubbing?lang=id"))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/dubbing?lang=id"))).await.0, StatusCode::NOT_FOUND);
    assert!(!audio.join("dubbing.id.json").exists() && !audio.join("dubbing.id.m4a").exists() && !audio.join("dubbing.id").exists());
    assert!(get_json(&e, &format!("/api/media/{id}")).await.1["dubbings"].as_array().unwrap().is_empty());

    assert_eq!(dub_and_wait(&e, &id).await["status"], "succeeded", "dapat dibuat ulang setelah dihapus");
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/translation?lang=id"))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&e, &format!("/api/media/{id}/dubbing")).await.0, StatusCode::NOT_FOUND, "hapus terjemahan menghapus dubbingnya");
    assert!(!audio.join("dubbing.id.m4a").exists());
    assert!(get_json(&e, &format!("/api/media/{id}")).await.1["dubbings"].as_array().unwrap().is_empty());

    assert_eq!(translate(&e, &id).await["status"], "succeeded");
    assert_eq!(dub_and_wait(&e, &id).await["status"], "succeeded");
    assert_eq!(send(&e.app, del(&format!("/api/media/{id}/transcript"))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(get_json(&e, &format!("/api/media/{id}/dubbing")).await.0, StatusCode::NOT_FOUND, "hapus transkrip menghapus dubbing");
    assert!(!audio.join("dubbing.id.json").exists() && !audio.join("dubbing.id").exists());
    let (_, m) = get_json(&e, &format!("/api/media/{id}")).await;
    assert!(m["dubbings"].as_array().unwrap().is_empty() && m["translations"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn v04_metadata_without_dubbings_still_loads() {
    if !ffmpeg_ok() { return; }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "old.mp4", 2, true);
    let (_, rec) = upload(&e.app, "old.mp4", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    // metadata persis seperti ditulis v0.4: tanpa dubbings, override tanpa dubbing_enabled
    let path = e.dir.join("storage/uploads").join(&id).join("meta.json");
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    meta.as_object_mut().unwrap().remove("dubbings");
    meta["overrides"] = json!({"translation_enabled": true, "source_language": null, "target_language": "id", "subtitle_mode": null});
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();

    let app2 = genvora_core::build_app(genvora_core::config::Config::local(e.dir.join("storage"))).await.unwrap();
    let (s, _, b) = send(&app2, get(&format!("/api/media/{id}"))).await;
    assert_eq!(s, StatusCode::OK);
    assert!(as_json(&b)["dubbings"].as_array().unwrap().is_empty());
    let r = as_json(&send(&app2, get(&format!("/api/media/{id}/settings"))).await.2);
    assert!(r["overrides"]["dubbing_enabled"].is_null(), "override lama = ikuti global");
    assert_eq!(r["effective"]["dubbing_enabled"], false);
}

// ---------- adapter TTS lokal terhadap worker tiruan ----------

async fn stub_tts(captured: Arc<Mutex<Vec<(String, Value)>>>, echo_key_in_error: bool) -> u16 {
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
                let head = String::from_utf8_lossy(&buf[..p]).to_string();
                let body: Value = serde_json::from_slice(&buf[p + 4..]).unwrap_or(Value::Null);
                if head.starts_with("GET /health") {
                    let _ = sock.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}").await;
                    return;
                }
                cap.lock().unwrap().push((head.clone(), body.clone()));
                if echo_key_in_error {
                    let auth = head.lines().find(|l| l.to_lowercase().starts_with("authorization:")).unwrap_or("").to_string();
                    let payload = json!({"error": format!("Invalid key in {auth}")}).to_string();
                    let _ = sock.write_all(format!("HTTP/1.0 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}", payload.len()).as_bytes()).await;
                    return;
                }
                let wav = tone_wav(body["text"].as_str().unwrap_or("x"), body["language"].as_str().unwrap_or("id"), body["voice"].as_str());
                let _ = sock.write_all(format!("HTTP/1.0 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\n\r\n", wav.len()).as_bytes()).await;
                let _ = sock.write_all(&wav).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn local_adapter_synthesizes_over_http_and_never_leaks_the_api_key() {
    if !ready() { return; }
    let cap = Arc::new(Mutex::new(Vec::new()));
    let port = stub_tts(cap.clone(), false).await;
    let (e, _eng) = env_providers(mock_translation(), None, move |c| {
        c.tts.provider = Some("local".into());
        c.tts.url = Some(format!("http://127.0.0.1:{port}"));
        c.tts.api_key = Some(genvora_core::config::Secret::new("S3CRET-TTS"));
        c.tts.voice = Some("suara-uji".into());
    })
    .await;
    let (id, _) = ready_media(&e, "h").await;
    assert_eq!(dub_and_wait(&e, &id).await["status"], "succeeded");
    let (_, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    assert_eq!((d["provider"].as_str(), d["provider_kind"].as_str(), d["voice"].as_str()), (Some("local"), Some("local"), Some("suara-uji")), "suara bawaan konfigurasi dipakai");
    assert_eq!(statuses(&d), ["ok", "ok", "ok"]);
    let seen = cap.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "satu permintaan per segmen");
    assert!(seen[0].0.contains("Authorization: Bearer S3CRET-TTS"), "key hanya ke worker: {}", seen[0].0);
    assert_eq!((seen[0].1["language"].as_str(), seen[0].1["voice"].as_str(), seen[0].1["text"].as_str()), (Some("id"), Some("suara-uji"), Some("[id] Segmen uji 1")));
    let (_, st) = get_json(&e, "/api/tts").await;
    assert_eq!((st["available"].as_bool(), st["provider"]["kind"].as_str(), st["default_voice"].as_str()), (Some(true), Some("local"), Some("suara-uji")));
    for uri in ["/api/tts".to_string(), format!("/api/media/{id}/dubbing"), format!("/api/media/{id}"), "/api/jobs".to_string(), "/api/health".to_string()] {
        let (_, _, b) = send(&e.app, get(&uri)).await;
        assert!(!String::from_utf8_lossy(&b).contains("S3CRET-TTS"), "{uri} membocorkan API key");
    }

    // worker yang menggemakan key di pesan error: key dibersihkan sebelum ditampilkan
    let bad_port = stub_tts(Arc::new(Mutex::new(Vec::new())), true).await;
    let mut cfg = genvora_core::config::TtsConfig::default();
    cfg.provider = Some("local".into());
    cfg.url = Some(format!("http://127.0.0.1:{bad_port}"));
    cfg.api_key = Some(genvora_core::config::Secret::new("S3CRET-TTS"));
    let provider = genvora_core::tts::build_provider(&cfg).unwrap().unwrap();
    let err = provider.synthesize(SynthesizeRequest { text: "Halo", language: "id", voice: None }).await.unwrap_err().to_string();
    assert!(!err.contains("S3CRET") && !err.contains("Invalid key"), "detail worker dibuang utuh: {err}");
}

/// Menjaga kontrak v0.5: rute dan skema dubbing harus terdokumentasi di OpenAPI.
#[test]
fn openapi_documents_every_v05_route_and_schema() {
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/contracts/openapi.yaml")).unwrap();
    assert!(spec.contains("version: 0.10.0"));
    for path in ["/api/media/{id}/dub", "/api/media/{id}/dubbing", "/api/media/{id}/dubbing/audio", "/api/tts"] {
        assert!(spec.contains(&format!("\n  {path}:")), "OpenAPI belum mendokumentasikan {path}");
    }
    for schema in ["TtsStatus", "TtsProviderInfo", "Dubbing", "DubbedSegment", "DubbingInfo", "DubbedSegmentStatus"] {
        assert!(spec.contains(&format!("\n    {schema}:")), "skema {schema} belum ada");
    }
    // Enum gabungan: kelima jenis job (impor v0.3.1 + terjemahan v0.4 + dubbing v0.5) harus ada
    // di baris JobKind, urutannya bebas.
    let job_kind = spec.lines().find(|l| l.trim_start().starts_with("JobKind:")).expect("skema JobKind belum ada");
    for kind in ["prepare_playback", "transcribe", "import_url", "translate", "dub"] {
        assert!(job_kind.contains(kind), "enum JobKind belum memuat {kind}: {job_kind}");
    }
    assert!(spec.contains("enum: [pending, ok, failed, unsyncable, skipped]"));
    assert!(spec.contains("dubbings: { type: array, items: { $ref: '#/components/schemas/DubbingInfo' }"));
}

#[tokio::test]
async fn provider_outage_stops_after_consecutive_failures_and_retry_recovers() {
    if !ready() { return; }
    let mut fake = FakeTts::new();
    fake.fail_text = Some("uji"); // semua segmen gagal
    let (broken, calls) = (fake.broken.clone(), fake.calls.clone());
    let (e, _eng) = env_providers(mock_translation(), Some(Arc::new(fake)), |_| {}).await;
    let (id, _) = media_with_transcript_secs(&e, "i", 14).await; // 5 segmen fake
    assert_eq!(translate(&e, &id).await["status"], "succeeded");
    enable_dubbing(&e, &id).await;
    let job = dub_and_wait(&e, &id).await;
    assert_eq!(job["status"], "failed");
    assert!(job["error"].as_str().unwrap().contains("gagal berturut-turut"), "{job}");
    let (_, d) = get_json(&e, &format!("/api/media/{id}/dubbing")).await;
    // v0.6 retry bawaan 1 + circuit per panggilan: segmen 1 dicoba dua kali,
    // panggilan pertama segmen 2 adalah kegagalan ketiga dan membuka circuit.
    assert_eq!(statuses(&d), ["failed", "failed", "pending", "pending", "pending"], "berhenti setelah 3 panggilan gagal berturut-turut");
    assert_eq!(calls.load(Ordering::SeqCst), 3, "segmen sisanya tidak dicoba");
    assert!(d["track_file"].is_null());
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::NOT_FOUND, "tanpa segmen berhasil tidak ada trek palsu");

    broken.store(false, Ordering::SeqCst);
    let jid = job["id"].as_str().unwrap().to_string();
    send(&e.app, post(&format!("/api/jobs/{jid}/retry"))).await;
    assert_eq!(wait_until(&e.app, &id, |j| j["id"] == jid.as_str() && j["status"] == "succeeded").await["status"], "succeeded");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/dubbing/audio"))).await.0, StatusCode::OK);
}

#[tokio::test]
async fn switch_turned_off_while_queued_is_honoured_when_the_job_starts() {
    if !ready() { return; }
    let mut fake = FakeTts::new();
    fake.delay = Duration::from_millis(600);
    let calls = fake.calls.clone();
    let (e, _eng) = env_providers(mock_translation(), Some(Arc::new(fake)), |_| {}).await; // concurrency 1
    let (a, _) = ready_media(&e, "j").await;
    let (b, _) = ready_media(&e, "k").await;

    assert_eq!(send(&e.app, post(&format!("/api/media/{a}/dub"))).await.0, StatusCode::ACCEPTED);
    for _ in 0..100 {
        if calls.load(Ordering::SeqCst) >= 1 { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (s, _, body) = send(&e.app, post(&format!("/api/media/{b}/dub"))).await;
    assert_eq!(s, StatusCode::ACCEPTED, "job kedua masuk antrean");
    let jid = as_json(&body)["id"].as_str().unwrap().to_string();
    // saklar dimatikan SELAGI antre: job tidak boleh memanggil provider saat akhirnya mulai
    send(&e.app, json_req("PUT", &format!("/api/media/{b}/settings"), json!({"dubbing_enabled": false}))).await;
    let job = wait_until(&e.app, &b, |j| j["id"] == jid.as_str() && done(j)).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert!(job["error"].as_str().unwrap().contains("dimatikan"), "{job}");
    assert_eq!(calls.load(Ordering::SeqCst), 3, "hanya media pertama yang disintesis");
    assert_eq!(get_json(&e, &format!("/api/media/{b}/dubbing")).await.0, StatusCode::NOT_FOUND);
}
