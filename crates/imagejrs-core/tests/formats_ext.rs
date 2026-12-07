use imagejrs_core::{
    formats::{
        generate_sample, lut_table, read_image_sequence, read_lut, read_raw, read_text_image,
        write_bmp, write_gif_plane, write_gif_stack, write_jpeg, write_lut, write_raw,
        write_text_image, LutId, RawOptions, SampleKind,
    },
    open_image, write_png, Axes, ImageError, PixelType, Plane, ProjectionMethod, Samples, Stack,
};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Cursor,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn jpeg_write_all_pixel_types_quality_clamp_and_non_finite_round_trip() {
    let dir = TempDir::new("imagejrs-jpeg");
    let planes = [
        (
            "gray8.jpg",
            Plane::from_samples(4, 4, Samples::Gray8((0..16).map(|i| i * 16).collect())).unwrap(),
            PixelType::Gray8,
            0u8,
        ),
        (
            "gray16.jpg",
            Plane::from_samples(4, 4, Samples::Gray16((0..16).map(|i| i * 4096).collect()))
                .unwrap(),
            PixelType::Gray8,
            150u8,
        ),
        (
            "gray32_nan.jpg",
            Plane::from_samples(
                4,
                2,
                Samples::Gray32(vec![
                    0.0,
                    0.25,
                    0.5,
                    1.0,
                    f32::NAN,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    0.75,
                ]),
            )
            .unwrap(),
            PixelType::Gray8,
            90u8,
        ),
        (
            "rgb8.jpg",
            Plane::from_samples(
                2,
                2,
                Samples::Rgb8(vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]),
            )
            .unwrap(),
            PixelType::Rgb8,
            95u8,
        ),
        (
            "rgb16.jpg",
            Plane::blank(4, 4, PixelType::Rgb16, 32768).unwrap(),
            PixelType::Rgb8,
            85u8,
        ),
        (
            "rgba8.jpg",
            Plane::from_samples(
                2,
                2,
                Samples::Rgba8(vec![
                    10, 20, 30, 0, 40, 50, 60, 128, 70, 80, 90, 200, 100, 110, 120, 255,
                ]),
            )
            .unwrap(),
            PixelType::Rgb8,
            95u8,
        ),
        (
            "rgba16.jpg",
            Plane::blank(2, 2, PixelType::Rgba16, 40000).unwrap(),
            PixelType::Rgb8,
            80u8,
        ),
    ];

    for (name, plane, expected_type, quality) in &planes {
        let mut cursor = Cursor::new(Vec::new());
        write_jpeg(&mut cursor, plane, *quality).unwrap();
        let bytes = cursor.into_inner();
        assert_eq!(
            &bytes[0..2],
            &[0xFF, 0xD8],
            "{name} should start with JPEG SOI"
        );

        let path = dir.path(name);
        fs::write(&path, &bytes).unwrap();
        let opened = open_image(&path).unwrap();
        let dec = opened.plane(0, 0, 0).unwrap();
        assert_eq!((dec.width(), dec.height()), (plane.width(), plane.height()));
        assert_eq!(dec.pixel_type(), *expected_type);
    }

    // All-NaN Gray32 should still encode cleanly without panicking.
    let all_nan = Plane::from_samples(2, 2, Samples::Gray32(vec![f32::NAN; 4])).unwrap();
    let mut cursor = Cursor::new(Vec::new());
    write_jpeg(&mut cursor, &all_nan, 85).unwrap();
    let path = dir.path("all_nan.jpg");
    fs::write(&path, cursor.get_ref()).unwrap();
    let opened = open_image(&path).unwrap();
    assert_eq!(
        opened.plane(0, 0, 0).unwrap().pixel_type(),
        PixelType::Gray8
    );
}

