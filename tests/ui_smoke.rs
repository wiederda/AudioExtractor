//! Oberflächen-Smoke-Test: zeichnet alle Ansichten, Dialoge und Auftragszustände
//! headless über `egui::Context::run_ui`, um Abstürze und Layout-Fehler zu finden.

use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui;
use egui::{Pos2, RawInput, Rect, vec2};

use audioextractor::app::state::{
    Dialog, ExitFlow, FfmpegState, FileEntry, FileStatus, JobEntry, JobStatus, MessageDialog,
    NavView,
};
use audioextractor::app::AudioExtractorApp;
use audioextractor::config::{
    AppPaths, AppSettings, InstallRecord, OperationMode, OutputFormat,
};
use audioextractor::ffmpeg::download::{
    ArchiveKind, ArtifactPlan, ReleasePlan, Target,
};
use audioextractor::ffmpeg::manager::{FfmpegEnvironment, UpdateCheck};
use audioextractor::media::streams::{AudioTrack, MediaInfo};
use audioextractor::processing::progress::JobProgress;
use audioextractor::processing::queue::{self, JobSource};
use audioextractor::ui;

fn temp_paths(root: &std::path::Path) -> AppPaths {
    let data_dir = root.join("data");
    let _ = std::fs::create_dir_all(&data_dir);
    AppPaths {
        config_file: root.join("config.toml"),
        session_file: root.join("session.json"),
        ffmpeg_dir: data_dir.join("ffmpeg"),
        log_file: data_dir.join("log.txt"),
        data_dir,
    }
}

fn input() -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 820.0))),
        ..Default::default()
    }
}

fn frame(app: &mut AudioExtractorApp) {
    let ctx = app.ctx.clone();
    let mut output = ctx.run_ui(input(), |ui| {
        ui::main_window::show(app, ui);
    });
    // Im headless-Test gibt es keinen Renderer, der die Texturänderungen übernimmt.
    output.textures_delta.clear();
}

#[test]
fn close_button_closes_settings_dialogs() {
    let root = std::env::temp_dir().join(format!(
        "audioextractor-close-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut app = AudioExtractorApp::new(
        egui::Context::default(),
        temp_paths(&root),
        AppSettings::default(),
    );
    for dialog in [
        Dialog::SettingsGeneral,
        Dialog::SettingsFormats,
        Dialog::SettingsUpdate,
        Dialog::ViewOptions,
    ] {
        app.dialog = dialog;
        let ctx = app.ctx.clone();
        let mut button = None;
        for _ in 0..4 {
            let mut output = ctx.run_ui(input(), |ui| {
                ui::main_window::show(&mut app, ui);
            });
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.job.text == "Schließen"
                {
                    button = Some(text.pos + text.galley.size() * 0.5);
                }
            }
            output.textures_delta.clear();
        }
        let pos = button.expect("Schließen button should be visible");
        for pressed in [true, false] {
            let mut raw = input();
            raw.events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            let mut output = ctx.run_ui(raw, |ui| {
                ui::main_window::show(&mut app, ui);
            });
            output.textures_delta.clear();
        }
        assert_eq!(app.dialog, Dialog::None, "{dialog:?}");
    }
    let _ = std::fs::remove_dir_all(root);
}

fn track(index: usize, ordinal: usize, language: &str, codec: &str, selected: bool) -> AudioTrack {
    AudioTrack {
        index,
        ordinal,
        codec: codec.to_owned(),
        codec_long: codec.to_owned(),
        profile: None,
        channels: 2,
        channel_layout: Some("stereo".to_owned()),
        sample_rate: Some(48_000),
        bit_rate: Some(192_000),
        duration: Some(125.0),
        language: Some(language.to_owned()),
        title: Some("Titel".to_owned()),
        tags: BTreeMap::new(),
        selected,
    }
}

fn sample_update_check() -> UpdateCheck {
    let target = Target::detect().unwrap_or(Target::WindowsX64);
    let plan = ReleasePlan {
        target,
        release_tag: "latest".to_owned(),
        release_label: "Latest Auto-Build".to_owned(),
        version_label: "9.1".to_owned(),
        artifact: ArtifactPlan::Archive {
            asset_name: "ffmpeg-n9.1-latest-win64-gpl-9.1.zip".to_owned(),
            url: "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/x.zip"
                .to_owned(),
            sha256: "a".repeat(64),
            size: 123_456_789,
            kind: ArchiveKind::Zip,
        },
        fingerprint: "b".repeat(64),
        total_bytes: 123_456_789,
    };
    UpdateCheck {
        plan,
        installed: None,
        update_available: true,
        auto_installable: true,
        summary: "Es ist keine FFmpeg-Installation vorhanden. Verfügbar ist Version 9.1.".to_owned(),
    }
}

