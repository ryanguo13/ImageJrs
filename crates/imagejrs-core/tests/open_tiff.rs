use imagejrs_core::{
    measure_rect, open_tiff, ImageError, MeasurementError, RectRoi, RoiMeasurement,
};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

const GOLDEN: &str = "calibration-slide-16bit.tif";
const GOLDEN_PIXELS: [u16; 20] = [
    0, 1, 255, 256, 65_535, 7, 300, 1024, 4096, 60_000, 42, 5000, 16_384, 32_773, 50_000, 65_534,
    257, 8192, 49_152, 12_345,
];
const MULTISTRIP_TAIL: [u16; 5] = [19, 21, 23, 25, 27];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name)
}

#[test]
fn opens_golden_plane_with_exact_source_coordinates() {
    let plane = open_tiff(&fixture(GOLDEN)).unwrap();
    assert_eq!((plane.width(), plane.height()), (5, 4));
    assert_eq!(plane.physical_spacing(), None);
    assert_eq!(plane.pixels(), GOLDEN_PIXELS);
    for (index, sample) in GOLDEN_PIXELS.into_iter().enumerate() {
        assert_eq!(
            plane.pixel((index % 5) as u32, (index / 5) as u32),
            Some(sample)
        );
    }
    assert_eq!(plane.pixel(5, 0), None);
    assert_eq!(plane.pixel(0, 4), None);
    assert_eq!(plane.pixel(u32::MAX, u32::MAX), None);
}

#[test]
fn supports_default_tags_and_multistrip_raster_order() {
    let defaults = open_tiff(&fixture("u16-defaults.tif")).unwrap();
    assert_eq!(defaults.pixels(), GOLDEN_PIXELS);
    let multi = open_tiff(&fixture("u16-multistrip.tif")).unwrap();
    assert_eq!((multi.width(), multi.height()), (5, 5));
    assert_eq!(multi.physical_spacing(), None);
    assert_eq!(&multi.pixels()[..20], &GOLDEN_PIXELS);
    assert_eq!(&multi.pixels()[20..], &MULTISTRIP_TAIL);
}

#[test]
fn accepts_two_inline_short_strip_entries() {
    let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
    let offsets = entry(&bytes, 273);
    let counts = entry(&bytes, 279);
    let rows = entry(&bytes, 278);
    let strip_start = u16::from_le_bytes(bytes[offsets + 8..offsets + 10].try_into().unwrap());
    for (field, values) in [
        (offsets, [strip_start, strip_start + 20]),
        (counts, [20, 20]),
    ] {
        bytes[field + 2..field + 4].copy_from_slice(&3u16.to_le_bytes());
        bytes[field + 4..field + 8].copy_from_slice(&2u32.to_le_bytes());
        bytes[field + 8..field + 10].copy_from_slice(&values[0].to_le_bytes());
        bytes[field + 10..field + 12].copy_from_slice(&values[1].to_le_bytes());
    }
    bytes[rows + 8..rows + 12].copy_from_slice(&2u32.to_le_bytes());
    let file = TestFile::write(&bytes);
    assert_eq!(open_tiff(&file.0).unwrap().pixels(), GOLDEN_PIXELS);
}

#[test]
fn opens_big_endian_short_strip_tables_inline_and_out_of_line() {
    for rows_per_strip in [4, 2, 1] {
        let file = TestFile::write(&big_endian_with_short_strip_tables(rows_per_strip));
        let plane = open_tiff(&file.0).unwrap();
        assert_eq!((plane.width(), plane.height()), (5, 4));
        assert_eq!(plane.pixels(), GOLDEN_PIXELS);
        assert_eq!(plane.physical_spacing(), None);
    }
}

#[test]
fn opens_big_endian_golden_planes_and_measures_source_values() {
    let multistrip = [GOLDEN_PIXELS.as_slice(), &MULTISTRIP_TAIL].concat();
    for (name, height, expected) in [
        ("u16-be.tif", 4, GOLDEN_PIXELS.as_slice()),
        ("u16-be-multistrip.tif", 5, multistrip.as_slice()),
    ] {
        let path = fixture(name);
        assert!(fs::read(&path).unwrap().starts_with(b"MM\0\x2a"));
        let plane = open_tiff(&path).unwrap();
        assert_eq!((plane.width(), plane.height()), (5, height));
        assert_eq!(plane.physical_spacing(), None);
        assert_eq!(plane.pixels(), expected);
        for (index, &value) in expected.iter().enumerate() {
            assert_eq!(
                plane.pixel((index % 5) as u32, (index / 5) as u32),
                Some(value)
            );
        }

        let roi = RectRoi {
            x0: 1,
            y0: 1,
            x1: 4,
            y1: 3,
        };
        assert_eq!(
            measure_rect(&plane, roi).unwrap(),
            RoiMeasurement {
                roi,
                count: 6,
                sum: 59_577,
                mean: 9_929.5,
            }
        );
    }
}

