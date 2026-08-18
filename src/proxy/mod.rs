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
const HEADER_BYTES_SAVED: &str = "x-contextguard-bytes-saved";
const HEADER_SAVED_TOKENS: &str = "x-contextguard-estimated-tokens-saved";
const HEADER_MINIFIED_BLOCKS: &str = "x-contextguard-minified-blocks";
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
        if is_hop_header(name) || name == axum::http::header::HOST || is_contextguard_header(name) {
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
        destination.append(name.clone(), value.clone());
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
        HeaderName::from_static(HEADER_BYTES_SAVED),
        HeaderValue::from_str(&report.bytes_saved.to_string())
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    headers.insert(
        HeaderName::from_static(HEADER_SAVED_TOKENS),
        HeaderValue::from_str(&report.estimated_tokens_saved.to_string())
            .map_err(|error| ContextGuardError::ResponseBuild(error.to_string()))?,
    );
    headers.insert(
        HeaderName::from_static(HEADER_MINIFIED_BLOCKS),
        HeaderValue::from_str(&report.minified_blocks.to_string())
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
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
    )
}

fn is_contextguard_header(name: &HeaderName) -> bool {
    name.as_str().starts_with("x-contextguard-")
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{HeaderMap, HeaderValue, StatusCode},
        response::Response,
    };

    use crate::{config::ProviderKind, optimize::OptimizationReport};

    use super::{
        build_upstream_url, copy_request_headers, copy_response_headers,
        inject_contextguard_headers, rebuild_uri_with_path,
    };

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
    fn preserves_repeated_response_headers_and_drops_hop_headers() {
        let mut source = HeaderMap::new();
        source.append("set-cookie", HeaderValue::from_static("session=one"));
        source.append("set-cookie", HeaderValue::from_static("preference=two"));
        source.insert("trailer", HeaderValue::from_static("expires"));
        let mut destination = HeaderMap::new();

        copy_response_headers(&mut destination, &source);

        let cookies = destination
            .get_all("set-cookie")
            .iter()
            .map(|value| value.to_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(cookies, ["session=one", "preference=two"]);
        assert!(!destination.contains_key("trailer"));
    }

    #[test]
    fn strips_contextguard_control_headers_from_upstream_requests() {
        let mut headers = HeaderMap::new();
        headers.insert("accept", HeaderValue::from_static("application/json"));
        headers.insert(
            "x-contextguard-provider",
            HeaderValue::from_static("anthropic"),
        );
        headers.insert(
            "x-contextguard-session",
            HeaderValue::from_static("private-session"),
        );
        headers.insert("x-contextguard-optimize", HeaderValue::from_static("off"));

        let request =
            copy_request_headers(reqwest::Client::new().get("https://example.com"), &headers)
                .unwrap()
                .build()
                .unwrap();

        assert_eq!(request.headers().get("accept").unwrap(), "application/json");
        assert!(!request.headers().contains_key("x-contextguard-provider"));
        assert!(!request.headers().contains_key("x-contextguard-session"));
        assert!(!request.headers().contains_key("x-contextguard-optimize"));
    }

    #[test]
    fn injects_selected_provider_header() {
        let mut response = Response::builder()
            .status(StatusCode::OK)
            .body(Body::empty())
            .unwrap();
        let report = OptimizationReport {
            changed: true,
            minified_blocks: 2,
            bytes_saved: 128,
            estimated_tokens_saved: 32,
            ..OptimizationReport::default()
        };

        inject_contextguard_headers(&mut response, ProviderKind::Gemini, &report).unwrap();

        assert_eq!(
            response
                .headers()
                .get("x-contextguard-selected-provider")
                .unwrap(),
            "gemini"
        );
        assert_eq!(
            response.headers().get("x-contextguard-optimized").unwrap(),
            "true"
        );
        assert_eq!(
            response
                .headers()
                .get("x-contextguard-bytes-saved")
                .unwrap(),
            "128"
        );
        assert_eq!(
            response
                .headers()
                .get("x-contextguard-estimated-tokens-saved")
                .unwrap(),
            "32"
        );
        assert_eq!(
            response
                .headers()
                .get("x-contextguard-minified-blocks")
                .unwrap(),
            "2"
        );
    }
}
