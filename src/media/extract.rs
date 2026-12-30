//! Aufbau der FFmpeg-Befehle für Extraktion (Stream Copy) und Konvertierung.

use std::path::Path;

use crate::config::{BitrateMode, Channels, ConversionSettings, OperationMode, OutputFormat};
use crate::ffmpeg::detect::Capabilities;

/// Liefert Endung und Muxer für die unveränderte Extraktion eines Codecs.
///
/// Die Endung bestimmt den Dateinamen, der Muxer wird FFmpeg explizit über
/// `-f` vorgegeben, damit die temporäre Ausgabedatei unabhängig von ihrer
/// Endung korrekt geschrieben wird.
pub fn extract_target_for_codec(codec: &str) -> Option<(&'static str, &'static str)> {
    let normalized = codec.trim().to_ascii_lowercase();
    if normalized.starts_with("pcm_") {
        return Some(("wav", "wav"));
    }
    match normalized.as_str() {
        "aac" => Some(("aac", "adts")),
        "mp3" => Some(("mp3", "mp3")),
        "mp2" => Some(("mp2", "mp2")),
        "ac3" => Some(("ac3", "ac3")),
        "eac3" => Some(("eac3", "eac3")),
        "dts" => Some(("dts", "dts")),
        "truehd" => Some(("thd", "truehd")),
        "flac" => Some(("flac", "flac")),
        "opus" => Some(("opus", "opus")),
        "vorbis" => Some(("ogg", "ogg")),
        "alac" => Some(("m4a", "ipod")),
        "wma" | "wmav1" | "wmav2" | "wmapro" => Some(("wma", "asf")),
        _ => None,
    }
}

/// Bestimmt Endung und Muxer für einen Auftrag. Bei nicht unterstütztem
/// Extraktions-Codec bleibt der Muxer leer; der Auftrag schlägt dann mit einer
/// verständlichen Fehlermeldung fehl, statt still ein falsches Format zu erzeugen.
pub fn resolve_output_target(
    mode: OperationMode,
    format: OutputFormat,
    track_codec: &str,
) -> (String, String) {
    match mode {
        OperationMode::Convert => (
            format.extension().to_owned(),
            format.muxer().to_owned(),
        ),
        OperationMode::Extract => match extract_target_for_codec(track_codec) {
            Some((extension, muxer)) => (extension.to_owned(), muxer.to_owned()),
            None => {
                let cleaned: String = track_codec
                    .chars()
                    .filter(|character| character.is_ascii_alphanumeric())
                    .collect::<String>()
                    .to_ascii_lowercase();
                let extension = if cleaned.is_empty() {
                    "audio".to_owned()
                } else {
                    cleaned
                };
                (extension, String::new())
            }
        },
    }
}

/// Parameter für den Aufbau eines FFmpeg-Aufrufs.
pub struct EncodeRequest<'a> {
    pub input: &'a Path,
    pub stream_index: usize,
    /// Ausgabedatei (typischerweise eine eindeutige Teildatei).
    pub output: &'a Path,
    pub muxer: &'a str,
    pub mode: OperationMode,
    pub format: OutputFormat,
    pub conversion: &'a ConversionSettings,
    pub capabilities: &'a Capabilities,
    pub track_codec: &'a str,
}

/// Wählt den MP3-Encoder: bevorzugt LAME (`libmp3lame`), ersatzweise
/// `libshine` (nur CBR).
pub fn select_mp3_encoder(
    capabilities: &Capabilities,
    vbr: bool,
) -> Result<&'static str, String> {
    if capabilities.has_libmp3lame {
        return Ok("libmp3lame");
    }
    if vbr {
        return Err(
            "VBR benötigt den LAME-Encoder (libmp3lame), der in der verwendeten FFmpeg-Installation fehlt. Bitte CBR verwenden oder in der FFmpeg-Verwaltung eine geeignete FFmpeg-Version installieren."
                .to_owned(),
        );
    }
    if capabilities.has_libshine {
        return Ok("libshine");
    }
    Err(
        "Die verwendete FFmpeg-Installation enthält keinen MP3-Encoder (libmp3lame oder libshine). Bitte in der FFmpeg-Verwaltung eine geeignete FFmpeg-Version installieren oder ein anderes Zielformat wählen."
            .to_owned(),
    )
}

