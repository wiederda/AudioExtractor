//! Sitzungsdaten (JSON): zuletzt geöffnete Dateien und Spurauswahl.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionData {
    #[serde(default)]
    pub files: Vec<SessionFile>,
    #[serde(default)]
    pub selected_file: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionFile {
    pub path: String,
    #[serde(default)]
    pub selected_streams: Vec<usize>,
    #[serde(default)]
    pub completed_streams: Vec<usize>,
}

impl SessionData {
    pub fn load(path: &Path) -> (Self, Option<String>) {
        if !path.exists() {
            return (Self::default(), None);
        }
        let content = match rust_core_filesystem::file_ops::read_string(&path.to_string_lossy()) {
            Ok(content) => content,
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!("Sitzung konnte nicht gelesen werden: {error}")),
                );
            }
        };
        match serde_json::from_str::<SessionData>(&content) {
            Ok(data) => (data, None),
            Err(error) => (
                Self::default(),
                Some(format!("Die gespeicherte Sitzung ist ungültig: {error}")),
            ),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let content = serde_json::to_string_pretty(self)
            .map_err(|error| format!("Sitzung kann nicht serialisiert werden: {error}"))?;
        rust_core_filesystem::safe_ops::safe_write(&path.to_string_lossy(), &content)
            .map_err(|error| format!("Sitzung kann nicht gespeichert werden: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_roundtrip() {
        let directory = std::env::temp_dir().join(format!(
            "audioextractor-session-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("session.json");
        let session = SessionData {
            files: vec![SessionFile {
                path: "C:/Videos/Film.mkv".to_owned(),
                selected_streams: vec![1, 3],
                completed_streams: vec![1],
            }],
            selected_file: Some("C:/Videos/Film.mkv".to_owned()),
        };
        session.save(&path).unwrap();
        let (loaded, error) = SessionData::load(&path);
        assert!(error.is_none());
        assert_eq!(loaded, session);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
