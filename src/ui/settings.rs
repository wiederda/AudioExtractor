//! Einstellungsdialoge, Ansicht „Ausgabe“, Ansicht „FFmpeg“ sowie Info-Dialoge.

use eframe::egui;
use egui::RichText;

use crate::app::events::{CheckPurpose, InstallPurpose};
use crate::app::state::{Dialog, FileStatus};
use crate::app::AudioExtractorApp;
use crate::config::{
    AppSettings, Channels, ConversionSettings, LOSSY_BITRATES, MP3_BITRATES, Mp3Settings,
    OperationMode, OutputFormat, SAMPLE_RATES, ThemeChoice, UpdateMode,
};
use crate::ffmpeg::detect::InstallOrigin;
use crate::ffmpeg::download::FfmpegProgress;
use crate::media::extract;
use crate::processing::queue;
use crate::processing::worker::format_bytes;
use crate::ui;

const OPUS_SAMPLE_RATES: [u32; 5] = [8000, 12000, 16000, 24000, 48000];

// ----------------------------------------------------------------------
// Dialogsteuerung
// ----------------------------------------------------------------------

pub fn show_dialogs(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    match app.dialog {
        Dialog::None => {}
        Dialog::About => show_about(app, ctx),
        Dialog::VersionInfo => show_version_info(app, ctx),
        Dialog::License => show_license(app, ctx),
        Dialog::ViewOptions => show_view_options(app, ctx),
        Dialog::SettingsGeneral => show_settings_general(app, ctx),
        Dialog::SettingsFormats => show_settings_formats(app, ctx),
        Dialog::SettingsUpdate => show_settings_update(app, ctx),
    }
}

fn dialog_nav(ui: &mut egui::Ui, current: Dialog) -> Option<Dialog> {
    let mut next = None;
    ui.horizontal(|ui| {
        for (dialog, label) in [
            (Dialog::SettingsGeneral, "Allgemein"),
            (Dialog::SettingsFormats, "Ausgabeformate"),
            (Dialog::SettingsUpdate, "Updateverhalten"),
        ] {
            if ui.selectable_label(current == dialog, label).clicked() && current != dialog {
                next = Some(dialog);
            }
        }
    });
    next
}

fn info_dialog_footer(
    ui: &mut egui::Ui,
    extra: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    ui.add_space(8.0);
    ui.separator();
    let mut close = false;
    ui.horizontal(|ui| {
        if ui.button("Schließen").clicked() {
            close = true;
        }
        if extra(ui) {
            close = true;
        }
    });
    close
}

// ----------------------------------------------------------------------
// Allgemeine Einstellungen
// ----------------------------------------------------------------------

fn show_settings_general(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let before = app.settings.clone();
    let mut close = false;
    let mut goto: Option<Dialog> = None;
    let max_parallel = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .clamp(1, 8)
        * 2;
    {
        let settings = &mut app.settings;
        let modal = ui::modal("ae_settings_general", ctx).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Einstellungen");
            ui.add_space(4.0);
            if let Some(next) = dialog_nav(ui, Dialog::SettingsGeneral) {
                goto = Some(next);
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(480.0)
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.strong("Darstellung");
                    ui.horizontal_wrapped(|ui| {
                        for choice in ThemeChoice::ALL {
                            ui.radio_value(&mut settings.theme, choice, choice.label());
                        }
                    });
                    ui.label(
                        RichText::new(
                            "„Systemdesign“ übernimmt die hellen oder dunklen Einstellungen des Betriebssystems.",
                        )
                        .small()
                        .weak(),
                    );

                    ui.add_space(10.0);
                    ui.strong("Verarbeitung");
                    ui.horizontal(|ui| {
                        ui.label("Gleichzeitige Aufträge:");
                        ui.add(egui::Slider::new(
                            &mut settings.max_parallel,
                            1..=max_parallel,
                        ));
                    });
                    ui.label(
                        RichText::new(
                            "Begrenzt die Anzahl gleichzeitig laufender FFmpeg-Prozesse, damit das System ressourcenschonend arbeitet. Eine niedrige Zahl ist auf schwächeren Rechnern sinnvoll.",
                        )
                        .small()
                        .weak(),
                    );

                    ui.add_space(10.0);
                    ui.strong("Ausgabeort");
                    ui.checkbox(
                        &mut settings.use_source_dir,
                        "Ausgaben im Quellordner der jeweiligen Datei ablegen",
                    );
                    if !settings.use_source_dir {
                        ui.horizontal(|ui| {
                            ui.label("Zielordner:");
                            ui.add(
                                egui::TextEdit::singleline(&mut settings.target_dir)
                                    .desired_width(360.0)
                                    .hint_text("Pfad zum Zielordner"),
                            );
                            if ui.button("Ordner wählen …").clicked()
                                && let Some(folder) = rust_core_gui::file_select::pick_folder_with_title(
                                    "Zielordner wählen",
                                )
                            {
                                settings.target_dir = folder.to_string_lossy().into_owned();
                            }
                        });
                        if settings.target_dir.trim().is_empty() {
                            ui.label(
                                RichText::new(
                                    "Ohne Zielordner kann die Verarbeitung nicht gestartet werden.",
                                )
                                .small()
                                .color(ui.visuals().warn_fg_color),
                            );
                        }
                    }

                    ui.add_space(10.0);
                    ui.strong("Dateinamen");
                    ui.horizontal(|ui| {
                        ui.label("Namensschema:");
                        ui.add(
                            egui::TextEdit::singleline(&mut settings.name_schema)
                                .desired_width(260.0),
                        );
                    });
                    ui.label(
                        RichText::new(
                            "Platzhalter: {name} (Dateiname ohne Endung), {lang} (Sprachcode), {track} (Spurnummer), {index} (Stream-Index), {codec} (Audiocodec), {title} (Titel). Beispiel: {name}_{lang}",
                        )
                        .small()
                        .weak(),
                    );
                    ui.checkbox(
                        &mut settings.overwrite_existing,
                        "Vorhandene Ausgabedateien überschreiben",
                    );
                    ui.label(
                        RichText::new(
                            "Ist die Option ausgeschaltet, wird bei Namenskonflikten automatisch ein Suffix wie _2 oder _3 angehängt – vorhandene Dateien bleiben unverändert.",
                        )
                        .small()
                        .weak(),
                    );

                    ui.add_space(10.0);
                    ui.strong("Oberfläche und Sicherheit");
                    ui.checkbox(
                        &mut settings.show_info_panel,
                        "Informationspanel rechts anzeigen",
                    );
                    ui.checkbox(
                        &mut settings.confirm_remove,
                        "Vor dem Entfernen einer Datei aus der Liste nachfragen",
                    );
                });
            info_dialog_footer(ui, |ui| {
                ui.label(
                    RichText::new("Änderungen werden automatisch gespeichert.")
                        .small()
                        .weak(),
                );
                false
            })
        });
        if modal.inner || modal.should_close() {
            close = true;
        }
    }
    if app.settings != before {
        app.mark_settings_dirty();
    }
    if let Some(next) = goto {
        app.dialog = next;
    } else if close {
        app.dialog = Dialog::None;
    }
}

