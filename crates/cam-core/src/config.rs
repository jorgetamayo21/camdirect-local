use std::collections::HashMap;
use std::fs;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::error::{Error, Result};

#[derive(Debug, Clone)]
pub struct CameraConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub stream: u16,
}

impl CameraConfig {
    pub fn new(
        host: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
        stream: u16,
    ) -> Self {
        Self {
            host: host.into(),
            port: 80,
            username: username.into(),
            password: password.into(),
            stream,
        }
    }

    pub fn from_env_file(path: impl AsRef<Path>) -> Result<Self> {
        let vars = read_env_file(path)?;
        Self::from_vars(&vars)
    }

    pub fn from_vars(vars: &HashMap<String, String>) -> Result<Self> {
        let host = vars
            .get("CAM_IP")
            .or_else(|| vars.get("CAM_HOST"))
            .cloned()
            .unwrap_or_else(|| "192.0.2.10".to_string());
        let username = vars
            .get("CAM_USER")
            .cloned()
            .ok_or_else(|| Error::Config("falta CAM_USER".to_string()))?;
        let password = vars
            .get("CAM_PASS")
            .cloned()
            .ok_or_else(|| Error::Config("falta CAM_PASS".to_string()))?;
        let port = vars
            .get("CAM_PORT")
            .and_then(|value| value.parse().ok())
            .unwrap_or(80);
        let stream = vars
            .get("CAM_STREAM")
            .and_then(|value| value.parse().ok())
            .unwrap_or(12);
        Ok(Self {
            host,
            port,
            username,
            password,
            stream,
        })
    }

    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    pub fn stream_url(&self) -> String {
        format!("{}/livestream/{}", self.base_url(), self.stream)
    }

    pub fn snapshot_url(&self) -> String {
        format!("{}/snapshot", self.base_url())
    }

    pub fn authorization_header(&self) -> String {
        let token = STANDARD.encode(format!("{}:{}", self.username, self.password));
        format!("Basic {token}")
    }
}

fn read_env_file(path: impl AsRef<Path>) -> Result<HashMap<String, String>> {
    let mut vars = HashMap::new();
    let content = fs::read_to_string(path)?;
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let quoted = value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')));
        let value = if quoted {
            &value[1..value.len() - 1]
        } else {
            value
        };
        vars.insert(key.trim().to_string(), value.to_string());
    }
    Ok(vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_urls_and_auth() {
        let config = CameraConfig::new("192.0.2.10", "admin", "secret", 12);
        assert_eq!(config.stream_url(), "http://192.0.2.10:80/livestream/12");
        assert_eq!(config.snapshot_url(), "http://192.0.2.10:80/snapshot");
        assert_eq!(config.authorization_header(), "Basic YWRtaW46c2VjcmV0");
    }

    #[test]
    fn reads_config_from_vars() {
        let mut vars = HashMap::new();
        vars.insert("CAM_IP".to_string(), "192.0.2.20".to_string());
        vars.insert("CAM_USER".to_string(), "admin".to_string());
        vars.insert("CAM_PASS".to_string(), "hash".to_string());
        vars.insert("CAM_STREAM".to_string(), "11".to_string());
        let config = CameraConfig::from_vars(&vars).expect("config");
        assert_eq!(config.host, "192.0.2.20");
        assert_eq!(config.stream, 11);
        assert_eq!(config.port, 80);
    }
}
