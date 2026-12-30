//! Zustandsmodelle der Oberfläche (Dateien, Aufträge, Dialoge, Abläufe).

use std::path::{Path, PathBuf};

use crate::config::InstallRecord;
use crate::ffmpeg::download::FfmpegProgress;
use crate::ffmpeg::manager::{FfmpegEnvironment, UpdateCheck};
use crate::media::streams::{AudioTrack, MediaInfo};
use crate::processing::progress::JobProgress;
use crate::processing::queue::JobRequest;

/// Ansichten der linken Navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavView {
    #[default]
    Files,
    Tracks,
    Output,
    Processing,
    Ffmpeg,
}

impl NavView {
    pub const ALL: [NavView; 5] = [
        NavView::Files,
        NavView::Tracks,
        NavView::Output,
        NavView::Processing,
        NavView::Ffmpeg,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NavView::Files => "Dateien",
            NavView::Tracks => "Audiospuren",
            NavView::Output => "Ausgabe",
            NavView::Processing => "Verarbeitung",
            NavView::Ffmpeg => "FFmpeg",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            NavView::Files => "📁",
            NavView::Tracks => "🎵",
            NavView::Output => "🎚",
            NavView::Processing => "▶",
            NavView::Ffmpeg => "🔧",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            NavView::Files => "Dateien hinzufügen, auswählen und verwalten",
            NavView::Tracks => "Audiospuren prüfen und auswählen",
            NavView::Output => "Verfahren, Format und Ausgabeort festlegen",
            NavView::Processing => "Warteschlange, Fortschritt und Ergebnisse",
            NavView::Ffmpeg => "FFmpeg-Installation und Updates verwalten",
        }
    }
}

/// Zustand einer Datei in der Dateiliste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    /// Noch nicht analysiert (z. B. FFmpeg fehlt oder Analyse steht aus).
    Queued,
    Probing,
    Ready,
    Failed,
    /// Beim Laden der Sitzung war die Datei nicht mehr vorhanden.
    Missing,
}

impl FileStatus {
    pub fn label(self) -> &'static str {
        match self {
            FileStatus::Queued => "Wartet auf Analyse",
            FileStatus::Probing => "Wird analysiert …",
            FileStatus::Ready => "Bereit",
            FileStatus::Failed => "Fehler",
            FileStatus::Missing => "Datei fehlt",
        }
    }
}

/// Eine Datei in der Dateiliste samt Analyseergebnis und Spurauswahl.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub id: u64,
    pub path: PathBuf,
    pub status: FileStatus,
    pub media: Option<MediaInfo>,
    pub error: Option<String>,
    /// Aus einer Sitzung wiederhergestellte Stream-Indizes, die nach der
    /// Analyse angewendet werden.
    pub pending_selection: Option<Vec<usize>>,
}

impl FileEntry {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub fn directory(&self) -> PathBuf {
        self.path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn tracks(&self) -> &[AudioTrack] {
        self.media
            .as_ref()
            .map(|media| media.tracks.as_slice())
            .unwrap_or(&[])
    }

    pub fn tracks_mut(&mut self) -> &mut [AudioTrack] {
        match self.media.as_mut() {
            Some(media) => media.tracks.as_mut_slice(),
            None => &mut [],
        }
    }

    pub fn selected_count(&self) -> usize {
        self.tracks().iter().filter(|track| track.selected).count()
    }

    pub fn selected_streams(&self) -> Vec<usize> {
        self.tracks()
            .iter()
            .filter(|track| track.selected)
            .map(|track| track.index)
            .collect()
    }

    pub fn total_duration(&self) -> Option<f64> {
        self.media.as_ref().and_then(|media| {
            media
                .duration
                .or_else(|| media.tracks.iter().filter_map(|track| track.duration).reduce(f64::max))
        })
    }

