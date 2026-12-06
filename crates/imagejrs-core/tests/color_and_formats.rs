use image::{DynamicImage, ImageBuffer, LumaA, Rgba};
use imagejrs_core::{
    arrange_channels, histogram, histogram_stack, histogram_with, measure_selection,
    merge_channels, merge_to_rgb, open_image, profile, rgb_to_composite, split_channels, write_png,
    write_tiff, Axes, Calibration, Operation, Pixel, PixelType, Plane, RectRoi, Samples, Selection,
    Stack,
};
use std::{
    fs::{self, File},
    io::BufWriter,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempFile(PathBuf);

impl TempFile {
    fn path_for(ext: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("imagejrs-wave3-{}-{id}.{ext}", std::process::id()));
        Self(path)
    }

    fn from_bytes(ext: &str, data: &[u8]) -> Self {
        let temp = Self::path_for(ext);
        fs::write(&temp.0, data).unwrap();
        temp
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn sample_calibration() -> Calibration {
    Calibration {
        pixels_per_unit_x: (2, 1),
        pixels_per_unit_y: (4, 1),
        unit: "um".to_string(),
    }
}

#[test]
fn pixel_types_blank_labels_display_and_intensity() {
    let rgb16 = Plane::blank(2, 2, PixelType::Rgb16, 1234).unwrap();
    assert_eq!(rgb16.samples().label(), "RGB 16-bit");
    assert_eq!(PixelType::Rgb16.label(), "RGB 16-bit");
    assert_eq!(rgb16.pixel_type(), PixelType::Rgb16);
    let p_rgb16 = rgb16.sample(0, 0).unwrap();
    assert!(matches!(p_rgb16, Pixel::Rgb16([1234, 1234, 1234])));
    assert_eq!(p_rgb16.to_string(), "(1234, 1234, 1234)");
    assert!((p_rgb16.intensity() - 1234.0).abs() < 1e-12);

    let rgba8 = Plane::blank(2, 2, PixelType::Rgba8, 900).unwrap();
    assert_eq!(rgba8.samples().label(), "RGBA");
    assert_eq!(PixelType::Rgba8.label(), "RGBA");
    let p_rgba8 = rgba8.sample(1, 1).unwrap();
    assert!(matches!(p_rgba8, Pixel::Rgba8([255, 255, 255, 255])));
    assert_eq!(p_rgba8.to_string(), "(255, 255, 255, 255)");
    assert!((p_rgba8.intensity() - 255.0).abs() < 1e-12);

    let rgba16 = Plane::blank(2, 2, PixelType::Rgba16, 40000).unwrap();
    assert_eq!(rgba16.samples().label(), "RGBA 16-bit");
    assert_eq!(PixelType::Rgba16.label(), "RGBA 16-bit");
    let p_rgba16 = rgba16.sample(0, 1).unwrap();
    assert!(matches!(
        p_rgba16,
        Pixel::Rgba16([40000, 40000, 40000, 65535])
    ));
    assert_eq!(p_rgba16.to_string(), "(40000, 40000, 40000, 65535)");
    assert!((p_rgba16.intensity() - 40000.0).abs() < 1e-12);

    let non_uniform = Pixel::Rgba16([3, 6, 12, 100]);
    assert!((non_uniform.intensity() - 7.0).abs() < 1e-12);
}

#[test]
fn png_round_trip_and_opaque_rgba8_backward_compat() {
    // Opaque RGBA8 PNG MUST still open as Samples::Rgb8 for backward compatibility.
    let opaque_png = TempFile::path_for("png");
    let mut img = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(2, 2);
    img.put_pixel(0, 0, Rgba([10, 20, 30, 255]));
    img.put_pixel(1, 0, Rgba([40, 50, 60, 255]));
    img.put_pixel(0, 1, Rgba([70, 80, 90, 255]));
    img.put_pixel(1, 1, Rgba([100, 110, 120, 255]));
    DynamicImage::ImageRgba8(img).save(&opaque_png.0).unwrap();
    let opened_opaque = open_image(&opaque_png.0).unwrap();
    assert_eq!(
        opened_opaque.plane(0, 0, 0).unwrap().samples(),
        &Samples::Rgb8(vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120])
    );

    // Translucent RGBA8 round-trip via write_png -> open_image
    let rgba8_plane = Plane::from_samples(
        2,
        2,
        Samples::Rgba8(vec![
            10, 20, 30, 128, 40, 50, 60, 255, 70, 80, 90, 0, 100, 110, 120, 64,
        ]),
    )
    .unwrap();
    let mut png_bytes = Vec::new();
    write_png(&mut png_bytes, &rgba8_plane).unwrap();
    let rgba8_file = TempFile::from_bytes("png", &png_bytes);
    let opened_rgba8 = open_image(&rgba8_file.0).unwrap();
    assert_eq!(opened_rgba8.plane(0, 0, 0).unwrap(), &rgba8_plane);

    // Rgb16 round-trip via write_png -> open_image
    let rgb16_plane = Plane::from_samples(
        2,
        2,
        Samples::Rgb16(vec![
            1000, 2000, 3000, 65535, 0, 32768, 123, 456, 789, 50000, 40000, 30000,
        ]),
    )
    .unwrap();
    let mut rgb16_bytes = Vec::new();
    write_png(&mut rgb16_bytes, &rgb16_plane).unwrap();
    let rgb16_file = TempFile::from_bytes("png", &rgb16_bytes);
    let opened_rgb16 = open_image(&rgb16_file.0).unwrap();
    assert_eq!(opened_rgb16.plane(0, 0, 0).unwrap(), &rgb16_plane);

    // Rgba16 round-trip via write_png -> open_image
    let rgba16_plane = Plane::from_samples(
        2,
        2,
        Samples::Rgba16(vec![
            1000, 2000, 3000, 65535, 10, 20, 30, 32768, 400, 500, 600, 0, 65535, 1, 2, 12345,
        ]),
    )
    .unwrap();
    let mut rgba16_bytes = Vec::new();
    write_png(&mut rgba16_bytes, &rgba16_plane).unwrap();
    let rgba16_file = TempFile::from_bytes("png", &rgba16_bytes);
    let opened_rgba16 = open_image(&rgba16_file.0).unwrap();
    assert_eq!(opened_rgba16.plane(0, 0, 0).unwrap(), &rgba16_plane);

    // LumaA8 -> Rgba8 (replicates luma to R,G,B + A)
    let la8_file = TempFile::path_for("png");
    let mut la8 = ImageBuffer::<LumaA<u8>, Vec<u8>>::new(2, 1);
    la8.put_pixel(0, 0, LumaA([42, 100]));
    la8.put_pixel(1, 0, LumaA([200, 0]));
    DynamicImage::ImageLumaA8(la8).save(&la8_file.0).unwrap();
    assert_eq!(
        open_image(&la8_file.0)
            .unwrap()
            .plane(0, 0, 0)
            .unwrap()
            .samples(),
        &Samples::Rgba8(vec![42, 42, 42, 100, 200, 200, 200, 0])
    );

    // LumaA16 -> Rgba16 (replicates luma to R,G,B + A)
    let la16_file = TempFile::path_for("png");
    let mut la16 = ImageBuffer::<LumaA<u16>, Vec<u16>>::new(2, 1);
    la16.put_pixel(0, 0, LumaA([12345, 50000]));
    la16.put_pixel(1, 0, LumaA([60000, 0]));
    DynamicImage::ImageLumaA16(la16).save(&la16_file.0).unwrap();
    assert_eq!(
        open_image(&la16_file.0)
            .unwrap()
            .plane(0, 0, 0)
            .unwrap()
            .samples(),
        &Samples::Rgba16(vec![12345, 12345, 12345, 50000, 60000, 60000, 60000, 0])
    );
}

#[test]
fn tiff_round_trip_and_maximum_projection_for_rgb16_rgba8_rgba16() {
    let planes = [
        Plane::from_samples(
            2,
            2,
            Samples::Rgb16(vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 200, 300]),
        )
        .unwrap(),
        Plane::from_samples(
            2,
            2,
            Samples::Rgba8(vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
        )
        .unwrap(),
        Plane::from_samples(
            2,
            2,
            Samples::Rgba16(vec![
                100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200, 1300, 1400, 1500,
                65535,
            ]),
        )
        .unwrap(),
    ];

    let cal = sample_calibration();
    for plane in &planes {
        let temp = TempFile::path_for("tif");
        {
            let writer = BufWriter::new(File::create(&temp.0).unwrap());
            write_tiff(writer, plane, Some(&cal)).unwrap();
        }
        let reopened = open_image(&temp.0).unwrap();
        assert_eq!(reopened.plane(0, 0, 0).unwrap(), plane);
        assert_eq!(reopened.calibration.as_ref(), Some(&cal));
    }

    // Multi-slice maximum_projection across Rgb16 / Rgba8 / Rgba16
    let rgba16_a = Plane::from_samples(
        2,
        1,
        Samples::Rgba16(vec![100, 500, 200, 1000, 900, 100, 300, 2000]),
    )
    .unwrap();
    let rgba16_b = Plane::from_samples(
        2,
        1,
        Samples::Rgba16(vec![300, 200, 400, 500, 400, 800, 100, 60000]),
    )
    .unwrap();
    let stack = Stack::from_planes(
        vec![rgba16_a, rgba16_b],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    let max_proj = stack.maximum_projection(0, 0).unwrap();
    assert_eq!(
        max_proj.samples(),
        &Samples::Rgba16(vec![300, 500, 400, 1000, 900, 800, 300, 60000])
    );

    // Also test Rgb16 max projection
    let rgb16_a = Plane::from_samples(2, 1, Samples::Rgb16(vec![10, 50, 20, 90, 10, 30])).unwrap();
    let rgb16_b = Plane::from_samples(2, 1, Samples::Rgb16(vec![30, 20, 40, 40, 80, 10])).unwrap();
    let rgb16_stack = Stack::from_planes(
        vec![rgb16_a, rgb16_b],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    assert_eq!(
        rgb16_stack.maximum_projection(0, 0).unwrap().samples(),
        &Samples::Rgb16(vec![30, 50, 40, 90, 80, 30])
    );
}

#[test]
fn stack_from_planes_validates_axes_dimensions_and_types() {
    let p0 = Plane::blank(2, 2, PixelType::Rgba8, 10).unwrap();
    let p1 = Plane::blank(2, 2, PixelType::Rgba8, 20).unwrap();
    assert!(Stack::from_planes(
        vec![],
        Axes {
            channels: 1,
            slices: 1,
            frames: 1
        }
    )
    .is_err());
    assert!(Stack::from_planes(
        vec![p0.clone()],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1
        }
    )
    .is_err());
    let wrong_dims = Plane::blank(3, 2, PixelType::Rgba8, 10).unwrap();
    assert!(Stack::from_planes(
        vec![p0.clone(), wrong_dims],
        Axes {
            channels: 2,
            slices: 1,
            frames: 1
        }
    )
    .is_err());
    let wrong_type = Plane::blank(2, 2, PixelType::Rgb8, 10).unwrap();
    assert!(Stack::from_planes(
        vec![p0.clone(), wrong_type],
        Axes {
            channels: 2,
            slices: 1,
            frames: 1
        }
    )
    .is_err());

    let valid = Stack::from_planes(
        vec![p0.clone(), p1.clone()],
        Axes {
            channels: 2,
            slices: 1,
            frames: 1,
        },
    )
    .unwrap();
    assert_eq!(valid.plane(0, 0, 0), Some(&p0));
    assert_eq!(valid.plane(1, 0, 0), Some(&p1));
}

#[test]
fn measure_histogram_and_profile_work_on_rgb16_rgba8_and_rgba16() {
    let rgba8 = Plane::from_samples(
        2,
        2,
        Samples::Rgba8(vec![
            0, 0, 0, 10, 30, 60, 90, 20, 120, 120, 120, 30, 255, 255, 255, 40,
        ]),
    )
    .unwrap();
    let m8 = measure_selection(
        &rgba8,
        &Selection::Rectangle(RectRoi {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        }),
    )
    .unwrap();
    assert_eq!(m8.count, 4);
    assert_eq!(m8.min, 0.0);
    assert_eq!(m8.max, 255.0);
    assert_eq!(m8.sum, 0.0 + 60.0 + 120.0 + 255.0);

    let h8 = histogram(&rgba8, None).unwrap();
    assert_eq!((h8.min, h8.max, h8.bin_size), (0.0, 255.0, 1.0));
    assert_eq!(h8.counts[0], 1);
    assert_eq!(h8.counts[60], 1);
    assert_eq!(h8.counts[120], 1);
    assert_eq!(h8.counts[255], 1);

    let rgba16 = Plane::from_samples(
        2,
        1,
        Samples::Rgba16(vec![1000, 2000, 3000, 123, 4000, 5000, 6000, 456]),
    )
    .unwrap();
    let m16 = measure_selection(
        &rgba16,
        &Selection::Rectangle(RectRoi {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        }),
    )
    .unwrap();
    assert_eq!(m16.min, 2000.0);
    assert_eq!(m16.max, 5000.0);
    let h16_custom = histogram_with(&rgba16, None, 2, None).unwrap();
    assert_eq!(h16_custom.counts, vec![1, 1]);

    let rgb16_a = Plane::from_samples(2, 1, Samples::Rgb16(vec![0, 0, 0, 300, 300, 300])).unwrap();
    let rgb16_b =
        Plane::from_samples(2, 1, Samples::Rgb16(vec![600, 600, 600, 900, 900, 900])).unwrap();
    let stack = Stack::from_planes(
        vec![rgb16_a.clone(), rgb16_b],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    let sh = histogram_stack(&stack, None, 3, None).unwrap();
    assert_eq!((sh.min, sh.max), (0.0, 900.0));
    assert_eq!(sh.counts, vec![1, 1, 2]);

    let prof = profile(&rgb16_a, &Selection::Line([[0, 0], [1, 0]]), None)
        .unwrap()
        .unwrap();
    assert_eq!(prof.values, vec![0.0, 300.0]);
}

#[test]
fn processing_preserves_alpha_and_handles_16bit_rgb_and_rgba() {
    // Rgba8 Add, Gaussian, Median preserve alpha unchanged
    let rgba8 = Plane::from_samples(
        3,
        3,
        Samples::Rgba8(vec![
            10, 20, 30, 11, 40, 50, 60, 22, 70, 80, 90, 33, 100, 110, 120, 44, 200, 210, 220, 55,
            130, 140, 150, 66, 160, 170, 180, 77, 190, 200, 210, 88, 220, 230, 240, 99,
        ]),
    )
    .unwrap();
    let alphas_8: Vec<u8> = (1..=9).map(|i| i * 11).collect();

    let added_8 = rgba8.process(Operation::Add(10.7), None).unwrap();
    let Samples::Rgba8(added_8_vals) = added_8.samples() else {
        panic!("expected Rgba8");
    };
    for (idx, px) in added_8_vals.chunks_exact(4).enumerate() {
        assert_eq!(px[3], alphas_8[idx]);
    }
    assert_eq!(&added_8_vals[0..4], &[20, 30, 40, 11]);

    let roi = Selection::Rectangle(RectRoi {
        x0: 1,
        y0: 1,
        x1: 2,
        y1: 2,
    });
    let gauss_8 = rgba8.process(Operation::Gaussian(1.0), Some(&roi)).unwrap();
    let Samples::Rgba8(gauss_8_vals) = gauss_8.samples() else {
        panic!("expected Rgba8");
    };
    for (idx, px) in gauss_8_vals.chunks_exact(4).enumerate() {
        assert_eq!(px[3], alphas_8[idx]);
    }
    assert_eq!(&gauss_8_vals[0..3], &[10, 20, 30]);
    assert_ne!(gauss_8_vals[4 * 4], 200);

    let med_8 = rgba8.process(Operation::Median(1.0), None).unwrap();
    let Samples::Rgba8(med_8_vals) = med_8.samples() else {
        panic!("expected Rgba8");
    };
    for (idx, px) in med_8_vals.chunks_exact(4).enumerate() {
        assert_eq!(px[3], alphas_8[idx]);
    }

    // Rgba16 Add, Gaussian, Median preserve alpha unchanged
    let rgba16 = Plane::from_samples(
        2,
        2,
        Samples::Rgba16(vec![
            1000, 2000, 3000, 111, 4000, 5000, 6000, 222, 7000, 8000, 9000, 333, 60000, 61000,
            62000, 444,
        ]),
    )
    .unwrap();
    let added_16 = rgba16.process(Operation::Add(500.0), None).unwrap();
    assert_eq!(
        added_16.samples(),
        &Samples::Rgba16(vec![
            1500, 2500, 3500, 111, 4500, 5500, 6500, 222, 7500, 8500, 9500, 333, 60500, 61500,
            62500, 444,
        ])
    );
    let gauss_16 = rgba16.process(Operation::Gaussian(1.0), None).unwrap();
    let Samples::Rgba16(g16_vals) = gauss_16.samples() else {
        panic!("expected Rgba16");
    };
    assert_eq!(
        [g16_vals[3], g16_vals[7], g16_vals[11], g16_vals[15]],
        [111, 222, 333, 444]
    );
    let med_16 = rgba16.process(Operation::Median(1.0), None).unwrap();
    let Samples::Rgba16(m16_vals) = med_16.samples() else {
        panic!("expected Rgba16");
    };
    assert_eq!(
        [m16_vals[3], m16_vals[7], m16_vals[11], m16_vals[15]],
        [111, 222, 333, 444]
    );

    // Flip/Rotate/Crop/Paste for Rgb16 & Rgba16
    let rgb16 = Plane::from_samples(
        2,
        2,
        Samples::Rgb16(vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
    )
    .unwrap();
    let flipped = rgb16.process(Operation::FlipHorizontal, None).unwrap();
    assert_eq!(
        flipped.samples(),
        &Samples::Rgb16(vec![4, 5, 6, 1, 2, 3, 10, 11, 12, 7, 8, 9])
    );
    let rot_r = rgb16.process(Operation::RotateRight, None).unwrap();
    assert_eq!(
        rot_r.samples(),
        &Samples::Rgb16(vec![7, 8, 9, 1, 2, 3, 10, 11, 12, 4, 5, 6])
    );
    let cropped = rgba16
        .process(
            Operation::Crop(RectRoi {
                x0: 1,
                y0: 0,
                x1: 2,
                y1: 2,
            }),
            None,
        )
        .unwrap();
    assert_eq!((cropped.width(), cropped.height()), (1, 2));
    assert_eq!(
        cropped.samples(),
        &Samples::Rgba16(vec![4000, 5000, 6000, 222, 60000, 61000, 62000, 444])
    );

    let paste_dst = Plane::blank(2, 2, PixelType::Rgb16, 0).unwrap();
    let paste_src = Plane::blank(1, 1, PixelType::Rgb16, 777).unwrap();
    let pasted = paste_dst.paste(&paste_src, [1, 1]).unwrap();
    assert!(matches!(pasted.sample(0, 0), Some(Pixel::Rgb16([0, 0, 0]))));
    assert!(matches!(
        pasted.sample(1, 1),
        Some(Pixel::Rgb16([777, 777, 777]))
    ));

    // To8 / To16 / To32 / Mask on Rgb16 & Rgba8
    let to8 = rgb16
        .process(
            Operation::To8 {
                black: 0.0,
                white: 65535.0,
            },
            None,
        )
        .unwrap();
    assert!(matches!(to8.samples(), Samples::Gray8(_)));
    let to8_alpha = rgba8
        .process(
            Operation::To8 {
                black: 0.0,
                white: 255.0,
            },
            None,
        )
        .unwrap();
    assert!(matches!(to8_alpha.samples(), Samples::Gray8(_)));
    let to16 = rgba16
        .process(
            Operation::To16 {
                black: 0.0,
                white: 65535.0,
            },
            None,
        )
        .unwrap();
    assert_eq!(
        to16.samples(),
        &Samples::Gray16(vec![2000, 5000, 8000, 61000])
    );
    let to32 = rgb16.process(Operation::To32, None).unwrap();
    assert_eq!(to32.samples(), &Samples::Gray32(vec![2.0, 5.0, 8.0, 11.0]));
    let mask = rgb16
        .process(
            Operation::Mask {
                low: 4.0,
                high: 9.0,
            },
            None,
        )
        .unwrap();
    assert_eq!(mask.samples(), &Samples::Gray8(vec![0, 255, 255, 0]));
}

#[test]
fn color_split_merge_composite_and_arrange_channels() {
    let cal = sample_calibration();

    // 1. split_channels on multi-channel stack (C=3, Z=2, T=2)
    let mut multi_planes = Vec::new();
    for t in 0..2 {
        for z in 0..2 {
            for c in 0..3 {
                let val = (t * 100 + z * 10 + c) as u16;
                multi_planes.push(Plane::blank(2, 2, PixelType::Gray16, val).unwrap());
            }
        }
    }
    let mut multi = Stack::from_planes(
        multi_planes,
        Axes {
            channels: 3,
            slices: 2,
            frames: 2,
        },
    )
    .unwrap();
    multi.spacing = Some(2.5);
    multi.unit = Some("um".to_string());
    multi.calibration = Some(cal.clone());

    let split_multi = split_channels(&multi).unwrap();
    assert_eq!(split_multi.len(), 3);
    for (c, (name, st)) in split_multi.iter().enumerate() {
        assert_eq!(name, &format!("C{}", c + 1));
        assert_eq!(
            st.axes,
            Axes {
                channels: 1,
                slices: 2,
                frames: 2
            }
        );
        assert_eq!(st.spacing, Some(2.5));
        assert_eq!(st.unit.as_deref(), Some("um"));
        assert_eq!(st.calibration.as_ref(), Some(&cal));
        assert_eq!(st.plane(0, 1, 1).unwrap().pixels(), &[(110 + c) as u16; 4]);
    }

    // Re-merge split channels and verify bit-identical round-trip
    let refs: Vec<&Stack> = split_multi.iter().map(|(_, s)| s).collect();
    let remerged = merge_channels(&refs).unwrap();
    assert_eq!(remerged.axes, multi.axes);
    assert_eq!(remerged.planes(), multi.planes());
    assert_eq!(remerged.spacing, Some(2.5));
    assert_eq!(remerged.calibration.as_ref(), Some(&cal));

    // Single-channel grayscale cannot be split
    assert!(split_channels(&split_multi[0].1).is_err());

    // 2. arrange_channels: reorder, subset, duplicate, and reject invalid
    let arranged = arrange_channels(&multi, &[2, 0]).unwrap();
    assert_eq!(
        arranged.axes,
        Axes {
            channels: 2,
            slices: 2,
            frames: 2
        }
    );
    assert_eq!(arranged.spacing, Some(2.5));
    assert_eq!(arranged.calibration.as_ref(), Some(&cal));
    assert_eq!(arranged.plane(0, 1, 1).unwrap().pixels(), &[112; 4]);
    assert_eq!(arranged.plane(1, 1, 1).unwrap().pixels(), &[110; 4]);
    assert!(arrange_channels(&multi, &[]).is_err());
    assert!(arrange_channels(&multi, &[3]).is_err());

    // 3. split_channels & rgb_to_composite on Rgb8, Rgb16, Rgba8, Rgba16
    let rgba8_p0 =
        Plane::from_samples(2, 1, Samples::Rgba8(vec![10, 20, 30, 40, 50, 60, 70, 80])).unwrap();
    let rgba8_p1 =
        Plane::from_samples(2, 1, Samples::Rgba8(vec![11, 21, 31, 41, 51, 61, 71, 81])).unwrap();
    let mut rgba8_stack = Stack::from_planes(
        vec![rgba8_p0, rgba8_p1],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    rgba8_stack.spacing = Some(1.25);
    rgba8_stack.unit = Some("mm".to_string());
    rgba8_stack.calibration = Some(cal.clone());

    let rgba8_split = split_channels(&rgba8_stack).unwrap();
    assert_eq!(rgba8_split.len(), 4);
    assert_eq!(rgba8_split[0].0, "red");
    assert_eq!(rgba8_split[1].0, "green");
    assert_eq!(rgba8_split[2].0, "blue");
    assert_eq!(rgba8_split[3].0, "alpha");
    assert_eq!(
        rgba8_split[0].1.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![10, 50])
    );
    assert_eq!(
        rgba8_split[3].1.plane(0, 1, 0).unwrap().samples(),
        &Samples::Gray8(vec![41, 81])
    );
    assert_eq!(rgba8_split[3].1.spacing, Some(1.25));
    assert_eq!(rgba8_split[3].1.unit.as_deref(), Some("mm"));

    let comp8 = rgb_to_composite(&rgba8_stack).unwrap();
    assert_eq!(
        comp8.axes,
        Axes {
            channels: 4,
            slices: 2,
            frames: 1
        }
    );
    assert_eq!(
        comp8.plane(2, 1, 0).unwrap().samples(),
        &Samples::Gray8(vec![31, 71])
    );
    assert_eq!(comp8.calibration.as_ref(), Some(&cal));

    // Rgb16 split + merge_to_rgb + rgb_to_composite
    let rgb16_p =
        Plane::from_samples(2, 1, Samples::Rgb16(vec![100, 200, 300, 400, 500, 600])).unwrap();
    let rgb16_stack = Stack::from_plane(rgb16_p);
    let rgb16_split = split_channels(&rgb16_stack).unwrap();
    assert_eq!(rgb16_split.len(), 3);
    assert_eq!(
        rgb16_split[1].1.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray16(vec![200, 500])
    );
    let comp16 = rgb_to_composite(&rgb16_stack).unwrap();
    assert_eq!(comp16.axes.channels, 3);
    assert_eq!(comp16.plane(2, 0, 0).unwrap().pixels(), &[300, 600]);

    // merge_to_rgb with missing channel (zero-filled)
    let merged_rgb16 =
        merge_to_rgb(Some(&rgb16_split[0].1), None, Some(&rgb16_split[2].1)).unwrap();
    assert_eq!(
        merged_rgb16.plane(0, 0, 0).unwrap().samples(),
        &Samples::Rgb16(vec![100, 0, 300, 400, 0, 600])
    );

    // merge_to_rgb with 8-bit channels
    let merged_rgb8 = merge_to_rgb(None, Some(&rgba8_split[1].1), None).unwrap();
    assert_eq!(
        merged_rgb8.plane(0, 0, 0).unwrap().samples(),
        &Samples::Rgb8(vec![0, 20, 0, 0, 60, 0])
    );
    assert_eq!(
        merged_rgb8.plane(0, 1, 0).unwrap().samples(),
        &Samples::Rgb8(vec![0, 21, 0, 0, 61, 0])
    );

    // Validation failures for merge_channels and merge_to_rgb
    assert!(merge_channels(&[&rgb16_split[0].1]).is_err());
    assert!(merge_channels(&[&multi, &multi]).is_err());
    assert!(merge_channels(&[&rgb16_split[0].1, &rgba8_split[0].1]).is_err());
    assert!(merge_to_rgb(None, None, None).is_err());
    assert!(merge_to_rgb(Some(&rgb16_split[0].1), Some(&rgba8_split[0].1), None).is_err());
    let f32_stack = Stack::from_plane(Plane::blank(2, 1, PixelType::Gray32, 0).unwrap());
    assert!(merge_to_rgb(Some(&f32_stack), None, None).is_err());
    assert!(rgb_to_composite(&f32_stack).is_err());
}
