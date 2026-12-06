use image::{
    codecs::gif::{GifEncoder, Repeat},
    Frame, Rgba, RgbaImage,
};
use imagejrs_core::{
    measure_intensity, open_image, open_u16_stack, Axes, Calibration, Operation, Plane, RectRoi,
    Samples, Selection, Stack,
};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufReader, Cursor},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use tiff::{
    decoder::{ifd::Value, Decoder, DecodingResult},
    encoder::{
        colortype::{Gray16, Gray8, RGB8},
        Compression, Rational, TiffEncoder,
    },
    tags::Tag,
    ColorType,
};

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

struct TempFile(PathBuf);

impl TempFile {
    fn new(ext: &str, data: &[u8]) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "imagejrs-stack-test-{}-{id}.{ext}",
            std::process::id()
        ));
        fs::write(&path, data).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn imagej_hyperstack_uses_channel_fastest_order_and_preserves_calibration() {
    let mut encoded = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut encoded).unwrap();
        for frame in 0..2 {
            for slice in 0..3 {
                for channel in 0..2 {
                    let mut image = tiff.new_image::<Gray16>(2, 2).unwrap();
                    if (channel, slice, frame) == (0, 0, 0) {
                        image.encoder().write_tag(Tag::ImageDescription,
                            "ImageJ=1.54p\nimages=12\nchannels=2\nslices=3\nframes=2\nunit=mm\nspacing=1.5\n").unwrap();
                        image.x_resolution(Rational { n: 2, d: 1 });
                        image.y_resolution(Rational { n: 4, d: 1 });
                    }
                    image
                        .write_data(&[100 * frame + 10 * slice + channel; 4])
                        .unwrap();
                }
            }
        }
    }
    let temp = TempFile::new("tif", &encoded.into_inner());
    let stack = open_u16_stack(temp.path()).unwrap();
    assert_eq!(
        stack.axes,
        Axes {
            channels: 2,
            slices: 3,
            frames: 2
        }
    );
    assert_eq!(stack.spacing, Some(1.5));
    let calibration = stack.calibration.as_ref().unwrap();
    assert_eq!(calibration.unit, "mm");
    assert_eq!(calibration.pixel_area(), 0.125);
    for frame in 0..2 {
        for slice in 0..3 {
            for channel in 0..2 {
                let expected = (100 * frame + 10 * slice + channel) as u16;
                assert_eq!(
                    stack.plane(channel, slice, frame).unwrap().pixels(),
                    &[expected; 4]
                );
            }
        }
    }
    assert!(stack.plane(2, 0, 0).is_none());
    assert_eq!(stack.maximum_projection(1, 1).unwrap().pixels(), &[121; 4]);
}

fn serial_gaussian_f64(
    input: &[f64],
    width: usize,
    height: usize,
    sigma: f64,
    accuracy: f64,
) -> Vec<f64> {
    let radius = (sigma * (-2.0 * accuracy.ln()).sqrt()).ceil() as isize;
    let mut weights: Vec<f64> = (-radius..=radius)
        .map(|offset| (-0.5 * (offset as f64 / sigma).powi(2)).exp())
        .collect();
    let mass: f64 = weights.iter().sum();
    weights.iter_mut().for_each(|w| *w /= mass);

    let mut temp = vec![0.0; input.len()];
    for (index, value) in temp.iter_mut().enumerate() {
        let x = (index % width) as isize;
        let y = (index / width) as isize;
        *value = weights
            .iter()
            .enumerate()
            .map(|(tap, w)| {
                let sx = (x + tap as isize - radius).clamp(0, width as isize - 1) as usize;
                input[y as usize * width + sx] * w
            })
            .sum();
    }
    let mut out = vec![0.0; input.len()];
    for (index, value) in out.iter_mut().enumerate() {
        let x = (index % width) as isize;
        let y = (index / width) as isize;
        *value = weights
            .iter()
            .enumerate()
            .map(|(tap, w)| {
                let sy = (y + tap as isize - radius).clamp(0, height as isize - 1) as usize;
                temp[sy * width + x as usize] * w
            })
            .sum();
    }
    out
}

