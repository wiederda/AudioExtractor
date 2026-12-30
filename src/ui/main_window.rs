//! Hauptfenster: Menüleiste, Werkzeugleiste, Navigation, Informationspanel,
//! Statusleiste sowie die übergreifenden Dialoge und Beenden-Abläufe.

use eframe::egui;
use eframe::CreationContext;
use egui::{Align, Layout, RichText};

use crate::app::events::{CheckPurpose, InstallPurpose};
use crate::app::state::{Dialog, ExitFlow, FileStatus, NavView};
use crate::app::AudioExtractorApp;
use crate::config::{UpdateMode};
use crate::processing::worker::format_bytes;
use crate::ui;
use crate::ui::{audio_tracks, file_list, progress, settings};

/// Startet die Anwendung und richtet das Fenster gemäß gespeicherter
/// Einstellungen ein.
pub fn run_native(
    paths: crate::config::AppPaths,
    settings: crate::config::AppSettings,
    startup_message: Option<(String, String)>,
) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("AudioExtractor")
        .with_inner_size([settings.window.width, settings.window.height])
        .with_min_inner_size([920.0, 580.0]);
    let has_position = match (settings.window.x, settings.window.y) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => {
            viewport = viewport.with_position([x, y]);
            true
        }
        _ => false,
    };
    let options = eframe::NativeOptions {
        viewport,
        centered: !has_position,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "AudioExtractor",
        options,
        Box::new(move |cc: &CreationContext<'_>| {
            let mut app = AudioExtractorApp::new(
                cc.egui_ctx.clone(),
                paths.clone(),
                settings.clone(),
            );
            if let Some((title, text)) = startup_message {
                app.message = Some(crate::app::state::MessageDialog { title, text });
            }
            Ok(Box::new(app))
        }),
    )
}

/// Zeichnet das gesamte Hauptfenster.
pub fn show(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();

    egui::Panel::top("ae_menu_bar")
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 2)))
        .show(ui, |ui| show_menu_bar(app, ui));

    egui::Panel::top("ae_toolbar")
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(10, 6)))
        .show(ui, |ui| show_toolbar(app, ui));

    egui::Panel::bottom("ae_status_bar")
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(10, 4)))
        .show(ui, |ui| show_status_bar(app, ui));

    egui::Panel::left("ae_nav")
        .resizable(false)
        .exact_size(200.0)
        .show(ui, |ui| show_nav(app, ui));

    if app.settings.show_info_panel {
        egui::Panel::right("ae_info_panel")
            .resizable(true)
            .default_size(300.0)
            .size_range(240.0..=420.0)
            .show(ui, |ui| show_info_panel(app, ui));
    }

    egui::CentralPanel::default().show(ui, |ui| show_central(app, ui));

    settings::show_dialogs(app, &ctx);
    show_exit_modals(app, &ctx);
    show_remove_dialog(app, &ctx);
    show_message_dialog(app, &ctx);
    show_drop_overlay(&ctx);
}

// ----------------------------------------------------------------------
// Menüleiste
// ----------------------------------------------------------------------

