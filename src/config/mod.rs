//! Konfiguration, Sitzungsverwaltung und benutzerspezifische Pfade.

pub mod session;
pub mod settings;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use session::{SessionData, SessionFile};
pub use settings::{
    AppSettings, BitrateMode, Channels, ConversionSettings, LOSSY_BITRATES, MP3_BITRATES,
    Mp3Settings, OperationMode, OutputFormat, SAMPLE_RATES, ThemeChoice, UpdateMode, WindowSettings,
};

pub const APP_NAME: &str = "AudioExtractor";

/// Alle vom Programm verwendeten Verzeichnisse und Dateien im Benutzerprofil.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_file: PathBuf,
    pub session_file: PathBuf,
    pub data_dir: PathBuf,
    pub ffmpeg_dir: PathBuf,
    pub log_file: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let config_dir = rust_core_platform::directories::config_dir(APP_NAME)
            .map(PathBuf::from)
            .unwrap_or_else(|_| fallback_user_dir().join(".config").join(APP_NAME));
        let data_dir = rust_core_platform::directories::app_data_dir(APP_NAME)
            .map(PathBuf::from)
            .unwrap_or_else(|_| fallback_user_dir().join(".local").join("share").join(APP_NAME));
        let ffmpeg_dir = data_dir.join("ffmpeg");
        let log_file = data_dir.join("logs").join("audioextractor.log");
        Self {
            config_file: config_dir.join("config.toml"),
            session_file: config_dir.join("session.json"),
            data_dir,
            ffmpeg_dir,
            log_file,
        }
    }

    /// Pfad der registrierten verwalteten FFmpeg-Installation.
    pub fn install_record_file(&self) -> PathBuf {
        self.ffmpeg_dir.join("installation.json")
    }
}

fn fallback_user_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Registrierte verwaltete FFmpeg-Installation (installation.json im Benutzerverzeichnis).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InstallRecord {
    pub source_id: String,
    pub release_tag: String,
    pub version_label: String,
    pub fingerprint: String,
    pub installed_at: String,
    pub version_output: String,
}

impl InstallRecord {
    pub fn load(paths: &AppPaths) -> Option<Self> {
        let path = paths.install_record_file();
        let content = std::fs::read_to_string(&path).ok()?;
        serde_json::from_str(&content).ok()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let content = serde_json::to_string_pretty(self)
            .map_err(|error| format!("Installationsdatensatz kann nicht serialisiert werden: {error}"))?;
        rust_core_filesystem::safe_ops::safe_write(&path.to_string_lossy(), &content)
            .map_err(|error| format!("Installationsdatensatz kann nicht gespeichert werden: {error}"))
    }
}

use std::path::Path;
