//! Ansicht „Verarbeitung“: Gesamtfortschritt, Warteschlange und Auftragsdetails.

use eframe::egui;
use egui::{Align, Layout, RichText};

use crate::app::state::{JobEntry, JobStatus};
use crate::app::AudioExtractorApp;
use crate::media::streams::format_duration;
use crate::ui;

/// Gesamtfortschritt über alle Aufträge (0.0–1.0).
///
/// Aufträge werden nach Möglichkeit mit ihrer Dauer gewichtet, damit ein
/// langer Film nicht genauso viel zählt wie ein kurzer Clip. Fehlen Dauern,
/// werden alle Aufträge gleich gewichtet.
pub fn overall_fraction(app: &AudioExtractorApp) -> f32 {
    if app.jobs.is_empty() {
        return 0.0;
    }
    let mut weighted = 0.0f64;
    let mut total_weight = 0.0f64;
    for entry in &app.jobs {
        let weight = entry.job.duration.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(1.0);
        weighted += weight * entry.fraction() as f64;
        total_weight += weight;
    }
    if total_weight <= 0.0 {
        0.0
    } else {
        (weighted / total_weight).clamp(0.0, 1.0) as f32
    }
}

enum JobAction {
    Start,
    TogglePause,
    CancelAll,
    CancelJob(u64),
    OpenDirectory(std::path::PathBuf),
}