fn show_menu_bar(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("Datei", |ui| {
            if ui.button("Dateien hinzufügen …").clicked() {
                ui.close();
                app.add_files_dialog();
            }
            if ui.button("Ordner hinzufügen …").clicked() {
                ui.close();
                app.add_folder_dialog();
            }
            ui.separator();
            let can_load = !app.run_active;
            if ui
                .add_enabled(can_load, egui::Button::new("Sitzung laden …"))
                .on_disabled_hover_text("Während einer laufenden Verarbeitung nicht möglich.")
                .clicked()
            {
                ui.close();
                app.load_session_dialog();
            }
            if ui.button("Sitzung speichern …").clicked() {
                ui.close();
                app.save_session_dialog();
            }
            ui.separator();
            if ui.button("Beenden").clicked() {
                ui.close();
                app.request_exit();
            }
        });

        ui.menu_button("Bearbeiten", |ui| {
            let can_select = app.can_toggle_selection();
            if ui
                .add_enabled(can_select, egui::Button::new("Alle Audiospuren auswählen"))
                .on_disabled_hover_text(
                    "Benötigt eine analysierte Datei mit Audiospuren. Ist keine Datei ausgewählt, gelten alle Dateien.",
                )
                .clicked()
            {
                ui.close();
                app.set_all_tracks_selected(true);
            }
            if ui
                .add_enabled(can_select, egui::Button::new("Auswahl aufheben"))
                .clicked()
            {
                ui.close();
                app.set_all_tracks_selected(false);
            }
            ui.separator();
            let can_transfer = app.can_transfer_selection();
            if ui
                .add_enabled(
                    can_transfer,
                    egui::Button::new("Auswahl auf andere Dateien übertragen"),
                )
                .on_disabled_hover_text(
                    "Benötigt eine ausgewählte, analysierte Datei und mindestens eine weitere analysierte Datei.",
                )
                .clicked()
            {
                ui.close();
                app.transfer_selection_to_others();
            }
        });

        ui.menu_button("Verarbeitung", |ui| {
            let can_start = app.can_start_processing();
            if ui
                .add_enabled(can_start, egui::Button::new("Extraktion starten"))
                .on_disabled_hover_text(app.start_disabled_reason())
                .clicked()
            {
                ui.close();
                app.start_processing();
            }
            let paused = app
                .run_control
                .as_ref()
                .is_some_and(|control| control.is_paused());
            let pause_label = if paused {
                "Verarbeitung fortsetzen"
            } else {
                "Verarbeitung pausieren"
            };
            if ui
                .add_enabled(app.run_active, egui::Button::new(pause_label))
                .on_disabled_hover_text("Es läuft keine Verarbeitung.")
                .clicked()
            {
                ui.close();
                app.toggle_pause();
            }
            let can_cancel = app.run_active
                && app
                    .run_control
                    .as_ref()
                    .is_some_and(|control| !control.is_cancelled());
            if ui
                .add_enabled(can_cancel, egui::Button::new("Verarbeitung abbrechen"))
                .clicked()
            {
                ui.close();
                app.cancel_all_jobs();
            }
            ui.separator();
            if ui.button("Warteschlange anzeigen").clicked() {
                ui.close();
                app.active_view = NavView::Processing;
            }
        });

        ui.menu_button("Ansicht", |ui| {
            let mut changed = false;
            for choice in crate::config::ThemeChoice::ALL {
                if ui
                    .radio_value(&mut app.settings.theme, choice, choice.label())
                    .changed()
                {
                    changed = true;
                }
            }
            ui.separator();
            if ui
                .checkbox(
                    &mut app.settings.show_info_panel,
                    "Informationspanel anzeigen",
                )
                .changed()
            {
                changed = true;
            }
            if changed {
                app.mark_settings_dirty();
            }
            ui.separator();
            if ui.button("Ansichtsoptionen …").clicked() {
                ui.close();
                app.dialog = Dialog::ViewOptions;
            }
        });

        ui.menu_button("Einstellungen", |ui| {
            if ui.button("Allgemeine Einstellungen …").clicked() {
                ui.close();
                app.dialog = Dialog::SettingsGeneral;
            }
            if ui.button("Ausgabeformate …").clicked() {
                ui.close();
                app.dialog = Dialog::SettingsFormats;
            }
            if ui.button("FFmpeg-Verwaltung").clicked() {
                ui.close();
                app.active_view = NavView::Ffmpeg;
            }
            if ui.button("Updateverhalten …").clicked() {
                ui.close();
                app.dialog = Dialog::SettingsUpdate;
            }
        });

        ui.menu_button("Hilfe", |ui| {
            if ui.button("Über AudioExtractor").clicked() {
                ui.close();
                app.dialog = Dialog::About;
            }
            if ui.button("Version und Systeminformationen").clicked() {
                ui.close();
                app.dialog = Dialog::VersionInfo;
            }
            if ui.button("Lizenzinformationen").clicked() {
                ui.close();
                app.dialog = Dialog::License;
            }
        });
    });
}

// ----------------------------------------------------------------------
// Werkzeugleiste
// ----------------------------------------------------------------------

