//! Bezug und Installation von FFmpeg über fest definierte, vertrauenswürdige
//! GitHub-Quellen.
//!
//! - Windows x64 und Linux x64: `FFmpeg-Builds/FFmpeg-Builds` (statische
//!   GPL-Builds, Archiv mit `bin/ffmpeg[.exe]` und `bin/ffprobe[.exe]`).
//! - macOS ARM64 und macOS x64: `shaka-project/static-ffmpeg-binaries`
//!   (einzelne, vorkompilierte Binärdateien je Architektur).
//!
//! Die Quellen sind im Programm fest verdrahtet; es werden nur Assets aus dem
//! jeweiligen GitHub-Release geladen, deren SHA-256-Prüfsumme aus der
//! GitHub-API-Antwort (Asset-Digest) oder der veröffentlichten
//! `checksums.sha256` stammt.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::{AppPaths, InstallRecord};
use crate::ffmpeg::detect::{exe_name, validate_installation, InstallOrigin};

pub const USER_AGENT: &str = "AudioExtractor/0.1.0";

/// Fest definierte Build-Quelle für Windows und Linux.
pub const FFMPEG_BUILDS_REPO: &str = "FFmpeg-Builds/FFmpeg-Builds";
/// Fest definierte Build-Quelle für macOS.
pub const SHAKA_REPO: &str = "shaka-project/static-ffmpeg-binaries";

const MAX_BINARY_BYTES: u64 = 512 * 1024 * 1024;

/// Unterstützte Zielplattformen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    WindowsX64,
    LinuxX64,
    MacOsArm64,
    MacOsX64,
}

impl Target {
    pub fn detect() -> Result<Self, String> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Ok(Target::WindowsX64),
            ("linux", "x86_64") => Ok(Target::LinuxX64),
            ("macos", "aarch64") => Ok(Target::MacOsArm64),
            ("macos", "x86_64") => Ok(Target::MacOsX64),
            (os, arch) => Err(format!(
                "Nicht unterstützte Plattform: {os} ({arch}). Unterstützt werden Windows x64, Linux x64, macOS ARM64 und macOS x64."
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Target::WindowsX64 => "Windows x64",
            Target::LinuxX64 => "Linux x64",
            Target::MacOsArm64 => "macOS ARM64 (Apple Silicon)",
            Target::MacOsX64 => "macOS x64 (Intel)",
        }
    }

    pub fn source_repo(self) -> &'static str {
        match self {
            Target::WindowsX64 | Target::LinuxX64 => FFMPEG_BUILDS_REPO,
            Target::MacOsArm64 | Target::MacOsX64 => SHAKA_REPO,
        }
    }

    pub fn source_label(self) -> &'static str {
        match self {
            Target::WindowsX64 | Target::LinuxX64 => {
                "FFmpeg-Builds/FFmpeg-Builds (statische GPL-Builds)"
            }
            Target::MacOsArm64 | Target::MacOsX64 => {
                "shaka-project/static-ffmpeg-binaries"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    TarXz,
}

/// Eine einzelne herunterzuladende Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFile {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactPlan {
    Archive {
        asset_name: String,
        url: String,
        sha256: String,
        size: u64,
        kind: ArchiveKind,
    },
    MacBinaries {
        ffmpeg: AssetFile,
        ffprobe: AssetFile,
    },
}

/// Ergebnis der Ermittlung des neuesten passenden Releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasePlan {
    pub target: Target,
    pub release_tag: String,
    pub release_label: String,
    pub version_label: String,
    pub artifact: ArtifactPlan,
    /// SHA-256-Fingerabdruck des primären Artefakts (bei macOS beider Dateien).
    pub fingerprint: String,
    pub total_bytes: u64,
}

impl ReleasePlan {
    /// Kurze Beschreibung der herunterzuladenden Dateien.
    pub fn artifact_names(&self) -> String {
        match &self.artifact {
            ArtifactPlan::Archive { asset_name, .. } => asset_name.clone(),
            ArtifactPlan::MacBinaries { ffmpeg, ffprobe } => {
                format!("{} und {}", ffmpeg.name, ffprobe.name)
            }
        }
    }
}

/// Fortschrittsstadium der FFmpeg-Installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfmpegStage {
    Downloading,
    Verifying,
    Extracting,
    Testing,
    Installing,
    Done,
}

impl FfmpegStage {
    pub fn label(self) -> &'static str {
        match self {
            FfmpegStage::Downloading => "Wird heruntergeladen",
            FfmpegStage::Verifying => "Prüfsumme wird geprüft",
            FfmpegStage::Extracting => "Wird entpackt",
            FfmpegStage::Testing => "Wird geprüft",
            FfmpegStage::Installing => "Wird installiert",
            FfmpegStage::Done => "Abgeschlossen",
        }
    }
}

