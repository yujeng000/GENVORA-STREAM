//! Integration test: alur HTTP dasar (media, saklar, validasi). Tanpa membuka port.
mod common;
use axum::{body::Body, http::{header, Request, StatusCode}};
use common::*;
use serde_json::json;

#[tokio::test]
async fn health_is_ok_and_reports_features() {
    let e = env().await;
    let (s, _, b) = send(&e.app, get("/api/health")).await;
    assert_eq!(s, StatusCode::OK);
    let v = as_json(&b);
    assert_eq!(v["status"], "ok");
    assert_eq!(v["features"]["ytdlp"], false);
    assert_eq!(v["features"]["auth_required"], false);
}

#[tokio::test]
async fn translation_toggle_persists_and_cascades_to_subtitle_mode() {
    let e = env().await;
    let (_, _, b) = send(&e.app, get("/api/settings")).await;
    assert_eq!(as_json(&b)["effective"]["playback_mode"], "subtitled");

    let (s, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(true, "both", "id"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["effective"]["playback_mode"], "subtitled");

    let (_, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(false, "both", "id"))).await;
    let v = as_json(&b);
    assert_eq!(v["options"]["translation_enabled"], false);
    assert_eq!(v["effective"]["subtitle_mode"], "original");
    assert_eq!(v["effective"]["playback_mode"], "original");
    assert!(!v.to_string().contains("dubbing"), "field lama tidak diekspos: {v}");

    let (_, _, b) = send(&e.app, json_req("PUT", "/api/settings", settings(true, "off", "../x"))).await;
    assert_eq!(as_json(&b)["options"]["target_language"], "id");

    let (s, _, _) = send(&e.app, json_req("PUT", "/api/settings", settings(true, "bogus", "id"))).await;
    assert!(s.is_client_error());
}

#[tokio::test]
async fn upload_probe_stream_range_delete_and_original_untouched() {
    if !ffmpeg_ok() { return eprintln!("ffmpeg tidak ada, dilewati"); }
    let e = env().await;
    let video = mp4(&e.dir.join("fx"));

    let (s, rec) = upload(&e.app, "../../evil name.mp4", &video).await;
    assert_eq!(s, StatusCode::CREATED, "{rec}");
    assert_eq!(rec["display_name"], "evil name.mp4");
    assert_eq!(rec["file_name"], "original.mp4");
    assert_eq!(rec["browser_playable"], true);
    assert_eq!(rec["info"]["video"]["width"], 160);
    let id = rec["id"].as_str().unwrap().to_string();

    let stored = std::fs::read(e.dir.join("storage/uploads").join(&id).join("original.mp4")).unwrap();
    assert_eq!(stored, video, "file asli harus identik byte-per-byte");

    let (s, h, b) = send(&e.app, get(&format!("/api/media/{id}/stream"))).await;
    assert_eq!((s, b.len()), (StatusCode::OK, video.len()));
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let req = Request::get(format!("/api/media/{id}/stream")).header(header::RANGE, "bytes=0-99").body(Body::empty()).unwrap();
    let (s, h, b) = send(&e.app, req).await;
    assert_eq!((s, b.len()), (StatusCode::PARTIAL_CONTENT, 100));
    assert!(h.contains_key(header::CONTENT_RANGE));

    // video yang sudah bisa diputar tidak membuat job konversi, dan /prepare ditolak
    let (_, _, b) = send(&e.app, get("/api/jobs")).await;
    assert!(as_json(&b)["items"].as_array().unwrap().is_empty());
    let (s, _, _) = send(&e.app, Request::post(format!("/api/media/{id}/prepare")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = send(&e.app, get(&format!("/api/media/{id}/stream"))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rejects_non_video_and_oversized_uploads() {
    if !ffmpeg_ok() { return; }
    let e = env().await;
    let (s, v) = upload(&e.app, "fake.mp4", b"ini bukan video, hanya teks biasa").await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{v}");
    assert_eq!(std::fs::read_dir(e.dir.join("storage/temp")).unwrap().count(), 0);

    let (s, _) = upload(&e.app, "big.mp4", &vec![0u8; 22 * 1024 * 1024]).await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn ids_must_be_uuid_and_source_validation_blocks_ssrf() {
    let e = env().await;
    let (s, _, _) = send(&e.app, get("/api/media/..%2F..%2Fetc/stream")).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "http://169.254.169.254/latest"}))).await;
    assert_eq!(as_json(&b)["ok"], false);
    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "http://127.0.0.1:9/a.mp4"}))).await;
    assert_eq!(as_json(&b)["ok"], false, "loopback harus diblokir secara default");
    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "https://93.184.216.34/a.m3u8"}))).await;
    assert_eq!((as_json(&b)["ok"].as_bool(), as_json(&b)["kind"].as_str()), (Some(true), Some("hls")));
}

