use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use serde_json::{json, Value};

const LE: &[u8] = include_bytes!("../../../testdata/calibration-slide-16bit.tif");
const BE: &[u8] = include_bytes!("../../../testdata/u16-be.tif");
const MULTIPAGE: &[u8] = include_bytes!("../../../testdata/u16-multipage.tif");

fn write_job(dir: &Path, inputs: Value) {
    let job = json!({
        "version": 1,
        "command": {
            "type": "measure_rect",
            "roi": { "x0": 1, "y0": 1, "x1": 4, "y1": 3 }
        },
        "inputs": inputs
    });
    fs::write(dir.join("job.json"), job.to_string()).unwrap();
}

fn run(dir: &Path, expected_exit: i32) -> Output {
    let other_cwd = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_imagejrs-cli"))
        .current_dir(other_cwd.path())
        .arg("run")
        .arg(dir.join("job.json"))
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(expected_exit),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn parse_run(output: &Output) -> Value {
    assert!(output.stderr.is_empty());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["version"], 1);
    report
}

fn assert_reference(item: &Value) {
    assert_eq!(
        item["measurement"],
        json!({
            "roi": { "x0": 1, "y0": 1, "x1": 4, "y1": 3 },
            "width": 5, "height": 4, "count": 6, "sum": 59577, "mean": 9929.5
        })
    );
}

#[test]
fn replay_matches_reference_and_replaces_csv_with_identical_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let be = dir.join("be.tif");
    fs::write(dir.join("le.tif"), LE).unwrap();
    fs::write(&be, BE).unwrap();
    write_job(
        dir,
        json!([{ "path": "le.tif", "csv": "le.csv" }, { "path": be }]),
    );

    let first = run(dir, 0);
    let report = parse_run(&first);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    for (index, item) in results.iter().enumerate() {
        assert_eq!(item["index"], index);
        assert_eq!(item["status"], "ok");
        assert_reference(item);
    }
    assert_eq!(results[0]["path"], "le.tif");
    assert_eq!(results[0]["csv"], "le.csv");
    let csv = fs::read(dir.join("le.csv")).unwrap();
    assert!(String::from_utf8_lossy(&csv).contains(",XY,5,4,1,1,4,3,6,59577,9929.5,"));

    assert_eq!(run(dir, 0).stdout, first.stdout);
    assert_eq!(fs::read(dir.join("le.csv")).unwrap(), csv);
    assert_eq!(fs::read(dir.join("le.tif")).unwrap(), LE);
    assert_eq!(fs::read(be).unwrap(), BE);
}

#[test]
fn continues_after_missing_corrupt_and_unsupported_tiffs() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("corrupt.tif"), &LE[..8]).unwrap();
    fs::write(dir.join("multipage.tif"), MULTIPAGE).unwrap();
    fs::write(dir.join("valid.tif"), BE).unwrap();
    write_job(
        dir,
        json!([
            { "path": "missing.tif", "csv": "missing.csv" },
            { "path": "corrupt.tif" },
            { "path": "multipage.tif" },
            { "path": "valid.tif", "csv": "valid.csv" }
        ]),
    );

    let report = parse_run(&run(dir, 1));
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 4);
    for (index, expected) in ["input_io", "corrupt_tiff", "unsupported_tiff"]
        .iter()
        .enumerate()
    {
        assert_eq!(results[index]["index"], index);
        assert_eq!(results[index]["status"], "error");
        assert_eq!(results[index]["diagnostic"]["code"], *expected);
        assert!(results[index].get("measurement").is_none());
    }
    assert_eq!(results[3]["status"], "ok");
    assert_reference(&results[3]);
    assert!(dir.join("valid.csv").is_file());
    assert!(!dir.join("missing.csv").exists());
}

