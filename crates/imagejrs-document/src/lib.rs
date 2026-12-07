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
const MAX_RESULTS_CSV_BYTES: u64 = 64 * 1024 * 1024;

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
    pub perimeter: Option<f64>,
    pub circularity: Option<f64>,
    pub mode: Option<f64>,
    pub median: Option<f64>,
    pub centroid_x: Option<f64>,
    pub centroid_y: Option<f64>,
    pub xm: Option<f64>,
    pub ym: Option<f64>,
    pub bx: Option<f64>,
    pub by: Option<f64>,
    pub major: Option<f64>,
    pub minor: Option<f64>,
    pub angle: Option<f64>,
    pub aspect_ratio: Option<f64>,
    pub roundness: Option<f64>,
    pub solidity: Option<f64>,
    pub feret: Option<f64>,
    pub min_feret: Option<f64>,
    pub feret_angle: Option<f64>,
    pub int_den: Option<f64>,
    pub raw_int_den: Option<f64>,
    pub skewness: Option<f64>,
    pub kurtosis: Option<f64>,
    pub area_fraction: Option<f64>,
    pub label: Option<String>,
}

impl Default for ResultsRow {
    fn default() -> Self {
        Self {
            source: PathBuf::new(),
            title: String::new(),
            measurement: imagejrs_core::IntensityMeasurement {
                roi: RectRoi {
                    x0: 0,
                    y0: 0,
                    x1: 0,
                    y1: 0,
                },
                count: 0,
                sum: 0.0,
                mean: 0.0,
                min: 0.0,
                max: 0.0,
                std_dev: 0.0,
            },
            channel: 0,
            slice: 0,
            frame: 0,
            area: 0.0,
            area_unit: String::new(),
            length: None,
            perimeter: None,
            circularity: None,
            mode: None,
            median: None,
            centroid_x: None,
            centroid_y: None,
            xm: None,
            ym: None,
            bx: None,
            by: None,
            major: None,
            minor: None,
            angle: None,
            aspect_ratio: None,
            roundness: None,
            solidity: None,
            feret: None,
            min_feret: None,
            feret_angle: None,
            int_den: None,
            raw_int_den: None,
            skewness: None,
            kurtosis: None,
            area_fraction: None,
            label: None,
        }
    }
}