/// Fortschrittsmeldung einer FFmpeg-Installation.
#[derive(Debug, Clone, PartialEq)]
pub struct FfmpegProgress {
    pub stage: FfmpegStage,
    /// Fortschritt zwischen 0.0 und 1.0 über alle Stufen.
    pub fraction: f32,
    pub done: u64,
    pub total: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone)]
struct RawAsset {
    name: String,
    url: String,
    sha256: Option<String>,
    size: u64,
}

fn api_headers() -> [(&'static str, &'static str); 2] {
    [
        ("User-Agent", USER_AGENT),
        ("Accept", "application/vnd.github+json"),
    ]
}

fn http_get(url: &str, timeout: Duration, max_bytes: u64) -> Result<Vec<u8>, String> {
    rust_core_network::blocking::get_limited_with_headers(url, &api_headers(), timeout, max_bytes)
        .map_err(|error| format!("GitHub-Abfrage fehlgeschlagen: {error}"))
}

fn parse_digest(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix("sha256:")?;
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

fn parse_release_json(json: &str) -> Result<(String, String, Vec<RawAsset>), String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|error| format!("Die Antwort der GitHub-API ist kein gültiges JSON: {error}"))?;
    let tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "Die GitHub-Antwort enthält keine Release-Kennung.".to_owned())?
        .to_owned();
    let release_label = value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| tag.clone());
    let assets_value = value
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| "Die GitHub-Antwort enthält keine Asset-Liste.".to_owned())?;
    let mut assets = Vec::with_capacity(assets_value.len());
    for asset in assets_value {
        let Some(name) = asset.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(url) = asset.get("browser_download_url").and_then(Value::as_str) else {
            continue;
        };
        let sha256 = asset
            .get("digest")
            .and_then(Value::as_str)
            .and_then(parse_digest);
        let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
        assets.push(RawAsset {
            name: name.to_owned(),
            url: url.to_owned(),
            sha256,
            size,
        });
    }
    Ok((tag, release_label, assets))
}

fn check_asset_url(url: &str, repo: &str) -> Result<(), String> {
    let prefix = format!("https://github.com/{repo}/releases/download/");
    if url.starts_with(&prefix) {
        Ok(())
    } else {
        Err(format!(
            "Die Download-Adresse '{url}' gehört nicht zur festgelegten Quelle '{repo}'."
        ))
    }
}

fn select_ffmpeg_builds_asset(
    assets: &[RawAsset],
    target: Target,
) -> Result<(RawAsset, String), String> {
    let (triplet, extension) = match target {
        Target::WindowsX64 => ("win64", ".zip"),
        Target::LinuxX64 => ("linux64", ".tar.xz"),
        _ => return Err("FFmpeg-Builds wird nur für Windows und Linux verwendet.".to_owned()),
    };
    let marker = format!("-{triplet}-gpl");

    let mut stable: Vec<(RawAsset, String, (u32, u32, u32))> = assets
        .iter()
        .filter_map(|asset| {
            let name = &asset.name;
            if !name.starts_with("ffmpeg-n")
                || !name.contains(&marker)
                || name.contains("shared")
                || !name.ends_with(extension)
            {
                return None;
            }
            let label = name.strip_prefix("ffmpeg-n")?.split("-latest").next()?.to_owned();
            let version = crate::ffmpeg::version::parse_numeric_prefix(&label)?;
            Some((asset.clone(), label, version))
        })
        .collect();
    stable.sort_by(|left, right| right.2.cmp(&left.2));
    if let Some((asset, label, _)) = stable.into_iter().next() {
        check_asset_url(&asset.url, FFMPEG_BUILDS_REPO)?;
        return Ok((asset, label));
    }

    let master_prefix = "ffmpeg-master-latest-";
    if let Some(asset) = assets.iter().find(|asset| {
        asset.name.starts_with(master_prefix)
            && asset.name.contains(&marker)
            && !asset.name.contains("shared")
            && asset.name.ends_with(extension)
    }) {
        check_asset_url(&asset.url, FFMPEG_BUILDS_REPO)?;
        return Ok((asset.clone(), "master".to_owned()));
    }

    Err(format!(
        "Die Quelle {FFMPEG_BUILDS_REPO} enthält kein passendes FFmpeg-Archiv für {}.",
        target.label()
    ))
}

