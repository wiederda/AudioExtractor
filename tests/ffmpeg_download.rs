//! Netzwerkabhängige Tests für die FFmpeg-Beschaffung.
//!
//! Diese Tests sind standardmäßig deaktiviert (`#[ignore]`) und werden nur
//! manuell mit `cargo test --test ffmpeg_download -- --ignored --nocapture`
//! ausgeführt, damit `cargo test` offline und schnell bleibt.

use audioextractor::config::{AppPaths, InstallRecord};
use audioextractor::ffmpeg::detect::InstallOrigin;
use audioextractor::ffmpeg::download;
use audioextractor::ffmpeg::manager::{self, FfmpegEnvironment};

fn temp_app_paths(label: &str) -> (std::path::PathBuf, AppPaths) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "audioextractor-ffmpeg-download-{label}-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let paths = AppPaths {
        config_file: root.join("config.toml"),
        session_file: root.join("session.json"),
        ffmpeg_dir: data_dir.join("ffmpeg"),
        log_file: data_dir.join("logs.log"),
        data_dir,
    };
    (root, paths)
}

#[test]
#[ignore]
fn resolves_latest_release_for_this_platform() {
    let plan = download::resolve_latest().expect("Release konnte nicht ermittelt werden");
    println!("Ziel: {}", plan.target.label());
    println!("Release: {} ({})", plan.release_label, plan.release_tag);
    println!("Version: {}", plan.version_label);
    println!("Dateien: {}", plan.artifact_names());
    println!("Größe: {}", plan.total_bytes);
    println!("Fingerabdruck: {}", plan.fingerprint);
    assert!(plan.total_bytes > 0);
    assert!(!plan.fingerprint.is_empty());
    assert!(!plan.artifact_names().is_empty());
}

#[test]
#[ignore]
fn downloads_verifies_installs_and_reports_current() {
    let (root, paths) = temp_app_paths("install");
    let empty = FfmpegEnvironment::default();
    let check = manager::check_for_update(&empty).expect("Updateprüfung fehlgeschlagen");
    assert!(check.update_available);
    assert!(check.auto_installable);
    let plan = check.plan.clone();

    let mut last_marker: Option<(u8, i32)> = None;
    let record = manager::download_and_install_latest(&paths, &mut |progress| {
        let marker = (
            progress.stage as u8,
            (progress.fraction * 100.0).round() as i32,
        );
        if last_marker != Some(marker) {
            println!(
                "{:?} {:.0} %: {}",
                progress.stage,
                progress.fraction * 100.0,
                progress.message
            );
            last_marker = Some(marker);
        }
    })
    .expect("Installation fehlgeschlagen");

    println!("Installiert: {} ({})", record.version_label, record.version_output);
    assert_eq!(record.fingerprint, plan.fingerprint);
    assert_eq!(record.version_label, plan.version_label);
    assert!(!record.installed_at.is_empty());
    assert!(paths.ffmpeg_dir.join("current").is_dir());
    let loaded = InstallRecord::load(&paths).expect("Installationsdatensatz fehlt");
    assert_eq!(loaded, record);

    // Die verwaltete Installation liegt im Datenverzeichnis und ist registriert.
    let environment = FfmpegEnvironment::refresh(&paths);
    assert!(environment.managed_present);
    assert_eq!(
        environment.record.as_ref().map(|record| record.fingerprint.as_str()),
        Some(plan.fingerprint.as_str())
    );
    // Die Suchreihenfolge gilt: Eine vorhandene System-/PATH-Installation hat
    // Vorrang vor der verwalteten Installation.
    if let Some(active) = &environment.active {
        if active.origin != InstallOrigin::Managed {
            println!(
                "Hinweis: Vorhandene Installation ({}: {}) hat Vorrang vor der verwalteten Installation.",
                active.origin.label(),
                active.version.display()
            );
        }
    }

    // Die verwalteten Binärdateien direkt prüfen.
    let (managed_ffmpeg, managed_ffprobe) =
        audioextractor::ffmpeg::detect::binaries_in_directory(&paths.ffmpeg_dir.join("current").join("bin"));
    let managed = audioextractor::ffmpeg::detect::validate_installation(
        &managed_ffmpeg,
        &managed_ffprobe,
        InstallOrigin::Managed,
    )
    .expect("verwaltete Installation ist nicht funktionsfähig");
    assert_eq!(managed.origin, InstallOrigin::Managed);
    assert!(managed.capabilities.has_libmp3lame, "GPL-Build sollte LAME enthalten");
    assert!(managed.capabilities.has_libopus);
    assert!(managed.capabilities.has_aac);
    assert!(managed.capabilities.has_flac);

    // Für eine verwaltete aktive Installation meldet die Updateprüfung „aktuell“.
    let managed_environment = FfmpegEnvironment {
        active: Some(managed),
        record: Some(record.clone()),
        managed_present: true,
    };
    let second =
        manager::check_for_update(&managed_environment).expect("zweite Updateprüfung fehlgeschlagen");
    assert!(
        !second.update_available,
        "Installation sollte aktuell sein: {}",
        second.summary
    );
    assert_eq!(second.plan.fingerprint, plan.fingerprint);

    // Aufräumen (auch bei großen Archiven).
    let _ = std::fs::remove_dir_all(root);
    if let Some(parent) = paths.ffmpeg_dir.parent().and_then(|p| p.parent()) {
        let _ = std::fs::remove_dir_all(parent);
    }
}
