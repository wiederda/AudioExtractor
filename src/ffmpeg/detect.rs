//! Erkennung einer verwendbaren FFmpeg-/ffprobe-Installation in der
//! vorgegebenen Suchreihenfolge.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rust_core_filesystem::path_handling::normalize_path;
use rust_core_platform::detection::{is_macos, is_windows};
use rust_core_process::output::{execute_and_capture_hidden, ProcessOutput};

use crate::config::AppPaths;
use crate::ffmpeg::version::{parse_ffmpeg_version, parse_ffprobe_version, Version};

/// Herkunft einer FFmpeg-Installation entsprechend der Suchreihenfolge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOrigin {
    ApplicationDir,
    Environment,
    SystemPath,
    Managed,
}

impl InstallOrigin {
    pub fn label(self) -> &'static str {
        match self {
            InstallOrigin::ApplicationDir => "Programmverzeichnis",
            InstallOrigin::Environment => "FFMPEG_PATH",
            InstallOrigin::SystemPath => "Systempfad (PATH)",
            InstallOrigin::Managed => "Verwaltete Installation",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            InstallOrigin::ApplicationDir => "FFmpeg liegt neben der AudioExtractor-Programmdatei.",
            InstallOrigin::Environment => "Über die Umgebungsvariable FFMPEG_PATH festgelegt.",
            InstallOrigin::SystemPath => "Im Systempfad (PATH) gefunden.",
            InstallOrigin::Managed => {
                "Von AudioExtractor im Benutzerverzeichnis installierte und verwaltete Version."
            }
        }
    }
}

/// Im FFmpeg-Binary verfügbare Encoder, die für die Ausgabe relevant sind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    pub has_libmp3lame: bool,
    pub has_libshine: bool,
    pub has_libopus: bool,
    pub has_flac: bool,
    pub has_aac: bool,
    pub has_pcm_s16le: bool,
    pub has_pcm_s24le: bool,
}

/// Eine geprüfte, verwendbare FFmpeg-Installation.
#[derive(Debug, Clone, PartialEq)]
pub struct FfmpegInstallation {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub origin: InstallOrigin,
    pub version: Version,
    /// Erste Zeile der `ffmpeg -version`-Ausgabe.
    pub version_line: String,
    pub capabilities: Capabilities,
}

impl FfmpegInstallation {
    pub fn display_label(&self) -> String {
        format!("{} ({})", self.version.display(), self.origin.label())
    }
}

/// Dateiname von FFmpeg/ffprobe auf der aktuellen Plattform.
pub fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_owned()
    }
}

/// Liefert die Verzeichniskandidaten in der verbindlichen Suchreihenfolge
/// (ohne Duplikate, Reihenfolge bleibt erhalten).
pub fn search_directory_candidates(paths: &AppPaths) -> Vec<(PathBuf, InstallOrigin)> {
    let mut candidates: Vec<(PathBuf, InstallOrigin)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |directory: PathBuf, origin: InstallOrigin| {
        let key = directory_key(&directory);
        if seen.insert(key) {
            candidates.push((directory, origin));
        }
    };

    // 1. Programmverzeichnis (inkl. Unterordner "bin").
    if let Ok(exe) = std::env::current_exe() {
        if let Some(directory) = exe.parent() {
            push(directory.to_path_buf(), InstallOrigin::ApplicationDir);
            push(directory.join("bin"), InstallOrigin::ApplicationDir);
        }
    }

    // 2. Umgebungsvariable FFMPEG_PATH (Datei, Verzeichnis oder Liste von Verzeichnissen).
    if let Some(raw) = std::env::var_os("FFMPEG_PATH") {
        for entry in std::env::split_paths(&raw) {
            if entry.as_os_str().is_empty() {
                continue;
            }
            if entry.is_file() {
                if let Some(directory) = entry.parent() {
                    push(directory.to_path_buf(), InstallOrigin::Environment);
                }
            } else {
                push(entry.clone(), InstallOrigin::Environment);
                push(entry.join("bin"), InstallOrigin::Environment);
            }
        }
    }

    // 3. Systempfad (PATH).
    if let Some(raw) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&raw) {
            if !directory.as_os_str().is_empty() {
                push(directory, InstallOrigin::SystemPath);
            }
        }
    }

    // 4. Benutzerverzeichnis des AudioExtractors (verwaltete Installation).
    push(paths.ffmpeg_dir.join("current").join("bin"), InstallOrigin::Managed);
    push(paths.ffmpeg_dir.join("current"), InstallOrigin::Managed);

    candidates
}