pub fn show(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.heading("Verarbeitung");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !app.run_active && !app.jobs.is_empty() && app.can_start_processing() {
                if ui.button("▶ Verarbeitung starten").clicked() {
                    app.start_processing();
                }
            }
        });
    });
    ui.label(
        RichText::new(
            "Jede ausgewählte Audiospur wird als eigene Datei erzeugt. Fehler einzelner Aufträge stoppen die übrigen Aufträge nicht.",
        )
        .small()
        .weak(),
    );
    ui.add_space(6.0);

    if app.jobs.is_empty() {
        ui::empty_state(
            ui,
            "Noch keine Aufträge",
            "Lege in den Ansichten „Dateien“ und „Audiospuren“ die gewünschten Spuren fest und starte anschließend die Verarbeitung.",
        );
        ui.add_space(12.0);
        let can_start = app.can_start_processing();
        let reason = app.start_disabled_reason();
        ui.vertical_centered(|ui| {
            if ui
                .add_enabled(can_start, egui::Button::new("▶ Verarbeitung starten"))
                .on_disabled_hover_text(&reason)
                .clicked()
            {
                app.start_processing();
            }
        });
        if !can_start && !reason.is_empty() {
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(reason).small().weak());
            });
        }
        return;
    }

    let overall = overall_fraction(app);
    let paused = app
        .run_control
        .as_ref()
        .is_some_and(|control| control.is_paused());
    let can_cancel_all = app.run_active
        && app
            .run_control
            .as_ref()
            .is_some_and(|control| !control.is_cancelled());

    let done = app.jobs.iter().filter(|job| job.status == JobStatus::Done).count();
    let failed = app.jobs.iter().filter(|job| job.status == JobStatus::Failed).count();
    let cancelled = app.jobs.iter().filter(|job| job.status == JobStatus::Cancelled).count();
    let running = app.jobs.iter().filter(|job| job.status == JobStatus::Running).count();
    let waiting = app.jobs.iter().filter(|job| job.status == JobStatus::Waiting).count();

    let mut top_action: Option<JobAction> = None;
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::ProgressBar::new(overall)
                    .desired_width(ui.available_width())
                    .text(format!("Gesamtfortschritt: {:.0} %", overall * 100.0)),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Gesamt: {}", app.jobs.len()));
                ui.label(format!("· Erfolgreich: {done}"));
                ui.label(format!("· Fehlgeschlagen: {failed}"));
                ui.label(format!("· Abgebrochen: {cancelled}"));
                ui.label(format!("· Läuft: {running}"));
                ui.label(format!("· Wartend: {waiting}"));
                if paused && app.run_active {
                    ui.colored_label(ui.visuals().warn_fg_color, "· Pausiert");
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if app.run_active {
                    let label = if paused {
                        "⏵ Fortsetzen"
                    } else {
                        "⏸ Pausieren"
                    };
                    if ui
                        .button(label)
                        .on_hover_text(
                            "Pausieren verhindert den Start neuer Aufträge; bereits laufende Aufträge werden zu Ende geführt.",
                        )
                        .clicked()
                    {
                        top_action = Some(JobAction::TogglePause);
                    }
                    if ui
                        .add_enabled(can_cancel_all, egui::Button::new("⏹ Verarbeitung abbrechen"))
                        .on_hover_text("Alle wartenden und laufenden Aufträge abbrechen")
                        .clicked()
                    {
                        top_action = Some(JobAction::CancelAll);
                    }
                } else {
                    let can_start = app.can_start_processing();
                    let reason = app.start_disabled_reason();
                    if ui
                        .add_enabled(can_start, egui::Button::new("▶ Verarbeitung starten"))
                        .on_disabled_hover_text(&reason)
                        .clicked()
                    {
                        top_action = Some(JobAction::Start);
                    }
                    if let Some(summary) = app.last_run_summary {
                        ui.label(format!(
                            "Letzter Lauf: {} erfolgreich, {} fehlgeschlagen, {} abgebrochen.",
                            summary.succeeded, summary.failed, summary.cancelled
                        ));
                    }
                }
            });
            if paused && app.run_active {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Pausiert: Es werden keine neuen Aufträge gestartet; laufende Aufträge werden zu Ende geführt.",
                    )
                    .small()
                    .color(ui.visuals().warn_fg_color),
                );
            }
        });
    ui.add_space(8.0);

    let mut actions: Vec<JobAction> = Vec::new();
    if let Some(action) = top_action {
        actions.push(action);
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for entry in &app.jobs {
                let response = job_row(ui, entry, app.run_active, &mut actions);
                response.context_menu(|ui| {
                    let cancellable = app.run_active
                        && matches!(entry.status, JobStatus::Waiting | JobStatus::Running)
                        && app
                            .run_control
                            .as_ref()
                            .is_some_and(|control| !control.is_job_cancelled(entry.job.id));
                    if ui
                        .add_enabled(cancellable, egui::Button::new("Auftrag abbrechen"))
                        .clicked()
                    {
                        actions.push(JobAction::CancelJob(entry.job.id));
                        ui.close();
                    }
                    if let Some(parent) = entry.job.output.parent()
                        && ui.button("Zielordner öffnen").clicked()
                    {
                        actions.push(JobAction::OpenDirectory(parent.to_path_buf()));
                        ui.close();
                    }
                    if let Some(parent) = entry.job.input.parent()
                        && ui.button("Quellordner öffnen").clicked()
                    {
                        actions.push(JobAction::OpenDirectory(parent.to_path_buf()));
                        ui.close();
                    }
                    if matches!(entry.status, JobStatus::Waiting | JobStatus::Running) {
                        ui.separator();
                        if ui.button("Auftragsdetails kopieren").clicked() {
                            let text = format!(
                                "{} -> {} (Spur {}, {})",
                                entry.job.input.display(),
                                entry.job.output.display(),
                                entry.job.track_ordinal + 1,
                                entry.job.track_label
                            );
                            ui.ctx().copy_text(text);
                            ui.close();
                        }
                    }
                });
                ui.add_space(6.0);
            }
        });

    for action in actions {
        match action {
            JobAction::Start => app.start_processing(),
            JobAction::TogglePause => app.toggle_pause(),
            JobAction::CancelAll => app.cancel_all_jobs(),
            JobAction::CancelJob(id) => app.cancel_job(id),
            JobAction::OpenDirectory(path) => app.open_directory(&path),
        }
    }
}

