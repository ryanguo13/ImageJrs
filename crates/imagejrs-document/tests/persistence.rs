use std::{
    fs,
    path::{absolute, Path},
};

use imagejrs_core::{open_tiff, Plane, RectRoi, RoiMeasurement, Selection};
use imagejrs_document::{
    export_roi_csv, load_session, read_rois, save_session, write_rois, ImagejRoi,
};
use serde_json::{json, Value};
use tempfile::tempdir;

const FIXTURE: &[u8] = include_bytes!("../../../testdata/calibration-slide-16bit.tif");
const REENCODED_FIXTURE: &[u8] = include_bytes!("../../../testdata/u16-defaults.tif");
const PIXELS: [u16; 20] = [
    0, 1, 255, 256, 65535, 7, 300, 1024, 4096, 60000, 42, 5000, 16384, 32773, 50000, 65534, 257,
    8192, 49152, 12345,
];
const DIGEST: &str = "c965c4cbb25875d37e544a6f75d95372b7da3331e704b33b953ff4f6a122cfb8";
const ROI: RectRoi = RectRoi {
    x0: 1,
    y0: 1,
    x1: 4,
    y1: 3,
};
const MEASUREMENT: RoiMeasurement = RoiMeasurement {
    roi: ROI,
    count: 6,
    sum: 59577,
    mean: 9929.5,
};

#[cfg(unix)]
const SOURCE_NAME: &str = "样品,\"取样\"\nA.tif";
#[cfg(not(unix))]
const SOURCE_NAME: &str = "样品,取样 A.tif";

fn write_fixture(path: &Path) -> Plane {
    fs::write(path, FIXTURE).unwrap();
    open_tiff(path).unwrap()
}

fn session_json(source: &Path) -> Value {
    json!({
        "version": 1,
        "software_version": env!("CARGO_PKG_VERSION"),
        "source": {
            "path": absolute(source).unwrap().to_str().unwrap(),
            "width": 5,
            "height": 4,
            "sha256": DIGEST,
        },
        "plane": "XY",
        "roi": {"x0": 1, "y0": 1, "x1": 4, "y1": 3},
        "black": 300,
        "white": 25000,
    })
}

#[test]
fn csv_replaces_existing_file_and_preserves_escaped_source_and_measurement() {
    let directory = tempdir().unwrap();
    let source = directory.path().join(SOURCE_NAME);
    let plane = write_fixture(&source);
    let destination = directory.path().join("measurement.csv");
    fs::write(&destination, "old measurement and trailing content").unwrap();
    export_roi_csv(&destination, &source, &plane, ROI).unwrap();

    let output = fs::read_to_string(destination).unwrap();
    let escaped_source = absolute(&source)
        .unwrap()
        .to_str()
        .unwrap()
        .replace('"', "\"\"");
    let escaped_name = SOURCE_NAME.replace('"', "\"\"");
    let expected = format!(
        concat!(
            "source_path,image_name,plane,width,height,x0,y0,x1,y1,count,sum,mean,",
            "intensity_unit,source_sha256,software_version\r\n",
            "\"{}\",\"{}\",XY,5,4,1,1,4,3,6,59577,9929.5,source intensity units,{},{}\r\n"
        ),
        escaped_source,
        escaped_name,
        DIGEST,
        env!("CARGO_PKG_VERSION"),
    );
    assert_eq!(output, expected);
    assert_eq!(fs::read(source).unwrap(), FIXTURE);
}