#[test]
fn protects_job_and_all_inputs_before_export_and_skips_duplicate_targets() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("sub")).unwrap();
    fs::write(dir.join("first.tif"), LE).unwrap();
    fs::write(dir.join("later.tif"), BE).unwrap();
    fs::hard_link(dir.join("later.tif"), dir.join("later-link.csv")).unwrap();
    write_job(
        dir,
        json!([
            { "path": "first.tif", "csv": "job-link.csv" },
            { "path": "first.tif", "csv": "later-link.csv" },
            { "path": "first.tif", "csv": "missing.tif" },
            { "path": "missing.tif" },
            { "path": "first.tif", "csv": "duplicate.csv" },
            { "path": "first.tif", "csv": "sub/../duplicate.csv" },
            { "path": "later.tif", "csv": "safe.csv" }
        ]),
    );
    let job = fs::read(dir.join("job.json")).unwrap();
    fs::hard_link(dir.join("job.json"), dir.join("job-link.csv")).unwrap();
    let first = run(dir, 1);
    let report = parse_run(&first);
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 7);
    for (index, expected) in [
        "csv_protected",
        "csv_protected",
        "csv_protected",
        "input_io",
        "csv_conflict",
        "csv_conflict",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(results[index]["status"], "error");
        assert_eq!(results[index]["diagnostic"]["code"], *expected);
        if index != 3 {
            assert_reference(&results[index]);
        }
    }
    assert_eq!(results[6]["status"], "ok");
    assert_reference(&results[6]);
    assert!(dir.join("safe.csv").is_file());
    assert!(!dir.join("duplicate.csv").exists());
    assert!(!dir.join("missing.tif").exists());
    assert_eq!(fs::read(dir.join("later.tif")).unwrap(), BE);
    assert_eq!(fs::read(dir.join("later-link.csv")).unwrap(), BE);
    assert_eq!(fs::read(dir.join("job.json")).unwrap(), job);
    assert_eq!(fs::read(dir.join("job-link.csv")).unwrap(), job);
    assert_eq!(run(dir, 1).stdout, first.stdout);
}

#[test]
fn rejects_unknown_version_and_invalid_json_without_work() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for (job, code) in [
        (r#"{"version":2,"new_command":{}}"#, "unsupported_version"),
        (
            r#"{"version":1,"command":"measure_rect","inputs":[]}"#,
            "invalid_job",
        ),
        (
            r#"{"version":1,"command":{"type":"measure_rect","roi":[1,1,4,3]},"inputs":[{"path":"x.tif"}]}"#,
            "invalid_job",
        ),
        (
            r#"{"version":1,"command":{"type":"measure_rect","roi":{"x0":1,"y0":1,"x1":4,"y1":3}},"inputs":[["x.tif",null]]}"#,
            "invalid_job",
        ),
        (
            r#"{"version":1,"version":1,"command":{"type":"measure_rect","roi":{"x0":1,"y0":1,"x1":4,"y1":3}},"inputs":[{"path":"x.tif"}]}"#,
            "invalid_job",
        ),
        ("{", "invalid_job"),
    ] {
        fs::write(dir.join("job.json"), job).unwrap();
        let output = run(dir, 2);
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["version"], 1);
        assert_eq!(error["diagnostic"]["code"], code);
    }
}

#[cfg(unix)]
#[test]
fn protects_symbolic_links_and_dangling_input_targets() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("source.tif"), LE).unwrap();
    symlink("source.tif", dir.join("source-link.csv")).unwrap();
    symlink("job.json", dir.join("job-link.csv")).unwrap();
    symlink("missing.tif", dir.join("missing-link.tif")).unwrap();
    fs::create_dir(dir.join("actual")).unwrap();
    symlink("actual", dir.join("alias")).unwrap();
    write_job(
        dir,
        json!([
            { "path": "source.tif", "csv": "source-link.csv" },
            { "path": "source.tif", "csv": "job-link.csv" },
            { "path": "source.tif", "csv": "missing.tif" },
            { "path": "missing-link.tif" },
            { "path": "source.tif", "csv": "actual/new.csv" },
            { "path": "source.tif", "csv": "alias/new.csv" }
        ]),
    );

    let job = fs::read(dir.join("job.json")).unwrap();
    let report = parse_run(&run(dir, 1));
    let results = report["results"].as_array().unwrap();
    for (item, expected) in results.iter().zip([
        "csv_protected",
        "csv_protected",
        "csv_protected",
        "input_io",
        "csv_conflict",
        "csv_conflict",
    ]) {
        assert_eq!(item["diagnostic"]["code"], expected);
    }
    assert_eq!(fs::read(dir.join("source-link.csv")).unwrap(), LE);
    assert_eq!(fs::read(dir.join("job-link.csv")).unwrap(), job);
    assert!(fs::symlink_metadata(dir.join("source-link.csv"))
        .unwrap()
        .is_symlink());
    assert!(fs::symlink_metadata(dir.join("job-link.csv"))
        .unwrap()
        .is_symlink());
    assert!(!dir.join("missing.tif").exists());
    assert!(!dir.join("actual/new.csv").exists());
}