fn show_toolbar(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("➕ Dateien hinzufügen")
            .on_hover_text("Videodateien auswählen und zur Liste hinzufügen (auch per Drag & Drop)")
            .clicked()
        {
            app.add_files_dialog();
        }
        if ui
            .button("📁 Ordner hinzufügen")
            .on_hover_text("Alle unterstützten Videodateien eines Ordners hinzufügen")
            .clicked()
        {
            app.add_folder_dialog();
        }
        if ui
            .button("💾 Sitzung speichern")
            .on_hover_text("Aktuelle Dateiliste und Spurauswahl als Sitzung speichern")
            .clicked()
        {
            app.save_session_dialog();
        }
        ui.separator();

        let can_start = app.can_start_processing();
        if ui
            .add_enabled(can_start, egui::Button::new("▶ Verarbeitung starten"))
            .on_disabled_hover_text(app.start_disabled_reason())
            .on_hover_text("Ausgewählte Audiospuren verarbeiten und je Spur eine Datei erzeugen")
            .clicked()
        {
            app.start_processing();
        }

        let paused = app
            .run_control
            .as_ref()
            .is_some_and(|control| control.is_paused());
        let pause_label = if paused {
            "⏵ Fortsetzen"
        } else {
            "⏸ Pausieren"
        };
        if ui
            .add_enabled(app.run_active, egui::Button::new(pause_label))
            .on_disabled_hover_text("Es läuft keine Verarbeitung.")
            .on_hover_text("Pausieren verhindert den Start neuer Aufträge; laufende Aufträge werden zu Ende geführt.")
            .clicked()
        {
            app.toggle_pause();
        }
        let can_cancel = app.run_active
            && app
                .run_control
                .as_ref()
                .is_some_and(|control| !control.is_cancelled());
        if ui
            .add_enabled(can_cancel, egui::Button::new("⏹ Abbrechen"))
            .on_hover_text("Alle wartenden und laufenden Aufträge abbrechen")
            .clicked()
        {
            app.cancel_all_jobs();
        }
        ui.separator();
        if ui
            .button("⚙ Einstellungen")
            .on_hover_text("Allgemeine Einstellungen öffnen")
            .clicked()
        {
            app.dialog = Dialog::SettingsGeneral;
        }
    });
}

// ----------------------------------------------------------------------
// Linke Navigation
// ----------------------------------------------------------------------

fn show_nav(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.heading("AudioExtractor");
            ui.label(
                RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .small()
                    .weak(),
            );
        });
    });
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);

    for view in NavView::ALL {
        let selected = app.active_view == view;
        let suffix = match view {
            NavView::Files if !app.files.is_empty() => format!("  ({})", app.files.len()),
            NavView::Tracks => match app.selected_file() {
                Some(file) if file.status == FileStatus::Ready => {
                    format!("  ({}/{})", file.selected_count(), file.tracks().len())
                }
                _ => String::new(),
            },
            NavView::Processing if !app.jobs.is_empty() => format!("  ({})", app.jobs.len()),
            _ => String::new(),
        };
        let label = format!("{}  {}{}", view.icon(), view.label(), suffix);
        let button = egui::Button::new(RichText::new(label).size(15.0))
            .selected(selected)
            .min_size(egui::vec2(ui.available_width(), 36.0));
        if ui.add(button).on_hover_text(view.description()).clicked() {
            app.active_view = view;
        }
        ui.add_space(4.0);
    }

    ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
        ui.add_space(8.0);
        if ui
            .add(egui::Button::new("ℹ Über AudioExtractor").min_size(egui::vec2(ui.available_width(), 30.0)))
            .clicked()
        {
            app.dialog = Dialog::About;
        }
        ui.add_space(8.0);
    });
}

// ----------------------------------------------------------------------
// Statusleiste
// ----------------------------------------------------------------------

fn show_status_bar(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        match &app.ffmpeg.environment.active {
            Some(installation) => {
                ui.colored_label(egui::Color32::from_rgb(46, 160, 67), "●");
                ui.label(format!("FFmpeg {}", installation.version.display()));
            }
            None => {
                ui.colored_label(ui.visuals().warn_fg_color, "▲");
                ui.label("FFmpeg nicht gefunden");
            }
        }
        ui.separator();
        if let Some(message) = &app.status_message {
            ui.add(egui::Label::new(RichText::new(message).small()).truncate());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if app.run_active {
                let fraction = ui::progress::overall_fraction(app);
                let paused = app
                    .run_control
                    .as_ref()
                    .is_some_and(|control| control.is_paused());
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(150.0)
                        .text(format!("{:.0} %", fraction * 100.0)),
                );
                ui.label(if paused {
                    "Pausiert"
                } else {
                    "Verarbeitung läuft"
                });
            } else if let Some(summary) = app.last_run_summary {
                ui.label(format!(
                    "Letzter Lauf: {} erfolgreich, {} fehlgeschlagen, {} abgebrochen",
                    summary.succeeded, summary.failed, summary.cancelled
                ));
            } else if !app.files.is_empty() {
                let ready = app
                    .files
                    .iter()
                    .filter(|file| file.status == FileStatus::Ready)
                    .count();
                ui.label(format!("{} Datei(en), {ready} analysiert", app.files.len()));
            }
        });
    });
}