// ----------------------------------------------------------------------
// Ausgabeformate
// ----------------------------------------------------------------------

fn show_settings_formats(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let before = app.settings.clone();
    let mut close = false;
    let mut goto: Option<Dialog> = None;
    {
        let settings = &mut app.settings;
        let modal = ui::modal("ae_settings_formats", ctx).show(ctx, |ui| {
            ui.set_width(660.0);
            ui.heading("Einstellungen");
            ui.add_space(4.0);
            if let Some(next) = dialog_nav(ui, Dialog::SettingsFormats) {
                goto = Some(next);
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(500.0)
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    operation_mode_ui(ui, settings);
                    ui.add_space(8.0);
                    if settings.operation_mode == OperationMode::Convert {
                        format_selector_ui(ui, settings);
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        format_settings_ui(ui, settings);
                    } else {
                        ui.label(
                            RichText::new(
                                "Beim Extrahieren wird die Audiospur unverändert kopiert (Stream Copy). Das Ausgabeformat richtet sich nach dem Codec der Spur (z. B. DTS → DTS, AC3 → AC3, AAC → AAC). Nicht unterstützte Codecs werden beim Start mit einer Meldung übersprungen.",
                            )
                            .small()
                            .weak(),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Für eine Umwandlung in MP3, FLAC, WAV, AAC, OPUS oder M4A oben „Konvertieren“ wählen.",
                            )
                            .small()
                            .weak(),
                        );
                    }
                });
            info_dialog_footer(ui, |ui| {
                ui.label(
                    RichText::new("Änderungen werden automatisch gespeichert.")
                        .small()
                        .weak(),
                );
                false
            })
        });
        if modal.inner || modal.should_close() {
            close = true;
        }
    }
    if app.settings != before {
        app.mark_settings_dirty();
    }
    if let Some(next) = goto {
        app.dialog = next;
    } else if close {
        app.dialog = Dialog::None;
    }
}

fn operation_mode_ui(ui: &mut egui::Ui, settings: &mut AppSettings) {
    ui.strong("Verfahren");
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(
            &mut settings.operation_mode,
            OperationMode::Extract,
            "Extrahieren (Stream Copy)",
        );
        ui.radio_value(
            &mut settings.operation_mode,
            OperationMode::Convert,
            "Konvertieren",
        );
    });
    ui.label(
        RichText::new(match settings.operation_mode {
            OperationMode::Extract => {
                "Die Original-Audiospur wird ohne Neukodierung in eine eigene Datei kopiert – schnell und verlustfrei."
            }
            OperationMode::Convert => {
                "Die Audiospur wird in das gewählte Zielformat umgewandelt."
            }
        })
        .small()
        .weak(),
    );
}

fn format_selector_ui(ui: &mut egui::Ui, settings: &mut AppSettings) {
    ui.strong("Zielformat");
    ui.horizontal_wrapped(|ui| {
        for format in OutputFormat::ALL {
            ui.selectable_value(&mut settings.output_format, format, format.label());
        }
    });
    ui.label(
        RichText::new(settings.output_format.description())
            .small()
            .weak(),
    );
}

fn format_settings_ui(ui: &mut egui::Ui, settings: &mut AppSettings) {
    match settings.output_format {
        OutputFormat::Mp3 => {
            ui.strong("MP3-Einstellungen");
            mp3_settings_ui(ui, &mut settings.conversion.mp3);
        }
        OutputFormat::Flac => {
            ui.strong("FLAC-Einstellungen");
            ui.horizontal(|ui| {
                ui.label("Kompressionsstufe:");
                ui.add(egui::Slider::new(
                    &mut settings.conversion.flac_compression,
                    0..=8,
                ));
            });
            ui.label(
                RichText::new("0 = schnellste Kodierung, 8 = kleinste Datei. FLAC ist verlustfrei.")
                    .small()
                    .weak(),
            );
            ui.add_space(6.0);
            generic_audio_options_ui(ui, "flac", &mut settings.conversion, &SAMPLE_RATES);
        }
        OutputFormat::Wav => {
            ui.strong("WAV-Einstellungen");
            ui.horizontal(|ui| {
                ui.label("Bit-Tiefe:");
                ui.radio_value(&mut settings.conversion.wav_bit_depth, 16, "16 Bit");
                ui.radio_value(&mut settings.conversion.wav_bit_depth, 24, "24 Bit");
            });
            ui.label(
                RichText::new("WAV ist unkomprimiert (PCM). 24 Bit ist nur mit passendem FFmpeg-Encoder verfügbar.")
                    .small()
                    .weak(),
            );
            ui.add_space(6.0);
            generic_audio_options_ui(ui, "wav", &mut settings.conversion, &SAMPLE_RATES);
        }
        OutputFormat::Aac => {
            ui.strong("AAC-Einstellungen");
            lossy_bitrate_ui(ui, "ae_aac_bitrate", &mut settings.conversion.lossy_bitrate_kbps);
            ui.add_space(6.0);
            generic_audio_options_ui(ui, "aac", &mut settings.conversion, &SAMPLE_RATES);
        }
        OutputFormat::Opus => {
            ui.strong("OPUS-Einstellungen");
            lossy_bitrate_ui(ui, "ae_opus_bitrate", &mut settings.conversion.lossy_bitrate_kbps);
            if settings.conversion.sample_rate != 0
                && !OPUS_SAMPLE_RATES.contains(&settings.conversion.sample_rate)
            {
                settings.conversion.sample_rate = 0;
            }
            ui.add_space(6.0);
            generic_audio_options_ui(ui, "opus", &mut settings.conversion, &OPUS_SAMPLE_RATES);
            ui.label(
                RichText::new(
                    "OPUS wird im Ogg-Container gespeichert und unterstützt nur 8000, 12000, 16000, 24000 und 48000 Hz.",
                )
                .small()
                .weak(),
            );
        }
        OutputFormat::M4a => {
            ui.strong("M4A-Einstellungen");
            lossy_bitrate_ui(ui, "ae_m4a_bitrate", &mut settings.conversion.lossy_bitrate_kbps);
            ui.add_space(6.0);
            generic_audio_options_ui(ui, "m4a", &mut settings.conversion, &SAMPLE_RATES);
        }
    }
}

