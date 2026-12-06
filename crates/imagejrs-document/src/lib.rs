//! CSV export and versioned sessions for a single source TIFF plane.

#![forbid(unsafe_code)]

mod imagej_roi;
mod output;
pub use imagej_roi::{read_rois, write_rois, ImagejRoi};

use std::{
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{self, Path, PathBuf},
};

use imagejrs_core::{
    measure_rect, open_tiff, ImageError, MeasurementError, Plane, RectRoi, RoiMeasurement,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const VERSION: u64 = 1;
const SOFTWARE_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_SESSION_BYTES: u64 = 256 * 1024;

#[derive(Debug)]
pub struct RestoredSession {
    pub source: PathBuf,
    pub plane: Plane,
    pub measurement: Option<RoiMeasurement>,
    pub black: u16,
    pub white: u16,
}

/// An immutable Results row, in source pixels and raw intensity units.
#[derive(Clone, Debug)]
pub struct ResultsRow {
    pub source: PathBuf,
    pub title: String,
    pub measurement: imagejrs_core::IntensityMeasurement,
    pub channel: usize,
    pub slice: usize,
    pub frame: usize,
    pub area: f64,
    pub area_unit: String,
    pub length: Option<f64>,
}

/// Atomically save a derived TIFF and protect the originating file by identity.
pub fn save_plane_tiff(
    destination: &Path,
    source: Option<&Path>,
    plane: &Plane,
    calibration: Option<&imagejrs_core::Calibration>,
) -> Result<(), DocumentError> {
    output::replace_protecting(destination, source, |file| {
        imagejrs_core::write_tiff(file, plane, calibration).map_err(io::Error::other)
    })
}

pub fn save_plane_png(
    destination: &Path,
    source: Option<&Path>,
    plane: &Plane,
) -> Result<(), DocumentError> {
    output::replace_protecting(destination, source, |file| {
        imagejrs_core::write_png(file, plane).map_err(io::Error::other)
    })
}

/// Save the complete Results table, retaining the full precision of its measurements.
pub fn export_results_csv(destination: &Path, rows: &[ResultsRow]) -> Result<(), DocumentError> {
    if destination
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff"))
    {
        return Err(invalid_path(
            destination,
            "expected a Results CSV destination",
        ));
    }
    let sources: std::collections::BTreeSet<_> = rows
        .iter()
        .map(|row| row.source.as_path())
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    output::replace_protecting(destination, sources, |file| {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(file);
        writer.write_record([
            "Row",
            "Area",
            "Mean",
            "Min",
            "Max",
            "Image",
            "X",
            "Y",
            "Width",
            "Height",
            "Sum",
            "Channel",
            "Slice",
            "Frame",
            "Count",
            "Area Unit",
            "StdDev",
            "Length",
        ])?;
        for (index, row) in rows.iter().enumerate() {
            let value = &row.measurement;
            let roi = value.roi;
            writer.write_record([
                (index + 1).to_string(),
                row.area.to_string(),
                value.mean.to_string(),
                value.min.to_string(),
                value.max.to_string(),
                row.title.clone(),
                roi.x0.to_string(),
                roi.y0.to_string(),
                (roi.x1 - roi.x0).to_string(),
                (roi.y1 - roi.y0).to_string(),
                value.sum.to_string(),
                row.channel.to_string(),
                row.slice.to_string(),
                row.frame.to_string(),
                value.count.to_string(),
                row.area_unit.clone(),
                value.std_dev.to_string(),
                row.length
                    .map(|length| length.to_string())
                    .unwrap_or_default(),
            ])?;
        }
        writer.flush()
    })
}

#[derive(Debug)]
pub enum DocumentError {
    Io {
        action: &'static str,
        path: PathBuf,
        error: io::Error,
    },
    SourceImage {
        path: PathBuf,
        error: ImageError,
    },
    SourceChanged(PathBuf),
    SourceDestination(PathBuf),
    InvalidPath {
        path: PathBuf,
        reason: &'static str,
    },
    InvalidContrast {
        black: u16,
        white: u16,
    },
    Measurement(MeasurementError),
    SessionTooLarge,
    SessionEncoding(std::str::Utf8Error),
    SessionJson(serde_json::Error),
    UnsupportedVersion(u64),
    InvalidSession(&'static str),
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                action,
                path,
                error,
            } => write!(f, "Cannot {action} {}: {error}", path.display()),
            Self::SourceImage { path, error } => {
                write!(f, "Cannot open source TIFF {}: {error}", path.display())
            }
            Self::SourceChanged(path) => write!(
                f,
                "Source TIFF {} has changed or does not match the active image",
                path.display()
            ),
            Self::SourceDestination(path) => write!(
                f,
                "Output would replace the source TIFF: {}",
                path.display()
            ),
            Self::InvalidPath { path, reason } => {
                write!(f, "Invalid path {}: {reason}", path.display())
            }
            Self::InvalidContrast { black, white } => write!(
                f,
                "Black point ({black}) must be below white point ({white})"
            ),
            Self::Measurement(error) => error.fmt(f),
            Self::SessionTooLarge => {
                write!(f, "Session exceeds the {MAX_SESSION_BYTES}-byte limit")
            }
            Self::SessionEncoding(error) => write!(f, "Session must be encoded as UTF-8: {error}"),
            Self::SessionJson(error) => write!(f, "Invalid session JSON: {error}"),
            Self::UnsupportedVersion(version) => write!(
                f,
                "Unsupported session version {version}; this build supports version {VERSION}"
            ),
            Self::InvalidSession(reason) => write!(f, "Invalid session: {reason}"),
        }
    }
}

