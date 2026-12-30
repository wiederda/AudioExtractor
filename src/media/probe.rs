//! Medienanalyse mit ffprobe.

use std::collections::BTreeMap;
use std::path::Path;

use rust_core_process::output::execute_and_capture_hidden;
use serde_json::Value;

use crate::ffmpeg::detect::FfmpegInstallation;
use crate::media::streams::{AudioTrack, MediaInfo};

/// Von der Dateiauswahl akzeptierte Video-/Container-Endungen.
pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "avi", "mov", "mpg", "mpeg", "ts", "mts", "m2ts", "wmv", "flv",
    "3gp", "3g2", "ogv", "vob", "asf", "divx", "f4v",
];

/// Prüft anhand der Dateiendung, ob die Datei als Videocontainer in Frage kommt.
pub fn is_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .is_some_and(|extension| SUPPORTED_VIDEO_EXTENSIONS.contains(&extension.as_str()))
}

/// Analysiert eine Videodatei mit ffprobe und liefert Container- und Spurdaten.
pub fn analyze_file(installation: &FfmpegInstallation, path: &Path) -> Result<MediaInfo, String> {
    let path_str = path
        .to_str()
        .ok_or_else(|| "Der Dateipfad enthält ungültige Zeichen und kann nicht analysiert werden.".to_owned())?;
    let ffprobe = installation
        .ffprobe
        .to_str()
        .ok_or_else(|| "Der ffprobe-Pfad enthält ungültige Zeichen.".to_owned())?;
    let args = [
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        path_str,
    ];
    let output = execute_and_capture_hidden(ffprobe, &args)
        .map_err(|error| format!("ffprobe konnte nicht gestartet werden: {error}"))?;
    if !output.success {
        return Err(friendly_ffprobe_error(&output.stderr, path, output.exit_code));
    }
    parse_ffprobe_json(&output.stdout)
}

fn friendly_ffprobe_error(stderr: &str, path: &Path, exit_code: Option<i32>) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("no such file") {
        return format!("Die Datei wurde nicht gefunden: {}", path.display());
    }
    if lower.contains("permission denied") || lower.contains("access is denied") {
        return format!(
            "Auf die Datei konnte nicht zugegriffen werden (Zugriff verweigert): {}",
            path.display()
        );
    }
    if lower.contains("invalid data found") || lower.contains("moov atom not found") {
        return "Die Datei ist keine gültige Video- oder Audiodatei.".to_owned();
    }
    if lower.contains("no audio") {
        return "Die Datei enthält keine Audiospur.".to_owned();
    }
    let detail = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty());
    match detail {
        Some(line) => format!("Die Datei konnte nicht analysiert werden: {line}"),
        None => match exit_code {
            Some(code) => format!("Die Datei konnte nicht analysiert werden (ffprobe Exit-Code {code})."),
            None => "Die Datei konnte nicht analysiert werden.".to_owned(),
        },
    }
}

fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn value_as_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_f64().filter(|v| *v >= 0.0).map(|v| v as u64)),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn value_as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn tags_to_map(value: Option<&Value>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(Value::Object(object)) = value {
        for (key, entry) in object {
            if let Some(text) = value_to_string(entry) {
                map.insert(key.clone(), text);
            }
        }
    }
    map
}

fn tag_ci<'a>(tags: &'a BTreeMap<String, String>, wanted: &str) -> Option<&'a str> {
    tags.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