fn mp3_settings_ui(ui: &mut egui::Ui, mp3: &mut Mp3Settings) {
    egui::Grid::new("ae_mp3_grid")
        .num_columns(2)
        .spacing([14.0, 6.0])
        .show(ui, |ui| {
            ui.label("Bitrate:");
            egui::ComboBox::from_id_salt("ae_mp3_bitrate")
                .selected_text(format!("{} kbit/s", mp3.bitrate_kbps))
                .width(160.0)
                .show_ui(ui, |ui| {
                    for bitrate in MP3_BITRATES {
                        ui.selectable_value(
                            &mut mp3.bitrate_kbps,
                            bitrate,
                            format!("{bitrate} kbit/s"),
                        );
                    }
                });
            ui.end_row();

            ui.label("Bitratenmodus:");
            ui.horizontal(|ui| {
                ui.radio_value(&mut mp3.mode, crate::config::BitrateMode::Cbr, "CBR");
                ui.radio_value(&mut mp3.mode, crate::config::BitrateMode::Vbr, "VBR");
            });
            ui.end_row();

            ui.label("VBR-Qualität:");
            if mp3.mode == crate::config::BitrateMode::Vbr {
                ui.add(egui::Slider::new(&mut mp3.vbr_quality, 0..=9));
            } else {
                ui.label(
                    RichText::new("Nur im VBR-Modus wirksam (0 = beste, 9 = kleinste Datei).")
                        .small()
                        .weak(),
                );
            }
            ui.end_row();

            ui.label("Kanäle:");
            channels_combo_ui(ui, "ae_mp3_channels", &mut mp3.channels);
            ui.end_row();

            ui.label("Abtastrate:");
            sample_rate_combo_ui(ui, "ae_mp3_rate", &mut mp3.sample_rate, &SAMPLE_RATES);
            ui.end_row();

            ui.label("Metadaten:");
            ui.checkbox(&mut mp3.copy_metadata, "Aus der Quelldatei übernehmen");
            ui.end_row();
        });
    ui.label(
        RichText::new(
            "Standard sind 192 kbit/s im CBR-Modus. Für die Kodierung wird bevorzugt der LAME-Encoder (libmp3lame) verwendet, sofern die FFmpeg-Installation ihn enthält.",
        )
        .small()
        .weak(),
    );
    ui.add_space(6.0);
    ui.strong("ID3-Metadaten");
    ui.label(
        RichText::new(
            "Eigene Angaben werden in die MP3-Datei geschrieben und haben Vorrang vor übernommenen Werten. Leere Felder werden nicht gesetzt.",
        )
        .small()
        .weak(),
    );
    egui::Grid::new("ae_mp3_metadata_grid")
        .num_columns(2)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            metadata_field_ui(ui, "Titel:", &mut mp3.title);
            metadata_field_ui(ui, "Interpret:", &mut mp3.artist);
            metadata_field_ui(ui, "Album:", &mut mp3.album);
            metadata_field_ui(ui, "Jahr:", &mut mp3.year);
            metadata_field_ui(ui, "Titelnummer:", &mut mp3.track);
            metadata_field_ui(ui, "Genre:", &mut mp3.genre);
            metadata_field_ui(ui, "Kommentar:", &mut mp3.comment);
        });
}

fn metadata_field_ui(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(300.0));
    ui.end_row();
}

fn channels_combo_ui(ui: &mut egui::Ui, id: &str, channels: &mut Channels) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(channels.label())
        .width(160.0)
        .show_ui(ui, |ui| {
            for choice in Channels::ALL {
                ui.selectable_value(channels, choice, choice.label());
            }
        });
}

fn sample_rate_combo_ui(ui: &mut egui::Ui, id: &str, sample_rate: &mut u32, rates: &[u32]) {
    let label = if *sample_rate == 0 {
        "Quelle beibehalten".to_owned()
    } else {
        format!("{sample_rate} Hz")
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .width(180.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(sample_rate, 0, "Quelle beibehalten");
            for rate in rates {
                ui.selectable_value(sample_rate, *rate, format!("{rate} Hz"));
            }
        });
}

fn lossy_bitrate_ui(ui: &mut egui::Ui, id: &str, bitrate: &mut u32) {
    ui.horizontal(|ui| {
        ui.label("Bitrate:");
        egui::ComboBox::from_id_salt(id)
            .selected_text(format!("{bitrate} kbit/s"))
            .width(160.0)
            .show_ui(ui, |ui| {
                for choice in LOSSY_BITRATES {
                    ui.selectable_value(bitrate, choice, format!("{choice} kbit/s"));
                }
            });
    });
}

fn generic_audio_options_ui(
    ui: &mut egui::Ui,
    id: &str,
    conversion: &mut ConversionSettings,
    rates: &[u32],
) {
    egui::Grid::new(format!("ae_generic_grid_{id}"))
        .num_columns(2)
        .spacing([14.0, 6.0])
        .show(ui, |ui| {
            ui.label("Kanäle:");
            channels_combo_ui(ui, &format!("ae_generic_channels_{id}"), &mut conversion.channels);
            ui.end_row();

            ui.label("Abtastrate:");
            sample_rate_combo_ui(
                ui,
                &format!("ae_generic_rate_{id}"),
                &mut conversion.sample_rate,
                rates,
            );
            ui.end_row();

            ui.label("Metadaten:");
            ui.checkbox(&mut conversion.copy_metadata, "Aus der Quelldatei übernehmen");
            ui.end_row();
        });
}

// ----------------------------------------------------------------------
// Updateverhalten
// ----------------------------------------------------------------------