fn serial_median_f64(input: &[f64], width: usize, height: usize, radius: f64) -> Vec<f64> {
    let effective_radius = if (1.5..1.75).contains(&radius) {
        1.75
    } else if (2.5..2.85).contains(&radius) {
        2.85
    } else {
        radius
    };
    let radius_squared = (effective_radius * effective_radius).floor() + 1.0;
    let limit = (radius_squared + 1e-10).sqrt() as isize;
    let mut offsets = Vec::new();
    for dy in -limit..=limit {
        for dx in -limit..=limit {
            if (dx * dx + dy * dy) as f64 <= radius_squared {
                offsets.push((dx, dy));
            }
        }
    }
    let mut above = Vec::with_capacity(offsets.len());
    let mut below = Vec::with_capacity(offsets.len());
    let mut out = vec![0.0; input.len()];
    for (index, value) in out.iter_mut().enumerate() {
        let center = input[index];
        if center.is_nan() {
            *value = f64::NAN;
            continue;
        }
        let x = (index % width) as isize;
        let y = (index / width) as isize;
        above.clear();
        below.clear();
        let mut non_nan = 0usize;
        for &(dx, dy) in &offsets {
            let sx = (x + dx).clamp(0, width as isize - 1) as usize;
            let sy = (y + dy).clamp(0, height as isize - 1) as usize;
            let sample = input[sy * width + sx];
            if sample.is_nan() {
                continue;
            }
            non_nan += 1;
            if sample > center {
                above.push(sample);
            } else if sample < center {
                below.push(sample);
            }
        }
        if non_nan == 0 {
            *value = f64::NAN;
            continue;
        }
        let half = non_nan / 2;
        *value = if above.len() > half {
            let nth = above.len() - half - 1;
            *above.select_nth_unstable_by(nth, f64::total_cmp).1
        } else if below.len() > half {
            *below.select_nth_unstable_by(half, f64::total_cmp).1
        } else {
            center
        };
    }
    out
}

fn encode_f32_tiff_plane(width: u32, height: u32, pixels: &[f32]) -> Plane {
    let raw: Vec<u8> = pixels.iter().flat_map(|v| v.to_le_bytes()).collect();
    let tiff_bytes = build_custom_tiff(
        false,
        width,
        height,
        height,
        None,
        None,
        None,
        None,
        &[&raw],
        32,
        3,
    );
    let temp = TempFile::new("tif", &tiff_bytes);
    open_image(temp.path())
        .unwrap()
        .plane(0, 0, 0)
        .unwrap()
        .clone()
}