#[test]
fn session_overwrite_restores_all_pixels_display_limits_and_optional_roi() {
    let directory = tempdir().unwrap();
    let source = directory.path().join(SOURCE_NAME);
    let plane = write_fixture(&source);
    let destination = directory.path().join("采集.session.json");
    fs::write(&destination, "previous session with trailing content").unwrap();
    save_session(&destination, &source, &plane, Some(ROI), 300, 25000).unwrap();

    let serialized: Value = serde_json::from_slice(&fs::read(&destination).unwrap()).unwrap();
    assert_eq!(serialized, session_json(&source));
    let restored = load_session(&destination).unwrap();
    assert_eq!(restored.source, absolute(&source).unwrap());
    assert_eq!((restored.plane.width(), restored.plane.height()), (5, 4));
    assert_eq!(restored.plane.pixels(), PIXELS);
    assert_eq!((restored.black, restored.white), (300, 25000));
    assert_eq!(restored.measurement, Some(MEASUREMENT));

    save_session(&destination, &source, &plane, None, 0, u16::MAX).unwrap();
    let serialized: Value = serde_json::from_slice(&fs::read(&destination).unwrap()).unwrap();
    assert_eq!(serialized.get("roi"), Some(&Value::Null));
    let restored = load_session(&destination).unwrap();
    assert_eq!((restored.black, restored.white), (0, u16::MAX));
    assert_eq!(restored.measurement, None);
    assert_eq!(restored.plane.pixels(), PIXELS);
    assert_eq!(fs::read(source).unwrap(), FIXTURE);
}

#[test]
fn independent_session_readback_checks_missing_and_changed_source_pixels() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("fixture.tif");
    let destination = directory.path().join("fixture.session.json");
    let original = serde_json::to_vec(&session_json(&source)).unwrap();
    fs::write(&destination, &original).unwrap();

    let error = load_session(&destination).unwrap_err().to_string();
    assert!(error.contains("fixture.tif"), "{error}");

    // The same pixels in a different TIFF layout retain their source identity.
    fs::write(&source, REENCODED_FIXTURE).unwrap();
    let restored = load_session(&destination).unwrap();
    assert_eq!(restored.plane.pixels(), PIXELS);
    assert_eq!(restored.measurement, Some(MEASUREMENT));

    // Change (0,0), outside the selected rectangle. Its encoded sample starts at 158.
    let mut changed = FIXTURE.to_vec();
    changed[158] = 1;
    fs::write(&source, &changed).unwrap();
    let error = load_session(&destination).unwrap_err().to_string();
    assert!(error.to_lowercase().contains("changed"), "{error}");
    assert_eq!(fs::read(destination).unwrap(), original);
}

#[test]
fn session_rejects_bad_encoding_syntax_versions_and_resource_limit() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("fixture.tif");
    write_fixture(&source);
    let destination = directory.path().join("fixture.session.json");
    let mut too_large = serde_json::to_vec(&session_json(&source)).unwrap();
    too_large.resize(256 * 1024 + 1, b' ');

    for (input, expected_reason) in [
        (&b"{\"version\":"[..], "json"),
        (
            &b"{\"version\":1,\"software_version\":\"\xff\"}"[..],
            "utf-8",
        ),
        (&b"{\"version\":0}"[..], "unsupported session version 0"),
        (&b"{\"version\":2}"[..], "unsupported session version 2"),
        (&too_large, "limit"),
    ] {
        fs::write(&destination, input).unwrap();
        let error = load_session(&destination)
            .unwrap_err()
            .to_string()
            .to_lowercase();
        assert!(error.contains(expected_reason), "{error}");
    }
}

#[test]
fn session_rejects_missing_or_invalid_roi_and_invalid_display_limits() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("fixture.tif");
    write_fixture(&source);
    let destination = directory.path().join("fixture.session.json");

    let mut invalid_roi = session_json(&source);
    invalid_roi["roi"]["x1"] = json!(6);
    fs::write(&destination, serde_json::to_vec(&invalid_roi).unwrap()).unwrap();
    let error = load_session(&destination).unwrap_err().to_string();
    assert!(error.contains("ROI"), "{error}");

    let mut missing_roi = session_json(&source);
    missing_roi.as_object_mut().unwrap().remove("roi");
    fs::write(&destination, serde_json::to_vec(&missing_roi).unwrap()).unwrap();
    let error = load_session(&destination).unwrap_err().to_string();
    assert!(error.contains("roi"), "{error}");

    let mut invalid_contrast = session_json(&source);
    invalid_contrast["white"] = invalid_contrast["black"].clone();
    fs::write(&destination, serde_json::to_vec(&invalid_contrast).unwrap()).unwrap();
    let error = load_session(&destination).unwrap_err().to_string();
    assert!(error.to_lowercase().contains("white"), "{error}");
}