fn select_shaka_assets(
    assets: &[RawAsset],
    target: Target,
) -> Result<(RawAsset, RawAsset), String> {
    let suffix = match target {
        Target::MacOsArm64 => "osx-arm64",
        Target::MacOsX64 => "osx-x64",
        _ => return Err("Die macOS-Quelle wird nur auf macOS verwendet.".to_owned()),
    };
    let ffmpeg_name = format!("ffmpeg-{suffix}");
    let ffprobe_name = format!("ffprobe-{suffix}");
    let ffmpeg = assets
        .iter()
        .find(|asset| asset.name == ffmpeg_name)
        .cloned()
        .ok_or_else(|| format!("Die Quelle {SHAKA_REPO} enthält kein Asset '{ffmpeg_name}'."))?;
    let ffprobe = assets
        .iter()
        .find(|asset| asset.name == ffprobe_name)
        .cloned()
        .ok_or_else(|| format!("Die Quelle {SHAKA_REPO} enthält kein Asset '{ffprobe_name}'."))?;
    check_asset_url(&ffmpeg.url, SHAKA_REPO)?;
    check_asset_url(&ffprobe.url, SHAKA_REPO)?;
    Ok((ffmpeg, ffprobe))
}

/// Parst eine `checksums.sha256`-Datei (`<sha256>  <dateiname>`).
pub fn parse_checksums(text: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let name = name.trim_start_matches('*');
        if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            result.insert(name.to_owned(), hash.to_ascii_lowercase());
        }
    }
    result
}

fn fetch_checksum_from_file(asset_name: &str, assets: &[RawAsset]) -> Result<String, String> {
    let checksums_asset = assets
        .iter()
        .find(|asset| asset.name == "checksums.sha256")
        .ok_or_else(|| {
            format!(
                "Für '{asset_name}' wurde keine Prüfsumme veröffentlicht (weder Asset-Digest noch checksums.sha256)."
            )
        })?;
    check_asset_url(&checksums_asset.url, FFMPEG_BUILDS_REPO)?;
    let bytes = http_get(&checksums_asset.url, Duration::from_secs(30), 1024 * 1024)?;
    let text = String::from_utf8_lossy(&bytes);
    parse_checksums(&text).get(asset_name).cloned().ok_or_else(|| {
        format!("In checksums.sha256 wurde keine Prüfsumme für '{asset_name}' gefunden.")
    })
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    to_hex(&hasher.finalize())
}

fn to_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Berechnet die SHA-256-Prüfsumme einer Datei (hexadezimal, klein).
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("Datei '{}' kann zum Prüfen nicht geöffnet werden: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Datei '{}' kann zum Prüfen nicht gelesen werden: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn artifact_fingerprint(sha256: &str) -> String {
    sha256.to_ascii_lowercase()
}

fn mac_fingerprint(ffmpeg_sha: &str, ffprobe_sha: &str) -> String {
    sha256_bytes_hex(format!("{ffmpeg_sha}\n{ffprobe_sha}").as_bytes())
}

/// Ermittelt das neueste passende FFmpeg-Release aus der festgelegten Quelle.
pub fn resolve_latest() -> Result<ReleasePlan, String> {
    let target = Target::detect()?;
    let repo = target.source_repo();
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let bytes = http_get(&url, Duration::from_secs(30), 4 * 1024 * 1024)?;
    let text = String::from_utf8_lossy(&bytes);
    let (release_tag, release_label, assets) = parse_release_json(&text)?;

    match target {
        Target::WindowsX64 | Target::LinuxX64 => {
            let (asset, version_label) = select_ffmpeg_builds_asset(&assets, target)?;
            let sha256 = match &asset.sha256 {
                Some(digest) => digest.clone(),
                None => fetch_checksum_from_file(&asset.name, &assets)?,
            };
            let kind = match target {
                Target::WindowsX64 => ArchiveKind::Zip,
                _ => ArchiveKind::TarXz,
            };
            let size = asset.size;
            Ok(ReleasePlan {
                target,
                release_tag,
                release_label,
                version_label,
                artifact: ArtifactPlan::Archive {
                    asset_name: asset.name,
                    url: asset.url,
                    sha256: sha256.clone(),
                    size,
                    kind,
                },
                fingerprint: artifact_fingerprint(&sha256),
                total_bytes: size,
            })
        }
        Target::MacOsArm64 | Target::MacOsX64 => {
            let (ffmpeg, ffprobe) = select_shaka_assets(&assets, target)?;
            let ffmpeg_sha = ffmpeg.sha256.clone().ok_or_else(|| {
                format!(
                    "Für das Asset '{}' hat die GitHub-API keine SHA-256-Prüfsumme geliefert; die Installation wird aus Sicherheitsgründen abgebrochen.",
                    ffmpeg.name
                )
            })?;
            let ffprobe_sha = ffprobe.sha256.clone().ok_or_else(|| {
                format!(
                    "Für das Asset '{}' hat die GitHub-API keine SHA-256-Prüfsumme geliefert; die Installation wird aus Sicherheitsgründen abgebrochen.",
                    ffprobe.name
                )
            })?;
            let version_label = release_tag
                .strip_prefix('n')
                .unwrap_or(&release_tag)
                .to_owned();
            let total_bytes = ffmpeg.size.saturating_add(ffprobe.size);
            let fingerprint = mac_fingerprint(&ffmpeg_sha, &ffprobe_sha);
            Ok(ReleasePlan {
                target,
                release_tag,
                release_label,
                version_label,
                artifact: ArtifactPlan::MacBinaries {
                    ffmpeg: AssetFile {
                        name: ffmpeg.name,
                        url: ffmpeg.url,
                        sha256: ffmpeg_sha,
                        size: ffmpeg.size,
                    },
                    ffprobe: AssetFile {
                        name: ffprobe.name,
                        url: ffprobe.url,
                        sha256: ffprobe_sha,
                        size: ffprobe.size,
                    },
                },
                fingerprint,
                total_bytes,
            })
        }
    }
}