#[test]
fn parallel_512x512_gaussian_median_and_max_projection_match_serial() {
    let width = 512usize;
    let height = 512usize;
    let n = width * height;

    let mut f32_pixels: Vec<f32> = (0..n)
        .map(|i| ((i.wrapping_mul(131) % 503) as f32) * 0.5 - 40.0)
        .collect();
    f32_pixels[10 * width + 10] = f32::NAN;
    f32_pixels[10 * width + 11] = f32::INFINITY;
    f32_pixels[300 * width + 200] = f32::NEG_INFINITY;
    f32_pixels[400 * width + 400] = -0.0;

    let plane = encode_f32_tiff_plane(width as u32, height as u32, &f32_pixels);
    let input_f64: Vec<f64> = f32_pixels.iter().map(|&v| f64::from(v)).collect();

    let roi = Selection::Polygon(vec![[64, 64], [420, 96], [350, 450], [80, 380]]);

    // 1. Gaussian 512x512 whole-image & non-rect ROI
    let expected_gauss = serial_gaussian_f64(&input_f64, width, height, 1.5, 0.0002);
    let par_gauss_whole = plane.process(Operation::Gaussian(1.5), None).unwrap();
    let par_gauss_roi = plane.process(Operation::Gaussian(1.5), Some(&roi)).unwrap();
    let Samples::Gray32(whole_vals) = par_gauss_whole.samples() else {
        panic!("expected Gray32");
    };
    let Samples::Gray32(roi_vals) = par_gauss_roi.samples() else {
        panic!("expected Gray32");
    };
    for (idx, (&actual, &exp_f64)) in whole_vals.iter().zip(&expected_gauss).enumerate() {
        let exp = exp_f64 as f32;
        assert_eq!(
            actual.to_bits(),
            exp.to_bits(),
            "gauss whole mismatch at {idx}"
        );
        let x = (idx % width) as u32;
        let y = (idx / width) as u32;
        let expected_roi = if roi.contains(x, y) {
            exp
        } else {
            f32_pixels[idx]
        };
        assert_eq!(
            roi_vals[idx].to_bits(),
            expected_roi.to_bits(),
            "gauss ROI mismatch at ({x}, {y})"
        );
    }

    // 2. Median 512x512 whole-image & non-rect Ellipse ROI
    let oval = Selection::Ellipse(RectRoi {
        x0: 100,
        y0: 120,
        x1: 380,
        y1: 420,
    });
    let expected_med = serial_median_f64(&input_f64, width, height, 1.5);
    let par_med_whole = plane.process(Operation::Median(1.5), None).unwrap();
    let par_med_roi = plane.process(Operation::Median(1.5), Some(&oval)).unwrap();
    let Samples::Gray32(med_whole_vals) = par_med_whole.samples() else {
        panic!("expected Gray32");
    };
    let Samples::Gray32(med_roi_vals) = par_med_roi.samples() else {
        panic!("expected Gray32");
    };
    for (idx, (&actual, &exp_f64)) in med_whole_vals.iter().zip(&expected_med).enumerate() {
        let exp = exp_f64 as f32;
        assert_eq!(
            actual.to_bits(),
            exp.to_bits(),
            "median whole mismatch at {idx}"
        );
        let x = (idx % width) as u32;
        let y = (idx / width) as u32;
        let expected_roi = if oval.contains(x, y) {
            exp
        } else {
            f32_pixels[idx]
        };
        assert_eq!(
            med_roi_vals[idx].to_bits(),
            expected_roi.to_bits(),
            "median ROI mismatch at ({x}, {y})"
        );
    }

    // 3. Max-Z projection on 512x512x4 Gray16
    let slice0: Vec<u16> = (0..n).map(|i| (i % 700) as u16).collect();
    let slice1: Vec<u16> = (0..n).map(|i| ((i * 7) % 1000) as u16).collect();
    let slice2: Vec<u16> = (0..n).map(|i| ((i * 13) % 900) as u16).collect();
    let slice3: Vec<u16> = (0..n).map(|i| ((i * 3) % 1200) as u16).collect();
    let mut encoded = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut encoded).unwrap();
        for slice in [&slice0, &slice1, &slice2, &slice3] {
            tiff.new_image::<Gray16>(width as u32, height as u32)
                .unwrap()
                .write_data(slice)
                .unwrap();
        }
    }
    let temp = TempFile::new("tif", &encoded.into_inner());
    let stack = open_u16_stack(temp.path()).unwrap();
    let proj = stack.maximum_projection(0, 0).unwrap();
    let expected_proj: Vec<u16> = (0..n)
        .map(|i| slice0[i].max(slice1[i]).max(slice2[i]).max(slice3[i]))
        .collect();
    assert_eq!(proj.pixels(), expected_proj.as_slice());

    // 4. Gray8 512x512 Gaussian & Median sanity
    let u8_raw: Vec<u8> = (0..n).map(|i| ((i * 29) % 251) as u8).collect();
    let mut encoded_u8 = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut encoded_u8).unwrap();
        tiff.new_image::<Gray8>(width as u32, height as u32)
            .unwrap()
            .write_data(&u8_raw)
            .unwrap();
    }
    let temp_u8 = TempFile::new("tif", &encoded_u8.into_inner());
    let u8_plane = open_image(temp_u8.path())
        .unwrap()
        .plane(0, 0, 0)
        .unwrap()
        .clone();
    let u8_f64: Vec<f64> = u8_raw.iter().map(|&v| f64::from(v)).collect();
    let exp_u8_g: Vec<u8> = serial_gaussian_f64(&u8_f64, width, height, 1.2, 0.002)
        .into_iter()
        .map(|v| v.round() as u8)
        .collect();
    let act_u8_g = u8_plane.process(Operation::Gaussian(1.2), None).unwrap();
    assert_eq!(act_u8_g.samples(), &Samples::Gray8(exp_u8_g));
    let exp_u8_m: Vec<u8> = serial_median_f64(&u8_f64, width, height, 1.0)
        .into_iter()
        .map(|v| v.round() as u8)
        .collect();
    let act_u8_m = u8_plane.process(Operation::Median(1.0), None).unwrap();
    assert_eq!(act_u8_m.samples(), &Samples::Gray8(exp_u8_m));
}

