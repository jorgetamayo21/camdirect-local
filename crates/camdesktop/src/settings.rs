use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cam_core::CameraConfig;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub number: u8,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub camera: CameraConfig,
    pub audio_enabled: bool,
    pub audio_device: Option<String>,
    pub ptz_speed: u8,
    pub presets: Vec<Preset>,
}

impl AppConfig {
    pub fn default_value() -> Self {
        Self {
            camera: CameraConfig::new("192.0.2.10", "admin", "", 12),
            audio_enabled: true,
            audio_device: None,
            ptz_speed: 20,
            presets: default_presets(),
        }
    }

    pub fn load() -> Result<Option<Self>> {
        let path = config_path()?;
        if path.exists() {
            let text =
                fs::read_to_string(&path).with_context(|| format!("leer {}", path.display()))?;
            let file: FileConfig =
                toml::from_str(&text).with_context(|| format!("parsear {}", path.display()))?;
            return Ok(Some(file.into()));
        }
        Ok(Self::from_legacy_env())
    }

    pub fn save(&self) -> Result<()> {
        let path = config_path()?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let parent = path
            .parent()
            .context("ruta de configuración sin directorio")?;
        let parent_existed = parent.exists();
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        if !parent_existed {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }

        let data = toml::to_string_pretty(&FileConfig::from(self))?;
        let tmp = path.with_extension("toml.tmp");
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.camera.host.trim().is_empty() {
            bail!("falta la IP de la cámara");
        }
        if self.camera.port == 0 {
            bail!("puerto inválido");
        }
        if self.camera.username.trim().is_empty() {
            bail!("falta el usuario");
        }
        if self.camera.password.is_empty() {
            bail!("falta la contraseña");
        }
        if !matches!(self.camera.stream, 11 | 12) {
            bail!("stream inválido");
        }
        if !(1..=63).contains(&self.ptz_speed) {
            bail!("velocidad PTZ fuera de rango");
        }
        let mut seen = std::collections::HashSet::new();
        for preset in &self.presets {
            if preset.number == 0 {
                bail!("el preset 0 es home");
            }
            if !seen.insert(preset.number) {
                bail!("preset duplicado: {}", preset.number);
            }
            if preset.label.trim().is_empty() {
                bail!("preset {} sin etiqueta", preset.number);
            }
        }
        Ok(())
    }

    fn from_legacy_env() -> Option<Self> {
        let path = legacy_env_path()?;
        let camera = CameraConfig::from_env_file(path).ok()?;
        let mut config = Self::default_value();
        config.camera = camera;
        Some(config)
    }
}

pub fn config_path() -> Result<PathBuf> {
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("sin XDG_CONFIG_HOME ni HOME")?;
    Ok(base.join("camdirect-local/config.toml"))
}

pub fn config_exists() -> bool {
    config_path().map(|path| path.exists()).unwrap_or(false)
}

fn legacy_env_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("CAM_ENV") {
        return Some(PathBuf::from(path));
    }
    let home = std::env::var("HOME").ok()?;
    Some(Path::new(&home).join(".config/wifi_cam.env"))
}

fn default_presets() -> Vec<Preset> {
    (1..=8)
        .map(|number| Preset {
            number,
            label: format!("Preset {number}"),
        })
        .collect()
}

#[derive(Serialize, Deserialize)]
struct FileConfig {
    camera: CameraFile,
    audio: AudioFile,
    ptz: PtzFile,
}

#[derive(Serialize, Deserialize)]
struct CameraFile {
    host: String,
    port: u16,
    username: String,
    password: String,
    stream: u16,
}

#[derive(Serialize, Deserialize)]
struct AudioFile {
    enabled: bool,
    device: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PtzFile {
    speed: u8,
    presets: Vec<Preset>,
}

impl From<&AppConfig> for FileConfig {
    fn from(config: &AppConfig) -> Self {
        Self {
            camera: CameraFile {
                host: config.camera.host.clone(),
                port: config.camera.port,
                username: config.camera.username.clone(),
                password: config.camera.password.clone(),
                stream: config.camera.stream,
            },
            audio: AudioFile {
                enabled: config.audio_enabled,
                device: config.audio_device.clone(),
            },
            ptz: PtzFile {
                speed: config.ptz_speed,
                presets: config.presets.clone(),
            },
        }
    }
}

impl From<FileConfig> for AppConfig {
    fn from(file: FileConfig) -> Self {
        let mut camera = CameraConfig::new(
            file.camera.host,
            file.camera.username,
            file.camera.password,
            file.camera.stream,
        );
        camera.port = file.camera.port;
        Self {
            camera,
            audio_enabled: file.audio.enabled,
            audio_device: file.audio.device,
            ptz_speed: file.ptz.speed,
            presets: file.ptz.presets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let config = AppConfig::default_value();
        assert!(config.validate().is_err());
        let mut config = config;
        config.camera.password = "hash".to_string();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn file_config_roundtrip() {
        let mut config = AppConfig::default_value();
        config.camera.password = "hash".to_string();
        config.audio_device = None;
        let text = toml::to_string_pretty(&FileConfig::from(&config)).expect("serialize");
        let file: FileConfig = toml::from_str(&text).expect("parse");
        let back = AppConfig::from(file);
        assert_eq!(back.camera.host, config.camera.host);
        assert_eq!(back.camera.password, "hash");
        assert!(back.audio_device.is_none());
        assert_eq!(back.presets.len(), config.presets.len());
    }

    #[test]
    fn saves_config_file() {
        let mut config = AppConfig::default_value();
        config.camera.password = "hash".to_string();
        let path =
            std::env::temp_dir().join(format!("camdirect-local-test-{}.toml", std::process::id()));
        let _ = fs::remove_file(&path);
        config.save_to(&path).expect("save");
        let text = fs::read_to_string(&path).expect("read");
        assert!(text.contains("password = \"hash\""));
        let _ = fs::remove_file(&path);
    }
}