#[test]
fn recognizes_io_and_non_tiff_failures() {
    assert!(matches!(
        open_tiff(&fixture("missing.tif")),
        Err(ImageError::Io { .. })
    ));
    assert!(matches!(
        open_tiff(&fixture(".")),
        Err(ImageError::Io { .. })
    ));
    let file = TestFile::write(b"not a TIFF file");
    assert!(matches!(
        open_tiff(&file.0),
        Err(ImageError::UnrecognizedFormat)
    ));
}

#[test]
fn rejects_unsupported_signatures_pages_and_sample_layouts() {
    assert_unsupported(&fixture("u16-multipage.tif"), "multipage");
    for bytes in [b"II\x2b\0", b"MM\0\x2b"] {
        assert_unsupported(&TestFile::write(bytes).0, "BigTIFF");
    }
    for (tag, value, expected) in [
        (258, 8, "BitsPerSample"),
        (259, 5, "Compression"),
        (262, 0, "PhotometricInterpretation"),
        (274, 2, "Orientation"),
        (277, 3, "SamplesPerPixel"),
        (284, 2, "PlanarConfiguration"),
        (339, 2, "SampleFormat"),
        (339, 3, "SampleFormat"),
    ] {
        assert_unsupported(&with_scalar(tag, value).0, expected);
    }
}

#[test]
fn rejects_unsupported_big_endian_layouts_and_metadata() {
    let image = big_endian_with_short_strip_tables(4);
    for (tag, value, expected) in [
        (258, 8, "BitsPerSample"),
        (259, 5, "Compression"),
        (262, 0, "PhotometricInterpretation"),
    ] {
        let mut bytes = image.clone();
        let at = big_endian_entry(&bytes, tag) + 8;
        bytes[at..at + 2].copy_from_slice(&u16::to_be_bytes(value));
        assert_unsupported(&TestFile::write(&bytes).0, expected);
    }

    for (old_tag, tag, expected) in [
        (262, 270, "ImageDescription"),
        (279, 282, "calibration"),
        (279, 322, "tiled"),
        (279, 330, "SubIFD"),
        (279, 65_000, "outside the reader profile"),
    ] {
        let mut bytes = image.clone();
        let at = big_endian_entry(&bytes, old_tag);
        bytes[at..at + 2].copy_from_slice(&u16::to_be_bytes(tag));
        assert_unsupported(&TestFile::write(&bytes).0, expected);
    }

    let mut multipage = image;
    let first_next = big_endian_entry(&multipage, 279) + 12;
    let second_ifd = multipage.len() as u32;
    multipage.extend_from_within(8..first_next + 4);
    multipage[first_next..first_next + 4].copy_from_slice(&second_ifd.to_be_bytes());
    assert_unsupported(&TestFile::write(&multipage).0, "multipage");
    multipage.truncate(second_ifd as usize + 2);
    assert_corrupt(&TestFile::write(&multipage).0);
}

#[test]
fn rejects_bad_big_endian_directories_tables_and_strips() {
    let image = big_endian_with_short_strip_tables(1);
    for length in [2, 4, 9, image.len() - 1] {
        assert_corrupt(&TestFile::write(&image[..length]).0);
    }

    let offsets = big_endian_entry(&image, 273);
    let counts = big_endian_entry(&image, 279);
    let counts_table = image[counts + 8..counts + 12].try_into().unwrap();
    for (at, field) in [
        (4, 9u32.to_be_bytes()),
        (offsets + 4, u32::MAX.to_be_bytes()),
        (offsets + 8, 8u32.to_be_bytes()),
        (offsets + 8, 9u32.to_be_bytes()),
        (offsets + 8, counts_table),
        (offsets + 8, (image.len() as u32).to_be_bytes()),
    ] {
        let mut bytes = image.clone();
        bytes[at..at + 4].copy_from_slice(&field);
        assert_corrupt(&TestFile::write(&bytes).0);
    }

    let mut single_strip = big_endian_with_short_strip_tables(4);
    assert_corrupt(&TestFile::write(&single_strip[..single_strip.len() - 1]).0);
    let count = big_endian_entry(&single_strip, 279) + 8;
    single_strip[count..count + 2].copy_from_slice(&38u16.to_be_bytes());
    assert_corrupt(&TestFile::write(&single_strip).0);
}