fn safe_asset_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned.chars().all(|character| character == '.') {
        "download.bin".to_owned()
    } else {
        cleaned
    }
}

fn emit(
    progress: &mut dyn FnMut(FfmpegProgress),
    stage: FfmpegStage,
    fraction: f32,
    message: impl Into<String>,
    done: u64,
    total: Option<u64>,
) {
    progress(FfmpegProgress {
        stage,
        fraction: fraction.clamp(0.0, 1.0),
        done,
        total,
        message: message.into(),
    });
}

fn download_verified(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    expected_size: u64,
    label: &str,
    base: f32,
    span: f32,
    progress: &mut dyn FnMut(FfmpegProgress),
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Download-Verzeichnis '{}' kann nicht erstellt werden: {error}",
                parent.display()
            )
        })?;
    }
    let max_bytes = expected_size
        .saturating_add(4 * 1024 * 1024)
        .max(16 * 1024 * 1024);
    let mut last_reported = -1.0_f32;
    {
        let mut on_progress = |done: u64, total: Option<u64>| {
            let effective_total = total.or(Some(expected_size)).filter(|value| *value > 0);
            let fraction = match effective_total {
                Some(total) if total > 0 => {
                    base + span * (done.min(total) as f32 / total as f32)
                }
                _ => base + span * 0.5,
            };
            // Sehr viele Download-Schritte nicht einzeln an die Oberfläche melden.
            if last_reported < 0.0 || (fraction - last_reported).abs() >= 0.004 {
                last_reported = fraction;
                progress(FfmpegProgress {
                    stage: FfmpegStage::Downloading,
                    fraction: fraction.min(base + span),
                    done,
                    total: effective_total,
                    message: format!("{label} wird heruntergeladen …"),
                });
            }
        };
        rust_core_network::blocking::download_to_file_with_progress(
            url,
            dest,
            &[
                ("User-Agent", USER_AGENT),
                ("Accept", "application/octet-stream"),
            ],
            Duration::from_secs(30),
            Duration::from_secs(30 * 60),
            max_bytes,
            &mut on_progress,
        )
        .map_err(|error| format!("Download von {label} fehlgeschlagen: {error}"))?;
    }

    emit(
        progress,
        FfmpegStage::Verifying,
        (base + span + 0.005).min(0.93),
        format!("Prüfsumme von {label} wird geprüft …"),
        0,
        None,
    );
    let actual = sha256_file(dest)?;
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        let _ = std::fs::remove_file(dest);
        return Err(format!(
            "Die Prüfsumme von {label} stimmt nicht überein (erwartet: {expected_sha256}, erhalten: {actual}). Die Datei wurde aus Sicherheitsgründen verworfen."
        ));
    }
    Ok(())
}

fn is_safe_archive_entry(path: &Path) -> bool {
    !path.is_absolute()
        && !path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
}

fn wants_binary(file_name: &str) -> Option<&'static str> {
    if file_name == exe_name("ffmpeg") {
        Some("ffmpeg")
    } else if file_name == exe_name("ffprobe") {
        Some("ffprobe")
    } else {
        None
    }
}

