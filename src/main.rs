#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use audioextractor::config::{AppPaths, AppSettings};
use audioextractor::ui::main_window;

fn main() {
    let paths = AppPaths::resolve();
    let _ = std::fs::create_dir_all(&paths.data_dir);
    let _ = rust_core_logging::file::init_file_logger(&paths.log_file.to_string_lossy());
    rust_core_logging::levels::info(&format!(
        "AudioExtractor {} startet (Konfiguration: {})",
        env!("CARGO_PKG_VERSION"),
        paths.config_file.display()
    ));

    let (settings, load_error) = AppSettings::load(&paths.config_file);
    let startup_message = load_error.map(|error| ("Einstellungen konnten nicht geladen werden".to_owned(), error));

    match main_window::run_native(paths.clone(), settings, startup_message) {
        Ok(()) => {
            rust_core_logging::levels::info("AudioExtractor wurde beendet.");
        }
        Err(error) => {
            let message = format!("AudioExtractor konnte nicht gestartet werden: {error}");
            rust_core_logging::levels::error(&message);
            eprintln!("{message}");
            // Zusätzlich eine kleine Fehlerdatei im Datenverzeichnis ablegen,
            // damit der Fehler auch bei einem GUI-Start ohne Konsole nachvollziehbar ist.
            let _ = std::fs::write(
                paths.data_dir.join("startup-error.txt"),
                format!(
                    "{}\n{}\n",
                    rust_core_logging::timestamps::now_iso(),
                    message
                ),
            );
        }
    }
}
