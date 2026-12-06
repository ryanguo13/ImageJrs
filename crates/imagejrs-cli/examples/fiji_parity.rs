use imagejrs_core::{
    histogram, histogram_stack, histogram_with, measure_intensity, measure_selection, open_image,
    profile, Calibration, CustomHistogram, Operation, RectRoi, Selection,
};
use imagejrs_document::{read_rois, save_plane_png, save_plane_tiff, write_rois};
use serde_json::Value;
use std::{fs, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [inputs, output, gel] = args.as_slice() else {
        return Err("usage: fiji_parity <Fiji fixtures> <output> <gel.gif>".into());
    };
    let fixtures = Path::new(inputs);
    let output = Path::new(output);
    fs::create_dir_all(output)?;
    check_analysis(fixtures, output)?;
    compare_processing(fixtures, output)?;
    let reference_palette = fs::read(fixtures.join("fire.rgb"))?;
    assert_eq!(
        reference_palette,
        include_bytes!("../../imagejrs-viewer/assets/fire.rgb")
    );

    for (name, kind) in [
        ("gray8", "8-bit"),
        ("gray16", "16-bit"),
        ("gray32", "32-bit"),
        ("rgb", "RGB"),
    ] {
        let source = fixtures.join(format!("{name}.tif"));
        let stack = open_image(&source)?;
        let plane = stack.plane(0, 0, 0).unwrap();
        assert_eq!(plane.samples().label(), kind);
        save_plane_tiff(
            &output.join(format!("rust-{name}.tif")),
            Some(&source),
            plane,
            stack.calibration.as_ref(),
        )?;
        if name != "gray32" {
            let destination = output.join(format!("rust-{name}.png"));
            save_plane_png(&destination, Some(&source), plane)?;
            assert_eq!(open_image(&destination)?.plane(0, 0, 0), Some(plane));
        }
        println!("{name} input read and output written");
    }
    for format in ["png", "jpg", "bmp"] {
        let source = fixtures.join(format!("rgb.{format}"));
        let stack = open_image(&source)?;
        let plane = stack.plane(0, 0, 0).unwrap();
        assert_eq!(
            (plane.width(), plane.height(), plane.samples().label()),
            (4, 3, "RGB")
        );
        println!("{format} RGB read");
    }
    for (source, result, operation) in [
        (
            "gray16",
            "u16-to-u8",
            Operation::To8 {
                black: 200.0,
                white: 4096.0,
            },
        ),
        (
            "gray32",
            "f32-to-u8",
            Operation::To8 {
                black: -2.0,
                white: 16.0,
            },
        ),
        (
            "gray32",
            "f32-to-u16",
            Operation::To16 {
                black: -2.0,
                white: 16.0,
            },
        ),
        (
            "gray8",
            "u8-to-u16",
            Operation::To16 {
                black: 0.0,
                white: 255.0,
            },
        ),
        ("gray16", "u16-to-f32", Operation::To32),
        (
            "rgb",
            "rgb-to-u8",
            Operation::To8 {
                black: 0.0,
                white: 255.0,
            },
        ),
    ] {
        let source = open_image(&fixtures.join(format!("{source}.tif")))?;
        let expected = open_image(&fixtures.join(format!("{result}.tif")))?;
        let observed = source.plane(0, 0, 0).unwrap().process(operation, None)?;
        assert_eq!(Some(&observed), expected.plane(0, 0, 0), "{result}");
        println!("{result} conversion matches Fiji");
    }
    let gel_path = Path::new(gel);
    let gel = open_image(gel_path)?;
    let gel = gel.plane(0, 0, 0).unwrap();
    let measure = measure_intensity(
        gel,
        RectRoi {
            x0: 65,
            y0: 91,
            x1: 97,
            y1: 107,
        },
    )?;
    assert_eq!(
        (measure.count, measure.sum, measure.mean),
        (512, 73116.0, 142.8046875)
    );
    println!("Gel GIF: 512 / 73116 / 142.8046875");

    let hyperstack = open_image(&fixtures.join("czt.tif"))?;
    assert_eq!(
        (
            hyperstack.axes.channels,
            hyperstack.axes.slices,
            hyperstack.axes.frames
        ),
        (2, 3, 2)
    );
    for t in 0..2 {
        for z in 0..3 {
            for c in 0..2 {
                assert_eq!(
                    hyperstack.plane(c, z, t).unwrap().pixel(0, 0),
                    Some((100 * t + 10 * z + c) as u16)
                );
            }
        }
    }
    assert_eq!(
        hyperstack.maximum_projection(1, 1).unwrap().pixels(),
        &[121; 12]
    );
    println!("Fiji C/Z/T order and maximum projection match");
    let t1 = open_image(&gel_path.with_file_name("t1-head.tif"))?;
    assert_eq!(
        (t1.axes.slices, t1.spacing, t1.unit.as_deref()),
        (129, Some(1.5), Some("mm"))
    );
    for layer in [1, 65, 129] {
        let fixture = open_image(&fixtures.join(format!("t1-layer-{layer}.tif")))?;
        assert_eq!(t1.plane(0, layer - 1, 0), fixture.plane(0, 0, 0));
    }
    println!("T1 layers 1, 65 and 129 match Fiji pixel for pixel");

    let rectangle = read_rois(&fixtures.join("Fiji-rectangle.roi"))?;
    let polyline = read_rois(&fixtures.join("Fiji-polyline.roi"))?;
    let freeline = read_rois(&fixtures.join("Fiji-freeline.roi"))?;
    let rois = read_rois(&fixtures.join("Fiji-RoiSet.zip"))?;
    assert_eq!(rectangle.len(), 1);
    assert_eq!(polyline.len(), 1);
    assert_eq!(freeline.len(), 1);
    assert_eq!(rois.len(), 8);
    for (index, roi) in rois.iter().enumerate() {
        assert_eq!(roi.name, format!("shape-{}", index + 1));
        assert_eq!(roi.position, [1, (index + 1) as u32, 1]);
    }
    assert_eq!(
        rectangle[0].selection,
        Selection::Rectangle(RectRoi {
            x0: 1,
            y0: 2,
            x1: 4,
            y1: 6
        })
    );
    let expected_polyline = Selection::Polyline(vec![[1, 1], [4, 3], [6, 2]]);
    let expected_freeline = Selection::Freeline(vec![[1, 1], [2, 2], [4, 2], [5, 4], [6, 3]]);
    assert_eq!(polyline[0].selection, expected_polyline);
    assert_eq!(rois[6].selection, expected_polyline);
    assert_eq!(freeline[0].selection, expected_freeline);
    assert_eq!(rois[7].selection, expected_freeline);
    for (file_name, expected) in [
        ("Rust-rectangle.roi", &rectangle),
        ("Rust-polyline.roi", &polyline),
        ("Rust-freeline.roi", &freeline),
        ("Rust-RoiSet.zip", &rois),
    ] {
        let out_path = output.join(file_name);
        write_rois(&out_path, expected)?;
        let round_trip = read_rois(&out_path)?;
        assert_eq!(round_trip.len(), expected.len(), "{file_name} count");
        for (actual, orig) in round_trip.iter().zip(expected) {
            assert_eq!(actual.name, orig.name, "{file_name} name");
            assert_eq!(actual.selection, orig.selection, "{file_name} selection");
            assert_eq!(actual.position, orig.position, "{file_name} position");
        }
    }
    println!("Fiji ROI and ROI ZIP (including Polyline/Freeline) round-tripped");

    let source = fixtures.join("two-particles.tif");
    let stack = open_image(&source)?;
    let plane = stack.plane(0, 0, 0).unwrap();
    let mask = plane.process(
        Operation::Mask {
            low: 200.0,
            high: 220.0,
        },
        None,
    )?;
    let reference = open_image(&fixtures.join("fiji-mask.tif"))?;
    assert_eq!(reference.plane(0, 0, 0), Some(&mask));
    let calibration = stack
        .calibration
        .as_ref()
        .expect("fixture carries XY spacing");
    assert_eq!(calibration.unit, "mm");
    let particles = mask.particles(None)?;
    let areas: Vec<_> = particles
        .iter()
        .map(|p| p.count as f64 * calibration.pixel_area())
        .collect();
    assert_eq!(areas, [20.0, 39.0]);
    save_plane_tiff(
        &output.join("rust-mask.tif"),
        Some(&source),
        &mask,
        Some(calibration),
    )?;
    fs::write(
        output.join("rust-particles.csv"),
        "particle,area,unit\n1,20,mm^2\n2,39,mm^2\n",
    )?;

    let first = Selection::Rectangle(RectRoi {
        x0: 6,
        y0: 4,
        x1: 16,
        y1: 12,
    });
    let stats = measure_selection(plane, &first)?;
    assert_eq!(
        (stats.count, stats.mean, stats.std_dev, stats.min, stats.max),
        (80, 205.0, 0.0, 205.0, 205.0)
    );
    let edited = plane.process(Operation::Add(15.0), Some(&first))?;
    assert_eq!(edited.pixel(6, 4), Some(220));
    assert_eq!(edited.pixel(16, 4), Some(0));
    let flipped = plane
        .process(Operation::FlipHorizontal, None)?
        .process(Operation::FlipHorizontal, None)?;
    assert_eq!(&flipped, plane);
    let clockwise = plane
        .process(Operation::RotateRight, None)?
        .process(Operation::RotateLeft, None)?;
    assert_eq!(&clockwise, plane);
    assert_eq!(
        mask.process(Operation::Erode, None)?
            .particles(None)?
            .iter()
            .map(|p| p.count)
            .collect::<Vec<_>>(),
        [48, 110]
    );
    assert_eq!(
        mask.process(Operation::Dilate, None)?
            .particles(None)?
            .iter()
            .map(|p| p.count)
            .collect::<Vec<_>>(),
        [120, 210]
    );
    println!("Mask: 3072 pixels equal, 2 particles, areas {areas:?} mm²");
    for (name, source, operation, tolerance) in [
        ("gaussian", plane, Operation::Gaussian(2.0), 1.0),
        ("median", plane, Operation::Median(2.0), 0.0),
        ("add", plane, Operation::Add(35.0), 0.0),
        ("subtract", plane, Operation::Add(-35.0), 0.0),
        ("erode", &mask, Operation::Erode, 0.0),
        ("dilate", &mask, Operation::Dilate, 0.0),
    ] {
        let expected = open_image(&fixtures.join(format!("fiji-{name}.tif")))?;
        let actual = source.process(operation, None)?;
        let expected = expected.plane(0, 0, 0).unwrap();
        assert_eq!(
            (expected.width(), expected.height()),
            (actual.width(), actual.height())
        );
        let max_difference = expected
            .intensities()
            .zip(actual.intensities())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        println!("{name} maximum pixel difference {max_difference}, tolerance {tolerance}");
        assert!(max_difference <= tolerance);
    }
    Ok(())
}

