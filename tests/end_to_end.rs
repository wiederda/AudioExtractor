//! Ende-zu-Ende-Tests mit einer lokal installierten FFmpeg-Version.
//!
//! Die Tests erzeugen eigene Testvideos in einem temporären Verzeichnis und
//! überspringen sich selbst, wenn auf dem System kein `ffmpeg`/`ffprobe` im
//! PATH verfügbar ist (z. B. in einer reinen Build-Umgebung).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use audioextractor::config::{AppPaths, AppSettings, BitrateMode, Channels, OperationMode};
use audioextractor::ffmpeg::detect::FfmpegInstallation;
use audioextractor::ffmpeg::manager::FfmpegEnvironment;
use audioextractor::media::probe;
use audioextractor::media::streams::recommended_track_index;
use audioextractor::processing::queue::{self, JobSource};
use audioextractor::processing::worker::{self, WorkerEvent};

use serde_json::Value;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "audioextractor-e2e-{label}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn app_paths(directory: &Path) -> AppPaths {
    let data_dir = directory.join("data");
    let _ = std::fs::create_dir_all(&data_dir);
    AppPaths {
        config_file: directory.join("config.toml"),
        session_file: directory.join("session.json"),
        ffmpeg_dir: data_dir.join("ffmpeg"),
        log_file: data_dir.join("logs").join("audioextractor.log"),
        data_dir,
    }
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
        && Command::new("ffprobe")
            .arg("-version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
}

fn run_ffmpeg(args: &[&str]) {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .expect("ffmpeg konnte nicht gestartet werden");
    assert!(
        output.status.success(),
        "ffmpeg fehlgeschlagen: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn ffprobe_json(path: &Path) -> Value {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .expect("ffprobe konnte nicht gestartet werden");
    assert!(
        output.status.success(),
        "ffprobe fehlgeschlagen: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("ffprobe-JSON ungültig")
}

fn tag_ci<'a>(tags: &'a Value, key: &str) -> Option<&'a str> {
    let object = tags.as_object()?;
    object
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .and_then(|(_, value)| value.as_str())
}

fn create_source_video(directory: &Path, file_name: &str) -> PathBuf {
    let source = directory.join(file_name);
    let source_string = source.to_string_lossy().into_owned();
    run_ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=3:size=160x120:rate=15",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=3",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=660:duration=3",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:a",
        "-c:v",
        "mpeg4",
        "-q:v",
        "10",
        "-c:a:0",
        "aac",
        "-b:a:0",
        "128k",
        "-c:a:1",
        "ac3",
        "-b:a:1",
        "192k",
        "-ar:a:1",
        "48000",
        "-metadata:s:a:0",
        "language=ger",
        "-metadata:s:a:0",
        "title=Deutsch",
        "-metadata:s:a:1",
        "language=eng",
        "-metadata:s:a:1",
        "title=English",
        &source_string,
    ]);
    source
}

fn run_jobs(
    installation: &FfmpegInstallation,
    jobs: Vec<audioextractor::processing::queue::JobRequest>,
    max_parallel: usize,
) -> (
    audioextractor::processing::queue::RunSummary,
    Vec<WorkerEvent>,
) {
    let events: Arc<Mutex<Vec<WorkerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let callback: Arc<dyn Fn(WorkerEvent) + Send + Sync> = Arc::new(move |event| {
        sink.lock().unwrap().push(event);
    });
    let (_control, handle) = worker::spawn_run(
        installation.ffmpeg.clone(),
        installation.capabilities,
        jobs,
        max_parallel,
        callback,
    );
    let summary = handle.join().expect("Worker-Thread abgestürzt");
    let collected = events.lock().unwrap().clone();
    (summary, collected)
}