fn parse_audio_track(
    stream: &Value,
    ordinal: usize,
    format_duration: Option<f64>,
) -> Result<AudioTrack, String> {
    let index = stream
        .get("index")
        .and_then(Value::as_u64)
        .ok_or_else(|| "Eine Audiospur hat keinen gültigen Stream-Index.".to_owned())?
        as usize;
    let tags = tags_to_map(stream.get("tags"));
    let codec = stream
        .get("codec_name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| "unbekannt".to_owned());
    let codec_long = stream
        .get("codec_long_name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| codec.clone());
    let profile = stream
        .get("profile")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.trim().is_empty());
    let channels = stream
        .get("channels")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let channel_layout = stream
        .get("channel_layout")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.trim().is_empty());
    let sample_rate = stream
        .get("sample_rate")
        .and_then(value_as_u64)
        .and_then(|value| u32::try_from(value).ok());
    let bit_rate = stream.get("bit_rate").and_then(value_as_u64);
    let duration = stream
        .get("duration")
        .and_then(value_as_f64)
        .filter(|value| value.is_finite() && *value > 0.0)
        .or(format_duration);
    let language = tag_ci(&tags, "language").map(str::to_owned);
    let title = tag_ci(&tags, "title").map(str::to_owned);

    Ok(AudioTrack {
        index,
        ordinal,
        codec,
        codec_long,
        profile,
        channels,
        channel_layout,
        sample_rate,
        bit_rate,
        duration,
        language,
        title,
        tags,
        selected: true,
    })
}

