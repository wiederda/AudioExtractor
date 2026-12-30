//! Auftragsplanung: Dateinamen, Kollisionsbehandlung und Warteschlangenmodell.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::config::{AppSettings, ConversionSettings, OperationMode, OutputFormat};
use crate::media::extract::resolve_output_target;
use crate::media::streams::{short_language_code, AudioTrack};

/// Quelldatei mit ihren analysierten Spuren für die Auftragsplanung.
pub struct JobSource<'a> {
    pub file_id: u64,
    pub input: &'a Path,
    pub duration: Option<f64>,
    pub tracks: &'a [AudioTrack],
}

/// Ein vollständig geplanter Verarbeitungsauftrag (eine Ausgabedatei je ausgewählter Spur).
#[derive(Debug, Clone, PartialEq)]
pub struct JobRequest {
    pub id: u64,
    pub file_id: u64,
    pub input: PathBuf,
    pub stream_index: usize,
    pub track_ordinal: usize,
    pub track_label: String,
    pub codec: String,
    pub duration: Option<f64>,
    pub output: PathBuf,
    pub mode: OperationMode,
    pub format: OutputFormat,
    pub muxer: String,
    pub conversion: ConversionSettings,
    pub overwrite: bool,
}

/// Zusammenfassung eines abgeschlossenen Verarbeitungslaufs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: usize,
}

/// Zielverzeichnis für eine Quelldatei gemäß Einstellungen.
pub fn target_directory(settings: &AppSettings, input: &Path) -> PathBuf {
    let use_source = settings.use_source_dir || settings.target_dir.trim().is_empty();
    if use_source {
        input
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        PathBuf::from(settings.target_dir.trim())
    }
}

/// Ersetzt unter Windows unzulässige Zeichen und entfernt problematische
/// Endungen. Leere oder reservierte Namen werden auf einen sicheren Namen
/// abgebildet.
pub fn sanitize_filename_component(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    for character in raw.chars() {
        let invalid = character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            );
        output.push(if invalid { '_' } else { character });
    }
    let mut result: String = output
        .trim()
        .trim_end_matches(['.', ' '])
        .chars()
        .take(180)
        .collect();
    result = result.trim().trim_end_matches(['.', ' ']).to_owned();
    if result.is_empty() {
        result = "Audio".to_owned();
    }
    if is_reserved_windows_name(&result) {
        result.insert(0, '_');
    }
    result
}

fn is_reserved_windows_name(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let bytes = base.as_bytes();
    if bytes.len() == 4
        && (base.starts_with("COM") || base.starts_with("LPT"))
        && bytes[3].is_ascii_digit()
        && bytes[3] != b'0'
    {
        return true;
    }
    false
}

/// Rendert das Dateinamensschema für eine Spur (ohne Endung).
///
/// Verfügbare Platzhalter: `{name}` (Dateiname ohne Endung), `{lang}`
/// (Sprachcode in Großbuchstaben, z. B. `DE`), `{track}` (Spurnummer,
/// 1-basiert), `{index}` (Stream-Index), `{codec}` und `{title}`.
pub fn render_output_stem(schema: &str, input: &Path, track: &AudioTrack) -> String {
    let name = input
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Audio".to_owned());
    let language = track
        .language_code()
        .map(|code| short_language_code(&code).to_ascii_uppercase())
        .unwrap_or_else(|| "UND".to_owned());
    let title = track.title.clone().unwrap_or_default();
    let mut rendered = schema.to_owned();
    let replacements = [
        ("{name}", name),
        ("{lang}", language),
        ("{track}", (track.ordinal + 1).to_string()),
        ("{index}", track.index.to_string()),
        ("{codec}", track.codec.clone()),
        ("{title}", title),
    ];
    for (token, value) in replacements {
        rendered = rendered.replace(token, &value);
    }
    sanitize_filename_component(&rendered)
}

/// Bestimmt einen freien Ausgabepfad und reserviert ihn in `reserved`.
///
/// Kollisionen mit bereits geplanten Zielen oder vorhandenen Dateien werden
/// durch Anhängen von `_2`, `_3`, … vermieden. Bei `overwrite_existing` darf
/// die erste geplante Ausgabe eine vorhandene Datei überschreiben; weitere
/// Aufträge mit gleichem Namen erhalten dennoch ein Suffix.
pub fn unique_output_path(
    directory: &Path,
    stem: &str,
    extension: &str,
    overwrite_existing: bool,
    reserved: &mut HashSet<String>,
) -> PathBuf {
    let mut index: u32 = 1;
    loop {
        let candidate_stem = if index == 1 {
            stem.to_owned()
        } else {
            format!("{stem}_{index}")
        };
        let candidate = directory.join(format!("{candidate_stem}.{extension}"));
        let key = candidate.to_string_lossy().to_lowercase();
        let exists = candidate.exists();
        let conflict = reserved.contains(&key)
            || candidate.is_dir()
            || (exists && !overwrite_existing);
        if !conflict {
            reserved.insert(key);
            return candidate;
        }
        index = index.saturating_add(1);
        if index > 100_000 {
            reserved.insert(key);
            return candidate;
        }
    }
}

