use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};
use bytes::Bytes;
use futures_util::TryStreamExt;
use reqwest::Client;
use serde_json::json;
use tracing::debug;
use url::Url;

use crate::{
    config::{Config, ProviderKind},
    error::ContextGuardError,
    metrics::MetricsRecorder,
    optimize::{OptimizationPipeline, OptimizedBody},
};

const HEADER_PROVIDER: &str = "x-contextguard-provider";
const HEADER_SELECTED_PROVIDER: &str = "x-contextguard-selected-provider";
const HEADER_OPTIMIZED: &str = "x-contextguard-optimized";
const HEADER_SAVED_TOKENS: &str = "x-contextguard-estimated-tokens-saved";
const HEADER_DEDUPE_HITS: &str = "x-contextguard-dedupe-hits";
const HEADER_AST_COMPACTIONS: &str = "x-contextguard-ast-compactions";

#[derive(Debug)]
pub struct AppState {
    pub config: Arc<Config>,
    pub client: Client,
    pub metrics: MetricsRecorder,
    pub pipeline: OptimizationPipeline,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let config = Arc::new(config);
        let client = Client::builder()
            .http2_adaptive_window(true)
            .tcp_nodelay(true)
            .build()
            .expect("valid reqwest client");
        let metrics = MetricsRecorder::new(config.estimated_usd_per_million_tokens);
        let pipeline = OptimizationPipeline::new(Arc::clone(&config));

        Self {
            config,
            client,
            metrics,
            pipeline,
        }
    }
}

pub fn router(state: Arc<AppState>) -> Router {
    let body_limit = state.config.max_body_bytes;

    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/config", get(config))
        .route("/api/v1/stats", get(stats))
        .route("/providers/{provider}/{*path}", any(proxy_named_provider))
        .route("/{*path}", any(proxy_default_provider))
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({ "status": "ok" })))
}

async fn config(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.config.sanitized())
}

async fn stats(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.metrics.snapshot())
}