#[test]
fn renders_all_views_dialogs_and_states_without_panicking() {
    let root = std::env::temp_dir().join(format!(
        "audioextractor-ui-smoke-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let paths = temp_paths(&root);

    let mut settings = AppSettings::default();
    settings.max_parallel = 2;
    let mut app = AudioExtractorApp::new(egui::Context::default(), paths, settings);

    // Beispieldateien mit Spuren und unterschiedlichen Zuständen
    let film = root.join("Film1.mkv");
    let tracks = vec![
        track(1, 0, "ger", "aac", true),
        track(2, 1, "eng", "ac3", false),
    ];
    let media = MediaInfo {
        format_name: "matroska,webm".to_owned(),
        format_long_name: Some("Matroska / WebM".to_owned()),
        duration: Some(125.0),
        bit_rate: Some(2_000_000),
        size: Some(123_456_789),
        tags: BTreeMap::new(),
        tracks: tracks.clone(),
    };
    app.files.push(FileEntry {
        id: 100,
        path: film.clone(),
        status: FileStatus::Ready,
        media: Some(media),
        error: None,
        pending_selection: None,
    });
    app.files.push(FileEntry {
        id: 101,
        path: root.join("Fehlt.mp4"),
        status: FileStatus::Missing,
        media: None,
        error: Some("Die Datei wurde beim Laden der Sitzung nicht gefunden.".to_owned()),
        pending_selection: None,
    });
    app.files.push(FileEntry {
        id: 102,
        path: root.join("Kaputt.avi"),
        status: FileStatus::Failed,
        media: None,
        error: Some("Die Datei enthält keine Audiospuren.".to_owned()),
        pending_selection: None,
    });
    app.files.push(FileEntry {
        id: 103,
        path: root.join("Wartet.mov"),
        status: FileStatus::Probing,
        media: None,
        error: None,
        pending_selection: None,
    });
    app.files.push(FileEntry {
        id: 104,
        path: root.join("Offen.mp4"),
        status: FileStatus::Queued,
        media: None,
        error: None,
        pending_selection: None,
    });
    app.next_file_id = 105;
    app.selected_file_id = Some(100);

    // Aufträge in allen Zuständen
    let jobs = {
        let settings = &app.settings;
        let sources = [JobSource {
            file_id: 100,
            input: &film,
            duration: Some(125.0),
            tracks: &tracks,
        }];
        queue::plan_jobs(&sources, settings, 1)
    };
    assert!(!jobs.is_empty());
    app.jobs = vec![
        JobEntry {
            job: jobs[0].clone(),
            status: JobStatus::Done,
            progress: JobProgress {
                percent: Some(100.0),
                out_time_seconds: Some(125.0),
                total_seconds: Some(125.0),
                speed: Some(12.0),
            },
            message: Some("Gespeichert: Film1_DE.mp3".to_owned()),
        },
        JobEntry {
            job: jobs[0].clone(),
            status: JobStatus::Running,
            progress: JobProgress {
                percent: Some(42.5),
                out_time_seconds: Some(53.0),
                total_seconds: Some(125.0),
                speed: Some(4.2),
            },
            message: None,
        },
        JobEntry {
            job: jobs[0].clone(),
            status: JobStatus::Waiting,
            progress: JobProgress::default(),
            message: None,
        },
        JobEntry {
            job: jobs[0].clone(),
            status: JobStatus::Failed,
            progress: JobProgress::default(),
            message: Some("Die Quelldatei wurde nicht gefunden.".to_owned()),
        },
        JobEntry {
            job: jobs[0].clone(),
            status: JobStatus::Cancelled,
            progress: JobProgress::default(),
            message: Some("Vom Benutzer abgebrochen.".to_owned()),
        },
    ];
    app.next_job_id = 50;

    // Alle Ansichten
    for view in NavView::ALL {
        app.active_view = view;
        frame(&mut app);
        frame(&mut app);
    }
    // Ohne rechtes Informationspanel
    app.settings.show_info_panel = false;
    app.active_view = NavView::Tracks;
    frame(&mut app);
    app.settings.show_info_panel = true;

    // Sprachfilter aktiv
    app.language_filter = "ger".to_owned();
    app.active_view = NavView::Tracks;
    frame(&mut app);
    app.language_filter.clear();

    // Alle Dialoge
    for dialog in [
        Dialog::About,
        Dialog::VersionInfo,
        Dialog::License,
        Dialog::ViewOptions,
        Dialog::SettingsGeneral,
        Dialog::SettingsUpdate,
    ] {
        app.dialog = dialog;
        frame(&mut app);
        app.dialog = Dialog::None;
    }
    for format in OutputFormat::ALL {
        app.settings.output_format = format;
        app.settings.operation_mode = OperationMode::Convert;
        app.dialog = Dialog::SettingsFormats;
        frame(&mut app);
        app.dialog = Dialog::None;
    }
    app.settings.operation_mode = OperationMode::Extract;
    app.dialog = Dialog::SettingsFormats;
    frame(&mut app);
    app.dialog = Dialog::None;
    app.settings.operation_mode = OperationMode::Convert;
    app.settings.output_format = OutputFormat::Mp3;
    // Ausgabeansicht mit verschiedenen Formaten
    for format in OutputFormat::ALL {
        app.settings.output_format = format;
        app.active_view = NavView::Output;
        frame(&mut app);
    }
    app.settings.output_format = OutputFormat::Mp3;

    // Meldungs- und Entfernungsdialog
    app.message = Some(MessageDialog {
        title: "Hinweis".to_owned(),
        text: "Mehrzeilige Meldung\nmit Umlauten: äöüß".to_owned(),
    });
    frame(&mut app);
    app.message = None;
    app.pending_remove = Some(100);
    frame(&mut app);
    app.pending_remove = None;

    // FFmpeg-Zustände: Prüfung, Ergebnis, Installation, Fehler
    app.active_view = NavView::Ffmpeg;
    app.ffmpeg.checking = true;
    frame(&mut app);
    app.ffmpeg.checking = false;
    app.ffmpeg.check_result = Some(Ok(sample_update_check()));
    frame(&mut app);
    app.ffmpeg.check_result = Some(Err("Netzwerk nicht erreichbar.".to_owned()));
    frame(&mut app);
    app.ffmpeg.install_result = Some(Ok(InstallRecord {
        source_id: "FFmpeg-Builds/FFmpeg-Builds".to_owned(),
        release_tag: "latest".to_owned(),
        version_label: "9.1".to_owned(),
        fingerprint: "b".repeat(64),
        installed_at: "2026-12-30T00:00:00Z".to_owned(),
        version_output: "ffmpeg version n9.1".to_owned(),
    }));
    frame(&mut app);
    app.ffmpeg.install_result = Some(Err("Prüfsumme stimmt nicht überein.".to_owned()));
    frame(&mut app);
    app.ffmpeg.environment = FfmpegEnvironment::default();
    app.ffmpeg.check_result = None;
    app.ffmpeg.install_result = None;
    frame(&mut app);
    app.ffmpeg = FfmpegState::new(FfmpegEnvironment::refresh(&app.paths));

    // Beenden-Abläufe
    app.exit_flow = ExitFlow::ConfirmRunning;
    frame(&mut app);
    app.exit_flow = ExitFlow::AskUpdate;
    frame(&mut app);
    app.exit_flow = ExitFlow::Checking;
    frame(&mut app);
    app.exit_flow = ExitFlow::CheckResult(Ok(sample_update_check()));
    frame(&mut app);
    app.exit_flow = ExitFlow::CheckResult(Err("Zeitüberschreitung.".to_owned()));
    frame(&mut app);
    app.exit_flow = ExitFlow::Installing(None);
    frame(&mut app);
    app.exit_flow = ExitFlow::Installing(Some(
        audioextractor::ffmpeg::download::FfmpegProgress {
            stage: audioextractor::ffmpeg::download::FfmpegStage::Downloading,
            fraction: 0.42,
            done: 42_000_000,
            total: Some(100_000_000),
            message: "FFmpeg-Archiv wird heruntergeladen …".to_owned(),
        },
    ));
    frame(&mut app);
    app.exit_flow = ExitFlow::InstallResult(Ok(InstallRecord {
        source_id: "FFmpeg-Builds/FFmpeg-Builds".to_owned(),
        release_tag: "latest".to_owned(),
        version_label: "9.1".to_owned(),
        fingerprint: "b".repeat(64),
        installed_at: "2026-12-30T00:00:00Z".to_owned(),
        version_output: "ffmpeg version n9.1".to_owned(),
    }));
    frame(&mut app);
    app.exit_flow = ExitFlow::InstallResult(Err("Download fehlgeschlagen.".to_owned()));
    frame(&mut app);
    app.exit_flow = ExitFlow::WaitingCancel;
    frame(&mut app);
    app.exit_flow = ExitFlow::None;

    // Leere Dateiliste und leere Warteschlange
    app.files.clear();
    app.jobs.clear();
    app.selected_file_id = None;
    for view in NavView::ALL {
        app.active_view = view;
        frame(&mut app);
    }

    let _ = std::fs::remove_dir_all(&root);
    let _ = PathBuf::new();
}
