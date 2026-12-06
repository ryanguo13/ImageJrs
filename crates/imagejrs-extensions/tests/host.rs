use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{json, Value};

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name)
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/calibration-slide-16bit.tif")
}

fn command(source: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_imagejrs-extension-host"));
    command.arg("run").arg(source);
    command
}

fn run(source: &Path, manifests: &[&Path]) -> Output {
    command(source)
        .args(["1", "1", "4", "3"])
        .args(manifests)
        .output()
        .unwrap()
}

fn manifest(directory: &Path, id: &str, program: Value) -> PathBuf {
    let path = directory.join(format!("{id}.json"));
    fs::write(
        &path,
        json!({
            "version": 1,
            "protocol": "imagejrs.roi-measurement.v1",
            "id": id,
            "program": program,
        })
        .to_string(),
    )
    .unwrap();
    path
}

#[test]
fn continues_in_one_process_and_preserves_the_input() {
    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("参考 图像.tif");
    let original = fs::read(fixture()).unwrap();
    fs::write(&source, &original).unwrap();
    let success = example("normalized-mean.json");
    let division = example("division-by-zero.json");
    let version = scratch.path().join("future-version.json");
    fs::write(&version, r#"{"version":2}"#).unwrap();
    let protocol = scratch.path().join("future-protocol.json");
    fs::write(
        &protocol,
        r#"{"version":1,"protocol":"imagejrs.roi-measurement.v2","id":"future","program":[]}"#,
    )
    .unwrap();
    let limit = manifest(
        scratch.path(),
        "over-budget",
        json!(vec![json!({"op":"load", "field":"mean"}); 129]),
    );
    let overflow = manifest(
        scratch.path(),
        "overflow",
        json!([
            { "op": "constant", "value": 1e308 },
            { "op": "constant", "value": 2 },
            { "op": "multiply" }
        ]),
    );
    let missing = scratch.path().join("missing.json");

    let output = run(
        &source,
        &[
            &success, &division, &version, &protocol, &limit, &overflow, &missing, &success,
        ],
    );

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["version"], 1);
    assert_eq!(report["source_path"], source.to_str().unwrap());
    assert_eq!(
        report["measurement"],
        json!({
            "width": 5, "height": 4,
            "roi": { "x0": 1, "y0": 1, "x1": 4, "y1": 3 },
            "count": 6, "sum": 59577, "mean": 9929.5
        })
    );
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 8);
    for (index, result) in results.iter().enumerate() {
        assert_eq!(result["index"], index);
    }
    for index in [0, 7] {
        assert_eq!(results[index]["status"], "ok");
        assert_eq!(results[index]["output"]["id"], "normalized-mean");
        let value = results[index]["output"]["value"].as_f64().unwrap();
        assert!((value - 9929.5 / 65535.0).abs() < 1e-15);
    }
    for (result, code) in results[1..7].iter().zip([
        "extension_trap",
        "unsupported_version",
        "unsupported_protocol",
        "resource_limit",
        "extension_trap",
        "manifest_io",
    ]) {
        assert_eq!(result["status"], "error");
        assert_eq!(result["diagnostic"]["code"], code);
        assert!(!result["diagnostic"]["message"].as_str().unwrap().is_empty());
        assert!(result.get("output").is_none());
    }
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn runs_an_external_formula_and_checks_the_exact_byte_limit() {
    let scratch = tempfile::tempdir().unwrap();
    let formula = manifest(
        scratch.path(),
        "difference",
        json!([
            { "op": "load", "field": "count" },
            { "op": "constant", "value": 2 },
            { "op": "subtract" },
            { "op": "constant", "value": 3 },
            { "op": "multiply" },
            { "op": "constant", "value": 1 },
            { "op": "add" }
        ]),
    );
    let mut bytes = fs::read(&formula).unwrap();
    bytes.resize(16_384, b' ');
    fs::write(&formula, &bytes).unwrap();
    let success = run(&fixture(), &[&formula]);
    assert_eq!(success.status.code(), Some(0));
    let report: Value = serde_json::from_slice(&success.stdout).unwrap();
    assert_eq!(
        report["results"][0]["output"],
        json!({"id": "difference", "value": 13.0})
    );

    bytes.push(b' ');
    fs::write(&formula, &bytes).unwrap();
    let error = run(&fixture(), &[&formula]);
    assert_eq!(error.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&error.stdout).unwrap();
    assert_eq!(report["results"][0]["diagnostic"]["code"], "resource_limit");
}

#[test]
fn rejects_unknown_instructions_fields_and_wrong_stack_shapes() {
    let scratch = tempfile::tempdir().unwrap();
    let unknown = manifest(scratch.path(), "unknown", json!([{ "op": "unknown" }]));
    let extra = manifest(
        scratch.path(),
        "extra",
        json!([{ "op": "add", "unexpected": 1 }]),
    );
    let underflow = manifest(scratch.path(), "underflow", json!([{ "op": "add" }]));
    let two_values = manifest(
        scratch.path(),
        "two-values",
        json!([
            { "op": "load", "field": "count" },
            { "op": "load", "field": "sum" }
        ]),
    );
    let malformed = scratch.path().join("malformed.json");
    fs::write(&malformed, b"{").unwrap();
    let array = scratch.path().join("array.json");
    fs::write(&array, b"[2]").unwrap();
    let instruction_array = manifest(
        scratch.path(),
        "instruction-array",
        json!([["constant", 123]]),
    );
    let output = run(
        &fixture(),
        &[
            &unknown,
            &extra,
            &underflow,
            &two_values,
            &malformed,
            &array,
            &instruction_array,
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 7);
    for (result, code) in results.iter().zip([
        "invalid_manifest",
        "invalid_manifest",
        "invalid_program",
        "invalid_program",
        "invalid_manifest",
        "invalid_manifest",
        "invalid_manifest",
    ]) {
        assert_eq!(result["diagnostic"]["code"], code);
    }
}

#[test]
fn reports_a_source_or_roi_failure_before_any_extension_runs() {
    let scratch = tempfile::tempdir().unwrap();
    let missing = run(
        &scratch.path().join("missing.tif"),
        &[&example("normalized-mean.json")],
    );
    let invalid_roi = command(&fixture())
        .args(["1", "1", "9", "3"])
        .arg(example("normalized-mean.json"))
        .output()
        .unwrap();

    for (output, code) in [
        (missing, "source_error"),
        (invalid_roi, "measurement_error"),
    ] {
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let report: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(report["diagnostic"]["code"], code);
    }
}