#[test]
fn enforces_big_endian_directory_and_dimension_limits() {
    let image = big_endian_with_short_strip_tables(4);
    let width = big_endian_entry(&image, 256) + 8;
    let height = big_endian_entry(&image, 257) + 8;
    let mut axis = image.clone();
    axis[width..width + 2].copy_from_slice(&32_769u16.to_be_bytes());
    assert_limit(&TestFile::write(&axis).0);

    let mut plane = image.clone();
    plane[width..width + 2].copy_from_slice(&4097u16.to_be_bytes());
    plane[height..height + 4].copy_from_slice(&4097u32.to_be_bytes());
    assert_limit(&TestFile::write(&plane).0);

    let mut directory = image;
    directory[8..10].copy_from_slice(&257u16.to_be_bytes());
    assert_limit(&TestFile::write(&directory).0);
}

#[test]
fn rejects_unrecognized_or_out_of_scope_tags_without_interpreting_them() {
    let description = with_metadata(270, 2, 6, b"Image\0");
    assert_unsupported(&description.0, "ImageDescription");
    let resolution = with_metadata(282, 5, 1, &[72, 0, 0, 0, 1, 0, 0, 0]);
    assert_unsupported(&resolution.0, "calibration");
    for (tag, expected) in [
        (322u16, "tiled"),
        (330, "SubIFD"),
        (65_000, "outside the reader profile"),
    ] {
        let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
        let remove_tag = if tag < 273 {
            262
        } else if tag < 284 {
            279
        } else {
            339
        };
        let at = entry(&bytes, remove_tag);
        bytes[at..at + 2].copy_from_slice(&tag.to_le_bytes());
        assert_unsupported(&TestFile::write(&bytes).0, expected);
    }
}

#[test]
fn rejects_inconsistent_or_truncated_data() {
    let golden = fs::read(fixture(GOLDEN)).unwrap();
    for length in [2, 6, 9, 150, golden.len() - 1] {
        assert_corrupt(&TestFile::write(&golden[..length]).0);
    }
    for (tag, value) in [(256, 0), (278, 0), (273, 8), (279, 38)] {
        assert_corrupt(&with_scalar(tag, value).0);
    }
    let mut duplicate = golden;
    let at = entry(&duplicate, 257);
    duplicate[at..at + 2].copy_from_slice(&256u16.to_le_bytes());
    assert_corrupt(&TestFile::write(&duplicate).0);

    let mut malformed_field = fs::read(fixture(GOLDEN)).unwrap();
    let at = entry(&malformed_field, 258);
    malformed_field[at + 4..at + 8].copy_from_slice(&2u32.to_le_bytes());
    assert_corrupt(&TestFile::write(&malformed_field).0);

    let mut multi = fs::read(fixture("u16-multistrip.tif")).unwrap();
    let at = entry(&multi, 279);
    let offsets = entry(&multi, 273);
    let offset_table: [u8; 4] = multi[offsets + 8..offsets + 12].try_into().unwrap();
    multi[at + 8..at + 12].copy_from_slice(&offset_table);
    assert_corrupt(&TestFile::write(&multi).0);

    let mut multipage = fs::read(fixture("u16-multipage.tif")).unwrap();
    let first = u32::from_le_bytes(multipage[4..8].try_into().unwrap()) as usize;
    let first_count = u16::from_le_bytes(multipage[first..first + 2].try_into().unwrap());
    let next = first + 2 + usize::from(first_count) * 12;
    let truncated_ifd = (multipage.len() - 2) as u32;
    multipage[next..next + 4].copy_from_slice(&truncated_ifd.to_le_bytes());
    assert_corrupt(&TestFile::write(&multipage).0);
}

