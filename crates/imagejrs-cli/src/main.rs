#![forbid(unsafe_code)]

mod paths;

use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

use imagejrs_core::{measure_rect, open_tiff, ImageError, MeasurementError, RectRoi};
use imagejrs_document::export_roi_csv;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const VERSION: u64 = 1;
const MAX_JOB_BYTES: u64 = 1024 * 1024;
const USAGE: &str = "Usage: imagejrs-cli run <job.json>";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    version: u64,
    command: Command,
    inputs: Vec<Input>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    MeasureRect { roi: Roi },
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Roi {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl From<Roi> for RectRoi {
    fn from(roi: Roi) -> Self {
        let Roi { x0, y0, x1, y1 } = roi;
        Self { x0, y0, x1, y1 }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    path: String,
    csv: Option<String>,
}

#[derive(Serialize)]
struct Report<'a> {
    version: u64,
    results: Vec<Item<'a>>,
}

#[derive(Serialize)]
struct Item<'a> {
    index: usize,
    path: &'a str,
    #[serde(flatten)]
    outcome: Outcome<'a>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome<'a> {
    Ok {
        measurement: Measurement,
        #[serde(skip_serializing_if = "Option::is_none")]
        csv: Option<&'a str>,
    },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        measurement: Option<Measurement>,
        diagnostic: Diagnostic,
    },
}

#[derive(Serialize)]
struct Measurement {
    roi: Roi,
    width: u32,
    height: u32,
    count: u64,
    sum: u64,
    mean: f64,
}

#[derive(Serialize)]
struct Diagnostic {
    code: &'static str,
    message: String,
}

impl Diagnostic {
    fn new(code: &'static str, message: impl ToString) -> Self {
        Self {
            code,
            message: message.to_string(),
        }
    }
}

#[derive(Serialize)]
struct JobError {
    version: u64,
    diagnostic: Diagnostic,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(diagnostic) => {
            let _ = write_json(
                io::stderr().lock(),
                &JobError {
                    version: VERSION,
                    diagnostic,
                },
            );
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<u8, Diagnostic> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--help" || flag == "-h" => {
            writeln!(io::stdout().lock(), "{USAGE}")
                .map_err(|error| Diagnostic::new("report_io", error))?;
            Ok(0)
        }
        [flag] if flag == "--version" || flag == "-V" => {
            writeln!(
                io::stdout().lock(),
                "imagejrs-cli {}",
                env!("CARGO_PKG_VERSION")
            )
            .map_err(|error| Diagnostic::new("report_io", error))?;
            Ok(0)
        }
        [command, path] if command == "run" => run_job(Path::new(path)),
        _ => Err(Diagnostic::new("usage", USAGE)),
    }
}

fn run_job(path: &Path) -> Result<u8, Diagnostic> {
    let path = std::path::absolute(path).map_err(|error| job_io(path, error))?;
    let job = read_job(&path)?;
    let Command::MeasureRect { roi } = job.command;
    let plans = paths::plan(&path, &job.inputs)?;
    let mut failed = false;
    let results = job
        .inputs
        .iter()
        .zip(plans)
        .enumerate()
        .map(|(index, (input, plan))| {
            let outcome = match measure(input, plan, roi) {
                Ok(outcome) => outcome,
                Err((diagnostic, measurement)) => {
                    failed = true;
                    Outcome::Error {
                        measurement,
                        diagnostic,
                    }
                }
            };
            Item {
                index,
                path: &input.path,
                outcome,
            }
        })
        .collect();
    write_json(
        io::stdout().lock(),
        &Report {
            version: job.version,
            results,
        },
    )
    .map_err(|error| Diagnostic::new("report_io", error))?;
    Ok(u8::from(failed))
}

fn read_job(path: &Path) -> Result<Job, Diagnostic> {
    let file = fs::metadata(path)
        .and_then(|metadata| {
            if !metadata.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expected a regular file",
                ));
            }
            fs::File::open(path)
        })
        .map_err(|error| job_io(path, error))?;
    let mut bytes = Vec::new();
    file.take(MAX_JOB_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| job_io(path, error))?;
    if bytes.len() as u64 > MAX_JOB_BYTES {
        return Err(Diagnostic::new(
            "job_too_large",
            format!("Job exceeds the {MAX_JOB_BYTES}-byte limit"),
        ));
    }
    let json_error = |error| Diagnostic::new("invalid_job", error);
    let value: Value = serde_json::from_slice(&bytes).map_err(json_error)?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| Diagnostic::new("invalid_job", "Expected an integer job version"))?;
    if version != VERSION {
        return Err(Diagnostic::new(
            "unsupported_version",
            format!("Unsupported job version {version}. Expected {VERSION}"),
        ));
    }
    let inputs = value["inputs"]
        .as_array()
        .ok_or_else(|| Diagnostic::new("invalid_job", "Expected an inputs array"))?;
    if inputs.is_empty() {
        return Err(Diagnostic::new(
            "invalid_job",
            "Expected at least one input",
        ));
    }
    if !value["command"].is_object()
        || !value["command"]["roi"].is_object()
        || !inputs.iter().all(Value::is_object)
    {
        return Err(Diagnostic::new(
            "invalid_job",
            "Expected JSON objects for command, roi and each input",
        ));
    }
    // Deserialize the original JSON so serde also rejects duplicate fields.
    serde_json::from_slice(&bytes).map_err(json_error)
}

fn job_io(path: &Path, error: io::Error) -> Diagnostic {
    Diagnostic::new(
        "job_io",
        format!("Cannot read job {}: {error}", path.display()),
    )
}

fn measure(
    input: &Input,
    plan: paths::InputPlan,
    roi: Roi,
) -> Result<Outcome<'_>, (Diagnostic, Option<Measurement>)> {
    let source = plan.source.map_err(|error| (error, None))?;
    let plane = open_tiff(&source).map_err(|error| {
        let code = match error {
            ImageError::Io { .. } => "input_io",
            ImageError::UnrecognizedFormat => "unrecognized_format",
            ImageError::Corrupt(_) => "corrupt_tiff",
            ImageError::Unsupported(_) => "unsupported_tiff",
            ImageError::ResourceLimit(_) => "input_resource_limit",
        };
        (Diagnostic::new(code, error), None)
    })?;
    let values = measure_rect(&plane, roi.into()).map_err(|error| {
        let code = match error {
            MeasurementError::InvalidParameter { .. } => "invalid_roi",
            MeasurementError::SumOverflow { .. } => "measurement_overflow",
            MeasurementError::UnsupportedSamples => "unsupported_samples",
            MeasurementError::NoFiniteSamples => "no_finite_samples",
        };
        (Diagnostic::new(code, error), None)
    })?;
    let measurement = Measurement {
        roi,
        width: plane.width(),
        height: plane.height(),
        count: values.count,
        sum: values.sum,
        mean: values.mean,
    };

    let export = plan.csv.and_then(|destination| {
        if let Some(destination) = destination {
            export_roi_csv(&destination, &source, &plane, values.roi)
                .map_err(|error| Diagnostic::new("csv_export", error))?;
        }
        Ok(())
    });
    match export {
        Ok(()) => Ok(Outcome::Ok {
            measurement,
            csv: input.csv.as_deref(),
        }),
        Err(diagnostic) => Err((diagnostic, Some(measurement))),
    }
}

fn write_json(mut writer: impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()
}
