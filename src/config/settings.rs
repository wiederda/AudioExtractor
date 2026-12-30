//! Persistente Anwendungseinstellungen (TOML).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Farbschema der Oberfläche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::Light => "Hell",
            ThemeChoice::Dark => "Dunkel",
            ThemeChoice::System => "Systemdesign",
        }
    }
}

/// Verhalten der FFmpeg-Updateprüfung beim Schließen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    /// Beim Schließen fragen (Standard).
    #[default]
    Ask,
    /// Beim Schließen automatisch prüfen, ohne zu fragen.
    AlwaysCheck,
    /// Beim Schließen weder prüfen noch fragen.
    NeverCheck,
}

impl UpdateMode {
    pub const ALL: [UpdateMode; 3] = [
        UpdateMode::Ask,
        UpdateMode::AlwaysCheck,
        UpdateMode::NeverCheck,
    ];

    pub fn label(self) -> &'static str {
        match self {
            UpdateMode::Ask => "Beim Schließen fragen",
            UpdateMode::AlwaysCheck => "Beim Schließen automatisch prüfen (nicht mehr fragen)",
            UpdateMode::NeverCheck => "Nie prüfen und nicht fragen",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            UpdateMode::Ask => {
                "Beim Schließen erscheint die Frage „Möchtest du nach FFmpeg-Updates suchen?“ mit vier Auswahlmöglichkeiten."
            }
            UpdateMode::AlwaysCheck => {
                "Beim Schließen wird ohne Nachfrage nach FFmpeg-Updates gesucht und bei Bedarf ein Update angeboten."
            }
            UpdateMode::NeverCheck => {
                "Beim Schließen wird weder geprüft noch gefragt. Die Updateprüfung kann hier jederzeit wieder aktiviert werden."
            }
        }
    }
}

/// Betriebsart der Verarbeitung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OperationMode {
    /// Audiospur unverändert herauslösen (keine Neukodierung).
    Extract,
    /// Audiospur dekodieren und in ein Zielformat umwandeln.
    #[default]
    Convert,
}

/// Zielformat der Konvertierung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Mp3,
    Flac,
    Wav,
    Aac,
    Opus,
    M4a,
}

impl OutputFormat {
    pub const ALL: [OutputFormat; 6] = [
        OutputFormat::Mp3,
        OutputFormat::Flac,
        OutputFormat::Wav,
        OutputFormat::Aac,
        OutputFormat::Opus,
        OutputFormat::M4a,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OutputFormat::Mp3 => "MP3",
            OutputFormat::Flac => "FLAC",
            OutputFormat::Wav => "WAV",
            OutputFormat::Aac => "AAC",
            OutputFormat::Opus => "OPUS",
            OutputFormat::M4a => "M4A",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Mp3 => "mp3",
            OutputFormat::Flac => "flac",
            OutputFormat::Wav => "wav",
            OutputFormat::Aac => "aac",
            OutputFormat::Opus => "opus",
            OutputFormat::M4a => "m4a",
        }
    }

    pub fn muxer(self) -> &'static str {
        match self {
            OutputFormat::Mp3 => "mp3",
            OutputFormat::Flac => "flac",
            OutputFormat::Wav => "wav",
            OutputFormat::Aac => "adts",
            OutputFormat::Opus => "ogg",
            OutputFormat::M4a => "ipod",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            OutputFormat::Mp3 => "MP3 (LAME-Encoder, CBR oder VBR)",
            OutputFormat::Flac => "FLAC (verlustfrei)",
            OutputFormat::Wav => "WAV (PCM, unkomprimiert)",
            OutputFormat::Aac => "AAC (ADTS-Rohdaten)",
            OutputFormat::Opus => "OPUS (Ogg-Container)",
            OutputFormat::M4a => "M4A (AAC im MP4-Container)",
        }
    }
}

/// Kanalauswahl.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Channels {
    #[default]
    Original,
    Stereo,
    Mono,
}

impl Channels {
    pub const ALL: [Channels; 3] = [Channels::Original, Channels::Stereo, Channels::Mono];

    pub fn label(self) -> &'static str {
        match self {
            Channels::Original => "Original",
            Channels::Stereo => "Stereo",
            Channels::Mono => "Mono",
        }
    }

    pub fn ffmpeg_arg(self) -> Option<&'static str> {
        match self {
            Channels::Original => None,
            Channels::Stereo => Some("2"),
            Channels::Mono => Some("1"),
        }
    }
}

