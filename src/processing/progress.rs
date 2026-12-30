//! Auswertung der FFmpeg-Fortschrittsausgabe (`-progress pipe:1`).

/// Fortschritt eines einzelnen Verarbeitungsvorgangs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobProgress {
    /// Prozentwert 0.0–100.0, falls die Gesamtdauer bekannt ist.
    pub percent: Option<f32>,
    pub out_time_seconds: Option<f64>,
    pub total_seconds: Option<f64>,
    /// Verarbeitungsgeschwindigkeit relativ zur Echtzeit (z. B. 2.5 für 2,5×).
    pub speed: Option<f32>,
}

/// Einzelner, bei `progress=continue|end` abgeschlossener Ausgabeblock.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressSnapshot {
    pub out_time_seconds: Option<f64>,
    pub speed: Option<f32>,
    pub finished: bool,
}

/// Sammelt Schlüssel-Wert-Zeilen aus der Fortschrittsausgabe von FFmpeg.
#[derive(Debug, Clone, Default)]
pub struct ProgressParser {
    pending_out_time: Option<f64>,
    pending_speed: Option<f32>,
}

impl ProgressParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Verarbeitet eine Zeile. Liefert nur dann einen Snapshot, wenn ein
    /// `progress=`-Block abgeschlossen wurde.
    pub fn push_line(&mut self, line: &str) -> Option<ProgressSnapshot> {
        let (key, value) = line.trim().split_once('=')?;
        let value = value.trim();
        match key {
            // FFmpeg gibt `out_time_us` und `out_time_ms` in Mikrosekunden aus.
            "out_time_us" | "out_time_ms" => {
                if let Ok(micros) = value.parse::<i64>() {
                    if micros >= 0 {
                        self.pending_out_time = Some(micros as f64 / 1_000_000.0);
                    }
                }
            }
            "out_time" => {
                if self.pending_out_time.is_none() {
                    self.pending_out_time = parse_out_time(value);
                }
            }
            "speed" => {
                self.pending_speed = value
                    .strip_suffix('x')
                    .or_else(|| value.strip_suffix('X'))
                    .and_then(|number| number.trim().parse::<f32>().ok())
                    .filter(|speed| speed.is_finite());
            }
            "progress" => {
                let finished = value == "end";
                let snapshot = ProgressSnapshot {
                    out_time_seconds: self.pending_out_time.take(),
                    speed: self.pending_speed.take(),
                    finished,
                };
                return Some(snapshot);
            }
            _ => {}
        }
        None
    }
}

fn parse_out_time(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty() || value.starts_with('-') {
        return None;
    }
    let mut parts = value.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let total = hours * 3600.0 + minutes * 60.0 + seconds;
    total.is_finite().then_some(total)
}

/// Berechnet den Prozentwert aus aktueller und gesamter Dauer.
///
/// Der Wert wird unter 100 % gehalten, solange FFmpeg nicht beendet ist.
pub fn compute_percent(out_time_seconds: f64, total_seconds: Option<f64>) -> Option<f32> {
    let total = total_seconds.filter(|value| value.is_finite() && *value > 0.0)?;
    if !out_time_seconds.is_finite() || out_time_seconds < 0.0 {
        return None;
    }
    let fraction = (out_time_seconds / total).clamp(0.0, 0.995);
    Some((fraction * 100.0) as f32)
}

/// Wandelt einen Parser-Snapshot in einen Fortschrittswert für die Oberfläche um.
pub fn snapshot_to_progress(snapshot: &ProgressSnapshot, total_seconds: Option<f64>) -> JobProgress {
    let total = total_seconds.filter(|value| value.is_finite() && *value > 0.0);
    let out_time = snapshot.out_time_seconds;
    let percent = out_time.and_then(|seconds| compute_percent(seconds, total));
    JobProgress {
        percent,
        out_time_seconds: out_time,
        total_seconds: total,
        speed: snapshot.speed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_progress_block_and_emits_on_progress_line() {
        let mut parser = ProgressParser::new();
        assert!(parser.push_line("frame=10").is_none());
        assert!(parser.push_line("out_time_us=2500000").is_none());
        assert!(parser.push_line("out_time_ms=2500000").is_none());
        assert!(parser.push_line("speed=1.50x").is_none());
        let snapshot = parser.push_line("progress=continue").unwrap();
        assert_eq!(snapshot.out_time_seconds, Some(2.5));
        assert_eq!(snapshot.speed, Some(1.5));
        assert!(!snapshot.finished);

        // Der nächste Block startet ohne Überbleibsel des vorherigen.
        let snapshot = parser.push_line("progress=continue").unwrap();
        assert_eq!(snapshot.out_time_seconds, None);
        assert_eq!(snapshot.speed, None);
    }

    #[test]
    fn parses_hms_out_time_fallback() {
        let mut parser = ProgressParser::new();
        parser.push_line("out_time=01:02:03.500000");
        let snapshot = parser.push_line("progress=end").unwrap();
        assert_eq!(snapshot.out_time_seconds, Some(3723.5));
        assert!(snapshot.finished);
    }

    #[test]
    fn ignores_negative_or_invalid_values() {
        let mut parser = ProgressParser::new();
        parser.push_line("out_time_us=-300");
        parser.push_line("out_time_ms=abc");
        parser.push_line("speed=N/A");
        let snapshot = parser.push_line("progress=continue").unwrap();
        assert_eq!(snapshot.out_time_seconds, None);
        assert_eq!(snapshot.speed, None);
    }

    #[test]
    fn computes_percent_with_clamping() {
        assert_eq!(compute_percent(5.0, Some(10.0)), Some(50.0));
        assert_eq!(compute_percent(20.0, Some(10.0)), Some(99.5));
        assert_eq!(compute_percent(0.0, Some(10.0)), Some(0.0));
        assert_eq!(compute_percent(5.0, None), None);
        assert_eq!(compute_percent(5.0, Some(0.0)), None);
        assert_eq!(compute_percent(f64::NAN, Some(10.0)), None);
    }

    #[test]
    fn converts_snapshot_to_job_progress() {
        let snapshot = ProgressSnapshot {
            out_time_seconds: Some(30.0),
            speed: Some(2.0),
            finished: false,
        };
        let progress = snapshot_to_progress(&snapshot, Some(120.0));
        assert_eq!(progress.percent, Some(25.0));
        assert_eq!(progress.total_seconds, Some(120.0));
        assert_eq!(progress.speed, Some(2.0));
    }
}