fn check_analysis(fixtures: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let expected: Value = serde_json::from_slice(&fs::read(fixtures.join("fiji-analysis.json"))?)?;
    assert_eq!(expected["interpolate"], true);
    let mut report = Vec::new();
    let whole = RectRoi {
        x0: 0,
        y0: 0,
        x1: 4,
        y1: 3,
    };
    let calibration = Calibration {
        pixels_per_unit_x: (2, 1),
        pixels_per_unit_y: (2, 3),
        unit: "mm".into(),
    };
    for (name, rows) in expected["samples"].as_object().unwrap() {
        let stack = open_image(&fixtures.join(format!("{name}.tif")))?;
        let plane = stack.plane(0, 0, 0).unwrap();
        for (key, selection) in [
            ("whole", None),
            (
                "rectangle",
                Some(Selection::Rectangle(RectRoi {
                    x0: 1,
                    y0: 0,
                    x1: 4,
                    y1: 2,
                })),
            ),
            ("oval", Some(Selection::Ellipse(whole))),
        ] {
            let case = format!("{name}/{key}");
            let expected = &rows[key];
            let histogram = histogram(plane, selection.as_ref())?;
            let measurement =
                measure_selection(plane, &selection.unwrap_or(Selection::Rectangle(whole)))?;
            assert_eq!(
                measurement.count,
                expected["count"].as_u64().unwrap(),
                "{case}"
            );
            for (field, actual) in [
                ("histMin", histogram.min),
                ("histMax", histogram.max),
                ("binSize", histogram.bin_size),
                ("mean", measurement.mean),
                ("min", measurement.min),
                ("max", measurement.max),
                ("stdDev", measurement.std_dev),
            ] {
                check_number(actual, &expected[field], 1e-10, &format!("{case}/{field}"));
            }
            for (bin, count) in histogram.counts.into_iter().enumerate() {
                assert_eq!(
                    count,
                    expected["counts"][bin].as_u64().unwrap(),
                    "{case} bin {bin}"
                );
            }
            report.push(format!(
                "{case} 256 bins, count {}, mean {}",
                measurement.count, measurement.mean
            ));
        }
        for (key, selection) in [
            ("columns", Selection::Rectangle(whole)),
            ("diagonal", Selection::Line([[0, 0], [3, 2]])),
            ("reversed", Selection::Line([[3, 2], [0, 0]])),
        ] {
            let case = format!("{name}/{key}");
            let expected = &rows[key];
            let profile = profile(plane, &selection, Some(&calibration))?.unwrap();
            let values = expected["values"].as_array().unwrap();
            let x_values = expected["x"].as_array().unwrap();
            assert_eq!(profile.values.len(), values.len(), "{case}");
            for (index, actual) in profile.values.iter().enumerate() {
                check_number(*actual, &values[index], 1e-10, &format!("{case}/y{index}"));
                check_number(
                    profile.step * index as f64,
                    &x_values[index],
                    2e-7,
                    &format!("{case}/x{index}"),
                );
            }
            report.push(format!(
                "{case} step {}, values {:?}",
                profile.step, profile.values
            ));
        }
    }
    for (name, cases) in expected["customHistograms"].as_object().unwrap() {
        let stack = open_image(&fixtures.join(format!("{name}.tif")))?;
        let plane = stack.plane(0, 0, 0).unwrap();
        for (key, entry) in cases.as_object().unwrap() {
            let case = format!("custom/{name}/{key}");
            let bins = entry["bins"].as_u64().unwrap() as usize;
            let range = parse_range(&entry["range"]);
            let selection = parse_analysis_selection(key, whole);
            let actual = histogram_with(plane, selection.as_ref(), bins, range)?;
            check_custom_histogram(&actual, entry, &case);
            report.push(format!("{case} {bins} bins matched"));
        }
    }
    for (name, cases) in expected["stackHistograms"].as_object().unwrap() {
        let stack = open_image(&fixtures.join(format!("{name}.tif")))?;
        for (key, entry) in cases.as_object().unwrap() {
            let case = format!("stack/{name}/{key}");
            let bins = entry["bins"].as_u64().unwrap() as usize;
            let range = parse_range(&entry["range"]);
            let selection = parse_analysis_selection(key, whole);
            let actual = histogram_stack(&stack, selection.as_ref(), bins, range)?;
            check_custom_histogram(&actual, entry, &case);
            report.push(format!("{case} {bins} bins matched"));
        }
    }
    let iso_calibration = Calibration {
        pixels_per_unit_x: (1, 1),
        pixels_per_unit_y: (1, 1),
        unit: "pixel".into(),
    };
    for (name, by_cal) in expected["lineProfiles"].as_object().unwrap() {
        let stack = open_image(&fixtures.join(format!("{name}.tif")))?;
        let plane = stack.plane(0, 0, 0).unwrap();
        for (cal_name, by_shape) in by_cal.as_object().unwrap() {
            let cal = match cal_name.as_str() {
                "1x1" => &iso_calibration,
                "0.5x1.5mm" => &calibration,
                other => panic!("unexpected line profile calibration {other}"),
            };
            for (shape_name, entry) in by_shape.as_object().unwrap() {
                let selection = match shape_name.as_str() {
                    "poly3" => Selection::Polyline(vec![[1, 1], [4, 3], [6, 2]]),
                    "poly2" => Selection::Polyline(vec![[1, 1], [4, 3]]),
                    "free5" => Selection::Freeline(vec![[1, 1], [2, 2], [4, 2], [5, 4], [6, 3]]),
                    "polyline" => Selection::Polyline(vec![[0, 0], [2, 2], [3, 1]]),
                    "freeline" => Selection::Freeline(vec![[0, 2], [1, 1], [2, 2], [3, 0]]),
                    other => panic!("unexpected line profile shape {other}"),
                };
                let case = format!("line/{name}/{cal_name}/{shape_name}");
                let actual = profile(plane, &selection, Some(cal))?.unwrap();
                let values = entry["values"].as_array().unwrap();
                let x_values = entry["x"].as_array().unwrap();
                assert_eq!(actual.values.len(), values.len(), "{case} len");
                assert_eq!(actual.values.len(), x_values.len(), "{case} x len");
                for (index, value) in actual.values.iter().enumerate() {
                    check_number(*value, &values[index], 1e-10, &format!("{case}/y{index}"));
                    check_number(
                        actual.step * index as f64,
                        &x_values[index],
                        1e-10,
                        &format!("{case}/x{index}"),
                    );
                }
                report.push(format!(
                    "{case} step {}, {} samples matched",
                    actual.step,
                    actual.values.len()
                ));
            }
        }
    }
    fs::write(
        output.join("analysis-verified.txt"),
        report.join("\n") + "\n",
    )?;
    Ok(())
}