async fn proxy_default_provider(
    State(state): State<Arc<AppState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ContextGuardError> {
    let provider = headers
        .get(HEADER_PROVIDER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.parse())
        .transpose()?
        .unwrap_or(state.config.default_provider);

    proxy_request(state, provider, uri, method, headers, body).await
}

async fn proxy_named_provider(
    State(state): State<Arc<AppState>>,
    Path((provider, path)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ContextGuardError> {
    let provider = provider.parse::<ProviderKind>()?;
    let proxied_uri = rebuild_uri_with_path(&uri, &path)?;
    proxy_request(state, provider, proxied_uri, method, headers, body).await
}

async fn proxy_request(
    state: Arc<AppState>,
    provider: ProviderKind,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ContextGuardError> {
    state.metrics.record_request(provider);

    let upstream_url = build_upstream_url(&state.config.resolve_upstream(provider)?, &uri)?;
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let optimized = if method_supports_body(&method)
        && content_type.contains("application/json")
        && !body.is_empty()
    {
        state.pipeline.optimize_json_body(body, &headers)?
    } else {
        OptimizedBody {
            body,
            report: Default::default(),
        }
    };

    state.metrics.record_optimization(&optimized.report);

    let mut upstream_request = state.client.request(method.clone(), upstream_url.clone());
    upstream_request = copy_request_headers(upstream_request, &headers)?;
    upstream_request = upstream_request.body(optimized.body.clone());

    debug!(
        provider = %provider,
        method = %method,
        upstream = %upstream_url,
        optimized = optimized.report.changed,
        "forwarding request"
    );

    let upstream_response = upstream_request.send().await?;
    let status = upstream_response.status();
    let response_headers = upstream_response.headers().clone();
    let response_stream = upstream_response
        .bytes_stream()
        .map_err(|error| std::io::Error::other(error.to_string()));

    let mut response = Response::builder()
        .status(status)
        .body(Body::from_stream(response_stream))
        .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?;

    copy_response_headers(response.headers_mut(), &response_headers);
    inject_contextguard_headers(&mut response, provider, &optimized.report)?;
    Ok(response)
}

fn build_upstream_url(base: &Url, uri: &Uri) -> Result<Url, ContextGuardError> {
    let path_and_query = uri
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("/");
    Ok(base.join(path_and_query)?)
}

fn rebuild_uri_with_path(uri: &Uri, path: &str) -> Result<Uri, ContextGuardError> {
    let query = uri
        .query()
        .map(|value| format!("?{value}"))
        .unwrap_or_default();
    let rebuilt = if path.is_empty() {
        format!("/{query}")
    } else {
        format!("/{path}{query}")
    };

    rebuilt
        .parse::<Uri>()
        .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))
}

fn method_supports_body(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

fn copy_request_headers(
    mut request: reqwest::RequestBuilder,
    headers: &HeaderMap,
) -> Result<reqwest::RequestBuilder, ContextGuardError> {
    for (name, value) in headers.iter() {
        if is_hop_header(name) || name == axum::http::header::HOST {
            continue;
        }

        request = request.header(name, value);
    }

    Ok(request)
}

fn copy_response_headers(destination: &mut HeaderMap, source: &HeaderMap) {
    for (name, value) in source.iter() {
        if is_hop_header(name) {
            continue;
        }
        destination.insert(name.clone(), value.clone());
    }
}

fn inject_contextguard_headers(
    response: &mut Response,
    provider: ProviderKind,
    report: &crate::optimize::OptimizationReport,
) -> Result<(), ContextGuardError> {
    let headers = response.headers_mut();
    headers.insert(
        HeaderName::from_static(HEADER_SELECTED_PROVIDER),
        HeaderValue::from_str(&provider.to_string())
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    headers.insert(
        HeaderName::from_static(HEADER_OPTIMIZED),
        HeaderValue::from_str(if report.changed { "true" } else { "false" })
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    headers.insert(
        HeaderName::from_static(HEADER_SAVED_TOKENS),
        HeaderValue::from_str(&report.estimated_tokens_saved.to_string())
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    headers.insert(
        HeaderName::from_static(HEADER_DEDUPE_HITS),
        HeaderValue::from_str(&report.dedupe_hits.to_string())
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    headers.insert(
        HeaderName::from_static(HEADER_AST_COMPACTIONS),
        HeaderValue::from_str(&report.ast_compactions.to_string())
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    Ok(())
}

fn is_hop_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
    )
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::StatusCode, response::Response};

    use crate::{config::ProviderKind, optimize::OptimizationReport};

    use super::{build_upstream_url, inject_contextguard_headers, rebuild_uri_with_path};

    #[test]
    fn joins_base_url_with_request_path() {
        let base = url::Url::parse("https://api.openai.com").unwrap();
        let uri: axum::http::Uri = "/v1/chat/completions?stream=true".parse().unwrap();
        let joined = build_upstream_url(&base, &uri).unwrap();
        assert_eq!(
            joined.as_str(),
            "https://api.openai.com/v1/chat/completions?stream=true"
        );
    }

    #[test]
    fn rebuilds_named_provider_path_without_prefix() {
        let uri: axum::http::Uri = "/providers/google-ai-studio/v1beta/models?alt=sse"
            .parse()
            .unwrap();
        let rebuilt = rebuild_uri_with_path(&uri, "v1beta/models").unwrap();
        assert_eq!(rebuilt.to_string(), "/v1beta/models?alt=sse");
    }

    #[test]
    fn injects_selected_provider_header() {
        let mut response = Response::builder()
            .status(StatusCode::OK)
            .body(Body::empty())
            .unwrap();
        let report = OptimizationReport::default();

        inject_contextguard_headers(&mut response, ProviderKind::Gemini, &report).unwrap();

        assert_eq!(
            response
                .headers()
                .get("x-contextguard-selected-provider")
                .unwrap(),
            "gemini"
        );
    }
}