#[allow(clippy::too_many_arguments)]
fn build_custom_tiff(
    big_endian: bool,
    width: u32,
    height: u32,
    rows_per_strip: u32,
    imagej_desc: Option<&str>,
    x_res: Option<(u32, u32)>,
    y_res: Option<(u32, u32)>,
    res_unit: Option<u16>,
    pages: &[&[u8]],
    bits_per_sample: u16,
    sample_format: u16,
) -> Vec<u8> {
    let mut buf = Vec::new();
    let push_u16 = |b: &mut Vec<u8>, v: u16| {
        b.extend_from_slice(&if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        });
    };
    let push_u32 = |b: &mut Vec<u8>, v: u32| {
        b.extend_from_slice(&if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        });
    };
    let patch_u32 = |b: &mut Vec<u8>, off: usize, v: u32| {
        let bytes = if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        b[off..off + 4].copy_from_slice(&bytes);
    };

    // Header
    if big_endian {
        buf.extend_from_slice(&[b'M', b'M', 0, 42]);
    } else {
        buf.extend_from_slice(&[b'I', b'I', 42, 0]);
    }
    let first_ifd_ptr_off = buf.len();
    push_u32(&mut buf, 0);

    let bpp = usize::from(bits_per_sample / 8);
    let strip_count = height.div_ceil(rows_per_strip) as usize;
    let mut prev_next_ifd_ptr = first_ifd_ptr_off;

    for (page_idx, page_bytes) in pages.iter().enumerate() {
        if buf.len() % 2 != 0 {
            buf.push(0);
        }

        // Write out-of-line strip data first (like ImageJ does, or interleaved)
        let mut strip_offsets = Vec::with_capacity(strip_count);
        let mut strip_counts = Vec::with_capacity(strip_count);
        let mut row_cursor = 0u32;
        let mut byte_cursor = 0usize;
        while row_cursor < height {
            let rows = (height - row_cursor).min(rows_per_strip);
            let len = width as usize * rows as usize * bpp;
            strip_offsets.push(buf.len() as u32);
            strip_counts.push(len as u32);
            buf.extend_from_slice(&page_bytes[byte_cursor..byte_cursor + len]);
            row_cursor += rows;
            byte_cursor += len;
        }
        assert_eq!(byte_cursor, page_bytes.len());

        // Write out-of-line tables if strip_count > 1
        let strip_offsets_val = if strip_count == 1 {
            strip_offsets[0]
        } else {
            if buf.len() % 2 != 0 {
                buf.push(0);
            }
            let pos = buf.len() as u32;
            for &off in &strip_offsets {
                push_u32(&mut buf, off);
            }
            pos
        };
        let strip_counts_val = if strip_count == 1 {
            strip_counts[0]
        } else {
            if buf.len() % 2 != 0 {
                buf.push(0);
            }
            let pos = buf.len() as u32;
            for &cnt in &strip_counts {
                push_u32(&mut buf, cnt);
            }
            pos
        };

        // Write IFD0 metadata payloads if page 0
        let mut desc_info = None;
        let mut xres_off = None;
        let mut yres_off = None;
        if page_idx == 0 {
            if let Some(desc) = imagej_desc {
                let mut raw = desc.as_bytes().to_vec();
                raw.push(0);
                if raw.len() > 4 {
                    if buf.len() % 2 != 0 {
                        buf.push(0);
                    }
                    let pos = buf.len() as u32;
                    buf.extend_from_slice(&raw);
                    desc_info = Some((raw.len() as u32, pos));
                }
            }
            if let Some((n, d)) = x_res {
                if buf.len() % 2 != 0 {
                    buf.push(0);
                }
                let pos = buf.len() as u32;
                push_u32(&mut buf, n);
                push_u32(&mut buf, d);
                xres_off = Some(pos);
            }
            if let Some((n, d)) = y_res {
                if buf.len() % 2 != 0 {
                    buf.push(0);
                }
                let pos = buf.len() as u32;
                push_u32(&mut buf, n);
                push_u32(&mut buf, d);
                yres_off = Some(pos);
            }
        }

        if buf.len() % 2 != 0 {
            buf.push(0);
        }
        let ifd_start = buf.len() as u32;
        patch_u32(&mut buf, prev_next_ifd_ptr, ifd_start);

        let mut entries: Vec<(u16, u16, u32, [u8; 4])> = Vec::new();
        let short_val = |v: u16| -> [u8; 4] {
            let b = if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            };
            [b[0], b[1], 0, 0]
        };
        let long_val = |v: u32| -> [u8; 4] {
            if big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };

        entries.push((256, 4, 1, long_val(width)));
        entries.push((257, 4, 1, long_val(height)));
        entries.push((258, 3, 1, short_val(bits_per_sample)));
        entries.push((259, 3, 1, short_val(1))); // uncompressed
        entries.push((262, 3, 1, short_val(1))); // BlackIsZero
        if let Some((len, off)) = desc_info {
            entries.push((270, 2, len, long_val(off)));
        }
        entries.push((273, 4, strip_count as u32, long_val(strip_offsets_val)));
        entries.push((274, 3, 1, short_val(1))); // top-left
        entries.push((277, 3, 1, short_val(1))); // 1 sample/pixel
        entries.push((278, 4, 1, long_val(rows_per_strip)));
        entries.push((279, 4, strip_count as u32, long_val(strip_counts_val)));
        if let Some(off) = xres_off {
            entries.push((282, 5, 1, long_val(off)));
        }
        if let Some(off) = yres_off {
            entries.push((283, 5, 1, long_val(off)));
        }
        entries.push((284, 3, 1, short_val(1))); // chunky
        if page_idx == 0 {
            if let Some(unit) = res_unit {
                entries.push((296, 3, 1, short_val(unit)));
            }
        }
        entries.push((339, 3, 1, short_val(sample_format)));
        entries.sort_by_key(|e| e.0);

        push_u16(&mut buf, entries.len() as u16);
        for (tag, typ, cnt, val) in entries {
            push_u16(&mut buf, tag);
            push_u16(&mut buf, typ);
            push_u32(&mut buf, cnt);
            buf.extend_from_slice(&val);
        }
        prev_next_ifd_ptr = buf.len();
        push_u32(&mut buf, 0);
    }

    buf
}