fn path_str<'a>(path: &'a Path, what: &str) -> Result<&'a str, String> {
    path.to_str()
        .ok_or_else(|| format!("Der {what} enthält ungültige Zeichen und kann nicht an FFmpeg übergeben werden."))
}

fn push_channels(args: &mut Vec<String>, channels: Channels) {
    if let Some(value) = channels.ffmpeg_arg() {
        args.push("-ac".to_owned());
        args.push(value.to_owned());
    }
}

fn push_sample_rate(args: &mut Vec<String>, sample_rate: u32) {
    if sample_rate > 0 {
        args.push("-ar".to_owned());
        args.push(sample_rate.to_string());
    }
}

fn push_metadata_mode(args: &mut Vec<String>, copy_metadata: bool) {
    args.push("-map_metadata".to_owned());
    args.push(if copy_metadata { "0" } else { "-1" }.to_owned());
}

fn push_mp3_metadata(args: &mut Vec<String>, conversion: &ConversionSettings) {
    let mp3 = &conversion.mp3;
    let fields = [
        ("title", mp3.title.as_str()),
        ("artist", mp3.artist.as_str()),
        ("album", mp3.album.as_str()),
        ("date", mp3.year.as_str()),
        ("comment", mp3.comment.as_str()),
        ("track", mp3.track.as_str()),
        ("genre", mp3.genre.as_str()),
    ];
    for (key, value) in fields {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            args.push("-metadata".to_owned());
            args.push(format!("{key}={trimmed}"));
        }
    }
}

