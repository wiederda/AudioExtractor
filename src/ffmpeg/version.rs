//! Versionserkennung und -vergleich für FFmpeg und ffprobe.

/// Geparste FFmpeg-/ffprobe-Version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Token aus der ersten Zeile der Versionsausgabe, z. B.
    /// `9.1-essentials_build-www.gyan.dev` oder `N-131092-g...`.
    pub raw: String,
    /// Numerische Version `(Major, Minor, Patch)`, sofern auswertbar.
    pub numeric: Option<(u32, u32, u32)>,
    /// `true` bei Git-Snapshots wie `N-131092-g...`.
    pub is_git_snapshot: bool,
}

impl Version {
    pub fn display(&self) -> String {
        if self.is_git_snapshot {
            format!("Entwicklungs-Build {}", self.raw)
        } else {
            match self.numeric {
                Some((major, minor, patch)) if patch > 0 => {
                    format!("{major}.{minor}.{patch}")
                }
                Some((major, minor, _)) => format!("{major}.{minor}"),
                None => self.raw.clone(),
            }
        }
    }
}

fn parse_component(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let start = *cursor;
    while *cursor < bytes.len() && bytes[*cursor].is_ascii_digit() {
        *cursor += 1;
    }
    if *cursor == start {
        return None;
    }
    std::str::from_utf8(&bytes[start..*cursor]).ok()?.parse().ok()
}

/// Liest eine numerische Version vom Anfang der Zeichenkette.
///
/// Ein führendes `n` vor einer Ziffer (z. B. `n9.1-latest`) sowie angehängte
/// Bezeichner (`-essentials_build`) werden toleriert. Für `N-...` oder rein
/// textuelle Bezeichnungen wird `None` geliefert.
pub fn parse_numeric_prefix(input: &str) -> Option<(u32, u32, u32)> {
    let trimmed = input.trim();
    let stripped = match trimmed.strip_prefix('n') {
        Some(rest) if rest.as_bytes().first().is_some_and(u8::is_ascii_digit) => rest,
        _ => trimmed,
    };
    let bytes = stripped.as_bytes();
    let mut cursor = 0;
    let major = parse_component(bytes, &mut cursor)?;
    let mut minor = 0;
    let mut patch = 0;
    if cursor < bytes.len() && bytes[cursor] == b'.' {
        let mut next = cursor + 1;
        if let Some(value) = parse_component(bytes, &mut next) {
            minor = value;
            cursor = next;
            if cursor < bytes.len() && bytes[cursor] == b'.' {
                let mut third = cursor + 1;
                if let Some(value) = parse_component(bytes, &mut third) {
                    patch = value;
                }
            }
        }
    }
    Some((major, minor, patch))
}

fn parse_version_token(output: &str, tool: &str) -> Option<Version> {
    let marker = format!("{tool} version ");
    let line = output.lines().find(|line| line.contains(&marker))?;
    let start = line.find(&marker)? + marker.len();
    let token = line[start..].split_whitespace().next()?.trim();
    if token.is_empty() {
        return None;
    }
    let numeric = parse_numeric_prefix(token);
    let is_git_snapshot = token.starts_with('N') && numeric.is_none();
    Some(Version {
        raw: token.to_owned(),
        numeric,
        is_git_snapshot,
    })
}

/// Parst die erste Zeile von `ffmpeg -version`.
pub fn parse_ffmpeg_version(output: &str) -> Option<Version> {
    parse_version_token(output, "ffmpeg")
}

/// Parst die erste Zeile von `ffprobe -version`.
pub fn parse_ffprobe_version(output: &str) -> Option<Version> {
    parse_version_token(output, "ffprobe")
}

/// Prüft, ob die verfügbare Version numerisch neuer als die installierte ist.
///
/// Bei Entwicklungs-Builds oder nicht auswertbaren Angaben wird `false`
/// geliefert; in diesen Fällen entscheidet bei verwalteten Installationen
/// der Prüfsummen-Fingerabdruck über ein Update.
pub fn is_newer_version(available_label: &str, installed: &Version) -> bool {
    if installed.is_git_snapshot {
        return false;
    }
    match (parse_numeric_prefix(available_label), installed.numeric) {
        (Some(available), Some(current)) => available > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_numeric_versions() {
        assert_eq!(parse_numeric_prefix("9.1-essentials_build-www.gyan.dev"), Some((9, 1, 0)));
        assert_eq!(parse_numeric_prefix("n9.1-latest-win64-gpl-9.1"), Some((9, 1, 0)));
        assert_eq!(parse_numeric_prefix("n8.1.2-2"), Some((8, 1, 2)));
        assert_eq!(parse_numeric_prefix("6.1.1-static"), Some((6, 1, 1)));
        assert_eq!(parse_numeric_prefix("nightly"), None);
        assert_eq!(parse_numeric_prefix("N-131092-gd54a7f7220"), None);
    }

    #[test]
    fn parses_ffmpeg_version_lines() {
        let release = "ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright (c) 2000-2026\nbuilt with gcc";
        let version = parse_ffmpeg_version(release).unwrap();
        assert_eq!(version.numeric, Some((9, 1, 0)));
        assert!(!version.is_git_snapshot);
        assert_eq!(version.display(), "9.1");

        let snapshot = "ffmpeg version N-131092-gd54a7f7220-20261229 Copyright (c) 2000-2026";
        let version = parse_ffmpeg_version(snapshot).unwrap();
        assert!(version.is_git_snapshot);
        assert_eq!(version.numeric, None);
        assert!(version.display().starts_with("Entwicklungs-Build N-131092"));

        let stable_tag = "ffmpeg version n9.1-latest-win64-gpl-9.1 Copyright (c) 2000-2026";
        assert_eq!(parse_ffmpeg_version(stable_tag).unwrap().numeric, Some((9, 1, 0)));

        assert!(parse_ffmpeg_version("kein passender Text").is_none());
    }

    #[test]
    fn parses_ffprobe_version_line() {
        let output = "ffprobe version 8.1.2-static Copyright (c) 2007-2026";
        let version = parse_ffprobe_version(output).unwrap();
        assert_eq!(version.numeric, Some((8, 1, 2)));
    }

    #[test]
    fn compares_versions() {
        let installed = parse_ffmpeg_version("ffmpeg version 8.1.2-static").unwrap();
        assert!(is_newer_version("9.1", &installed));
        assert!(!is_newer_version("8.1.2", &installed));
        assert!(!is_newer_version("8.0", &installed));

        let snapshot = parse_ffmpeg_version("ffmpeg version N-131092-gd54a7f7220").unwrap();
        assert!(!is_newer_version("9.1", &snapshot));
    }
}