fn show_settings_update(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let before = app.settings.clone();
    let mut close = false;
    let mut goto: Option<Dialog> = None;
    let mut open_ffmpeg = false;
    {
        let settings = &mut app.settings;
        let modal = ui::modal("ae_settings_update", ctx).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Einstellungen");
            ui.add_space(4.0);
            if let Some(next) = dialog_nav(ui, Dialog::SettingsUpdate) {
                goto = Some(next);
            }
            ui.separator();
            ui.add_space(8.0);
            ui.strong("Updateverhalten beim Beenden");
            for mode in UpdateMode::ALL {
                ui.radio_value(&mut settings.update_mode, mode, mode.label());
                ui.label(
                    RichText::new(mode.description())
                        .small()
                        .weak(),
                );
                ui.add_space(4.0);
            }
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Die Updateprüfung läuft ausschließlich beim Beenden und niemals während einer laufenden Verarbeitung. Sie fragt nur die festgelegte GitHub-Quelle ab (FFmpeg-Builds für Windows/Linux, shaka-project/static-ffmpeg-binaries für macOS). Automatisch installiert werden nur Updates der von AudioExtractor verwalteten FFmpeg-Installation im Benutzerverzeichnis; andere Installationen werden nie verändert. Schlägt eine Installation fehl, bleibt die bisherige Installation erhalten.",
                )
                .small()
                .weak(),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Manuelle Updateprüfung:");
                if ui.button("FFmpeg-Verwaltung öffnen").clicked() {
                    open_ffmpeg = true;
                }
                ui.label(
                    RichText::new("Dort kann jederzeit nach Updates gesucht und eine Installation gestartet werden.")
                        .small()
                        .weak(),
                );
            });
            info_dialog_footer(ui, |ui| {
                ui.label(
                    RichText::new("Änderungen werden automatisch gespeichert.")
                        .small()
                        .weak(),
                );
                false
            })
        });
        if modal.inner || modal.should_close() {
            close = true;
        }
    }
    if app.settings != before {
        app.mark_settings_dirty();
    }
    if open_ffmpeg {
        app.dialog = Dialog::None;
        app.active_view = crate::app::state::NavView::Ffmpeg;
    } else if let Some(next) = goto {
        app.dialog = next;
    } else if close {
        app.dialog = Dialog::None;
    }
}

// ----------------------------------------------------------------------
// Ansichtsoptionen
// ----------------------------------------------------------------------

fn show_view_options(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let before = app.settings.clone();
    let mut close = false;
    {
        let settings = &mut app.settings;
        let modal = ui::modal("ae_view_options", ctx).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("Ansichtsoptionen");
            ui.add_space(8.0);
            ui.strong("Farbschema");
            ui.horizontal_wrapped(|ui| {
                for choice in ThemeChoice::ALL {
                    ui.radio_value(&mut settings.theme, choice, choice.label());
                }
            });
            ui.add_space(10.0);
            ui.strong("Panels und Hinweise");
            ui.checkbox(
                &mut settings.show_info_panel,
                "Informationspanel rechts anzeigen",
            );
            ui.checkbox(
                &mut settings.confirm_remove,
                "Vor dem Entfernen von Dateien nachfragen",
            );
            ui.add_space(10.0);
            ui.strong("Fenster");
            ui.label(
                RichText::new(format!(
                    "Gespeicherte Größe: {:.0} × {:.0} Pixel",
                    settings.window.width, settings.window.height
                ))
                .small()
                .weak(),
            );
            if (settings.window.x.is_some() || settings.window.y.is_some())
                && ui.button("Gespeicherte Fensterposition zurücksetzen").clicked()
            {
                settings.window.x = None;
                settings.window.y = None;
            }
            ui.add_space(8.0);
            info_dialog_footer(ui, |_ui| false)
        });
        if modal.inner || modal.should_close() {
            close = true;
        }
    }
    if app.settings != before {
        app.mark_settings_dirty();
    }
    if close {
        app.dialog = Dialog::None;
    }
}

// ----------------------------------------------------------------------
// Info-Dialoge
// ----------------------------------------------------------------------

fn show_about(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let mut close = false;
    let modal = ui::modal("ae_about", ctx).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading("AudioExtractor");
        ui.label(
            RichText::new(format!(
                "Version {} · Programmiert in Rust mit egui/eframe",
                env!("CARGO_PKG_VERSION")
            ))
            .weak(),
        );
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                "AudioExtractor extrahiert Audiospuren aus Videodateien (z. B. MP4, MKV, AVI, MOV) oder konvertiert sie in MP3, FLAC, WAV, AAC, OPUS oder M4A.",
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.label("Funktionen:");
        for item in [
            "Automatische Analyse aller Audiospuren mit ffprobe (Sprache, Codec, Kanäle, Dauer, Metadaten)",
            "Mehrere Dateien gleichzeitig, Drag & Drop und Ordnerimport",
            "Auswahl beliebig vieler Spuren und Übertragung der Auswahl auf andere Dateien",
            "Stapelverarbeitung mit begrenzter Parallelität, Fortschritt und Abbruchmöglichkeit",
            "Sitzungen speichern und wiederherstellen, Einstellungen im Benutzerverzeichnis",
            "FFmpeg-Erkennung, Download aus festgelegter Quelle mit Prüfsumme und Updateprüfung beim Beenden",
        ] {
            ui.label(format!("• {item}"));
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "FFmpeg und ffprobe sind eigenständige Programme Dritter (GPL). AudioExtractor arbeitet vollständig lokal, ohne Cloud, Telemetrie oder Hintergrunddienste.",
            )
            .small()
            .weak(),
        );
        info_dialog_footer(ui, |_ui| false)
    });
    if modal.inner {
        close = true;
    }
    if modal.should_close() {
        close = true;
    }
    if close {
        app.dialog = Dialog::None;
    }
}

