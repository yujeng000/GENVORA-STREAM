//! Relay HLS: diuji terhadap server sumber palsu di loopback (GENVORA_ALLOW_PRIVATE_URLS=true hanya di test).
mod common;
use axum::{
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get as rget,
    Router,
};
use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Seen {
    referers: Vec<Option<String>>,
    ranges: Vec<Option<String>>,
}

async fn upstream() -> (String, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s1 = seen.clone();
    let seg = move |h: HeaderMap| {
        let s = s1.clone();
        async move {
            let mut g = s.lock().unwrap();
            g.referers.push(h.get(header::REFERER).and_then(|v| v.to_str().ok()).map(str::to_string));
            g.ranges.push(h.get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_string));
            drop(g);
            if h.get(header::REFERER).and_then(|v| v.to_str().ok()) != Some("https://site.example/watch") {
                return (StatusCode::FORBIDDEN, "no").into_response();
            }
            if h.contains_key(header::RANGE) {
                return (StatusCode::PARTIAL_CONTENT, [(header::CONTENT_TYPE, "video/mp2t"), (header::CONTENT_RANGE, "bytes 0-3/8")], "SEG1").into_response();
            }
            ([(header::CONTENT_TYPE, "video/mp2t")], "SEG1SEG2").into_response()
        }
    };
    let app = Router::new()
        .route("/v/master.m3u8", rget(|| async {
            ([(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")], "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nmedia.m3u8\n")
        }))
        .route("/v/media.m3u8", rget(|| async {
            ([(header::CONTENT_TYPE, "application/x-mpegURL")], "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:4,\nseg1.ts\n#EXT-X-ENDLIST\n")
        }))
        .route("/v/key.bin", rget(|| async { "0123456789abcdef" }))
        .route("/v/seg1.ts", rget(seg))
        .route("/v/html.ts", rget(|| async { ([(header::CONTENT_TYPE, "text/html")], "<script>alert(1)</script>") }))
        .route("/v/fake.m3u8", rget(|| async { ([(header::CONTENT_TYPE, "text/html")], "<html>login</html>") }))
        .route("/v/redir.ts", rget(|| async { (StatusCode::FOUND, [(header::LOCATION, "/v/seg1.ts")]).into_response() }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

async fn relay_env() -> Env {
    env_with(|c| {
        c.relay_enabled = true;
        c.allow_private_urls = true; // hanya agar test dapat memakai server loopback
    })
    .await
}

async fn create(e: &Env, body: Value) -> (StatusCode, Value) {
    let (s, _, b) = send(&e.app, json_req("POST", "/api/relay", body)).await;
    (s, as_json(&b))
}

/// Ambil satu URL hasil tulis ulang dari playlist (baris non-komentar pertama atau nilai URI="...").
fn first_ref(pl: &str) -> String {
    for l in pl.lines() {
        if !l.starts_with('#') && !l.trim().is_empty() {
            return l.to_string();
        }
    }
    panic!("tidak ada URL di playlist: {pl}");
}

fn uri_attr(pl: &str) -> String {
    let i = pl.find("URI=\"").unwrap() + 5;
    pl[i..i + pl[i..].find('"').unwrap()].to_string()
}

#[tokio::test]
async fn disabled_by_default() {
    let e = env().await;
    let (s, v) = create(&e, json!({ "url": "https://93.184.216.34/a.m3u8" })).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED, "{v}");
    let (_, _, b) = send(&e.app, get("/api/health")).await;
    assert_eq!(as_json(&b)["features"]["relay"], false);
}

#[tokio::test]
async fn private_targets_are_refused_unless_dev_flag() {
    let e = env_with(|c| c.relay_enabled = true).await;
    for u in ["http://127.0.0.1:9/a.m3u8", "http://169.254.169.254/a.m3u8", "http://localhost/a.m3u8", "http://[::1]/a.m3u8", "file:///etc/passwd"] {
        let (s, v) = create(&e, json!({ "url": u })).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{u}: {v}");
    }
}

#[tokio::test]
async fn rewrites_playlists_and_forwards_referer_and_range() {
    let (base, seen) = upstream().await;
    let e = relay_env().await;
    let (s, v) = create(&e, json!({ "url": format!("{base}/v/master.m3u8"), "referer": "https://site.example/watch" })).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["kind"], "hls");
    let play = v["play_url"].as_str().unwrap();
    assert!(play.starts_with("/api/relay/"));

    // master -> media -> segmen, semuanya lewat relay
    let (s, h, b) = send(&e.app, get(play)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CONTENT_TYPE], "application/vnd.apple.mpegurl");
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    let master = String::from_utf8(b).unwrap();
    assert!(!master.contains("media.m3u8\n") && !master.contains(&base), "{master}");
    let (s, _, b) = send(&e.app, get(&first_ref(&master))).await;
    assert_eq!(s, StatusCode::OK);
    let media = String::from_utf8(b).unwrap();
    assert!(!media.contains("seg1.ts\n") && !media.contains("key.bin\""), "{media}");

    let (s, _, key) = send(&e.app, get(&uri_attr(&media))).await;
    assert_eq!((s, key.as_slice()), (StatusCode::OK, b"0123456789abcdef".as_slice()));

    let seg = first_ref(&media);
    let (s, h, b) = send(&e.app, get(&seg)).await;
    assert_eq!((s, b.as_slice()), (StatusCode::OK, b"SEG1SEG2".as_slice()));
    assert_eq!(h[header::CONTENT_TYPE], "video/mp2t");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

    let mut r = get(&seg);
    r.headers_mut().insert(header::RANGE, "bytes=0-3".parse().unwrap());
    let (s, h, b) = send(&e.app, r).await;
    assert_eq!((s, b.as_slice()), (StatusCode::PARTIAL_CONTENT, b"SEG1".as_slice()));
    assert_eq!(h[header::CONTENT_RANGE], "bytes 0-3/8");

    let g = seen.lock().unwrap();
    assert!(g.referers.iter().all(|r| r.as_deref() == Some("https://site.example/watch")), "Referer harus diteruskan: {:?}", g.referers);
    assert_eq!(g.ranges.last().unwrap().as_deref(), Some("bytes=0-3"));
}

#[tokio::test]
async fn missing_referer_is_reported_as_upstream_error() {
    let (base, _) = upstream().await;
    let e = relay_env().await;
    let (_, v) = create(&e, json!({ "url": format!("{base}/v/seg1.ts"), "kind": "direct" })).await;
    let (s, _, b) = send(&e.app, get(v["play_url"].as_str().unwrap())).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    assert!(as_json(&b)["error"]["message"].as_str().unwrap().contains("403"));
}

#[tokio::test]
async fn tampered_or_foreign_urls_are_rejected() {
    let (base, _) = upstream().await;
    let e = relay_env().await;
    let (_, v) = create(&e, json!({ "url": format!("{base}/v/master.m3u8") })).await;
    let play = v["play_url"].as_str().unwrap().to_string();

    // tanda tangan salah
    let bad_sig = play.rsplit_once("&s=").unwrap().0.to_string() + "&s=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    assert_eq!(send(&e.app, get(&bad_sig)).await.0, StatusCode::FORBIDDEN);

    // URL lain dengan tanda tangan asli: ditolak (bukan proxy terbuka)
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
    let sig = play.rsplit_once("&s=").unwrap().1;
    let id = play.split('/').nth(3).unwrap();
    let other = format!("/api/relay/{id}/x?u={}&s={sig}", B64.encode("http://127.0.0.1:1/other"));
    assert_eq!(send(&e.app, get(&other)).await.0, StatusCode::FORBIDDEN);

    // sesi lain dengan tanda tangan yang sama: ditolak
    let (_, v2) = create(&e, json!({ "url": format!("{base}/v/master.m3u8") })).await;
    let id2 = v2["id"].as_str().unwrap();
    let cross = play.replace(id, id2);
    assert_eq!(send(&e.app, get(&cross)).await.0, StatusCode::FORBIDDEN);

    // sesi tidak ada
    let ghost = play.replace(id, "00000000000000000000000000000000");
    assert_eq!(send(&e.app, get(&ghost)).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn html_is_never_served_as_html_and_fake_playlists_are_rejected() {
    let (base, _) = upstream().await;
    let e = relay_env().await;
    let (_, v) = create(&e, json!({ "url": format!("{base}/v/html.ts"), "kind": "direct" })).await;
    let (s, h, b) = send(&e.app, get(v["play_url"].as_str().unwrap())).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(h[header::CONTENT_SECURITY_POLICY], "sandbox");
    assert_eq!(b, b"<script>alert(1)</script>");

    let (_, v) = create(&e, json!({ "url": format!("{base}/v/fake.m3u8") })).await;
    let (s, _, b) = send(&e.app, get(v["play_url"].as_str().unwrap())).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY, "{}", String::from_utf8_lossy(&b));
}

#[tokio::test]
async fn redirects_are_followed_manually_with_headers_kept() {
    // Tiap hop redirect divalidasi url_guard::check yang sama dengan hop pertama (diuji di url_guard);
    // di sini dipastikan jalur redirect berfungsi dan Referer tetap dikirim.
    let (base, seen) = upstream().await;
    let e = relay_env().await;
    let (_, v) = create(&e, json!({ "url": format!("{base}/v/redir.ts"), "kind": "direct", "referer": "https://site.example/watch" })).await;
    let (s, _, b) = send(&e.app, get(v["play_url"].as_str().unwrap())).await;
    assert_eq!((s, b.as_slice()), (StatusCode::OK, b"SEG1SEG2".as_slice()));
    assert_eq!(seen.lock().unwrap().referers.len(), 1);
}

#[tokio::test]
async fn header_inputs_are_validated() {
    let e = relay_env().await;
    for body in [
        json!({ "url": "https://93.184.216.34/a.m3u8", "referer": "javascript:alert(1)" }),
        json!({ "url": "https://93.184.216.34/a.m3u8", "referer": "https://a/\r\nX: y" }),
        json!({ "url": "https://93.184.216.34/a.m3u8", "user_agent": "a\nb" }),
        json!({ "url": "https://93.184.216.34/a.m3u8", "kind": "bogus" }),
    ] {
        assert_eq!(create(&e, body.clone()).await.0, StatusCode::BAD_REQUEST, "{body}");
    }
}