fn parse_range(value: &Value) -> Option<(f64, f64)> {
    value.as_array().map(|pair| {
        (
            pair[0].as_f64().expect("range min"),
            pair[1].as_f64().expect("range max"),
        )
    })
}

fn parse_analysis_selection(key: &str, whole: RectRoi) -> Option<Selection> {
    if key.starts_with("rect_") {
        Some(Selection::Rectangle(RectRoi {
            x0: 1,
            y0: 0,
            x1: 4,
            y1: 2,
        }))
    } else if key.starts_with("oval_") {
        Some(Selection::Ellipse(whole))
    } else {
        None
    }
}

fn check_custom_histogram(actual: &CustomHistogram, expected: &Value, case: &str) {
    for (field, value) in [
        ("histMin", actual.min),
        ("histMax", actual.max),
        ("binSize", actual.bin_size),
    ] {
        check_number(value, &expected[field], 1e-10, &format!("{case}/{field}"));
    }
    let expected_counts = expected["counts"].as_array().unwrap();
    assert_eq!(actual.counts.len(), expected_counts.len(), "{case} len");
    for (bin, count) in actual.counts.iter().enumerate() {
        assert_eq!(
            *count,
            expected_counts[bin].as_u64().unwrap(),
            "{case} bin {bin}"
        );
    }
}