fn job_row(
    ui: &mut egui::Ui,
    entry: &JobEntry,
    run_active: bool,
    actions: &mut Vec<JobAction>,
) -> egui::Response {
    let (status_color, status_icon) = match entry.status {
        JobStatus::Waiting => (ui.visuals().weak_text_color(), "◌"),
        JobStatus::Running => (ui.visuals().hyperlink_color, "⏳"),
        JobStatus::Done => (egui::Color32::from_rgb(46, 160, 67), "✓"),
        JobStatus::Failed => (ui.visuals().error_fg_color, "⚠"),
        JobStatus::Cancelled => (ui.visuals().weak_text_color(), "⏹"),
    };
    let input_name = entry
        .job
        .input
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| entry.job.input.display().to_string());
    let output_name = entry
        .job
        .output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| entry.job.output.display().to_string());
    let cancellable = run_active
        && matches!(entry.status, JobStatus::Waiting | JobStatus::Running);

    let frame = egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 8));
    frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(status_icon).color(status_color));
                        ui.label(
                            RichText::new(format!("{} → {}", input_name, output_name)).strong(),
                        );
                        ui.label(
                            RichText::new(entry.status.label())
                                .small()
                                .color(status_color),
                        );
                    });
                    let mode_label = match entry.job.mode {
                        crate::config::OperationMode::Extract => "Extrahieren".to_owned(),
                        crate::config::OperationMode::Convert => {
                            format!("Konvertieren ({})", entry.job.format.label())
                        }
                    };
                    ui.label(
                        RichText::new(format!(
                            "Spur {} · {} · {} · {}",
                            entry.job.track_ordinal + 1,
                            entry.job.track_label,
                            entry.job.codec,
                            mode_label
                        ))
                        .small()
                        .weak(),
                    );
                    match entry.status {
                        JobStatus::Running => {
                            let percent_text = match entry.progress.percent {
                                Some(percent) => format!("{percent:.1} %"),
                                None => "Fortschritt wird ermittelt …".to_owned(),
                            };
                            let mut details = percent_text;
                            if let Some(speed) = entry.progress.speed {
                                details.push_str(&format!(" · {speed:.2}x"));
                            }
                            if let (Some(done), Some(total)) = (
                                entry.progress.out_time_seconds,
                                entry.progress.total_seconds,
                            ) {
                                details.push_str(&format!(
                                    " · {} / {}",
                                    format_duration(done),
                                    format_duration(total)
                                ));
                            }
                            ui.add_space(2.0);
                            ui.add(
                                egui::ProgressBar::new(entry.fraction())
                                    .desired_width(ui.available_width().min(520.0))
                                    .text(details),
                            );
                        }
                        JobStatus::Done => {
                            ui.add_space(2.0);
                            ui.add(
                                egui::ProgressBar::new(1.0)
                                    .desired_width(ui.available_width().min(520.0))
                                    .text("100 %"),
                            );
                            if let Some(message) = &entry.message {
                                ui.add(
                                    egui::Label::new(RichText::new(message).small().weak())
                                        .wrap(),
                                );
                            }
                        }
                        JobStatus::Failed => {
                            if let Some(message) = &entry.message {
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(message)
                                            .small()
                                            .color(ui.visuals().error_fg_color),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.label(
                                RichText::new(format!(
                                    "Ziel war: {}",
                                    entry.job.output.display()
                                ))
                                .small()
                                .weak(),
                            );
                        }
                        JobStatus::Cancelled => {
                            if let Some(message) = &entry.message {
                                ui.label(RichText::new(message).small().weak());
                            }
                        }
                        JobStatus::Waiting => {}
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if cancellable && ui.button("Abbrechen").clicked() {
                        actions.push(JobAction::CancelJob(entry.job.id));
                    }
                    if matches!(entry.status, JobStatus::Done | JobStatus::Failed)
                        && let Some(parent) = entry.job.output.parent()
                        && ui
                            .button("Ordner öffnen")
                            .on_hover_text("Zielordner im Dateimanager öffnen")
                            .clicked()
                    {
                        actions.push(JobAction::OpenDirectory(parent.to_path_buf()));
                    }
                });
            });
        })
        .response
}