/// Baut die vollständige FFmpeg-Argumentliste (ohne Programmnamen).
pub fn build_ffmpeg_args(request: &EncodeRequest<'_>) -> Result<Vec<String>, String> {
    if request.muxer.trim().is_empty() {
        return Err(format!(
            "Für den Codec '{}' ist kein unterstütztes Extraktionsformat bekannt. Bitte in den Ausgabeformaten die Konvertierung in ein Zielformat wählen.",
            request.track_codec
        ));
    }
    let input = path_str(request.input, "Quellpfad")?.to_owned();
    let output = path_str(request.output, "Zielpfad")?.to_owned();

    let mut args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-nostdin".to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
        "-i".to_owned(),
        input,
        "-map".to_owned(),
        format!("0:{}", request.stream_index),
        "-vn".to_owned(),
        "-sn".to_owned(),
        "-dn".to_owned(),
    ];

    match request.mode {
        OperationMode::Extract => {
            args.push("-c:a".to_owned());
            args.push("copy".to_owned());
            push_metadata_mode(&mut args, true);
            if request.muxer == "mp3" {
                args.push("-id3v2_version".to_owned());
                args.push("3".to_owned());
            }
        }
        OperationMode::Convert => {
            let conversion = request.conversion;
            match request.format {
                OutputFormat::Mp3 => {
                    let mp3 = &conversion.mp3;
                    let vbr = mp3.mode == BitrateMode::Vbr;
                    let encoder = select_mp3_encoder(request.capabilities, vbr)?;
                    args.push("-c:a".to_owned());
                    args.push(encoder.to_owned());
                    if vbr {
                        args.push("-q:a".to_owned());
                        args.push(mp3.vbr_quality.min(9).to_string());
                    } else {
                        args.push("-b:a".to_owned());
                        args.push(format!("{}k", mp3.bitrate_kbps));
                    }
                    push_channels(&mut args, mp3.channels);
                    push_sample_rate(&mut args, mp3.sample_rate);
                    push_metadata_mode(&mut args, mp3.copy_metadata);
                    push_mp3_metadata(&mut args, conversion);
                    args.push("-id3v2_version".to_owned());
                    args.push("3".to_owned());
                }
                OutputFormat::Flac => {
                    if !request.capabilities.has_flac {
                        return Err(
                            "Die verwendete FFmpeg-Installation enthält keinen FLAC-Encoder."
                                .to_owned(),
                        );
                    }
                    args.push("-c:a".to_owned());
                    args.push("flac".to_owned());
                    args.push("-compression_level".to_owned());
                    args.push(conversion.flac_compression.min(8).to_string());
                    push_channels(&mut args, conversion.channels);
                    push_sample_rate(&mut args, conversion.sample_rate);
                    push_metadata_mode(&mut args, conversion.copy_metadata);
                }
                OutputFormat::Wav => {
                    let encoder = if conversion.wav_bit_depth == 24 {
                        if !request.capabilities.has_pcm_s24le {
                            return Err(
                                "Die verwendete FFmpeg-Installation unterstützt kein 24-Bit-PCM."
                                    .to_owned(),
                            );
                        }
                        "pcm_s24le"
                    } else {
                        if !request.capabilities.has_pcm_s16le {
                            return Err(
                                "Die verwendete FFmpeg-Installation unterstützt kein 16-Bit-PCM."
                                    .to_owned(),
                            );
                        }
                        "pcm_s16le"
                    };
                    args.push("-c:a".to_owned());
                    args.push(encoder.to_owned());
                    push_channels(&mut args, conversion.channels);
                    push_sample_rate(&mut args, conversion.sample_rate);
                    push_metadata_mode(&mut args, conversion.copy_metadata);
                }
                OutputFormat::Aac => {
                    if !request.capabilities.has_aac {
                        return Err(
                            "Die verwendete FFmpeg-Installation enthält keinen AAC-Encoder (aac)."
                                .to_owned(),
                        );
                    }
                    args.push("-c:a".to_owned());
                    args.push("aac".to_owned());
                    args.push("-b:a".to_owned());
                    args.push(format!("{}k", conversion.lossy_bitrate_kbps));
                    push_channels(&mut args, conversion.channels);
                    push_sample_rate(&mut args, conversion.sample_rate);
                    push_metadata_mode(&mut args, conversion.copy_metadata);
                }
                OutputFormat::Opus => {
                    if !request.capabilities.has_libopus {
                        return Err(
                            "Die verwendete FFmpeg-Installation enthält keinen Opus-Encoder (libopus). Bitte eine andere FFmpeg-Version installieren oder ein anderes Zielformat wählen."
                                .to_owned(),
                        );
                    }
                    args.push("-c:a".to_owned());
                    args.push("libopus".to_owned());
                    args.push("-b:a".to_owned());
                    args.push(format!("{}k", conversion.lossy_bitrate_kbps));
                    push_channels(&mut args, conversion.channels);
                    // libopus unterstützt nur bestimmte Abtastraten.
                    if matches!(conversion.sample_rate, 8_000 | 12_000 | 16_000 | 24_000 | 48_000) {
                        push_sample_rate(&mut args, conversion.sample_rate);
                    }
                    push_metadata_mode(&mut args, conversion.copy_metadata);
                }
                OutputFormat::M4a => {
                    if !request.capabilities.has_aac {
                        return Err(
                            "Die verwendete FFmpeg-Installation enthält keinen AAC-Encoder (aac)."
                                .to_owned(),
                        );
                    }
                    args.push("-c:a".to_owned());
                    args.push("aac".to_owned());
                    args.push("-b:a".to_owned());
                    args.push(format!("{}k", conversion.lossy_bitrate_kbps));
                    push_channels(&mut args, conversion.channels);
                    push_sample_rate(&mut args, conversion.sample_rate);
                    push_metadata_mode(&mut args, conversion.copy_metadata);
                }
            }
        }
    }

    args.push("-f".to_owned());
    args.push(request.muxer.to_owned());
    args.push(output);
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Mp3Settings;

    fn full_capabilities() -> Capabilities {
        Capabilities {
            has_libmp3lame: true,
            has_libshine: true,
            has_libopus: true,
            has_flac: true,
            has_aac: true,
            has_pcm_s16le: true,
            has_pcm_s24le: true,
        }
    }

    fn args_for(
        mode: OperationMode,
        format: OutputFormat,
        conversion: &ConversionSettings,
        capabilities: &Capabilities,
        muxer: &str,
    ) -> Vec<String> {
        let input = Path::new("/tmp/Film1.mkv");
        let output = Path::new("/tmp/part.part");
        build_ffmpeg_args(&EncodeRequest {
            input,
            stream_index: 2,
            output,
            muxer,
            mode,
            format,
            conversion,
            capabilities,
            track_codec: "dts",
        })
        .unwrap()
    }

    fn contains_pair(args: &[String], first: &str, second: &str) -> bool {
        args.windows(2).any(|pair| pair[0] == first && pair[1] == second)
    }

    #[test]
    fn extract_uses_stream_copy() {
        let conversion = ConversionSettings::default();
        let caps = full_capabilities();
        let args = args_for(
            OperationMode::Extract,
            OutputFormat::Mp3,
            &conversion,
            &caps,
            "dts",
        );
        assert!(contains_pair(&args, "-c:a", "copy"));
        assert!(contains_pair(&args, "-map", "0:2"));
        assert!(contains_pair(&args, "-f", "dts"));
        assert!(contains_pair(&args, "-map_metadata", "0"));
        assert!(args.contains(&"-vn".to_owned()));
        assert!(contains_pair(&args, "-progress", "pipe:1"));
        assert_eq!(args.last().map(String::as_str), Some("/tmp/part.part"));
        assert!(!args.iter().any(|arg| arg.contains("libmp3lame")));
    }

    #[test]
    fn default_mp3_is_192k_cbr_with_lame() {
        let conversion = ConversionSettings::default();
        let caps = full_capabilities();
        let args = args_for(
            OperationMode::Convert,
            OutputFormat::Mp3,
            &conversion,
            &caps,
            "mp3",
        );
        assert!(contains_pair(&args, "-c:a", "libmp3lame"));
        assert!(contains_pair(&args, "-b:a", "192k"));
        assert!(!args.iter().any(|arg| arg == "-q:a"));
        assert!(contains_pair(&args, "-map_metadata", "0"));
        assert!(contains_pair(&args, "-f", "mp3"));
        assert!(contains_pair(&args, "-id3v2_version", "3"));
    }

    #[test]
    fn mp3_vbr_and_channel_settings() {
        let mut conversion = ConversionSettings::default();
        conversion.mp3.mode = BitrateMode::Vbr;
        conversion.mp3.vbr_quality = 0;
        conversion.mp3.channels = Channels::Mono;
        conversion.mp3.sample_rate = 44_100;
        conversion.mp3.artist = "Künstler".to_owned();
        conversion.mp3.title = "Titel".to_owned();
        conversion.mp3.copy_metadata = false;
        let caps = full_capabilities();
        let args = args_for(
            OperationMode::Convert,
            OutputFormat::Mp3,
            &conversion,
            &caps,
            "mp3",
        );
        assert!(contains_pair(&args, "-c:a", "libmp3lame"));
        assert!(contains_pair(&args, "-q:a", "0"));
        assert!(!args.iter().any(|arg| arg == "-b:a"));
        assert!(contains_pair(&args, "-ac", "1"));
        assert!(contains_pair(&args, "-ar", "44100"));
        assert!(contains_pair(&args, "-map_metadata", "-1"));
        assert!(contains_pair(&args, "-metadata", "artist=Künstler"));
        assert!(contains_pair(&args, "-metadata", "title=Titel"));
    }

    #[test]
    fn mp3_cbr_bitrates_and_stereo() {
        let mut caps = full_capabilities();
        caps.has_libmp3lame = false;
        caps.has_libshine = true;
        let mut conversion = ConversionSettings::default();
        conversion.mp3 = Mp3Settings {
            bitrate_kbps: 320,
            channels: Channels::Stereo,
            ..ConversionSettings::default().mp3
        };
        let args = args_for(
            OperationMode::Convert,
            OutputFormat::Mp3,
            &conversion,
            &caps,
            "mp3",
        );
        assert!(contains_pair(&args, "-c:a", "libshine"));
        assert!(contains_pair(&args, "-b:a", "320k"));
        assert!(contains_pair(&args, "-ac", "2"));
    }

    #[test]
    fn mp3_requires_encoder_with_clear_message() {
        let mut caps = full_capabilities();
        caps.has_libmp3lame = false;
        caps.has_libshine = false;
        let conversion = ConversionSettings::default();
        let error = select_mp3_encoder(&caps, false).unwrap_err();
        assert!(error.contains("libmp3lame"));

        let mut conversion_vbr = conversion.clone();
        conversion_vbr.mp3.mode = BitrateMode::Vbr;
        let error = build_ffmpeg_args(&EncodeRequest {
            input: Path::new("in.mkv"),
            stream_index: 1,
            output: Path::new("out.part"),
            muxer: "mp3",
            mode: OperationMode::Convert,
            format: OutputFormat::Mp3,
            conversion: &conversion_vbr,
            capabilities: &caps,
            track_codec: "dts",
        })
        .unwrap_err();
        assert!(error.contains("VBR"));
    }

    #[test]
    fn builds_flac_wav_aac_opus_and_m4a_args() {
        let conversion = ConversionSettings::default();
        let caps = full_capabilities();

        let flac = args_for(OperationMode::Convert, OutputFormat::Flac, &conversion, &caps, "flac");
        assert!(contains_pair(&flac, "-c:a", "flac"));
        assert!(contains_pair(&flac, "-compression_level", "5"));
        assert!(contains_pair(&flac, "-f", "flac"));

        let mut wav_conversion = conversion.clone();
        wav_conversion.wav_bit_depth = 24;
        let wav = args_for(OperationMode::Convert, OutputFormat::Wav, &wav_conversion, &caps, "wav");
        assert!(contains_pair(&wav, "-c:a", "pcm_s24le"));
        assert!(contains_pair(&wav, "-f", "wav"));

        let aac = args_for(OperationMode::Convert, OutputFormat::Aac, &conversion, &caps, "adts");
        assert!(contains_pair(&aac, "-c:a", "aac"));
        assert!(contains_pair(&aac, "-b:a", "192k"));
        assert!(contains_pair(&aac, "-f", "adts"));

        let opus = args_for(OperationMode::Convert, OutputFormat::Opus, &conversion, &caps, "opus");
        assert!(contains_pair(&opus, "-c:a", "libopus"));
        assert!(contains_pair(&opus, "-f", "opus"));

        let m4a = args_for(OperationMode::Convert, OutputFormat::M4a, &conversion, &caps, "ipod");
        assert!(contains_pair(&m4a, "-c:a", "aac"));
        assert!(contains_pair(&m4a, "-f", "ipod"));
    }

    #[test]
    fn opus_only_passes_supported_sample_rates() {
        let caps = full_capabilities();
        let mut conversion = ConversionSettings::default();
        conversion.sample_rate = 44_100;
        let args = args_for(OperationMode::Convert, OutputFormat::Opus, &conversion, &caps, "opus");
        assert!(!args.iter().any(|arg| arg == "-ar"));
        conversion.sample_rate = 48_000;
        let args = args_for(OperationMode::Convert, OutputFormat::Opus, &conversion, &caps, "opus");
        assert!(contains_pair(&args, "-ar", "48000"));
    }

    #[test]
    fn extract_targets_cover_required_codecs() {
        assert_eq!(extract_target_for_codec("dts"), Some(("dts", "dts")));
        assert_eq!(extract_target_for_codec("ac3"), Some(("ac3", "ac3")));
        assert_eq!(extract_target_for_codec("aac"), Some(("aac", "adts")));
        assert_eq!(extract_target_for_codec("pcm_s16le"), Some(("wav", "wav")));
        assert_eq!(extract_target_for_codec("unbekannt"), None);
        let (extension, muxer) = resolve_output_target(OperationMode::Extract, OutputFormat::Mp3, "weird-codec!");
        assert_eq!(extension, "weirdcodec");
        assert_eq!(muxer, "");
        let (extension, muxer) = resolve_output_target(OperationMode::Convert, OutputFormat::M4a, "dts");
        assert_eq!(extension, "m4a");
        assert_eq!(muxer, "ipod");
    }

    #[test]
    fn unknown_extract_codec_fails_with_clear_message() {
        let conversion = ConversionSettings::default();
        let caps = full_capabilities();
        let error = build_ffmpeg_args(&EncodeRequest {
            input: Path::new("in.mkv"),
            stream_index: 1,
            output: Path::new("out.part"),
            muxer: "",
            mode: OperationMode::Extract,
            format: OutputFormat::Mp3,
            conversion: &conversion,
            capabilities: &caps,
            track_codec: "exotisch",
        })
        .unwrap_err();
        assert!(error.contains("exotisch"));
        assert!(error.contains("Konvertierung"));
    }
}
