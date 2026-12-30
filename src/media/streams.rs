//! Datenmodelle für analysierte Mediendateien und Audiospuren.

use std::collections::BTreeMap;

/// Eine Audiospur innerhalb einer Videodatei.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AudioTrack {
    /// Absoluter Stream-Index in der Datei (für `-map 0:<index>`).
    pub index: usize,
    /// 0-basierte Nummer unter den Audiospuren (a:0, a:1, …).
    pub ordinal: usize,
    pub codec: String,
    pub codec_long: String,
    pub profile: Option<String>,
    pub channels: u32,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_rate: Option<u64>,
    pub duration: Option<f64>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub tags: BTreeMap<String, String>,
    /// Laufzeit-Auswahl; wird nicht in der Sitzung gespeichert.
    #[serde(default = "default_selected")]
    pub selected: bool,
}

fn default_selected() -> bool {
    true
}

impl AudioTrack {
    /// ISO-/ISO-639-2-Code in Kleinbuchstaben, falls vorhanden.
    pub fn language_code(&self) -> Option<String> {
        self.language
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "und")
            .map(|value| value.to_ascii_lowercase())
    }

    pub fn language_label(&self) -> String {
        match self.language_code() {
            Some(code) => language_name(&code),
            None => "Unbekannt".to_owned(),
        }
    }

    pub fn is_german(&self) -> bool {
        matches!(self.language_code().as_deref(), Some("de" | "deu" | "ger" | "german"))
    }

    pub fn channel_layout_label(&self) -> String {
        let layout = self.channel_layout.as_deref().unwrap_or("");
        if layout.is_empty() {
            channels_name(self.channels)
        } else {
            layout.to_owned()
        }
    }

    pub fn duration_label(&self) -> String {
        match self.duration {
            Some(seconds) => format_duration(seconds),
            None => "–".to_owned(),
        }
    }

    /// Kanallayout und Kanalanzahl, z. B. `5.1(side) (6 Kanäle)`.
    pub fn channels_label(&self) -> String {
        let layout = self.channel_layout_label();
        match self.channels {
            0 => layout,
            1 => format!("{layout} (1 Kanal)"),
            count => format!("{layout} ({count} Kanäle)"),
        }
    }

    pub fn sample_rate_label(&self) -> String {
        match self.sample_rate {
            Some(rate) => format!("{rate} Hz"),
            None => "–".to_owned(),
        }
    }

    pub fn bitrate_label(&self) -> String {
        match self.bit_rate {
            Some(bit_rate) if bit_rate >= 1000 => {
                format!("{} kbit/s", (bit_rate as f64 / 1000.0).round() as u64)
            }
            Some(bit_rate) => format!("{bit_rate} bit/s"),
            None => "–".to_owned(),
        }
    }

    pub fn title_or_fallback(&self) -> String {
        match self.title.as_deref() {
            Some(title) if !title.trim().is_empty() => title.trim().to_owned(),
            _ => format!("Spur {}", self.ordinal + 1),
        }
    }

    /// Alle Metadaten als lesbare `Schlüssel: Wert`-Liste.
    ///
    /// Sprache und Titel werden ausgelassen, da sie bereits als eigene
    /// Spalten angezeigt werden.
    pub fn metadata_summary(&self) -> String {
        let entries: Vec<String> = self
            .tags
            .iter()
            .filter(|(key, _)| {
                !key.eq_ignore_ascii_case("language") && !key.eq_ignore_ascii_case("title")
            })
            .map(|(key, value)| format!("{key}: {value}"))
            .collect();
        if entries.is_empty() {
            "–".to_owned()
        } else {
            entries.join(" · ")
        }
    }
}

/// Ergebnis der ffprobe-Analyse einer Videodatei.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MediaInfo {
    pub format_name: String,
    pub format_long_name: Option<String>,
    pub duration: Option<f64>,
    pub bit_rate: Option<u64>,
    pub size: Option<u64>,
    pub tags: BTreeMap<String, String>,
    pub tracks: Vec<AudioTrack>,
}

impl MediaInfo {
    pub fn container_label(&self) -> String {
        if let Some(long) = self.format_long_name.as_deref() {
            if !long.trim().is_empty() {
                return long.to_owned();
            }
        }
        self.format_name.clone()
    }

    pub fn duration_label(&self) -> String {
        match self.duration {
            Some(seconds) => format_duration(seconds),
            None => "–".to_owned(),
        }
    }