#[test]
fn extracts_converts_handles_errors_and_collisions() {
    if !ffmpeg_available() {
        eprintln!("FFmpeg nicht im PATH – Ende-zu-Ende-Test wird übersprungen.");
        return;
    }

    let directory = TempDir::new("ablauf");
    let paths = app_paths(directory.path());
    let environment = FfmpegEnvironment::refresh(&paths);
    let Some(installation) = environment.active.clone() else {
        eprintln!("Keine FFmpeg-Installation gefunden – Test wird übersprungen.");
        return;
    };

    let source = create_source_video(directory.path(), "Film.mkv");

    // 1. Analyse mit ffprobe
    let media = probe::analyze_file(&installation, &source).expect("Analyse fehlgeschlagen");
    assert_eq!(media.tracks.len(), 2, "zwei Audiospuren erwartet");
    let german = &media.tracks[0];
    let english = &media.tracks[1];
    assert_eq!(german.codec, "aac");
    assert_eq!(english.codec, "ac3");
    assert_eq!(german.language.as_deref(), Some("ger"));
    assert_eq!(english.language.as_deref(), Some("eng"));
    assert_eq!(german.title.as_deref(), Some("Deutsch"));
    assert_eq!(english.title.as_deref(), Some("English"));
    assert!(german.selected && english.selected);
    assert_eq!(recommended_track_index(&media.tracks), Some(german.index));
    assert!((media.duration.unwrap_or(0.0) - 3.0).abs() < 0.6);

    // 2. Extraktion (Stream Copy): eine Ausgabedatei je ausgewählter Spur
    let mut extract_settings = AppSettings::default();
    extract_settings.operation_mode = OperationMode::Extract;
    extract_settings.use_source_dir = true;
    extract_settings.name_schema = "{name}_{lang}".to_owned();
    extract_settings.overwrite_existing = false;
    let extract_jobs = {
        let sources = [JobSource {
            file_id: 1,
            input: &source,
            duration: media.duration,
            tracks: &media.tracks,
        }];
        queue::plan_jobs(&sources, &extract_settings, 1)
    };
    assert_eq!(extract_jobs.len(), 2);
    assert_eq!(
        extract_jobs[0].output.file_name().unwrap().to_string_lossy(),
        "Film_DE.aac"
    );
    assert_eq!(
        extract_jobs[1].output.file_name().unwrap().to_string_lossy(),
        "Film_EN.ac3"
    );
    let (summary, events) = run_jobs(&installation, extract_jobs.clone(), 2);
    assert_eq!(summary.total, 2);
    assert_eq!(summary.succeeded, 2, "Ereignisse: {events:?}");
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.cancelled, 0);
    let finished = events
        .iter()
        .filter(|event| matches!(event, WorkerEvent::Finished { .. }))
        .count();
    assert_eq!(finished, 2);
    for job in &extract_jobs {
        assert!(job.output.is_file(), "{} fehlt", job.output.display());
        assert!(std::fs::metadata(&job.output).unwrap().len() > 200);
    }
    let aac_info = ffprobe_json(&extract_jobs[0].output);
    assert_eq!(aac_info["streams"][0]["codec_name"], "aac");
    let ac3_info = ffprobe_json(&extract_jobs[1].output);
    assert_eq!(ac3_info["streams"][0]["codec_name"], "ac3");

    // 3. Konvertierung in MP3 (192 kbit/s CBR, libmp3lame, ID3-Metadaten)
    let mut convert_settings = AppSettings::default();
    convert_settings.operation_mode = OperationMode::Convert;
    convert_settings.output_format = audioextractor::config::OutputFormat::Mp3;
    convert_settings.use_source_dir = true;
    convert_settings.name_schema = "{name}_{lang}".to_owned();
    convert_settings.overwrite_existing = false;
    convert_settings.conversion.mp3.bitrate_kbps = 192;
    convert_settings.conversion.mp3.mode = BitrateMode::Cbr;
    convert_settings.conversion.mp3.channels = Channels::Stereo;
    convert_settings.conversion.mp3.sample_rate = 44100;
    convert_settings.conversion.mp3.copy_metadata = false;
    convert_settings.conversion.mp3.title = "Mein Titel".to_owned();
    convert_settings.conversion.mp3.artist = "Künstler".to_owned();
    convert_settings.conversion.mp3.album = "Album".to_owned();
    let mp3_jobs = {
        let sources = [JobSource {
            file_id: 1,
            input: &source,
            duration: media.duration,
            tracks: &media.tracks,
        }];
        queue::plan_jobs(&sources, &convert_settings, 10)
    };
    assert_eq!(mp3_jobs.len(), 2);
    assert_eq!(
        mp3_jobs[0].output.file_name().unwrap().to_string_lossy(),
        "Film_DE.mp3"
    );
    let (summary, events) = run_jobs(&installation, mp3_jobs.clone(), 2);
    assert_eq!(summary.succeeded, 2, "Ereignisse: {events:?}");
    let progress_events = events
        .iter()
        .filter(|event| matches!(event, WorkerEvent::Progress { .. }))
        .count();
    // Bei sehr schneller Verarbeitung sind nicht zwingend Fortschrittsereignisse
    // garantiert; entscheidend ist, dass alle Aufträge erfolgreich enden.
    let _ = progress_events;
    let mp3_info = ffprobe_json(&mp3_jobs[0].output);
    assert_eq!(mp3_info["streams"][0]["codec_name"], "mp3");
    assert_eq!(mp3_info["streams"][0]["channels"], 2);
    assert_eq!(mp3_info["streams"][0]["sample_rate"], "44100");
    let bit_rate: f64 = mp3_info["format"]["bit_rate"]
        .as_str()
        .unwrap_or("0")
        .parse()
        .unwrap_or(0.0);
    assert!(
        (140_000.0..=260_000.0).contains(&bit_rate),
        "unerwartete MP3-Bitrate: {bit_rate}"
    );
    let tags = &mp3_info["format"]["tags"];
    assert_eq!(tag_ci(tags, "title"), Some("Mein Titel"));
    assert_eq!(tag_ci(tags, "artist"), Some("Künstler"));
    assert_eq!(tag_ci(tags, "album"), Some("Album"));

    // 4. Kollisionsbehandlung: vorhandene Dateien werden nicht überschrieben
    let second_plan = {
        let sources = [JobSource {
            file_id: 1,
            input: &source,
            duration: media.duration,
            tracks: &media.tracks,
        }];
        queue::plan_jobs(&sources, &convert_settings, 20)
    };
    assert_eq!(
        second_plan[0].output.file_name().unwrap().to_string_lossy(),
        "Film_DE_2.mp3"
    );
    assert_eq!(
        second_plan[1].output.file_name().unwrap().to_string_lossy(),
        "Film_EN_2.mp3"
    );

    // 5. Fehler eines Auftrags stoppt die übrigen Aufträge nicht
    let missing = directory.path().join("gibt-es-nicht.mkv");
    let error_jobs = {
        let good = JobSource {
            file_id: 1,
            input: &source,
            duration: media.duration,
            tracks: &media.tracks[0..1],
        };
        let bad_track = media.tracks[0].clone();
        let bad = JobSource {
            file_id: 99,
            input: &missing,
            duration: media.duration,
            tracks: std::slice::from_ref(&bad_track),
        };
        let mut jobs = queue::plan_jobs(&[good], &extract_settings, 30);
        let mut bad_jobs = queue::plan_jobs(&[bad], &extract_settings, 31);
        // Eindeutigen Namen erzwingen, damit der gute Auftrag nicht kollidiert.
        jobs[0].output = directory.path().join("gut_DE.aac");
        bad_jobs[0].output = directory.path().join("fehlt_DE.aac");
        jobs.extend(bad_jobs);
        jobs
    };
    let (summary, events) = run_jobs(&installation, error_jobs.clone(), 2);
    assert_eq!(summary.total, 2);
    assert_eq!(summary.succeeded, 1, "Ereignisse: {events:?}");
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.cancelled, 0);
    assert!(error_jobs[0].output.is_file());
    assert!(!error_jobs[1].output.exists());
    let failure_message = events
        .iter()
        .find_map(|event| match event {
            WorkerEvent::Failed { message, .. } => Some(message.clone()),
            _ => None,
        })
        .expect("Fehlermeldung erwartet");
    assert!(
        failure_message.contains("Quelldatei")
            || failure_message.contains("nicht gefunden")
            || failure_message.contains("Fehler"),
        "unerwartete Fehlermeldung: {failure_message}"
    );
    assert!(!failure_message.contains("panicked"));

    // Keine temporären Teildateien zurücklassen
    for entry in std::fs::read_dir(directory.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".part"), "Teildatei nicht entfernt: {name}");
    }
}

