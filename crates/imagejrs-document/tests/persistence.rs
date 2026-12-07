use std::{
    fs,
    path::{absolute, Path, PathBuf},
};

use imagejrs_core::{
    lut_table, open_image, open_tiff, read_image_sequence, read_lut, read_raw, read_text_image,
    Axes, Calibration, IntensityMeasurement, LutId, PixelType, Plane, RawOptions, RectRoi,
    RoiMeasurement, Samples, Selection, Stack,
};
use imagejrs_document::{
    export_results_csv, export_roi_csv, import_results_csv, load_session, overwrite_plane_tiff,
    overwrite_stack_tiff, read_rois, save_image_sequence, save_lut, save_plane_bmp, save_plane_gif,
    save_plane_jpeg, save_plane_tiff, save_raw, save_session, save_stack_gif, save_stack_tiff,
    save_text_image, write_rois, DocumentError, ImagejRoi, ResultsRow,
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

#[test]
fn save_stack_tiff_writes_atomically_protects_sources_and_round_trips_hyperstack() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source.tif");
    write_fixture(&source);

    let planes: Vec<Plane> = (0..6u16)
        .map(|idx| {
            let base = idx * 100;
            Plane::from_samples(
                2,
                2,
                Samples::Gray16(vec![base, base + 1, base + 2, base + 3]),
            )
            .unwrap()
        })
        .collect();
    let mut stack = Stack::from_planes(
        planes,
        Axes {
            channels: 2,
            slices: 3,
            frames: 1,
        },
    )
    .unwrap();
    stack.spacing = Some(1.5);
    stack.unit = Some("mm".into());
    stack.calibration = Some(Calibration {
        pixels_per_unit_x: (2, 1),
        pixels_per_unit_y: (2, 1),
        unit: "mm".into(),
    });

    let blocked = save_stack_tiff(&source, &stack, std::slice::from_ref(&source)).unwrap_err();
    assert!(matches!(blocked, DocumentError::SourceDestination(_)));
    assert_eq!(fs::read(&source).unwrap(), FIXTURE);

    let destination = directory.path().join("hyperstack.tif");
    save_stack_tiff(&destination, &stack, &[source]).unwrap();
    let reopened = open_image(&destination).unwrap();
    assert_eq!(reopened.axes, stack.axes);
    assert_eq!(reopened.spacing, Some(1.5));
    assert_eq!(reopened.unit.as_deref(), Some("mm"));
    assert_eq!(reopened.calibration, stack.calibration);
    assert_eq!(reopened.planes(), stack.planes());
}

