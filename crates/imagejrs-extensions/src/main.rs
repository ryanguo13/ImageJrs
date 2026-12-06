#![forbid(unsafe_code)]

use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use imagejrs_core::{measure_rect, open_tiff, RectRoi, RoiMeasurement};
use imagejrs_extensions::{run_manifest, Diagnostic, ExtensionOutput};
use serde::Serialize;

const REPORT_VERSION: u64 = 1;
const MAX_MANIFESTS: usize = 64;
const USAGE: &str = "Usage: imagejrs-extension-host run <source.tif> <x0> <y0> <x1> <y1> <manifest.json> [<manifest.json> ...]";

#[derive(Serialize)]
struct Measurement {
    roi: RoiBounds,
    width: u32,
    height: u32,
    count: u64,
    sum: u64,
    mean: f64,
}

#[derive(Serialize)]
struct RoiBounds {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

#[derive(Serialize)]
struct Report {
    version: u64,
    source_path: String,
    measurement: Measurement,
    results: Vec<ManifestResult>,
}

#[derive(Serialize)]
struct ManifestResult {
    index: usize,
    path: String,
    #[serde(flatten)]
    status: ExtensionStatus,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum ExtensionStatus {
    Ok { output: ExtensionOutput },
    Error { diagnostic: Diagnostic },
}

#[derive(Serialize)]
struct RunError {
    version: u64,
    diagnostic: Diagnostic,
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        return if writeln!(io::stdout().lock(), "{USAGE}").is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        };
    }
    match run(&args) {
        Ok(report) => {
            let failed = report
                .results
                .iter()
                .any(|result| matches!(result.status, ExtensionStatus::Error { .. }));
            match write_json(io::stdout().lock(), &report) {
                Ok(()) => ExitCode::from(u8::from(failed)),
                Err(error) => report_error("report_io", error.to_string()),
            }
        }
        Err(error) => report_error(error.code, error.message),
    }
}

fn run(args: &[OsString]) -> Result<Report, Diagnostic> {
    let [command, source, x0, y0, x1, y1, manifests @ ..] = args else {
        return Err(error("usage", USAGE));
    };
    if command != "run" || manifests.is_empty() {
        return Err(error("usage", USAGE));
    }
    if manifests.len() > MAX_MANIFESTS {
        return Err(error(
            "resource_limit",
            format!("At most {MAX_MANIFESTS} manifest paths are allowed per run."),
        ));
    }
    let roi = RectRoi {
        x0: coordinate(x0, "x0")?,
        y0: coordinate(y0, "y0")?,
        x1: coordinate(x1, "x1")?,
        y1: coordinate(y1, "y1")?,
    };
    let source = Path::new(source);
    let plane = open_tiff(source)
        .map_err(|cause| error("source_error", format!("{}: {cause}", source.display())))?;
    let measurement = measure_rect(&plane, roi).map_err(|cause| {
        error(
            "measurement_error",
            format!("{}: {cause}", source.display()),
        )
    })?;
    let results = manifests
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let path = Path::new(path);
            let status = match run_manifest(path, &measurement) {
                Ok(output) => ExtensionStatus::Ok { output },
                Err(diagnostic) => ExtensionStatus::Error { diagnostic },
            };
            ManifestResult {
                index,
                path: path.to_string_lossy().into_owned(),
                status,
            }
        })
        .collect();

    let RoiMeasurement {
        count, sum, mean, ..
    } = measurement;
    Ok(Report {
        version: REPORT_VERSION,
        source_path: source.to_string_lossy().into_owned(),
        measurement: Measurement {
            roi: RoiBounds {
                x0: roi.x0,
                y0: roi.y0,
                x1: roi.x1,
                y1: roi.y1,
            },
            width: plane.width(),
            height: plane.height(),
            count,
            sum,
            mean,
        },
        results,
    })
}

fn coordinate(value: &OsStr, name: &str) -> Result<u32, Diagnostic> {
    value
        .to_str()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| {
            error(
                "usage",
                format!("ROI coordinate {name} must be a u32 integer."),
            )
        })
}

fn error(code: &'static str, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        code,
        message: message.into(),
    }
}

fn report_error(code: &'static str, message: impl Into<String>) -> ExitCode {
    let _ = write_json(
        io::stderr().lock(),
        &RunError {
            version: REPORT_VERSION,
            diagnostic: error(code, message),
        },
    );
    ExitCode::from(2)
}

fn write_json(mut writer: impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut writer, value)?;
    writeln!(writer)?;
    writer.flush()
}
