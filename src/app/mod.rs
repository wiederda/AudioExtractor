//! Anwendungslogik und eframe-Integration.
//!
//! Die Oberfläche liegt in [`crate::ui`]; dieses Modul verwaltet Zustand,
//! Hintergrundaufgaben, Sitzung, Einstellungen und den Beenden-Ablauf.

use eframe::egui;
pub mod events;
pub mod state;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::App;

use crate::app::events::{AppEvent, CheckPurpose, InstallPurpose};
use crate::app::state::{
    Dialog, ExitFlow, FfmpegState, FileEntry, FileStatus, JobEntry, JobStatus, MessageDialog,
    NavView,
};
use crate::config::{AppPaths, AppSettings, SessionData, SessionFile, ThemeChoice, UpdateMode};
use crate::ffmpeg::download::FfmpegProgress;
use crate::ffmpeg::manager::{self, FfmpegEnvironment};
use crate::media::probe;
use crate::media::streams::apply_selection_pattern;
use crate::processing::progress::JobProgress;
use crate::processing::queue::{self, JobSource, RunSummary};
use crate::processing::worker::{self, RunControl, WorkerEvent};
use crate::ui;

/// Hauptzustand der Anwendung.
pub struct AudioExtractorApp {
    pub ctx: egui::Context,
    pub paths: AppPaths,
    pub settings: AppSettings,
    pub files: Vec<FileEntry>,
    pub selected_file_id: Option<u64>,
    pub next_file_id: u64,
    pub next_job_id: u64,
    pub active_view: NavView,
    /// Sprachfilter der Spurenansicht (leer = alle Sprachen).
    pub language_filter: String,
    pub jobs: Vec<JobEntry>,
    /// Erfolgreich verarbeitete Spuren je Datei innerhalb der Sitzung.
    completed_streams: HashMap<u64, HashSet<usize>>,
    pub run_active: bool,
    pub run_control: Option<RunControl>,
    pub last_run_summary: Option<RunSummary>,
    pub ffmpeg: FfmpegState,
    pub tx: Sender<AppEvent>,
    pub rx: Receiver<AppEvent>,
    pub dialog: Dialog,
    pub exit_flow: ExitFlow,
    pub allow_close: bool,
    window_hidden_for_exit: bool,
    pub pending_remove: Option<u64>,
    pub pending_probes: VecDeque<u64>,
    pub probes_in_flight: usize,
    pub session_dirty: bool,
    pub session_dirty_since: Option<Instant>,
    pub settings_dirty: bool,
    pub settings_dirty_since: Option<Instant>,
    pub applied_theme: Option<ThemeChoice>,
    pub status_message: Option<String>,
    pub message: Option<MessageDialog>,
}

/// Passt Abstände und Eckenradien für ein modernes, ruhiges Erscheinungsbild an.
fn configure_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(6);
        style.visuals.window_corner_radius = egui::CornerRadius::same(10);
        style.visuals.menu_corner_radius = egui::CornerRadius::same(8);
        for widget in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
        ] {
            widget.corner_radius = egui::CornerRadius::same(6);
        }
    });
}

impl AudioExtractorApp {
    pub fn new(ctx: egui::Context, paths: AppPaths, settings: AppSettings) -> Self {
        configure_style(&ctx);
        let (tx, rx) = mpsc::channel();
        let environment = FfmpegEnvironment::refresh(&paths);
        let mut app = Self {
            ctx: ctx.clone(),
            paths,
            settings,
            files: Vec::new(),
            selected_file_id: None,
            next_file_id: 1,
            next_job_id: 1,
            active_view: NavView::Files,
            language_filter: String::new(),
            jobs: Vec::new(),
            completed_streams: HashMap::new(),
            run_active: false,
            run_control: None,
            last_run_summary: None,
            ffmpeg: FfmpegState::new(environment),
            tx,
            rx,
            dialog: Dialog::None,
            exit_flow: ExitFlow::None,
            allow_close: false,
            window_hidden_for_exit: false,
            pending_remove: None,
            pending_probes: VecDeque::new(),
            probes_in_flight: 0,
            session_dirty: false,
            session_dirty_since: None,
            settings_dirty: false,
            settings_dirty_since: None,
            applied_theme: None,
            status_message: None,
            message: None,
        };
        app.apply_theme();

        if app.ffmpeg.environment.active.is_none() {
            app.status_message = Some(
                "FFmpeg wurde nicht gefunden. Bitte in der FFmpeg-Verwaltung installieren."
                    .to_owned(),
            );
        }

        // Sitzung des letzten Laufs automatisch wiederherstellen.
        let (session, error) = SessionData::load(&app.paths.session_file);
        if let Some(error) = error {
            // Eine ungültige automatische Sitzungsdatei wird verworfen, damit
            // sie beim nächsten Start nicht erneut gemeldet wird.
            let _ = std::fs::remove_file(&app.paths.session_file);
            app.session_dirty = false;
            app.session_dirty_since = None;
            app.show_message("Sitzung", format!("{error}\nDie Sitzung wurde verworfen."));
        } else if !session.files.is_empty() {
            let count = session.files.len();
            app.restore_session(session);
            app.status_message = Some(format!(
                "Letzte Sitzung mit {count} Datei(en) wiederhergestellt. Laufende Aufträge werden nicht automatisch fortgesetzt."
            ));
        }
        app
    }

    // ------------------------------------------------------------------
    // Zeitgesteuerte Abläufe
    // ------------------------------------------------------------------

    pub fn apply_theme(&mut self) {
        if self.applied_theme != Some(self.settings.theme) {
            let preference = match self.settings.theme {
                ThemeChoice::Light => egui::ThemePreference::Light,
                ThemeChoice::Dark => egui::ThemePreference::Dark,
                ThemeChoice::System => egui::ThemePreference::System,
            };
            self.ctx.set_theme(preference);
            self.applied_theme = Some(self.settings.theme);
        }
    }

