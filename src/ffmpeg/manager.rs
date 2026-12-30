//! Übergeordnete FFmpeg-Verwaltung: Erkennen, Updateprüfung und Installation.

use crate::config::{AppPaths, InstallRecord};
use crate::ffmpeg::detect::{
    find_installation, InstallOrigin, FfmpegInstallation,
};
use crate::ffmpeg::download::{self, FfmpegProgress, ReleasePlan};
use crate::ffmpeg::version::{is_newer_version, parse_numeric_prefix};

/// Momentaufnahme der FFmpeg-Umgebung.
#[derive(Debug, Clone, Default)]
pub struct FfmpegEnvironment {
    /// Aktuell verwendete Installation gemäß Suchreihenfolge.
    pub active: Option<FfmpegInstallation>,
    /// Registrierte verwaltete Installation (falls vorhanden).
    pub record: Option<InstallRecord>,
    /// `true`, wenn unter `ffmpeg/current` Binärdateien vorhanden sind.
    pub managed_present: bool,
}

impl FfmpegEnvironment {
    pub fn refresh(paths: &AppPaths) -> Self {
        let active = find_installation(paths);
        let record = InstallRecord::load(paths);
        let managed_present =
            paths.ffmpeg_dir.join("current").join("bin").is_dir();
        Self {
            active,
            record,
            managed_present,
        }
    }

    /// `true`, wenn die aktive Installation die von AudioExtractor verwaltete ist.
    pub fn active_is_managed(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|installation| installation.origin == InstallOrigin::Managed)
    }
}

/// Ergebnis einer Updateprüfung gegen die festgelegte Quelle.
#[derive(Debug, Clone)]
pub struct UpdateCheck {
    pub plan: ReleasePlan,
    pub installed: Option<FfmpegInstallation>,
    /// Ein neueres Build bzw. eine neuere Version ist verfügbar.
    pub update_available: bool,
    /// Das Update kann automatisch in der verwalteten Installation durchgeführt werden.
    pub auto_installable: bool,
    /// Verständliche Zusammenfassung für die Oberfläche.
    pub summary: String,
}

impl UpdateCheck {
    /// Beschriftung für die Aktionsschaltfläche.
    pub fn action_label(&self) -> &'static str {
        if self.installed.is_none() {
            "Herunterladen und installieren"
        } else {
            "Jetzt aktualisieren"
        }
    }
}

/// Prüft, ob gegenüber der festgelegten GitHub-Quelle ein Update verfügbar ist.
///
/// Nur die verwaltete Installation im Benutzerverzeichnis kann automatisch
/// aktualisiert werden. Bei einer System-/PATH-Installation wird lediglich der
/// Versionsstand gemeldet; die Installation wird nie angetastet.
pub fn check_for_update(environment: &FfmpegEnvironment) -> Result<UpdateCheck, String> {
    let plan = download::resolve_latest()?;
    match &environment.active {
        None => Ok(UpdateCheck {
            update_available: true,
            auto_installable: true,
            summary: format!(
                "Es ist keine FFmpeg-Installation vorhanden. Verfügbar ist Version {} aus der Quelle {}.",
                plan.version_label,
                plan.target.source_label()
            ),
            plan,
            installed: None,
        }),
        Some(installation) => match installation.origin {
            InstallOrigin::Managed => {
                let known_fingerprint = environment
                    .record
                    .as_ref()
                    .map(|record| record.fingerprint.as_str());
                if known_fingerprint == Some(plan.fingerprint.as_str()) {
                    Ok(UpdateCheck {
                        update_available: false,
                        auto_installable: true,
                        summary: format!(
                            "Die verwaltete FFmpeg-Installation ist aktuell (Version {}).",
                            installation.version.display()
                        ),
                        plan,
                        installed: Some(installation.clone()),
                    })
                } else {
                    Ok(UpdateCheck {
                        update_available: true,
                        auto_installable: true,
                        summary: format!(
                            "Für die verwaltete FFmpeg-Installation ist ein Update verfügbar (installiert: {}, verfügbar: {} aus {}).",
                            environment
                                .record
                                .as_ref()
                                .map(|record| record.version_label.as_str())
                                .unwrap_or(installation.version.raw.as_str()),
                            plan.version_label,
                            plan.target.source_label()
                        ),
                        plan,
                        installed: Some(installation.clone()),
                    })
                }
            }
            other => {
                let newer = is_newer_version(&plan.version_label, &installation.version);
                let summary = if newer {
                    format!(
                        "Für die verwendete Installation ({}: Version {}) ist Version {} verfügbar. Automatische Updates gelten nur für die von AudioExtractor verwaltete Installation; diese Installation wird nicht verändert.",
                        other.label(),
                        installation.version.display(),
                        plan.version_label
                    )
                } else if installation.version.is_git_snapshot
                    || parse_numeric_prefix(&plan.version_label).is_none()
                    || installation.version.numeric.is_none()
                {
                    format!(
                        "Die verwendete Installation ({}: {}) konnte nicht automatisch mit der verfügbaren Version {} verglichen werden. Automatische Updates gelten nur für die verwaltete Installation.",
                        other.label(),
                        installation.version.display(),
                        plan.version_label
                    )
                } else {
                    format!(
                        "Die verwendete Installation ({}: Version {}) ist aktuell oder neuer als die verfügbare Version {}.",
                        other.label(),
                        installation.version.display(),
                        plan.version_label
                    )
                };
                Ok(UpdateCheck {
                    update_available: false,
                    auto_installable: false,
                    summary,
                    plan,
                    installed: Some(installation.clone()),
                })
            }
        },
    }
}

/// Ermittelt das neueste Release und installiert es in der verwalteten
/// Installation. Die bisherige Installation bleibt bei Fehlern erhalten.
pub fn download_and_install_latest(
    paths: &AppPaths,
    progress: &mut dyn FnMut(FfmpegProgress),
) -> Result<InstallRecord, String> {
    let plan = download::resolve_latest()?;
    download::install_from_plan(&plan, paths, progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::detect::Capabilities;
    use crate::ffmpeg::version::Version;

    fn managed_installation() -> FfmpegInstallation {
        FfmpegInstallation {
            ffmpeg: std::path::PathBuf::from("ffmpeg"),
            ffprobe: std::path::PathBuf::from("ffprobe"),
            origin: InstallOrigin::Managed,
            version: Version {
                raw: "9.1".to_owned(),
                numeric: Some((9, 1, 0)),
                is_git_snapshot: false,
            },
            version_line: "ffmpeg version 9.1".to_owned(),
            capabilities: Capabilities::default(),
        }
    }

    #[test]
    fn detects_managed_active_flag() {
        let mut environment = FfmpegEnvironment::default();
        assert!(!environment.active_is_managed());
        environment.active = Some(managed_installation());
        assert!(environment.active_is_managed());
    }
}
