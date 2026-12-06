use imagejrs_core::{
    histogram, histogram_stack, histogram_with, measure_selection, open_image, profile,
    Calibration, MeasurementError, Operation, Pixel, PixelType, Plane, RectRoi, Samples, Selection,
    Stack,
};
use std::{
    fs,
    io::Cursor,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use tiff::encoder::{
    colortype::{ColorType as EncoderColor, Gray16, Gray32Float, Gray8, RGB8},
    TiffEncoder,
};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempTiff(PathBuf);

impl Drop for TempTiff {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn encode_stack<C: EncoderColor>(width: u32, height: u32, slices: &[&[C::Inner]]) -> Stack
where
    [C::Inner]: tiff::encoder::TiffValue,
{
    let mut bytes = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut bytes).unwrap();
        for slice in slices {
            let image = tiff.new_image::<C>(width, height).unwrap();
            image.write_data(slice).unwrap();
        }
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "imagejrs-core-parity-{}-{id}.tif",
        std::process::id()
    ));
    let _guard = TempTiff(path.clone());
    fs::write(&path, bytes.into_inner()).unwrap();
    open_image(&path).unwrap()
}

fn plane_u8(width: u32, height: u32, pixels: &[u8]) -> Plane {
    encode_stack::<Gray8>(width, height, &[pixels])
        .plane(0, 0, 0)
        .unwrap()
        .clone()
}

fn plane_u16(width: u32, height: u32, pixels: &[u16]) -> Plane {
    encode_stack::<Gray16>(width, height, &[pixels])
        .plane(0, 0, 0)
        .unwrap()
        .clone()
}

fn plane_f32(width: u32, height: u32, pixels: &[f32]) -> Plane {
    encode_stack::<Gray32Float>(width, height, &[pixels])
        .plane(0, 0, 0)
        .unwrap()
        .clone()
}

fn plane_rgb(width: u32, height: u32, pixels: &[u8]) -> Plane {
    encode_stack::<RGB8>(width, height, &[pixels])
        .plane(0, 0, 0)
        .unwrap()
        .clone()
}

fn f32_samples(plane: &Plane) -> &[f32] {
    match plane.samples() {
        Samples::Gray32(values) => values,
        other => panic!("expected Gray32 samples, got {}", other.label()),
    }
}

fn u8_samples(plane: &Plane) -> &[u8] {
    match plane.samples() {
        Samples::Gray8(values) => values,
        other => panic!("expected Gray8 samples, got {}", other.label()),
    }
}

fn u16_samples(plane: &Plane) -> &[u16] {
    match plane.samples() {
        Samples::Gray16(values) => values,
        other => panic!("expected Gray16 samples, got {}", other.label()),
    }
}

fn rgb_samples(plane: &Plane) -> &[u8] {
    match plane.samples() {
        Samples::Rgb8(values) => values,
        other => panic!("expected Rgb8 samples, got {}", other.label()),
    }
}

fn assert_f32_parity(actual: &[f32], expected: &[f32], tolerance: f32) {
    assert_eq!(actual.len(), expected.len());
    for (index, (&a, &e)) in actual.iter().zip(expected).enumerate() {
        let matches = if e.is_nan() {
            a.is_nan()
        } else if e.is_infinite() {
            a == e
        } else {
            a.is_finite() && (a - e).abs() <= tolerance
        };
        assert!(
            matches,
            "pixel {index}: actual {a:?} differs from expected {e:?} (tol {tolerance})"
        );
    }
}

fn nonfinite_8x8_pixels() -> Vec<f32> {
    let mut pixels: Vec<f32> = (0..64).map(|i| (i - 10) as f32).collect();
    pixels[0] = f32::INFINITY;
    pixels[10] = f32::NAN;
    pixels[21] = f32::INFINITY;
    pixels[36] = f32::NAN;
    pixels[43] = f32::NEG_INFINITY;
    pixels[63] = f32::NEG_INFINITY;
    pixels
}