#[test]
fn overwrite_plane_and_stack_tiff_replace_existing_while_save_as_protects_sources() {
    let directory = tempdir().unwrap();
    let plane_path = directory.path().join("inplace.tif");
    write_fixture(&plane_path);

    let replacement =
        Plane::from_samples(3, 2, Samples::Gray16(vec![10, 20, 30, 40, 50, 60])).unwrap();
    let cal = Calibration {
        pixels_per_unit_x: (4, 1),
        pixels_per_unit_y: (4, 1),
        unit: "um".into(),
    };

    // Save As refuses self-overwrite on the originating file.
    let blocked =
        save_plane_tiff(&plane_path, Some(&plane_path), &replacement, Some(&cal)).unwrap_err();
    assert!(matches!(blocked, DocumentError::SourceDestination(_)));
    assert_eq!(fs::read(&plane_path).unwrap(), FIXTURE);

    // File > Save overwrite replaces atomically.
    overwrite_plane_tiff(&plane_path, &replacement, Some(&cal)).unwrap();
    let reopened = open_image(&plane_path).unwrap();
    assert_eq!(reopened.planes(), std::slice::from_ref(&replacement));
    assert_eq!(reopened.calibration, Some(cal));

    // Directory target fails cleanly without modifying the directory.
    let dir_err = overwrite_plane_tiff(directory.path(), &replacement, None).unwrap_err();
    assert!(matches!(dir_err, DocumentError::InvalidPath { .. }));

    // Stack overwrite creates and replaces an existing multi-plane TIFF stack.
    let stack_path = directory.path().join("stack_inplace.tif");
    let stack1 = Stack::from_planes(
        vec![
            Plane::blank(2, 2, PixelType::Gray8, 11).unwrap(),
            Plane::blank(2, 2, PixelType::Gray8, 22).unwrap(),
        ],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    overwrite_stack_tiff(&stack_path, &stack1).unwrap();
    assert_eq!(open_image(&stack_path).unwrap().planes(), stack1.planes());

    let stack2 = Stack::from_planes(
        vec![
            Plane::blank(2, 2, PixelType::Gray8, 77).unwrap(),
            Plane::blank(2, 2, PixelType::Gray8, 88).unwrap(),
            Plane::blank(2, 2, PixelType::Gray8, 99).unwrap(),
        ],
        Axes {
            channels: 1,
            slices: 3,
            frames: 1,
        },
    )
    .unwrap();
    overwrite_stack_tiff(&stack_path, &stack2).unwrap();
    assert_eq!(open_image(&stack_path).unwrap().planes(), stack2.planes());
}

#[test]
fn save_jpeg_bmp_gif_and_stack_gif_protect_sources_and_round_trip() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source.tif");
    write_fixture(&source);

    // JPEG (including Gray32 with NaN) + source protection
    let gray32_nan = Plane::from_samples(
        4,
        2,
        Samples::Gray32(vec![0.0, 1.0, f32::NAN, 0.5, 0.25, 0.75, 1.0, 0.0]),
    )
    .unwrap();
    let blocked_jpg = save_plane_jpeg(&source, Some(&source), &gray32_nan, 90).unwrap_err();
    assert!(matches!(blocked_jpg, DocumentError::SourceDestination(_)));
    let jpg_path = directory.path().join("out.jpg");
    save_plane_jpeg(&jpg_path, Some(&source), &gray32_nan, 90).unwrap();
    let dec_jpg = open_image(&jpg_path).unwrap();
    assert_eq!(
        (
            dec_jpg.plane(0, 0, 0).unwrap().width(),
            dec_jpg.plane(0, 0, 0).unwrap().height()
        ),
        (4, 2)
    );

    // BMP preserving translucent RGBA8 alpha + source protection
    let rgba =
        Plane::from_samples(2, 1, Samples::Rgba8(vec![10, 20, 30, 64, 40, 50, 60, 192])).unwrap();
    let blocked_bmp = save_plane_bmp(&source, Some(&source), &rgba).unwrap_err();
    assert!(matches!(blocked_bmp, DocumentError::SourceDestination(_)));
    let bmp_path = directory.path().join("out.bmp");
    save_plane_bmp(&bmp_path, Some(&source), &rgba).unwrap();
    assert_eq!(
        open_image(&bmp_path).unwrap().plane(0, 0, 0).unwrap(),
        &rgba
    );

    // Single-frame GIF + source protection
    let blocked_gif = save_plane_gif(&source, Some(&source), &rgba).unwrap_err();
    assert!(matches!(blocked_gif, DocumentError::SourceDestination(_)));
    let gif_path = directory.path().join("single.gif");
    save_plane_gif(&gif_path, Some(&source), &rgba).unwrap();
    let dec_gif = open_image(&gif_path).unwrap();
    assert_eq!(dec_gif.planes().len(), 1);
    assert_eq!(
        (
            dec_gif.plane(0, 0, 0).unwrap().width(),
            dec_gif.plane(0, 0, 0).unwrap().height()
        ),
        (2, 1)
    );

    // Animated stack GIF + fps==0 guard + protected_sources check
    let stack = Stack::from_planes(
        vec![
            Plane::blank(4, 4, PixelType::Rgb8, 30).unwrap(),
            Plane::blank(4, 4, PixelType::Rgb8, 200).unwrap(),
        ],
        Axes {
            channels: 1,
            slices: 1,
            frames: 2,
        },
    )
    .unwrap();
    let blocked_stack_gif =
        save_stack_gif(&source, &stack, 0, std::slice::from_ref(&source)).unwrap_err();
    assert!(matches!(
        blocked_stack_gif,
        DocumentError::SourceDestination(_)
    ));
    let anim_gif_path = directory.path().join("anim.gif");
    save_stack_gif(&anim_gif_path, &stack, 0, std::slice::from_ref(&source)).unwrap();
    assert_eq!(open_image(&anim_gif_path).unwrap().planes().len(), 2);
    assert_eq!(fs::read(&source).unwrap(), FIXTURE);
}

