use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct StreamClock {
    start: Instant,
}

impl StreamClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }

    pub fn from_start(start: Instant) -> Self {
        Self { start }
    }

    pub fn start(&self) -> Instant {
        self.start
    }

    pub fn pts_at(&self, wall: Instant) -> i64 {
        wall.saturating_duration_since(self.start)
            .as_micros()
            .min(i64::MAX as u128) as i64
    }
}

impl Default for StreamClock {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LiveTimeline {
    wall: Instant,
    pts_us: i64,
}

impl LiveTimeline {
    pub fn new(wall: Instant, pts_us: i64) -> Self {
        Self { wall, pts_us }
    }

    pub fn update(&mut self, wall: Instant, pts_us: i64) {
        self.wall = wall;
        self.pts_us = pts_us;
    }

    pub fn pts_at(&self, now: Instant) -> i64 {
        let elapsed = now
            .saturating_duration_since(self.wall)
            .as_micros()
            .min(i64::MAX as u128) as i64;
        self.pts_us.saturating_add(elapsed)
    }
}

/// Window used to estimate the minimum transit (maximum pts - arrival offset).
const PLAYOUT_WINDOW: Duration = Duration::from_secs(10);
/// Maximum rate of change of the estimated offset, relative to wall time
/// (0.05 = 50 ms per second). Avoids abrupt jumps of the playout clock.
const PLAYOUT_SLEW_RATIO: f64 = 0.05;
/// If the observed offset moves further than this, a timestamp discontinuity
/// is assumed and the estimate restarts.
const PLAYOUT_RESET_US: i64 = 2_000_000;
/// On connect, the camera delivers a burst of late media. During this time
/// the offset may rise without a slew limit (moving the clock forward), so
/// that initial latency is not dragged along for tens of seconds.
const PLAYOUT_WARMUP: Duration = Duration::from_secs(3);

/// Live playout clock, robust to network jitter.
///
/// Maps camera PTS to local time with `offset = pts - arrival`. The packet
/// that arrives earliest (minimum transit) defines the reference: the maximum
/// offset over a sliding window is used, and the published value moves
/// towards it with a limited slew. A late packet does not move the clock,
/// unlike re-anchoring `LiveTimeline` on every packet.
#[derive(Debug, Clone)]
pub struct PlayoutClock {
    origin: Instant,
    window: VecDeque<(i64, i64)>,
    estimate: Option<i64>,
    last_arrival_us: i64,
    warmup_until_us: i64,
}

impl PlayoutClock {
    pub fn new(origin: Instant) -> Self {
        Self {
            origin,
            window: VecDeque::new(),
            estimate: None,
            last_arrival_us: 0,
            warmup_until_us: 0,
        }
    }

    /// Records a packet and returns the smoothed timeline.
    pub fn observe(&mut self, arrival: Instant, pts_us: i64) -> LiveTimeline {
        let arrival_us = arrival
            .saturating_duration_since(self.origin)
            .as_micros()
            .min(i64::MAX as u128) as i64;
        let offset = pts_us.saturating_sub(arrival_us);
        if self
            .estimate
            .is_some_and(|estimate| (offset - estimate).abs() > PLAYOUT_RESET_US)
        {
            self.window.clear();
            self.estimate = None;
            // `estimate = None` reopens the warmup in the next branch.
        }
        while self
            .window
            .back()
            .is_some_and(|&(_, value)| value <= offset)
        {
            self.window.pop_back();
        }
        self.window.push_back((arrival_us, offset));
        let horizon = arrival_us.saturating_sub(PLAYOUT_WINDOW.as_micros() as i64);
        while self.window.front().is_some_and(|&(at, _)| at < horizon) {
            self.window.pop_front();
        }
        let target = self.window.front().map_or(offset, |&(_, value)| value);
        let estimate = match self.estimate {
            None => {
                self.warmup_until_us = arrival_us.saturating_add(PLAYOUT_WARMUP.as_micros() as i64);
                target
            }
            Some(current) if arrival_us < self.warmup_until_us && target > current => target,
            Some(current) => {
                let elapsed = arrival_us.saturating_sub(self.last_arrival_us).max(0);
                let slew = (elapsed as f64 * PLAYOUT_SLEW_RATIO).round() as i64;
                current + (target - current).clamp(-slew, slew)
            }
        };
        self.estimate = Some(estimate);
        self.last_arrival_us = arrival_us;
        LiveTimeline::new(arrival, arrival_us.saturating_add(estimate))
    }