/// Parst die JSON-Ausgabe von `ffprobe -print_format json -show_format -show_streams`.
pub fn parse_ffprobe_json(json: &str) -> Result<MediaInfo, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|error| format!("ffprobe lieferte keine gültige JSON-Ausgabe: {error}"))?;
    let format = value.get("format");
    let format_tags = tags_to_map(format.and_then(|format| format.get("tags")));
    let format_duration = format
        .and_then(|format| format.get("duration"))
        .and_then(value_as_f64)
        .filter(|duration| duration.is_finite() && *duration > 0.0);
    let format_name = format
        .and_then(|format| format.get("format_name"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| "unbekannt".to_owned());
    let format_long_name = format
        .and_then(|format| format.get("format_long_name"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|name| !name.trim().is_empty());
    let bit_rate = format.and_then(|format| format.get("bit_rate")).and_then(value_as_u64);
    let size = format.and_then(|format| format.get("size")).and_then(value_as_u64);

    let mut tracks = Vec::new();
    if let Some(streams) = value.get("streams").and_then(Value::as_array) {
        for stream in streams {
            if stream.get("codec_type").and_then(Value::as_str) != Some("audio") {
                continue;
            }
            let ordinal = tracks.len();
            tracks.push(parse_audio_track(stream, ordinal, format_duration)?);
        }
    }
    if tracks.is_empty() {
        return Err("Die Datei enthält keine Audiospur.".to_owned());
    }
    Ok(MediaInfo {
        format_name,
        format_long_name,
        duration: format_duration,
        bit_rate,
        size,
        tags: format_tags,
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MKV_JSON: &str = r#"{
        "streams": [
            {"index": 0, "codec_type": "video", "codec_name": "h264", "codec_long_name": "H.264 / AVC"},
            {"index": 1, "codec_type": "audio", "codec_name": "dts", "codec_long_name": "DTS (DTS)", "profile": "DTS-HD MA", "channels": 6, "channel_layout": "5.1(side)", "sample_rate": "48000", "bit_rate": "1536000", "duration": "7200.5", "tags": {"language": "ger", "title": "Deutsch 5.1", "ENCODER": "libebml"}},
            {"index": 2, "codec_type": "audio", "codec_name": "ac3", "codec_long_name": "ATSC A/52A (AC-3)", "channels": 2, "channel_layout": "stereo", "sample_rate": "48000", "tags": {"LANGUAGE": "eng", "TITLE": "English Stereo"}}
        ],
        "format": {
            "format_name": "matroska,webm",
            "format_long_name": "Matroska / WebM",
            "duration": "7200.500000",
            "size": "1234567890",
            "bit_rate": "5000000",
            "tags": {"title": "Film", "encoder": "libebml"}
        }
    }"#;

    const MP4_JSON: &str = r#"{
        "streams": [
            {"index": 0, "codec_type": "video", "codec_name": "hevc"},
            {"index": 1, "codec_type": "audio", "codec_name": "aac", "codec_long_name": "AAC (Advanced Audio Coding)", "profile": "LC", "channels": 2, "channel_layout": "stereo", "sample_rate": "44100", "bit_rate": "128000", "tags": {"language": "deu", "title": "Deutsch"}},
            {"index": 2, "codec_type": "audio", "codec_name": "aac", "codec_long_name": "AAC", "channels": 6, "channel_layout": "5.1", "sample_rate": "48000", "tags": {"language": "eng"}}
        ],
        "format": {
            "format_name": "mov,mp4,m4a,3gp,3g2,mj2",
            "format_long_name": "QuickTime / MOV",
            "duration": "5400.125000",
            "size": "987654321"
        }
    }"#;

    #[test]
    fn parses_mkv_with_multiple_audio_tracks() {
        let info = parse_ffprobe_json(MKV_JSON).unwrap();
        assert_eq!(info.format_name, "matroska,webm");
        assert_eq!(info.container_label(), "Matroska / WebM");
        assert_eq!(info.duration_label(), "2:00:01");
        assert_eq!(info.tracks.len(), 2);

        let german = &info.tracks[0];
        assert_eq!(german.index, 1);
        assert_eq!(german.ordinal, 0);
        assert_eq!(german.codec, "dts");
        assert_eq!(german.profile.as_deref(), Some("DTS-HD MA"));
        assert_eq!(german.channels, 6);
        assert_eq!(german.channel_layout_label(), "5.1(side)");
        assert_eq!(german.sample_rate, Some(48_000));
        assert_eq!(german.bit_rate, Some(1_536_000));
        assert_eq!(german.duration, Some(7200.5));
        assert_eq!(german.language.as_deref(), Some("ger"));
        assert!(german.is_german());
        assert!(german.language_label().starts_with("Deutsch"));
        assert_eq!(german.title.as_deref(), Some("Deutsch 5.1"));
        assert!(german.tags.contains_key("ENCODER"));
        assert!(!german.metadata_summary().contains("language"));
        assert!(!german.metadata_summary().contains("title"));

        let english = &info.tracks[1];
        assert_eq!(english.index, 2);
        assert_eq!(english.ordinal, 1);
        assert_eq!(english.language.as_deref(), Some("eng"));
        assert_eq!(english.title.as_deref(), Some("English Stereo"));
        // Fehlende Stream-Dauer fällt auf die Format-Dauer zurück.
        assert_eq!(english.duration, Some(7200.5));
        assert_eq!(english.channel_layout_label(), "stereo");
    }

    #[test]
    fn parses_mp4_with_aac_tracks() {
        let info = parse_ffprobe_json(MP4_JSON).unwrap();
        assert_eq!(info.tracks.len(), 2);
        let german = &info.tracks[0];
        assert_eq!(german.index, 1);
        assert_eq!(german.codec, "aac");
        assert_eq!(german.profile.as_deref(), Some("LC"));
        assert_eq!(german.channels, 2);
        assert_eq!(german.sample_rate, Some(44_100));
        assert_eq!(german.bit_rate, Some(128_000));
        assert_eq!(german.duration, Some(5400.125));
        assert_eq!(german.title_or_fallback(), "Deutsch");
        let second = &info.tracks[1];
        assert_eq!(second.title_or_fallback(), "Spur 2");
        assert_eq!(second.channel_layout_label(), "5.1");
    }

    #[test]
    fn rejects_files_without_audio_track() {
        let json = r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"h264"}],"format":{"format_name":"mp4","duration":"10"}}"#;
        let error = parse_ffprobe_json(json).unwrap_err();
        assert!(error.contains("keine Audiospur"));
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(parse_ffprobe_json("kein json").is_err());
    }

    #[test]
    fn extension_filter_is_case_insensitive() {
        assert!(is_supported_extension(Path::new("Film.MKV")));
        assert!(is_supported_extension(Path::new("film.mp4")));
        assert!(!is_supported_extension(Path::new("film.txt")));
        assert!(!is_supported_extension(Path::new("film")));
    }
}
