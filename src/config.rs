use std::{collections::BTreeMap, env, fmt, str::FromStr};

use serde::Serialize;
use url::Url;

use crate::error::ContextGuardError;

const DEFAULT_BIND: &str = "127.0.0.1:8787";
const DEFAULT_BODY_LIMIT_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_AST_MIN_LINES: usize = 12;
const DEFAULT_AST_MIN_BYTES: usize = 480;
const DEFAULT_DEDUPE_MAX_SESSIONS: usize = 256;
const DEFAULT_DEDUPE_MAX_BLOCKS_PER_SESSION: usize = 128;
const DEFAULT_USD_PER_MILLION_TOKENS: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
    Gemini,
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            ProviderKind::OpenAi => "openai",
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::Gemini => "gemini",
        };
        write!(f, "{label}")
    }
}

impl FromStr for ProviderKind {
    type Err = ContextGuardError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai" | "oai" | "openai-compatible" => Ok(Self::OpenAi),
            "anthropic" | "claude" | "anthropic-compatible" => Ok(Self::Anthropic),
            "gemini" | "google" | "google-ai" | "google-ai-studio" | "generativelanguage" => {
                Ok(Self::Gemini)
            }
            other => Err(ContextGuardError::Config(format!(
                "unsupported provider '{other}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SanitizedConfig {
    pub bind: String,
    pub default_provider: ProviderKind,
    pub max_body_bytes: usize,
    pub ast_min_lines: usize,
    pub ast_min_bytes: usize,
    pub dedupe_max_sessions: usize,
    pub dedupe_max_blocks_per_session: usize,
    pub estimated_usd_per_million_tokens: f64,
    pub upstreams: BTreeMap<ProviderKind, String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub default_provider: ProviderKind,
    pub max_body_bytes: usize,
    pub ast_min_lines: usize,
    pub ast_min_bytes: usize,
    pub dedupe_max_sessions: usize,
    pub dedupe_max_blocks_per_session: usize,
    pub estimated_usd_per_million_tokens: f64,
    pub upstreams: BTreeMap<ProviderKind, Url>,
}

impl Config {
    pub fn from_env(bind_override: Option<String>) -> Result<Self, ContextGuardError> {
        let mut upstreams = BTreeMap::new();

        for (provider, key) in [
            (ProviderKind::OpenAi, "CONTEXTGUARD_UPSTREAM_OPENAI"),
            (ProviderKind::Anthropic, "CONTEXTGUARD_UPSTREAM_ANTHROPIC"),
            (ProviderKind::Gemini, "CONTEXTGUARD_UPSTREAM_GEMINI"),
        ] {
            if let Ok(value) = env::var(key) {
                if !value.trim().is_empty() {
                    upstreams.insert(provider, Url::parse(value.trim())?);
                }
            }
        }

        if upstreams.is_empty() {
            return Err(ContextGuardError::Config(
                "at least one CONTEXTGUARD_UPSTREAM_* variable must be configured".into(),
            ));
        }

        let default_provider = env::var("CONTEXTGUARD_DEFAULT_PROVIDER")
            .ok()
            .unwrap_or_else(|| "openai".into())
            .parse::<ProviderKind>()?;

        if !upstreams.contains_key(&default_provider) {
            return Err(ContextGuardError::Config(format!(
                "default provider '{default_provider}' has no configured upstream"
            )));
        }

        Ok(Self {
            bind: bind_override
                .or_else(|| env::var("CONTEXTGUARD_BIND").ok())
                .unwrap_or_else(|| DEFAULT_BIND.into()),
            default_provider,
            max_body_bytes: parse_env_usize(
                "CONTEXTGUARD_MAX_BODY_BYTES",
                DEFAULT_BODY_LIMIT_BYTES,
            )?,
            ast_min_lines: parse_env_usize("CONTEXTGUARD_AST_MIN_LINES", DEFAULT_AST_MIN_LINES)?,
            ast_min_bytes: parse_env_usize("CONTEXTGUARD_AST_MIN_BYTES", DEFAULT_AST_MIN_BYTES)?,
            dedupe_max_sessions: parse_env_usize(
                "CONTEXTGUARD_DEDUPE_MAX_SESSIONS",
                DEFAULT_DEDUPE_MAX_SESSIONS,
            )?,
            dedupe_max_blocks_per_session: parse_env_usize(
                "CONTEXTGUARD_DEDUPE_MAX_BLOCKS_PER_SESSION",
                DEFAULT_DEDUPE_MAX_BLOCKS_PER_SESSION,
            )?,
            estimated_usd_per_million_tokens: parse_env_f64(
                "CONTEXTGUARD_ESTIMATED_USD_PER_1M_TOKENS",
                DEFAULT_USD_PER_MILLION_TOKENS,
            )?,
            upstreams,
        })
    }

    pub fn resolve_upstream(&self, provider: ProviderKind) -> Result<Url, ContextGuardError> {
        self.upstreams.get(&provider).cloned().ok_or_else(|| {
            ContextGuardError::Config(format!("no upstream configured for {provider}"))
        })
    }

    pub fn sanitized(&self) -> SanitizedConfig {
        SanitizedConfig {
            bind: self.bind.clone(),
            default_provider: self.default_provider,
            max_body_bytes: self.max_body_bytes,
            ast_min_lines: self.ast_min_lines,
            ast_min_bytes: self.ast_min_bytes,
            dedupe_max_sessions: self.dedupe_max_sessions,
            dedupe_max_blocks_per_session: self.dedupe_max_blocks_per_session,
            estimated_usd_per_million_tokens: self.estimated_usd_per_million_tokens,
            upstreams: self
                .upstreams
                .iter()
                .map(|(provider, url)| (*provider, sanitize_url(url)))
                .collect(),
        }
    }
}

fn parse_env_usize(name: &str, default: usize) -> Result<usize, ContextGuardError> {
    match env::var(name) {
        Ok(value) => value.parse::<usize>().map_err(|_| {
            ContextGuardError::Config(format!("environment variable {name} must be an integer"))
        }),
        Err(_) => Ok(default),
    }
}

fn parse_env_f64(name: &str, default: f64) -> Result<f64, ContextGuardError> {
    match env::var(name) {
        Ok(value) => value.parse::<f64>().map_err(|_| {
            ContextGuardError::Config(format!("environment variable {name} must be a float"))
        }),
        Err(_) => Ok(default),
    }
}

fn sanitize_url(url: &Url) -> String {
    let mut cloned = url.clone();
    let _ = cloned.set_username("");
    let _ = cloned.set_password(None);
    cloned.set_query(None);
    cloned.to_string()
}

#[cfg(test)]
mod tests {
    use super::{sanitize_url, ProviderKind};

    #[test]
    fn sanitize_url_strips_credentials_and_query() {
        let url = url::Url::parse("https://user:secret@example.com/v1/chat?token=abc").unwrap();
        let sanitized = sanitize_url(&url);
        assert_eq!(sanitized, "https://example.com/v1/chat");
    }

    #[test]
    fn provider_aliases_resolve_to_canonical_variants() {
        let cases = [
            ("openai", ProviderKind::OpenAi),
            ("oai", ProviderKind::OpenAi),
            ("openai-compatible", ProviderKind::OpenAi),
            ("anthropic", ProviderKind::Anthropic),
            ("claude", ProviderKind::Anthropic),
            ("anthropic-compatible", ProviderKind::Anthropic),
            ("gemini", ProviderKind::Gemini),
            ("google", ProviderKind::Gemini),
            ("google-ai-studio", ProviderKind::Gemini),
            ("generativelanguage", ProviderKind::Gemini),
        ];

        for (raw, expected) in cases {
            assert_eq!(raw.parse::<ProviderKind>().unwrap(), expected);
        }
    }
}