#[tokio::test]
async fn dev_flag_allows_loopback_urls() {
    let e = env_with(|c| c.allow_private_urls = true).await;
    let (_, _, b) = send(&e.app, json_req("POST", "/api/sources/validate", json!({"url": "http://127.0.0.1:9000/a.mp4"}))).await;
    assert_eq!(as_json(&b)["ok"], true);
}

/// Menjaga kontrak: setiap rute yang dipasang harus terdokumentasi di OpenAPI.
#[tokio::test]
async fn openapi_documents_every_route() {
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/contracts/openapi.yaml")).unwrap();
    for path in [
        "/api/health", "/api/auth/login", "/api/auth/logout", "/api/auth/me", "/api/settings", "/api/sources/validate",
        "/api/sources/resolve", "/api/sources/import", "/api/uploads", "/api/tus", "/api/tus/{id}", "/api/media", "/api/media/{id}",
        "/api/media/{id}/stream", "/api/media/{id}/thumbnail", "/api/media/{id}/prepare", "/api/media/{id}/trim", "/api/media/{id}/transcribe", "/api/media/{id}/transcript",
        "/api/media/{id}/transcript.vtt", "/api/media/{id}/transcript.srt", "/api/jobs", "/api/jobs/{id}", "/api/jobs/{id}/cancel",
        "/api/jobs/{id}/retry", "/api/events", "/api/relay", "/api/relay/{id}/x",
        "/api/media/{id}/settings", "/api/media/{id}/translate", "/api/media/{id}/translation",
        "/api/media/{id}/subtitle.vtt", "/api/media/{id}/subtitle.srt", "/api/translation",
        "/api/providers", "/api/providers/history", "/api/system/resources", "/api/modules", "/api/modules/start-all",
        "/api/modules/{id}/start", "/api/modules/{id}/stop", "/api/modules/{id}/restart", "/api/modules/{id}/logs",
    ] {
        assert!(spec.contains(&format!("\n  {path}:")), "OpenAPI belum mendokumentasikan {path}");
    }
    // Rute dan skema fitur yang dihapus v0.12.0 tidak boleh terdokumentasi lagi.
    for path in ["/api/media/{id}/dub", "/api/media/{id}/dubbing", "/api/media/{id}/dubbing/audio", "/api/tts"] {
        assert!(!spec.contains(&format!("\n  {path}:")), "OpenAPI masih mendokumentasikan rute lama {path}");
    }
    for schema in ["TtsStatus", "TtsProviderInfo", "TtsProviderStatus", "Dubbing", "DubbingInfo", "DubbedSegment", "DubbedSegmentStatus"] {
        assert!(!spec.contains(&format!("\n    {schema}:")), "OpenAPI masih memuat skema lama {schema}");
    }
}