    pub fn sample_rate_label(&self, track: &AudioTrack) -> String {
        match track.sample_rate {
            Some(rate) => format!("{rate} Hz"),
            None => "–".to_owned(),
        }
    }

    pub fn metadata_summary(&self) -> String {
        if self.tags.is_empty() {
            return "–".to_owned();
        }
        self.tags
            .iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

pub fn channels_name(channels: u32) -> String {
    match channels {
        1 => "Mono (1 Kanal)".to_owned(),
        2 => "Stereo (2 Kanäle)".to_owned(),
        other => format!("{other} Kanäle"),
    }
}

/// Formatiert Sekunden als `H:MM:SS` bzw. `MM:SS`.
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "–".to_owned();
    }
    let total = seconds.round() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

/// Kürzt gebräuchliche ISO-639-2-Codes auf die zweibuchstabige Form
/// (z. B. `ger`/`deu` → `de`). Unbekannte Codes werden unverändert
/// kleingeschrieben zurückgegeben.
pub fn short_language_code(code: &str) -> String {
    let normalized = code.trim().to_ascii_lowercase();
    let short = match normalized.as_str() {
        "deu" | "ger" => "de",
        "eng" => "en",
        "fra" | "fre" => "fr",
        "spa" => "es",
        "ita" => "it",
        "por" => "pt",
        "nld" | "dut" => "nl",
        "pol" => "pl",
        "rus" => "ru",
        "jpn" => "ja",
        "zho" | "chi" => "zh",
        "kor" => "ko",
        "tur" => "tr",
        "swe" => "sv",
        "nor" => "no",
        "dan" => "da",
        "fin" => "fi",
        "ces" | "cze" => "cs",
        "hun" => "hu",
        "ell" | "gre" => "el",
        "ara" => "ar",
        "heb" => "he",
        "hin" => "hi",
        "tha" => "th",
        "ukr" => "uk",
        "ron" | "rum" => "ro",
        "bul" => "bg",
        other => other,
    };
    short.to_owned()
}

/// Liefert den Stream-Index der einzigen eindeutig erkannten deutschen
/// Audiospur, falls genau eine vorhanden ist.
pub fn recommended_track_index(tracks: &[AudioTrack]) -> Option<usize> {
    let mut german = tracks.iter().filter(|track| track.is_german());
    match (german.next(), german.next()) {
        (Some(track), None) => Some(track.index),
        _ => None,
    }
}

/// Überträgt ein Auswahlmuster auf eine andere Datei.
///
/// Zuerst wird über die Sprachcodes der ausgewählten Spuren abgeglichen.
/// Spuren ohne Sprachangabe (sowie Dateien, deren Quellspuren alle keine
/// Sprache tragen) werden ersatzweise über die Spurnummer (Position unter den
/// Audiospuren) zugeordnet. Liefert die Anzahl der ausgewählten Zielspuren.
pub fn apply_selection_pattern(source: &[AudioTrack], target: &mut [AudioTrack]) -> usize {
    use std::collections::HashSet;

    let selected: Vec<&AudioTrack> = source.iter().filter(|track| track.selected).collect();
    let selected_languages: HashSet<String> = selected
        .iter()
        .filter_map(|track| track.language_code())
        .collect();
    let selected_ordinals: HashSet<usize> = selected.iter().map(|track| track.ordinal).collect();

    let mut count = 0;
    for track in target.iter_mut() {
        track.selected = if selected.is_empty() {
            false
        } else if !selected_languages.is_empty() {
            match track.language_code() {
                Some(language) => selected_languages.contains(&language),
                None => selected_ordinals.contains(&track.ordinal),
            }
        } else {
            selected_ordinals.contains(&track.ordinal)
        };
        if track.selected {
            count += 1;
        }
    }
    count
}

/// Lesbare Bezeichnung für häufige Sprachcodes.
pub fn language_name(code: &str) -> String {
    let normalized = code.trim().to_ascii_lowercase();
    let name = match normalized.as_str() {
        "de" | "deu" | "ger" | "german" => "Deutsch",
        "en" | "eng" | "english" => "Englisch",
        "fr" | "fra" | "fre" | "french" => "Französisch",
        "es" | "spa" | "spanish" => "Spanisch",
        "it" | "ita" | "italian" => "Italienisch",
        "pt" | "por" | "portuguese" => "Portugiesisch",
        "nl" | "nld" | "dut" | "dutch" => "Niederländisch",
        "pl" | "pol" | "polish" => "Polnisch",
        "ru" | "rus" | "russian" => "Russisch",
        "ja" | "jpn" | "japanese" => "Japanisch",
        "zh" | "zho" | "chi" | "chinese" => "Chinesisch",
        "ko" | "kor" | "korean" => "Koreanisch",
        "tr" | "tur" | "turkish" => "Türkisch",
        "sv" | "swe" | "swedish" => "Schwedisch",
        "no" | "nor" | "norwegian" => "Norwegisch",
        "da" | "dan" | "danish" => "Dänisch",
        "fi" | "fin" | "finnish" => "Finnisch",
        "cs" | "ces" | "cze" | "czech" => "Tschechisch",
        "hu" | "hun" | "hungarian" => "Ungarisch",
        "el" | "ell" | "gre" | "greek" => "Griechisch",
        "ar" | "ara" | "arabic" => "Arabisch",
        "he" | "heb" | "hebrew" => "Hebräisch",
        "hi" | "hin" | "hindi" => "Hindi",
        "th" | "tha" | "thai" => "Thailändisch",
        "uk" | "ukr" | "ukrainian" => "Ukrainisch",
        "ro" | "ron" | "rum" | "romanian" => "Rumänisch",
        "bg" | "bul" | "bulgarian" => "Bulgarisch",
        "und" | "" => "Unbestimmt",
        _ => {
            return format!("{} ({})", code.trim(), normalized);
        }
    };
    format!("{name} ({normalized})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(59.4), "00:59");
        assert_eq!(format_duration(3600.0), "1:00:00");
        assert_eq!(format_duration(3725.0), "1:02:05");
        assert_eq!(format_duration(f64::NAN), "–");
    }

    #[test]
    fn recognizes_german_codes() {
        for code in ["de", "deu", "ger", "DE"] {
            assert!(language_name(code).starts_with("Deutsch"));
        }
        assert_eq!(short_language_code("ger"), "de");
        assert_eq!(short_language_code("eng"), "en");
    }

    fn track(index: usize, ordinal: usize, language: Option<&str>, selected: bool) -> AudioTrack {
        AudioTrack {
            index,
            ordinal,
            codec: "aac".to_owned(),
            codec_long: "AAC".to_owned(),
            profile: None,
            channels: 2,
            channel_layout: Some("stereo".to_owned()),
            sample_rate: Some(48_000),
            bit_rate: None,
            duration: Some(60.0),
            language: language.map(str::to_owned),
            title: None,
            tags: BTreeMap::new(),
            selected,
        }
    }

    #[test]
    fn transfer_selection_matches_language_before_ordinal() {
        let source = vec![
            track(1, 0, Some("en"), false),
            track(2, 1, Some("de"), true),
        ];
        let mut target = vec![
            track(1, 0, Some("de"), false),
            track(2, 1, Some("en"), false),
            track(3, 2, Some("fr"), false),
        ];
        assert_eq!(apply_selection_pattern(&source, &mut target), 1);
        assert!(target[0].selected);
        assert!(!target[1].selected);
        assert!(!target[2].selected);
    }

    #[test]
    fn transfer_selection_falls_back_to_ordinal_for_unknown_language() {
        let source = vec![
            track(1, 0, Some("de"), true),
            track(2, 1, Some("en"), false),
        ];
        let mut target = vec![
            track(3, 0, None, false),
            track(4, 1, None, false),
        ];
        assert_eq!(apply_selection_pattern(&source, &mut target), 1);
        assert!(target[0].selected);
        assert!(!target[1].selected);
    }

    #[test]
    fn transfer_selection_without_source_languages_uses_ordinals() {
        let source = vec![track(1, 1, None, true)];
        let mut target = vec![
            track(1, 0, Some("en"), false),
            track(2, 1, Some("de"), false),
        ];
        assert_eq!(apply_selection_pattern(&source, &mut target), 1);
        assert!(!target[0].selected);
        assert!(target[1].selected);
    }

    #[test]
    fn empty_selection_clears_target() {
        let source = vec![track(1, 0, Some("de"), false)];
        let mut target = vec![track(1, 0, Some("de"), true)];
        assert_eq!(apply_selection_pattern(&source, &mut target), 0);
        assert!(!target[0].selected);
    }

    #[test]
    fn recommends_only_unique_german_track() {
        let one = vec![
            track(1, 0, Some("en"), true),
            track(2, 1, Some("de"), true),
        ];
        assert_eq!(recommended_track_index(&one), Some(2));
        let two = vec![
            track(1, 0, Some("de"), true),
            track(2, 1, Some("ger"), true),
        ];
        assert_eq!(recommended_track_index(&two), None);
    }
}