#[test]
fn save_text_image_raw_lut_and_image_sequence_round_trip() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source.tif");
    write_fixture(&source);

    // Text image
    let f32_plane = Plane::from_samples(2, 2, Samples::Gray32(vec![1.5, 2.25, 3.0, 4.75])).unwrap();
    let txt_path = directory.path().join("plane.txt");
    save_text_image(&txt_path, Some(&source), &f32_plane).unwrap();
    let parsed_txt = read_text_image(&fs::read_to_string(&txt_path).unwrap()).unwrap();
    assert_eq!(parsed_txt, f32_plane);

    // Raw stack
    let stack = Stack::from_planes(
        vec![
            Plane::from_samples(2, 2, Samples::Gray16(vec![100, 200, 300, 400])).unwrap(),
            Plane::from_samples(2, 2, Samples::Gray16(vec![500, 600, 700, 800])).unwrap(),
        ],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    let blocked_raw = save_raw(&source, &stack, std::slice::from_ref(&source)).unwrap_err();
    assert!(matches!(blocked_raw, DocumentError::SourceDestination(_)));
    let raw_path = directory.path().join("stack.raw");
    save_raw(&raw_path, &stack, &[source]).unwrap();
    let decoded_raw = read_raw(
        &fs::read(&raw_path).unwrap(),
        &RawOptions {
            pixel_type: PixelType::Gray16,
            width: 2,
            height: 2,
            offset: 0,
            count: 2,
            gap: 0,
            little_endian: false,
            signed_16: false,
        },
    )
    .unwrap();
    assert_eq!(decoded_raw.planes(), stack.planes());

    // LUT
    let table = lut_table(LutId::Viridis);
    let lut_path = directory.path().join("viridis.lut");
    save_lut(&lut_path, &table).unwrap();
    assert_eq!(read_lut(&fs::read(&lut_path).unwrap()).unwrap(), table);

    // Image sequence (multi-plane + single-plane + guards)
    let seq_dir = directory.path().join("seq");
    let seq_paths = save_image_sequence(&seq_dir, "frame_", "png", &stack).unwrap();
    assert_eq!(
        seq_paths,
        vec![
            seq_dir.join("frame_0000.png"),
            seq_dir.join("frame_0001.png")
        ]
    );
    let seq_reopened = read_image_sequence(&seq_paths).unwrap();
    assert_eq!(seq_reopened.planes(), stack.planes());

    let single_stack = Stack::from_plane(Plane::blank(2, 2, PixelType::Gray8, 42).unwrap());
    let single_seq = save_image_sequence(&seq_dir, "", "tif", &single_stack).unwrap();
    assert_eq!(single_seq, vec![seq_dir.join("0000.tif")]);
    assert_eq!(
        open_image(&single_seq[0]).unwrap().planes(),
        single_stack.planes()
    );

    assert!(save_image_sequence(&seq_dir, "../bad", "png", &single_stack).is_err());
    assert!(save_image_sequence(&seq_dir, "ok_", "webp", &single_stack).is_err());
}