/// Extrahiert ausschließlich `ffmpeg` und `ffprobe` aus dem Archiv nach `dest_dir`.
pub fn extract_archive_binaries(
    archive_path: &Path,
    kind: ArchiveKind,
    dest_dir: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir).map_err(|error| {
        format!(
            "Zielverzeichnis '{}' kann nicht erstellt werden: {error}",
            dest_dir.display()
        )
    })?;
    match kind {
        ArchiveKind::Zip => extract_zip(archive_path, dest_dir),
        ArchiveKind::TarXz => extract_tar_xz(archive_path, dest_dir),
    }?;
    for binary in ["ffmpeg", "ffprobe"] {
        let target = dest_dir.join(exe_name(binary));
        if !target.is_file() {
            return Err(format!(
                "Das Archiv enthält keine passende Datei '{}'. Die FFmpeg-Build-Struktur wurde nicht erkannt.",
                exe_name(binary)
            ));
        }
    }
    Ok(())
}

fn extract_zip(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|error| format!("Archiv '{}' kann nicht geöffnet werden: {error}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| format!("ZIP-Archiv kann nicht gelesen werden: {error}"))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("ZIP-Eintrag kann nicht gelesen werden: {error}"))?;
        let raw_name = entry.name().to_owned();
        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        if !is_safe_archive_entry(&enclosed) {
            continue;
        }
        let Some(file_name) = enclosed.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(binary) = wants_binary(file_name) else {
            continue;
        };
        // Symlinks im ZIP erkennen und ablehnen.
        if let Some(mode) = entry.unix_mode() {
            if mode & 0o170000 == 0o120000 {
                return Err(format!(
                    "Das Archiv enthält einen unerwarteten symbolischen Link für '{binary}'."
                ));
            }
        }
        if entry.size() > MAX_BINARY_BYTES {
            return Err(format!("Die Datei '{binary}' im Archiv ist unerwartet groß."));
        }
        let destination = dest_dir.join(exe_name(binary));
        let mut output = File::create(&destination).map_err(|error| {
            format!("'{}' kann nicht geschrieben werden: {error}", destination.display())
        })?;
        io::copy(&mut entry, &mut output)
            .map_err(|error| format!("'{binary}' kann nicht aus dem Archiv entpackt werden: {error}"))?;
    }
    Ok(())
}

fn extract_tar_xz(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|error| format!("Archiv '{}' kann nicht geöffnet werden: {error}", archive_path.display()))?;
    let decoder = xz2::read::XzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| format!("TAR.XZ-Archiv kann nicht gelesen werden: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("Archiv-Eintrag kann nicht gelesen werden: {error}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|error| format!("Archiv-Eintrag hat einen ungültigen Pfad: {error}"))?
            .into_owned();
        if !is_safe_archive_entry(&path) {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(binary) = wants_binary(file_name) else {
            continue;
        };
        if entry.size() > MAX_BINARY_BYTES {
            return Err(format!("Die Datei '{binary}' im Archiv ist unerwartet groß."));
        }
        let destination = dest_dir.join(exe_name(binary));
        let mut output = File::create(&destination).map_err(|error| {
            format!("'{}' kann nicht geschrieben werden: {error}", destination.display())
        })?;
        let mut limited = entry.take(MAX_BINARY_BYTES + 1);
        let written = io::copy(&mut limited, &mut output)
            .map_err(|error| format!("'{binary}' kann nicht aus dem Archiv entpackt werden: {error}"))?;
        if written > MAX_BINARY_BYTES {
            return Err(format!("Die Datei '{binary}' im Archiv ist unerwartet groß."));
        }
    }
    Ok(())
}

fn ensure_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(path)
            .map_err(|error| format!("'{}' kann nicht geprüft werden: {error}", path.display()))?
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).map_err(|error| {
            format!(
                "Ausführungsrechte für '{}' können nicht gesetzt werden: {error}",
                path.display()
            )
        })?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn unique_stamp() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    format!("{millis}")
}

