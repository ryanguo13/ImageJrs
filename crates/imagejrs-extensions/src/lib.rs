//! Bounded arithmetic extensions over existing rectangular ROI measurements.

#![forbid(unsafe_code)]

use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

use imagejrs_core::RoiMeasurement;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

const VERSION: u64 = 1;
const PROTOCOL: &str = "imagejrs.roi-measurement.v1";
const MAX_MANIFEST_BYTES: usize = 16 * 1024;
const MAX_OPERATIONS: usize = 128;

#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
}

impl Diagnostic {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ExtensionOutput {
    pub id: String,
    pub value: f64,
}

#[derive(Deserialize)]
struct ManifestHeader {
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestV1<'a> {
    #[serde(rename = "version")]
    _version: u64,
    protocol: String,
    id: String,
    #[serde(borrow)]
    program: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Instruction {
    Load { field: Field },
    Constant { value: f64 },
    Add {},
    Subtract {},
    Multiply {},
    Divide {},
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Field {
    Count,
    Sum,
    Mean,
}

/// Load one explicitly selected manifest and evaluate it with a fresh operand stack.
pub fn run_manifest(
    path: &Path,
    measurement: &RoiMeasurement,
) -> Result<ExtensionOutput, Diagnostic> {
    let bytes = read_manifest(path)?;
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(Diagnostic::new(
            "invalid_manifest",
            "Manifest must be a JSON object.",
        ));
    }
    let invalid_json =
        |error: serde_json::Error| Diagnostic::new("invalid_manifest", error.to_string());
    let header: ManifestHeader = serde_json::from_slice(&bytes).map_err(invalid_json)?;
    if header.version != VERSION {
        return Err(Diagnostic::new(
            "unsupported_version",
            format!(
                "Manifest version {} is unsupported. Expected {VERSION}.",
                header.version
            ),
        ));
    }

    let manifest: ManifestV1<'_> = serde_json::from_slice(&bytes).map_err(invalid_json)?;
    if manifest.protocol != PROTOCOL {
        return Err(Diagnostic::new(
            "unsupported_protocol",
            format!("Unsupported measurement protocol. Expected {PROTOCOL}."),
        ));
    }
    if manifest.id.is_empty()
        || manifest.id.len() > 64
        || !manifest
            .id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(Diagnostic::new(
            "invalid_manifest",
            "Extension id must have 1 to 64 ASCII letters, digits, dots, underscores or hyphens.",
        ));
    }
    let instructions: Vec<&RawValue> =
        serde_json::from_str(manifest.program.get()).map_err(invalid_json)?;
    if instructions.len() > MAX_OPERATIONS {
        return Err(Diagnostic::new(
            "resource_limit",
            format!("Program exceeds {MAX_OPERATIONS} instructions."),
        ));
    }
    let program = instructions
        .into_iter()
        .enumerate()
        .map(|(index, instruction)| {
            if !instruction.get().starts_with('{') {
                return Err(Diagnostic::new(
                    "invalid_manifest",
                    format!("Instruction {} must be a JSON object.", index + 1),
                ));
            }
            serde_json::from_str(instruction.get()).map_err(invalid_json)
        })
        .collect::<Result<Vec<Instruction>, _>>()?;

    let value = evaluate(&program, measurement)?;
    Ok(ExtensionOutput {
        id: manifest.id,
        value,
    })
}

fn read_manifest(path: &Path) -> Result<Vec<u8>, Diagnostic> {
    let io_error = |error: io::Error| Diagnostic::new("manifest_io", error.to_string());
    let regular_file = fs::metadata(path).map_err(io_error)?.is_file();
    if !regular_file {
        return Err(Diagnostic::new(
            "manifest_io",
            "Expected a regular manifest file.",
        ));
    }
    let file = File::open(path).map_err(io_error)?;
    if !file.metadata().map_err(io_error)?.is_file() {
        return Err(Diagnostic::new(
            "manifest_io",
            "Expected a regular manifest file.",
        ));
    }
    let mut bytes = Vec::new();
    file.take((MAX_MANIFEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(Diagnostic::new(
            "resource_limit",
            format!("Manifest exceeds {MAX_MANIFEST_BYTES} bytes."),
        ));
    }
    Ok(bytes)
}

fn evaluate(program: &[Instruction], measurement: &RoiMeasurement) -> Result<f64, Diagnostic> {
    let mut stack = Vec::with_capacity(program.len());
    for (index, instruction) in program.iter().enumerate() {
        let invalid_stack = || {
            Diagnostic::new(
                "invalid_program",
                format!("Instruction {} requires two operands.", index + 1),
            )
        };
        let trap = |message: &str| {
            Diagnostic::new(
                "extension_trap",
                format!("Instruction {}: {message}", index + 1),
            )
        };
        let value = match instruction {
            Instruction::Load { field } => match field {
                Field::Count => measurement.count as f64,
                Field::Sum => measurement.sum as f64,
                Field::Mean => measurement.mean,
            },
            Instruction::Constant { value } => *value,
            operation => {
                let right = stack.pop().ok_or_else(invalid_stack)?;
                let left = stack.pop().ok_or_else(invalid_stack)?;
                match operation {
                    Instruction::Add {} => left + right,
                    Instruction::Subtract {} => left - right,
                    Instruction::Multiply {} => left * right,
                    Instruction::Divide {} if right == 0.0 => {
                        return Err(trap("Division by zero."))
                    }
                    Instruction::Divide {} => left / right,
                    Instruction::Load { .. } | Instruction::Constant { .. } => unreachable!(),
                }
            }
        };
        if !value.is_finite() {
            return Err(trap("Non-finite value."));
        }
        stack.push(value);
    }

    match stack.as_slice() {
        [value] => Ok(*value),
        _ => Err(Diagnostic::new(
            "invalid_program",
            "Program must leave exactly one value on the stack.",
        )),
    }
}