#[test]
fn custom_histogram_matches_fiji_auto_and_explicit_ranges() {
    // Gray8 auto & explicit custom bins (matches Fiji ByteStatistics)
    let g8 = plane_u8(4, 2, &[10, 11, 12, 13, 14, 15, 16, 20]);
    let default_256 = histogram(&g8, None).unwrap();
    assert_eq!(
        (default_256.min, default_256.max, default_256.bin_size),
        (0.0, 255.0, 1.0)
    );
    assert_eq!(default_256.counts[10], 1);
    assert_eq!(default_256.counts[20], 1);

    let g8_auto_16 = histogram_with(&g8, None, 16, None).unwrap();
    assert_eq!(
        (g8_auto_16.min, g8_auto_16.max, g8_auto_16.bin_size),
        (10.0, 20.0, 0.6875)
    );
    assert_eq!(
        g8_auto_16.counts,
        vec![1, 1, 1, 0, 1, 1, 0, 1, 1, 0, 0, 0, 0, 0, 1, 0]
    );

    let g8_explicit_16 = histogram_with(&g8, None, 16, Some((11.0, 18.0))).unwrap();
    assert_eq!(
        (
            g8_explicit_16.min,
            g8_explicit_16.max,
            g8_explicit_16.bin_size
        ),
        (11.0, 18.0, 0.5)
    );
    assert_eq!(
        g8_explicit_16.counts,
        vec![1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0]
    );

    let g8_512 = histogram_with(&g8, None, 512, None).unwrap();
    assert_eq!(
        (g8_512.min, g8_512.max, g8_512.bin_size),
        (10.0, 20.0, 11.0 / 512.0)
    );
    assert_eq!(g8_512.counts.iter().sum::<u64>(), 8);

    let g8_const = plane_u8(2, 2, &[42; 4]);
    let g8_const_16 = histogram_with(&g8_const, None, 16, None).unwrap();
    assert_eq!(
        (g8_const_16.min, g8_const_16.max, g8_const_16.bin_size),
        (42.0, 42.0, 0.0625)
    );
    assert_eq!(g8_const_16.counts[0], 4);

    // Gray16 auto & explicit custom bins
    let g16 = plane_u16(
        4,
        3,
        &[0, 10, 20, 30, 40, 50, 100, 200, 300, 400, 500, 1000],
    );
    let g16_auto_10 = histogram_with(&g16, None, 10, None).unwrap();
    assert_eq!(
        (g16_auto_10.min, g16_auto_10.max, g16_auto_10.bin_size),
        (0.0, 1000.0, 100.1)
    );
    assert_eq!(g16_auto_10.counts, vec![7, 1, 1, 1, 1, 0, 0, 0, 0, 1]);

    let g16_exp_10 = histogram_with(&g16, None, 10, Some((20.0, 300.0))).unwrap();
    assert_eq!(
        (g16_exp_10.min, g16_exp_10.max, g16_exp_10.bin_size),
        (20.0, 300.0, 28.1)
    );
    assert_eq!(g16_exp_10.counts, vec![3, 1, 1, 0, 0, 0, 1, 0, 0, 1]);

    let g16_const = plane_u16(2, 2, &[42; 4]);
    let g16_const_10 = histogram_with(&g16_const, None, 10, None).unwrap();
    assert_eq!(
        (g16_const_10.min, g16_const_10.max, g16_const_10.bin_size),
        (42.0, 42.0, 0.1)
    );
    assert_eq!(g16_const_10.counts[0], 4);

    // Gray32 with NaN/±Inf, auto, explicit, constant, 1-bin
    let g32 = plane_f32(
        4,
        3,
        &[
            -10.0,
            0.0,
            0.5,
            1.0,
            2.5,
            5.0,
            9.9,
            10.0,
            15.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ],
    );
    let g32_auto_10 = histogram_with(&g32, None, 10, None).unwrap();
    assert_eq!(
        (g32_auto_10.min, g32_auto_10.max, g32_auto_10.bin_size),
        (-10.0, 15.0, 2.5)
    );
    assert_eq!(g32_auto_10.counts, vec![1, 0, 0, 0, 3, 1, 1, 1, 1, 1]);

    let g32_exp_10 = histogram_with(&g32, None, 10, Some((0.0, 10.0))).unwrap();
    assert_eq!(
        (g32_exp_10.min, g32_exp_10.max, g32_exp_10.bin_size),
        (0.0, 10.0, 1.0)
    );
    assert_eq!(g32_exp_10.counts, vec![2, 1, 1, 0, 0, 1, 0, 0, 0, 2]);

    let g32_const = plane_f32(2, 2, &[5.0; 4]);
    let g32_const_10 = histogram_with(&g32_const, None, 10, None).unwrap();
    assert_eq!(
        (g32_const_10.min, g32_const_10.max, g32_const_10.bin_size),
        (5.0, 5.0, 0.0)
    );
    assert_eq!(g32_const_10.counts, vec![4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

    let g32_eq_range = histogram_with(&g32, None, 4, Some((5.0, 5.0))).unwrap();
    assert_eq!(g32_eq_range.counts, vec![1, 0, 0, 0]);

    let g32_1bin = histogram_with(&g32, None, 1, Some((0.5, 2.5))).unwrap();
    assert_eq!((g32_1bin.bin_size, g32_1bin.counts), (2.0, vec![3]));

    let g32_fiji_1bin = plane_f32(4, 1, &[0.0, 1.0, 2.0, 3.0]);
    let g32_fiji_1bin_auto = histogram_with(&g32_fiji_1bin, None, 1, None).unwrap();
    assert_eq!(
        (g32_fiji_1bin_auto.bin_size, g32_fiji_1bin_auto.counts),
        (3.0, vec![4])
    );
    let g32_fiji_1bin_exp = histogram_with(&g32_fiji_1bin, None, 1, Some((0.5, 2.5))).unwrap();
    assert_eq!(
        (g32_fiji_1bin_exp.bin_size, g32_fiji_1bin_exp.counts),
        (2.0, vec![2])
    );

    // Rgb8 narrow auto & explicit range
    let rgb = plane_rgb(2, 2, &[0, 0, 0, 16, 32, 48, 128, 128, 128, 255, 255, 255]);
    let rgb_exp_16 = histogram_with(&rgb, None, 16, Some((10.0, 200.0))).unwrap();
    assert_eq!(
        (rgb_exp_16.min, rgb_exp_16.max, rgb_exp_16.bin_size),
        (10.0, 200.0, 11.9375)
    );
    assert_eq!(
        rgb_exp_16.counts,
        vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]
    );

    let rgb_narrow = plane_rgb(2, 1, &[50, 50, 50, 100, 100, 100]);
    let rgb_narrow_16 = histogram_with(&rgb_narrow, None, 16, None).unwrap();
    assert_eq!(
        (rgb_narrow_16.min, rgb_narrow_16.max, rgb_narrow_16.bin_size),
        (50.0, 100.0, 3.1875)
    );
}

#[test]
fn stack_histogram_aggregates_all_planes_and_respects_selections() {
    let s16 = encode_stack::<Gray16>(
        4,
        2,
        &[
            &[10, 20, 30, 40, 50, 60, 70, 80],
            &[100, 200, 300, 400, 500, 600, 700, 800],
        ],
    );
    let auto_10 = histogram_stack(&s16, None, 10, None).unwrap();
    assert_eq!(
        (auto_10.min, auto_10.max, auto_10.bin_size),
        (10.0, 800.0, 79.1)
    );
    assert_eq!(auto_10.counts, vec![8, 1, 1, 1, 1, 0, 1, 1, 1, 1]);

    let roi = Selection::Rectangle(RectRoi {
        x0: 1,
        y0: 0,
        x1: 3,
        y1: 2,
    });
    let roi_10 = histogram_stack(&s16, Some(&roi), 10, None).unwrap();
    assert_eq!(
        (roi_10.min, roi_10.max, roi_10.bin_size),
        (20.0, 700.0, 68.1)
    );
    assert_eq!(roi_10.counts, vec![4, 0, 1, 0, 1, 0, 0, 0, 1, 1]);

    let exp_10 = histogram_stack(&s16, None, 10, Some((50.0, 500.0))).unwrap();
    assert_eq!(
        (exp_10.min, exp_10.max, exp_10.bin_size),
        (50.0, 500.0, 45.1)
    );
    assert_eq!(exp_10.counts, vec![4, 1, 0, 1, 0, 1, 0, 1, 0, 1]);

    // Gray8 stack uses actual range even at 256 bins (matching Fiji StackStatistics)
    let s8 = encode_stack::<Gray8>(2, 2, &[&[10, 20, 30, 40], &[50, 60, 70, 80]]);
    let s8_256 = histogram_stack(&s8, None, 256, None).unwrap();
    assert_eq!(
        (s8_256.min, s8_256.max, s8_256.bin_size),
        (10.0, 80.0, 71.0 / 256.0)
    );
    assert_eq!(s8_256.counts.iter().sum::<u64>(), 8);

    let s8_exp = histogram_stack(&s8, None, 256, Some((20.0, 60.0))).unwrap();
    assert_eq!(
        (s8_exp.min, s8_exp.max, s8_exp.bin_size),
        (20.0, 60.0, 41.0 / 256.0)
    );
    assert_eq!(s8_exp.counts.iter().sum::<u64>(), 5);

    // Fiji gray8-stack parity (StackStatistics uses nBins / (max - min) for indexing)
    let gray8_fiji = encode_stack::<Gray8>(
        4,
        3,
        &[
            &[10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 40],
            &[50, 55, 60, 65, 70, 75, 80, 85, 90, 100, 110, 120],
        ],
    );
    let g8s_256 = histogram_stack(&gray8_fiji, None, 256, None).unwrap();
    assert_eq!(
        (g8s_256.min, g8s_256.max, g8s_256.bin_size),
        (10.0, 120.0, 0.43359375)
    );
    let g8s_nonzero: Vec<usize> = g8s_256
        .counts
        .iter()
        .enumerate()
        .filter_map(|(idx, &count)| (count > 0).then_some(idx))
        .collect();
    assert_eq!(
        g8s_nonzero,
        vec![
            0, 4, 9, 13, 18, 23, 27, 32, 37, 41, 46, 69, 93, 104, 116, 128, 139, 151, 162, 174,
            186, 209, 232, 255
        ]
    );
    assert_eq!(g8s_256.counts[93], 1);
    assert!(g8s_nonzero.iter().all(|&idx| g8s_256.counts[idx] == 1));

    let g8s_auto_16 = histogram_stack(&gray8_fiji, None, 16, None).unwrap();
    assert_eq!(
        (g8s_auto_16.min, g8s_auto_16.max, g8s_auto_16.bin_size),
        (10.0, 120.0, 6.9375)
    );
    assert_eq!(
        g8s_auto_16.counts,
        vec![4, 3, 4, 0, 1, 1, 1, 1, 2, 1, 2, 1, 0, 1, 1, 1]
    );

    let g8s_exp_16 = histogram_stack(&gray8_fiji, None, 16, Some((20.0, 90.0))).unwrap();
    assert_eq!(
        (g8s_exp_16.min, g8s_exp_16.max, g8s_exp_16.bin_size),
        (20.0, 90.0, 4.4375)
    );
    assert_eq!(
        g8s_exp_16.counts,
        vec![3, 2, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1]
    );

    // Fiji CZT 16-bit hyperstack parity (12 planes, 100*t + 10*z + c)
    let mut czt_planes = Vec::with_capacity(12);
    for t in 0..2u16 {
        for z in 0..3u16 {
            for c in 0..2u16 {
                czt_planes.push(vec![100 * t + 10 * z + c; 12]);
            }
        }
    }
    let czt_refs: Vec<&[u16]> = czt_planes.iter().map(Vec::as_slice).collect();
    let czt = encode_stack::<Gray16>(4, 3, &czt_refs);
    let czt_auto_12 = histogram_stack(&czt, None, 12, None).unwrap();
    assert_eq!(
        (czt_auto_12.min, czt_auto_12.max, czt_auto_12.bin_size),
        (0.0, 121.0, 122.0 / 12.0)
    );
    assert_eq!(
        czt_auto_12.counts,
        vec![36, 24, 12, 0, 0, 0, 0, 0, 0, 12, 24, 36]
    );

    let czt_rect = Selection::Rectangle(RectRoi {
        x0: 1,
        y0: 0,
        x1: 4,
        y1: 2,
    });
    let czt_rect_10 = histogram_stack(&czt, Some(&czt_rect), 10, None).unwrap();
    assert_eq!(
        (czt_rect_10.min, czt_rect_10.max, czt_rect_10.bin_size),
        (0.0, 121.0, 12.2)
    );
    assert_eq!(czt_rect_10.counts, vec![24, 12, 0, 0, 0, 0, 0, 0, 12, 24]);

    let czt_oval = Selection::Ellipse(RectRoi {
        x0: 0,
        y0: 0,
        x1: 4,
        y1: 3,
    });
    let czt_oval_8 = histogram_stack(&czt, Some(&czt_oval), 8, Some((10.0, 110.0))).unwrap();
    assert_eq!(
        (czt_oval_8.min, czt_oval_8.max, czt_oval_8.bin_size),
        (10.0, 110.0, 12.625)
    );
    assert_eq!(czt_oval_8.counts, vec![32, 0, 0, 0, 0, 0, 0, 24]);

    // Gray32 stack with NaN/±Inf and a slice with zero finite values
    let s32 = encode_stack::<Gray32Float>(
        2,
        2,
        &[
            &[-5.0, 0.0, 5.0, f32::NAN],
            &[10.0, 20.0, f32::INFINITY, f32::NEG_INFINITY],
        ],
    );
    let s32_auto = histogram_stack(&s32, None, 10, None).unwrap();
    assert_eq!(
        (s32_auto.min, s32_auto.max, s32_auto.bin_size),
        (-5.0, 20.0, 2.5)
    );
    assert_eq!(s32_auto.counts, vec![1, 0, 1, 0, 1, 0, 1, 0, 0, 1]);

    let s32_exp = histogram_stack(&s32, None, 10, Some((0.0, 10.0))).unwrap();
    assert_eq!(s32_exp.counts, vec![1, 0, 0, 0, 0, 1, 0, 0, 0, 1]);

    let s32_first_nan = encode_stack::<Gray32Float>(2, 2, &[&[f32::NAN; 4], &[1.0, 2.0, 3.0, 4.0]]);
    let s32_partial = histogram_stack(&s32_first_nan, None, 3, None).unwrap();
    assert_eq!((s32_partial.min, s32_partial.max), (1.0, 4.0));
    assert_eq!(s32_partial.counts.iter().sum::<u64>(), 4);

    // Rgb8 stack with Ellipse selection
    let srgb = encode_stack::<RGB8>(
        2,
        2,
        &[
            &[0, 0, 0, 16, 32, 48, 64, 64, 64, 128, 128, 128],
            &[32, 32, 32, 96, 96, 96, 160, 160, 160, 255, 255, 255],
        ],
    );
    let srgb_16 = histogram_stack(&srgb, None, 16, Some((10.0, 200.0))).unwrap();
    assert_eq!(
        (srgb_16.min, srgb_16.max, srgb_16.bin_size),
        (10.0, 200.0, 11.9375)
    );
    assert_eq!(
        srgb_16.counts,
        vec![0, 2, 0, 0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 0, 0]
    );

    let oval = Selection::Ellipse(RectRoi {
        x0: 0,
        y0: 0,
        x1: 2,
        y1: 2,
    });
    let oval_hist = histogram_stack(&s16, Some(&oval), 4, None).unwrap();
    assert_eq!(oval_hist.counts.iter().sum::<u64>(), 8);
}

#[test]
fn histogram_rejects_invalid_bins_ranges_and_nonfinite_only_inputs() {
    let g16 = plane_u16(2, 2, &[1, 2, 3, 4]);
    assert!(matches!(
        histogram_with(&g16, None, 0, None),
        Err(MeasurementError::InvalidParameter { .. })
    ));
    assert!(matches!(
        histogram_with(&g16, None, 4, Some((10.0, 2.0))),
        Err(MeasurementError::InvalidParameter { .. })
    ));
    assert!(matches!(
        histogram_with(&g16, None, 4, Some((f64::NAN, 2.0))),
        Err(MeasurementError::InvalidParameter { .. })
    ));

    let all_nan = plane_f32(
        2,
        2,
        &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN],
    );
    assert_eq!(
        histogram_with(&all_nan, None, 8, None),
        Err(MeasurementError::NoFiniteSamples)
    );
    assert_eq!(
        histogram_stack(&Stack::from_plane(all_nan), None, 8, None),
        Err(MeasurementError::NoFiniteSamples)
    );

    let blank = Plane::blank(2, 2, PixelType::Gray8, 7).unwrap();
    let bad_roi = Selection::Rectangle(RectRoi {
        x0: 0,
        y0: 0,
        x1: 5,
        y1: 2,
    });
    assert!(matches!(
        histogram_with(&blank, Some(&bad_roi), 8, None),
        Err(MeasurementError::InvalidParameter { .. })
    ));
}

