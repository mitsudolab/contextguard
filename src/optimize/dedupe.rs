use std::collections::{HashMap, HashSet};

use parking_lot::Mutex;

use super::ast::LanguageHint;

#[derive(Debug, Default)]
pub struct DedupeCache {
    sessions: Mutex<HashMap<String, HashSet<String>>>,
}

impl DedupeCache {
    pub fn try_replace(
        &self,
        session_id: &str,
        language: Option<LanguageHint>,
        code: &str,
    ) -> Option<String> {
        if code.len() < 256 {
            return None;
        }

        let hash = blake3::hash(code.as_bytes()).to_hex().to_string();
        let mut sessions = self.sessions.lock();
        let seen_hashes = sessions.entry(session_id.to_owned()).or_default();

        if !seen_hashes.insert(hash.clone()) {
            Some(format_reference(language, &hash, code.lines().count()))
        } else {
            None
        }
    }
}

fn format_reference(language: Option<LanguageHint>, hash: &str, lines: usize) -> String {
    let short_hash = &hash[..12];
    match language {
        Some(LanguageHint::Python) => format!(
            "# contextguard-ref:{short_hash} unchanged block omitted ({lines} lines)"
        ),
        _ => format!(
            "// contextguard-ref:{short_hash} unchanged block omitted ({lines} lines)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::DedupeCache;

    #[test]
    fn only_rewrites_after_first_seen() {
        let cache = DedupeCache::default();
        let source = "fn one() {\n    println!(\"hello\");\n}\n".repeat(40);
        assert!(cache.try_replace("session", None, &source).is_none());
        assert!(cache.try_replace("session", None, &source).is_some());
    }
}