#[tokio::test]
async fn host_and_origin_guard_blocks_rebinding_and_csrf_but_keeps_dev_and_proxy() {
    let e = env_with(|c| {
        c.cors_origins = vec!["http://localhost:5173".into(), "http://127.0.0.1:5173".into()];
        c.allowed_hosts = vec!["genvora.contoh.com".into()];
    })
    .await;
    let with_host = |h: &str| Request::get("/api/health").header(header::HOST, h).body(Body::empty()).unwrap();

    // DNS rebinding: nama asing ditolak walau endpointnya publik.
    let (s, h, b) = send(&e.app, with_host("jahat.contoh.com:8080")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(as_json(&b)["error"]["code"], "forbidden");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "header keamanan juga untuk 403");
    for h in ["localhost:8080", "127.0.0.1:8080", "[::1]:8080", "genvora.contoh.com"] {
        assert_eq!(send(&e.app, with_host(h)).await.0, StatusCode::OK, "{h}");
    }
    assert_eq!(send(&e.app, get("/api/health")).await.0, StatusCode::OK, "tanpa Host: klien non-browser");

    fn validate(host: Option<&str>, origin: Option<&str>) -> Request<Body> {
        let mut r = Request::post("/api/sources/validate").header(header::CONTENT_TYPE, "application/json");
        if let Some(h) = host { r = r.header(header::HOST, h); }
        if let Some(o) = origin { r = r.header(header::ORIGIN, o); }
        r.body(Body::from(json!({ "url": "::" }).to_string())).unwrap()
    }
    // CSRF lintas situs, origin buram, aplikasi lokal lain, dan tanpa Host pun ditolak.
    for (h, o) in [
        (Some("127.0.0.1:8080"), Some("https://jahat.contoh.com")),
        (Some("127.0.0.1:8080"), Some("null")),
        (Some("127.0.0.1:8080"), Some("http://localhost:9999")),
        (Some("localhost:8080"), Some("http://localhost:9999")),
        (None, Some("https://jahat.contoh.com")),
    ] {
        assert_eq!(send(&e.app, validate(h, o)).await.0, StatusCode::FORBIDDEN, "{h:?} {o:?}");
    }
    // Same-origin, proxy Vite, origin dev langsung, reverse proxy ber-Host asli, dan curl.
    for (h, o) in [
        (Some("127.0.0.1:8080"), Some("http://127.0.0.1:8080")),
        (Some("localhost:5173"), Some("http://localhost:5173")),
        (Some("127.0.0.1:8080"), Some("http://localhost:5173")),
        (Some("127.0.0.1:8080"), Some("http://127.0.0.1:5173")),
        (Some("genvora.contoh.com"), Some("https://genvora.contoh.com")),
        (Some("127.0.0.1:8080"), None),
        (None, None),
    ] {
        assert_eq!(send(&e.app, validate(h, o)).await.0, StatusCode::OK, "{h:?} {o:?}");
    }

    // GET lintas origin tetap urusan CORS (tanpa izin baca), preflight dev tetap jalan.
    let req = Request::get("/api/health").header(header::HOST, "127.0.0.1:8080").header(header::ORIGIN, "https://jahat.contoh.com").body(Body::empty()).unwrap();
    let (s, h, _) = send(&e.app, req).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!h.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    let req = Request::builder().method("OPTIONS").uri("/api/settings")
        .header(header::HOST, "127.0.0.1:8080").header(header::ORIGIN, "http://localhost:5173")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "PUT").body(Body::empty()).unwrap();
    let (s, h, _) = send(&e.app, req).await;
    assert!(s.is_success(), "preflight dev: {s}");
    assert_eq!(h[header::ACCESS_CONTROL_ALLOW_ORIGIN], "http://localhost:5173");
}

#[tokio::test]
async fn security_and_cache_headers_for_api_and_spa() {
    let e = env_with(|c| {
        let web = c.storage_dir.parent().unwrap().join("web");
        std::fs::create_dir_all(web.join("assets")).unwrap();
        std::fs::write(web.join("index.html"), "<!doctype html><title>GenVora</title>").unwrap();
        std::fs::write(web.join("assets/index-Ab12Cd34.js"), "console.log(1)").unwrap();
        c.web_dir = Some(web);
    })
    .await;

    let (s, h, _) = send(&e.app, get("/api/health")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(h[header::REFERRER_POLICY], "same-origin");
    assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
    assert!(!h.contains_key(header::CONTENT_SECURITY_POLICY), "CSP khusus halaman");

    for uri in ["/", "/antrean", "/index.html"] {
        let (s, h, _) = send(&e.app, get(uri)).await;
        assert_eq!(s, StatusCode::OK, "{uri}");
        let csp = h[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("script-src 'self'") && csp.contains("frame-ancestors 'none'") && csp.contains("media-src 'self' blob: http: https:"), "{csp}");
        assert_eq!(h[header::CACHE_CONTROL], "no-cache", "{uri}");
        assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
    }
    let (s, h, _) = send(&e.app, get("/assets/index-Ab12Cd34.js")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CACHE_CONTROL], "public, max-age=31536000, immutable");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    // Aset hilang dijawab fallback index; tidak boleh ikut abadi.
    let (_, h, _) = send(&e.app, get("/assets/hilang.js")).await;
    assert_eq!(h[header::CACHE_CONTROL], "no-cache");
}
