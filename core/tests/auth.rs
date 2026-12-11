mod common;
use axum::{body::Body, http::{header, Request, StatusCode}};
use common::*;
use serde_json::json;

const PW: &str = "kata-sandi-kuat";

fn cookie_of(h: &axum::http::HeaderMap) -> String {
    let raw = h.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    raw.split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn api_is_protected_when_password_is_set() {
    let e = env_with(|c| c.password = Some(PW.into())).await;

    // publik
    let (s, _, b) = send(&e.app, get("/api/health")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(as_json(&b)["features"]["auth_required"], true);
    let (_, _, b) = send(&e.app, get("/api/auth/me")).await;
    assert_eq!(as_json(&b)["authenticated"], false);

    // terlindungi
    for uri in ["/api/media", "/api/settings", "/api/jobs", "/api/events", "/api/media/00000000-0000-0000-0000-000000000000/stream"] {
        let (s, _, _) = send(&e.app, get(uri)).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri} harus butuh login");
    }
    let (s, _, _) = send(&e.app, json_req("PUT", "/api/settings", settings(true, false, "both", "id"))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = send(&e.app, Request::post("/api/tus").header("tus-resumable", "1.0.0").header("upload-length", "10").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // kata sandi salah
    let (s, h, _) = send(&e.app, json_req("POST", "/api/auth/login", json!({"password": "salah-banget"}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(!h.contains_key(header::SET_COOKIE));

    // login benar -> cookie aman
    let (s, h, _) = send(&e.app, json_req("POST", "/api/auth/login", json!({"password": PW}))).await;
    assert_eq!(s, StatusCode::OK);
    let raw = h.get(header::SET_COOKIE).unwrap().to_str().unwrap().to_string();
    assert!(raw.contains("HttpOnly") && raw.contains("SameSite=Strict"), "{raw}");
    let cookie = cookie_of(&h);

    let authed = |uri: &str| Request::get(uri).header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    let (s, _, _) = send(&e.app, authed("/api/media")).await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, b) = send(&e.app, authed("/api/auth/me")).await;
    assert_eq!(as_json(&b)["authenticated"], true);

    // token palsu ditolak
    let fake = Request::get("/api/media").header(header::COOKIE, "gv_session=deadbeef").body(Body::empty()).unwrap();
    assert_eq!(send(&e.app, fake).await.0, StatusCode::UNAUTHORIZED);

    // logout mencabut sesi di server
    let out = Request::post("/api/auth/logout").header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    assert_eq!(send(&e.app, out).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&e.app, authed("/api/media")).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_is_rate_limited() {
    let e = env_with(|c| c.password = Some(PW.into())).await;
    for _ in 0..8 {
        let (s, _, _) = send(&e.app, json_req("POST", "/api/auth/login", json!({"password": "salah-terus"}))).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    // percobaan ke-9 diblokir, bahkan dengan kata sandi benar
    let (s, _, _) = send(&e.app, json_req("POST", "/api/auth/login", json!({"password": PW}))).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn no_password_means_open_access() {
    let e = env().await;
    let (s, _, _) = send(&e.app, get("/api/media")).await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, b) = send(&e.app, get("/api/auth/me")).await;
    assert_eq!((as_json(&b)["auth_required"].as_bool(), as_json(&b)["authenticated"].as_bool()), (Some(false), Some(true)));
}