fn show_version_info(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let mut close = false;
    let system = rust_core_platform::system_info::get_system_info();
    let modal = ui::modal("ae_version_info", ctx).show(ctx, |ui| {
        ui.set_width(640.0);
        ui.heading("Version und Systeminformationen");
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .max_height(480.0)
            .show(ui, |ui| {
                ui.strong("Programm");
                egui::Grid::new("ae_version_app")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Name:");
                        ui.label("AudioExtractor");
                        ui.end_row();
                        ui.label("Version:");
                        ui.label(env!("CARGO_PKG_VERSION"));
                        ui.end_row();
                        ui.label("Oberfläche:");
                        ui.label("egui / eframe");
                        ui.end_row();
                        ui.label("Zielplattform:");
                        ui.label(crate::ffmpeg::detect::current_platform_label());
                        ui.end_row();
                    });

                ui.add_space(8.0);
                ui.strong("System");
                egui::Grid::new("ae_version_system")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Betriebssystem:");
                        ui.label(system.os);
                        ui.end_row();
                        ui.label("Architektur:");
                        ui.label(system.arch);
                        ui.end_row();
                        ui.label("Plattform:");
                        ui.label(system.platform);
                        ui.end_row();
                        ui.label("Rechnername:");
                        ui.label(&system.hostname);
                        ui.end_row();
                        ui.label("Logische Prozessoren:");
                        ui.label(system.cpu_count.to_string());
                        ui.end_row();
                        ui.label("Arbeitsspeicher:");
                        ui.label(format!("{} MiB", system.memory_total));
                        ui.end_row();
                    });

                ui.add_space(8.0);
                ui.strong("Dateien und Verzeichnisse");
                egui::Grid::new("ae_version_paths")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Konfiguration:");
                        ui.add(egui::Label::new(app.paths.config_file.display().to_string()).wrap());
                        ui.end_row();
                        ui.label("Sitzung:");
                        ui.add(egui::Label::new(app.paths.session_file.display().to_string()).wrap());
                        ui.end_row();
                        ui.label("Datenverzeichnis:");
                        ui.add(egui::Label::new(app.paths.data_dir.display().to_string()).wrap());
                        ui.end_row();
                        ui.label("Protokoll:");
                        ui.add(egui::Label::new(app.paths.log_file.display().to_string()).wrap());
                        ui.end_row();
                    });

                ui.add_space(8.0);
                ui.strong("FFmpeg");
                match &app.ffmpeg.environment.active {
                    Some(installation) => {
                        egui::Grid::new("ae_version_ffmpeg")
                            .num_columns(2)
                            .spacing([16.0, 4.0])
                            .show(ui, |ui| {
                                ui.label("Version:");
                                ui.label(installation.version.display());
                                ui.end_row();
                                ui.label("Herkunft:");
                                ui.label(installation.origin.label());
                                ui.end_row();
                                ui.label("ffmpeg:");
                                ui.add(
                                    egui::Label::new(installation.ffmpeg.display().to_string())
                                        .wrap(),
                                );
                                ui.end_row();
                                ui.label("ffprobe:");
                                ui.add(
                                    egui::Label::new(installation.ffprobe.display().to_string())
                                        .wrap(),
                                );
                                ui.end_row();
                                ui.label("Versionszeile:");
                                ui.add(
                                    egui::Label::new(&installation.version_line).wrap(),
                                );
                                ui.end_row();
                                let capabilities = installation.capabilities;
                                ui.label("Encoder:");
                                ui.label(format!(
                                    "MP3/LAME: {}, MP3/Shine: {}, AAC: {}, FLAC: {}, Opus: {}, PCM 16 Bit: {}, PCM 24 Bit: {}",
                                    yes_no(capabilities.has_libmp3lame),
                                    yes_no(capabilities.has_libshine),
                                    yes_no(capabilities.has_aac),
                                    yes_no(capabilities.has_flac),
                                    yes_no(capabilities.has_libopus),
                                    yes_no(capabilities.has_pcm_s16le),
                                    yes_no(capabilities.has_pcm_s24le),
                                ));
                                ui.end_row();
                            });
                    }
                    None => {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "Keine funktionierende FFmpeg-Installation gefunden.",
                        );
                    }
                }
                match &app.ffmpeg.environment.record {
                    Some(record) => {
                        ui.add_space(4.0);
                        ui.label(format!(
                            "Verwaltete Installation: {} (Release {}, installiert am {})",
                            record.version_label, record.release_tag, record.installed_at
                        ));
                    }
                    None => {
                        ui.add_space(4.0);
                        ui.label("Verwaltete Installation: nicht registriert");
                    }
                }
                ui.add_space(8.0);
                let mut copy = false;
                if ui.button("Informationen in die Zwischenablage kopieren").clicked() {
                    copy = true;
                }
                if copy {
                    let text = format!(
                        "AudioExtractor {}\negui/eframe\nZielplattform: {}\nSystem: {} {} ({})\nProzessoren: {}\nSpeicher: {} MiB\nFFmpeg: {}\nHerkunft: {}\nKonfiguration: {}\nSitzung: {}\nDatenverzeichnis: {}\nProtokoll: {}",
                        env!("CARGO_PKG_VERSION"),
                        crate::ffmpeg::detect::current_platform_label(),
                        system.os,
                        system.arch,
                        system.platform,
                        system.cpu_count,
                        system.memory_total,
                        app.ffmpeg
                            .environment
                            .active
                            .as_ref()
                            .map(|installation| installation.version.display())
                            .unwrap_or_else(|| "nicht gefunden".to_owned()),
                        app.ffmpeg
                            .environment
                            .active
                            .as_ref()
                            .map(|installation| installation.origin.label())
                            .unwrap_or("–"),
                        app.paths.config_file.display(),
                        app.paths.session_file.display(),
                        app.paths.data_dir.display(),
                        app.paths.log_file.display(),
                    );
                    ui.ctx().copy_text(text);
                    close = false;
                }
            });
        info_dialog_footer(ui, |_ui| false)
    });
    if modal.inner || modal.should_close() {
        close = true;
    }
    if close {
        app.dialog = Dialog::None;
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "ja" } else { "nein" }
}