fn assert_matches_tiff_crate(path: &Path, stack: &Stack) {
    let mut decoder = Decoder::new(BufReader::new(File::open(path).unwrap())).unwrap();
    let metadata: BTreeMap<String, String> = decoder
        .get_tag_ascii_string(Tag::ImageDescription)
        .ok()
        .filter(|s| s.starts_with("ImageJ="))
        .map(|s| {
            s.lines()
                .filter_map(|line| line.split_once('='))
                .map(|(k, v)| (k.into(), v.trim_matches('\0').into()))
                .collect()
        })
        .unwrap_or_default();

    let res_unit = decoder
        .find_tag_unsigned::<u16>(Tag::ResolutionUnit)
        .ok()
        .flatten();
    let unit = match res_unit {
        Some(2) => Some("inch".to_string()),
        Some(3) => Some("cm".to_string()),
        _ => metadata.get("unit").cloned(),
    };
    let ratio = |dec: &mut Decoder<_>, tag| match dec.get_tag(tag).ok()? {
        Value::Rational(n, d) if n > 0 && d > 0 => Some((n, d)),
        _ => None,
    };
    let x_res = ratio(&mut decoder, Tag::XResolution);
    let y_res = ratio(&mut decoder, Tag::YResolution);
    let expected_cal = unit
        .zip(x_res)
        .zip(y_res)
        .map(|((unit, x), y)| Calibration {
            pixels_per_unit_x: x,
            pixels_per_unit_y: y,
            unit,
        });
    assert_eq!(stack.calibration, expected_cal);
    assert_eq!(
        stack.unit.as_deref(),
        metadata.get("unit").map(String::as_str)
    );

    let mut page_idx = 0usize;
    loop {
        let (width, height) = decoder.dimensions().unwrap();
        let color = decoder.colortype().unwrap();
        let actual_plane = &stack.planes()[page_idx];
        assert_eq!(
            (actual_plane.width(), actual_plane.height()),
            (width, height)
        );
        match (color, decoder.read_image().unwrap(), actual_plane.samples()) {
            (ColorType::Gray(8), DecodingResult::U8(exp), Samples::Gray8(act)) => {
                assert_eq!(act, &exp, "u8 mismatch on plane {page_idx}");
            }
            (ColorType::Gray(16), DecodingResult::U16(exp), Samples::Gray16(act)) => {
                assert_eq!(act, &exp, "u16 mismatch on plane {page_idx}");
            }
            (ColorType::Gray(32), DecodingResult::F32(exp), Samples::Gray32(act)) => {
                assert_eq!(act.len(), exp.len());
                for (i, (&a, &e)) in act.iter().zip(&exp).enumerate() {
                    assert_eq!(
                        a.to_bits(),
                        e.to_bits(),
                        "f32 bit mismatch on plane {page_idx} pixel {i}"
                    );
                }
            }
            (ColorType::RGB(8), DecodingResult::U8(exp), Samples::Rgb8(act)) => {
                assert_eq!(act, &exp, "rgb8 mismatch on plane {page_idx}");
            }
            other => panic!("sample mismatch on plane {page_idx}: {:?}", other.0),
        }
        page_idx += 1;
        if !decoder.more_images() {
            break;
        }
        decoder.next_image().unwrap();
    }
    assert_eq!(stack.planes().len(), page_idx);
}