fn directory_key(directory: &Path) -> String {
    let normalized = normalize_path(&directory.to_string_lossy());
    if cfg!(any(windows, target_os = "macos")) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

/// Baut aus einem Verzeichnis die erwarteten Pfade für ffmpeg und ffprobe.
pub fn binaries_in_directory(directory: &Path) -> (PathBuf, PathBuf) {
    (
        directory.join(exe_name("ffmpeg")),
        directory.join(exe_name("ffprobe")),
    )
}

/// Sucht die erste funktionsfähige Installation gemäß Suchreihenfolge.
pub fn find_installation(paths: &AppPaths) -> Option<FfmpegInstallation> {
    find_with_candidates(&search_directory_candidates(paths))
}

/// Wie [`find_installation`], aber mit explizit vorgegebenen Verzeichniskandidaten
/// (für Tests und umgebungsunabhängige Prüfungen).
pub fn find_with_candidates(candidates: &[(PathBuf, InstallOrigin)]) -> Option<FfmpegInstallation> {
    for (directory, origin) in candidates {
        let (ffmpeg, ffprobe) = binaries_in_directory(directory);
        if ffmpeg.is_file() && ffprobe.is_file() {
            if let Ok(installation) = validate_installation(&ffmpeg, &ffprobe, *origin) {
                return Some(installation);
            }
        }
    }
    None
}

/// Prüft, ob die angegebenen Programme funktionsfähig sind, und liest
/// Version sowie Encoder-Fähigkeiten aus.
pub fn validate_installation(
    ffmpeg: &Path,
    ffprobe: &Path,
    origin: InstallOrigin,
) -> Result<FfmpegInstallation, String> {
    let ffmpeg_str = ffmpeg
        .to_str()
        .ok_or_else(|| "Der FFmpeg-Pfad enthält ungültige Zeichen.".to_owned())?;
    let ffprobe_str = ffprobe
        .to_str()
        .ok_or_else(|| "Der ffprobe-Pfad enthält ungültige Zeichen.".to_owned())?;

    let ffmpeg_output = run_checked(ffmpeg_str, &["-hide_banner", "-version"])
        .map_err(|error| format!("FFmpeg konnte nicht gestartet oder ausgeführt werden: {error}"))?;
    let version = parse_ffmpeg_version(&ffmpeg_output.stdout)
        .ok_or_else(|| "FFmpeg meldet keine erkennbare Version.".to_owned())?;
    let version_line = ffmpeg_output
        .stdout
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();

    let ffprobe_output = run_checked(ffprobe_str, &["-hide_banner", "-version"])
        .map_err(|error| format!("ffprobe konnte nicht gestartet oder ausgeführt werden: {error}"))?;
    if parse_ffprobe_version(&ffprobe_output.stdout).is_none() {
        return Err("ffprobe meldet keine erkennbare Version.".to_owned());
    }

    let capabilities = match execute_and_capture_hidden(ffmpeg_str, &["-hide_banner", "-encoders"])
    {
        Ok(output) if output.success => parse_encoders(&output.stdout),
        _ => Capabilities::default(),
    };

    Ok(FfmpegInstallation {
        ffmpeg: ffmpeg.to_path_buf(),
        ffprobe: ffprobe.to_path_buf(),
        origin,
        version,
        version_line,
        capabilities,
    })
}

fn run_checked(program: &str, args: &[&str]) -> Result<ProcessOutput, String> {
    let output = execute_and_capture_hidden(program, args)
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.success {
        let detail = output.stderr.trim();
        return Err(if detail.is_empty() {
            format!("{program} wurde mit Fehler beendet.")
        } else {
            format!("{program}: {detail}")
        });
    }
    Ok(output)
}

/// Wertet die Ausgabe von `ffmpeg -encoders` aus.
pub fn parse_encoders(output: &str) -> Capabilities {
    let mut names: HashSet<&str> = HashSet::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let flags = parts.next().unwrap_or("");
        let name = parts.next().unwrap_or("");
        if flags.len() >= 6 && flags.chars().all(|c| c.is_ascii_uppercase() || c == '.') {
            names.insert(name);
        }
    }
    Capabilities {
        has_libmp3lame: names.contains("libmp3lame"),
        has_libshine: names.contains("libshine"),
        has_libopus: names.contains("libopus"),
        has_flac: names.contains("flac"),
        has_aac: names.contains("aac"),
        has_pcm_s16le: names.contains("pcm_s16le"),
        has_pcm_s24le: names.contains("pcm_s24le"),
    }
}

/// Plattformbezeichnung für die Anzeige.
pub fn current_platform_label() -> &'static str {
    if is_windows() {
        "Windows x64"
    } else if is_macos() {
        if cfg!(target_arch = "aarch64") {
            "macOS ARM64"
        } else {
            "macOS x64"
        }
    } else {
        "Linux x64"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_encoder_list() {
        let output = "Encoders:\n V..... = Video\n ------\n A....D aac                  AAC (Advanced Audio Coding)\n A....D libmp3lame           libmp3lame MP3\n A....D libopus              libopus Opus\n A....D flac                 FLAC\n A....D pcm_s16le            PCM\n";
        let capabilities = parse_encoders(output);
        assert!(capabilities.has_libmp3lame);
        assert!(capabilities.has_libopus);
        assert!(capabilities.has_aac);
        assert!(capabilities.has_flac);
        assert!(capabilities.has_pcm_s16le);
        assert!(!capabilities.has_pcm_s24le);
        assert!(!capabilities.has_libshine);
    }

    #[test]
    fn ignores_header_lines_in_encoder_list() {
        let capabilities = parse_encoders("Encoders:\n V..... = Video\n A..... something\n");
        assert_eq!(capabilities, Capabilities::default());
    }

    #[test]
    fn finds_first_valid_candidate_in_order() {
        let directory = std::env::temp_dir().join(format!(
            "audioextractor-detect-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let candidates = vec![
            (directory.join("leer"), InstallOrigin::ApplicationDir),
            (directory.clone(), InstallOrigin::SystemPath),
        ];
        // Ohne echte Binärdateien darf nichts gefunden werden.
        assert!(find_with_candidates(&candidates).is_none());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