#[test]
fn roi_boundary_gaussian_and_dilate_preserve_outside_pixels() {
    // 8x8 Gray16 gradient where Gaussian(2.0) has kRadius=9 > width=8; pixels inside ROI match
    // full-plane blur while pixels outside ROI (e.g. x=6, x=7) stay untouched.
    let mut pdata = Vec::with_capacity(64);
    for y in 0..8u16 {
        for x in 0..8u16 {
            pdata.push(10 + y * 20 + x * 5);
        }
    }
    let poly16 = plane_u16(8, 8, &pdata);
    let whole_gauss = poly16.process(Operation::Gaussian(2.0), None).unwrap();
    let whole_samples = u16_samples(&whole_gauss);

    let poly_oval = Selection::Ellipse(RectRoi {
        x0: 1,
        y0: 1,
        x1: 7,
        y1: 6,
    });
    let oval_gauss = poly16
        .process(Operation::Gaussian(2.0), Some(&poly_oval))
        .unwrap();
    let oval_samples = u16_samples(&oval_gauss);
    for y in 0..8 {
        for x in 0..8 {
            let idx = y as usize * 8 + x as usize;
            let expected = if poly_oval.contains(x, y) {
                whole_samples[idx]
            } else {
                pdata[idx]
            };
            assert_eq!(oval_samples[idx], expected, "oval mismatch at ({x}, {y})");
        }
    }

    let poly = Selection::Polygon(vec![[1, 1], [5, 2], [6, 6], [2, 7]]);
    let poly_gauss = poly16
        .process(Operation::Gaussian(2.0), Some(&poly))
        .unwrap();
    let poly_samples = u16_samples(&poly_gauss);
    for y in 0..8 {
        for x in 0..8 {
            let idx = y as usize * 8 + x as usize;
            let expected = if poly.contains(x, y) {
                whole_samples[idx]
            } else {
                pdata[idx]
            };
            assert_eq!(
                poly_samples[idx], expected,
                "polygon mismatch at ({x}, {y})"
            );
        }
    }

    // 9x7 Gray8 binary plane with OvalRoi(1,1,7,6) reaching y = height - 2 = 5: Dilate must mutate
    // inside the oval while keeping row y=6 outside the ROI untouched (avoiding Fiji's edge bug).
    let mut edge_data = vec![0u8; 9 * 7];
    edge_data[5 * 9 + 4] = 255;
    edge_data[5 * 9 + 5] = 255;
    let edge_plane = plane_u8(9, 7, &edge_data);
    let edge_oval = Selection::Ellipse(RectRoi {
        x0: 1,
        y0: 1,
        x1: 7,
        y1: 6,
    });
    let dilated = edge_plane
        .process(Operation::Dilate, Some(&edge_oval))
        .unwrap();
    let dilated_samples = u8_samples(&dilated);
    assert_eq!(dilated_samples[4 * 9 + 4], 255);
    for y in 0..7 {
        for x in 0..9 {
            if !edge_oval.contains(x, y) {
                let idx = y as usize * 9 + x as usize;
                assert_eq!(
                    dilated_samples[idx], edge_data[idx],
                    "dilate altered outside pixel ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn non_rect_ellipse_and_polygon_processing_samples_neighbors_and_masks_writes() {
    let oval = Selection::Ellipse(RectRoi {
        x0: 1,
        y0: 1,
        x1: 7,
        y1: 6,
    });
    let mut fdata = vec![1000.0f32; 64];
    for y in 1..6 {
        for x in 1..7 {
            if oval.contains(x, y) {
                fdata[y as usize * 8 + x as usize] = 10.0 + x as f32 + y as f32;
            }
        }
    }
    let plane = plane_f32(8, 8, &fdata);

    // Add inside Ellipse only
    let added = plane.process(Operation::Add(5.0), Some(&oval)).unwrap();
    #[rustfmt::skip]
    let expected_oval_add: [f32; 64] = [
        1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
        1000.0, 1000.0, 18.0, 19.0, 20.0, 21.0, 1000.0, 1000.0,
        1000.0, 18.0, 19.0, 20.0, 21.0, 22.0, 23.0, 1000.0,
        1000.0, 19.0, 20.0, 21.0, 22.0, 23.0, 24.0, 1000.0,
        1000.0, 20.0, 21.0, 22.0, 23.0, 24.0, 25.0, 1000.0,
        1000.0, 1000.0, 22.0, 23.0, 24.0, 25.0, 1000.0, 1000.0,
        1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
        1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
    ];
    assert_f32_parity(f32_samples(&added), &expected_oval_add, 0.0);

    // Median inside Ellipse samples neighbors outside ROI and preserves outside pixels
    let med = plane.process(Operation::Median(1.0), Some(&oval)).unwrap();
    #[rustfmt::skip]
    let expected_oval_med: [f32; 64] = [
        1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
        1000.0, 1000.0, 15.0, 15.0, 16.0, 18.0, 1000.0, 1000.0,
        1000.0, 15.0, 14.0, 15.0, 16.0, 17.0, 19.0, 1000.0,
        1000.0, 15.0, 15.0, 16.0, 17.0, 18.0, 19.0, 1000.0,
        1000.0, 17.0, 16.0, 17.0, 18.0, 19.0, 20.0, 1000.0,
        1000.0, 1000.0, 18.0, 18.0, 19.0, 20.0, 1000.0, 1000.0,
        1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
        1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0, 1000.0,
    ];
    assert_f32_parity(f32_samples(&med), &expected_oval_med, 0.0);

    // Gaussian inside Ellipse matches full-image blur on ROI pixels and preserves outside pixels
    let whole_gauss = plane.process(Operation::Gaussian(1.5), None).unwrap();
    let oval_gauss = plane
        .process(Operation::Gaussian(1.5), Some(&oval))
        .unwrap();
    // Fiji reference inside oval1:
    assert!((f32_samples(&oval_gauss)[8 + 2] - 533.4334).abs() < 0.05);
    assert!((f32_samples(&oval_gauss)[3 * 8 + 3] - 183.26872).abs() < 0.05);
    for y in 0..8 {
        for x in 0..8 {
            let idx = (y * 8 + x) as usize;
            if oval.contains(x, y) {
                assert_eq!(
                    f32_samples(&oval_gauss)[idx],
                    f32_samples(&whole_gauss)[idx]
                );
            } else {
                assert_eq!(f32_samples(&oval_gauss)[idx], fdata[idx]);
            }
        }
    }

    // Polygon (triangle with unambiguous pixel centers matching Fiji tri1)
    let tri = Selection::Polygon(vec![[1, 1], [5, 2], [3, 6]]);
    let tri_add = plane.process(Operation::Add(-3.0), Some(&tri)).unwrap();
    let tri_med = plane.process(Operation::Median(1.0), Some(&tri)).unwrap();
    let tri_gauss = plane.process(Operation::Gaussian(1.5), Some(&tri)).unwrap();
    let whole_med = plane.process(Operation::Median(1.0), None).unwrap();
    let mut tri_count = 0;
    for y in 0..8 {
        for x in 0..8 {
            let idx = (y * 8 + x) as usize;
            if tri.contains(x, y) {
                tri_count += 1;
                assert_eq!(f32_samples(&tri_add)[idx], fdata[idx] - 3.0);
                assert_eq!(f32_samples(&tri_med)[idx], f32_samples(&whole_med)[idx]);
                assert_eq!(f32_samples(&tri_gauss)[idx], f32_samples(&whole_gauss)[idx]);
            } else {
                assert_eq!(f32_samples(&tri_add)[idx], fdata[idx]);
                assert_eq!(f32_samples(&tri_med)[idx], fdata[idx]);
                assert_eq!(f32_samples(&tri_gauss)[idx], fdata[idx]);
            }
        }
    }
    assert_eq!(tri_count, 9);
}

#[test]
fn median_kernel_matches_fiji_radii_1_5_and_2_5() {
    // radius = 1.5 uses a 13-pixel mask reaching offset +-2 on cardinal axes
    let mut img15 = vec![0.0f32; 25];
    // Fill 6 of the 9 inner 3x3 pixels with 10.0 and 1 at (2,0) = 10.0; remaining 6 of 13-pixel = 0.0 -> 7 >= 7 -> median = 10.0
    for &(x, y) in &[(1, 1), (2, 1), (3, 1), (1, 2), (2, 2), (3, 2), (2, 0)] {
        img15[y * 5 + x] = 10.0;
    }
    let res15 = plane_f32(5, 5, &img15)
        .process(Operation::Median(1.5), None)
        .unwrap();
    assert_eq!(f32_samples(&res15)[2 * 5 + 2], 10.0);

    // Put 10.0 at (0,0) (outside 13-pixel mask) instead of (2,0): only 6 of 13 pixels are 10.0 -> median = 0.0
    img15[2] = 0.0;
    img15[0] = 10.0;
    let res15_out = plane_f32(5, 5, &img15)
        .process(Operation::Median(1.5), None)
        .unwrap();
    assert_eq!(f32_samples(&res15_out)[2 * 5 + 2], 0.0);

    // radius = 2.5 uses a 29-pixel mask reaching offset +-3 on cardinal axes
    let mut img25 = vec![0.0f32; 49];
    // Set 14 interior 3x3/cross pixels + (3, 0) (offset dy=-3) to 10.0 -> 15 of 29 -> median = 10.0
    let mut set_count = 0;
    for dy in -2..=2isize {
        for dx in -2..=2isize {
            if dx * dx + dy * dy <= 5 && set_count < 14 {
                img25[((3 + dy) * 7 + (3 + dx)) as usize] = 10.0;
                set_count += 1;
            }
        }
    }
    img25[3] = 10.0;
    let res25 = plane_f32(7, 7, &img25)
        .process(Operation::Median(2.5), None)
        .unwrap();
    assert_eq!(f32_samples(&res25)[3 * 7 + 3], 10.0);
}

#[test]
fn f32_nonfinite_add_median_gaussian_to8_and_to16_match_fiji() {
    let nf = nonfinite_8x8_pixels();
    let plane = plane_f32(8, 8, &nf);

    // Add & Subtract
    let added = plane.process(Operation::Add(10.0), None).unwrap();
    let subbed = plane.process(Operation::Add(-10.0), None).unwrap();
    let expected_add: Vec<f32> = nf.iter().map(|&v| v + 10.0).collect();
    assert_f32_parity(f32_samples(&added), &expected_add, 0.0);
    assert_eq!(f32_samples(&subbed)[0], f32::INFINITY);
    assert!(f32_samples(&subbed)[10].is_nan());
    assert_eq!(f32_samples(&subbed)[43], f32::NEG_INFINITY);

    // Fractional Add truncates on Gray8/Gray16/Rgb8 just like Fiji Byte/Short/ColorProcessor
    assert_eq!(
        u8_samples(
            &plane_u8(4, 1, &[0, 10, 250, 255])
                .process(Operation::Add(1.6), None)
                .unwrap()
        ),
        &[1, 11, 251, 255]
    );
    assert_eq!(
        u8_samples(
            &plane_u8(4, 1, &[0, 10, 250, 255])
                .process(Operation::Add(0.6), None)
                .unwrap()
        ),
        &[0, 10, 250, 255]
    );
    assert_eq!(
        u16_samples(
            &plane_u16(4, 1, &[0, 10, 65530, 65535])
                .process(Operation::Add(-5.5), None)
                .unwrap()
        ),
        &[0, 5, 65525, 65530]
    );
    assert_eq!(
        rgb_samples(
            &plane_rgb(2, 1, &[10, 20, 30, 250, 251, 252])
                .process(Operation::Add(1.6), None)
                .unwrap()
        ),
        &[11, 21, 31, 251, 252, 253]
    );

    // Median(1.0) on 8x8 non-finite plane: verified pixel-for-pixel against Fiji RankFilters
    let med = plane.process(Operation::Median(1.0), None).unwrap();
    #[rustfmt::skip]
    let expected_med: [f32; 64] = [
        -1.0, -8.0, -8.0, -7.0, -5.0, -4.0, -3.0, -3.0,
        6.0, -1.0, f32::NAN, 1.0, 2.0, 3.0, 4.0, 5.0,
        6.0, 7.0, 8.0, 9.0, 10.0, 12.0, 13.0, 13.0,
        14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 21.0, 21.0,
        22.0, 23.0, 23.0, 24.0, f32::NAN, 27.0, 28.0, 29.0,
        30.0, 31.0, 31.0, 32.0, 34.0, 35.0, 36.0, 37.0,
        38.0, 39.0, 40.0, 41.0, 42.0, 43.0, 43.0, 37.0,
        46.0, 46.0, 47.0, 48.0, 49.0, 50.0, 45.0, 44.0,
    ];
    assert_f32_parity(f32_samples(&med), &expected_med, 0.0);

    // All-NaN neighborhood & even-count NaN-aware pivot cases from Fiji
    let mut all_nan = vec![f32::NAN; 25];
    all_nan[0] = 1.0;
    all_nan[1] = 2.0;
    let all_nan_med = plane_f32(5, 5, &all_nan)
        .process(Operation::Median(1.0), None)
        .unwrap();
    let mut expected_all_nan = vec![f32::NAN; 25];
    expected_all_nan[0] = 1.0;
    expected_all_nan[1] = 2.0;
    assert_f32_parity(f32_samples(&all_nan_med), &expected_all_nan, 0.0);

    for (center, expected) in [(100.0, 5.0), (0.0, 3.0), (4.5, 4.5)] {
        let grid = [1.0, 2.0, 3.0, 4.0, center, 5.0, 6.0, 7.0, f32::NAN];
        let out = plane_f32(3, 3, &grid)
            .process(Operation::Median(1.0), None)
            .unwrap();
        assert_eq!(f32_samples(&out)[4], expected);
    }

    // Gaussian(1.0) on 16x16 with NaN@(4,4), +Inf@(12,4), -Inf@(4,12): verified against Fiji
    let mut f16: Vec<f32> = (0..256).map(|i| (i % 17) as f32).collect();
    f16[4 * 16 + 4] = f32::NAN;
    f16[4 * 16 + 12] = f32::INFINITY;
    f16[12 * 16 + 4] = f32::NEG_INFINITY;
    let g16 = plane_f32(16, 16, &f16)
        .process(Operation::Gaussian(1.0), None)
        .unwrap();
    let g16s = f32_samples(&g16);
    assert_f32_parity(
        &g16s[4 * 16..5 * 16],
        &[
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::INFINITY,
            f32::INFINITY,
            f32::INFINITY,
            f32::INFINITY,
            f32::INFINITY,
            f32::INFINITY,
        ],
        0.0,
    );
    assert_f32_parity(
        &g16s[12 * 16..13 * 16],
        &[
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            12.63263,
            9.898189,
            6.1019363,
            3.3628154,
            2.539434,
            2.733138,
        ],
        1e-3,
    );
    assert_f32_parity(
        &g16s[10 * 16..11 * 16],
        &[
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
            6.1019464,
            3.367505,
            2.6029801,
            3.093012,
            3.9466102,
            4.6368246,
        ],
        1e-3,
    );

    // To8 / To16 normal and degenerate black == white on non-finite f32 (matches Fiji)
    let to8 = plane
        .process(
            Operation::To8 {
                black: -2.0,
                white: 10.0,
            },
            None,
        )
        .unwrap();
    #[rustfmt::skip]
    let expected_to8: [u8; 64] = [
        255, 0, 0, 0, 0, 0, 0, 0,
        0, 21, 0, 64, 85, 106, 128, 149,
        170, 191, 213, 234, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255, 255, 255,
        255, 255, 255, 255, 0, 255, 255, 255,
        255, 255, 255, 0, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255, 255, 0,
    ];
    assert_eq!(u8_samples(&to8), &expected_to8);

    let to16 = plane
        .process(
            Operation::To16 {
                black: -2.0,
                white: 10.0,
            },
            None,
        )
        .unwrap();
    #[rustfmt::skip]
    let expected_to16: [u16; 64] = [
        65535, 0, 0, 0, 0, 0, 0, 0,
        0, 5461, 0, 16384, 21845, 27306, 32768, 38229,
        43690, 49151, 54613, 60074, 65535, 65535, 65535, 65535,
        65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535,
        65535, 65535, 65535, 65535, 0, 65535, 65535, 65535,
        65535, 65535, 65535, 0, 65535, 65535, 65535, 65535,
        65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535,
        65535, 65535, 65535, 65535, 65535, 65535, 65535, 0,
    ];
    assert_eq!(u16_samples(&to16), &expected_to16);

    let to8_eq = plane
        .process(
            Operation::To8 {
                black: 5.0,
                white: 5.0,
            },
            None,
        )
        .unwrap();
    #[rustfmt::skip]
    let expected_to8_eq: [u8; 64] = [
        255, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0,
        255, 255, 255, 255, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255, 255, 255,
        255, 255, 255, 255, 0, 255, 255, 255,
        255, 255, 255, 0, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255, 255, 0,
    ];
    assert_eq!(u8_samples(&to8_eq), &expected_to8_eq);

    let to16_eq = plane
        .process(
            Operation::To16 {
                black: 5.0,
                white: 5.0,
            },
            None,
        )
        .unwrap();
    #[rustfmt::skip]
    let expected_to16_eq: [u16; 64] = [
        65535, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0,
        1, 2, 3, 4, 5, 65535, 7, 8,
        9, 10, 11, 12, 13, 14, 15, 16,
        17, 18, 19, 20, 0, 22, 23, 24,
        25, 26, 27, 0, 29, 30, 31, 32,
        33, 34, 35, 36, 37, 38, 39, 40,
        41, 42, 43, 44, 45, 46, 47, 0,
    ];
    assert_eq!(u16_samples(&to16_eq), &expected_to16_eq);

    // To8 / To16 ignore ROI just like Fiji
    let oval = Selection::Ellipse(RectRoi {
        x0: 1,
        y0: 1,
        x1: 7,
        y1: 6,
    });
    assert_eq!(
        plane
            .process(
                Operation::To8 {
                    black: -2.0,
                    white: 10.0
                },
                Some(&oval)
            )
            .unwrap(),
        to8
    );
    assert_eq!(
        plane
            .process(
                Operation::To16 {
                    black: -2.0,
                    white: 10.0
                },
                Some(&oval)
            )
            .unwrap(),
        to16
    );
    assert!(matches!(plane.sample(2, 1), Some(Pixel::Float(v)) if v.is_nan()));

    // Non-rect ROI combined with non-finite f32 neighbors on a 16x16 plane (radius=5 at sigma=1.0)
    let mut mixed = vec![10.0f32; 16 * 16];
    mixed[16 + 1] = f32::INFINITY; // outside oval at corner of bounding box
    mixed[4 * 16 + 4] = f32::NAN; // inside oval
    mixed[12 * 16 + 12] = f32::NAN; // far outside oval
    mixed[15 * 16 + 15] = f32::NEG_INFINITY; // far outside oval
    let big_oval = Selection::Ellipse(RectRoi {
        x0: 1,
        y0: 1,
        x1: 7,
        y1: 6,
    });
    let mixed_plane = plane_f32(16, 16, &mixed);
    let mixed_med = mixed_plane
        .process(Operation::Median(1.0), Some(&big_oval))
        .unwrap();
    let m_samples = f32_samples(&mixed_med);
    assert_eq!(m_samples[16 + 1], f32::INFINITY); // outside oval untouched
    assert!(m_samples[4 * 16 + 4].is_nan()); // NaN center inside oval stays NaN
    assert_eq!(m_samples[2 * 16 + 2], 10.0); // finite pixel inside oval adjacent to +Inf gets finite median
    assert!(m_samples[12 * 16 + 12].is_nan());
    assert_eq!(m_samples[15 * 16 + 15], f32::NEG_INFINITY);

    // Gaussian(1.0) with +Inf outside oval (1,1), NaN far away at (12,12): put +Inf at (1,1) and test ROI pixel (2,2) on plane without (4,4) NaN
    mixed[4 * 16 + 4] = 10.0;
    let inf_plane = plane_f32(16, 16, &mixed);
    let mixed_gauss = inf_plane
        .process(Operation::Gaussian(1.0), Some(&big_oval))
        .unwrap();
    let g_samples = f32_samples(&mixed_gauss);
    assert_eq!(g_samples[16 + 1], f32::INFINITY); // outside oval untouched
    assert_eq!(g_samples[2 * 16 + 2], f32::INFINITY); // +Inf neighbor outside oval propagates into adjacent ROI pixel
    assert!(g_samples[12 * 16 + 12].is_nan()); // outside oval untouched
    assert_eq!(g_samples[15 * 16 + 15], f32::NEG_INFINITY); // outside oval untouched

    // Extreme finite range avoiding f64 span overflow
    let extreme = histogram_with(&mixed_plane, None, 4, Some((-1e308, 1e308))).unwrap();
    assert_eq!(extreme.counts.iter().sum::<u64>(), 252);
    assert_eq!(extreme.counts[2], 252);
}

#[test]
fn polyline_and_freeline_selection_measurement_and_fiji_profile_parity() {
    let mut pixels = Vec::with_capacity(64);
    for y in 0..8 {
        for x in 0..8 {
            pixels.push((x * 10 + y) as f32 + 0.5);
        }
    }
    let plane = plane_f32(8, 8, &pixels);
    let iso = Calibration {
        pixels_per_unit_x: (1, 1),
        pixels_per_unit_y: (1, 1),
        unit: "mm".into(),
    };
    let aniso = Calibration {
        pixels_per_unit_x: (2, 1),
        pixels_per_unit_y: (2, 3),
        unit: "mm".into(),
    };

    // Bounds, contains, translate, and shared-vertex measurement without double-counting
    let mut ortho = Selection::Polyline(vec![[1, 1], [4, 1], [4, 4]]);
    assert_eq!(
        ortho.bounds(),
        Some(RectRoi {
            x0: 1,
            y0: 1,
            x1: 5,
            y1: 5,
        })
    );
    assert!(ortho.contains(1, 1));
    assert!(ortho.contains(4, 1));
    assert!(ortho.contains(4, 3));
    assert!(!ortho.contains(2, 2));

    let ortho_stats = measure_selection(&plane, &ortho).unwrap();
    // 7 pixels: (1,1)=11.5, (2,1)=21.5, (3,1)=31.5, (4,1)=41.5, (4,2)=42.5, (4,3)=43.5, (4,4)=44.5
    assert_eq!(ortho_stats.count, 7);
    assert!((ortho_stats.sum - 236.5).abs() <= 1e-12);
    assert!((ortho_stats.mean - 236.5 / 7.0).abs() <= 1e-12);
    assert_eq!(
        histogram_with(&plane, Some(&ortho), 4, Some((10.0, 50.0)))
            .unwrap()
            .counts
            .iter()
            .sum::<u64>(),
        7
    );

    // 2-point Polyline matches Line in measure_selection
    let seg2 = Selection::Polyline(vec![[1, 1], [4, 3]]);
    let line2 = Selection::Line([[1, 1], [4, 3]]);
    let seg2_stats = measure_selection(&plane, &seg2).unwrap();
    let line2_stats = measure_selection(&plane, &line2).unwrap();
    assert_eq!(seg2_stats.count, line2_stats.count);
    assert!((seg2_stats.mean - line2_stats.mean).abs() <= 1e-12);

    ortho.translate(10, 10, 8, 8);
    assert_eq!(
        ortho.bounds(),
        Some(RectRoi {
            x0: 4,
            y0: 4,
            x1: 8,
            y1: 8,
        })
    );

    // Empty and 1-point polylines
    assert_eq!(
        measure_selection(&plane, &Selection::Polyline(vec![])).unwrap_err(),
        MeasurementError::NoFiniteSamples
    );
    assert_eq!(
        measure_selection(&plane, &Selection::Freeline(vec![[2, 2]])).unwrap_err(),
        MeasurementError::NoFiniteSamples
    );
    assert!(
        profile(&plane, &Selection::Polyline(vec![[2, 2]]), Some(&iso))
            .unwrap()
            .is_none()
    );

    // Exact Fiji ProfilePlot parity for 3-point Polyline, 5-point Freeline, 2-point Polyline,
    // origin start [0,0], and image right/bottom edge [7,7] on both 1x1 and 0.5x1.5 mm calibrations.
    let cases: [(&str, Selection, &[f64]); 5] = [
        (
            "poly3",
            Selection::Polyline(vec![[1, 1], [4, 3], [6, 2]]),
            &[
                11.500000000000,
                20.375203139604,
                29.250406279207,
                38.125609418811,
                48.173382072974,
                56.670440387474,
            ],
        ),
        (
            "free5",
            Selection::Freeline(vec![[1, 1], [2, 2], [4, 2], [5, 4], [6, 3]]),
            &[
                11.500000000000,
                19.278174593052,
                29.100000000000,
                39.100000000000,
                46.793250516800,
                52.159813662800,
                61.182159082213,
            ],
        ),
        (
            "poly2",
            Selection::Polyline(vec![[1, 1], [4, 3]]),
            &[
                11.500000000000,
                20.375203139604,
                29.250406279207,
                38.125609418811,
            ],
        ),
        (
            "poly0",
            Selection::Polyline(vec![[0, 0], [3, 2], [5, 1]]),
            &[
                9.375203139604,
                18.250406279207,
                27.125609418811,
                37.173382072974,
                45.670440387474,
            ],
        ),
        (
            "edge",
            Selection::Polyline(vec![[5, 5], [7, 5], [7, 7]]),
            &[
                55.500000000000,
                65.500000000000,
                75.500000000000,
                76.500000000000,
            ],
        ),
    ];

    for (name, selection, expected_values) in cases {
        for (cal, expected_step) in [(&iso, 1.0), (&aniso, 0.5)] {
            let prof = profile(&plane, &selection, Some(cal)).unwrap().unwrap();
            assert!((prof.step - expected_step).abs() <= 1e-12, "{name} step");
            assert_eq!(prof.values.len(), expected_values.len(), "{name} len");
            for (index, (&actual, &expected)) in prof.values.iter().zip(expected_values).enumerate()
            {
                assert!(
                    (actual - expected).abs() <= 1e-9,
                    "{name}[{index}] actual={actual} expected={expected}"
                );
            }
        }
    }

    // Verify RGB plane parity against Fiji ColorProcessor ProfilePlot
    let rgb_pixels: Vec<u8> = (0..12)
        .flat_map(|i| {
            let v = (i * 10) as u8;
            [v, v + 1, v + 2]
        })
        .collect();
    let rgb_plane = plane_rgb(4, 3, &rgb_pixels);
    let rgb_prof = profile(
        &rgb_plane,
        &Selection::Polyline(vec![[1, 0], [3, 2], [2, 2]]),
        None,
    )
    .unwrap()
    .unwrap();
    let expected_rgb = [11.0, 46.35533906, 81.71067812];
    assert_eq!(rgb_prof.values.len(), expected_rgb.len());
    for (actual, expected) in rgb_prof.values.iter().zip(expected_rgb) {
        assert!((actual - expected).abs() <= 1e-7);
    }
}