#[test]
fn bmp_write_and_round_trip_preserves_dimensions_colors_and_alpha() {
    let dir = TempDir::new("imagejrs-bmp");

    let gray8 = Plane::from_samples(3, 2, Samples::Gray8(vec![0, 50, 100, 150, 200, 255])).unwrap();
    let gray16 = Plane::from_samples(2, 2, Samples::Gray16(vec![0, 16384, 32768, 65535])).unwrap();
    let gray32 =
        Plane::from_samples(2, 2, Samples::Gray32(vec![0.0, 10.0, f32::NAN, 20.0])).unwrap();
    let rgb8 = Plane::from_samples(
        2,
        2,
        Samples::Rgb8(vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]),
    )
    .unwrap();
    let rgb16 = Plane::from_samples(
        2,
        1,
        Samples::Rgb16(vec![0x1200, 0x3400, 0x5600, 0xAB00, 0xCD00, 0xEF00]),
    )
    .unwrap();
    let rgba8 =
        Plane::from_samples(2, 1, Samples::Rgba8(vec![11, 22, 33, 44, 55, 66, 77, 128])).unwrap();
    let rgba16 = Plane::from_samples(
        2,
        1,
        Samples::Rgba16(vec![
            0x1100, 0x2200, 0x3300, 0x4400, 0x5500, 0x6600, 0x7700, 0x8800,
        ]),
    )
    .unwrap();

    for (idx, plane) in [&gray8, &gray16, &gray32, &rgb8, &rgb16, &rgba8, &rgba16]
        .into_iter()
        .enumerate()
    {
        let mut cursor = Cursor::new(Vec::new());
        write_bmp(&mut cursor, plane).unwrap();
        let bytes = cursor.into_inner();
        assert_eq!(&bytes[0..2], b"BM");

        let path = dir.path(&format!("img_{idx}.bmp"));
        fs::write(&path, &bytes).unwrap();
        let opened = open_image(&path).unwrap();
        let dec = opened.plane(0, 0, 0).unwrap();
        assert_eq!((dec.width(), dec.height()), (plane.width(), plane.height()));
    }

    // Exact RGB8 round-trip
    let mut rgb8_cur = Cursor::new(Vec::new());
    write_bmp(&mut rgb8_cur, &rgb8).unwrap();
    let rgb8_path = dir.path("exact_rgb8.bmp");
    fs::write(&rgb8_path, rgb8_cur.get_ref()).unwrap();
    assert_eq!(
        open_image(&rgb8_path).unwrap().plane(0, 0, 0).unwrap(),
        &rgb8
    );

    // Translucent RGBA8 alpha preservation
    let mut rgba8_cur = Cursor::new(Vec::new());
    write_bmp(&mut rgba8_cur, &rgba8).unwrap();
    let rgba8_path = dir.path("exact_rgba8.bmp");
    fs::write(&rgba8_path, rgba8_cur.get_ref()).unwrap();
    assert_eq!(
        open_image(&rgba8_path).unwrap().plane(0, 0, 0).unwrap(),
        &rgba8
    );

    // Translucent RGBA16 -> RGBA8 alpha preservation
    let mut rgba16_cur = Cursor::new(Vec::new());
    write_bmp(&mut rgba16_cur, &rgba16).unwrap();
    let rgba16_path = dir.path("exact_rgba16.bmp");
    fs::write(&rgba16_path, rgba16_cur.get_ref()).unwrap();
    assert_eq!(
        open_image(&rgba16_path)
            .unwrap()
            .plane(0, 0, 0)
            .unwrap()
            .samples(),
        &Samples::Rgba8(vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88])
    );
}

