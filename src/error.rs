use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum ContextGuardError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("request body exceeded configured limit")]
    RequestTooLarge,
    #[error("failed to read request body: {0}")]
    Body(#[from] axum::extract::rejection::BytesRejection),
    #[error("json payload error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("url error: {0}")]
    Url(#[from] url::ParseError),
    #[error("upstream request failed: {0}")]
    Upstream(#[from] reqwest::Error),
    #[error("proxy response build failed: {0}")]
    ResponseBuild(String),
}

impl IntoResponse for ContextGuardError {
    fn into_response(self) -> Response {
        let status = match self {
            ContextGuardError::Config(_) | ContextGuardError::Json(_) => StatusCode::BAD_REQUEST,
            ContextGuardError::RequestTooLarge | ContextGuardError::Body(_) => {
                StatusCode::PAYLOAD_TOO_LARGE
            }
            ContextGuardError::Url(_) => StatusCode::BAD_GATEWAY,
            ContextGuardError::Upstream(_) | ContextGuardError::ResponseBuild(_) => {
                StatusCode::BAD_GATEWAY
            }
        };

        let body = Json(json!({
            "error": self.to_string(),
        }));

        (status, body).into_response()
    }
}