fn show_license(app: &mut AudioExtractorApp, ctx: &egui::Context) {
    let mut close = false;
    let mut link_result: Option<Result<(), String>> = None;
    let modal = ui::modal("ae_license", ctx).show(ctx, |ui| {
        ui.set_width(600.0);
        ui.heading("Lizenzinformationen");
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                ui.strong("AudioExtractor");
                ui.add(
                    egui::Label::new(
                        "AudioExtractor ist eine lokale Desktop-Anwendung zur Extraktion und Konvertierung von Audiospuren. Die Nutzung und Weitergabe der Anwendung richten sich nach den Bedingungen des bereitstellenden Projekts. Die Anwendung wird ohne Gewährleistung bereitgestellt.",
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.strong("Verwendete Open-Source-Bibliotheken");
                ui.add(
                    egui::Label::new(
                        "AudioExtractor verwendet zahlreiche Open-Source-Bibliotheken, insbesondere egui/eframe (MIT/Apache-2.0), Serde, Tokio, Symphonia und weitere. Die zugehörigen Lizenztexte sind in den Paketquellen der jeweiligen Bibliotheken enthalten.",
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.strong("FFmpeg und ffprobe");
                ui.add(
                    egui::Label::new(
                        "FFmpeg und ffprobe sind eigenständige Programme Dritter und werden nicht in AudioExtractor eingebettet, sondern als ausführbare Dateien aufgerufen. Die für Windows und Linux verwendeten Builds stammen von FFmpeg-Builds/FFmpeg-Builds (GPL-Builds), für macOS von shaka-project/static-ffmpeg-binaries. FFmpeg ist unter der GNU General Public License (GPL) lizenziert; je nach Build können weitere Lizenzen gelten. Der Quellcode von FFmpeg ist unter https://ffmpeg.org und https://github.com/FFmpeg/FFmpeg verfügbar.",
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("FFmpeg-Lizenzinformationen öffnen").clicked() {
                        link_result = Some(
                            rust_core_platform::os_functions::open_url("https://ffmpeg.org/legal.html")
                                .map_err(|error| error.to_string()),
                        );
                    }
                    if ui.button("FFmpeg-Quellcode öffnen").clicked() {
                        link_result = Some(
                            rust_core_platform::os_functions::open_url(
                                "https://github.com/FFmpeg/FFmpeg",
                            )
                            .map_err(|error| error.to_string()),
                        );
                    }
                });
                if let Some(Err(error)) = &link_result {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("Link konnte nicht geöffnet werden: {error}"),
                    );
                }
            });
        info_dialog_footer(ui, |_ui| false)
    });
    if modal.inner || modal.should_close() {
        close = true;
    }
    if close {
        app.dialog = Dialog::None;
    }
}

// ----------------------------------------------------------------------
// Ansicht „Ausgabe“ (zentraler Arbeitsbereich)
// ----------------------------------------------------------------------

pub fn show_output_view(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.heading("Ausgabe");
    ui.label(
        RichText::new(
            "Verfahren, Zielformat, Ausgabeort und Dateinamen festlegen. Die Einstellungen gelten für alle Dateien der Liste.",
        )
        .small()
        .weak(),
    );
    ui.add_space(6.0);

    let preview: Option<(String, String, String)> = app
        .files
        .iter()
        .find(|file| file.status == FileStatus::Ready && file.selected_count() > 0)
        .and_then(|file| {
            let track = file.tracks().iter().find(|track| track.selected)?;
            let directory = queue::target_directory(&app.settings, &file.path);
            let (extension, _) = extract::resolve_output_target(
                app.settings.operation_mode,
                app.settings.output_format,
                &track.codec,
            );
            let stem = queue::render_output_stem(&app.settings.name_schema, &file.path, track);
            Some((
                file.file_name(),
                directory.display().to_string(),
                format!("{stem}.{extension}"),
            ))
        });

    let before = app.settings.clone();
    let mut open_formats_dialog = false;
    {
        let settings = &mut app.settings;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        operation_mode_ui(ui, settings);
                        ui.add_space(8.0);
                        if settings.operation_mode == OperationMode::Convert {
                            format_selector_ui(ui, settings);
                            ui.add_space(8.0);
                            format_settings_ui(ui, settings);
                        } else {
                            ui.label(
                                RichText::new(
                                    "Extrahieren (Stream Copy): Die Original-Audiospur wird ohne Neukodierung in eine eigene Datei kopiert – z. B. DTS → DTS, AC3 → AC3, AAC → AAC. Das Format ergibt sich aus dem Codec der Spur.",
                                )
                                .small()
                                .weak(),
                            );
                        }
                    });

                ui.add_space(10.0);
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.strong("Ausgabeort und Dateinamen");
                        ui.add_space(4.0);
                        ui.checkbox(
                            &mut settings.use_source_dir,
                            "Im Quellordner der jeweiligen Datei ablegen",
                        );
                        if !settings.use_source_dir {
                            ui.horizontal(|ui| {
                                ui.label("Zielordner:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut settings.target_dir)
                                        .desired_width(360.0)
                                        .hint_text("Pfad zum Zielordner"),
                                );
                                if ui.button("Ordner wählen …").clicked()
                                    && let Some(folder) =
                                        rust_core_gui::file_select::pick_folder_with_title(
                                            "Zielordner wählen",
                                        )
                                {
                                    settings.target_dir = folder.to_string_lossy().into_owned();
                                }
                            });
                            if settings.target_dir.trim().is_empty() {
                                ui.label(
                                    RichText::new(
                                        "Bitte einen Zielordner festlegen oder „Im Quellordner …“ aktivieren.",
                                    )
                                    .small()
                                    .color(ui.visuals().warn_fg_color),
                                );
                            }
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Namensschema:");
                            ui.add(
                                egui::TextEdit::singleline(&mut settings.name_schema)
                                    .desired_width(260.0),
                            );
                        });
                        ui.label(
                            RichText::new(
                                "Platzhalter: {name}, {lang}, {track}, {index}, {codec}, {title}",
                            )
                            .small()
                            .weak(),
                        );
                        ui.checkbox(
                            &mut settings.overwrite_existing,
                            "Vorhandene Ausgabedateien überschreiben",
                        );
                        if !settings.overwrite_existing {
                            ui.label(
                                RichText::new(
                                    "Vorhandene Dateien werden nicht überschrieben; bei Namenskonflikten wird _2, _3 usw. angehängt.",
                                )
                                .small()
                                .weak(),
                            );
                        }
                    });

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Alle Ausgabe-Einstellungen …").clicked() {
                        open_formats_dialog = true;
                    }
                    if settings.max_parallel != before.max_parallel {
                        // Hinweis wird erst nach dem Speichern wirksam; nichts zu tun.
                    }
                });
                ui.label(
                    RichText::new(format!(
                        "Gleichzeitige Aufträge: {} (änderbar in den allgemeinen Einstellungen)",
                        settings.max_parallel
                    ))
                    .small()
                    .weak(),
                );

                if let Some((file_name, directory, output_name)) = &preview {
                    ui.add_space(10.0);
                    ui.strong("Vorschau für die erste ausgewählte Datei");
                    egui::Frame::new()
                        .fill(ui.visuals().faint_bg_color)
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(format!("Quelle: {file_name}"));
                            ui.label(format!("Zielordner: {directory}"));
                            ui.label(format!("Beispielausgabe: {output_name}"));
                            ui.label(
                                RichText::new(
                                    "Jede ausgewählte Audiospur ergibt eine eigene Datei; der Platzhalter {lang} wird je Spur mit dem Sprachcode gefüllt.",
                                )
                                .small()
                                .weak(),
                            );
                        });
                }
            });
    }
    if app.settings != before {
        app.mark_settings_dirty();
    }
    if open_formats_dialog {
        app.dialog = Dialog::SettingsFormats;
    }
}