/// CBR- oder VBR-Modus für die MP3-Kodierung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BitrateMode {
    #[default]
    Cbr,
    Vbr,
}

impl BitrateMode {
    pub fn label(self) -> &'static str {
        match self {
            BitrateMode::Cbr => "CBR (konstante Bitrate)",
            BitrateMode::Vbr => "VBR (variable Bitrate)",
        }
    }
}

pub const MP3_BITRATES: [u32; 4] = [128, 192, 256, 320];
pub const LOSSY_BITRATES: [u32; 5] = [96, 128, 192, 256, 320];
pub const SAMPLE_RATES: [u32; 9] = [
    8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000,
];

/// Einstellungen für die MP3-Konvertierung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mp3Settings {
    pub bitrate_kbps: u32,
    pub mode: BitrateMode,
    pub vbr_quality: u8,
    pub channels: Channels,
    /// 0 bedeutet: Abtastrate der Quelle beibehalten.
    pub sample_rate: u32,
    pub copy_metadata: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub comment: String,
    pub track: String,
    pub genre: String,
}

impl Default for Mp3Settings {
    fn default() -> Self {
        Self {
            bitrate_kbps: 192,
            mode: BitrateMode::Cbr,
            vbr_quality: 2,
            channels: Channels::Original,
            sample_rate: 0,
            copy_metadata: true,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            year: String::new(),
            comment: String::new(),
            track: String::new(),
            genre: String::new(),
        }
    }
}

/// Einstellungen für die übrigen Zielformate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversionSettings {
    pub mp3: Mp3Settings,
    /// Bitrate für AAC, M4A und OPUS in kbit/s.
    pub lossy_bitrate_kbps: u32,
    /// FLAC-Kompressionsstufe (0..=8).
    pub flac_compression: u8,
    /// WAV-Bittiefe (16 oder 24).
    pub wav_bit_depth: u16,
    pub channels: Channels,
    /// 0 bedeutet: Abtastrate der Quelle beibehalten.
    pub sample_rate: u32,
    pub copy_metadata: bool,
}

impl Default for ConversionSettings {
    fn default() -> Self {
        Self {
            mp3: Mp3Settings::default(),
            lossy_bitrate_kbps: 192,
            flac_compression: 5,
            wav_bit_depth: 16,
            channels: Channels::Original,
            sample_rate: 0,
            copy_metadata: true,
        }
    }
}

/// Gespeicherte Fenstergröße und -position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    pub width: f32,
    pub height: f32,
    pub x: Option<f32>,
    pub y: Option<f32>,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            width: 1240.0,
            height: 800.0,
            x: None,
            y: None,
        }
    }
}

/// Vollständige Anwendungseinstellungen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemeChoice,
    pub max_parallel: usize,
    pub operation_mode: OperationMode,
    pub output_format: OutputFormat,
    /// Ausgaben im Quellordner der jeweiligen Datei ablegen.
    pub use_source_dir: bool,
    /// Letztes eigenes Zielverzeichnis (wird verwendet, wenn `use_source_dir` falsch ist).
    pub target_dir: String,
    pub last_source_dir: String,
    pub name_schema: String,
    pub overwrite_existing: bool,
    pub show_info_panel: bool,
    /// Vor dem Entfernen von Dateien aus der Liste nachfragen.
    pub confirm_remove: bool,
    pub update_mode: UpdateMode,
    pub conversion: ConversionSettings,
    pub window: WindowSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            max_parallel: default_parallelism(),
            operation_mode: OperationMode::Convert,
            output_format: OutputFormat::Mp3,
            use_source_dir: true,
            target_dir: String::new(),
            last_source_dir: String::new(),
            name_schema: "{name}_{lang}".to_owned(),
            overwrite_existing: false,
            show_info_panel: true,
            confirm_remove: true,
            update_mode: UpdateMode::Ask,
            conversion: ConversionSettings::default(),
            window: WindowSettings::default(),
        }
    }
}

pub fn default_parallelism() -> usize {
    std::thread::available_parallelism()
        .map(|value| value.get().clamp(1, 4))
        .unwrap_or(1)
}