/// Lädt das Release herunter, prüft die Prüfsumme, entpackt es, testet die
/// Binärdateien und ersetzt erst dann eine vorhandene Installation.
///
/// Bei jedem Fehler bleibt die bisherige Installation unter `ffmpeg/current`
/// unverändert erhalten. Die alte Installation wird erst entfernt, nachdem die
/// neue Installation die Abschlussprüfung bestanden hat.
pub fn install_from_plan(
    plan: &ReleasePlan,
    paths: &AppPaths,
    progress: &mut dyn FnMut(FfmpegProgress),
) -> Result<InstallRecord, String> {
    let detected = Target::detect()?;
    if plan.target != detected {
        return Err(format!(
            "Das Release ist für {} bestimmt, die aktuelle Plattform ist {}.",
            plan.target.label(),
            detected.label()
        ));
    }
    std::fs::create_dir_all(&paths.ffmpeg_dir).map_err(|error| {
        format!(
            "FFmpeg-Verzeichnis '{}' kann nicht erstellt werden: {error}",
            paths.ffmpeg_dir.display()
        )
    })?;

    let stamp = unique_stamp();
    let staging = paths
        .ffmpeg_dir
        .join(format!("staging-{}-{stamp}", std::process::id()));
    let install_root = staging.join("install");
    let bin_dir = install_root.join("bin");
    if let Err(error) = std::fs::create_dir_all(&bin_dir) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!(
            "Temporäres Installationsverzeichnis kann nicht erstellt werden: {error}"
        ));
    }

    let result = (|| -> Result<InstallRecord, String> {
        match &plan.artifact {
            ArtifactPlan::Archive {
                asset_name,
                url,
                sha256,
                size,
                kind,
            } => {
                let download_dir = staging.join("download");
                let archive_path = download_dir.join(safe_asset_name(asset_name));
                download_verified(url, &archive_path, sha256, *size, "FFmpeg-Archiv", 0.02, 0.82, progress)?;
                emit(
                    progress,
                    FfmpegStage::Extracting,
                    0.90,
                    "Archiv wird entpackt …",
                    0,
                    None,
                );
                extract_archive_binaries(&archive_path, *kind, &bin_dir)?;
            }
            ArtifactPlan::MacBinaries { ffmpeg, ffprobe } => {
                let ffmpeg_dest = bin_dir.join(exe_name("ffmpeg"));
                let ffprobe_dest = bin_dir.join(exe_name("ffprobe"));
                download_verified(
                    &ffmpeg.url,
                    &ffmpeg_dest,
                    &ffmpeg.sha256,
                    ffmpeg.size,
                    "ffmpeg",
                    0.02,
                    0.41,
                    progress,
                )?;
                download_verified(
                    &ffprobe.url,
                    &ffprobe_dest,
                    &ffprobe.sha256,
                    ffprobe.size,
                    "ffprobe",
                    0.45,
                    0.41,
                    progress,
                )?;
            }
        }

        let staged_ffmpeg = bin_dir.join(exe_name("ffmpeg"));
        let staged_ffprobe = bin_dir.join(exe_name("ffprobe"));
        ensure_executable(&staged_ffmpeg)?;
        ensure_executable(&staged_ffprobe)?;

        emit(
            progress,
            FfmpegStage::Testing,
            0.94,
            "FFmpeg und ffprobe werden auf Funktionsfähigkeit geprüft …",
            0,
            None,
        );
        let validation = validate_installation(&staged_ffmpeg, &staged_ffprobe, InstallOrigin::Managed)
            .map_err(|error| {
                format!("Die heruntergeladene Installation ist nicht funktionsfähig: {error}")
            })?;

        emit(
            progress,
            FfmpegStage::Installing,
            0.98,
            "Neue Installation wird aktiviert …",
            0,
            None,
        );
        let current = paths.ffmpeg_dir.join("current");
        let backup = paths.ffmpeg_dir.join(format!("backup-{stamp}"));
        let had_current = current.exists();
        if had_current {
            std::fs::rename(&current, &backup).map_err(|error| {
                format!(
                    "Die bisherige FFmpeg-Installation konnte nicht gesichert werden: {error}"
                )
            })?;
        }
        if let Err(error) = std::fs::rename(&install_root, &current) {
            if had_current {
                let _ = std::fs::rename(&backup, &current);
            }
            return Err(format!(
                "Die neue FFmpeg-Version konnte nicht aktiviert werden: {error}"
            ));
        }

        let final_check = validate_installation(
            &current.join("bin").join(exe_name("ffmpeg")),
            &current.join("bin").join(exe_name("ffprobe")),
            InstallOrigin::Managed,
        );
        if let Err(error) = final_check {
            let _ = std::fs::remove_dir_all(&current);
            if had_current {
                let _ = std::fs::rename(&backup, &current);
            }
            return Err(format!(
                "Die neue FFmpeg-Installation hat die Abschlussprüfung nicht bestanden; die bisherige Installation bleibt erhalten: {error}"
            ));
        }
        let record = InstallRecord {
            source_id: plan.target.source_repo().to_owned(),
            release_tag: plan.release_tag.clone(),
            version_label: plan.version_label.clone(),
            fingerprint: plan.fingerprint.clone(),
            installed_at: rust_core_logging::timestamps::now_iso(),
            version_output: validation.version_line.clone(),
        };
        if let Err(error) = record.save(&paths.install_record_file()) {
            // Auch ein Fehler beim Registrieren darf die bisherige Installation
            // nicht beschädigen: neue Dateien entfernen und alte wiederherstellen.
            let _ = std::fs::remove_dir_all(&current);
            if had_current {
                let _ = std::fs::rename(&backup, &current);
            }
            return Err(format!(
                "Der Installationsdatensatz konnte nicht gespeichert werden; die bisherige Installation bleibt erhalten: {error}"
            ));
        }
        if had_current {
            let _ = std::fs::remove_dir_all(&backup);
        }
        emit(
            progress,
            FfmpegStage::Done,
            1.0,
            "FFmpeg wurde erfolgreich installiert.",
            0,
            None,
        );
        Ok(record)
    })();

    let _ = std::fs::remove_dir_all(&staging);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, digest: Option<&str>, size: u64) -> RawAsset {
        RawAsset {
            name: name.to_owned(),
            url: format!("https://github.com/{FFMPEG_BUILDS_REPO}/releases/download/latest/{name}"),
            sha256: digest.map(str::to_owned),
            size,
        }
    }

    #[test]
    fn parses_checksum_file() {
        let text = "60a6f4aa95240b85c3df039d2a9b1a013cbc482216f350c5b0769ac0ac9d8bed  ffmpeg-n8.1-latest-win64-gpl-8.1.zip\n25bbdbe4a609426a819ebb400934433d9ff3ef33e6b424b043f55d2d74588dbe *checksums.sha256\nungueltig  datei.zip\n";
        let checksums = parse_checksums(text);
        assert_eq!(
            checksums.get("ffmpeg-n8.1-latest-win64-gpl-8.1.zip").map(String::as_str),
            Some("60a6f4aa95240b85c3df039d2a9b1a013cbc482216f350c5b0769ac0ac9d8bed")
        );
        assert_eq!(
            checksums.get("checksums.sha256").map(String::as_str),
            Some("25bbdbe4a609426a819ebb400934433d9ff3ef33e6b424b043f55d2d74588dbe")
        );
        assert!(!checksums.contains_key("datei.zip"));
    }

    #[test]
    fn selects_highest_stable_windows_build() {
        let assets = vec![
            asset("ffmpeg-master-latest-win64-gpl.zip", Some(&"a".repeat(64)), 10),
            asset("ffmpeg-n8.1-latest-win64-gpl-8.1.zip", Some(&"b".repeat(64)), 20),
            asset("ffmpeg-n9.1-latest-win64-gpl-9.1.zip", Some(&"c".repeat(64)), 30),
            asset("ffmpeg-n10.0-latest-win64-gpl-shared-10.0.zip", Some(&"d".repeat(64)), 40),
            asset("ffmpeg-n9.1-latest-winarm64-gpl-9.1.zip", Some(&"e".repeat(64)), 50),
            asset("ffmpeg-n9.1-latest-win64-lgpl-9.1.zip", Some(&"f".repeat(64)), 60),
        ];
        let (selected, label) = select_ffmpeg_builds_asset(&assets, Target::WindowsX64).unwrap();
        assert_eq!(selected.name, "ffmpeg-n9.1-latest-win64-gpl-9.1.zip");
        assert_eq!(label, "9.1");
    }

    #[test]
    fn selects_linux_archive_and_master_fallback() {
        let assets = vec![
            asset("ffmpeg-master-latest-linux64-gpl.tar.xz", Some(&"a".repeat(64)), 10),
            asset("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", Some(&"b".repeat(64)), 20),
            asset("ffmpeg-n9.1-latest-linux64-gpl-9.1.zip", Some(&"c".repeat(64)), 30),
        ];
        let (selected, label) = select_ffmpeg_builds_asset(&assets, Target::LinuxX64).unwrap();
        assert_eq!(selected.name, "ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz");
        assert_eq!(label, "9.1");

        let only_master = vec![asset(
            "ffmpeg-master-latest-linux64-gpl.tar.xz",
            Some(&"a".repeat(64)),
            10,
        )];
        let (selected, label) = select_ffmpeg_builds_asset(&only_master, Target::LinuxX64).unwrap();
        assert_eq!(selected.name, "ffmpeg-master-latest-linux64-gpl.tar.xz");
        assert_eq!(label, "master");
    }

    #[test]
    fn rejects_foreign_download_url() {
        let mut assets = vec![asset("ffmpeg-n9.1-latest-win64-gpl-9.1.zip", Some(&"a".repeat(64)), 10)];
        assets[0].url = "https://github.com/evil/repo/releases/download/latest/ffmpeg.zip".to_owned();
        assert!(select_ffmpeg_builds_asset(&assets, Target::WindowsX64).is_err());
    }

    #[test]
    fn selects_macos_assets_by_architecture() {
        let mut assets = Vec::new();
        for name in ["ffmpeg-osx-arm64", "ffprobe-osx-arm64", "ffmpeg-osx-x64", "ffprobe-osx-x64"] {
            let digest = format!("sha256:{}", "a".repeat(64));
            let mut raw = asset(name, None, 100);
            raw.url = format!("https://github.com/{SHAKA_REPO}/releases/download/n8.1.2-2/{name}");
            raw.sha256 = parse_digest(&digest);
            assets.push(raw);
        }
        let (ffmpeg, ffprobe) = select_shaka_assets(&assets, Target::MacOsArm64).unwrap();
        assert_eq!(ffmpeg.name, "ffmpeg-osx-arm64");
        assert_eq!(ffprobe.name, "ffprobe-osx-arm64");
        let (ffmpeg, ffprobe) = select_shaka_assets(&assets, Target::MacOsX64).unwrap();
        assert_eq!(ffmpeg.name, "ffmpeg-osx-x64");
        assert_eq!(ffprobe.name, "ffprobe-osx-x64");
    }

    #[test]
    fn parses_release_json_with_digests_and_sizes() {
        let json = r#"{
            "tag_name": "latest",
            "name": "Latest Auto-Build (2026-12-29 12:42)",
            "assets": [
                {"name": "ffmpeg-n9.1-latest-win64-gpl-9.1.zip", "browser_download_url": "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-n9.1-latest-win64-gpl-9.1.zip", "size": 123, "digest": "sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"},
                {"name": "checksums.sha256", "browser_download_url": "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/checksums.sha256", "size": 55, "digest": null}
            ]
        }"#;
        let (tag, label, assets) = parse_release_json(json).unwrap();
        assert_eq!(tag, "latest");
        assert_eq!(label, "Latest Auto-Build (2026-12-29 12:42)");
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[0].sha256.as_deref(), Some(&"a".repeat(64)[..]));
        assert_eq!(assets[0].size, 123);
        assert_eq!(assets[1].sha256, None);
    }

    #[test]
    fn sha256_matches_known_vector() {
        let directory = std::env::temp_dir().join(format!("audioextractor-sha-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("abc.txt");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn fingerprints_are_deterministic() {
        let first = mac_fingerprint(&"a".repeat(64), &"b".repeat(64));
        let second = mac_fingerprint(&"a".repeat(64), &"b".repeat(64));
        assert_eq!(first, second);
        assert_eq!(first.len(), 64);
        assert_ne!(first, mac_fingerprint(&"b".repeat(64), &"a".repeat(64)));
    }

    #[test]
    fn extracts_only_binaries_from_zip() {
        use std::io::Write as _;
        let directory = std::env::temp_dir().join(format!("audioextractor-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let archive_path = directory.join("test.zip");
        {
            let file = File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
            writer.add_directory("root/", options).unwrap();
            writer.start_file("root/bin/ffmpeg.exe", options).unwrap();
            writer.write_all(b"binary-ffmpeg").unwrap();
            writer.start_file("root/bin/ffprobe.exe", options).unwrap();
            writer.write_all(b"binary-ffprobe").unwrap();
            writer.start_file("root/readme.txt", options).unwrap();
            writer.write_all(b"ignored").unwrap();
            writer.finish().unwrap();
        }
        let destination = directory.join("out");
        let result = extract_archive_binaries(&archive_path, ArchiveKind::Zip, &destination);
        if cfg!(windows) {
            result.unwrap();
            assert_eq!(std::fs::read(destination.join("ffmpeg.exe")).unwrap(), b"binary-ffmpeg");
            assert_eq!(std::fs::read(destination.join("ffprobe.exe")).unwrap(), b"binary-ffprobe");
            assert!(!destination.join("readme.txt").exists());
        } else {
            // Auf Unix werden ffmpeg/ffprobe ohne .exe erwartet.
            assert!(result.is_err());
        }
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[cfg(unix)]
    #[test]
    fn extracts_only_binaries_from_tar_xz() {
        let directory = std::env::temp_dir().join(format!("audioextractor-tar-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let archive_path = directory.join("test.tar.xz");
        {
            let file = File::create(&archive_path).unwrap();
            let encoder = xz2::write::XzEncoder::new(file, 1);
            let mut builder = tar::Builder::new(encoder);
            let mut header = tar::Header::new_gnu();
            header.set_size(10);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, "root/bin/ffmpeg", &b"1234567890"[..]).unwrap();
            let mut header = tar::Header::new_gnu();
            header.set_size(11);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, "root/bin/ffprobe", &b"abcdefghijk"[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let destination = directory.join("out");
        extract_archive_binaries(&archive_path, ArchiveKind::TarXz, &destination).unwrap();
        assert_eq!(std::fs::read(destination.join("ffmpeg")).unwrap(), b"1234567890");
        assert_eq!(std::fs::read(destination.join("ffprobe")).unwrap(), b"abcdefghijk");
        let _ = std::fs::remove_dir_all(&directory);
    }
}