impl std::error::Error for DocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            Self::SourceImage { error, .. } => Some(error),
            Self::Measurement(error) => Some(error),
            Self::SessionEncoding(error) => Some(error),
            Self::SessionJson(error) => Some(error),
            _ => None,
        }
    }
}

/// Measure the active source rectangle and atomically write a one-record CSV.
pub fn export_roi_csv(
    destination: &Path,
    source: &Path,
    plane: &Plane,
    roi: RectRoi,
) -> Result<(), DocumentError> {
    let measurement = measure_rect(plane, roi).map_err(DocumentError::Measurement)?;
    let source = verified_source(source, plane)?;
    let image_name = Path::new(&source.path)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid_path(Path::new(&source.path), "expected a source filename"))?;

    output::replace(destination, Path::new(&source.path), |file| {
        let mut csv = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(file);
        csv.write_record([
            "source_path",
            "image_name",
            "plane",
            "width",
            "height",
            "x0",
            "y0",
            "x1",
            "y1",
            "count",
            "sum",
            "mean",
            "intensity_unit",
            "source_sha256",
            "software_version",
        ])?;
        csv.write_record([
            &source.path,
            image_name,
            "XY",
            &source.width.to_string(),
            &source.height.to_string(),
            &roi.x0.to_string(),
            &roi.y0.to_string(),
            &roi.x1.to_string(),
            &roi.y1.to_string(),
            &measurement.count.to_string(),
            &measurement.sum.to_string(),
            &measurement.mean.to_string(),
            "source intensity units",
            &source.sha256,
            SOFTWARE_VERSION,
        ])?;
        csv.flush()
    })
}

/// Save an image reference, optional ROI, and display levels as a version 1 session.
pub fn save_session(
    destination: &Path,
    source: &Path,
    plane: &Plane,
    roi: Option<RectRoi>,
    black: u16,
    white: u16,
) -> Result<(), DocumentError> {
    validate_contrast(black, white)?;
    measure_optional(plane, roi)?;
    let session = Session {
        version: VERSION,
        software_version: SOFTWARE_VERSION.to_owned(),
        source: verified_source(source, plane)?,
        plane: PlaneKind::XY,
        roi: roi.map(|RectRoi { x0, y0, x1, y1 }| SessionRoi { x0, y0, x1, y1 }),
        black,
        white,
    };
    let mut json = serde_json::to_vec_pretty(&session).map_err(DocumentError::SessionJson)?;
    json.push(b'\n');
    if json.len() as u64 > MAX_SESSION_BYTES {
        return Err(DocumentError::SessionTooLarge);
    }
    output::replace(destination, Path::new(&session.source.path), |file| {
        file.write_all(&json)
    })
}