#[test]
fn gif_single_plane_and_animated_stack_round_trip() {
    let dir = TempDir::new("imagejrs-gif");

    // Single plane Gray8 -> GIF -> open_image
    let gray = Plane::from_samples(
        4,
        4,
        Samples::Gray8(vec![
            0, 64, 128, 255, 0, 64, 128, 255, 255, 128, 64, 0, 16, 32, 48, 64,
        ]),
    )
    .unwrap();
    let mut single_bytes = Vec::new();
    write_gif_plane(&mut single_bytes, &gray).unwrap();
    assert_eq!(&single_bytes[0..3], b"GIF");
    let single_path = dir.path("single.gif");
    fs::write(&single_path, &single_bytes).unwrap();
    let single_stack = open_image(&single_path).unwrap();
    assert_eq!(single_stack.planes().len(), 1);
    assert_eq!(
        (
            single_stack.plane(0, 0, 0).unwrap().width(),
            single_stack.plane(0, 0, 0).unwrap().height()
        ),
        (4, 4)
    );

    // Single plane translucent Rgba8 -> GIF -> open_image (no partial alpha error)
    let rgba = Plane::from_samples(
        2,
        2,
        Samples::Rgba8(vec![
            255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 255, 100, 255, 255, 0, 200,
        ]),
    )
    .unwrap();
    let mut rgba_gif = Vec::new();
    write_gif_plane(&mut rgba_gif, &rgba).unwrap();
    let rgba_path = dir.path("rgba.gif");
    fs::write(&rgba_path, &rgba_gif).unwrap();
    let decoded_rgba_gif = open_image(&rgba_path).unwrap();
    assert_eq!(decoded_rgba_gif.planes().len(), 1);

    // Animated multi-frame stack (including fps == 0 guard)
    let p0 = Plane::blank(8, 8, PixelType::Rgb8, 20).unwrap();
    let p1 = Plane::blank(8, 8, PixelType::Rgb8, 120).unwrap();
    let p2 = Plane::blank(8, 8, PixelType::Rgb8, 220).unwrap();
    let stack = Stack::from_planes(
        vec![p0, p1, p2],
        Axes {
            channels: 1,
            slices: 3,
            frames: 1,
        },
    )
    .unwrap();

    let mut anim_bytes = Vec::new();
    write_gif_stack(&mut anim_bytes, &stack, 0).unwrap();
    let anim_path = dir.path("anim.gif");
    fs::write(&anim_path, &anim_bytes).unwrap();
    let decoded = open_image(&anim_path).unwrap();
    assert_eq!(decoded.planes().len(), 3);
    assert_eq!(
        (
            decoded.plane(0, 0, 0).unwrap().width(),
            decoded.plane(0, 0, 0).unwrap().height()
        ),
        (8, 8)
    );

    // Gray32 animated stack with non-finite floats
    let f0 = Plane::from_samples(2, 2, Samples::Gray32(vec![0.0, 5.0, f32::NAN, 10.0])).unwrap();
    let f1 =
        Plane::from_samples(2, 2, Samples::Gray32(vec![2.0, f32::INFINITY, 8.0, 4.0])).unwrap();
    let f_stack = Stack::from_planes(
        vec![f0, f1],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    let mut f_gif = Vec::new();
    write_gif_stack(&mut f_gif, &f_stack, 15).unwrap();
    let f_path = dir.path("float_anim.gif");
    fs::write(&f_path, &f_gif).unwrap();
    assert_eq!(open_image(&f_path).unwrap().planes().len(), 2);
}

#[test]
fn text_image_round_trip_and_validation() {
    let plane = Plane::from_samples(
        3,
        2,
        Samples::Gray32(vec![-1.5, 0.0, 3.25, 42.0, 100.5, -0.125]),
    )
    .unwrap();
    let mut text_bytes = Vec::new();
    write_text_image(&mut text_bytes, &plane).unwrap();
    let text = String::from_utf8(text_bytes).unwrap();
    assert_eq!(text, "-1.5\t0\t3.25\n42\t100.5\t-0.125\n");

    let parsed = read_text_image(&text).unwrap();
    assert_eq!(parsed, plane);

    // Gray16 & Gray8 export -> Gray32 import
    let g16 = Plane::from_samples(2, 2, Samples::Gray16(vec![10, 200, 3000, 65535])).unwrap();
    let mut g16_buf = Vec::new();
    write_text_image(&mut g16_buf, &g16).unwrap();
    let g16_parsed = read_text_image(std::str::from_utf8(&g16_buf).unwrap()).unwrap();
    assert_eq!(
        g16_parsed.samples(),
        &Samples::Gray32(vec![10.0, 200.0, 3000.0, 65535.0])
    );

    // NaN / Inf round-trip
    let nan_plane =
        Plane::from_samples(2, 1, Samples::Gray32(vec![f32::NAN, f32::INFINITY])).unwrap();
    let mut nan_buf = Vec::new();
    write_text_image(&mut nan_buf, &nan_plane).unwrap();
    let nan_parsed = read_text_image(std::str::from_utf8(&nan_buf).unwrap()).unwrap();
    let Samples::Gray32(vals) = nan_parsed.samples() else {
        panic!("expected Gray32");
    };
    assert!(vals[0].is_nan());
    assert_eq!(vals[1], f32::INFINITY);

    // Whitespace-delimited text image with CRLF
    let ws = read_text_image("1 2 3\r\n4 5 6\r\n").unwrap();
    assert_eq!((ws.width(), ws.height()), (3, 2));

    // Reject empty, ragged, blank middle row, and non-numeric cleanly
    assert!(matches!(read_text_image(""), Err(ImageError::Corrupt(_))));
    assert!(matches!(
        read_text_image("   \n\t "),
        Err(ImageError::Corrupt(_))
    ));
    assert!(matches!(
        read_text_image("1\t2\n3"),
        Err(ImageError::Corrupt(_))
    ));
    assert!(matches!(
        read_text_image("1\t2\n\n3\t4"),
        Err(ImageError::Corrupt(_))
    ));
    assert!(matches!(
        read_text_image("1\tfoo\n3\t4"),
        Err(ImageError::Corrupt(_))
    ));
    assert!(matches!(
        read_text_image("1\t\t2\n3\t4\t5"),
        Err(ImageError::Corrupt(_))
    ));
}

#[test]
fn raw_le_be_signed16_offset_gap_and_bounds() {
    // 1. write_raw -> read_raw big-endian round-trip across types
    let p0 = Plane::from_samples(2, 2, Samples::Gray16(vec![0, 1234, 32768, 65535])).unwrap();
    let p1 = Plane::from_samples(2, 2, Samples::Gray16(vec![100, 200, 300, 400])).unwrap();
    let stack16 = Stack::from_planes(
        vec![p0, p1],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    let mut raw_be = Vec::new();
    write_raw(&mut raw_be, &stack16).unwrap();
    assert_eq!(raw_be.len(), 16);

    let read_be = read_raw(
        &raw_be,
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
    assert_eq!(read_be.planes(), stack16.planes());

    // 2. Little-endian Gray32 with offset + gap between planes
    let mut le_buf = vec![0xAA; 5]; // 5-byte offset header
    for f in [1.25f32, -3.5f32] {
        le_buf.extend_from_slice(&f.to_le_bytes());
    }
    le_buf.extend_from_slice(&[0xBB; 3]); // 3-byte gap
    for f in [42.0f32, 0.0f32] {
        le_buf.extend_from_slice(&f.to_le_bytes());
    }
    let read_le = read_raw(
        &le_buf,
        &RawOptions {
            pixel_type: PixelType::Gray32,
            width: 2,
            height: 1,
            offset: 5,
            count: 2,
            gap: 3,
            little_endian: true,
            signed_16: false,
        },
    )
    .unwrap();
    assert_eq!(
        read_le.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray32(vec![1.25, -3.5])
    );
    assert_eq!(
        read_le.plane(0, 1, 0).unwrap().samples(),
        &Samples::Gray32(vec![42.0, 0.0])
    );

    // 3. Signed 16-bit offset by +32768
    let mut signed_buf = Vec::new();
    for s in [i16::MIN, -1i16, 0i16, i16::MAX] {
        signed_buf.extend_from_slice(&s.to_le_bytes());
    }
    let signed_stack = read_raw(
        &signed_buf,
        &RawOptions {
            pixel_type: PixelType::Gray16,
            width: 2,
            height: 2,
            offset: 0,
            count: 1,
            gap: 0,
            little_endian: true,
            signed_16: true,
        },
    )
    .unwrap();
    assert_eq!(
        signed_stack.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray16(vec![0, 32767, 32768, 65535])
    );

    // 4. Rgb8 & Rgba16 round-trip via write_raw -> read_raw
    let rgba16 = Plane::from_samples(
        1,
        2,
        Samples::Rgba16(vec![1, 2, 3, 4, 500, 600, 700, 65535]),
    )
    .unwrap();
    let rgba_stack = Stack::from_plane(rgba16.clone());
    let mut rgba_raw = Vec::new();
    write_raw(&mut rgba_raw, &rgba_stack).unwrap();
    let decoded_rgba = read_raw(
        &rgba_raw,
        &RawOptions {
            pixel_type: PixelType::Rgba16,
            width: 1,
            height: 2,
            offset: 0,
            count: 1,
            gap: 0,
            little_endian: false,
            signed_16: false,
        },
    )
    .unwrap();
    assert_eq!(decoded_rgba.plane(0, 0, 0).unwrap(), &rgba16);

    // 5. Bounds & overflow error handling
    assert!(read_raw(
        &[0u8; 3],
        &RawOptions {
            pixel_type: PixelType::Gray16,
            width: 2,
            height: 1,
            offset: 0,
            count: 1,
            gap: 0,
            little_endian: true,
            signed_16: false,
        },
    )
    .is_err());
    assert!(read_raw(
        &[0u8; 8],
        &RawOptions {
            pixel_type: PixelType::Gray8,
            width: 2,
            height: 2,
            offset: usize::MAX,
            count: 1,
            gap: 0,
            little_endian: false,
            signed_16: false,
        },
    )
    .is_err());
    assert!(read_raw(
        &[0u8; 8],
        &RawOptions {
            pixel_type: PixelType::Gray8,
            width: 0,
            height: 2,
            offset: 0,
            count: 1,
            gap: 0,
            little_endian: false,
            signed_16: false,
        },
    )
    .is_err());
}

#[test]
fn image_sequence_loads_ordered_z_stack_and_rejects_mismatches() {
    let dir = TempDir::new("imagejrs-seq");

    let p0 = Plane::blank(4, 3, PixelType::Gray8, 10).unwrap();
    let p1 = Plane::blank(4, 3, PixelType::Gray8, 20).unwrap();
    let p2 = Plane::blank(4, 3, PixelType::Gray8, 30).unwrap();
    let paths = [
        dir.path("s01.png"),
        dir.path("s02.png"),
        dir.path("s03.png"),
    ];

    for (path, plane) in paths.iter().zip([&p0, &p1, &p2]) {
        write_png(File::create(path).unwrap(), plane).unwrap();
    }

    let stack = read_image_sequence(&paths).unwrap();
    assert_eq!(
        stack.axes,
        Axes {
            channels: 1,
            slices: 3,
            frames: 1
        }
    );
    assert_eq!(stack.plane(0, 0, 0).unwrap(), &p0);
    assert_eq!(stack.plane(0, 1, 0).unwrap(), &p1);
    assert_eq!(stack.plane(0, 2, 0).unwrap(), &p2);

    // Mismatched dimensions
    let bad_dim_path = dir.path("bad_dim.png");
    write_png(
        File::create(&bad_dim_path).unwrap(),
        &Plane::blank(5, 3, PixelType::Gray8, 10).unwrap(),
    )
    .unwrap();
    assert!(read_image_sequence(&[paths[0].clone(), bad_dim_path]).is_err());

    // Mismatched pixel type
    let bad_type_path = dir.path("bad_type.png");
    write_png(
        File::create(&bad_type_path).unwrap(),
        &Plane::blank(4, 3, PixelType::Gray16, 10).unwrap(),
    )
    .unwrap();
    assert!(read_image_sequence(&[paths[0].clone(), bad_type_path]).is_err());

    // Empty slice
    assert!(read_image_sequence(&[]).is_err());
}

#[test]
fn all_10_scientific_samples_are_valid_deterministic_and_non_empty() {
    assert_eq!(SampleKind::ALL.len(), 10);
    let mut seen_labels = HashSet::new();

    for &kind in SampleKind::ALL {
        let label = kind.label();
        assert!(!label.is_empty());
        assert!(seen_labels.insert(label), "duplicate label {label}");

        let (title1, stack1) = generate_sample(kind);
        let (title2, stack2) = generate_sample(kind);
        assert_eq!(title1, label);
        assert_eq!(title1, title2);
        assert_eq!(stack1.axes, stack2.axes);
        assert_eq!(stack1.planes(), stack2.planes());
        assert!(!stack1.planes().is_empty());

        let first = stack1.plane(0, 0, 0).unwrap();
        assert!(first.width() > 0 && first.height() > 0);
        match kind {
            SampleKind::Blobs
            | SampleKind::GelLanes
            | SampleKind::Ramp
            | SampleKind::TestChart
            | SampleKind::Mandelbrot => assert_eq!(first.pixel_type(), PixelType::Gray8),
            SampleKind::FluorescentCells | SampleKind::ColorWheel => {
                assert_eq!(first.pixel_type(), PixelType::Rgb8);
            }
            SampleKind::M51Galaxy => assert_eq!(first.pixel_type(), PixelType::Gray16),
            SampleKind::ConfocalSeries => {
                assert_eq!(first.pixel_type(), PixelType::Gray8);
                assert_eq!((first.width(), first.height()), (256, 256));
                assert_eq!(
                    stack1.axes,
                    Axes {
                        channels: 1,
                        slices: 16,
                        frames: 1
                    }
                );
                let proj = stack1.z_project(ProjectionMethod::Max, 0, 15).unwrap();
                assert_eq!(proj.planes().len(), 1);
            }
            SampleKind::HeLaHyperstack => {
                assert_eq!(
                    stack1.axes,
                    Axes {
                        channels: 3,
                        slices: 4,
                        frames: 1
                    }
                );
                assert_eq!(stack1.planes().len(), 12);
            }
        }
    }
}

#[test]
fn all_26_luts_valid_fire_matches_asset_and_lut_io_round_trip() {
    assert_eq!(LutId::ALL.len(), 26);
    let mut seen_labels = HashSet::new();

    for &id in LutId::ALL {
        let label = id.label();
        assert!(!label.is_empty());
        assert!(seen_labels.insert(label), "duplicate LUT label {label}");

        let table = lut_table(id);
        let mut binary = Vec::new();
        write_lut(&mut binary, &table).unwrap();
        assert_eq!(binary.len(), 768);
        let round_tripped = read_lut(&binary).unwrap();
        assert_eq!(
            round_tripped, table,
            "binary .lut round-trip failed for {label}"
        );
    }

    // Verify LutId::Fire matches viewer asset crates/imagejrs-viewer/assets/fire.rgb
    let fire_asset = include_bytes!("../../imagejrs-viewer/assets/fire.rgb");
    let fire_table = lut_table(LutId::Fire);
    for (idx, entry) in fire_table.iter().enumerate() {
        assert_eq!(
            *entry,
            [
                fire_asset[idx * 3],
                fire_asset[idx * 3 + 1],
                fire_asset[idx * 3 + 2]
            ],
            "Fire LUT mismatch at entry {idx}"
        );
    }

    // Verify HiLo extremes
    let hilo = lut_table(LutId::HiLo);
    assert_eq!(hilo[0], [0, 0, 255]);
    assert_eq!(hilo[128], [128, 128, 128]);
    assert_eq!(hilo[255], [255, 0, 0]);

    // Verify Glasbey uniqueness and dark background at 0
    let glasbey = lut_table(LutId::Glasbey);
    assert_eq!(glasbey[0], [0, 0, 0]);
    let unique_colors: HashSet<[u8; 3]> = glasbey.into_iter().collect();
    assert_eq!(unique_colors.len(), 256);

    // Text LUT parsing: 3-column whitespace and 4-column indexed CSV with header + comment
    let mut text_3col = String::new();
    let viridis = lut_table(LutId::Viridis);
    for [r, g, b] in viridis {
        text_3col.push_str(&format!("{r}\t{g}\t{b}\n"));
    }
    assert_eq!(read_lut(text_3col.as_bytes()).unwrap(), viridis);

    let mut text_4col = String::from("# Turbo LUT\nIndex,Red,Green,Blue\n");
    let turbo = lut_table(LutId::Turbo);
    for (idx, [r, g, b]) in turbo.into_iter().enumerate() {
        text_4col.push_str(&format!("{idx}, {r}, {g}, {b}\n"));
    }
    assert_eq!(read_lut(text_4col.as_bytes()).unwrap(), turbo);

    // Reject invalid LUT inputs cleanly
    assert!(read_lut(&[0u8; 100]).is_err());
    assert!(read_lut(b"0 0 0\n1 1 1\n").is_err());
    assert!(read_lut(&[0xFF, 0xFE, 0xFD]).is_err());
}