// ----------------------------------------------------------------------
// Zentraler Arbeitsbereich
// ----------------------------------------------------------------------

fn show_central(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    match app.active_view {
        NavView::Files => file_list::show(app, ui),
        NavView::Tracks => audio_tracks::show(app, ui),
        NavView::Output => settings::show_output_view(app, ui),
        NavView::Processing => progress::show(app, ui),
        NavView::Ffmpeg => settings::show_ffmpeg_view(app, ui),
    }
}

// ----------------------------------------------------------------------
// Rechtes Informationspanel
// ----------------------------------------------------------------------

fn show_info_panel(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.heading("Informationen");
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(RichText::new(app.active_view.description()).small().weak());
    });
    ui.add_space(6.0);
    ui.separator();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(6.0);
            match app.active_view {
                NavView::Files => info_selected_file(app, ui),
                NavView::Tracks => info_tracks(app, ui),
                NavView::Output => info_output(app, ui),
                NavView::Processing => info_processing(app, ui),
                NavView::Ffmpeg => info_ffmpeg(app, ui),
            }
        });
}

fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).small().weak());
    ui.add(egui::Label::new(value).wrap());
    ui.add_space(4.0);
}

fn info_selected_file(app: &AudioExtractorApp, ui: &mut egui::Ui) {
    let Some(file) = app.selected_file() else {
        ui.label("Keine Datei ausgewählt. In der Ansicht „Dateien“ eine Datei anklicken.");
        return;
    };
    ui.label(RichText::new(file.file_name()).strong());
    ui.label(RichText::new(file.path.display().to_string()).small().weak());
    ui.add_space(6.0);
    ui.label(format!("Status: {}", file.status.label()));
    match &file.error {
        Some(error) if matches!(file.status, FileStatus::Failed | FileStatus::Missing) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        _ => {}
    }
    if let Some(media) = &file.media {
        ui.add_space(6.0);
        info_row(ui, "Container", &media.container_label());
        info_row(ui, "Dauer", &media.duration_label());
        if let Some(size) = media.size {
            info_row(ui, "Größe", &format_bytes(size));
        }
        if let Some(bit_rate) = media.bit_rate {
            info_row(ui, "Gesamt-Bitrate", &format!("{} kbit/s", bit_rate / 1000));
        }
        info_row(
            ui,
            "Audiospuren",
            &format!(
                "{} Spur(en), davon {} ausgewählt",
                media.tracks.len(),
                file.selected_count()
            ),
        );
        if let Some(duration) = file.total_duration() {
            info_row(ui, "Audio-Dauer", &crate::media::streams::format_duration(duration));
        }
    }
}

fn info_tracks(app: &AudioExtractorApp, ui: &mut egui::Ui) {
    let Some(file) = app.selected_file() else {
        ui.label("Keine Datei ausgewählt.");
        return;
    };
    ui.label(RichText::new(file.file_name()).strong());
    ui.add_space(4.0);
    if file.status != FileStatus::Ready {
        ui.label(format!("Status: {}", file.status.label()));
        return;
    }
    let tracks = file.tracks();
    let selected: Vec<&crate::media::streams::AudioTrack> =
        tracks.iter().filter(|track| track.selected).collect();
    ui.label(format!(
        "{} von {} Spuren ausgewählt",
        selected.len(),
        tracks.len()
    ));
    if let Some(index) = crate::media::streams::recommended_track_index(tracks)
        && let Some(track) = tracks.iter().find(|track| track.index == index)
    {
        ui.add_space(6.0);
        ui.label(RichText::new("Empfohlene Spur").small().weak());
        ui.label(format!(
            "Spur {} · Deutsch · {}",
            track.ordinal + 1,
            track.codec
        ));
    }
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);
    for track in &selected {
        ui.label(RichText::new(format!("Spur {} · {}", track.ordinal + 1, track.language_label())).strong());
        ui.label(
            RichText::new(format!(
                "{} · {} · {}",
                track.codec,
                track.channels_label(),
                track.bitrate_label()
            ))
            .small()
            .weak(),
        );
        ui.add_space(4.0);
    }
    if selected.is_empty() {
        ui.label(
            RichText::new("Keine Spur ausgewählt – es würde nichts verarbeitet.").weak(),
        );
    }
}

