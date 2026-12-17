use std::time::Duration;

use crate::config::CameraConfig;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Up,
    Down,
    Left,
    Right,
}

impl Axis {
    fn action(self) -> &'static str {
        match self {
            Axis::Up => "up",
            Axis::Down => "down",
            Axis::Left => "left",
            Axis::Right => "right",
        }
    }
}

pub struct PtzClient {
    config: CameraConfig,
    agent: ureq::Agent,
}

impl PtzClient {
    pub fn new(config: &CameraConfig) -> Self {
        Self {
            config: config.clone(),
            agent: ureq::AgentBuilder::new()
                .timeout_read(Duration::from_secs(5))
                .build(),
        }
    }

    pub fn move_pulse(&self, axis: Axis, speed: u8) -> Result<()> {
        self.ptz(axis.action(), 1, speed)
    }

    pub fn move_continuous(&self, axis: Axis, speed: u8) -> Result<()> {
        self.ptz(axis.action(), 0, speed)
    }

    pub fn stop(&self, speed: u8) -> Result<()> {
        self.ptz("stop", 0, speed)
    }

    pub fn auto(&self, speed: u8) -> Result<()> {
        self.ptz("auto", 0, speed)
    }

    pub fn go_preset(&self, number: u8) -> Result<()> {
        self.preset("goto", number, None)
    }

    pub fn save_preset(&self, number: u8) -> Result<()> {
        self.preset("set", number, Some(1))
    }

    pub fn clear_preset(&self, number: u8) -> Result<()> {
        self.preset("set", number, Some(0))
    }

    fn ptz(&self, action: &str, step: u8, speed: u8) -> Result<()> {
        let url = self.ptz_url(action, step, speed);
        self.get(&url)
    }

    fn preset(&self, action: &str, number: u8, status: Option<u8>) -> Result<()> {
        let mut url = format!(
            "{}/cgi-bin/hi3510/preset.cgi?-act={}&-number={number}",
            self.config.base_url(),
            action
        );
        if let Some(status) = status {
            url.push_str(&format!("&-status={status}"));
        }
        self.get(&url)
    }

    fn ptz_url(&self, action: &str, step: u8, speed: u8) -> String {
        let speed = speed.clamp(1, 63);
        format!(
            "{}/cgi-bin/hi3510/ptzctrl.cgi?-step={step}&-act={action}&-speed={speed}",
            self.config.base_url()
        )
    }

    fn get(&self, url: &str) -> Result<()> {
        let response = self
            .agent
            .get(url)
            .set("Authorization", &self.config.authorization_header())
            .call()
            .map_err(|err| Error::Http(err.to_string()))?;
        let body = response
            .into_string()
            .map_err(|err| Error::Http(err.to_string()))?;
        let lower = body.to_lowercase();
        if lower.contains("error") || !lower.contains("success") {
            return Err(Error::Protocol(format!(
                "camera rejected PTZ: {}",
                body.trim()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_ptz_url() {
        let client = PtzClient::new(&CameraConfig::new("192.0.2.10", "admin", "secret", 12));
        assert_eq!(
            client.ptz_url("up", 1, 99),
            "http://192.0.2.10:80/cgi-bin/hi3510/ptzctrl.cgi?-step=1&-act=up&-speed=63"
        );
    }
}