#[test]
fn fast_multipage_tiff_matches_tiff_decoder_for_be_and_le_u8_u16_f32_and_t1() {
    let w = 128u32;
    let h = 128u32;
    let n = (w * h) as usize;
    let pages_count = 6usize; // 98,304 pixels >= 65,536 parallel threshold

    for big_endian in [false, true] {
        // u8 multipage (multi-strip, ImageJ C/Z/T + calibration + Z spacing)
        let u8_pages_data: Vec<Vec<u8>> = (0..pages_count)
            .map(|p| (0..n).map(|i| ((i + p * 31) % 256) as u8).collect())
            .collect();
        let u8_refs: Vec<&[u8]> = u8_pages_data.iter().map(Vec::as_slice).collect();
        let desc = "ImageJ=1.54p\nimages=6\nchannels=2\nslices=3\nframes=1\nunit=um\nspacing=2.25\nmin=5.0\nmax=240.0\n";
        let bytes_u8 = build_custom_tiff(
            big_endian,
            w,
            h,
            32,
            Some(desc),
            Some((10, 4)),
            Some((20, 4)),
            Some(1),
            &u8_refs,
            8,
            1,
        );
        let temp_u8 = TempFile::new("tif", &bytes_u8);
        let stack_u8 = open_image(temp_u8.path()).unwrap();
        assert_eq!(
            stack_u8.axes,
            Axes {
                channels: 2,
                slices: 3,
                frames: 1
            }
        );
        assert_eq!(stack_u8.spacing, Some(2.25));
        assert_eq!(stack_u8.display_range, Some((5, 240)));
        assert_matches_tiff_crate(temp_u8.path(), &stack_u8);

        // u16 multipage (single-strip, ResolutionUnit=2 inch)
        let u16_pages_raw: Vec<Vec<u8>> = (0..pages_count)
            .map(|p| {
                (0..n)
                    .flat_map(|i| {
                        let v = ((i * 7 + p * 1009) % 65535) as u16;
                        if big_endian {
                            v.to_be_bytes()
                        } else {
                            v.to_le_bytes()
                        }
                    })
                    .collect()
            })
            .collect();
        let u16_refs: Vec<&[u8]> = u16_pages_raw.iter().map(Vec::as_slice).collect();
        let desc_u16 =
            "ImageJ=1.54p\nimages=6\nslices=6\nunit=mm\nspacing=1.5\nmin=3.0\nmax=5000.0\n";
        let bytes_u16 = build_custom_tiff(
            big_endian,
            w,
            h,
            h,
            Some(desc_u16),
            Some((300, 1)),
            Some((300, 1)),
            Some(2),
            &u16_refs,
            16,
            1,
        );
        let temp_u16 = TempFile::new("tif", &bytes_u16);
        let stack_u16 = open_u16_stack(temp_u16.path()).unwrap();
        assert_eq!(stack_u16.spacing, Some(1.5));
        assert_eq!(stack_u16.display_range, Some((3, 5000)));
        assert_eq!(stack_u16.calibration.as_ref().unwrap().unit, "inch");
        assert_matches_tiff_crate(temp_u16.path(), &stack_u16);

        // f32 multipage (including NaN, +Inf, -Inf, -0.0)
        let f32_pages_raw: Vec<Vec<u8>> = (0..pages_count)
            .map(|p| {
                (0..n)
                    .flat_map(|i| {
                        let v: f32 = match (p, i) {
                            (0, 5) => f32::NAN,
                            (1, 7) => f32::INFINITY,
                            (2, 9) => f32::NEG_INFINITY,
                            (3, 11) => -0.0,
                            _ => (i as f32) * 0.125 - (p as f32) * 10.0,
                        };
                        if big_endian {
                            v.to_be_bytes()
                        } else {
                            v.to_le_bytes()
                        }
                    })
                    .collect()
            })
            .collect();
        let f32_refs: Vec<&[u8]> = f32_pages_raw.iter().map(Vec::as_slice).collect();
        let bytes_f32 = build_custom_tiff(
            big_endian, w, h, 64, None, None, None, None, &f32_refs, 32, 3,
        );
        let temp_f32 = TempFile::new("tif", &bytes_f32);
        let stack_f32 = open_image(temp_f32.path()).unwrap();
        assert_matches_tiff_crate(temp_f32.path(), &stack_f32);
    }

    // Fallback: Packbits compressed multipage + RGB8 multipage
    let mut comp = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut comp)
            .unwrap()
            .with_compression(Compression::Packbits);
        for p in 0..3u16 {
            let data = vec![100 + p; 32 * 32];
            tiff.new_image::<Gray16>(32, 32)
                .unwrap()
                .write_data(&data)
                .unwrap();
        }
    }
    let temp_comp = TempFile::new("tif", &comp.into_inner());
    let stack_comp = open_u16_stack(temp_comp.path()).unwrap();
    assert_matches_tiff_crate(temp_comp.path(), &stack_comp);

    let mut rgb_buf = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut rgb_buf).unwrap();
        for p in 0..2u8 {
            let data: Vec<u8> = (0..16 * 16)
                .flat_map(|i| [p, (i % 250) as u8, 42])
                .collect();
            tiff.new_image::<RGB8>(16, 16)
                .unwrap()
                .write_data(&data)
                .unwrap();
        }
    }
    let temp_rgb = TempFile::new("tif", &rgb_buf.into_inner());
    let stack_rgb = open_image(temp_rgb.path()).unwrap();
    assert_matches_tiff_crate(temp_rgb.path(), &stack_rgb);

    // Optional T1 head verification if fixture is present locally
    let t1_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("target/fiji-r0/inputs/t1-head.tif");
    if t1_path.is_file() {
        let t1 = open_u16_stack(&t1_path).unwrap();
        assert_eq!(
            t1.axes,
            Axes {
                channels: 1,
                slices: 129,
                frames: 1
            }
        );
        assert_eq!(t1.spacing, Some(1.5));
        assert_eq!(t1.unit.as_deref(), Some("mm"));
        assert_matches_tiff_crate(&t1_path, &t1);
    }
}

