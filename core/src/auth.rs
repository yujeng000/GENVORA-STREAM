//! Autentikasi kata sandi tunggal dengan sesi cookie.
//!
//! - Cookie `gv_session`: HttpOnly, SameSite=Strict (dan Secure bila `GENVORA_COOKIE_SECURE=1`).
//! - Token acak 244-bit; yang disimpan di DB hanya hash SHA-256-nya.
//! - Percobaan login gagal dibatasi (anti brute force).
//! Cookie dipakai (bukan header) agar `<video>` dan `EventSource` ikut terautentikasi.
use crate::{db::now_secs, error::ApiError, SharedState};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const COOKIE: &str = "gv_session";
const MAX_FAILS: usize = 8;
const FAIL_WINDOW: Duration = Duration::from_secs(600);

pub struct Auth {
    password_hash: Option<[u8; 32]>,
    secure: bool,
    ttl: u64,
    failures: Mutex<VecDeque<Instant>>,
}

fn sha256(input: &[u8]) -> [u8; 32] {
    Sha256::digest(input).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Perbandingan waktu-konstan.
fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Auth {
    pub fn new(password: Option<&str>, secure: bool, ttl: u64) -> Self {
        Self { password_hash: password.map(|p| sha256(p.as_bytes())), secure, ttl, failures: Mutex::new(VecDeque::new()) }
    }

    pub fn required(&self) -> bool {
        self.password_hash.is_some()
    }

    fn check_rate_limit(&self) -> Result<(), ApiError> {
        let mut f = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        while f.front().map(|t| t.elapsed() > FAIL_WINDOW).unwrap_or(false) {
            f.pop_front();
        }
        if f.len() >= MAX_FAILS {
            return Err(ApiError::TooManyRequests("Terlalu banyak percobaan gagal. Coba lagi beberapa menit lagi.".into()));
        }
        Ok(())
    }

    fn record_failure(&self) {
        self.failures.lock().unwrap_or_else(|p| p.into_inner()).push_back(Instant::now());
    }

    fn password_ok(&self, input: &str) -> bool {
        match &self.password_hash {
            Some(h) => ct_eq(h, &sha256(input.as_bytes())),
            None => true,
        }
    }

    fn set_cookie(&self, token: &str, max_age: u64) -> HeaderValue {
        let secure = if self.secure { "; Secure" } else { "" };
        HeaderValue::from_str(&format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}")).unwrap()
    }
}

fn token_from(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').filter_map(|kv| kv.trim().split_once('=')).find(|(k, _)| *k == COOKIE).map(|(_, v)| v.to_string())
}

async fn session_valid(st: &SharedState, token: &str) -> bool {
    let h = hex(&sha256(token.as_bytes()));
    let now = now_secs() as i64;
    st.db
        .call(move |c| c.query_row("SELECT COUNT(*) FROM sessions WHERE token_hash=?1 AND expires_at>?2", rusqlite::params![h, now], |r| r.get::<_, i64>(0)))
        .await
        .map(|n| n > 0)
        .unwrap_or(false)
}

/// Middleware: melindungi semua `/api/*` kecuali endpoint publik.
pub async fn require_auth(State(st): State<SharedState>, req: Request, next: Next) -> Response {
    if !st.auth.required() {
        return next.run(req).await;
    }
    let path = req.uri().path();
    let public = !path.starts_with("/api/") || matches!(path, "/api/health" | "/api/auth/login" | "/api/auth/logout" | "/api/auth/me");
    if public {
        return next.run(req).await;
    }
    match token_from(req.headers()) {
        Some(t) if session_valid(&st, &t).await => next.run(req).await,
        _ => ApiError::Unauthorized.into_response(),
    }
}

#[derive(Deserialize)]
pub struct LoginReq {
    password: String,
}

pub async fn login(State(st): State<SharedState>, Json(req): Json<LoginReq>) -> Result<Response, ApiError> {
    if !st.auth.required() {
        return Ok(Json(json!({ "auth_required": false, "authenticated": true })).into_response());
    }
    st.auth.check_rate_limit()?;
    if !st.auth.password_ok(&req.password) {
        st.auth.record_failure();
        return Err(ApiError::Unauthorized);
    }
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let (h, now, exp) = (hex(&sha256(token.as_bytes())), now_secs() as i64, (now_secs() + st.auth.ttl) as i64);
    st.db
        .call(move |c| {
            c.execute("DELETE FROM sessions WHERE expires_at<=?1", [now])?;
            c.execute("INSERT INTO sessions (token_hash, created_at, expires_at) VALUES (?1, ?2, ?3)", rusqlite::params![h, now, exp])
        })
        .await?;
    st.auth.failures.lock().unwrap_or_else(|p| p.into_inner()).clear();
    let mut res = Json(json!({ "auth_required": true, "authenticated": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, st.auth.set_cookie(&token, st.auth.ttl));
    Ok(res)
}

pub async fn logout(State(st): State<SharedState>, headers: HeaderMap) -> Result<Response, ApiError> {
    if let Some(t) = token_from(&headers) {
        let h = hex(&sha256(t.as_bytes()));
        st.db.call(move |c| c.execute("DELETE FROM sessions WHERE token_hash=?1", [h])).await?;
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().insert(header::SET_COOKIE, st.auth.set_cookie("", 0));
    Ok(res)
}

pub async fn me(State(st): State<SharedState>, headers: HeaderMap) -> Json<serde_json::Value> {
    let required = st.auth.required();
    let authenticated = if required {
        match token_from(&headers) {
            Some(t) => session_valid(&st, &t).await,
            None => false,
        }
    } else {
        true
    };
    Json(json!({ "auth_required": required, "authenticated": authenticated }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_compare_and_hex() {
        let a = sha256(b"rahasia123");
        assert!(ct_eq(&a, &sha256(b"rahasia123")));
        assert!(!ct_eq(&a, &sha256(b"rahasia124")));
        assert_eq!(hex(&[0, 15, 255]), "000fff");
    }

    #[test]
    fn parses_session_cookie() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("a=1; gv_session=abc123; b=2"));
        assert_eq!(token_from(&h).as_deref(), Some("abc123"));
        assert_eq!(token_from(&HeaderMap::new()), None);
    }

    #[test]
    fn rate_limit_blocks_after_max_failures() {
        let a = Auth::new(Some("password-benar"), false, 60);
        for _ in 0..MAX_FAILS {
            assert!(a.check_rate_limit().is_ok());
            a.record_failure();
        }
        assert!(matches!(a.check_rate_limit(), Err(ApiError::TooManyRequests(_))));
    }
}