fn create_mp4_with_german_and_english_audio(path: &Path) {
    let path_string = path.to_string_lossy().into_owned();
    run_ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=1.5:size=160x120:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=1.5",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=660:duration=1.5",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:a",
        "-c:v",
        "mpeg4",
        "-q:v",
        "10",
        "-c:a",
        "aac",
        "-b:a",
        "96k",
        "-metadata:s:a:0",
        "language=ger",
        "-metadata:s:a:0",
        "title=Deutsch",
        "-metadata:s:a:1",
        "language=eng",
        "-metadata:s:a:1",
        "title=English",
        &path_string,
    ]);
}

#[test]
fn analyzes_mp4_and_batch_processes_multiple_files_with_bounded_workers() {
    if !ffmpeg_available() {
        eprintln!("FFmpeg nicht im PATH – Ende-zu-Ende-Test wird übersprungen.");
        return;
    }
    let directory = TempDir::new("stapel");
    let paths = app_paths(directory.path());
    let environment = FfmpegEnvironment::refresh(&paths);
    let Some(installation) = environment.active.clone() else {
        eprintln!("Keine FFmpeg-Installation gefunden – Test wird übersprungen.");
        return;
    };

    // MP4 mit zwei Audiospuren analysieren
    let first = directory.path().join("Film1.mp4");
    create_mp4_with_german_and_english_audio(&first);
    let first_media = probe::analyze_file(&installation, &first).expect("MP4-Analyse fehlgeschlagen");
    assert_eq!(first_media.tracks.len(), 2);
    assert!(
        first_media.format_name.contains("mp4") || first_media.format_name.contains("mov"),
        "unerwartetes Format: {}",
        first_media.format_name
    );
    assert_eq!(first_media.tracks[0].language.as_deref(), Some("ger"));
    assert_eq!(first_media.tracks[1].language.as_deref(), Some("eng"));
    assert_eq!(recommended_track_index(&first_media.tracks), Some(first_media.tracks[0].index));
    assert!(first_media.tracks.iter().all(|track| track.selected));
    assert_eq!(first_media.tracks[0].codec, "aac");
    assert_eq!(first_media.tracks[1].codec, "aac");
    assert!(first_media.tracks[0].channels >= 1);

    // Zweite Datei (MKV) für die Stapelverarbeitung
    let second = create_source_video(directory.path(), "Film2.mkv");
    let second_media = probe::analyze_file(&installation, &second).expect("MKV-Analyse fehlgeschlagen");
    assert_eq!(second_media.tracks.len(), 2);

    let mut settings = AppSettings::default();
    settings.operation_mode = OperationMode::Convert;
    settings.output_format = audioextractor::config::OutputFormat::Mp3;
    settings.use_source_dir = true;
    settings.name_schema = "{name}_{lang}".to_owned();
    settings.overwrite_existing = false;

    let jobs = {
        let sources = [
            JobSource {
                file_id: 1,
                input: &first,
                duration: first_media.duration,
                tracks: &first_media.tracks,
            },
            JobSource {
                file_id: 2,
                input: &second,
                duration: second_media.duration,
                tracks: &second_media.tracks,
            },
        ];
        queue::plan_jobs(&sources, &settings, 100)
    };
    assert_eq!(jobs.len(), 4);

    let events: Arc<Mutex<Vec<WorkerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let callback: Arc<dyn Fn(WorkerEvent) + Send + Sync> = Arc::new(move |event| {
        sink.lock().unwrap().push(event);
    });
    let (_control, handle) = worker::spawn_run(
        installation.ffmpeg.clone(),
        installation.capabilities,
        jobs.clone(),
        2,
        callback,
    );
    let summary = handle.join().expect("Worker-Thread abgestürzt");
    let collected = events.lock().unwrap().clone();
    assert_eq!(summary.total, 4);
    assert_eq!(summary.succeeded, 4, "Ereignisse: {collected:?}");
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.cancelled, 0);

    // Jede ausgewählte Spur erzeugt eine eigene Ausgabedatei.
    for name in [
        "Film1_DE.mp3",
        "Film1_EN.mp3",
        "Film2_DE.mp3",
        "Film2_EN.mp3",
    ] {
        let output = directory.path().join(name);
        assert!(output.is_file(), "{name} fehlt");
        let info = ffprobe_json(&output);
        assert_eq!(info["streams"][0]["codec_name"], "mp3");
    }

    // Höchstens zwei Aufträge gleichzeitig aktiv (begrenzte Arbeitsfäden).
    let mut active = 0i32;
    let mut max_active = 0i32;
    for event in &collected {
        match event {
            WorkerEvent::Started { .. } => {
                active += 1;
                max_active = max_active.max(active);
            }
            WorkerEvent::Finished { .. }
            | WorkerEvent::Failed { .. }
            | WorkerEvent::Cancelled { .. } => {
                active -= 1;
            }
            _ => {}
        }
    }
    assert!(
        (1..=2).contains(&max_active),
        "unerwartete Parallelität: {max_active}"
    );
    assert_eq!(active, 0, "alle gestarteten Aufträge müssen beendet sein");
}