    pub fn mark_session_dirty(&mut self) {
        self.session_dirty = true;
        self.session_dirty_since = Some(Instant::now());
    }

    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
        self.settings_dirty_since = Some(Instant::now());
    }

    /// Speichert die Einstellungen sofort (z. B. beim Beenden oder nach einer
    /// Dialogentscheidung zum Updateverhalten).
    pub fn save_settings_now(&mut self) {
        self.settings.sanitize();
        self.settings_dirty = false;
        self.settings_dirty_since = None;
        if let Err(error) = self.settings.save(&self.paths.config_file) {
            self.status_message = Some(format!(
                "Einstellungen konnten nicht gespeichert werden: {error}"
            ));
        }
    }

    fn autosave_tick(&mut self) {
        if self.session_dirty
            && self
                .session_dirty_since
                .is_some_and(|since| since.elapsed() >= Duration::from_millis(1200))
        {
            self.session_dirty = false;
            self.session_dirty_since = None;
            if let Err(error) = self.save_session_now() {
                self.show_message("Sitzung konnte nicht gespeichert werden", error);
            }
        }
        if self.settings_dirty
            && self
                .settings_dirty_since
                .is_some_and(|since| since.elapsed() >= Duration::from_millis(700))
        {
            self.settings_dirty = false;
            self.settings_dirty_since = None;
            if let Err(error) = self.settings.save(&self.paths.config_file) {
                self.show_message("Einstellungen konnten nicht gespeichert werden", error);
            }
        }
    }

    /// Verarbeitet Analysewarteschlange und startet höchstens zwei Proben gleichzeitig.
    fn process_probe_queue(&mut self) {
        let Some(installation) = self.ffmpeg.environment.active.clone() else {
            return;
        };
        while self.probes_in_flight < 2 {
            let Some(file_id) = self.pending_probes.pop_front() else {
                break;
            };
            let Some(index) = self.files.iter().position(|file| file.id == file_id) else {
                continue;
            };
            if self.files[index].status != FileStatus::Queued {
                continue;
            }
            self.files[index].status = FileStatus::Probing;
            let path = self.files[index].path.clone();
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            let installation = installation.clone();
            self.probes_in_flight += 1;
            thread::spawn(move || {
                let result = probe::analyze_file(&installation, &path);
                let _ = tx.send(AppEvent::ProbeDone { file_id, result });
                ctx.request_repaint();
            });
        }
    }

    fn handle_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            self.handle_event(event);
        }
    }

    fn handle_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::ProbeDone { file_id, result } => {
                self.probes_in_flight = self.probes_in_flight.saturating_sub(1);
                if let Some(file) = self.files.iter_mut().find(|file| file.id == file_id)
                    && file.status == FileStatus::Probing
                {
                    match result {
                        Ok(media) => {
                            file.media = Some(media);
                            file.status = FileStatus::Ready;
                            file.error = None;
                            if let Some(selected) = file.pending_selection.take() {
                                for track in file.tracks_mut() {
                                    track.selected = selected.contains(&track.index);
                                }
                            }
                        }
                        Err(message) => {
                            file.status = FileStatus::Failed;
                            file.error = Some(message);
                            file.pending_selection = None;
                        }
                    }
                    self.mark_session_dirty();
                }
            }
            AppEvent::Job(event) => self.handle_worker_event(event),
            AppEvent::CheckDone { purpose, result } => match purpose {
                CheckPurpose::Exit => {
                    if matches!(self.exit_flow, ExitFlow::Checking) {
                        self.exit_flow = ExitFlow::CheckResult(result);
                    }
                }
                CheckPurpose::Settings => {
                    self.ffmpeg.checking = false;
                    self.ffmpeg.check_result = Some(result);
                }
            },
            AppEvent::InstallProgress { purpose, progress } => match purpose {
                InstallPurpose::Exit => {
                    if matches!(self.exit_flow, ExitFlow::Installing(_)) {
                        self.exit_flow = ExitFlow::Installing(Some(progress));
                    }
                }
                InstallPurpose::Settings => {
                    if self.ffmpeg.installing {
                        self.ffmpeg.install_progress = Some(progress);
                    }
                }
            },
            AppEvent::InstallDone { purpose, result } => {
                self.refresh_ffmpeg_environment();
                match purpose {
                    InstallPurpose::Exit => {
                        if matches!(self.exit_flow, ExitFlow::Installing(_)) {
                            if result.is_ok() {
                                self.status_message =
                                    Some("FFmpeg wurde erfolgreich installiert.".to_owned());
                            }
                            self.exit_flow = ExitFlow::InstallResult(result);
                        }
                    }
                    InstallPurpose::Settings => {
                        self.ffmpeg.installing = false;
                        self.ffmpeg.install_progress = None;
                        if let Ok(record) = &result {
                            self.status_message = Some(format!(
                                "FFmpeg {} wurde installiert.",
                                record.version_label
                            ));
                        }
                        self.ffmpeg.install_result = Some(result);
                    }
                }
            }
        }
    }

    fn handle_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Started { job_id } => {
                if let Some(entry) = self.jobs.iter_mut().find(|entry| entry.job.id == job_id)
                    && entry.status == JobStatus::Waiting
                {
                    entry.status = JobStatus::Running;
                }
            }
            WorkerEvent::Progress { job_id, progress } => {
                if let Some(entry) = self.jobs.iter_mut().find(|entry| entry.job.id == job_id)
                    && entry.status == JobStatus::Running
                {
                    entry.progress = progress;
                }
            }
            WorkerEvent::Finished { job_id, output } => {
                if let Some(entry) = self.jobs.iter_mut().find(|entry| entry.job.id == job_id) {
                    self.completed_streams
                        .entry(entry.job.file_id)
                        .or_default()
                        .insert(entry.job.stream_index);
                    entry.status = JobStatus::Done;
                    entry.progress.percent = Some(100.0);
                    entry.progress.out_time_seconds = entry.progress.total_seconds;
                    entry.message = Some(format!("Gespeichert: {}", output.display()));
                    self.mark_session_dirty();
                }
            }
            WorkerEvent::Failed { job_id, message } => {
                if let Some(entry) = self.jobs.iter_mut().find(|entry| entry.job.id == job_id) {
                    entry.status = JobStatus::Failed;
                    entry.message = Some(message);
                }
            }
            WorkerEvent::Cancelled { job_id } => {
                if let Some(entry) = self.jobs.iter_mut().find(|entry| entry.job.id == job_id)
                    && matches!(entry.status, JobStatus::Waiting | JobStatus::Running)
                {
                    entry.status = JobStatus::Cancelled;
                    entry.message = Some("Vom Benutzer abgebrochen.".to_owned());
                }
            }
            WorkerEvent::RunFinished { summary } => {
                self.run_active = false;
                self.run_control = None;
                self.last_run_summary = Some(summary);
                self.status_message = Some(format!(
                    "Verarbeitung beendet: {} erfolgreich, {} fehlgeschlagen, {} abgebrochen.",
                    summary.succeeded, summary.failed, summary.cancelled
                ));
                if matches!(self.exit_flow, ExitFlow::WaitingCancel) {
                    self.exit_flow = ExitFlow::ExitNow;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Dateien
    // ------------------------------------------------------------------

    pub fn add_files_dialog(&mut self) {
        if let Some(paths) = rust_core_gui::file_select::pick_files_filtered(
            "Videodateien hinzufügen",
            "Video- und Audiodateien",
            probe::SUPPORTED_VIDEO_EXTENSIONS,
        ) {
            self.add_paths(paths);
        }
    }

    pub fn add_folder_dialog(&mut self) {
        let Some(folder) =
            rust_core_gui::file_select::pick_folder_with_title("Ordner mit Videodateien hinzufügen")
        else {
            return;
        };
        let (files, truncated) = collect_supported_files(&folder, 1000);
        if files.is_empty() {
            self.show_message(
                "Ordner hinzufügen",
                format!(
                    "Im Ordner '{}' wurden keine unterstützten Videodateien gefunden.",
                    folder.display()
                ),
            );
            return;
        }
        self.add_paths(files);
        if truncated {
            self.status_message = Some(format!(
                "{} (nur die ersten 1000 Videodateien übernommen)",
                self.status_message.clone().unwrap_or_default()
            ));
        }
    }

    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut errors = Vec::new();
        let mut added = 0usize;
        let mut last_source: Option<String> = None;
        for path in paths {
            match self.add_single_file(&path) {
                Ok(()) => {
                    added += 1;
                    if let Some(parent) = path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        last_source = Some(parent.to_string_lossy().into_owned());
                    }
                }
                Err(error) => errors.push(error),
            }
        }
        if added > 0 {
            if let Some(parent) = last_source
                && self.settings.last_source_dir != parent
            {
                self.settings.last_source_dir = parent;
                self.mark_settings_dirty();
            }
            self.active_view = NavView::Files;
            self.status_message = Some(format!("{added} Datei(en) hinzugefügt."));
        }
        if !errors.is_empty() {
            self.show_message("Dateien nicht hinzugefügt", errors.join("\n"));
        }
    }

    fn add_single_file(&mut self, path: &Path) -> Result<(), String> {
        if !path.is_file() {
            return Err(format!("'{}' wurde nicht gefunden.", path.display()));
        }
        if !probe::is_supported_extension(path) {
            return Err(format!(
                "'{}' hat kein unterstütztes Video- oder Audioformat.",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            ));
        }
        let key = path_key(path);
        if self.files.iter().any(|file| path_key(&file.path) == key) {
            return Err(format!(
                "'{}' ist bereits in der Liste enthalten.",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            ));
        }
        let id = self.next_file_id;
        self.next_file_id += 1;
        self.files.push(FileEntry {
            id,
            path: path.to_path_buf(),
            status: FileStatus::Queued,
            media: None,
            error: None,
            pending_selection: None,
        });
        self.pending_probes.push_back(id);
        if self.selected_file_id.is_none() {
            self.selected_file_id = Some(id);
        }
        self.mark_session_dirty();
        Ok(())
    }

    pub fn remove_file(&mut self, id: u64) {
        self.files.retain(|file| file.id != id);
        self.completed_streams.remove(&id);
        self.pending_probes.retain(|pending| *pending != id);
        if self.selected_file_id == Some(id) {
            self.selected_file_id = self.files.first().map(|file| file.id);
            self.language_filter.clear();
        }
        if self.pending_remove == Some(id) {
            self.pending_remove = None;
        }
        self.mark_session_dirty();
    }

    pub fn request_remove_file(&mut self, id: u64) {
        if self.settings.confirm_remove {
            self.pending_remove = Some(id);
        } else {
            self.remove_file(id);
        }
    }

    /// Startet die Analyse einer Datei erneut (z. B. nach „Erneut prüfen“).
    pub fn retry_file(&mut self, id: u64) {
        let Some(file) = self.files.iter_mut().find(|file| file.id == id) else {
            return;
        };
        if matches!(file.status, FileStatus::Probing | FileStatus::Ready) {
            return;
        }
        if !file.path.is_file() {
            file.status = FileStatus::Missing;
            file.error = Some("Die Datei wurde weiterhin nicht gefunden.".to_owned());
            return;
        }
        file.status = FileStatus::Queued;
        file.error = None;
        file.media = None;
        file.pending_selection = None;
        self.pending_probes.push_back(id);
        if self.ffmpeg.environment.active.is_none() {
            self.show_message(
                "FFmpeg nicht verfügbar",
                "Die Datei kann erst analysiert werden, wenn FFmpeg verfügbar ist. Bitte in der FFmpeg-Verwaltung installieren.".to_owned(),
            );
        }
        self.mark_session_dirty();
    }

    pub fn selected_file(&self) -> Option<&FileEntry> {
        let id = self.selected_file_id?;
        self.files.iter().find(|file| file.id == id)
    }

    pub fn selected_file_index(&self) -> Option<usize> {
        let id = self.selected_file_id?;
        self.files.iter().position(|file| file.id == id)
    }

    pub fn open_directory(&mut self, directory: &Path) {
        if let Err(error) =
            rust_core_platform::os_functions::open_directory(&directory.to_string_lossy())
        {
            self.show_message(
                "Ordner konnte nicht geöffnet werden",
                format!("'{}' konnte nicht geöffnet werden: {error}", directory.display()),
            );
        }
    }

    pub fn open_file_with_default_app(&mut self, path: &Path) {
        if let Err(error) = rust_core_platform::os_functions::open_file(&path.to_string_lossy()) {
            self.show_message(
                "Datei konnte nicht geöffnet werden",
                format!("'{}' konnte nicht geöffnet werden: {error}", path.display()),
            );
        }
    }

    // ------------------------------------------------------------------
    // Spurauswahl
    // ------------------------------------------------------------------

    pub fn can_toggle_selection(&self) -> bool {
        match self.selected_file_id {
            Some(id) => self
                .files
                .iter()
                .find(|file| file.id == id)
                .is_some_and(|file| file.status == FileStatus::Ready && !file.tracks().is_empty()),
            None => self
                .files
                .iter()
                .any(|file| file.status == FileStatus::Ready && !file.tracks().is_empty()),
        }
    }

    pub fn set_all_tracks_selected(&mut self, select: bool) {
        if !self.can_toggle_selection() {
            return;
        }
        match self.selected_file_id {
            Some(id) => {
                if let Some(file) = self.files.iter_mut().find(|file| file.id == id) {
                    for track in file.tracks_mut() {
                        track.selected = select;
                    }
                }
            }
            None => {
                for file in self
                    .files
                    .iter_mut()
                    .filter(|file| file.status == FileStatus::Ready)
                {
                    for track in file.tracks_mut() {
                        track.selected = select;
                    }
                }
            }
        }
        self.mark_session_dirty();
        self.status_message = Some(if select {
            "Alle Audiospuren ausgewählt.".to_owned()
        } else {
            "Auswahl aufgehoben.".to_owned()
        });
    }

    /// Wählt ausschließlich die eindeutig erkannte deutsche Spur der
    /// ausgewählten Datei aus (ausdrückliche Benutzeraktion).
    pub fn select_recommended_only(&mut self) {
        let Some(id) = self.selected_file_id else {
            return;
        };
        let Some(file) = self.files.iter_mut().find(|file| file.id == id) else {
            return;
        };
        let Some(recommended) = crate::media::streams::recommended_track_index(file.tracks())
        else {
            return;
        };
        for track in file.tracks_mut() {
            track.selected = track.index == recommended;
        }
        self.mark_session_dirty();
        self.status_message = Some("Nur die empfohlene deutsche Spur ausgewählt.".to_owned());
    }

    pub fn can_transfer_selection(&self) -> bool {
        let Some(id) = self.selected_file_id else {
            return false;
        };
        let Some(source) = self.files.iter().find(|file| file.id == id) else {
            return false;
        };
        if source.status != FileStatus::Ready || source.tracks().is_empty() {
            return false;
        }
        self.files.iter().any(|file| {
            file.id != id && file.status == FileStatus::Ready && !file.tracks().is_empty()
        })
    }

    pub fn transfer_selection_to_others(&mut self) {
        if !self.can_transfer_selection() {
            return;
        }
        let Some(id) = self.selected_file_id else {
            return;
        };
        let Some(pattern) = self
            .files
            .iter()
            .find(|file| file.id == id)
            .map(|file| file.tracks().to_vec())
        else {
            return;
        };
        let mut files_changed = 0usize;
        let mut tracks_selected = 0usize;
        for file in self.files.iter_mut() {
            if file.id == id || file.status != FileStatus::Ready || file.tracks().is_empty() {
                continue;
            }
            tracks_selected += apply_selection_pattern(&pattern, file.tracks_mut());
            files_changed += 1;
        }
        if files_changed == 0 {
            return;
        }
        self.mark_session_dirty();
        self.status_message = Some(format!(
            "Auswahl auf {files_changed} Datei(en) übertragen ({tracks_selected} Spuren ausgewählt)."
        ));
    }

    // ------------------------------------------------------------------
    // Sitzung
    // ------------------------------------------------------------------

    pub fn session_snapshot(&self) -> SessionData {
        let files = self
            .files
            .iter()
            .filter(|file| {
                matches!(
                    file.status,
                    FileStatus::Ready | FileStatus::Failed | FileStatus::Missing
                )
            })
            .map(|file| SessionFile {
                path: file.path.to_string_lossy().into_owned(),
                completed_streams: {
                    let mut streams: Vec<_> = self.completed_streams.get(&file.id)
                        .into_iter().flatten().copied().collect();
                    streams.sort_unstable();
                    streams
                },
                selected_streams: if file.status == FileStatus::Ready {
                    file.selected_streams()
                } else {
                    Vec::new()
                },
            })
            .collect();
        let selected_file = self
            .selected_file()
            .map(|file| file.path.to_string_lossy().into_owned());
        SessionData {
            files,
            selected_file,
        }
    }

    pub fn save_session_now(&self) -> Result<(), String> {
        self.session_snapshot().save(&self.paths.session_file)
    }

    pub fn restore_session(&mut self, session: SessionData) {
        self.files.clear();
        self.pending_probes.clear();
        self.selected_file_id = None;
        self.language_filter.clear();
        self.jobs.clear();
        self.completed_streams.clear();
        self.last_run_summary = None;
        self.next_job_id = 1;
        let mut missing = 0usize;
        let mut selected_id: Option<u64> = None;
        let mut first_id: Option<u64> = None;
        for saved in session.files {
            let path = PathBuf::from(&saved.path);
            let id = self.next_file_id;
            self.next_file_id += 1;
            self.completed_streams.insert(id, saved.completed_streams.into_iter().collect());
            if first_id.is_none() {
                first_id = Some(id);
            }
            if path.is_file() {
                self.files.push(FileEntry {
                    id,
                    path,
                    status: FileStatus::Queued,
                    media: None,
                    error: None,
                    pending_selection: Some(saved.selected_streams),
                });
                self.pending_probes.push_back(id);
            } else {
                missing += 1;
                self.files.push(FileEntry {
                    id,
                    path,
                    status: FileStatus::Missing,
                    media: None,
                    error: Some(
                        "Die Datei wurde beim Laden der Sitzung nicht gefunden.".to_owned(),
                    ),
                    pending_selection: None,
                });
            }
            if session.selected_file.as_deref() == Some(saved.path.as_str()) {
                selected_id = Some(id);
            }
        }
        self.selected_file_id = selected_id.or(first_id);
        if missing > 0 {
            self.status_message = Some(format!(
                "Sitzung geladen: {missing} Datei(en) fehlen und wurden als fehlend markiert."
            ));
        }
        self.session_dirty = false;
        self.session_dirty_since = None;
    }

    pub fn load_session_dialog(&mut self) {
        if self.run_active {
            return;
        }
        let Some(path) = rust_core_gui::file_select::pick_file_filtered(
            "Sitzung laden",
            "Sitzung (*.json)",
            &["json"],
        ) else {
            return;
        };
        let (session, error) = SessionData::load(&path);
        if let Some(error) = error {
            self.show_message(
                "Sitzung konnte nicht geladen werden",
                format!("Die Sitzung '{}' konnte nicht geladen werden: {error}", path.display()),
            );
            return;
        }
        let count = session.files.len();
        self.restore_session(session);
        self.active_view = NavView::Files;
        self.status_message = Some(format!("Sitzung mit {count} Datei(en) geladen."));
    }

    pub fn save_session_dialog(&mut self) {
        let Some(path) =
            rust_core_gui::file_select::save_file("audioextractor_session.json")
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension("json")
        } else {
            path
        };
        match self.session_snapshot().save(&path) {
            Ok(()) => {
                self.status_message = Some(format!("Sitzung gespeichert: {}", path.display()));
            }
            Err(error) => self.show_message("Sitzung konnte nicht gespeichert werden", error),
        }
    }

    // ------------------------------------------------------------------
    // Verarbeitung
    // ------------------------------------------------------------------

    pub fn has_selected_tracks(&self) -> bool {
        self.files.iter().any(|file| {
            file.status == FileStatus::Ready
                && file.tracks().iter().any(|track| {
                    track.selected && !self.is_stream_completed(file.id, track.index)
                })
        })
    }

    pub fn is_stream_completed(&self, file_id: u64, stream_index: usize) -> bool {
        self.completed_streams
            .get(&file_id)
            .is_some_and(|streams| streams.contains(&stream_index))
    }

    pub fn can_start_processing(&self) -> bool {
        !self.run_active
            && self.ffmpeg.environment.active.is_some()
            && self.has_selected_tracks()
    }

    pub fn start_disabled_reason(&self) -> String {
        if self.run_active {
            "Es läuft bereits eine Verarbeitung.".to_owned()
        } else if self.ffmpeg.environment.active.is_none() {
            "FFmpeg ist nicht verfügbar. Bitte zuerst in der FFmpeg-Verwaltung installieren."
                .to_owned()
        } else if !self.has_selected_tracks() {
            "Keine ausgewählten, noch unverarbeiteten Audiospuren vorhanden."
                .to_owned()
        } else {
            String::new()
        }
    }

    pub fn can_install_ffmpeg(&self) -> bool {
        !self.run_active && !self.ffmpeg.installing && self.probes_in_flight == 0 && self.pending_probes.is_empty()
    }

    pub fn install_disabled_reason(&self) -> String {
        if self.run_active {
            "Während einer laufenden Verarbeitung kann FFmpeg nicht aktualisiert werden."
                .to_owned()
        } else if self.ffmpeg.installing {
            "Eine FFmpeg-Installation läuft bereits.".to_owned()
        } else if self.probes_in_flight > 0 || !self.pending_probes.is_empty() {
            "Bitte warten, bis alle Dateien analysiert sind.".to_owned()
        } else {
            String::new()
        }
    }

    pub fn start_processing(&mut self) {
        if self.run_active {
            return;
        }
        let Some(installation) = self.ffmpeg.environment.active.clone() else {
            self.show_message(
                "FFmpeg nicht verfügbar",
                "FFmpeg wurde nicht gefunden. Bitte in der FFmpeg-Verwaltung installieren oder eine vorhandene Installation bereitstellen.".to_owned(),
            );
            return;
        };
        let sources_data: Vec<(u64, PathBuf, Option<f64>, Vec<crate::media::streams::AudioTrack>)> =
            self.files
                .iter()
                .filter(|file| file.status == FileStatus::Ready && file.selected_count() > 0)
                .filter_map(|file| {
                    let mut tracks = file.tracks().to_vec();
                    for track in &mut tracks {
                        if self.is_stream_completed(file.id, track.index) {
                            track.selected = false;
                        }
                    }
                    if !tracks.iter().any(|track| track.selected) {
                        return None;
                    }
                    Some((
                        file.id,
                        file.path.clone(),
                        file.total_duration(),
                        tracks,
                    ))
                })
                .collect();
        if sources_data.is_empty() {
            self.show_message(
                "Keine Spuren ausgewählt",
                "Es sind keine Audiospuren zur Verarbeitung ausgewählt. Bitte zuerst Dateien analysieren und in der Ansicht „Audiospuren“ Spuren auswählen.".to_owned(),
            );
            return;
        }
        if !self.settings.use_source_dir {
            let target = self.settings.target_dir.trim();
            if target.is_empty() {
                self.show_message(
                    "Zielordner fehlt",
                    "Bitte in der Ansicht „Ausgabe“ einen Zielordner festlegen oder „Im Quellordner ablegen“ aktivieren.".to_owned(),
                );
                return;
            }
            if !Path::new(target).is_dir() {
                self.show_message(
                    "Zielordner nicht gefunden",
                    format!("Der gewählte Zielordner '{}' existiert nicht. Bitte in der Ansicht „Ausgabe“ prüfen.", target),
                );
                return;
            }
        }
        let jobs = {
            let sources: Vec<JobSource<'_>> = sources_data
                .iter()
                .map(|(id, path, duration, tracks)| JobSource {
                    file_id: *id,
                    input: path,
                    duration: *duration,
                    tracks,
                })
                .collect();
            queue::plan_jobs(&sources, &self.settings, self.next_job_id)
        };
        if jobs.is_empty() {
            self.show_message(
                "Keine Aufträge",
                "Aus der aktuellen Auswahl konnten keine Aufträge geplant werden.".to_owned(),
            );
            return;
        }
        let count = jobs.len();
        self.next_job_id += count as u64;
        self.jobs = jobs
            .iter()
            .cloned()
            .map(|job| JobEntry {
                job,
                status: JobStatus::Waiting,
                progress: JobProgress::default(),
                message: None,
            })
            .collect();

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let callback: Arc<dyn Fn(WorkerEvent) + Send + Sync> = Arc::new(move |event| {
            let _ = tx.send(AppEvent::Job(event));
            ctx.request_repaint();
        });
        let (control, _handle) = worker::spawn_run(
            installation.ffmpeg.clone(),
            installation.capabilities,
            jobs,
            self.settings.max_parallel,
            callback,
        );
        self.run_control = Some(control);
        self.run_active = true;
        self.last_run_summary = None;
        self.active_view = NavView::Processing;
        self.status_message = Some(format!("Verarbeitung mit {count} Auftrag/Aufträgen gestartet."));
    }

    pub fn toggle_pause(&mut self) {
        if let Some(control) = &self.run_control {
            let paused = control.toggle_pause();
            self.status_message = Some(if paused {
                "Verarbeitung pausiert: Es werden keine neuen Aufträge gestartet; laufende Aufträge werden zu Ende geführt.".to_owned()
            } else {
                "Verarbeitung fortgesetzt.".to_owned()
            });
        }
    }

    /// Bricht die Verarbeitung ab und blendet das Fenster bis zum Ende der
    /// Aufräumarbeiten aus. Der Ereignisloop bleibt für Worker-Ereignisse aktiv.
    pub fn cancel_processing_and_exit(&mut self) {
        if self.run_active {
            self.save_window_geometry();
            self.cancel_all_jobs();
            self.exit_flow = ExitFlow::WaitingCancel;
            self.window_hidden_for_exit = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        } else {
            self.exit_flow = ExitFlow::ExitNow;
        }
        self.ctx.request_repaint();
    }

    pub fn cancel_all_jobs(&mut self) {
        if let Some(control) = &self.run_control {
            control.cancel_all();
            self.status_message = Some("Verarbeitung wird abgebrochen …".to_owned());
        }
    }

    pub fn cancel_job(&mut self, job_id: u64) {
        let Some(control) = &self.run_control else {
            return;
        };
        control.cancel_job(job_id);
        if let Some(entry) = self.jobs.iter_mut().find(|entry| entry.job.id == job_id)
            && entry.status == JobStatus::Waiting
        {
            entry.status = JobStatus::Cancelled;
            entry.message = Some("Vom Benutzer abgebrochen.".to_owned());
        }
    }

    // ------------------------------------------------------------------
    // FFmpeg-Verwaltung und Updates
    // ------------------------------------------------------------------

    pub fn refresh_ffmpeg_environment(&mut self) {
        self.ffmpeg.environment = FfmpegEnvironment::refresh(&self.paths);
    }

    pub fn start_update_check(&mut self, purpose: CheckPurpose) {
        match purpose {
            CheckPurpose::Exit => {
                if matches!(self.exit_flow, ExitFlow::Checking) {
                    return;
                }
                self.exit_flow = ExitFlow::Checking;
            }
            CheckPurpose::Settings => {
                if self.ffmpeg.checking {
                    return;
                }
                self.ffmpeg.checking = true;
                self.ffmpeg.check_result = None;
            }
        }
        let environment = self.ffmpeg.environment.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let result = manager::check_for_update(&environment);
            let _ = tx.send(AppEvent::CheckDone { purpose, result });
            ctx.request_repaint();
        });
    }

    pub fn start_install(&mut self, purpose: InstallPurpose) {
        if self.run_active {
            self.show_message(
                "Verarbeitung läuft",
                "FFmpeg kann nicht aktualisiert werden, solange eine Verarbeitung läuft. Bitte die Verarbeitung zuerst abschließen oder abbrechen.".to_owned(),
            );
            return;
        }
        if self.ffmpeg.installing {
            return;
        }
        match purpose {
            InstallPurpose::Exit => {
                self.exit_flow = ExitFlow::Installing(None);
            }
            InstallPurpose::Settings => {
                self.ffmpeg.installing = true;
                self.ffmpeg.install_progress = None;
                self.ffmpeg.install_result = None;
            }
        }
        let paths = self.paths.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let result = {
                let mut progress = |update: FfmpegProgress| {
                    let _ = tx.send(AppEvent::InstallProgress {
                        purpose,
                        progress: update,
                    });
                    ctx.request_repaint();
                };
                manager::download_and_install_latest(&paths, &mut progress)
            };
            let _ = tx.send(AppEvent::InstallDone { purpose, result });
            ctx.request_repaint();
        });
    }

    // ------------------------------------------------------------------
    // Beenden und Meldungen
    // ------------------------------------------------------------------

    pub fn show_message(&mut self, title: impl Into<String>, text: impl Into<String>) {
        self.message = Some(MessageDialog {
            title: title.into(),
            text: text.into(),
        });
    }

    /// Startet den Beenden-Ablauf (Menü „Beenden“ oder Fensterschaltfläche).
    pub fn request_exit(&mut self) {
        if !matches!(self.exit_flow, ExitFlow::None) {
            return;
        }
        if self.run_active {
            self.exit_flow = ExitFlow::ConfirmRunning;
            return;
        }
        match self.settings.update_mode {
            UpdateMode::NeverCheck => self.exit_flow = ExitFlow::ExitNow,
            UpdateMode::AlwaysCheck => self.start_update_check(CheckPurpose::Exit),
            UpdateMode::Ask => self.exit_flow = ExitFlow::AskUpdate,
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && !self.allow_close {
            if matches!(self.exit_flow, ExitFlow::None) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.request_exit();
            } else if !matches!(self.exit_flow, ExitFlow::ExitNow) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
    }

    fn save_window_geometry(&mut self) {
        if let Some(rect) = self.ctx.input(|input| input.viewport().inner_rect) {
            if rect.width() >= 600.0 && rect.width().is_finite() {
                self.settings.window.width = rect.width();
            }
            if rect.height() >= 400.0 && rect.height().is_finite() {
                self.settings.window.height = rect.height();
            }
            if rect.min.x.is_finite() && rect.min.y.is_finite() {
                self.settings.window.x = Some(rect.min.x);
                self.settings.window.y = Some(rect.min.y);
            }
        }
    }

    fn prepare_exit(&mut self) {
        if !self.window_hidden_for_exit {
            self.save_window_geometry();
        }
        let _ = self.settings.save(&self.paths.config_file);
        let _ = self.save_session_now();
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        let mut expanded = Vec::new();
        let mut notices = Vec::new();
        for path in dropped {
            if path.is_dir() {
                let (files, truncated) = collect_supported_files(&path, 1000);
                if files.is_empty() {
                    notices.push(format!(
                        "Im Ordner '{}' wurden keine unterstützten Videodateien gefunden.",
                        path.display()
                    ));
                }
                if truncated {
                    notices.push(format!(
                        "Im Ordner '{}' wurden nur die ersten 1000 Videodateien übernommen.",
                        path.display()
                    ));
                }
                expanded.extend(files);
            } else {
                expanded.push(path);
            }
        }
        if !expanded.is_empty() {
            self.add_paths(expanded);
        }
        if !notices.is_empty() {
            self.show_message("Ordner hinzugefügt", notices.join("\n"));
        }
    }
}