fn check_number(actual: f64, expected: &Value, tolerance: f64, case: &str) {
    let matches = match expected.as_str() {
        Some("NaN") => actual.is_nan(),
        Some("Infinity") => actual == f64::INFINITY,
        Some("-Infinity") => actual == f64::NEG_INFINITY,
        _ => (actual - expected.as_f64().unwrap()).abs() <= tolerance,
    };
    assert!(matches, "{case}: {actual} differs from Fiji {expected}");
}

fn compare_processing(fixtures: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let expected: Value =
        serde_json::from_slice(&fs::read(fixtures.join("fiji-processing.json"))?)?;
    let rectangle = Selection::Rectangle(RectRoi {
        x0: 1,
        y0: 0,
        x1: 4,
        y1: 2,
    });
    let small_oval = Selection::Ellipse(RectRoi {
        x0: 0,
        y0: 0,
        x1: 4,
        y1: 3,
    });
    let large_oval = Selection::Ellipse(RectRoi {
        x0: 1,
        y0: 1,
        x1: 7,
        y1: 6,
    });
    let poly16 = Selection::Polygon(vec![[1, 1], [5, 2], [6, 6], [2, 7]]);
    let edge_poly = Selection::Polygon(vec![[1, 1], [5, 2], [6, 4], [2, 5]]);
    let mut report = Vec::new();
    for (case, values) in expected.as_object().unwrap() {
        let mut parts = case.split('/');
        let name = parts.next().unwrap();
        let operation = match parts.next().unwrap() {
            "add" => Operation::Add(35.0),
            "subtract" => Operation::Add(-35.0),
            "median" => Operation::Median(2.0),
            "gaussian" => Operation::Gaussian(2.0),
            "erode" => Operation::Erode,
            "dilate" => Operation::Dilate,
            name => panic!("unexpected operation {name}"),
        };
        let selection = match parts.next() {
            Some("whole") => None,
            Some("rectangle") => Some(&rectangle),
            Some("oval") if matches!(name, "poly16" | "edge-mask") => Some(&large_oval),
            Some("oval") => Some(&small_oval),
            Some("polygon") if name == "poly16" => Some(&poly16),
            Some("polygon") if name == "edge-mask" => Some(&edge_poly),
            other => panic!("unexpected ROI range {other:?} for {case}"),
        };
        let stack = open_image(&fixtures.join(format!("{name}.tif")))?;
        let source_plane = stack.plane(0, 0, 0).unwrap();
        let processed = source_plane.process(operation, selection)?;
        let values = values.as_array().unwrap();
        let width = processed.width();
        assert_eq!(values.len(), width as usize * processed.height() as usize);
        let tolerance = match (operation, name) {
            (Operation::Gaussian(_), "gray32" | "nonfinite") => 0.0005,
            (Operation::Gaussian(_), _) => 1.0,
            _ => 0.0,
        };
        let allow_fiji_outside_overwrite = matches!(
            case.as_str(),
            "poly16/gaussian/oval" | "poly16/gaussian/polygon" | "edge-mask/dilate/oval"
        );
        let mut max_error = 0.0f64;
        let mut fiji_outside_overwrites = 0usize;
        for (pixel, ((actual, source), expected)) in processed
            .intensities()
            .zip(source_plane.intensities())
            .zip(values)
            .enumerate()
        {
            let inside = selection
                .is_none_or(|roi| roi.contains(pixel as u32 % width, pixel as u32 / width));
            if allow_fiji_outside_overwrite && !inside {
                assert_eq!(
                    actual.to_bits(),
                    source.to_bits(),
                    "{case} outside-ROI pixel {pixel} altered from {source} to {actual}"
                );
                let expected_differs = expected
                    .as_f64()
                    .is_none_or(|v| (f64::from(v as f32) - source).abs() > 0.0);
                if expected_differs {
                    fiji_outside_overwrites += 1;
                }
                continue;
            }
            match expected.as_str() {
                Some("NaN") => assert!(
                    actual.is_nan(),
                    "{case} pixel {pixel}: expected NaN, got {actual}"
                ),
                Some("Infinity") => assert_eq!(actual, f64::INFINITY, "{case} pixel {pixel}"),
                Some("-Infinity") => assert_eq!(actual, f64::NEG_INFINITY, "{case} pixel {pixel}"),
                _ => {
                    let reference = f64::from(expected.as_f64().unwrap() as f32);
                    assert!(
                        actual.is_finite(),
                        "{case} pixel {pixel}: expected {reference}, got {actual}"
                    );
                    max_error = max_error.max((actual - reference).abs());
                }
            }
        }
        assert!(
            max_error <= tolerance,
            "{case} max abs error {max_error} exceeds {tolerance}"
        );
        if allow_fiji_outside_overwrite {
            report.push(format!(
                "{case} inside-ROI max abs error {max_error}, tolerance {tolerance} (Fiji overwrote {fiji_outside_overwrites} outside-ROI pixels)"
            ));
        } else {
            report.push(format!(
                "{case} max abs error {max_error}, tolerance {tolerance}"
            ));
        }
    }
    fs::write(
        output.join("processing-comparison.txt"),
        report.join("\n") + "\n",
    )?;
    Ok(())
}
