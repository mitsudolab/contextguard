use parking_lot::Mutex;
use serde::Serialize;

use crate::optimize::OptimizationReport;

#[derive(Debug, Clone, Serialize, Default)]
pub struct StatsSnapshot {
    pub requests_total: u64,
    pub optimized_requests: u64,
    pub minified_blocks: u64,
    pub ast_compactions: u64,
    pub dedupe_hits: u64,
    pub bytes_saved: u64,
    pub estimated_tokens_before: u64,
    pub estimated_tokens_after: u64,
    pub estimated_tokens_saved: u64,
    pub estimated_usd_saved: f64,
}

#[derive(Debug)]
pub struct MetricsRecorder {
    usd_per_million_tokens: f64,
    state: Mutex<StatsSnapshot>,
}

impl MetricsRecorder {
    pub fn new(usd_per_million_tokens: f64) -> Self {
        Self {
            usd_per_million_tokens,
            state: Mutex::new(StatsSnapshot::default()),
        }
    }

    pub fn record_request(&self) {
        self.state.lock().requests_total += 1;
    }

    pub fn record_optimization(&self, report: &OptimizationReport) {
        let mut state = self.state.lock();
        if report.changed {
            state.optimized_requests += 1;
        }

        state.minified_blocks += report.minified_blocks as u64;
        state.ast_compactions += report.ast_compactions as u64;
        state.dedupe_hits += report.dedupe_hits as u64;
        state.bytes_saved += report.bytes_saved as u64;
        state.estimated_tokens_before += report.estimated_tokens_before as u64;
        state.estimated_tokens_after += report.estimated_tokens_after as u64;
        state.estimated_tokens_saved += report.estimated_tokens_saved as u64;
        state.estimated_usd_saved +=
            (report.estimated_tokens_saved as f64 / 1_000_000.0) * self.usd_per_million_tokens;
    }

    pub fn snapshot(&self) -> StatsSnapshot {
        self.state.lock().clone()
    }
}
