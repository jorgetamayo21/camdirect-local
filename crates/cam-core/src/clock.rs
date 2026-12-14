use std::time::Instant;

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

    #[test]
    fn rtp_clock_advances_with_timestamp_delta() {
        let mut clock = RtpClock::new(1_000_000);
        let first = clock.pts_us(1_000);
        let second = clock.pts_us(1_010);
        assert_eq!(second - first, 10);
    }
}
