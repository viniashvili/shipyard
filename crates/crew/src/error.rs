//! Unified error type: maps to the API status/body and carries machine-readable codes (e.g. NEEDS_GIT).

use std::fmt;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

#[derive(Debug)]
pub struct Coded {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for Coded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Coded {}

pub fn coded(code: &'static str, message: impl Into<String>) -> anyhow::Error {
    Coded {
        code,
        message: message.into(),
    }
    .into()
}

/// API-facing error. Deliberately not `std::error::Error`, so any `anyhow`-convertible error can use `?`.
#[derive(Debug)]
pub enum Error {
    NotFound(String),
    Conflict(String),
    Forbidden(String),
    /// Bad input: 400 without a code.
    Invalid(String),
    Coded {
        code: &'static str,
        message: String,
    },
    Other(anyhow::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn not_found(msg: impl Into<String>) -> Self {
        Error::NotFound(msg.into())
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        Error::Conflict(msg.into())
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Error::Forbidden(msg.into())
    }
    pub fn invalid(msg: impl Into<String>) -> Self {
        Error::Invalid(msg.into())
    }

    pub fn code(&self) -> Option<&'static str> {
        match self {
            Error::NotFound(_) => Some("NOT_FOUND"),
            Error::Conflict(_) => Some("CONFLICT"),
            Error::Forbidden(_) => Some("FORBIDDEN"),
            Error::Invalid(_) | Error::Other(_) => None,
            Error::Coded { code, .. } => Some(code),
        }
    }

    pub fn status(&self) -> StatusCode {
        match self.code() {
            Some("NOT_FOUND") => StatusCode::NOT_FOUND,
            Some("CONFLICT") => StatusCode::CONFLICT,
            Some("FORBIDDEN") => StatusCode::FORBIDDEN,
            _ => StatusCode::BAD_REQUEST,
        }
    }

    pub fn into_anyhow(self) -> anyhow::Error {
        match self {
            Error::NotFound(m) => coded("NOT_FOUND", m),
            Error::Conflict(m) => coded("CONFLICT", m),
            Error::Forbidden(m) => coded("FORBIDDEN", m),
            Error::Invalid(m) => anyhow::Error::msg(m),
            Error::Coded { code, message } => coded(code, message),
            Error::Other(e) => e,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(m) | Error::Conflict(m) | Error::Forbidden(m) | Error::Invalid(m) => {
                f.write_str(m)
            }
            Error::Coded { message, .. } => f.write_str(message),
            Error::Other(e) => fmt::Display::fmt(e, f),
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        let e: anyhow::Error = e.into();
        // Report the outermost message (including any `.context()`), as the old API did.
        let message = e.to_string();
        match e.downcast_ref::<Coded>() {
            Some(c) => match c.code {
                "NOT_FOUND" => Error::NotFound(message),
                "CONFLICT" => Error::Conflict(message),
                "FORBIDDEN" => Error::Forbidden(message),
                code => Error::Coded { code, message },
            },
            None => Error::Other(e),
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.status(),
            Json(json!({ "error": self.to_string(), "code": self.code() })),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn body(e: impl Into<Error>) -> (StatusCode, serde_json::Value) {
        let r = e.into().into_response();
        let status = r.status();
        let bytes = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn codes_map_to_status_and_body() {
        for (code, status) in [
            ("NOT_FOUND", 404),
            ("CONFLICT", 409),
            ("FORBIDDEN", 403),
            ("NEEDS_GIT", 400),
            ("OTHER", 400),
        ] {
            let (s, v) = body(coded(code, "boom")).await;
            assert_eq!(s.as_u16(), status, "{code}");
            assert_eq!(v, json!({ "error": "boom", "code": code }));
        }
    }

    #[tokio::test]
    async fn context_message_is_kept() {
        use anyhow::Context;
        let e = Err::<(), _>(coded("NOT_FOUND", "inner"))
            .context("outer")
            .unwrap_err();
        let (s, v) = body(e).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        assert_eq!(v, json!({ "error": "outer", "code": "NOT_FOUND" }));
    }

    #[tokio::test]
    async fn plain_errors_are_400_with_null_code() {
        let (s, v) = body(anyhow::anyhow!("nope")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert_eq!(v, json!({ "error": "nope", "code": null }));
        let (s, v) = body(Error::invalid("bad")).await;
        assert_eq!(
            (s, v),
            (
                StatusCode::BAD_REQUEST,
                json!({ "error": "bad", "code": null })
            )
        );
        let (s, _) = body(std::io::Error::other("io")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn variants_match_coded_anyhow() {
        let (s, v) = body(Error::not_found("gone")).await;
        assert_eq!(
            (s, v),
            (
                StatusCode::NOT_FOUND,
                json!({ "error": "gone", "code": "NOT_FOUND" })
            )
        );
        assert_eq!(Error::conflict("x").status(), StatusCode::CONFLICT);
        assert_eq!(Error::forbidden("x").status(), StatusCode::FORBIDDEN);
        let round: Error = Error::conflict("c").into_anyhow().into();
        assert!(matches!(round, Error::Conflict(m) if m == "c"));
    }
}