impl App for AudioExtractorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_events();
        self.apply_theme();
        self.process_probe_queue();
        self.handle_close_request(&ctx);

        if matches!(self.exit_flow, ExitFlow::ExitNow) {
            self.prepare_exit();
            self.allow_close = true;
            self.exit_flow = ExitFlow::None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        ui::main_window::show(self, ui);
        self.handle_dropped_files(&ctx);
        self.autosave_tick();
        // Ausstehende automatische Speicherungen benötigen einen weiteren
        // Durchlauf, auch wenn keine Benutzereingabe erfolgt.
        if self.session_dirty || self.settings_dirty {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

/// Eindeutiger Vergleichsschlüssel für Dateipfade.
fn path_key(path: &Path) -> String {
    let normalized = rust_core_filesystem::path_handling::normalize_path(&path.to_string_lossy());
    if cfg!(any(windows, target_os = "macos")) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

/// Sammelt unterstützte Videodateien in einem Ordner (rekursiv, sortiert).
/// Liefert zusätzlich, ob das Limit erreicht wurde.
pub fn collect_supported_files(root: &Path, limit: usize) -> (Vec<PathBuf>, bool) {
    let mut found = Vec::new();
    let mut truncated = false;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    let mut visited: HashSet<String> = HashSet::new();
    while let Some(directory) = stack.pop() {
        if !visited.insert(path_key(&directory)) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        children.sort();
        for child in children.into_iter().rev() {
            let Ok(metadata) = std::fs::symlink_metadata(&child) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                stack.push(child);
            } else if metadata.is_file() && probe::is_supported_extension(&child) {
                if found.len() >= limit {
                    truncated = true;
                    break;
                }
                found.push(child);
            }
        }
        if truncated {
            break;
        }
    }
    found.sort();
    (found, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_supported_files_recursively_and_sorted() {
        let directory = std::env::temp_dir().join(format!(
            "audioextractor-collect-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(directory.join("unter")).unwrap();
        std::fs::write(directory.join("b.mkv"), b"x").unwrap();
        std::fs::write(directory.join("a.mp4"), b"x").unwrap();
        std::fs::write(directory.join("notiz.txt"), b"x").unwrap();
        std::fs::write(directory.join("unter").join("c.avi"), b"x").unwrap();
        let (files, truncated) = collect_supported_files(&directory, 10);
        assert!(!truncated);
        let names: Vec<String> = files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.mp4", "b.mkv", "c.avi"]);
        let (files, truncated) = collect_supported_files(&directory, 2);
        assert!(truncated);
        assert_eq!(files.len(), 2);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn session_restore_marks_missing_and_restores_selection_after_probe() {
        use std::collections::BTreeMap;

        use crate::app::events::AppEvent;
        use crate::media::streams::{AudioTrack, MediaInfo};

        let directory = std::env::temp_dir().join(format!(
            "audioextractor-session-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let existing = directory.join("Film.mkv");
        std::fs::write(&existing, b"x").unwrap();
        let missing = directory.join("Fehlt.mp4");
        let paths = AppPaths {
            config_file: directory.join("config.toml"),
            session_file: directory.join("session.json"),
            data_dir: directory.join("data"),
            ffmpeg_dir: directory.join("data").join("ffmpeg"),
            log_file: directory.join("data").join("log.txt"),
        };
        let mut app =
            AudioExtractorApp::new(egui::Context::default(), paths.clone(), AppSettings::default());
        app.files.clear();
        app.pending_probes.clear();
        app.selected_file_id = None;

        let session = SessionData {
            files: vec![
                SessionFile {
                    path: existing.to_string_lossy().into_owned(),
                    selected_streams: vec![2],
                    completed_streams: vec![2],
                },
                SessionFile {
                    path: missing.to_string_lossy().into_owned(),
                    selected_streams: vec![1],
                    completed_streams: vec![],
                },
            ],
            selected_file: Some(missing.to_string_lossy().into_owned()),
        };
        session.save(&paths.session_file).unwrap();
        let (loaded, error) = SessionData::load(&paths.session_file);
        assert!(error.is_none(), "Sitzung konnte nicht geladen werden: {error:?}");
        app.restore_session(loaded);

        assert_eq!(app.files.len(), 2);
        assert_eq!(app.files[0].status, FileStatus::Queued);
        assert_eq!(app.files[0].pending_selection, Some(vec![2]));
        assert_eq!(app.files[1].status, FileStatus::Missing);
        assert!(
            app.files[1]
                .error
                .as_deref()
                .is_some_and(|message| message.contains("nicht gefunden"))
        );
        let existing_id = app.files[0].id;
        assert_eq!(app.selected_file_id, Some(app.files[1].id));
        assert_eq!(app.pending_probes.len(), 1);
        assert!(app.status_message.as_deref().is_some_and(|message| message.contains("fehlen")));

        // Die Datei wurde inzwischen analysiert: gespeicherte Auswahl wird angewandt.
        app.files[0].status = FileStatus::Probing;
        let make_track = |index: usize, ordinal: usize| AudioTrack {
            index,
            ordinal,
            codec: "aac".to_owned(),
            codec_long: "AAC".to_owned(),
            profile: None,
            channels: 2,
            channel_layout: Some("stereo".to_owned()),
            sample_rate: Some(48_000),
            bit_rate: Some(192_000),
            duration: Some(60.0),
            language: Some("ger".to_owned()),
            title: None,
            tags: BTreeMap::new(),
            selected: true,
        };
        let media = MediaInfo {
            format_name: "matroska,webm".to_owned(),
            format_long_name: None,
            duration: Some(60.0),
            bit_rate: None,
            size: None,
            tags: BTreeMap::new(),
            tracks: vec![make_track(1, 0), make_track(2, 1)],
        };
        app.handle_event(AppEvent::ProbeDone {
            file_id: existing_id,
            result: Ok(media),
        });
        assert_eq!(app.files[0].status, FileStatus::Ready);
        let tracks = app.files[0].tracks();
        assert_eq!(tracks.len(), 2);
        assert!(!tracks[0].selected);
        assert!(tracks[1].selected);

        let snapshot = app.session_snapshot();
        assert_eq!(snapshot.files.len(), 2);
        assert_eq!(snapshot.files[0].selected_streams, vec![2]);
        assert!(snapshot.files[1].selected_streams.is_empty());

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn status_and_install_availability_reflect_state() {
        let settings = AppSettings::default();
        let paths = AppPaths {
            config_file: std::env::temp_dir().join("ae-test-config.toml"),
            session_file: std::env::temp_dir().join("ae-test-session.json"),
            data_dir: std::env::temp_dir().join("ae-test-data"),
            ffmpeg_dir: std::env::temp_dir().join("ae-test-ffmpeg"),
            log_file: std::env::temp_dir().join("ae-test-log.log"),
        };
        let app = AudioExtractorApp::new(egui::Context::default(), paths, settings);
        assert!(!app.run_active);
        assert!(app.start_disabled_reason().contains("FFmpeg") || app.ffmpeg.environment.active.is_some());
    }

    #[test]
    fn completed_streams_are_excluded_and_survive_session_save() {
        use crate::media::streams::{AudioTrack, MediaInfo};
        use std::collections::BTreeMap;

        let root = std::env::temp_dir().join(format!("ae-completed-test-{}", std::process::id()));
        let paths = AppPaths {
            config_file: root.join("config.toml"),
            session_file: root.join("session.json"),
            data_dir: root.join("data"),
            ffmpeg_dir: root.join("ffmpeg"),
            log_file: root.join("log.txt"),
        };
        let mut app = AudioExtractorApp::new(egui::Context::default(), paths, AppSettings::default());
        app.files.clear();
        let track = AudioTrack {
            index: 1, ordinal: 0, codec: "aac".into(), codec_long: "AAC".into(),
            profile: None, channels: 2, channel_layout: None, sample_rate: None,
            bit_rate: None, duration: None, language: None, title: None,
            tags: BTreeMap::new(), selected: true,
        };
        let media = MediaInfo {
            format_name: "matroska".into(), format_long_name: None, duration: None,
            bit_rate: None, size: None, tags: BTreeMap::new(), tracks: vec![track],
        };
        for id in [1, 2] {
            app.files.push(FileEntry {
                id, path: root.join(format!("{id}.mkv")), status: FileStatus::Ready,
                media: Some(media.clone()), error: None, pending_selection: None,
            });
        }
        app.completed_streams.entry(1).or_default().insert(1);
        assert!(app.has_selected_tracks());
        assert!(app.is_stream_completed(1, 1));
        assert!(!app.is_stream_completed(2, 1));
        let snapshot = app.session_snapshot();
        assert_eq!(snapshot.files[0].completed_streams, vec![1]);
        assert!(snapshot.files[1].completed_streams.is_empty());
        app.completed_streams.entry(2).or_default().insert(1);
        assert!(!app.has_selected_tracks());
        app.restore_session(snapshot);
        assert!(app.is_stream_completed(app.files[0].id, 1));
        assert!(!app.is_stream_completed(app.files[1].id, 1));
    }

    #[test]
    fn confirmed_exit_hides_window_until_workers_finish() {
        let root = std::env::temp_dir().join(format!("ae-exit-test-{}", std::process::id()));
        let paths = AppPaths {
            config_file: root.join("config.toml"),
            session_file: root.join("session.json"),
            data_dir: root.join("data"),
            ffmpeg_dir: root.join("ffmpeg"),
            log_file: root.join("log.txt"),
        };
        let ctx = egui::Context::default();
        let mut app = AudioExtractorApp::new(ctx.clone(), paths, AppSettings::default());
        app.run_active = true;
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {
            app.cancel_processing_and_exit();
        });
        output.textures_delta.clear();
        assert!(matches!(app.exit_flow, ExitFlow::WaitingCancel));
        assert!(output.viewport_output.values().any(|viewport| viewport.commands
            .iter().any(|command| matches!(command, egui::ViewportCommand::Visible(false)))));
        app.handle_worker_event(WorkerEvent::RunFinished {
            summary: queue::RunSummary::default(),
        });
        assert!(!app.run_active);
        assert!(matches!(app.exit_flow, ExitFlow::ExitNow));
    }
}
