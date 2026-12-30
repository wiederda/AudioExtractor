//! Parallele Verarbeitung der Aufträge mit begrenzter Anzahl an Arbeitsfäden.
//!
//! Jeder Auftrag erzeugt eine eindeutige Teildatei im Zielverzeichnis, die erst
//! nach erfolgreichem FFmpeg-Lauf veröffentlicht wird. Bei Abbruch oder Fehler
//! wird die Teildatei entfernt; eine vorhandene Zieldatei bleibt unangetastet.

use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rust_core_filesystem::safe_ops::{PublishOutcome, create_unique_part_file, publish_file};
use rust_core_process::execution::configure_hidden_console;

use crate::ffmpeg::detect::Capabilities;
use crate::media::extract::{EncodeRequest, build_ffmpeg_args};
use crate::processing::progress::{JobProgress, ProgressParser, snapshot_to_progress};
use crate::processing::queue::{JobRequest, RunSummary};

/// Ereignisse eines Verarbeitungslaufs. Werden über einen Rückruf an die
/// Oberfläche gemeldet (oder im Test gesammelt).
#[derive(Debug, Clone, PartialEq)]
pub enum WorkerEvent {
    Started { job_id: u64 },
    Progress { job_id: u64, progress: JobProgress },
    Finished { job_id: u64, output: PathBuf },
    Failed { job_id: u64, message: String },
    Cancelled { job_id: u64 },
    RunFinished { summary: RunSummary },
}

struct Shared {
    queue: VecDeque<JobRequest>,
    paused: bool,
    cancelled: bool,
    cancel_jobs: HashSet<u64>,
}

/// Steuerung eines laufenden Verarbeitungslaufs (Pause, Abbruch gesamt oder
/// je Auftrag). Alle Methoden sind threadsicher.
#[derive(Clone)]
pub struct RunControl {
    shared: Arc<(Mutex<Shared>, Condvar)>,
}