// ----------------------------------------------------------------------
// Ansicht „FFmpeg“ (zentraler Arbeitsbereich)
// ----------------------------------------------------------------------

fn ffmpeg_progress_ui(ui: &mut egui::Ui, update: &FfmpegProgress) {
    ui.label(RichText::new(update.stage.label()).strong());
    ui.add(
        egui::ProgressBar::new(update.fraction)
            .desired_width(ui.available_width().min(560.0))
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

pub fn show_ffmpeg_view(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    let environment = app.ffmpeg.environment.clone();
    let checking = app.ffmpeg.checking;
    let installing = app.ffmpeg.installing;
    let check_result = app.ffmpeg.check_result.clone();
    let install_progress = app.ffmpeg.install_progress.clone();
    let install_result = app.ffmpeg.install_result.clone();
    let can_install = app.can_install_ffmpeg();
    let install_reason = app.install_disabled_reason();
    let mut do_check = false;
    let mut do_install = false;

    ui.add_space(4.0);
    ui.heading("FFmpeg-Verwaltung");
    ui.label(
        RichText::new(
            "AudioExtractor verwendet FFmpeg zum Analysieren und Verarbeiten der Audiodaten. Hier siehst du die aktive Installation und kannst eine geprüfte Version aus der festgelegten Quelle installieren oder aktualisieren.",
        )
        .small()
        .weak(),
    );
    ui.add_space(6.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Aktive Installation
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong("Aktive Installation");
                    match &environment.active {
                        Some(installation) => {
                            ui.add_space(4.0);
                            egui::Grid::new("ae_ffmpeg_active_grid")
                                .num_columns(2)
                                .spacing([16.0, 4.0])
                                .show(ui, |ui| {
                                    ui.label("Version:");
                                    ui.label(installation.version.display());
                                    ui.end_row();
                                    ui.label("Herkunft:");
                                    ui.label(format!(
                                        "{} – {}",
                                        installation.origin.label(),
                                        installation.origin.description()
                                    ));
                                    ui.end_row();
                                    ui.label("ffmpeg:");
                                    ui.add(
                                        egui::Label::new(
                                            installation.ffmpeg.display().to_string(),
                                        )
                                        .wrap(),
                                    );
                                    ui.end_row();
                                    ui.label("ffprobe:");
                                    ui.add(
                                        egui::Label::new(
                                            installation.ffprobe.display().to_string(),
                                        )
                                        .wrap(),
                                    );
                                    ui.end_row();
                                    let capabilities = installation.capabilities;
                                    ui.label("Encoder:");
                                    ui.label(format!(
                                        "MP3/LAME {}, MP3/Shine {}, AAC {}, FLAC {}, Opus {}, PCM 16 Bit {}, PCM 24 Bit {}",
                                        yes_no(capabilities.has_libmp3lame),
                                        yes_no(capabilities.has_libshine),
                                        yes_no(capabilities.has_aac),
                                        yes_no(capabilities.has_flac),
                                        yes_no(capabilities.has_libopus),
                                        yes_no(capabilities.has_pcm_s16le),
                                        yes_no(capabilities.has_pcm_s24le),
                                    ));
                                    ui.end_row();
                                });
                        }
                        None => {
                            ui.add_space(4.0);
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                "Es wurde keine funktionierende FFmpeg-Installation gefunden.",
                            );
                            ui.add(
                                egui::Label::new(
                                    "Gesucht wird in dieser Reihenfolge: Programmverzeichnis, Umgebungsvariable FFMPEG_PATH, Systempfad (PATH) und verwaltete Installation im Benutzerverzeichnis. Über die Schaltfläche unten kann FFmpeg ohne Administratorrechte heruntergeladen und installiert werden.",
                                )
                                .wrap(),
                            );
                        }
                    }
                });

            ui.add_space(8.0);

            // Verwaltete Installation
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong("Verwaltete Installation");
                    match &environment.record {
                        Some(record) => {
                            ui.label(format!(
                                "Version {} aus Release {} (installiert am {})",
                                record.version_label, record.release_tag, record.installed_at
                            ));
                            ui.label(
                                RichText::new(&record.version_output)
                                    .small()
                                    .weak(),
                            );
                            ui.label(
                                RichText::new(format!("Quelle: {}", record.source_id))
                                    .small()
                                    .weak(),
                            );
                        }
                        None if environment.managed_present => {
                            ui.label(
                                "Im Datenverzeichnis befindet sich eine verwaltete Installation, die nicht registriert ist. Eine erneute Installation ersetzt sie.",
                            );
                        }
                        None => {
                            ui.label("Es ist keine verwaltete FFmpeg-Installation registriert.");
                        }
                    }
                    ui.label(
                        RichText::new(
                            "Nur die verwaltete Installation im Benutzerverzeichnis wird von AudioExtractor automatisch aktualisiert. Andere gefundene Installationen (Programmordner, FFMPEG_PATH, PATH) werden nie verändert. Da diese Vorrang haben, wird eine verwaltete Installation nur verwendet, wenn keine andere gefunden wird.",
                        )
                        .small()
                        .weak(),
                    );
                });

            ui.add_space(8.0);

            // Updateprüfung und Installation
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong("Updateprüfung und Installation");
                    ui.label(
                        RichText::new(format!(
                            "Zielplattform: {} · Festgelegte Quellen: FFmpeg-Builds/FFmpeg-Builds (Windows/Linux) und shaka-project/static-ffmpeg-binaries (macOS).",
                            crate::ffmpeg::detect::current_platform_label()
                        ))
                        .small()
                        .weak(),
                    );
                    ui.add_space(6.0);

                    let managed_or_none = environment
                        .active
                        .as_ref()
                        .is_none_or(|installation| installation.origin == InstallOrigin::Managed);

                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !checking && !installing,
                                egui::Button::new("🔍 Nach Updates suchen"),
                            )
                            .on_hover_text(
                                "Prüft die festgelegte GitHub-Quelle auf eine neuere FFmpeg-Version",
                            )
                            .clicked()
                        {
                            do_check = true;
                        }
                        if managed_or_none {
                            let label = if let Some(Ok(check)) = &check_result {
                                if check.update_available && check.auto_installable {
                                    check.action_label()
                                } else if environment.active.is_none() {
                                    "⬇ FFmpeg herunterladen und installieren"
                                } else {
                                    "⬇ FFmpeg aktualisieren"
                                }
                            } else if environment.active.is_none() {
                                "⬇ FFmpeg herunterladen und installieren"
                            } else {
                                "⬇ FFmpeg aktualisieren"
                            };
                            let enabled = can_install && !installing;
                            let reason = if installing {
                                "Eine Installation läuft bereits.".to_owned()
                            } else {
                                install_reason.clone()
                            };
                            if ui
                                .add_enabled(enabled, egui::Button::new(label))
                                .on_disabled_hover_text(reason)
                                .on_hover_text(
                                    "Lädt die neueste Version aus der festgelegten Quelle, prüft die SHA-256-Prüfsumme, entpackt sie, testet sie und aktiviert sie erst danach.",
                                )
                                .clicked()
                            {
                                do_install = true;
                            }
                        } else {
                            ui.label(
                                RichText::new(
                                    "Automatische Installation ist nicht verfügbar, solange eine andere FFmpeg-Installation Vorrang hat.",
                                )
                                .small()
                                .weak(),
                            );
                        }
                    });

                    if checking {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Es wird nach FFmpeg-Updates gesucht …");
                        });
                    }

                    if let Some(result) = &check_result {
                        ui.add_space(8.0);
                        match result {
                            Ok(check) => {
                                ui.separator();
                                ui.add_space(4.0);
                                if check.update_available && check.auto_installable {
                                    ui.label(
                                        RichText::new("Update verfügbar").strong(),
                                    );
                                } else if check.update_available {
                                    ui.label(RichText::new("Neuere Version verfügbar").strong());
                                } else {
                                    ui.label(RichText::new("Prüfergebnis").strong());
                                }
                                ui.add(egui::Label::new(&check.summary).wrap());
                                ui.add_space(4.0);
                                egui::Grid::new("ae_ffmpeg_check_grid")
                                    .num_columns(2)
                                    .spacing([16.0, 4.0])
                                    .show(ui, |ui| {
                                        ui.label("Verfügbare Version:");
                                        ui.label(&check.plan.version_label);
                                        ui.end_row();
                                        ui.label("Release:");
                                        ui.label(&check.plan.release_label);
                                        ui.end_row();
                                        ui.label("Quelle:");
                                        ui.label(check.plan.target.source_label());
                                        ui.end_row();
                                        ui.label("Dateien:");
                                        ui.label(check.plan.artifact_names());
                                        ui.end_row();
                                        ui.label("Downloadgröße:");
                                        ui.label(format_bytes(check.plan.total_bytes));
                                        ui.end_row();
                                        ui.label("Prüfsumme:");
                                        ui.label(
                                            RichText::new(format!(
                                                "SHA-256 {}…",
                                                &check.plan.fingerprint[..check.plan.fingerprint.len().min(16)]
                                            ))
                                            .small(),
                                        );
                                        ui.end_row();
                                    });
                                if check.update_available && check.auto_installable {
                                    ui.add_space(4.0);
                                    let mut start_here = false;
                                    let enabled = can_install && !installing;
                                    if ui
                                        .add_enabled(
                                            enabled,
                                            egui::Button::new(format!("⬇ {}", check.action_label())),
                                        )
                                        .on_disabled_hover_text(if installing {
                                            "Eine Installation läuft bereits.".to_owned()
                                        } else {
                                            install_reason.clone()
                                        })
                                        .clicked()
                                    {
                                        start_here = true;
                                    }
                                    if start_here {
                                        do_install = true;
                                    }
                                } else if check.update_available && !check.auto_installable {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(
                                            "Diese Installation wird nicht automatisch verändert. Automatische Updates sind nur für die von AudioExtractor verwaltete Installation möglich.",
                                        )
                                        .small()
                                        .weak(),
                                    );
                                }
                            }
                            Err(error) => {
                                ui.colored_label(
                                    ui.visuals().error_fg_color,
                                    format!("Updateprüfung fehlgeschlagen: {error}"),
                                );
                                ui.label(
                                    "Die vorhandene FFmpeg-Installation bleibt unverändert nutzbar.",
                                );
                            }
                        }
                    }

                    if installing {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.strong("Installation läuft …");
                        });
                        match &install_progress {
                            Some(update) => ffmpeg_progress_ui(ui, update),
                            None => {
                                ui.label(
                                    "Neuestes Release wird ermittelt und der Download vorbereitet …",
                                );
                            }
                        }
                        ui.label(
                            RichText::new(
                                "Bitte das Programm während der Installation nicht beenden. Die bisherige Installation bleibt bei einem Fehler erhalten.",
                            )
                            .small()
                            .weak(),
                        );
                    }

                    if let Some(result) = &install_result {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                        match result {
                            Ok(record) => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(46, 160, 67),
                                    format!(
                                        "FFmpeg {} wurde erfolgreich installiert und geprüft.",
                                        record.version_label
                                    ),
                                );
                                ui.label(
                                    RichText::new(&record.version_output)
                                        .small()
                                        .weak(),
                                );
                                if let Some(active) = &app.ffmpeg.environment.active
                                    && active.origin != InstallOrigin::Managed
                                {
                                    ui.label(
                                        RichText::new(format!(
                                            "Hinweis: Da eine andere Installation Vorrang hat ({}), wird weiterhin diese verwendet.",
                                            active.origin.label()
                                        ))
                                        .small(),
                                    );
                                }
                            }
                            Err(error) => {
                                ui.colored_label(
                                    ui.visuals().error_fg_color,
                                    format!("FFmpeg-Installation fehlgeschlagen: {error}"),
                                );
                                ui.label(
                                    "Die bisherige FFmpeg-Installation (falls vorhanden) bleibt unverändert erhalten.",
                                );
                            }
                        }
                    }

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Sicherheit: Es werden ausschließlich die festgelegten Quellen verwendet. Die heruntergeladenen Dateien werden gegen die von GitHub gemeldete SHA-256-Prüfsumme verifiziert, in einem temporären Staging-Ordner entpackt, mit „ffmpeg -version“ und „ffprobe -version“ getestet und erst dann durch die neue Installation ersetzt. Bei einem Fehler wird die bisherige Installation wiederhergestellt. Es werden keine Administratorrechte benötigt.",
                        )
                        .small()
                        .weak(),
                    );
                });

            ui.add_space(8.0);
            ui.label(
                RichText::new(
                    "Die Updateprüfung beim Beenden lässt sich unter „Einstellungen → Updateverhalten“ ein- und ausschalten.",
                )
                .small()
                .weak(),
            );
        });

    if do_check {
        app.start_update_check(CheckPurpose::Settings);
    }
    if do_install {
        app.start_install(InstallPurpose::Settings);
    }
}