impl AppSettings {
    /// Lädt die TOML-Konfiguration. Fehlt die Datei, werden Standardwerte geliefert.
    /// Bei einem Lesefehler wird der Fehlertext zusätzlich zurückgegeben.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        if !path.exists() {
            return (Self::default(), None);
        }
        match rust_core_config::load_toml::<AppSettings>(path) {
            Ok(mut settings) => {
                settings.sanitize();
                (settings, None)
            }
            Err(error) => (
                Self::default(),
                Some(format!(
                    "Die Konfiguration '{}' konnte nicht geladen werden; es gelten die Standardwerte: {error}",
                    path.display()
                )),
            ),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut settings = self.clone();
        settings.sanitize();
        rust_core_config::save_toml(path, &settings).map_err(|error| error.to_string())
    }

    /// Begrenzt Werte auf gültige Bereiche (z. B. nach manueller Bearbeitung der TOML-Datei).
    pub fn sanitize(&mut self) {
        let max_cores = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .clamp(1, 8);
        self.max_parallel = self.max_parallel.clamp(1, max_cores * 2);
        if !MP3_BITRATES.contains(&self.conversion.mp3.bitrate_kbps) {
            self.conversion.mp3.bitrate_kbps = 192;
        }
        self.conversion.mp3.vbr_quality = self.conversion.mp3.vbr_quality.min(9);
        if self.conversion.mp3.sample_rate != 0
            && !SAMPLE_RATES.contains(&self.conversion.mp3.sample_rate)
        {
            self.conversion.mp3.sample_rate = 0;
        }
        if !LOSSY_BITRATES.contains(&self.conversion.lossy_bitrate_kbps) {
            self.conversion.lossy_bitrate_kbps = 192;
        }
        self.conversion.flac_compression = self.conversion.flac_compression.min(8);
        if self.conversion.wav_bit_depth != 16 && self.conversion.wav_bit_depth != 24 {
            self.conversion.wav_bit_depth = 16;
        }
        if self.conversion.sample_rate != 0
            && !SAMPLE_RATES.contains(&self.conversion.sample_rate)
        {
            self.conversion.sample_rate = 0;
        }
        if self.name_schema.trim().is_empty() {
            self.name_schema = "{name}_{lang}".to_owned();
        }
        if self.window.width < 600.0 || !self.window.width.is_finite() {
            self.window.width = 1240.0;
        }
        if self.window.height < 400.0 || !self.window.height.is_finite() {
            self.window.height = 800.0;
        }
        if let Some(x) = self.window.x
            && !x.is_finite()
        {
            self.window.x = None;
        }
        if let Some(y) = self.window.y
            && !y.is_finite()
        {
            self.window.y = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mp3_is_192_cbr() {
        let settings = AppSettings::default();
        assert_eq!(settings.conversion.mp3.bitrate_kbps, 192);
        assert_eq!(settings.conversion.mp3.mode, BitrateMode::Cbr);
        assert_eq!(settings.output_format, OutputFormat::Mp3);
    }

    #[test]
    fn defaults_roundtrip_through_toml() {
        let directory = std::env::temp_dir().join(format!(
            "audioextractor-settings-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("config.toml");
        let mut settings = AppSettings::default();
        settings.theme = ThemeChoice::Dark;
        settings.update_mode = UpdateMode::NeverCheck;
        settings.conversion.mp3.bitrate_kbps = 320;
        settings.conversion.mp3.mode = BitrateMode::Vbr;
        settings.conversion.mp3.artist = "Künstler".to_owned();
        settings.save(&path).unwrap();
        let (loaded, error) = AppSettings::load(&path);
        assert!(error.is_none());
        assert_eq!(loaded, settings);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn sanitize_fixes_invalid_values() {
        let mut settings = AppSettings::default();
        settings.max_parallel = 0;
        settings.conversion.mp3.bitrate_kbps = 999;
        settings.conversion.flac_compression = 50;
        settings.name_schema = "   ".to_owned();
        settings.sanitize();
        assert_eq!(settings.max_parallel, 1);
        assert_eq!(settings.conversion.mp3.bitrate_kbps, 192);
        assert_eq!(settings.conversion.flac_compression, 8);
        assert_eq!(settings.name_schema, "{name}_{lang}");
    }
}