/// Lesbare Spuraufschrift für Listen und Protokolle.
pub fn track_label(track: &AudioTrack) -> String {
    format!(
        "Spur {} · {} · {}",
        track.ordinal + 1,
        track.language_label(),
        track.codec
    )
}

/// Plant für alle ausgewählten Spuren je eine Ausgabedatei.
pub fn plan_jobs(sources: &[JobSource<'_>], settings: &AppSettings, first_job_id: u64) -> Vec<JobRequest> {
    let mut reserved: HashSet<String> = HashSet::new();
    let mut jobs = Vec::new();
    let mut next_id = first_job_id;

    for source in sources {
        let directory = target_directory(settings, source.input);
        for track in source.tracks.iter().filter(|track| track.selected) {
            let (extension, muxer) =
                resolve_output_target(settings.operation_mode, settings.output_format, &track.codec);
            let stem = render_output_stem(&settings.name_schema, source.input, track);
            let output = unique_output_path(
                &directory,
                &stem,
                &extension,
                settings.overwrite_existing,
                &mut reserved,
            );
            jobs.push(JobRequest {
                id: next_id,
                file_id: source.file_id,
                input: source.input.to_path_buf(),
                stream_index: track.index,
                track_ordinal: track.ordinal,
                track_label: track_label(track),
                codec: track.codec.clone(),
                duration: track.duration.or(source.duration),
                output,
                mode: settings.operation_mode,
                format: settings.output_format,
                muxer,
                conversion: settings.conversion.clone(),
                overwrite: settings.overwrite_existing,
            });
            next_id += 1;
        }
    }
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OutputFormat;
    use std::collections::BTreeMap;

    fn track(
        index: usize,
        ordinal: usize,
        language: Option<&str>,
        codec: &str,
        selected: bool,
    ) -> AudioTrack {
        AudioTrack {
            index,
            ordinal,
            codec: codec.to_owned(),
            codec_long: codec.to_owned(),
            profile: None,
            channels: 2,
            channel_layout: Some("stereo".to_owned()),
            sample_rate: Some(48_000),
            bit_rate: None,
            duration: Some(3600.0),
            language: language.map(str::to_owned),
            title: None,
            tags: BTreeMap::new(),
            selected,
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "audioextractor-queue-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn renders_schema_tokens() {
        let input = Path::new("C:/Videos/Film1.mkv");
        let mut german = track(1, 0, Some("ger"), "dts", true);
        german.title = Some("Deutsch 5.1".to_owned());
        assert_eq!(render_output_stem("{name}_{lang}", input, &german), "Film1_DE");
        assert_eq!(
            render_output_stem("{name}_{lang}_{track}_{codec}_{title}", input, &german),
            "Film1_DE_1_dts_Deutsch 5.1"
        );
        let unknown = track(2, 1, None, "aac", true);
        assert_eq!(render_output_stem("{name}_{lang}", input, &unknown), "Film1_UND");
    }

    #[test]
    fn sanitizes_invalid_and_reserved_names() {
        assert_eq!(sanitize_filename_component("Film: Teil 1?"), "Film_ Teil 1_");
        assert_eq!(sanitize_filename_component("  ...  "), "Audio");
        assert_eq!(sanitize_filename_component("CON"), "_CON");
        assert_eq!(sanitize_filename_component("com1"), "_com1");
        assert_eq!(sanitize_filename_component("COM10"), "COM10");
        assert_eq!(sanitize_filename_component("Film."), "Film");
    }

    #[test]
    fn plan_creates_one_output_per_selected_track() {
        let directory = temp_dir("plan");
        let input = directory.join("Film1.mkv");
        let tracks = vec![
            track(1, 0, Some("ger"), "dts", true),
            track(2, 1, Some("eng"), "ac3", true),
            track(3, 2, Some("fra"), "aac", false),
        ];
        let mut settings = AppSettings::default();
        settings.use_source_dir = true;
        settings.operation_mode = OperationMode::Convert;
        settings.output_format = OutputFormat::Mp3;
        let jobs = plan_jobs(
            &[JobSource {
                file_id: 7,
                input: &input,
                duration: Some(3600.0),
                tracks: &tracks,
            }],
            &settings,
            1,
        );
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].id, 1);
        assert_eq!(jobs[0].output, directory.join("Film1_DE.mp3"));
        assert_eq!(jobs[1].output, directory.join("Film1_EN.mp3"));
        assert_eq!(jobs[0].muxer, "mp3");
        assert_eq!(jobs[0].file_id, 7);
        assert!(jobs[0].track_label.contains("Deutsch"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn avoids_collisions_between_tracks_and_files() {
        let directory = temp_dir("collision");
        let input1 = directory.join("Film1.mkv");
        let input2 = directory.join("film1.avi");
        let tracks1 = vec![
            track(1, 0, Some("de"), "aac", true),
            track(2, 1, Some("de"), "ac3", true),
        ];
        let tracks2 = vec![track(1, 0, Some("de"), "aac", true)];
        let mut settings = AppSettings::default();
        settings.use_source_dir = true;
        settings.output_format = OutputFormat::Mp3;
        let jobs = plan_jobs(
            &[
                JobSource {
                    file_id: 1,
                    input: &input1,
                    duration: None,
                    tracks: &tracks1,
                },
                JobSource {
                    file_id: 2,
                    input: &input2,
                    duration: None,
                    tracks: &tracks2,
                },
            ],
            &settings,
            10,
        );
        assert_eq!(jobs[0].output, directory.join("Film1_DE.mp3"));
        assert_eq!(jobs[1].output, directory.join("Film1_DE_2.mp3"));
        // Andere Datei mit gleichem Basisnamen (Groß-/Kleinschreibung): _3, _4
        assert_eq!(jobs[2].output, directory.join("film1_DE_3.mp3"));
        assert_eq!(jobs[2].id, 12);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn respects_existing_files_and_overwrite_setting() {
        let directory = temp_dir("existing");
        let input = directory.join("Film.mkv");
        std::fs::write(directory.join("Film_DE.mp3"), b"alt").unwrap();
        let tracks = vec![
            track(1, 0, Some("de"), "aac", true),
            track(2, 1, Some("de"), "aac", true),
        ];
        let mut settings = AppSettings::default();
        settings.use_source_dir = true;
        settings.output_format = OutputFormat::Mp3;
        settings.overwrite_existing = false;
        let jobs = plan_jobs(
            &[JobSource {
                file_id: 1,
                input: &input,
                duration: None,
                tracks: &tracks,
            }],
            &settings,
            1,
        );
        assert_eq!(jobs[0].output, directory.join("Film_DE_2.mp3"));
        assert_eq!(jobs[1].output, directory.join("Film_DE_3.mp3"));

        settings.overwrite_existing = true;
        let jobs = plan_jobs(
            &[JobSource {
                file_id: 1,
                input: &input,
                duration: None,
                tracks: &tracks,
            }],
            &settings,
            1,
        );
        assert_eq!(jobs[0].output, directory.join("Film_DE.mp3"));
        assert_eq!(jobs[1].output, directory.join("Film_DE_2.mp3"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn extract_mode_uses_codec_extension_and_custom_target_dir() {
        let directory = temp_dir("extract");
        let target = directory.join("ausgabe");
        let input = directory.join("Film2.mkv");
        let tracks = vec![
            track(1, 0, Some("de"), "dts", true),
            track(2, 1, Some("en"), "exotisch", true),
        ];
        let mut settings = AppSettings::default();
        settings.use_source_dir = false;
        settings.target_dir = target.to_string_lossy().into_owned();
        settings.operation_mode = OperationMode::Extract;
        let jobs = plan_jobs(
            &[JobSource {
                file_id: 1,
                input: &input,
                duration: None,
                tracks: &tracks,
            }],
            &settings,
            1,
        );
        assert_eq!(jobs[0].output, target.join("Film2_DE.dts"));
        assert_eq!(jobs[0].muxer, "dts");
        assert_eq!(jobs[1].output, target.join("Film2_EN.exotisch"));
        assert_eq!(jobs[1].muxer, "");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn target_directory_falls_back_to_source_folder() {
        let input = Path::new("C:/Videos/Film.mkv");
        let mut settings = AppSettings::default();
        settings.use_source_dir = true;
        settings.target_dir = "C:/Ausgabe".to_owned();
        assert_eq!(target_directory(&settings, input), PathBuf::from("C:/Videos"));
        settings.use_source_dir = false;
        assert_eq!(target_directory(&settings, input), PathBuf::from("C:/Ausgabe"));
        settings.target_dir = "   ".to_owned();
        assert_eq!(target_directory(&settings, input), PathBuf::from("C:/Videos"));
    }
}
