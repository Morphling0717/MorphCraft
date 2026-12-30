use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// Tracks rolling 8-second global aggregate download throughput and peak bandwidth
/// so `StallGuard` can compute saturation ratio `rho = V_global / V_peak`.
#[derive(Clone)]
pub struct GlobalBandwidthTracker {
    inner: Arc<Mutex<BandwidthInner>>,
}

struct BandwidthInner {
    origin: Instant,
    buckets: [(u64, u64); 8],
    peak_bps: f64,
    last_decay_sec: u64,
}

impl Default for GlobalBandwidthTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalBandwidthTracker {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(BandwidthInner {
                origin: Instant::now(),
                buckets: [(0, 0); 8],
                peak_bps: 128.0 * 1024.0,
                last_decay_sec: 0,
            })),
        }
    }

    pub fn record_bytes(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let mut inner = self.inner.lock();
        let sec = inner.origin.elapsed().as_secs();
        let slot = (sec % 8) as usize;
        if inner.buckets[slot].0 == sec {
            inner.buckets[slot].1 = inner.buckets[slot].1.saturating_add(bytes);
        } else {
            inner.buckets[slot] = (sec, bytes);
        }
        let current_bps = current_bps_locked(&inner, sec);
        decay_peak_locked(&mut inner, sec, current_bps);
        if current_bps > inner.peak_bps {
            inner.peak_bps = current_bps;
        }
    }

    /// Returns `(current_bps, peak_bps, saturation_rho)`.
    pub fn metrics(&self) -> (f64, f64, f64) {
        let mut inner = self.inner.lock();
        let sec = inner.origin.elapsed().as_secs();
        let cur = current_bps_locked(&inner, sec);
        decay_peak_locked(&mut inner, sec, cur);
        let peak = inner.peak_bps.max(1.0);
        let rho = (cur / peak).clamp(0.0, 1.0);
        (cur, peak, rho)
    }
}

fn decay_peak_locked(inner: &mut BandwidthInner, now_sec: u64, current_bps: f64) {
    let elapsed = now_sec.saturating_sub(inner.last_decay_sec);
    if elapsed > 0 {
        if current_bps < inner.peak_bps {
            let factor = 0.985_f64.powi(elapsed.min(300) as i32);
            inner.peak_bps = (inner.peak_bps * factor).max(128.0 * 1024.0);
        }
        inner.last_decay_sec = now_sec;
    }
}

fn current_bps_locked(inner: &BandwidthInner, now_sec: u64) -> f64 {
    let mut sum = 0u64;
    let mut active_secs = 0u64;
    for &(sec, b) in &inner.buckets {
        if now_sec.saturating_sub(sec) < 4 {
            sum = sum.saturating_add(b);
            active_secs = active_secs.max(1);
        }
    }
    if active_secs == 0 {
        return 0.0;
    }
    let window = (now_sec + 1).min(4) as f64;
    (sum as f64) / window
}

/// Three-state low-speed stall detector decoupled from local disk/AV flush latency.
pub struct StallGuard {
    net_elapsed: Duration,
    bytes_in_window: u64,
    zero_byte_elapsed: Duration,
    low_speed_window: Duration,
    min_bps_override: Option<f64>,
    is_last_resort: bool,
    is_long_tail: bool,
}

impl StallGuard {
    pub fn new(is_last_resort: bool, is_long_tail: bool) -> Self {
        Self {
            net_elapsed: Duration::ZERO,
            bytes_in_window: 0,
            zero_byte_elapsed: Duration::ZERO,
            low_speed_window: Duration::ZERO,
            min_bps_override: None,
            is_last_resort,
            is_long_tail,
        }
    }

    /// Allows tests to tighten the threshold deterministically without sleeping 10+ seconds.
    pub fn with_test_threshold(mut self, window: Duration, min_bps: f64) -> Self {
        self.low_speed_window = window;
        self.min_bps_override = Some(min_bps);
        self
    }

    /// Returns the maximum single-read idle timeout for `tokio::time::timeout`.
    pub fn chunk_read_timeout(&self) -> Duration {
        if self.min_bps_override.is_some() {
            return self.low_speed_window.max(Duration::from_millis(250));
        }
        if self.is_last_resort {
            Duration::from_secs(20)
        } else if self.is_long_tail {
            Duration::from_secs(4)
        } else {
            Duration::from_secs(8)
        }
    }

    /// Feeds ONLY network receive wait time (`net_dt`) and bytes received — never disk flush time!
    /// Returns `Err(reason)` if the connection is diagnosed as a zombie/trickle stall.
    pub fn observe_network_chunk(
        &mut self,
        net_dt: Duration,
        bytes: u64,
        tracker: &GlobalBandwidthTracker,
    ) -> Result<(), String> {
        self.net_elapsed += net_dt;
        self.bytes_in_window = self.bytes_in_window.saturating_add(bytes);
        if bytes == 0 {
            self.zero_byte_elapsed += net_dt;
        } else {
            self.zero_byte_elapsed = Duration::ZERO;
        }

        let hard_idle = if self.is_last_resort {
            Duration::from_secs(20)
        } else {
            Duration::from_secs(10)
        };
        if self.zero_byte_elapsed >= hard_idle {
            return Err(format!(
                "连接持续 {:.1}s 零字节响应，已触发硬空闲掐断",
                self.zero_byte_elapsed.as_secs_f64()
            ));
        }

        if self.is_last_resort && self.min_bps_override.is_none() {
            return Ok(());
        }

        let (_cur, peak_bps, rho) = tracker.metrics();
        let (window, min_bps) = if let Some(override_bps) = self.min_bps_override {
            (self.low_speed_window, override_bps)
        } else if rho >= 0.80 {
            (Duration::from_secs(8), 1536.0)
        } else if self.is_long_tail && rho < 0.45 {
            let dynamic = (peak_bps * 0.02).clamp(12.0 * 1024.0, 48.0 * 1024.0);
            (Duration::from_secs(4), dynamic)
        } else {
            (Duration::from_secs(6), 4.0 * 1024.0)
        };

        if self.net_elapsed >= window {
            let avg_bps = (self.bytes_in_window as f64) / self.net_elapsed.as_secs_f64().max(0.001);
            if avg_bps < min_bps {
                return Err(format!(
                    "检测到长尾慢连接 ({:.1} KiB/s < {:.1} KiB/s，持续 {:.1}s)，自动掐断切源",
                    avg_bps / 1024.0,
                    min_bps / 1024.0,
                    self.net_elapsed.as_secs_f64()
                ));
            }
            self.net_elapsed = Duration::ZERO;
            self.bytes_in_window = 0;
        }

        Ok(())
    }
}
