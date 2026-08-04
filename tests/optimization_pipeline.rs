use std::{collections::BTreeMap, sync::Arc};

use axum::http::HeaderMap;
use bytes::Bytes;
use contextguard::{
    config::{Config, ProviderKind},
    optimize::OptimizationPipeline,
};
use serde_json::json;
use url::Url;

fn sample_config() -> Config {
    let mut upstreams = BTreeMap::new();
    upstreams.insert(
        ProviderKind::OpenAi,
        Url::parse("https://api.openai.com").unwrap(),
    );

    Config {
        bind: "127.0.0.1:8787".into(),
        default_provider: ProviderKind::OpenAi,
        max_body_bytes: 8 * 1024 * 1024,
        ast_min_lines: 5,
        ast_min_bytes: 20,
        estimated_usd_per_million_tokens: 5.0,
        upstreams,
    }
}

#[test]
fn optimizes_common_message_payloads() {
    let pipeline = OptimizationPipeline::new(Arc::new(sample_config()));
    let payload = json!({
        "messages": [
            {
                "role": "user",
                "content": "```rust\n// comment\nfn main() {\n    println!(\"hi\");\n}\n```"
            }
        ]
    });

    let optimized = pipeline
        .optimize_json_body(Bytes::from(payload.to_string()), &HeaderMap::new())
        .unwrap();
    let body = String::from_utf8(optimized.body.to_vec()).unwrap();

    assert!(body.contains("println!(\"hi\");"));
    assert!(!body.contains("// comment"));
    assert!(optimized.report.changed);
    assert!(optimized.report.minified_blocks >= 1);
}

#[test]
fn dedupe_only_activates_when_session_header_exists() {
    let pipeline = OptimizationPipeline::new(Arc::new(sample_config()));
    let repeated = format!(
        "```rust\nfn demo() {{\n{}\n}}\n```",
        (0..24)
            .map(|index| format!("println!(\"{}\");", index))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let payload = json!({
        "messages": [
            { "role": "user", "content": repeated }
        ]
    });

    let mut headers = HeaderMap::new();
    headers.insert("x-contextguard-session", "alpha".parse().unwrap());

    let first = pipeline
        .optimize_json_body(Bytes::from(payload.to_string()), &headers)
        .unwrap();
    let second = pipeline
        .optimize_json_body(Bytes::from(payload.to_string()), &headers)
        .unwrap();

    assert_eq!(first.report.dedupe_hits, 0);
    assert!(second.report.dedupe_hits >= 1);
}