fn info_output(app: &AudioExtractorApp, ui: &mut egui::Ui) {
    let settings = &app.settings;
    match settings.operation_mode {
        crate::config::OperationMode::Extract => {
            info_row(ui, "Verfahren", "Extrahieren (Original-Codec, Stream Copy)");
        }
        crate::config::OperationMode::Convert => {
            info_row(ui, "Verfahren", "Konvertieren");
            info_row(ui, "Zielformat", settings.output_format.description());
        }
    }
    if let Some(file) = app.selected_file()
        && file.status == FileStatus::Ready
        && !file.tracks().is_empty()
    {
        let dir = crate::processing::queue::target_directory(settings, &file.path);
        info_row(ui, "Zielordner (Beispiel)", &dir.display().to_string());
        let selected: Vec<_> = file.tracks().iter().filter(|track| track.selected).collect();
        if let Some(first) = selected.first() {
            let (extension, _) = crate::media::extract::resolve_output_target(
                settings.operation_mode,
                settings.output_format,
                &first.codec,
            );
            let stem = crate::processing::queue::render_output_stem(
                &settings.name_schema,
                &file.path,
                first,
            );
            info_row(ui, "Beispielausgabe", &format!("{stem}.{extension}"));
        }
    }
    info_row(ui, "Namensschema", &settings.name_schema);
    info_row(
        ui,
        "Vorhandene Dateien",
        if settings.overwrite_existing {
            "werden überschrieben"
        } else {
            "werden nicht überschrieben (Suffix _2, _3, …)"
        },
    );
}

fn info_processing(app: &AudioExtractorApp, ui: &mut egui::Ui) {
    if app.jobs.is_empty() {
        ui.label("Noch keine Verarbeitung gestartet.");
        return;
    }
    let total = app.jobs.len();
    let done = app.jobs.iter().filter(|job| job.status == crate::app::state::JobStatus::Done).count();
    let failed = app.jobs.iter().filter(|job| job.status == crate::app::state::JobStatus::Failed).count();
    let cancelled = app.jobs.iter().filter(|job| job.status == crate::app::state::JobStatus::Cancelled).count();
    let running = app.jobs.iter().filter(|job| job.status == crate::app::state::JobStatus::Running).count();
    let waiting = app.jobs.iter().filter(|job| job.status == crate::app::state::JobStatus::Waiting).count();
    info_row(ui, "Aufträge gesamt", &total.to_string());
    info_row(ui, "Erfolgreich", &done.to_string());
    info_row(ui, "Fehlgeschlagen", &failed.to_string());
    info_row(ui, "Abgebrochen", &cancelled.to_string());
    info_row(ui, "Läuft gerade", &running.to_string());
    info_row(ui, "Wartend", &waiting.to_string());
    if let Some(summary) = app.last_run_summary {
        ui.add_space(4.0);
        info_row(
            ui,
            "Letzter Lauf",
            &format!(
                "{} erfolgreich, {} fehlgeschlagen, {} abgebrochen",
                summary.succeeded, summary.failed, summary.cancelled
            ),
        );
    }
    info_row(
        ui,
        "Gleichzeitige Aufträge",
        &app.settings.max_parallel.to_string(),
    );
}

fn info_ffmpeg(app: &AudioExtractorApp, ui: &mut egui::Ui) {
    match &app.ffmpeg.environment.active {
        Some(installation) => {
            info_row(ui, "Aktive Version", &installation.version.display());
            info_row(ui, "Herkunft", installation.origin.label());
            info_row(ui, "ffmpeg", &installation.ffmpeg.display().to_string());
            info_row(ui, "ffprobe", &installation.ffprobe.display().to_string());
            let capabilities = installation.capabilities;
            let items = [
                ("MP3 (LAME)", capabilities.has_libmp3lame),
                ("MP3 (Shine)", capabilities.has_libshine),
                ("AAC", capabilities.has_aac),
                ("FLAC", capabilities.has_flac),
                ("Opus", capabilities.has_libopus),
                ("WAV 16 Bit", capabilities.has_pcm_s16le),
                ("WAV 24 Bit", capabilities.has_pcm_s24le),
            ];
            ui.add_space(4.0);
            ui.label(RichText::new("Encoder").small().weak());
            for (name, available) in items {
                ui.label(format!("{name}: {}", if available { "✓" } else { "✗" }));
            }
        }
        None => {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Keine funktionierende FFmpeg-Installation gefunden.",
            );
            ui.add_space(4.0);
            ui.label("In der Ansicht „FFmpeg“ kann eine geprüfte Version aus der festgelegten Quelle heruntergeladen und installiert werden.");
        }
    }
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(4.0);
    if let Some(record) = &app.ffmpeg.environment.record {
        info_row(ui, "Verwaltete Installation", &format!("{} (Release {})", record.version_label, record.release_tag));
    } else if app.ffmpeg.environment.managed_present {
        info_row(ui, "Verwaltete Installation", "vorhanden, aber nicht registriert");
    } else {
        info_row(ui, "Verwaltete Installation", "nicht installiert");
    }
}