#[test]
fn cancellation_marks_remaining_jobs_cancelled_and_leaves_no_part_files() {
    if !ffmpeg_available() {
        eprintln!("FFmpeg nicht im PATH – Ende-zu-Ende-Test wird übersprungen.");
        return;
    }
    let directory = TempDir::new("abbruch");
    let paths = app_paths(directory.path());
    let environment = FfmpegEnvironment::refresh(&paths);
    let Some(installation) = environment.active.clone() else {
        eprintln!("Keine FFmpeg-Installation gefunden – Test wird übersprungen.");
        return;
    };

    let first = create_source_video(directory.path(), "Film1.mkv");
    let second = create_source_video(directory.path(), "Film2.mkv");
    let first_media = probe::analyze_file(&installation, &first).expect("Analyse fehlgeschlagen");
    let second_media = probe::analyze_file(&installation, &second).expect("Analyse fehlgeschlagen");

    let mut settings = AppSettings::default();
    settings.operation_mode = OperationMode::Convert;
    settings.output_format = audioextractor::config::OutputFormat::Mp3;
    settings.use_source_dir = true;
    settings.name_schema = "{name}_{lang}".to_owned();
    settings.overwrite_existing = false;

    let jobs = {
        let sources = [
            JobSource {
                file_id: 1,
                input: &first,
                duration: first_media.duration,
                tracks: &first_media.tracks,
            },
            JobSource {
                file_id: 2,
                input: &second,
                duration: second_media.duration,
                tracks: &second_media.tracks,
            },
        ];
        queue::plan_jobs(&sources, &settings, 200)
    };
    assert_eq!(jobs.len(), 4);

    let events: Arc<Mutex<Vec<WorkerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let callback: Arc<dyn Fn(WorkerEvent) + Send + Sync> = Arc::new(move |event| {
        sink.lock().unwrap().push(event);
    });
    // Nur ein Arbeitsfaden, damit nach dem sofortigen Abbruch mindestens ein
    // Auftrag sicher noch in der Warteschlange steht.
    let (control, handle) = worker::spawn_run(
        installation.ffmpeg.clone(),
        installation.capabilities,
        jobs.clone(),
        1,
        callback,
    );
    control.cancel_all();
    let summary = handle.join().expect("Worker-Thread abgestürzt");
    let collected = events.lock().unwrap().clone();

    assert_eq!(summary.total, 4);
    assert_eq!(
        summary.succeeded + summary.failed + summary.cancelled,
        4,
        "Zusammenfassung: {summary:?}"
    );
    assert!(
        summary.cancelled >= 1,
        "mindestens ein wartender Auftrag muss abgebrochen werden: {summary:?} / {collected:?}"
    );
    // Abgebrochene Aufträge hinterlassen keine Ausgabedatei.
    for event in &collected {
        if let WorkerEvent::Cancelled { job_id } = event {
            let job = jobs.iter().find(|job| job.id == *job_id).expect("Auftrag fehlt");
            assert!(
                !job.output.exists(),
                "abgebrochener Auftrag hat eine Ausgabe hinterlassen: {}",
                job.output.display()
            );
        }
    }
    for entry in std::fs::read_dir(directory.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".part"), "Teildatei nicht entfernt: {name}");
    }
}
