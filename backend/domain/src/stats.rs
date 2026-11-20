//! Profiling counters for a session, always collected (they are a handful of
//! atomic adds) and read on demand by the profiler overlay or over the socket.

use std::time::Duration;
use serde::{Deserialize, Serialize};

/// Totals since the session started. Rates come from comparing two snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    /// Milliseconds since the session started.
    pub uptime_ms: u64,
    /// Bytes the program wrote to the terminal, and how many reads that took.
    pub output_bytes: u64,
    pub output_reads: u64,
    /// Time spent parsing program output (VT emulation and the rich-message scanner).
    pub parse_us: u64,
    /// Frames built from the grid, sent to the UI, and skipped because nothing changed.
    pub frames_built: u64,
    pub frames_sent: u64,
    pub frames_skipped: u64,
    pub rows_sent: u64,
    /// Time spent building frames, in total and the slowest one.
    pub build_us: u64,
    pub build_max_us: u64,
    pub input_bytes: u64,
    pub input_writes: u64,
    /// Input queued but not yet written (the program isn't reading).
    pub input_pending: u64,
    /// Lines of scrollback currently held.
    pub history: u64,
    /// Resident memory of the terminal process, when the platform reports it.
    pub memory_bytes: Option<u64>,
}

/// The operational state of the terminal runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeState {
    /// High output churn or rapid frame generation (>100 KB/s or >30 frames/s).
    HeavyThroughput,
    /// User is actively typing, editing, or interacting with moderate output.
    Interactive,
    /// Terminal sitting at prompt with no output, input, or frame churn.
    Idle,
    /// Output or frame pipeline is blocked or unacknowledged by the UI.
    Stalled,
}

impl RuntimeState {
    /// Recommended logging interval for this runtime state.
    pub fn logging_interval(&self) -> Duration {
        match self {
            Self::HeavyThroughput => Duration::from_secs(1),
            Self::Interactive => Duration::from_secs(5),
            Self::Stalled => Duration::from_secs(2),
            Self::Idle => Duration::from_secs(30),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HeavyThroughput => "heavy_throughput",
            Self::Interactive => "interactive",
            Self::Idle => "idle",
            Self::Stalled => "stalled",
        }
    }
}

/// Rates derived by comparing two stats snapshots over an elapsed duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeRates {
    pub elapsed_ms: u64,
    pub output_bytes_per_sec: u64,
    pub output_reads_per_sec: u64,
    pub parse_us_per_sec: u64,
    pub frames_built_per_sec: u64,
    pub frames_sent_per_sec: u64,
    pub frames_skipped_per_sec: u64,
    pub rows_sent_per_sec: u64,
    pub build_us_per_sec: u64,
    pub input_bytes_per_sec: u64,
    pub input_writes_per_sec: u64,
    pub state: RuntimeState,
}

/// Classify the current terminal runtime state by comparing two consecutive stats snapshots.
pub fn classify_state(prev: &Stats, curr: &Stats, elapsed: Duration, stalled: bool) -> RuntimeRates {
    let elapsed_ms = elapsed.as_millis().max(1) as u64;
    let per_sec = |delta: u64| (delta as u128 * 1000 / elapsed_ms as u128) as u64;

    let output_bytes_per_sec = per_sec(curr.output_bytes.saturating_sub(prev.output_bytes));
    let output_reads_per_sec = per_sec(curr.output_reads.saturating_sub(prev.output_reads));
    let parse_us_per_sec = per_sec(curr.parse_us.saturating_sub(prev.parse_us));
    let frames_built_per_sec = per_sec(curr.frames_built.saturating_sub(prev.frames_built));
    let frames_sent_per_sec = per_sec(curr.frames_sent.saturating_sub(prev.frames_sent));
    let frames_skipped_per_sec = per_sec(curr.frames_skipped.saturating_sub(prev.frames_skipped));
    let rows_sent_per_sec = per_sec(curr.rows_sent.saturating_sub(prev.rows_sent));
    let build_us_per_sec = per_sec(curr.build_us.saturating_sub(prev.build_us));
    let input_bytes_per_sec = per_sec(curr.input_bytes.saturating_sub(prev.input_bytes));
    let input_writes_per_sec = per_sec(curr.input_writes.saturating_sub(prev.input_writes));

    let state = if stalled {
        RuntimeState::Stalled
    } else if output_bytes_per_sec > 100_000 || frames_built_per_sec >= 30 {
        RuntimeState::HeavyThroughput
    } else if input_bytes_per_sec > 0 || output_bytes_per_sec > 0 || frames_built_per_sec > 0 {
        RuntimeState::Interactive
    } else {
        RuntimeState::Idle
    };

    RuntimeRates {
        elapsed_ms,
        output_bytes_per_sec,
        output_reads_per_sec,
        parse_us_per_sec,
        frames_built_per_sec,
        frames_sent_per_sec,
        frames_skipped_per_sec,
        rows_sent_per_sec,
        build_us_per_sec,
        input_bytes_per_sec,
        input_writes_per_sec,
        state,
    }
}

/// Format a single line summary of the runtime profile suitable for dedicated log files.
pub fn format_profile_log(rates: &RuntimeRates, stats: &Stats) -> String {
    let mem = stats.memory_bytes.map(|b| format!("{}MB", b / (1024 * 1024))).unwrap_or_else(|| "-".into());
    format!(
        "uptime={}s state={} out={}/s ({}/s) parse={}ms/s frames={}/s (sent={}, skipped={}) build={}ms/s (max={}us) in={}/s pending={} hist={} mem={}",
        stats.uptime_ms / 1000,
        rates.state.as_str(),
        format_bytes(rates.output_bytes_per_sec),
        rates.output_reads_per_sec,
        rates.parse_us_per_sec / 1000,
        rates.frames_built_per_sec,
        rates.frames_sent_per_sec,
        rates.frames_skipped_per_sec,
        rates.build_us_per_sec / 1000,
        stats.build_max_us,
        format_bytes(rates.input_bytes_per_sec),
        stats.input_pending,
        stats.history,
        mem,
    )
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1}KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes}B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_runtime_states_correctly() {
        let prev = Stats::default();
        let mut curr = Stats::default();

        // Idle when no delta
        let idle = classify_state(&prev, &curr, Duration::from_secs(1), false);
        assert_eq!(idle.state, RuntimeState::Idle);
        assert_eq!(idle.state.logging_interval(), Duration::from_secs(30));

        // Stalled when stalled flag is set
        let stalled = classify_state(&prev, &curr, Duration::from_secs(1), true);
        assert_eq!(stalled.state, RuntimeState::Stalled);
        assert_eq!(stalled.state.logging_interval(), Duration::from_secs(2));

        // Interactive on typing
        curr.input_bytes = 10;
        curr.input_writes = 2;
        let interactive = classify_state(&prev, &curr, Duration::from_secs(1), false);
        assert_eq!(interactive.state, RuntimeState::Interactive);
        assert_eq!(interactive.state.logging_interval(), Duration::from_secs(5));

        // Heavy throughput on high output
        curr.output_bytes = 500_000;
        curr.frames_built = 60;
        let heavy = classify_state(&prev, &curr, Duration::from_secs(1), false);
        assert_eq!(heavy.state, RuntimeState::HeavyThroughput);
        assert_eq!(heavy.state.logging_interval(), Duration::from_secs(1));

        // Log formatting
        let line = format_profile_log(&heavy, &curr);
        assert!(line.contains("state=heavy_throughput"));
        assert!(line.contains("frames=60/s"));
    }
}
