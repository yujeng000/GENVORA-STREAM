use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Unauthorized,
    NotFound,
    Conflict(String),
    Precondition(String),
    TooLarge(u64),
    Unsupported(String),
    TooManyRequests(String),
    Disabled(String),
    /// Modul/layanan lokal di luar Core gagal; pesan sudah aman untuk pengguna.
    Upstream(String),
    Internal(String),
}

impl ApiError {
    /// Pesan singkat yang aman ditampilkan ke pengguna (tanpa detail internal).
    pub fn user_message(&self) -> String {
        match self {
            ApiError::BadRequest(m) | ApiError::Conflict(m) | ApiError::Precondition(m) | ApiError::Unsupported(m) | ApiError::TooManyRequests(m) | ApiError::Disabled(m) | ApiError::Upstream(m) => m.clone(),
            ApiError::TooLarge(max) => format!("File melebihi batas {} MB", max / (1024 * 1024)),
            ApiError::Unauthorized => "Perlu masuk terlebih dahulu".into(),
            ApiError::NotFound => "Data tidak ditemukan".into(),
            ApiError::Internal(_) => "Terjadi kesalahan pada server".into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, "bad_request", m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized", "Perlu masuk terlebih dahulu".into()),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found", "Data tidak ditemukan".into()),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, "conflict", m),
            ApiError::Precondition(m) => (StatusCode::PRECONDITION_FAILED, "precondition_failed", m),
            ApiError::TooLarge(max) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!("File melebihi batas {} MB", max / (1024 * 1024)),
            ),
            ApiError::Unsupported(m) => (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media", m),
            ApiError::TooManyRequests(m) => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests", m),
            ApiError::Disabled(m) => (StatusCode::NOT_IMPLEMENTED, "feature_disabled", m),
            ApiError::Upstream(m) => (StatusCode::BAD_GATEWAY, "upstream", m),
            ApiError::Internal(detail) => {
                // Detail hanya ke log, tidak dibocorkan ke klien.
                tracing::error!("internal error: {detail}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal", "Terjadi kesalahan pada server".into())
            }
        };
        (status, Json(json!({ "error": { "code": code, "message": message } }))).into_response()
    }
}

impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        ApiError::Internal(e.to_string())
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        ApiError::Internal(format!("database: {e}"))
    }
}