#[test]
fn multiframe_gif_decoding_preserves_frames_and_single_frame_compatibility() {
    // 1. Multi-frame RGB8 GIF (3 frames with distinct pixels)
    let mut rgb_gif = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut rgb_gif);
        enc.set_repeat(Repeat::Infinite).unwrap();
        let frames = [
            Rgba([200, 10, 20, 255]),
            Rgba([20, 210, 30, 255]),
            Rgba([30, 40, 220, 255]),
        ]
        .into_iter()
        .map(|px| Frame::new(RgbaImage::from_pixel(8, 6, px)));
        enc.encode_frames(frames).unwrap();
    }
    let temp_rgb = TempFile::new("gif", &rgb_gif);
    let stack_rgb = open_image(temp_rgb.path()).unwrap();
    assert_eq!(
        stack_rgb.axes,
        Axes {
            channels: 1,
            slices: 1,
            frames: 3
        }
    );
    assert_eq!(stack_rgb.planes().len(), 3);
    assert_ne!(
        stack_rgb.plane(0, 0, 0).unwrap(),
        stack_rgb.plane(0, 0, 1).unwrap()
    );
    assert_ne!(
        stack_rgb.plane(0, 0, 1).unwrap(),
        stack_rgb.plane(0, 0, 2).unwrap()
    );
    match stack_rgb.plane(0, 0, 0).unwrap().samples() {
        Samples::Rgb8(vals) => assert!(vals[0] > 180 && vals[1] < 40 && vals[2] < 40),
        other => panic!("expected Rgb8, got {}", other.label()),
    }
    match stack_rgb.plane(0, 0, 1).unwrap().samples() {
        Samples::Rgb8(vals) => assert!(vals[0] < 40 && vals[1] > 180 && vals[2] < 50),
        other => panic!("expected Rgb8, got {}", other.label()),
    }
    match stack_rgb.plane(0, 0, 2).unwrap().samples() {
        Samples::Rgb8(vals) => assert!(vals[0] < 50 && vals[1] < 60 && vals[2] > 180),
        other => panic!("expected Rgb8, got {}", other.label()),
    }

    // 2. Multi-frame grayscale GIF stays Gray8 across all frames
    let mut gray_gif = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut gray_gif);
        let frames = [10u8, 120, 240]
            .into_iter()
            .map(|g| Frame::new(RgbaImage::from_pixel(4, 4, Rgba([g, g, g, 255]))));
        enc.encode_frames(frames).unwrap();
    }
    let temp_gray = TempFile::new("gif", &gray_gif);
    let stack_gray = open_image(temp_gray.path()).unwrap();
    assert_eq!(stack_gray.axes.frames, 3);
    for (frame_idx, expected) in [10u8, 120, 240].into_iter().enumerate() {
        assert_eq!(
            stack_gray.plane(0, 0, frame_idx).unwrap().samples(),
            &Samples::Gray8(vec![expected; 16])
        );
    }

    // 3. Mixed GIF (frame 0 grayscale, frame 1 colored) promotes all frames consistently to Rgb8
    let mut mixed_gif = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut mixed_gif);
        let frames = [
            Frame::new(RgbaImage::from_pixel(4, 4, Rgba([80, 80, 80, 255]))),
            Frame::new(RgbaImage::from_pixel(4, 4, Rgba([250, 0, 0, 255]))),
        ];
        enc.encode_frames(frames).unwrap();
    }
    let temp_mixed = TempFile::new("gif", &mixed_gif);
    let stack_mixed = open_image(temp_mixed.path()).unwrap();
    assert_eq!(stack_mixed.axes.frames, 2);
    assert!(matches!(
        stack_mixed.plane(0, 0, 0).unwrap().samples(),
        Samples::Rgb8(_)
    ));
    assert!(matches!(
        stack_mixed.plane(0, 0, 1).unwrap().samples(),
        Samples::Rgb8(_)
    ));

    // 4. Single-frame GIF stays frames = 1 (backward-compatible)
    let mut single_gif = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut single_gif);
        enc.encode_frame(Frame::new(RgbaImage::from_pixel(
            4,
            4,
            Rgba([50, 50, 50, 255]),
        )))
        .unwrap();
    }
    let temp_single = TempFile::new("gif", &single_gif);
    let stack_single = open_image(temp_single.path()).unwrap();
    assert_eq!(
        stack_single.axes,
        Axes {
            channels: 1,
            slices: 1,
            frames: 1
        }
    );

    // 5. Animated GIF with transparent pixels composited cleanly
    let mut trans_gif = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut trans_gif);
        let mut f0 = RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 0]));
        f0.put_pixel(1, 1, Rgba([220, 40, 40, 255]));
        let f1 = RgbaImage::from_pixel(4, 4, Rgba([40, 40, 220, 255]));
        enc.encode_frames([Frame::new(f0), Frame::new(f1)]).unwrap();
    }
    let temp_trans = TempFile::new("gif", &trans_gif);
    let stack_trans = open_image(temp_trans.path()).unwrap();
    assert_eq!(stack_trans.axes.frames, 2);
    assert!(matches!(
        stack_trans.plane(0, 0, 0).unwrap().samples(),
        Samples::Rgb8(_)
    ));
    if let Samples::Rgb8(vals) = stack_trans.plane(0, 0, 0).unwrap().samples() {
        assert_eq!(&vals[0..3], &[0, 0, 0]);
        let idx = (4 + 1) * 3;
        assert!(vals[idx] > 180 && vals[idx + 1] < 60 && vals[idx + 2] < 60);
    }

    // 6. Optional gel.gif verification if fixture is present locally
    let gel_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("target/fiji-r0/inputs/gel.gif");
    if gel_path.is_file() {
        let gel = open_image(&gel_path).unwrap();
        assert_eq!(
            gel.axes,
            Axes {
                channels: 1,
                slices: 1,
                frames: 1
            }
        );
        let plane = gel.plane(0, 0, 0).unwrap();
        assert!(matches!(plane.samples(), Samples::Gray8(_)));
        let m = measure_intensity(
            plane,
            RectRoi {
                x0: 65,
                y0: 91,
                x1: 97,
                y1: 107,
            },
        )
        .unwrap();
        assert_eq!((m.count, m.sum, m.mean), (512, 73116.0, 142.8046875));
    }
}