#[test]
fn enforces_resource_limits_before_pixel_allocation() {
    let oversized_axis = with_scalar(256, 32_769);
    assert_limit(&oversized_axis.0);

    let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
    for tag in [256, 257] {
        let at = entry(&bytes, tag) + 8;
        bytes[at..at + 4].copy_from_slice(&4097u32.to_le_bytes());
    }
    assert_limit(&TestFile::write(&bytes).0);

    let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
    bytes[8..10].copy_from_slice(&257u16.to_le_bytes());
    assert_limit(&TestFile::write(&bytes).0);

    let file = TestFile::write(&[]);
    File::options()
        .write(true)
        .open(&file.0)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    assert_limit(&file.0);
}

#[test]
fn measure_golden_rect_preserves_source_samples() {
    let plane = open_tiff(&fixture(GOLDEN)).unwrap();
    let roi = RectRoi {
        x0: 1,
        y0: 1,
        x1: 4,
        y1: 3,
    };
    assert_eq!(
        measure_rect(&plane, roi).unwrap(),
        RoiMeasurement {
            roi,
            count: 6,
            sum: 59_577,
            mean: 9_929.5,
        }
    );
    assert_eq!(plane.pixels(), GOLDEN_PIXELS);
}

#[test]
fn measure_full_plane_and_single_pixel_accept_exclusive_image_edges() {
    let plane = open_tiff(&fixture(GOLDEN)).unwrap();
    for (roi, count, sum, mean) in [
        (
            RectRoi {
                x0: 0,
                y0: 0,
                x1: 5,
                y1: 4,
            },
            20,
            371_153,
            18_557.65,
        ),
        (
            RectRoi {
                x0: 4,
                y0: 3,
                x1: 5,
                y1: 4,
            },
            1,
            12_345,
            12_345.0,
        ),
    ] {
        assert_eq!(
            measure_rect(&plane, roi).unwrap(),
            RoiMeasurement {
                roi,
                count,
                sum,
                mean,
            }
        );
    }
}

#[test]
fn measure_invalid_bounds_return_a_typed_parameter_error() {
    let plane = open_tiff(&fixture(GOLDEN)).unwrap();
    for (x0, y0, x1, y1) in [
        (2, 1, 2, 3),        // zero width
        (1, 2, 4, 2),        // zero height
        (3, 1, 2, 3),        // reversed X
        (1, 3, 4, 2),        // reversed Y
        (1, 1, 6, 3),        // past the right edge
        (1, 1, 4, 5),        // past the bottom edge
        (5, 0, 6, 1),        // starts outside the image
        (0, 0, u32::MAX, 1), // maximum input coordinate
    ] {
        let roi = RectRoi { x0, y0, x1, y1 };
        assert_eq!(
            measure_rect(&plane, roi).unwrap_err(),
            MeasurementError::InvalidParameter {
                roi,
                width: 5,
                height: 4,
            }
        );
    }
}

#[test]
fn measure_exact_source_sum_above_u32_max() {
    let (width, height) = (257u32, 256u32);
    let count = width * height;
    let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
    let offset_field = entry(&bytes, 273) + 8;
    let offset = u32::from_le_bytes(bytes[offset_field..offset_field + 4].try_into().unwrap());
    for (tag, value) in [(256, width), (257, height), (278, height), (279, 2 * count)] {
        let field = entry(&bytes, tag) + 8;
        bytes[field..field + 4].copy_from_slice(&value.to_le_bytes());
    }
    // Replace the original strip with u16::MAX in every source pixel.
    bytes.truncate(offset as usize);
    bytes.resize(offset as usize + 2 * count as usize, u8::MAX);
    let file = TestFile::write(&bytes);
    let plane = open_tiff(&file.0).unwrap();
    let roi = RectRoi {
        x0: 0,
        y0: 0,
        x1: width,
        y1: height,
    };
    assert_eq!(
        measure_rect(&plane, roi).unwrap(),
        RoiMeasurement {
            roi,
            count: 65_792,
            sum: 4_311_678_720,
            mean: 65_535.0,
        }
    );
}

fn assert_unsupported(path: &Path, expected: &str) {
    let error = open_tiff(path).unwrap_err();
    assert!(matches!(error, ImageError::Unsupported(_)), "{error}");
    assert!(error.to_string().contains(expected), "{error}");
}

fn assert_corrupt(path: &Path) {
    let error = open_tiff(path).unwrap_err();
    assert!(matches!(error, ImageError::Corrupt(_)), "{error}");
}

fn assert_limit(path: &Path) {
    let error = open_tiff(path).unwrap_err();
    assert!(matches!(error, ImageError::ResourceLimit(_)), "{error}");
}