fn collect_protected_sources(protected_sources: &[PathBuf]) -> std::collections::BTreeSet<&Path> {
    protected_sources
        .iter()
        .map(PathBuf::as_path)
        .filter(|path| !path.as_os_str().is_empty())
        .collect()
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

/// Atomically overwrite a TIFF plane in place (intended for `File > Save`).
pub fn overwrite_plane_tiff(
    path: &Path,
    plane: &Plane,
    calibration: Option<&imagejrs_core::Calibration>,
) -> Result<(), DocumentError> {
    output::write_atomic_overwrite(path, |file| {
        imagejrs_core::write_tiff(file, plane, calibration).map_err(io::Error::other)
    })
}

/// Atomically save a full stack TIFF and protect originating source files by identity.
pub fn save_stack_tiff(
    destination: &Path,
    stack: &imagejrs_core::Stack,
    protected_sources: &[PathBuf],
) -> Result<(), DocumentError> {
    output::replace_protecting(
        destination,
        collect_protected_sources(protected_sources),
        |file| imagejrs_core::write_tiff_stack(file, stack).map_err(io::Error::other),
    )
}

/// Atomically overwrite a full stack TIFF in place (intended for `File > Save`).
pub fn overwrite_stack_tiff(
    path: &Path,
    stack: &imagejrs_core::Stack,
) -> Result<(), DocumentError> {
    output::write_atomic_overwrite(path, |file| {
        imagejrs_core::write_tiff_stack(file, stack).map_err(io::Error::other)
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

/// Atomically save a derived JPEG image and protect the originating file by identity.
pub fn save_plane_jpeg(
    destination: &Path,
    source: Option<&Path>,
    plane: &Plane,
    quality: u8,
) -> Result<(), DocumentError> {
    output::replace_protecting(destination, source, |file| {
        imagejrs_core::formats::write_jpeg(file, plane, quality).map_err(io::Error::other)
    })
}

/// Atomically save a derived BMP image and protect the originating file by identity.
pub fn save_plane_bmp(
    destination: &Path,
    source: Option<&Path>,
    plane: &Plane,
) -> Result<(), DocumentError> {
    output::replace_protecting(destination, source, |file| {
        imagejrs_core::formats::write_bmp(file, plane).map_err(io::Error::other)
    })
}

/// Atomically save a derived single-frame GIF image and protect the originating file by identity.
pub fn save_plane_gif(
    destination: &Path,
    source: Option<&Path>,
    plane: &Plane,
) -> Result<(), DocumentError> {
    output::replace_protecting(destination, source, |file| {
        imagejrs_core::formats::write_gif_plane(file, plane).map_err(io::Error::other)
    })
}

/// Atomically save an entire stack as an animated GIF and protect originating source files by identity.
pub fn save_stack_gif(
    destination: &Path,
    stack: &imagejrs_core::Stack,
    fps: u16,
    protected_sources: &[PathBuf],
) -> Result<(), DocumentError> {
    output::replace_protecting(
        destination,
        collect_protected_sources(protected_sources),
        |file| imagejrs_core::formats::write_gif_stack(file, stack, fps).map_err(io::Error::other),
    )
}

/// Atomically save a plane as an ImageJ tab-delimited text image and protect the originating file by identity.
pub fn save_text_image(
    destination: &Path,
    source: Option<&Path>,
    plane: &Plane,
) -> Result<(), DocumentError> {
    output::replace_protecting(destination, source, |file| {
        imagejrs_core::formats::write_text_image(file, plane).map_err(io::Error::other)
    })
}

/// Atomically save a stack as raw big-endian binary pixels and protect originating source files by identity.
pub fn save_raw(
    destination: &Path,
    stack: &imagejrs_core::Stack,
    protected_sources: &[PathBuf],
) -> Result<(), DocumentError> {
    output::replace_protecting(
        destination,
        collect_protected_sources(protected_sources),
        |file| imagejrs_core::formats::write_raw(file, stack).map_err(io::Error::other),
    )
}

/// Atomically save a 256-entry RGB lookup table in classic 768-byte binary `.lut` format.
pub fn save_lut(destination: &Path, table: &[[u8; 3]; 256]) -> Result<(), DocumentError> {
    output::replace_protecting(destination, [], |file| {
        imagejrs_core::formats::write_lut(file, table).map_err(io::Error::other)
    })
}

/// Atomically save each plane in `stack` as sequential files `{prefix}{index:04}.{ext}` inside `dir`.
pub fn save_image_sequence(
    dir: &Path,
    prefix: &str,
    ext: &str,
    stack: &imagejrs_core::Stack,
) -> Result<Vec<PathBuf>, DocumentError> {
    let planes = stack.planes();
    if planes.is_empty() {
        return Err(io_error(
            "save image sequence",
            dir,
            io::Error::new(io::ErrorKind::InvalidInput, "stack cannot be empty"),
        ));
    }
    if prefix.contains(['/', '\\', '\0']) || prefix == "." || prefix == ".." {
        return Err(invalid_path(dir, "invalid image sequence filename prefix"));
    }
    let ext_clean = ext.strip_prefix('.').unwrap_or(ext);
    if ext_clean.is_empty() || ext_clean.contains(['/', '\\', '\0', '.']) {
        return Err(invalid_path(dir, "invalid image sequence extension"));
    }
    let ext_lower = ext_clean.to_ascii_lowercase();
    if !matches!(
        ext_lower.as_str(),
        "tif" | "tiff" | "png" | "jpg" | "jpeg" | "bmp" | "gif" | "txt" | "tsv"
    ) {
        return Err(invalid_path(
            &dir.join(format!("{prefix}0000.{ext_clean}")),
            "unsupported image sequence extension",
        ));
    }
    if ext_lower == "png"
        && planes
            .iter()
            .any(|plane| matches!(plane.samples(), imagejrs_core::Samples::Gray32(_)))
    {
        return Err(io_error(
            "save image sequence",
            dir,
            io::Error::other(ImageError::Unsupported(
                "PNG cannot store 32-bit float grayscale".into(),
            )),
        ));
    }
    match fs::metadata(dir) {
        Ok(meta) if !meta.is_dir() => {
            return Err(invalid_path(dir, "expected an output directory"));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|e| io_error("create output directory", dir, e))?;
        }
        Err(err) => return Err(io_error("check output directory", dir, err)),
    }

    let mut written = Vec::with_capacity(planes.len());
    for (idx, plane) in planes.iter().enumerate() {
        let file_path = dir.join(format!("{prefix}{idx:04}.{ext_clean}"));
        output::replace_protecting(&file_path, [], |file| {
            let res = match ext_lower.as_str() {
                "tif" | "tiff" => {
                    imagejrs_core::write_tiff(file, plane, stack.calibration.as_ref())
                }
                "png" => imagejrs_core::write_png(file, plane),
                "jpg" | "jpeg" => imagejrs_core::formats::write_jpeg(file, plane, 95),
                "bmp" => imagejrs_core::formats::write_bmp(file, plane),
                "gif" => imagejrs_core::formats::write_gif_plane(file, plane),
                "txt" | "tsv" => imagejrs_core::formats::write_text_image(file, plane),
                _ => unreachable!("extension validated above"),
            };
            res.map_err(io::Error::other)
        })?;
        written.push(file_path);
    }
    Ok(written)
}

struct ExtColumnSpec {
    header: &'static str,
    aliases: &'static [&'static str],
    get_opt: fn(&ResultsRow) -> Option<String>,
    set_opt: fn(&mut ResultsRow, &str) -> Result<(), String>,
}

macro_rules! f64_ext_col {
    ($field:ident, $header:literal, $aliases:expr) => {
        ExtColumnSpec {
            header: $header,
            aliases: $aliases,
            get_opt: |row| row.$field.map(|value| value.to_string()),
            set_opt: |row, raw| {
                row.$field = if raw.is_empty() {
                    None
                } else {
                    Some(
                        raw.parse::<f64>()
                            .map_err(|err| format!("invalid {} '{raw}': {err}", $header))?,
                    )
                };
                Ok(())
            },
        }
    };
}

const EXT_RESULTS_COLUMNS: &[ExtColumnSpec] = &[
    f64_ext_col!(mode, "Mode", &["mode"]),
    f64_ext_col!(median, "Median", &["median"]),
    f64_ext_col!(
        centroid_x,
        "CentroidX",
        &["centroidx", "centroid_x", "centroid x"]
    ),
    f64_ext_col!(
        centroid_y,
        "CentroidY",
        &["centroidy", "centroid_y", "centroid y"]
    ),
    f64_ext_col!(xm, "XM", &["xm"]),
    f64_ext_col!(ym, "YM", &["ym"]),
    f64_ext_col!(bx, "BX", &["bx"]),
    f64_ext_col!(by, "BY", &["by"]),
    f64_ext_col!(major, "Major", &["major"]),
    f64_ext_col!(minor, "Minor", &["minor"]),
    f64_ext_col!(angle, "Angle", &["angle"]),
    f64_ext_col!(
        aspect_ratio,
        "AR",
        &["ar", "aspectratio", "aspect_ratio", "aspect ratio"]
    ),
    f64_ext_col!(roundness, "Round", &["round", "roundness"]),
    f64_ext_col!(solidity, "Solidity", &["solidity"]),
    f64_ext_col!(feret, "Feret", &["feret"]),
    f64_ext_col!(
        min_feret,
        "MinFeret",
        &["minferet", "min_feret", "min feret"]
    ),
    f64_ext_col!(
        feret_angle,
        "FeretAngle",
        &["feretangle", "feret_angle", "feret angle"]
    ),
    f64_ext_col!(int_den, "IntDen", &["intden", "int_den", "int den"]),
    f64_ext_col!(
        raw_int_den,
        "RawIntDen",
        &["rawintden", "raw_int_den", "raw int den"]
    ),
    f64_ext_col!(skewness, "Skew", &["skew", "skewness"]),
    f64_ext_col!(kurtosis, "Kurt", &["kurt", "kurtosis"]),
    f64_ext_col!(
        area_fraction,
        "%Area",
        &["%area", "areafraction", "area_fraction", "area fraction"]
    ),
    ExtColumnSpec {
        header: "Label",
        aliases: &["label"],
        get_opt: |row| row.label.clone(),
        set_opt: |row, raw| {
            row.label = if raw.is_empty() {
                None
            } else {
                Some(raw.to_owned())
            };
            Ok(())
        },
    },
];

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
    let active_ext: Vec<&ExtColumnSpec> = EXT_RESULTS_COLUMNS
        .iter()
        .filter(|col| rows.iter().any(|row| (col.get_opt)(row).is_some()))
        .collect();
    output::replace_protecting(destination, sources, |file| {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(file);
        let mut header: Vec<&str> = vec![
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
            "Perimeter",
            "Circularity",
        ];
        for col in &active_ext {
            header.push(col.header);
        }
        writer.write_record(header)?;
        for (index, row) in rows.iter().enumerate() {
            let value = &row.measurement;
            let roi = value.roi;
            let mut record = vec![
                (index + 1).to_string(),
                row.area.to_string(),
                value.mean.to_string(),
                value.min.to_string(),
                value.max.to_string(),
                row.title.clone(),
                roi.x0.to_string(),
                roi.y0.to_string(),
                roi.width().to_string(),
                roi.height().to_string(),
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
                row.perimeter
                    .map(|perimeter| perimeter.to_string())
                    .unwrap_or_default(),
                row.circularity
                    .map(|circularity| circularity.to_string())
                    .unwrap_or_default(),
            ];
            for col in &active_ext {
                record.push((col.get_opt)(row).unwrap_or_default());
            }
            writer.write_record(record)?;
        }
        writer.flush()
    })
}

/// Import a Results CSV table produced by `export_results_csv` or compatible ImageJ tables.
pub fn import_results_csv(path: &Path) -> Result<Vec<ResultsRow>, DocumentError> {
    require_regular_file(path, "read results CSV")?;
    let mut raw_bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take(MAX_RESULTS_CSV_BYTES + 1)
                .read_to_end(&mut raw_bytes)
        })
        .map_err(|error| io_error("read results CSV", path, error))?;
    if raw_bytes.len() as u64 > MAX_RESULTS_CSV_BYTES {
        return Err(io_error(
            "read results CSV",
            path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Results CSV exceeds the {MAX_RESULTS_CSV_BYTES}-byte limit"),
            ),
        ));
    }
    let invalid_csv = |msg: String| {
        io_error(
            "parse results CSV",
            path,
            io::Error::new(io::ErrorKind::InvalidData, msg),
        )
    };
    let text = std::str::from_utf8(&raw_bytes)
        .map_err(|err| invalid_csv(format!("Results CSV must be valid UTF-8: {err}")))?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(text.as_bytes());
    let headers = reader
        .headers()
        .map_err(|err| invalid_csv(err.to_string()))?
        .clone();
    if headers.is_empty() {
        return Err(invalid_csv("Results CSV is missing a header row".into()));
    }

    enum ColKind {
        Ignore,
        Source,
        Area,
        Mean,
        Min,
        Max,
        Image,
        X,
        Y,
        Width,
        Height,
        Sum,
        Channel,
        Slice,
        Frame,
        Count,
        AreaUnit,
        StdDev,
        Length,
        Perimeter,
        Circularity,
        Ext(&'static ExtColumnSpec),
    }

    let col_kinds: Vec<ColKind> = headers
        .iter()
        .map(|raw| {
            let norm = raw.trim().to_ascii_lowercase();
            match norm.as_str() {
                "" | "row" => ColKind::Ignore,
                "source" | "source_path" => ColKind::Source,
                "area" => ColKind::Area,
                "mean" => ColKind::Mean,
                "min" => ColKind::Min,
                "max" => ColKind::Max,
                "image" => ColKind::Image,
                "x" => ColKind::X,
                "y" => ColKind::Y,
                "width" => ColKind::Width,
                "height" => ColKind::Height,
                "sum" => ColKind::Sum,
                "channel" => ColKind::Channel,
                "slice" => ColKind::Slice,
                "frame" => ColKind::Frame,
                "count" => ColKind::Count,
                "area unit" | "area_unit" => ColKind::AreaUnit,
                "stddev" | "std_dev" => ColKind::StdDev,
                "length" => ColKind::Length,
                "perimeter" => ColKind::Perimeter,
                "circularity" => ColKind::Circularity,
                other => EXT_RESULTS_COLUMNS
                    .iter()
                    .find(|spec| spec.aliases.contains(&other))
                    .map_or(ColKind::Ignore, ColKind::Ext),
            }
        })
        .collect();

    let parse_req_f64 = |val: &str, name: &str, row_num: usize| -> Result<f64, DocumentError> {
        val.parse::<f64>()
            .map_err(|err| invalid_csv(format!("row {row_num}: invalid {name} '{val}': {err}")))
    };
    let parse_opt_f64 =
        |val: &str, name: &str, row_num: usize| -> Result<Option<f64>, DocumentError> {
            if val.is_empty() {
                Ok(None)
            } else {
                parse_req_f64(val, name, row_num).map(Some)
            }
        };

    let mut rows = Vec::new();
    for (idx, record_res) in reader.records().enumerate() {
        let row_num = idx + 1;
        let record = record_res.map_err(|err| invalid_csv(err.to_string()))?;
        let mut row = ResultsRow::default();
        let mut x0: u32 = 0;
        let mut y0: u32 = 0;
        let mut width: u32 = 0;
        let mut height: u32 = 0;

        for (col_idx, raw_val) in record.iter().enumerate() {
            let val = raw_val.trim();
            match col_kinds.get(col_idx).unwrap_or(&ColKind::Ignore) {
                ColKind::Ignore => {}
                ColKind::Source => row.source = PathBuf::from(raw_val),
                ColKind::Area => row.area = parse_req_f64(val, "Area", row_num)?,
                ColKind::Mean => row.measurement.mean = parse_req_f64(val, "Mean", row_num)?,
                ColKind::Min => row.measurement.min = parse_req_f64(val, "Min", row_num)?,
                ColKind::Max => row.measurement.max = parse_req_f64(val, "Max", row_num)?,
                ColKind::Image => row.title = raw_val.to_owned(),
                ColKind::X => {
                    x0 = val.parse::<u32>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid X '{val}': {err}"))
                    })?;
                }
                ColKind::Y => {
                    y0 = val.parse::<u32>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Y '{val}': {err}"))
                    })?;
                }
                ColKind::Width => {
                    width = val.parse::<u32>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Width '{val}': {err}"))
                    })?;
                }
                ColKind::Height => {
                    height = val.parse::<u32>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Height '{val}': {err}"))
                    })?;
                }
                ColKind::Sum => row.measurement.sum = parse_req_f64(val, "Sum", row_num)?,
                ColKind::Channel => {
                    row.channel = val.parse::<usize>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Channel '{val}': {err}"))
                    })?;
                }
                ColKind::Slice => {
                    row.slice = val.parse::<usize>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Slice '{val}': {err}"))
                    })?;
                }
                ColKind::Frame => {
                    row.frame = val.parse::<usize>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Frame '{val}': {err}"))
                    })?;
                }
                ColKind::Count => {
                    row.measurement.count = val.parse::<u64>().map_err(|err| {
                        invalid_csv(format!("row {row_num}: invalid Count '{val}': {err}"))
                    })?;
                }
                ColKind::AreaUnit => row.area_unit = raw_val.to_owned(),
                ColKind::StdDev => row.measurement.std_dev = parse_req_f64(val, "StdDev", row_num)?,
                ColKind::Length => row.length = parse_opt_f64(val, "Length", row_num)?,
                ColKind::Perimeter => row.perimeter = parse_opt_f64(val, "Perimeter", row_num)?,
                ColKind::Circularity => {
                    row.circularity = parse_opt_f64(val, "Circularity", row_num)?
                }
                ColKind::Ext(spec) => {
                    (spec.set_opt)(&mut row, if spec.header == "Label" { raw_val } else { val })
                        .map_err(|msg| invalid_csv(format!("row {row_num}: {msg}")))?;
                }
            }
        }
        let x1 = x0
            .checked_add(width)
            .ok_or_else(|| invalid_csv(format!("row {row_num}: X + Width overflows u32")))?;
        let y1 = y0
            .checked_add(height)
            .ok_or_else(|| invalid_csv(format!("row {row_num}: Y + Height overflows u32")))?;
        row.measurement.roi = RectRoi { x0, y0, x1, y1 };
        rows.push(row);
    }
    Ok(rows)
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
