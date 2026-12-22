//! Fixed-rate tick timer.

use std::time::Duration;

use tokio::time::{sleep_until, Instant};

/// Drives a fixed tick rate (20 TPS by default, 50 ms per tick).
///
/// The timer targets absolute deadlines so that small scheduling delays do not
/// accumulate. If the server falls behind by more than one tick, the timer
/// skips missed deadlines instead of bursting to catch up.
pub struct TickTimer {
    interval: Duration,
    next: Instant,
    ticks: u64,
}

impl TickTimer {
    pub fn new(tps: f64) -> Self {
        let interval = Duration::from_secs_f64(1.0 / tps.max(1.0));
        TickTimer { interval, next: Instant::now() + interval, ticks: 0 }
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Number of completed waits.
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Waits until the next tick deadline and returns the tick index.
    pub async fn wait(&mut self) -> u64 {
        sleep_until(self.next).await;
        self.ticks += 1;
        self.next += self.interval;
        let now = Instant::now();
        if self.next <= now {
            // Fell behind: resynchronise instead of running a burst of ticks.
            self.next = now + self.interval;
        }
        self.ticks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_matches_tps() {
        assert_eq!(TickTimer::new(20.0).interval(), Duration::from_millis(50));
        assert_eq!(TickTimer::new(10.0).interval(), Duration::from_millis(100));
        assert_eq!(TickTimer::new(0.0).interval(), Duration::from_secs(1));
    }
}
