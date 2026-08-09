use std::collections::{HashMap, HashSet};

use parking_lot::Mutex;

use super::ast::LanguageHint;

#[derive(Debug, Default)]
struct SessionCache {
    seen_hashes: HashSet<String>,
    hash_order: Vec<String>,
}

#[derive(Debug, Default)]
struct CacheState {
    sessions: HashMap<String, SessionCache>,
    session_order: Vec<String>,
}

#[derive(Debug)]
pub struct DedupeCache {
    max_sessions: usize,
    max_blocks_per_session: usize,
    state: Mutex<CacheState>,
}

impl Default for DedupeCache {
    fn default() -> Self {
        Self::new(256, 128)
    }
}

impl DedupeCache {
    pub fn new(max_sessions: usize, max_blocks_per_session: usize) -> Self {
        Self {
            max_sessions,
            max_blocks_per_session,
            state: Mutex::new(CacheState::default()),
        }
    }

    pub fn try_replace(
        &self,
        session_id: &str,
        language: Option<LanguageHint>,
        code: &str,
    ) -> Option<String> {
        if code.len() < 256 || self.max_sessions == 0 || self.max_blocks_per_session == 0 {
            return None;
        }

        let hash = blake3::hash(code.as_bytes()).to_hex().to_string();
        let mut state = self.state.lock();
        let session_key = session_id.to_owned();

        if state.sessions.contains_key(session_id) {
            touch_order(&mut state.session_order, session_id);
        } else {
            state.session_order.push(session_key.clone());
            state
                .sessions
                .insert(session_key.clone(), SessionCache::default());
            trim_sessions(&mut state, self.max_sessions);
        }

        let session = state
            .sessions
            .get_mut(&session_key)
            .expect("session cache should exist after insert");

        if session.seen_hashes.contains(&hash) {
            Some(format_reference(language, &hash, code.lines().count()))
        } else {
            session.seen_hashes.insert(hash.clone());
            session.hash_order.push(hash);
            trim_hashes(session, self.max_blocks_per_session);
            None
        }
    }
}

fn touch_order(order: &mut Vec<String>, key: &str) {
    if let Some(index) = order.iter().position(|existing| existing == key) {
        let existing = order.remove(index);
        order.push(existing);
    }
}

fn trim_sessions(state: &mut CacheState, max_sessions: usize) {
    while state.session_order.len() > max_sessions {
        let evicted = state.session_order.remove(0);
        state.sessions.remove(&evicted);
    }
}

fn trim_hashes(session: &mut SessionCache, max_blocks_per_session: usize) {
    while session.hash_order.len() > max_blocks_per_session {
        let evicted = session.hash_order.remove(0);
        session.seen_hashes.remove(&evicted);
    }
}

fn format_reference(language: Option<LanguageHint>, hash: &str, lines: usize) -> String {
    let short_hash = &hash[..12];
    match language {
        Some(LanguageHint::Python) => {
            format!("# contextguard-ref:{short_hash} unchanged block omitted ({lines} lines)")
        }
        _ => format!("// contextguard-ref:{short_hash} unchanged block omitted ({lines} lines)"),
    }
}

#[cfg(test)]
mod tests {
    use super::DedupeCache;

    #[test]
    fn only_rewrites_after_first_seen() {
        let cache = DedupeCache::new(4, 4);
        let source = "fn one() {\n    println!(\"hello\");\n}\n".repeat(40);
        assert!(cache.try_replace("session", None, &source).is_none());
        assert!(cache.try_replace("session", None, &source).is_some());
    }

    #[test]
    fn evicts_oldest_hash_when_session_limit_is_reached() {
        let cache = DedupeCache::new(2, 2);
        let source_a = "fn alpha() {\n    println!(\"a\");\n}\n".repeat(40);
        let source_b = "fn beta() {\n    println!(\"b\");\n}\n".repeat(40);
        let source_c = "fn gamma() {\n    println!(\"c\");\n}\n".repeat(40);

        assert!(cache.try_replace("session", None, &source_a).is_none());
        assert!(cache.try_replace("session", None, &source_b).is_none());
        assert!(cache.try_replace("session", None, &source_b).is_some());
        assert!(cache.try_replace("session", None, &source_c).is_none());
        assert!(cache.try_replace("session", None, &source_a).is_none());
    }

    #[test]
    fn evicts_oldest_session_when_session_cap_is_reached() {
        let cache = DedupeCache::new(2, 4);
        let source = "fn shared() {\n    println!(\"hello\");\n}\n".repeat(40);

        assert!(cache.try_replace("alpha", None, &source).is_none());
        assert!(cache.try_replace("beta", None, &source).is_none());
        assert!(cache.try_replace("gamma", None, &source).is_none());
        assert!(cache.try_replace("alpha", None, &source).is_none());
    }
}