#[test]
fn failed_validation_preserves_previous_outputs() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("fixture.tif");
    let plane = write_fixture(&source);
    let csv = directory.path().join("measurement.csv");
    let session = directory.path().join("fixture.session.json");
    export_roi_csv(&csv, &source, &plane, ROI).unwrap();
    save_session(&session, &source, &plane, Some(ROI), 300, 25000).unwrap();
    let previous_csv = fs::read(&csv).unwrap();
    let previous_session = fs::read(&session).unwrap();

    let invalid = RectRoi { x1: 6, ..ROI };
    assert!(export_roi_csv(&csv, &source, &plane, invalid).is_err());
    assert!(save_session(&session, &source, &plane, Some(invalid), 300, 25000).is_err());
    assert!(save_session(&session, &source, &plane, Some(ROI), 25000, 300).is_err());

    // Both output operations must reject a stale active plane and source binding.
    let mut changed = FIXTURE.to_vec();
    changed[158] = 1;
    fs::write(&source, &changed).unwrap();
    assert!(export_roi_csv(&csv, &source, &plane, ROI).is_err());
    assert!(save_session(&session, &source, &plane, Some(ROI), 300, 25000).is_err());
    assert_eq!(fs::read(csv).unwrap(), previous_csv);
    assert_eq!(fs::read(session).unwrap(), previous_session);
    assert_eq!(fs::read(source).unwrap(), changed);
}

#[test]
fn source_tiff_and_hard_link_alias_cannot_be_overwritten() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("fixture.tif");
    let plane = write_fixture(&source);
    let alias = directory.path().join("linked source.tif");
    fs::hard_link(&source, &alias).unwrap();

    for destination in [&source, &alias] {
        assert!(export_roi_csv(destination, &source, &plane, ROI).is_err());
        assert!(save_session(destination, &source, &plane, Some(ROI), 300, 25000).is_err());
        assert_eq!(fs::read(destination).unwrap(), FIXTURE);
    }
}

// macOS (APFS) rejects non-UTF-8 file names with EILSEQ, so the fixture cannot be created there.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn non_utf8_source_path_is_rejected_without_writing_output() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let directory = tempdir().unwrap();
    let source = directory.path().join(OsStr::from_bytes(b"source-\xff.tif"));
    let plane = write_fixture(&source);
    let csv = directory.path().join("measurement.csv");
    let session = directory.path().join("fixture.session.json");

    let csv_error = export_roi_csv(&csv, &source, &plane, ROI).unwrap_err();
    let session_error = save_session(&session, &source, &plane, Some(ROI), 300, 25000).unwrap_err();
    assert!(csv_error.to_string().contains("UTF-8"), "{csv_error}");
    assert!(
        session_error.to_string().contains("UTF-8"),
        "{session_error}"
    );
    assert!(!csv.exists() && !session.exists());
    assert_eq!(fs::read(source).unwrap(), FIXTURE);
}