#[test]
fn results_csv_keeps_20_columns_when_extended_none_and_round_trips_extended_fields() {
    let directory = tempdir().unwrap();

    // 1. Legacy 20-column exact parity when all extended fields are None
    let base_row = ResultsRow {
        source: PathBuf::new(),
        title: "cell.tif".into(),
        measurement: IntensityMeasurement {
            roi: RectRoi {
                x0: 1,
                y0: 2,
                x1: 5,
                y1: 7,
            },
            count: 20,
            sum: 500.0,
            mean: 25.0,
            min: 10.0,
            max: 40.0,
            std_dev: 5.5,
        },
        channel: 1,
        slice: 2,
        frame: 3,
        area: 20.0,
        area_unit: "pixel^2".into(),
        length: Some(3.5),
        perimeter: Some(18.0),
        circularity: Some(0.775),
        ..Default::default()
    };
    let legacy_csv = directory.path().join("legacy.csv");
    export_results_csv(&legacy_csv, std::slice::from_ref(&base_row)).unwrap();
    let legacy_text = fs::read_to_string(&legacy_csv).unwrap();
    assert_eq!(
        legacy_text,
        concat!(
            "Row,Area,Mean,Min,Max,Image,X,Y,Width,Height,Sum,Channel,Slice,Frame,Count,Area Unit,StdDev,Length,Perimeter,Circularity\r\n",
            "1,20,25,10,40,cell.tif,1,2,4,5,500,1,2,3,20,pixel^2,5.5,3.5,18,0.775\r\n"
        )
    );
    let imported_legacy = import_results_csv(&legacy_csv).unwrap();
    assert_eq!(imported_legacy.len(), 1);
    assert_eq!(imported_legacy[0].title, "cell.tif");
    assert_eq!(imported_legacy[0].measurement.roi, base_row.measurement.roi);
    assert_eq!(imported_legacy[0].measurement.count, 20);
    assert_eq!(imported_legacy[0].measurement.std_dev, 5.5);
    assert_eq!(imported_legacy[0].length, Some(3.5));
    assert_eq!(imported_legacy[0].perimeter, Some(18.0));
    assert_eq!(imported_legacy[0].circularity, Some(0.775));
    assert_eq!(imported_legacy[0].mode, None);
    assert_eq!(imported_legacy[0].label, None);

    // 2. Extended fields round-trip cleanly (including mixed Some/None across rows)
    let full_row = ResultsRow {
        mode: Some(24.0),
        median: Some(25.0),
        centroid_x: Some(3.0),
        centroid_y: Some(4.5),
        xm: Some(3.1),
        ym: Some(4.4),
        bx: Some(1.0),
        by: Some(2.0),
        major: Some(5.2),
        minor: Some(3.8),
        angle: Some(45.0),
        aspect_ratio: Some(1.368),
        roundness: Some(0.73),
        solidity: Some(0.95),
        feret: Some(6.4),
        min_feret: Some(4.0),
        feret_angle: Some(38.66),
        int_den: Some(500.0),
        raw_int_den: Some(500.0),
        skewness: Some(0.12),
        kurtosis: Some(-0.45),
        area_fraction: Some(100.0),
        label: Some("ROI-1, alpha".into()),
        ..base_row.clone()
    };
    let ext_csv = directory.path().join("extended.csv");
    export_results_csv(&ext_csv, &[full_row.clone(), base_row]).unwrap();
    let imported_ext = import_results_csv(&ext_csv).unwrap();
    assert_eq!(imported_ext.len(), 2);
    assert_eq!(imported_ext[0].mode, full_row.mode);
    assert_eq!(imported_ext[0].median, full_row.median);
    assert_eq!(imported_ext[0].centroid_x, full_row.centroid_x);
    assert_eq!(imported_ext[0].centroid_y, full_row.centroid_y);
    assert_eq!(imported_ext[0].xm, full_row.xm);
    assert_eq!(imported_ext[0].ym, full_row.ym);
    assert_eq!(imported_ext[0].bx, full_row.bx);
    assert_eq!(imported_ext[0].by, full_row.by);
    assert_eq!(imported_ext[0].major, full_row.major);
    assert_eq!(imported_ext[0].minor, full_row.minor);
    assert_eq!(imported_ext[0].angle, full_row.angle);
    assert_eq!(imported_ext[0].aspect_ratio, full_row.aspect_ratio);
    assert_eq!(imported_ext[0].roundness, full_row.roundness);
    assert_eq!(imported_ext[0].solidity, full_row.solidity);
    assert_eq!(imported_ext[0].feret, full_row.feret);
    assert_eq!(imported_ext[0].min_feret, full_row.min_feret);
    assert_eq!(imported_ext[0].feret_angle, full_row.feret_angle);
    assert_eq!(imported_ext[0].int_den, full_row.int_den);
    assert_eq!(imported_ext[0].raw_int_den, full_row.raw_int_den);
    assert_eq!(imported_ext[0].skewness, full_row.skewness);
    assert_eq!(imported_ext[0].kurtosis, full_row.kurtosis);
    assert_eq!(imported_ext[0].area_fraction, full_row.area_fraction);
    assert_eq!(imported_ext[0].label.as_deref(), Some("ROI-1, alpha"));
    assert_eq!(imported_ext[1].mode, None);
    assert_eq!(imported_ext[1].label, None);

    // 3. BOM + alias headers + error rejections
    let bom_csv = directory.path().join("bom.csv");
    fs::write(
        &bom_csv,
        "\u{FEFF}Area,Mean,AspectRatio,Roundness,Skewness,Kurtosis,AreaFraction,Label\r\n12.5,33.0,1.5,0.66,0.1,-0.2,50.0,sample\r\n",
    )
    .unwrap();
    let imported_bom = import_results_csv(&bom_csv).unwrap();
    assert_eq!(imported_bom.len(), 1);
    assert_eq!(imported_bom[0].area, 12.5);
    assert_eq!(imported_bom[0].measurement.mean, 33.0);
    assert_eq!(imported_bom[0].aspect_ratio, Some(1.5));
    assert_eq!(imported_bom[0].roundness, Some(0.66));
    assert_eq!(imported_bom[0].skewness, Some(0.1));
    assert_eq!(imported_bom[0].kurtosis, Some(-0.2));
    assert_eq!(imported_bom[0].area_fraction, Some(50.0));
    assert_eq!(imported_bom[0].label.as_deref(), Some("sample"));

    let bad_csv = directory.path().join("bad.csv");
    fs::write(&bad_csv, "Area,Mean\r\nnot_a_number,1.0\r\n").unwrap();
    assert!(import_results_csv(&bad_csv).is_err());

    let overflow_csv = directory.path().join("overflow.csv");
    fs::write(&overflow_csv, "X,Width\r\n4294967295,1\r\n").unwrap();
    assert!(import_results_csv(&overflow_csv).is_err());
}

fn decode_hex(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}
