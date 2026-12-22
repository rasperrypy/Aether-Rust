//! Runtime metrics: tick timing, TPS, MSPT percentiles and traffic counters.
//!
//! All fields are plain integers/floats updated from the single-threaded
//! server core, so no locks or atomics are needed. Snapshots are cheap clones.

use std::collections::VecDeque;

/// Number of tick durations kept for percentile calculations (one minute at
/// 20 ticks per second).
pub const TICK_WINDOW: usize = 1200;

#[derive(Clone, Debug, Default)]
pub struct Metrics {
    tick_ms: VecDeque<f64>,
    pub total_ticks: u64,
    /// Longest single tick observed since startup, in milliseconds.
    pub worst_tick_ms: f64,
    pub connections_total: u64,
    pub logins_total: u64,
    pub disconnects_total: u64,
    pub packets_in: u64,
    pub packets_out: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub chunks_sent: u64,
    pub block_changes: u64,
    pub chat_messages: u64,
    pub commands_executed: u64,
    pub saves: u64,
    pub online: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetricsSnapshot {
    pub tps: f64,
    pub mspt_avg: f64,
    pub mspt_p95: f64,
    pub mspt_max: f64,
    pub worst_tick_ms: f64,
    pub total_ticks: u64,
    pub connections_total: u64,
    pub logins_total: u64,
    pub disconnects_total: u64,
    pub online: usize,
    pub packets_in: u64,
    pub packets_out: u64,
    pub chunks_sent: u64,
    pub block_changes: u64,
    pub chat_messages: u64,
    pub commands_executed: u64,
    pub saves: u64,
}

impl Metrics {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the wall-clock duration of one server tick.
    pub fn record_tick(&mut self, elapsed_ms: f64) {
        if self.tick_ms.len() >= TICK_WINDOW {
            self.tick_ms.pop_front();
        }
        self.tick_ms.push_back(elapsed_ms.max(0.0));
        self.total_ticks += 1;
        if elapsed_ms > self.worst_tick_ms {
            self.worst_tick_ms = elapsed_ms;
        }
    }

    /// Average tick duration over the most recent `count` ticks (up to 100).
    pub fn recent_avg_ms(&self) -> f64 {
        let n = self.tick_ms.len().min(100);
        if n == 0 {
            return 0.0;
        }
        self.tick_ms.iter().rev().take(n).sum::<f64>() / n as f64
    }

    fn percentile(&self, fraction: f64) -> f64 {
        if self.tick_ms.is_empty() {
            return 0.0;
        }
        let mut sorted: Vec<f64> = self.tick_ms.iter().copied().collect();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
        sorted[index]
    }

    /// Current TPS estimate. Uses the recent average tick duration: nominal
    /// ticks are reported as 20 TPS, and a slow tick lowers the estimate.
    pub fn tps(&self) -> f64 {
        let avg = self.recent_avg_ms();
        if avg <= 50.0 {
            if self.total_ticks < 20 {
                // Not enough samples yet: still report the nominal rate.
                20.0
            } else {
                20.0
            }
        } else {
            (1000.0 / avg).min(20.0)
        }
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        let avg = self.recent_avg_ms();
        let tps = if avg <= 50.0 { 20.0 } else { 1000.0 / avg };
        MetricsSnapshot {
            tps: (tps * 100.0).round() / 100.0,
            mspt_avg: avg,
            mspt_p95: self.percentile(0.95),
            mspt_max: self.tick_ms.iter().copied().fold(0.0, f64::max),
            worst_tick_ms: self.worst_tick_ms,
            total_ticks: self.total_ticks,
            connections_total: self.connections_total,
            logins_total: self.logins_total,
            disconnects_total: self.disconnects_total,
            online: self.online,
            packets_in: self.packets_in,
            packets_out: self.packets_out,
            chunks_sent: self.chunks_sent,
            block_changes: self.block_changes,
            chat_messages: self.chat_messages,
            commands_executed: self.commands_executed,
            saves: self.saves,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_metrics() {
        let metrics = Metrics::new();
        let snap = metrics.snapshot();
        assert_eq!(snap.tps, 20.0);
        assert_eq!(snap.mspt_avg, 0.0);
        assert_eq!(snap.total_ticks, 0);
    }

    #[test]
    fn healthy_ticks_report_20_tps() {
        let mut metrics = Metrics::new();
        for _ in 0..200 {
            metrics.record_tick(12.5);
        }
        let snap = metrics.snapshot();
        assert_eq!(snap.tps, 20.0);
        assert_eq!(snap.mspt_avg, 12.5);
        assert_eq!(snap.mspt_p95, 12.5);
        assert_eq!(snap.mspt_max, 12.5);
        assert_eq!(snap.total_ticks, 200);
    }

    #[test]
    fn slow_ticks_lower_tps_and_percentiles_work() {
        let mut metrics = Metrics::new();
        for _ in 0..80 {
            metrics.record_tick(10.0);
        }
        for _ in 0..20 {
            metrics.record_tick(150.0);
        }
        let snap = metrics.snapshot();
        // Recent average = (80*10 + 20*150)/100 = 38.0 ms (still under 50 ms).
        assert!((snap.mspt_avg - 38.0).abs() < 1e-9);
        assert_eq!(snap.tps, 20.0);
        assert_eq!(snap.mspt_p95, 150.0);
        assert_eq!(snap.mspt_max, 150.0);
        assert_eq!(snap.worst_tick_ms, 150.0);

        let mut slow = Metrics::new();
        for _ in 0..120 {
            slow.record_tick(100.0);
        }
        let snap = slow.snapshot();
        assert_eq!(snap.tps, 10.0);
        assert_eq!(snap.mspt_avg, 100.0);
    }

    #[test]
    fn tick_window_is_bounded() {
        let mut metrics = Metrics::new();
        for i in 0..(TICK_WINDOW + 500) {
            metrics.record_tick(if i == 0 { 500.0 } else { 1.0 });
        }
        let snap = metrics.snapshot();
        // The slow first tick fell out of the window.
        assert!(snap.mspt_max <= 1.0);
        assert_eq!(snap.worst_tick_ms, 500.0);
        assert_eq!(snap.total_ticks, (TICK_WINDOW + 500) as u64);
    }
}
