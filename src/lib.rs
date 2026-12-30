//! AudioExtractor – Audiospuren aus Videodateien extrahieren und konvertieren.
//!
//! Aufbau:
//! - [`config`]: Pfade, Einstellungen (TOML) und Sitzungen (JSON)
//! - [`ffmpeg`]: Erkennung, Versionen, Download/Installation und Updateprüfung
//! - [`media`]: ffprobe-Analyse, Spurmodelle und FFmpeg-Argumente
//! - [`processing`]: Auftragsplanung, Fortschritt und Worker-Pool
//! - [`app`]: Anwendungszustand, Ereignisse und Abläufe
//! - [`ui`]: egui/eframe-Oberfläche

pub mod app;
pub mod config;
pub mod ffmpeg;
pub mod media;
pub mod processing;
pub mod ui;
