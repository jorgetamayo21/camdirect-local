use std::time::Instant;

#[derive(Debug)]
pub struct RtpClock {
    rate: u32,
    start: Instant,
    base: Option<u32>,
    base_time: f64,
}

impl RtpClock {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            start: Instant::now(),
            base: None,
            base_time: 0.0,
        }
    }

    pub fn pts_us(&mut self, timestamp: u32) -> i64 {
        let now = self.start.elapsed().as_secs_f64();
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