#[test]
fn polyline_and_freeline_rois_round_trip_and_match_fiji_format() {
    let directory = tempdir().unwrap();

    let two_point_poly = ImagejRoi {
        name: "seg".into(),
        selection: Selection::Polyline(vec![[1, 2], [4, 5]]),
        position: [0, 0, 0],
    };
    let multi_poly = ImagejRoi {
        name: "poly-3".into(),
        selection: Selection::Polyline(vec![[1, 1], [4, 3], [6, 2]]),
        position: [1, 2, 3],
    };
    let freeline = ImagejRoi {
        name: "free".into(),
        selection: Selection::Freeline(vec![[1, 1], [3, 2], [4, 1]]),
        position: [0, 4, 0],
    };

    // Single .roi round-trips (including 2-point Polyline and Freeline)
    let single_poly_path = directory.path().join("seg.roi");
    write_rois(&single_poly_path, std::slice::from_ref(&two_point_poly)).unwrap();
    let encoded_poly = fs::read(&single_poly_path).unwrap();
    assert_eq!(encoded_poly[6], 5); // PolygonRoi.POLYLINE
    let loaded_poly = read_rois(&single_poly_path).unwrap();
    assert_eq!(loaded_poly.len(), 1);
    assert_eq!(loaded_poly[0].name, "seg");
    assert_eq!(loaded_poly[0].selection, two_point_poly.selection);
    assert_eq!(loaded_poly[0].position, [0, 0, 0]);

    let single_free_path = directory.path().join("free.roi");
    write_rois(&single_free_path, std::slice::from_ref(&freeline)).unwrap();
    let encoded_free = fs::read(&single_free_path).unwrap();
    assert_eq!(encoded_free[6], 4); // PolygonRoi.FREELINE
    let loaded_free = read_rois(&single_free_path).unwrap();
    assert_eq!(loaded_free.len(), 1);
    assert_eq!(loaded_free[0].name, "free");
    assert_eq!(loaded_free[0].selection, freeline.selection);
    assert_eq!(loaded_free[0].position, [0, 4, 0]);

    // Multi-ROI .zip round-trip
    let zip_path = directory.path().join("lines.zip");
    let bundle = vec![two_point_poly.clone(), multi_poly.clone(), freeline.clone()];
    write_rois(&zip_path, &bundle).unwrap();
    let restored = read_rois(&zip_path).unwrap();
    assert_eq!(restored.len(), 3);
    for (actual, expected) in restored.iter().zip(&bundle) {
        assert_eq!(actual.name, expected.name);
        assert_eq!(actual.selection, expected.selection);
        assert_eq!(actual.position, expected.position);
    }

    // Exact Fiji RoiEncoder payloads for 2-pt Polyline ("seg") and 3-pt Freeline ("free")
    let fiji_poly_bytes = decode_hex(
        "496f757400e40500000200010006000500020000000000000000000000000000000000000000000000000000\
         0000000000000000000000000000000000000048000000030000000300000000000000000000000000000000\
         0000008800000003000000000000000000000000000000000000000000000000000000000000000000000000\
         00000000007300650067",
    );
    let fiji_poly_path = directory.path().join("fiji-seg.roi");
    fs::write(&fiji_poly_path, &fiji_poly_bytes).unwrap();
    let decoded_fiji_poly = read_rois(&fiji_poly_path).unwrap();
    assert_eq!(decoded_fiji_poly[0].name, "seg");
    assert_eq!(
        decoded_fiji_poly[0].selection,
        Selection::Polyline(vec![[1, 2], [4, 5]])
    );

    let fiji_free_bytes = decode_hex(
        "496f757400e40400000100010003000500030000000000000000000000000000000000000000000000000000\
         000000000000000000000000000000000000004c000000020003000000010000000000000000000000000000\
         000000000000008c000000040000000000000000000000000000000000000000000000000000000000000000\
         00000000000000000066007200650065",
    );
    let fiji_free_path = directory.path().join("fiji-free.roi");
    fs::write(&fiji_free_path, &fiji_free_bytes).unwrap();
    let decoded_fiji_free = read_rois(&fiji_free_path).unwrap();
    assert_eq!(decoded_fiji_free[0].name, "free");
    assert_eq!(
        decoded_fiji_free[0].selection,
        Selection::Freeline(vec![[1, 1], [3, 2], [4, 1]])
    );

    // Reject open-line ROIs with fewer than 2 vertices
    let bad_poly = ImagejRoi {
        name: "bad".into(),
        selection: Selection::Polyline(vec![[1, 1]]),
        position: [0, 0, 0],
    };
    assert!(write_rois(&directory.path().join("bad.roi"), &[bad_poly]).is_err());

    let mut truncated_count = fiji_poly_bytes;
    truncated_count[16..18].copy_from_slice(&1u16.to_be_bytes());
    let truncated_path = directory.path().join("truncated.roi");
    fs::write(&truncated_path, truncated_count).unwrap();
    assert!(read_rois(&truncated_path).is_err());
}

fn decode_hex(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}