/// Reopen the referenced TIFF, verify its identity, and recompute the measurement.
pub fn load_session(path: &Path) -> Result<RestoredSession, DocumentError> {
    require_regular_file(path, "read session")?;
    let mut json = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_SESSION_BYTES + 1).read_to_end(&mut json))
        .map_err(|error| io_error("read session", path, error))?;
    if json.len() as u64 > MAX_SESSION_BYTES {
        return Err(DocumentError::SessionTooLarge);
    }
    let json = std::str::from_utf8(&json).map_err(DocumentError::SessionEncoding)?;
    let SessionVersion { version } =
        serde_json::from_str(json).map_err(DocumentError::SessionJson)?;
    if version != VERSION {
        return Err(DocumentError::UnsupportedVersion(version));
    }
    let session: Session = serde_json::from_str(json).map_err(DocumentError::SessionJson)?;
    validate_contrast(session.black, session.white)?;
    if session.software_version.trim().is_empty() {
        return Err(DocumentError::InvalidSession("software_version is empty"));
    }
    if session.source.width == 0 || session.source.height == 0 {
        return Err(DocumentError::InvalidSession(
            "source dimensions must be positive",
        ));
    }
    if session.source.sha256.len() != 64
        || !session
            .source
            .sha256
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(DocumentError::InvalidSession(
            "source SHA-256 must be 64 lowercase hexadecimal digits",
        ));
    }
    let source = Path::new(&session.source.path);
    if !source.is_absolute() || session.source.path.contains('\0') {
        return Err(invalid_path(
            source,
            "expected an absolute source path without NUL characters",
        ));
    }
    let plane = read_source(source)?;
    if plane.width() != session.source.width
        || plane.height() != session.source.height
        || plane_digest(&plane) != session.source.sha256
    {
        return Err(DocumentError::SourceChanged(source.to_owned()));
    }
    let roi = session
        .roi
        .map(|SessionRoi { x0, y0, x1, y1 }| RectRoi { x0, y0, x1, y1 });
    let measurement = measure_optional(&plane, roi)?;
    Ok(RestoredSession {
        source: source.to_owned(),
        plane,
        measurement,
        black: session.black,
        white: session.white,
    })
}

#[derive(Deserialize)]
struct SessionVersion {
    version: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Session {
    version: u64,
    software_version: String,
    source: SessionSource,
    plane: PlaneKind,
    // Explicit null clears the selection. A missing key is a malformed session.
    #[serde(deserialize_with = "Option::deserialize")]
    roi: Option<SessionRoi>,
    black: u16,
    white: u16,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionSource {
    path: String,
    width: u32,
    height: u32,
    sha256: String,
}

#[derive(Deserialize, Serialize)]
enum PlaneKind {
    XY,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SessionRoi {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

fn validate_contrast(black: u16, white: u16) -> Result<(), DocumentError> {
    if black >= white {
        return Err(DocumentError::InvalidContrast { black, white });
    }
    Ok(())
}

fn measure_optional(
    plane: &Plane,
    roi: Option<RectRoi>,
) -> Result<Option<RoiMeasurement>, DocumentError> {
    roi.map(|roi| measure_rect(plane, roi))
        .transpose()
        .map_err(DocumentError::Measurement)
}

fn verified_source(path: &Path, plane: &Plane) -> Result<SessionSource, DocumentError> {
    let path = absolute_path(path)?;
    let display_path = session_path_text(&path)?;
    if read_source(&path)? != *plane {
        return Err(DocumentError::SourceChanged(path));
    }
    Ok(SessionSource {
        path: display_path.to_owned(),
        width: plane.width(),
        height: plane.height(),
        sha256: plane_digest(plane),
    })
}

fn read_source(path: &Path) -> Result<Plane, DocumentError> {
    require_regular_file(path, "read source TIFF")?;
    open_tiff(path).map_err(|error| DocumentError::SourceImage {
        path: path.to_owned(),
        error,
    })
}

fn plane_digest(plane: &Plane) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ImageJRS XY u16 v1\0");
    hasher.update(plane.width().to_le_bytes());
    hasher.update(plane.height().to_le_bytes());
    let mut encoded = [0; 8192];
    for pixels in plane.pixels().chunks(encoded.len() / 2) {
        let bytes = &mut encoded[..pixels.len() * 2];
        for (sample, bytes) in pixels.iter().zip(bytes.chunks_exact_mut(2)) {
            bytes.copy_from_slice(&sample.to_le_bytes());
        }
        hasher.update(bytes);
    }
    format!("{:x}", hasher.finalize())
}

fn session_path_text(path: &Path) -> Result<&str, DocumentError> {
    path.to_str()
        .ok_or_else(|| invalid_path(path, "source path cannot be represented as UTF-8"))
}

fn require_regular_file(path: &Path, action: &'static str) -> Result<(), DocumentError> {
    let metadata = fs::metadata(path).map_err(|error| io_error(action, path, error))?;
    if !metadata.is_file() {
        return Err(invalid_path(path, "expected a regular file"));
    }
    Ok(())
}

fn absolute_path(path: &Path) -> Result<PathBuf, DocumentError> {
    path::absolute(path).map_err(|error| io_error("resolve path", path, error))
}

fn invalid_path(path: &Path, reason: &'static str) -> DocumentError {
    DocumentError::InvalidPath {
        path: path.to_owned(),
        reason,
    }
}

fn io_error(action: &'static str, path: &Path, error: io::Error) -> DocumentError {
    DocumentError::Io {
        action,
        path: path.to_owned(),
        error,
    }
}
