//! Nachrichten von Hintergrundaufgaben an die Oberfläche.

use crate::config::InstallRecord;
use crate::ffmpeg::download::FfmpegProgress;
use crate::ffmpeg::manager::UpdateCheck;
use crate::media::streams::MediaInfo;
use crate::processing::worker::WorkerEvent;

/// Zweck einer Updateprüfung (Beenden oder manuelle Prüfung in der FFmpeg-Verwaltung).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckPurpose {
    Exit,
    Settings,
}

/// Zweck einer FFmpeg-Installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallPurpose {
    Exit,
    Settings,
}

/// Alle Ereignisse, die Hintergrundfäden an die Oberfläche senden.
#[derive(Debug)]
pub enum AppEvent {
    ProbeDone {
        file_id: u64,
        result: Result<MediaInfo, String>,
    },
    Job(WorkerEvent),
    CheckDone {
        purpose: CheckPurpose,
        result: Result<UpdateCheck, String>,
    },
    InstallProgress {
        purpose: InstallPurpose,
        progress: FfmpegProgress,
    },
    InstallDone {
        purpose: InstallPurpose,
        result: Result<InstallRecord, String>,
    },
}