    /// Published offset (pts - arrival), in µs since `origin`.
    pub fn offset_us(&self) -> Option<i64> {
        self.estimate
    }
}

#[derive(Debug)]
pub struct RtpClock {
    rate: u32,
    stream: StreamClock,
    base: Option<u32>,
    base_time: f64,
}

impl RtpClock {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            stream: StreamClock::new(),
            base: None,
            base_time: 0.0,
        }
    }

    pub fn stream_clock(&self) -> StreamClock {
        self.stream
    }

    pub fn pts_us(&mut self, timestamp: u32) -> i64 {
        let now = self.stream.pts_at(Instant::now()) as f64 / 1_000_000.0;
        let base = match self.base {
            Some(base) => base,
            None => {
                self.base = Some(timestamp);
                self.base_time = now;
                timestamp
            }
        };
        let mut delta = timestamp.wrapping_sub(base) as i64;
        if delta > i64::from(i32::MAX) {
            delta -= 1_i64 << 32;
        }
        let seconds = self.base_time + delta as f64 / f64::from(self.rate);
        (seconds * 1_000_000.0).round() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn stream_clock_maps_wall_to_microseconds() {
        let start = Instant::now();
        let clock = StreamClock::from_start(start);
        assert_eq!(clock.pts_at(start + Duration::from_millis(250)), 250_000);
    }

    #[test]
    fn live_timeline_extrapolates_between_video_packets() {
        let start = Instant::now();
        let timeline = LiveTimeline::new(start, 1_000_000);
        assert_eq!(
            timeline.pts_at(start + Duration::from_millis(25)),
            1_025_000
        );
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn playout_ignores_late_packets() {
        let start = Instant::now();
        let mut clock = PlayoutClock::new(start);
        clock.observe(start, 0);
        // 70 ms of PTS, but it arrives 300 ms late: it must not delay the clock.
        let live = clock.observe(start + ms(370), 70_000);
        assert_eq!(clock.offset_us(), Some(0));
        assert_eq!(live.pts_at(start + ms(370)), 370_000);
    }

    #[test]
    fn playout_jumps_forward_during_warmup() {
        let start = Instant::now();
        let mut clock = PlayoutClock::new(start);
        // Initial burst: the first packet arrives 1 s late.
        clock.observe(start, -1_000_000);
        clock.observe(start + ms(500), 500_000);
        assert_eq!(clock.offset_us(), Some(0));
    }

    #[test]
    fn playout_moves_toward_earlier_arrivals_with_slew() {
        let start = Instant::now();
        let mut clock = PlayoutClock::new(start);
        clock.observe(start, 0);
        // Past the initial warmup.
        clock.observe(start + ms(3_000), 3_000_000);
        // Arrives 100 ms "early": the offset rises, limited to 5 % of 100 ms.
        clock.observe(start + ms(3_100), 3_200_000);
        assert_eq!(clock.offset_us(), Some(5_000));
        for step in 2..=40_u64 {
            clock.observe(
                start + ms(3_000 + 100 * step),
                3_000_000 + 100_000 * step as i64 + 100_000,
            );
        }
        assert_eq!(clock.offset_us(), Some(100_000));
    }

    #[test]
    fn playout_forgets_old_minimum_after_window() {
        let start = Instant::now();
        let mut clock = PlayoutClock::new(start);
        clock.observe(start, 0);
        // From here on everything arrives 200 ms later (drift/route change).
        for step in 1..=200_u64 {
            clock.observe(start + ms(100 * step + 200), 100_000 * step as i64);
        }
        assert_eq!(clock.offset_us(), Some(-200_000));
    }

    #[test]
    fn playout_resets_on_timestamp_discontinuity() {
        let start = Instant::now();
        let mut clock = PlayoutClock::new(start);
        clock.observe(start, 0);
        clock.observe(start + ms(100), 60_000_000);
        assert_eq!(clock.offset_us(), Some(59_900_000));
    }

    #[test]
    fn rtp_clock_advances_with_timestamp_delta() {
        let mut clock = RtpClock::new(1_000_000);
        let first = clock.pts_us(1_000);
        let second = clock.pts_us(1_010);
        assert_eq!(second - first, 10);
    }
}
