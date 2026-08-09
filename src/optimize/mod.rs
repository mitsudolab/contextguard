mod ast;
mod dedupe;
mod minify;

use std::sync::Arc;

use axum::http::HeaderMap;
use bytes::Bytes;
use serde::Serialize;
use serde_json::Value;

use crate::{config::Config, error::ContextGuardError};
use dedupe::DedupeCache;

#[derive(Debug, Clone)]
pub struct OptimizationPipeline {
    config: Arc<Config>,
    dedupe: Arc<DedupeCache>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct OptimizationReport {
    pub changed: bool,
    pub minified_blocks: usize,
    pub ast_compactions: usize,
    pub dedupe_hits: usize,
    pub bytes_saved: usize,
    pub estimated_tokens_before: usize,
    pub estimated_tokens_after: usize,
    pub estimated_tokens_saved: usize,
}

#[derive(Debug, Clone)]
pub struct OptimizedBody {
    pub body: Bytes,
    pub report: OptimizationReport,
}

#[derive(Debug, Clone)]
struct TextTransform {
    text: String,
    minified_blocks: usize,
    ast_compactions: usize,
    dedupe_hits: usize,
}

impl OptimizationPipeline {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            dedupe: Arc::new(DedupeCache::new(
                config.dedupe_max_sessions,
                config.dedupe_max_blocks_per_session,
            )),
            config,
        }
    }

    pub fn optimize_json_body(
        &self,
        body: Bytes,
        headers: &HeaderMap,
    ) -> Result<OptimizedBody, ContextGuardError> {
        if matches_header(headers, "x-contextguard-optimize", "off") || body.is_empty() {
            return Ok(OptimizedBody {
                body,
                report: OptimizationReport::default(),
            });
        }

        let mut payload: Value = serde_json::from_slice(&body)?;
        let tokens_before = estimate_tokens_json(&payload);
        let session_id = header_value(headers, "x-contextguard-session");
        let mut report = OptimizationReport {
            estimated_tokens_before: tokens_before,
            ..OptimizationReport::default()
        };

        transform_json_value(
            &mut payload,
            session_id.as_deref(),
            &mut report,
            &self.config,
            &self.dedupe,
        );

        let serialized = serde_json::to_vec(&payload)?;
        report.estimated_tokens_after = estimate_tokens_bytes(&serialized);
        report.estimated_tokens_saved = report
            .estimated_tokens_before
            .saturating_sub(report.estimated_tokens_after);
        report.bytes_saved = body.len().saturating_sub(serialized.len());
        report.changed = serialized != body;

        Ok(OptimizedBody {
            body: Bytes::from(serialized),
            report,
        })
    }
}

fn transform_json_value(
    value: &mut Value,
    session_id: Option<&str>,
    report: &mut OptimizationReport,
    config: &Config,
    dedupe: &DedupeCache,
) {
    match value {
        Value::Object(map) => {
            for (key, entry) in map.iter_mut() {
                match entry {
                    Value::String(text) if should_process_text_field(key) => {
                        let transformed = process_text_block(text, key, session_id, config, dedupe);
                        report.minified_blocks += transformed.minified_blocks;
                        report.ast_compactions += transformed.ast_compactions;
                        report.dedupe_hits += transformed.dedupe_hits;
                        *text = transformed.text;
                    }
                    _ => transform_json_value(entry, session_id, report, config, dedupe),
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                transform_json_value(item, session_id, report, config, dedupe);
            }
        }
        _ => {}
    }
}

fn should_process_text_field(key: &str) -> bool {
    matches!(
        key,
        "content" | "text" | "input" | "prompt" | "instructions" | "system"
    )
}

fn process_text_block(
    text: &str,
    field_key: &str,
    session_id: Option<&str>,
    config: &Config,
    dedupe: &DedupeCache,
) -> TextTransform {
    let mut minified_blocks = 0;
    let mut ast_compactions = 0;
    let mut dedupe_hits = 0;

    let mut transformed = if minify::contains_fenced_code(text) {
        minify::rewrite_fenced_code_blocks(text, |language, code| {
            let minified = minify::minify_code(language, code);
            let ast_result = ast::compress_code(
                language,
                &minified,
                config.ast_min_lines,
                config.ast_min_bytes,
            );
            minified_blocks += usize::from(minified != code);
            ast_compactions += ast_result.compactions;

            if let Some(session_id) = session_id {
                if let Some(deduped) = dedupe.try_replace(session_id, language, &ast_result.code) {
                    dedupe_hits += 1;
                    deduped
                } else {
                    ast_result.code
                }
            } else {
                ast_result.code
            }
        })
    } else if looks_like_source_code(text, field_key) {
        let minified = minify::minify_code(None, text);
        minified_blocks += usize::from(minified != text);
        minified
    } else {
        text.to_owned()
    };

    transformed = transformed.trim().to_string();

    TextTransform {
        text: transformed,
        minified_blocks,
        ast_compactions,
        dedupe_hits,
    }
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn matches_header(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    header_value(headers, name)
        .map(|value| value.eq_ignore_ascii_case(expected))
        .unwrap_or(false)
}

fn looks_like_source_code(text: &str, field_key: &str) -> bool {
    if matches!(field_key, "prompt" | "instructions" | "system") {
        return false;
    }

    let line_count = text.lines().count();
    let signal_count = [
        "fn ", "func ", "class ", "import ", "const ", "let ", "def ", "return ", "{", "};",
    ]
    .into_iter()
    .filter(|needle| text.contains(needle))
    .count();

    line_count >= 8 && signal_count >= 3
}

fn estimate_tokens_json(value: &Value) -> usize {
    estimate_tokens_bytes(serde_json::to_string(value).unwrap_or_default().as_bytes())
}

fn estimate_tokens_bytes(bytes: &[u8]) -> usize {
    let text = String::from_utf8_lossy(bytes);
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    ((chars as f64 / 4.0).ceil() as usize).max(words / 2).max(1)
}

#[cfg(test)]
mod tests {
    use super::looks_like_source_code;

    #[test]
    fn detects_codeish_blocks() {
        let text = r#"
fn main() {
    let x = 1;
    println!("{}", x);
}

fn next() -> i32 {
    return 42;
}
"#;

        assert!(looks_like_source_code(text, "content"));
        assert!(!looks_like_source_code(
            "Summarize this blog post briefly.",
            "prompt"
        ));
    }
}