// ----------------------------------------------------------------------
// Drag-&-Drop-Overlay
// ----------------------------------------------------------------------

fn show_drop_overlay(ctx: &egui::Context) {
    let hovering = ctx.input(|input| !input.raw.hovered_files.is_empty());
    if !hovering {
        return;
    }
    egui::Area::new(egui::Id::unique("ae_drop_overlay"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let style = ctx.global_style();
            egui::Frame::new()
                .fill(style.visuals.window_fill)
                .stroke(style.visuals.selection.stroke)
                .corner_radius(egui::CornerRadius::same(14))
                .inner_margin(egui::Margin::same(28))
                .shadow(style.visuals.window_shadow)
                .show(ui, |ui| {
                    ui.heading("Dateien hier ablegen");
                    ui.add_space(4.0);
                    ui.label("Video- und Musikdateien werden zur Analyse hinzugefügt. Ordner werden nach unterstützten Videodateien durchsucht.");
                });
        });
}

// ----------------------------------------------------------------------
// Dialoge: Entfernen bestätigen und Meldungen
// ----------------------------------------------------------------------

fn show_remove_dialog(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let Some(id) = app.pending_remove else {
        return;
    };
    let name = app
        .files
        .iter()
        .find(|file| file.id == id)
        .map(|file| file.file_name())
        .unwrap_or_else(|| "Datei".to_owned());
    let modal = ui::modal("ae_remove_confirm", ctx).show(ctx, |ui| {
        ui.set_max_width(440.0);
        ui.heading("Datei entfernen");
        ui.add_space(8.0);
        ui.label(format!(
            "Soll „{name}“ aus der Liste entfernt werden? Die Datei selbst wird nicht gelöscht."
        ));
        ui.add_space(12.0);
        let mut confirmed: Option<bool> = None;
        ui.horizontal(|ui| {
            if ui.button("Entfernen").clicked() {
                confirmed = Some(true);
            }
            if ui.button("Abbrechen").clicked() {
                confirmed = Some(false);
            }
        });
        confirmed
    });
    match modal.inner {
        Some(true) => app.remove_file(id),
        Some(false) => app.pending_remove = None,
        None => {
            if modal.should_close() {
                app.pending_remove = None;
            }
        }
    }
}

fn show_message_dialog(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let Some(message) = app.message.clone() else {
        return;
    };
    let modal = ui::modal("ae_message_dialog", ctx).show(ctx, |ui| {
        ui.set_max_width(540.0);
        ui.heading(&message.title);
        ui.add_space(8.0);
        ui.add(egui::Label::new(&message.text).wrap());
        ui.add_space(14.0);
        let mut closed = false;
        ui.horizontal(|ui| {
            if ui.button("OK").clicked() {
                closed = true;
            }
        });
        closed
    });
    if modal.inner || modal.should_close() {
        app.message = None;
    }
}

// ----------------------------------------------------------------------
// Beenden-Ablauf und Update-Dialoge
// ----------------------------------------------------------------------

enum ExitAction {
    Install,
    ExitNow,
    Stay,
}

fn confirm_stay(app: &mut AudioExtractorApp, flow: ExitFlow, close_requested: bool) {
    if close_requested {
        app.exit_flow = ExitFlow::None;
    } else {
        app.exit_flow = flow;
    }
}