impl RunControl {
    fn new(queue: VecDeque<JobRequest>) -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(Shared {
                    queue,
                    paused: false,
                    cancelled: false,
                    cancel_jobs: HashSet::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Hält den Start neuer Aufträge an. Bereits laufende Aufträge werden
    /// technisch bedingt zu Ende geführt.
    pub fn pause(&self) {
        self.lock().paused = true;
    }

    /// Setzt die Verarbeitung wartender Aufträge fort.
    pub fn resume(&self) {
        self.lock().paused = false;
        self.shared.1.notify_all();
    }

    /// Wechselt zwischen Pause und Fortsetzen; liefert den neuen Pausenzustand.
    pub fn toggle_pause(&self) -> bool {
        let mut shared = self.lock();
        shared.paused = !shared.paused;
        let paused = shared.paused;
        drop(shared);
        self.shared.1.notify_all();
        paused
    }

    pub fn is_paused(&self) -> bool {
        self.lock().paused
    }

    /// Bricht alle wartenden und laufenden Aufträge ab.
    pub fn cancel_all(&self) {
        let mut shared = self.lock();
        shared.cancelled = true;
        drop(shared);
        self.shared.1.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.lock().cancelled
    }

    /// Markiert einen einzelnen Auftrag zum Abbruch.
    pub fn cancel_job(&self, job_id: u64) {
        self.lock().cancel_jobs.insert(job_id);
        // Im Pausenzustand wartende Arbeitsfäden aufwecken, damit einzeln
        // abgebrochene Aufträge entnommen und gemeldet werden.
        self.shared.1.notify_all();
    }

    pub fn is_job_cancelled(&self, job_id: u64) -> bool {
        self.lock().cancel_jobs.contains(&job_id)
    }

    fn take_job_cancel(&self, job_id: u64) -> bool {
        self.lock().cancel_jobs.remove(&job_id)
    }

    /// Liefert den nächsten Auftrag; blockiert bei Pause und kehrt bei Abbruch
    /// oder leerer Warteschlange mit `None` zurück.
    fn next_job(&self) -> Option<JobRequest> {
        let mut shared = self.lock();
        loop {
            if shared.cancelled {
                return None;
            }
            // Einzeln abgebrochene Aufträge werden auch im Pausenzustand
            // entnommen, damit sie als abgebrochen gemeldet werden und der Lauf
            // anschließend enden kann.
            if let Some(index) = shared
                .queue
                .iter()
                .position(|job| shared.cancel_jobs.contains(&job.id))
            {
                return shared.queue.remove(index);
            }
            // Ist die Warteschlange leer, endet der Arbeitsfaden auch dann,
            // wenn die Verarbeitung pausiert ist.
            if shared.queue.is_empty() {
                return None;
            }
            if !shared.paused {
                return shared.queue.pop_front();
            }
            shared = self
                .shared
                .1
                .wait(shared)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

/// Startet einen Verarbeitungslauf mit höchstens `max_parallel` Arbeitsfäden.
///
/// Die Funktion kehrt sofort zurück; der Fortschritt wird ausschließlich über
/// `events` gemeldet. Der zurückgegebene Join-Handle liefert die
/// Zusammenfassung, sobald alle Arbeitsfäden beendet sind.
pub fn spawn_run(
    ffmpeg: PathBuf,
    capabilities: Capabilities,
    jobs: Vec<JobRequest>,
    max_parallel: usize,
    events: Arc<dyn Fn(WorkerEvent) + Send + Sync>,
) -> (RunControl, JoinHandle<RunSummary>) {
    let total = jobs.len();
    let queue: VecDeque<JobRequest> = jobs.into_iter().collect();
    let control = RunControl::new(queue);
    let workers = max_parallel.max(1).min(total.max(1));

    let counted_summary: Arc<Mutex<RunSummary>> = Arc::new(Mutex::new(RunSummary {
        total,
        ..RunSummary::default()
    }));
    let worker_events: Arc<dyn Fn(WorkerEvent) + Send + Sync> = {
        let base = Arc::clone(&events);
        let summary = Arc::clone(&counted_summary);
        Arc::new(move |event: WorkerEvent| {
            {
                let mut counts = summary
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                match &event {
                    WorkerEvent::Finished { .. } => counts.succeeded += 1,
                    WorkerEvent::Failed { .. } => counts.failed += 1,
                    WorkerEvent::Cancelled { .. } => counts.cancelled += 1,
                    _ => {}
                }
            }
            base(event);
        })
    };

    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        let control = control.clone();
        let ffmpeg = ffmpeg.clone();
        let capabilities = capabilities.clone();
        let worker_events = Arc::clone(&worker_events);
        handles.push(thread::spawn(move || {
            worker_loop(&control, &ffmpeg, &capabilities, &worker_events);
        }));
    }

    let coordinator_control = control.clone();
    let coordinator = thread::spawn(move || {
        for handle in handles {
            let _ = handle.join();
        }
        // Noch wartende Aufträge (Abbruch) gelten als abgebrochen.
        let remaining: Vec<JobRequest> = {
            let mut shared = coordinator_control.lock();
            shared.queue.drain(..).collect()
        };
        for job in remaining {
            worker_events(WorkerEvent::Cancelled { job_id: job.id });
        }
        let summary = *counted_summary
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        events(WorkerEvent::RunFinished { summary });
        summary
    });
    (control, coordinator)
}

fn worker_loop(
    control: &RunControl,
    ffmpeg: &Path,
    capabilities: &Capabilities,
    events: &Arc<dyn Fn(WorkerEvent) + Send + Sync>,
) {
    while let Some(job) = control.next_job() {
        if control.is_cancelled() || control.take_job_cancel(job.id) {
            events(WorkerEvent::Cancelled { job_id: job.id });
            continue;
        }
        run_job(control, ffmpeg, capabilities, &job, events);
    }
}

fn remove_part_file(part: &Path) {
    let _ = std::fs::remove_file(part);
}

fn set_world_readable(part: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(part, std::fs::Permissions::from_mode(0o644));
    }
    #[cfg(not(unix))]
    {
        let _ = part;
    }
}

/// Führt einen einzelnen Auftrag aus und meldet Fortschritt sowie Ergebnis.
fn run_job(
    control: &RunControl,
    ffmpeg: &Path,
    capabilities: &Capabilities,
    job: &JobRequest,
    events: &Arc<dyn Fn(WorkerEvent) + Send + Sync>,
) {
    events(WorkerEvent::Started { job_id: job.id });

    if let Some(parent) = job.output.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        events(WorkerEvent::Failed {
            job_id: job.id,
            message: format!(
                "Das Zielverzeichnis '{}' konnte nicht erstellt werden: {error}",
                parent.display()
            ),
        });
        return;
    }

    let (part, file) = match create_unique_part_file(&job.output) {
        Ok(pair) => pair,
        Err(error) => {
            events(WorkerEvent::Failed {
                job_id: job.id,
                message: format!(
                    "Die temporäre Ausgabedatei zu '{}' konnte nicht erstellt werden: {error}",
                    job.output.display()
                ),
            });
            return;
        }
    };
    // Die Datei wird von FFmpeg selbst geschrieben.
    drop(file);
    set_world_readable(&part);

    let args = match build_ffmpeg_args(&EncodeRequest {
        input: &job.input,
        stream_index: job.stream_index,
        output: &part,
        muxer: &job.muxer,
        mode: job.mode,
        format: job.format,
        conversion: &job.conversion,
        capabilities,
        track_codec: &job.codec,
    }) {
        Ok(args) => args,
        Err(message) => {
            remove_part_file(&part);
            events(WorkerEvent::Failed {
                job_id: job.id,
                message,
            });
            return;
        }
    };

    let mut command = Command::new(ffmpeg);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_console(&mut command);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            remove_part_file(&part);
            events(WorkerEvent::Failed {
                job_id: job.id,
                message: format!("FFmpeg konnte nicht gestartet werden: {error}"),
            });
            return;
        }
    };