fn entry(bytes: &[u8], tag: u16) -> usize {
    let ifd = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(bytes[ifd..ifd + 2].try_into().unwrap()) as usize;
    (0..count)
        .map(|index| ifd + 2 + index * 12)
        .find(|&start| bytes[start..start + 2] == tag.to_le_bytes())
        .unwrap()
}

fn with_scalar(tag: u16, value: u32) -> TestFile {
    let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
    let at = entry(&bytes, tag) + 8;
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    TestFile::write(&bytes)
}

fn with_metadata(tag: u16, field_type: u16, count: u32, payload: &[u8]) -> TestFile {
    let mut bytes = fs::read(fixture(GOLDEN)).unwrap();
    let old_ifd = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let entries = u16::from_le_bytes(bytes[old_ifd..old_ifd + 2].try_into().unwrap());
    let mut directory = bytes[old_ifd + 2..old_ifd + 2 + usize::from(entries) * 12].to_vec();
    let position = directory
        .chunks_exact(12)
        .position(|entry| u16::from_le_bytes([entry[0], entry[1]]) > tag)
        .unwrap()
        * 12;
    let mut field = Vec::new();
    field.extend(tag.to_le_bytes());
    field.extend(field_type.to_le_bytes());
    field.extend(count.to_le_bytes());
    field.extend((bytes.len() as u32).to_le_bytes());
    directory.splice(position..position, field);
    bytes.extend_from_slice(payload);
    let new_ifd = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&new_ifd.to_le_bytes());
    bytes.extend((entries + 1).to_le_bytes());
    bytes.extend(directory);
    bytes.extend([0; 4]);
    TestFile::write(&bytes)
}

fn big_endian_with_short_strip_tables(rows_per_strip: u16) -> Vec<u8> {
    const FIELD_COUNT: u16 = 8;
    let mut bytes = b"MM\0\x2a\0\0\0\x08".to_vec();
    bytes.extend(FIELD_COUNT.to_be_bytes());
    let directory_end = 8 + 2 + 12 * FIELD_COUNT + 4;
    let mut payload = Vec::new();
    let mut offsets = Vec::new();
    let mut counts = Vec::new();
    for samples in GOLDEN_PIXELS.chunks(usize::from(rows_per_strip) * 5) {
        offsets.push(directory_end + payload.len() as u16);
        counts.push((samples.len() * 2) as u16);
        payload.extend(samples.iter().flat_map(|sample| sample.to_be_bytes()));
    }

    for (tag, values) in [
        (256u16, &[5u16][..]),
        (257, &[4]),
        (258, &[16]),
        (259, &[1]),
        (262, &[1]),
        (273, &offsets),
        (278, &[rows_per_strip]),
        (279, &counts),
    ] {
        bytes.extend(tag.to_be_bytes());
        let kind = if tag == 257 { 4u16 } else { 3u16 };
        bytes.extend(kind.to_be_bytes());
        bytes.extend((values.len() as u32).to_be_bytes());
        if kind == 4 {
            bytes.extend(u32::from(values[0]).to_be_bytes());
        } else if values.len() <= 2 {
            bytes.extend(values[0].to_be_bytes());
            bytes.extend(values.get(1).copied().unwrap_or(0).to_be_bytes());
        } else {
            bytes.extend((u32::from(directory_end) + payload.len() as u32).to_be_bytes());
            payload.extend(values.iter().flat_map(|value| value.to_be_bytes()));
        }
    }
    bytes.extend([0; 4]);
    bytes.extend(payload);
    bytes
}

fn big_endian_entry(bytes: &[u8], tag: u16) -> usize {
    let count = u16::from_be_bytes(bytes[8..10].try_into().unwrap());
    (0..usize::from(count))
        .map(|index| 10 + index * 12)
        .find(|&start| bytes[start..start + 2] == tag.to_be_bytes())
        .unwrap()
}

struct TestFile(PathBuf);

impl TestFile {
    fn write(bytes: &[u8]) -> Self {
        use std::io::Write;

        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("imagejrs-test-{}-{id}.tif", std::process::id()));
            match File::create_new(&path) {
                Ok(mut file) => {
                    let fixture = Self(path);
                    file.write_all(bytes).unwrap();
                    return fixture;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create temporary TIFF: {error}"),
            }
        }
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