    /// Kurze Statuszeile für Listen und Übersichten.
    pub fn status_line(&self) -> String {
        match self.status {
            FileStatus::Ready => {
                let count = self.tracks().len();
                let selected = self.selected_count();
                let tracks = if count == 1 {
                    "1 Audiospur".to_owned()
                } else {
                    format!("{count} Audiospuren")
                };
                format!("Bereit · {tracks} · {selected} ausgewählt")
            }
            FileStatus::Failed => match &self.error {
                Some(error) => format!("Fehler: {error}"),
                None => "Fehler bei der Analyse".to_owned(),
            },
            FileStatus::Missing => match &self.error {
                Some(error) => format!("Datei fehlt: {error}"),
                None => "Die Datei wurde nicht gefunden.".to_owned(),
            },
            other => other.label().to_owned(),
        }
    }
}

/// Zustand eines Auftrags in der Warteschlange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn label(self) -> &'static str {
        match self {
            JobStatus::Waiting => "Wartend",
            JobStatus::Running => "Läuft",
            JobStatus::Done => "Fertig",
            JobStatus::Failed => "Fehlgeschlagen",
            JobStatus::Cancelled => "Abgebrochen",
        }
    }
}

/// Ein Auftrag mit aktuellem Zustand und Fortschritt.
#[derive(Debug, Clone)]
pub struct JobEntry {
    pub job: JobRequest,
    pub status: JobStatus,
    pub progress: JobProgress,
    pub message: Option<String>,
}

impl JobEntry {
    /// Anteil am Gesamtfortschritt (0.0–1.0). Abgeschlossene, fehlgeschlagene
    /// und abgebrochene Aufträge zählen als erledigt.
    pub fn fraction(&self) -> f32 {
        match self.status {
            JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled => 1.0,
            JobStatus::Waiting => 0.0,
            JobStatus::Running => self
                .progress
                .percent
                .map(|percent| (percent / 100.0).clamp(0.0, 1.0))
                .unwrap_or(0.0),
        }
    }

    pub fn is_finished(&self) -> bool {
        matches!(
            self.status,
            JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled
        )
    }
}

/// Einheitlicher Dialogtyp für modale Fenster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dialog {
    #[default]
    None,
    About,
    VersionInfo,
    License,
    ViewOptions,
    SettingsGeneral,
    SettingsFormats,
    SettingsUpdate,
}

impl Dialog {
    pub fn is_settings(self) -> bool {
        matches!(
            self,
            Dialog::SettingsGeneral | Dialog::SettingsFormats | Dialog::SettingsUpdate
        )
    }
}

/// Einfacher Meldungsdialog (Fehler/Hinweis).
#[derive(Debug, Clone)]
pub struct MessageDialog {
    pub title: String,
    pub text: String,
}

/// Ablauf beim Schließen des Fensters (Updateprüfung, Bestätigungen).
#[derive(Debug)]
pub enum ExitFlow {
    None,
    /// Verarbeitung läuft: Bestätigung vor dem Beenden.
    ConfirmRunning,
    /// Frage „Möchtest du nach FFmpeg-Updates suchen?“ mit vier Antworten.
    AskUpdate,
    /// Updateprüfung läuft.
    Checking,
    /// Ergebnis der Updateprüfung.
    CheckResult(Result<UpdateCheck, String>),
    /// Update/Installation läuft (optional mit Fortschritt).
    Installing(Option<FfmpegProgress>),
    /// Ergebnis der Installation.
    InstallResult(Result<InstallRecord, String>),
    /// Verarbeitung wird für das Beenden abgebrochen.
    WaitingCancel,
    /// Fenster schließen und beenden.
    ExitNow,
}

/// Zustand der FFmpeg-Verwaltung in der Oberfläche.
#[derive(Debug)]
pub struct FfmpegState {
    pub environment: FfmpegEnvironment,
    pub checking: bool,
    pub check_result: Option<Result<UpdateCheck, String>>,
    pub installing: bool,
    pub install_progress: Option<FfmpegProgress>,
    pub install_result: Option<Result<InstallRecord, String>>,
}

impl FfmpegState {
    pub fn new(environment: FfmpegEnvironment) -> Self {
        Self {
            environment,
            checking: false,
            check_result: None,
            installing: false,
            install_progress: None,
            install_result: None,
        }
    }
}