    let duration = job.duration;
    let progress_rx = {
        let (sender, receiver) = std::sync::mpsc::channel::<JobProgress>();
        match child.stdout.take() {
            Some(stdout) => {
                thread::spawn(move || {
                    let mut parser = ProgressParser::new();
                    let reader = BufReader::new(stdout);
                    for line in reader.lines().map_while(Result::ok) {
                        if let Some(snapshot) = parser.push_line(&line) {
                            let progress = snapshot_to_progress(&snapshot, duration);
                            if sender.send(progress).is_err() {
                                break;
                            }
                        }
                    }
                });
            }
            None => {}
        }
        receiver
    };

    let stderr_lines: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
    let stderr_thread = child.stderr.take().map(|stderr| {
        let lines = Arc::clone(&stderr_lines);
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let mut guard = lines.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if guard.len() >= 24 {
                    guard.pop_front();
                }
                guard.push_back(trimmed.to_owned());
            }
        })
    });

    let mut last_percent: Option<f32> = None;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut cancelled = false;
    let mut wait_error: Option<String> = None;

    let exit_status = loop {
        while let Ok(progress) = progress_rx.try_recv() {
            let now = Instant::now();
            let percent_changed = match (progress.percent, last_percent) {
                (Some(current), Some(previous)) => (current - previous).abs() >= 0.1,
                (Some(_), None) => true,
                _ => false,
            };
            if percent_changed && (now.duration_since(last_emit) >= Duration::from_millis(120) || last_percent.is_none()) {
                last_percent = progress.percent;
                last_emit = now;
                events(WorkerEvent::Progress {
                    job_id: job.id,
                    progress,
                });
            }
        }

        if control.is_cancelled() || control.is_job_cancelled(job.id) {
            cancelled = true;
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }

        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(error) => {
                wait_error = Some(format!("Der FFmpeg-Prozess konnte nicht überwacht werden: {error}"));
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    // Letzte Fortschrittsmeldungen übernehmen, bevor die Kanäle geschlossen werden.
    while let Ok(progress) = progress_rx.try_recv() {
        events(WorkerEvent::Progress {
            job_id: job.id,
            progress,
        });
    }
    if let Some(thread) = stderr_thread {
        let _ = thread.join();
    }

    if cancelled {
        remove_part_file(&part);
        events(WorkerEvent::Cancelled { job_id: job.id });
        return;
    }
    if let Some(message) = wait_error {
        remove_part_file(&part);
        events(WorkerEvent::Failed {
            job_id: job.id,
            message,
        });
        return;
    }

    let status = match exit_status {
        Some(status) => status,
        None => {
            remove_part_file(&part);
            events(WorkerEvent::Failed {
                job_id: job.id,
                message: "FFmpeg wurde unerwartet beendet.".to_owned(),
            });
            return;
        }
    };

    if !status.success() {
        let stderr = {
            let guard = stderr_lines.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.iter().cloned().collect::<Vec<_>>().join("\n")
        };
        let message = friendly_ffmpeg_error(&stderr, status.code());
        remove_part_file(&part);
        events(WorkerEvent::Failed {
            job_id: job.id,
            message,
        });
        return;
    }

    match publish_file(&part, &job.output, job.overwrite) {
        Ok(PublishOutcome::Published) => {
            events(WorkerEvent::Finished {
                job_id: job.id,
                output: job.output.clone(),
            });
        }
        Ok(PublishOutcome::AlreadyExists) => {
            remove_part_file(&part);
            events(WorkerEvent::Failed {
                job_id: job.id,
                message: format!(
                    "Die Ausgabedatei '{}' existiert bereits und wurde nicht überschrieben. Bitte Überschreiben erlauben oder einen anderen Dateinamen wählen.",
                    job.output.display()
                ),
            });
        }
        Err(error) => {
            remove_part_file(&part);
            events(WorkerEvent::Failed {
                job_id: job.id,
                message: format!(
                    "Die fertige Ausgabedatei konnte nicht nach '{}' verschoben werden: {error}",
                    job.output.display()
                ),
            });
        }
    }
}

/// Übersetzt eine FFmpeg-Fehlermeldung in eine verständliche deutsche Meldung.
pub fn friendly_ffmpeg_error(stderr: &str, exit_code: Option<i32>) -> String {
    let lower = stderr.to_ascii_lowercase();
    let detail = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty());

    if lower.contains("no such file or directory") {
        return "Die Quelldatei wurde nicht gefunden oder konnte nicht geöffnet werden.".to_owned();
    }
    if lower.contains("permission denied") || lower.contains("access is denied") {
        return "Auf die Quelldatei oder den Zielordner konnte nicht zugegriffen werden (Zugriff verweigert).".to_owned();
    }
    if lower.contains("no space left on device") || lower.contains("disk full") {
        return "Auf dem Zieldatenträger ist nicht genügend Speicherplatz verfügbar.".to_owned();
    }
    if lower.contains("invalid data found when processing input")
        || lower.contains("moov atom not found")
        || lower.contains("error opening input")
    {
        let suffix = detail.map(|line| format!(" ({line})")).unwrap_or_default();
        return format!("Die Quelldatei enthält ungültige Daten oder wird nicht unterstützt{suffix}.");
    }
    if lower.contains("matches no streams") || lower.contains("does not contain any stream") {
        return "Die ausgewählte Audiospur wurde in der Quelldatei nicht gefunden.".to_owned();
    }
    if lower.contains("unknown encoder") || lower.contains("encoder not found") {
        let suffix = detail.map(|line| format!(" ({line})")).unwrap_or_default();
        return format!(
            "Der benötigte Encoder ist in der verwendeten FFmpeg-Installation nicht verfügbar{suffix}. Bitte die FFmpeg-Verwaltung prüfen oder ein anderes Zielformat wählen."
        );
    }
    if lower.contains("decoder") && (lower.contains("not found") || lower.contains("unknown")) {
        return "Für den Audiocodec dieser Spur ist kein passender Decoder in der FFmpeg-Installation vorhanden. Bitte die Spur unverändert extrahieren (Stream Copy).".to_owned();
    }
    if lower.contains("conversion failed") || lower.contains("not supported") && lower.contains("stream") {
        return "Die gewählte Umwandlung wird von FFmpeg nicht unterstützt. Bitte andere Einstellungen oder ein anderes Zielformat wählen.".to_owned();
    }
    if lower.contains("invalid argument") {
        let suffix = detail.map(|line| format!(" ({line})")).unwrap_or_default();
        return format!("FFmpeg hat ungültige Einstellungen erhalten{suffix}. Bitte die Ausgabe-Einstellungen prüfen.");
    }
    match detail {
        Some(line) => format!("FFmpeg wurde mit einem Fehler beendet: {line}"),
        None => match exit_code {
            Some(code) => format!("FFmpeg wurde mit einem Fehler beendet (Exit-Code {code})."),
            None => "FFmpeg wurde unerwartet beendet, ohne eine Fehlermeldung auszugeben.".to_owned(),
        },
    }
}