fn show_exit_modals(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let flow = std::mem::replace(&mut app.exit_flow, ExitFlow::None);
    match flow {
        ExitFlow::None | ExitFlow::ExitNow => {}
        ExitFlow::ConfirmRunning => {
            let modal = ui::modal("ae_exit_running", ctx).show(ctx, |ui| {
                ui.set_max_width(480.0);
                ui.heading("Verarbeitung läuft");
                ui.add_space(8.0);
                ui.label("Eine Verarbeitung ist noch aktiv. Wenn du jetzt beendest, werden wartende und laufende Aufträge abgebrochen.");
                ui.add_space(14.0);
                let mut choice: Option<bool> = None;
                ui.horizontal(|ui| {
                    if ui.button("Verarbeitung abbrechen und beenden").clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Weiterarbeiten").clicked() {
                        choice = Some(false);
                    }
                });
                choice
            });
            match modal.inner {
                Some(true) => {
                    app.cancel_processing_and_exit();
                }
                Some(false) => {}
                None => confirm_stay(app, ExitFlow::ConfirmRunning, modal.should_close()),
            }
        }
        ExitFlow::AskUpdate => {
            let modal = ui::modal("ae_exit_ask", ctx).show(ctx, |ui| {
                ui.set_max_width(500.0);
                ui.heading("FFmpeg-Updateprüfung");
                ui.add_space(8.0);
                ui.label(RichText::new("Möchtest du nach FFmpeg-Updates suchen?").size(16.0));
                ui.add_space(4.0);
                ui.label(RichText::new("Die Prüfung erfolgt beim Beenden. Automatische Updates gelten nur für die von AudioExtractor verwaltete Installation.").small().weak());
                ui.add_space(14.0);
                let mut choice: Option<u8> = None;
                let full = egui::vec2(ui.available_width().min(420.0), 32.0);
                if ui.add(egui::Button::new("Ja").min_size(full)).clicked() {
                    choice = Some(0);
                }
                if ui.add(egui::Button::new("Ja, nicht mehr fragen").min_size(full)).clicked() {
                    choice = Some(1);
                }
                if ui.add(egui::Button::new("Nein").min_size(full)).clicked() {
                    choice = Some(2);
                }
                if ui.add(egui::Button::new("Nein, nicht mehr fragen").min_size(full)).clicked() {
                    choice = Some(3);
                }
                choice
            });
            match modal.inner {
                Some(0) => app.start_update_check(CheckPurpose::Exit),
                Some(1) => {
                    app.settings.update_mode = UpdateMode::AlwaysCheck;
                    app.save_settings_now();
                    app.start_update_check(CheckPurpose::Exit);
                }
                Some(2) => app.exit_flow = ExitFlow::ExitNow,
                Some(3) => {
                    app.settings.update_mode = UpdateMode::NeverCheck;
                    app.save_settings_now();
                    app.exit_flow = ExitFlow::ExitNow;
                }
                _ => confirm_stay(app, ExitFlow::AskUpdate, modal.should_close()),
            }
        }
        ExitFlow::Checking => {
            let modal = ui::modal("ae_exit_checking", ctx).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.heading("FFmpeg-Updateprüfung");
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Es wird nach FFmpeg-Updates gesucht …");
                });
                ui.add_space(14.0);
                ui.button("Abbrechen").clicked()
            });
            if modal.inner || modal.should_close() {
                // Abgebrochen: Programm bleibt geöffnet; ein späteres Ergebnis wird ignoriert.
            } else {
                app.exit_flow = ExitFlow::Checking;
            }
        }
        ExitFlow::CheckResult(result) => {
            let mut action: Option<ExitAction> = None;
            let modal = ui::modal("ae_exit_result", ctx).show(ctx, |ui| {
                ui.set_max_width(580.0);
                match &result {
                    Ok(check) if check.update_available && check.auto_installable => {
                        ui.heading(if check.installed.is_none() {
                            "FFmpeg nicht gefunden"
                        } else {
                            "FFmpeg-Update verfügbar"
                        });
                        ui.add_space(8.0);
                        ui.label(&check.summary);
                        ui.add_space(10.0);
                        egui::Grid::new("ae_exit_update_grid")
                            .num_columns(2)
                            .spacing([16.0, 4.0])
                            .show(ui, |ui| {
                                ui.strong("Verfügbare Version");
                                ui.label(&check.plan.version_label);
                                ui.end_row();
                                ui.strong("Release");
                                ui.label(&check.plan.release_label);
                                ui.end_row();
                                ui.strong("Quelle");
                                ui.label(check.plan.target.source_label());
                                ui.end_row();
                                ui.strong("Dateien");
                                ui.label(check.plan.artifact_names());
                                ui.end_row();
                                ui.strong("Größe");
                                ui.label(format_bytes(check.plan.total_bytes));
                                ui.end_row();
                            });
                        ui.add_space(14.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(check.action_label()).clicked() {
                                action = Some(ExitAction::Install);
                            }
                            if ui.button("Überspringen und beenden").clicked() {
                                action = Some(ExitAction::ExitNow);
                            }
                            if ui.button("Abbrechen").clicked() {
                                action = Some(ExitAction::Stay);
                            }
                        });
                    }
                    Ok(check) => {
                        ui.heading("FFmpeg-Updateprüfung");
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(&check.summary).wrap());
                        if check.update_available && !check.auto_installable {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("Automatische Updates sind nur für die von AudioExtractor verwaltete Installation möglich.")
                                    .small()
                                    .weak(),
                            );
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui.button("Beenden").clicked() {
                                action = Some(ExitAction::ExitNow);
                            }
                            if ui.button("Abbrechen").clicked() {
                                action = Some(ExitAction::Stay);
                            }
                        });
                    }
                    Err(error) => {
                        ui.heading("Updateprüfung fehlgeschlagen");
                        ui.add_space(8.0);
                        ui.colored_label(ui.visuals().error_fg_color, error);
                        ui.add_space(6.0);
                        ui.label("Die vorhandene FFmpeg-Installation bleibt unverändert.");
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui.button("Trotzdem beenden").clicked() {
                                action = Some(ExitAction::ExitNow);
                            }
                            if ui.button("Abbrechen").clicked() {
                                action = Some(ExitAction::Stay);
                            }
                        });
                    }
                }
            });
            match action {
                Some(ExitAction::Install) => app.start_install(InstallPurpose::Exit),
                Some(ExitAction::ExitNow) => app.exit_flow = ExitFlow::ExitNow,
                Some(ExitAction::Stay) => {}
                None => confirm_stay(app, ExitFlow::CheckResult(result), modal.should_close()),
            }
        }
        ExitFlow::Installing(progress) => {
            let modal = ui::modal("ae_exit_installing", ctx).show(ctx, |ui| {
                ui.set_max_width(500.0);
                ui.heading(if progress.is_some() {
                    "FFmpeg-Installation läuft"
                } else {
                    "FFmpeg-Installation wird vorbereitet"
                });
                ui.add_space(10.0);
                match &progress {
                    Some(update) => {
                        ui.label(update.stage.label());
                        ui.add(
                            egui::ProgressBar::new(update.fraction)
                                .desired_width(460.0)
                                .show_percentage(),
                        );
                        ui.label(&update.message);
                        if let Some(total) = update.total.filter(|total| *total > 0) {
                            ui.label(
                                RichText::new(format!(
                                    "{} von {}",
                                    format_bytes(update.done),
                                    format_bytes(total)
                                ))
                                .small()
                                .weak(),
                            );
                        }
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Neuestes Release wird ermittelt, Download wird vorbereitet …");
                        });
                    }
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Bitte das Programm nicht beenden. Die bisherige Installation bleibt bei einem Fehler erhalten.")
                        .small()
                        .weak(),
                );
            });
            // Kann nicht geschlossen werden; läuft bis zum Ergebnis weiter.
            let _ = modal;
            app.exit_flow = ExitFlow::Installing(progress);
        }
        ExitFlow::InstallResult(result) => {
            let mut action: Option<ExitAction> = None;
            let modal = ui::modal("ae_exit_install_result", ctx).show(ctx, |ui| {
                ui.set_max_width(560.0);
                match &result {
                    Ok(record) => {
                        ui.heading("FFmpeg-Installation abgeschlossen");
                        ui.add_space(8.0);
                        ui.label(format!(
                            "FFmpeg {} wurde erfolgreich installiert und geprüft.",
                            record.version_label
                        ));
                        ui.add_space(4.0);
                        ui.label(RichText::new(&record.version_output).small().weak());
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui.button("Beenden").clicked() {
                                action = Some(ExitAction::ExitNow);
                            }
                            if ui.button("Im Programm bleiben").clicked() {
                                action = Some(ExitAction::Stay);
                            }
                        });
                    }
                    Err(error) => {
                        ui.heading("FFmpeg-Installation fehlgeschlagen");
                        ui.add_space(8.0);
                        ui.colored_label(ui.visuals().error_fg_color, error);
                        ui.add_space(6.0);
                        ui.label("Die bisherige FFmpeg-Installation bleibt unverändert erhalten.");
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if ui.button("Trotzdem beenden").clicked() {
                                action = Some(ExitAction::ExitNow);
                            }
                            if ui.button("Abbrechen").clicked() {
                                action = Some(ExitAction::Stay);
                            }
                        });
                    }
                }
            });
            match action {
                Some(ExitAction::ExitNow) => app.exit_flow = ExitFlow::ExitNow,
                Some(ExitAction::Stay) => {}
                Some(ExitAction::Install) => {}
                None => confirm_stay(app, ExitFlow::InstallResult(result), modal.should_close()),
            }
        }
        ExitFlow::WaitingCancel => {
            app.exit_flow = ExitFlow::WaitingCancel;
        }
    }
}