/// Formatiert eine Bytegröße für Fortschrittsanzeigen (z. B. `123,4 MB`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_ffmpeg_errors_to_german_messages() {
        assert!(friendly_ffmpeg_error("file.mkv: No such file or directory", Some(1)).contains("nicht gefunden"));
        assert!(friendly_ffmpeg_error("Permission denied", Some(1)).contains("Zugriff verweigert"));
        assert!(friendly_ffmpeg_error("No space left on device", Some(1)).contains("Speicherplatz"));
        assert!(friendly_ffmpeg_error("Invalid data found when processing input", Some(1)).contains("ungültige Daten"));
        assert!(
            friendly_ffmpeg_error("Stream map '0:5' matches no streams.", Some(1)).contains("Audiospur")
        );
        assert!(friendly_ffmpeg_error("Unknown encoder 'libmp3lame'", Some(1)).contains("Encoder"));
        let generic = friendly_ffmpeg_error("Etwas anderes ist schiefgelaufen", Some(2));
        assert!(generic.contains("Etwas anderes ist schiefgelaufen"));
        assert!(generic.contains("Fehler"));
        assert!(friendly_ffmpeg_error("", None).contains("ohne eine Fehlermeldung"));
    }

    #[test]
    fn formats_byte_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2,0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5,0 MB");
    }

    #[test]
    fn control_toggles_pause_and_cancel_flags() {
        let control = RunControl::new(VecDeque::new());
        assert!(!control.is_paused());
        assert!(control.toggle_pause());
        assert!(control.is_paused());
        assert!(!control.toggle_pause());
        assert!(!control.is_paused());
        control.cancel_job(4);
        assert!(control.is_job_cancelled(4));
        assert!(control.take_job_cancel(4));
        assert!(!control.is_job_cancelled(4));
        control.cancel_all();
        assert!(control.is_cancelled());
        assert!(control.next_job().is_none());
    }

    fn dummy_job(id: u64) -> JobRequest {
        JobRequest {
            id,
            file_id: 1,
            input: PathBuf::from("eingabe.mkv"),
            stream_index: 1,
            track_ordinal: 0,
            track_label: "Spur 1 · Deutsch · aac".to_owned(),
            codec: "aac".to_owned(),
            duration: Some(10.0),
            output: PathBuf::from(format!("ausgabe_{id}.aac")),
            mode: crate::config::OperationMode::Extract,
            format: crate::config::OutputFormat::Mp3,
            muxer: "adts".to_owned(),
            conversion: crate::config::ConversionSettings::default(),
            overwrite: false,
        }
    }

    #[test]
    fn paused_queue_ends_when_empty() {
        let control = RunControl::new(VecDeque::new());
        control.pause();
        assert!(control.next_job().is_none());
    }

    #[test]
    fn individually_cancelled_jobs_are_popped_even_while_paused() {
        let control = RunControl::new(VecDeque::from(vec![dummy_job(1), dummy_job(2)]));
        control.pause();
        control.cancel_job(2);
        let job = control.next_job().expect("abgebrochener Auftrag muss entnommen werden");
        assert_eq!(job.id, 2);
        assert!(control.take_job_cancel(2));
        // Auftrag 1 ist nicht abgebrochen und bleibt wegen der Pause in der Warteschlange.
        control.cancel_job(1);
        let job = control.next_job().expect("zweiter abgebrochener Auftrag");
        assert_eq!(job.id, 1);
        assert!(control.next_job().is_none());
    }

    #[test]
    fn empty_run_finishes_immediately_with_summary() {
        let events: Arc<Mutex<Vec<WorkerEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let callback: Arc<dyn Fn(WorkerEvent) + Send + Sync> = Arc::new(move |event| {
            sink.lock().unwrap().push(event);
        });
        let (_control, handle) = spawn_run(
            PathBuf::from("ffmpeg"),
            Capabilities::default(),
            Vec::new(),
            2,
            callback,
        );
        let summary = handle.join().unwrap();
        assert_eq!(summary, RunSummary::default());
    }
}
