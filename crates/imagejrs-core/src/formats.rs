//! Additional image export/import formats, procedural scientific samples, and LUT I/O.

#![forbid(unsafe_code)]

use crate::{
    open_image,
    raster::checked_pixels,
    stack::{MAX_DECODED_BYTES, MAX_PLANES},
    Axes, ImageError, Pixel, PixelType, Plane, Samples, Stack,
};
use image::{
    codecs::{
        bmp::BmpEncoder,
        gif::{GifEncoder, Repeat},
        jpeg::JpegEncoder,
    },
    Delay, ExtendedColorType, Frame, ImageBuffer, Rgba,
};
use std::{
    f64::consts::PI,
    io::{Seek, Write},
    path::PathBuf,
};

// ============================================================================
// 1. Image Export & Import (JPEG, BMP, GIF, Text Image, Raw, Image Sequence)
// ============================================================================

/// Options for reading raw uncompressed binary pixel buffers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawOptions {
    pub pixel_type: PixelType,
    pub width: u32,
    pub height: u32,
    pub offset: usize,
    pub count: usize,
    pub gap: usize,
    pub little_endian: bool,
    pub signed_16: bool,
}

fn map_image_err(error: image::ImageError) -> ImageError {
    match error {
        image::ImageError::Unsupported(err) => ImageError::Unsupported(err.to_string()),
        image::ImageError::Limits(err) => ImageError::ResourceLimit(err.to_string()),
        other => ImageError::Corrupt(other.to_string()),
    }
}

fn expected_sample_len(kind: PixelType, pixel_count: usize) -> Result<usize, ImageError> {
    let channels = match kind {
        PixelType::Gray8 | PixelType::Gray16 | PixelType::Gray32 => 1,
        PixelType::Rgb8 | PixelType::Rgb16 => 3,
        PixelType::Rgba8 | PixelType::Rgba16 => 4,
    };
    pixel_count
        .checked_mul(channels)
        .ok_or_else(|| ImageError::ResourceLimit("sample buffer size overflow".into()))
}

fn bytes_per_pixel(kind: PixelType) -> usize {
    match kind {
        PixelType::Gray8 => 1,
        PixelType::Gray16 => 2,
        PixelType::Gray32 => 4,
        PixelType::Rgb8 => 3,
        PixelType::Rgb16 => 6,
        PixelType::Rgba8 => 4,
        PixelType::Rgba16 => 8,
    }
}

fn validate_plane(plane: &Plane) -> Result<usize, ImageError> {
    let pixel_count = checked_pixels(plane.width(), plane.height())?;
    let expected = expected_sample_len(plane.pixel_type(), pixel_count)?;
    let actual = match plane.samples() {
        Samples::Gray8(v) | Samples::Rgb8(v) | Samples::Rgba8(v) => v.len(),
        Samples::Gray16(v) | Samples::Rgb16(v) | Samples::Rgba16(v) => v.len(),
        Samples::Gray32(v) => v.len(),
    };
    if actual != expected {
        return Err(ImageError::Corrupt(
            "sample buffer length does not match plane dimensions".into(),
        ));
    }
    Ok(pixel_count)
}

fn float_bounds(slices: &[&[f32]]) -> Option<(f64, f64)> {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    let mut found = false;
    for &slice in slices {
        for &val in slice {
            if val.is_finite() {
                found = true;
                min = min.min(val);
                max = max.max(val);
            }
        }
    }
    found.then(|| (f64::from(min), f64::from(max)))
}

fn map_f32_to_u8(val: f32, bounds: Option<(f64, f64)>) -> u8 {
    if val.is_nan() {
        return 0;
    }
    if val.is_infinite() {
        return if val.is_sign_positive() { 255 } else { 0 };
    }
    match bounds {
        Some((min, max)) if max > min => {
            let norm = (f64::from(val) - min) / (max - min);
            (norm.clamp(0.0, 1.0) * 255.0).round() as u8
        }
        Some((val_const, _)) => val_const.clamp(0.0, 255.0).round() as u8,
        None => 0,
    }
}

fn f32_slice_to_u8(values: &[f32], bounds: Option<(f64, f64)>) -> Vec<u8> {
    values.iter().map(|&v| map_f32_to_u8(v, bounds)).collect()
}

fn u16_slice_to_u8(values: &[u16]) -> Vec<u8> {
    values.iter().map(|&v| (v >> 8) as u8).collect()
}

fn strip_alpha_u8(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.chunks_exact(4) {
        rgb.extend_from_slice(&px[..3]);
    }
    rgb
}

fn strip_alpha_u16_to_u8(rgba: &[u16]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.chunks_exact(4) {
        rgb.push((px[0] >> 8) as u8);
        rgb.push((px[1] >> 8) as u8);
        rgb.push((px[2] >> 8) as u8);
    }
    rgb
}

fn expand_gray_to_rgb8(gray: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(gray.len() * 3);
    for &g in gray {
        rgb.extend_from_slice(&[g, g, g]);
    }
    rgb
}

fn plane_to_8bit_luma_or_rgb(plane: &Plane) -> (ExtendedColorType, Vec<u8>) {
    match plane.samples() {
        Samples::Gray8(v) => (ExtendedColorType::L8, v.clone()),
        Samples::Gray16(v) => (ExtendedColorType::L8, u16_slice_to_u8(v)),
        Samples::Gray32(v) => {
            let bounds = float_bounds(&[v.as_slice()]);
            (ExtendedColorType::L8, f32_slice_to_u8(v, bounds))
        }
        Samples::Rgb8(v) => (ExtendedColorType::Rgb8, v.clone()),
        Samples::Rgb16(v) => (ExtendedColorType::Rgb8, u16_slice_to_u8(v)),
        Samples::Rgba8(v) => (ExtendedColorType::Rgb8, strip_alpha_u8(v)),
        Samples::Rgba16(v) => (ExtendedColorType::Rgb8, strip_alpha_u16_to_u8(v)),
    }
}

fn plane_to_rgba8_buffer(
    plane: &Plane,
    float_bounds_override: Option<(f64, f64)>,
) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let pixel_count = plane.width() as usize * plane.height() as usize;
    let mut rgba = Vec::with_capacity(pixel_count * 4);
    match plane.samples() {
        Samples::Gray8(v) => {
            for &g in v {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        Samples::Gray16(v) => {
            for &g in v {
                let g8 = (g >> 8) as u8;
                rgba.extend_from_slice(&[g8, g8, g8, 255]);
            }
        }
        Samples::Gray32(v) => {
            let bounds = float_bounds_override.or_else(|| float_bounds(&[v.as_slice()]));
            for &val in v {
                let g8 = map_f32_to_u8(val, bounds);
                rgba.extend_from_slice(&[g8, g8, g8, 255]);
            }
        }
        Samples::Rgb8(v) => {
            for px in v.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        Samples::Rgb16(v) => {
            for px in v.chunks_exact(3) {
                rgba.extend_from_slice(&[
                    (px[0] >> 8) as u8,
                    (px[1] >> 8) as u8,
                    (px[2] >> 8) as u8,
                    255,
                ]);
            }
        }
        Samples::Rgba8(v) => {
            for px in v.chunks_exact(4) {
                let alpha = if px[3] < 128 { 0 } else { 255 };
                rgba.extend_from_slice(&[px[0], px[1], px[2], alpha]);
            }
        }
        Samples::Rgba16(v) => {
            for px in v.chunks_exact(4) {
                let alpha = if (px[3] >> 8) < 128 { 0 } else { 255 };
                rgba.extend_from_slice(&[
                    (px[0] >> 8) as u8,
                    (px[1] >> 8) as u8,
                    (px[2] >> 8) as u8,
                    alpha,
                ]);
            }
        }
    }
    ImageBuffer::from_raw(plane.width(), plane.height(), rgba)
        .expect("validated plane dimensions match RGBA buffer length")
}

/// Write a single plane as a baseline JPEG image with quality clamped to `1..=100`.
pub fn write_jpeg<W: Write + Seek>(mut w: W, plane: &Plane, quality: u8) -> Result<(), ImageError> {
    validate_plane(plane)?;
    let clamped_quality = quality.clamp(1, 100);
    let (color_type, buf) = plane_to_8bit_luma_or_rgb(plane);
    JpegEncoder::new_with_quality(&mut w, clamped_quality)
        .encode(&buf, plane.width(), plane.height(), color_type)
        .map_err(map_image_err)
}

/// Write a single plane as an uncompressed BMP image (`Gray8/16/32`, `Rgb8/16`, `Rgba8/16`).
pub fn write_bmp<W: Write + Seek>(mut w: W, plane: &Plane) -> Result<(), ImageError> {
    validate_plane(plane)?;
    let (color_type, buf) = match plane.samples() {
        Samples::Gray8(v) => (ExtendedColorType::L8, v.clone()),
        Samples::Gray16(v) => (ExtendedColorType::L8, u16_slice_to_u8(v)),
        Samples::Gray32(v) => {
            let bounds = float_bounds(&[v.as_slice()]);
            (ExtendedColorType::L8, f32_slice_to_u8(v, bounds))
        }
        Samples::Rgb8(v) => (ExtendedColorType::Rgb8, v.clone()),
        Samples::Rgb16(v) => (ExtendedColorType::Rgb8, u16_slice_to_u8(v)),
        Samples::Rgba8(v) => (ExtendedColorType::Rgba8, v.clone()),
        Samples::Rgba16(v) => (ExtendedColorType::Rgba8, u16_slice_to_u8(v)),
    };
    BmpEncoder::new(&mut w)
        .encode(&buf, plane.width(), plane.height(), color_type)
        .map_err(map_image_err)
}

/// Write a single plane as a GIF image.
pub fn write_gif_plane<W: Write>(w: W, plane: &Plane) -> Result<(), ImageError> {
    validate_plane(plane)?;
    let mut encoder = GifEncoder::new(w);
    match plane.samples() {
        Samples::Rgba8(v) if v.chunks_exact(4).any(|px| px[3] < 255) => {
            let mut rgba = Vec::with_capacity(v.len());
            for px in v.chunks_exact(4) {
                let a = if px[3] < 128 { 0 } else { 255 };
                rgba.extend_from_slice(&[px[0], px[1], px[2], a]);
            }
            encoder
                .encode(
                    &rgba,
                    plane.width(),
                    plane.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(map_image_err)
        }
        Samples::Rgba16(v) if v.chunks_exact(4).any(|px| (px[3] >> 8) < 255) => {
            let mut rgba = Vec::with_capacity(v.len());
            for px in v.chunks_exact(4) {
                let a = if (px[3] >> 8) < 128 { 0 } else { 255 };
                rgba.extend_from_slice(&[
                    (px[0] >> 8) as u8,
                    (px[1] >> 8) as u8,
                    (px[2] >> 8) as u8,
                    a,
                ]);
            }
            encoder
                .encode(
                    &rgba,
                    plane.width(),
                    plane.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(map_image_err)
        }
        _ => {
            let (color, buf) = plane_to_8bit_luma_or_rgb(plane);
            let rgb = match color {
                ExtendedColorType::L8 => expand_gray_to_rgb8(&buf),
                ExtendedColorType::Rgb8 => buf,
                _ => unreachable!("plane_to_8bit_luma_or_rgb only returns L8 or Rgb8"),
            };
            encoder
                .encode(&rgb, plane.width(), plane.height(), ExtendedColorType::Rgb8)
                .map_err(map_image_err)
        }
    }
}

/// Write an entire stack as an animated GIF (`fps == 0` defaults to `10` fps).
pub fn write_gif_stack<W: Write>(w: W, stack: &Stack, fps: u16) -> Result<(), ImageError> {
    let planes = stack.planes();
    let Some(first) = planes.first() else {
        return Err(ImageError::Unsupported("stack cannot be empty".into()));
    };
    validate_plane(first)?;
    let (width, height) = (first.width(), first.height());
    for plane in &planes[1..] {
        validate_plane(plane)?;
        if (plane.width(), plane.height()) != (width, height) {
            return Err(ImageError::Unsupported(
                "stack planes have different dimensions".into(),
            ));
        }
    }

    let float_slices: Vec<&[f32]> = planes
        .iter()
        .filter_map(|p| match p.samples() {
            Samples::Gray32(v) => Some(v.as_slice()),
            _ => None,
        })
        .collect();
    let global_float_bounds = if float_slices.is_empty() {
        None
    } else {
        float_bounds(&float_slices)
    };

    let eff_fps = if fps == 0 { 10 } else { fps };
    let delay = Delay::from_numer_denom_ms(1000, u32::from(eff_fps));

    let mut encoder = GifEncoder::new(w);
    if planes.len() > 1 {
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(map_image_err)?;
    }

    for plane in planes {
        let rgba_buf = plane_to_rgba8_buffer(plane, global_float_bounds);
        encoder
            .encode_frame(Frame::from_parts(rgba_buf, 0, 0, delay))
            .map_err(map_image_err)?;
    }
    Ok(())
}

/// Write a plane as ImageJ tab-delimited text rows.
pub fn write_text_image<W: Write>(mut w: W, plane: &Plane) -> Result<(), ImageError> {
    validate_plane(plane)?;
    let width = plane.width() as usize;
    let height = plane.height() as usize;
    let map_io = |e: std::io::Error| ImageError::Corrupt(e.to_string());

    for y in 0..height {
        let row_start = y * width;
        for x in 0..width {
            if x > 0 {
                w.write_all(b"\t").map_err(map_io)?;
            }
            let idx = row_start + x;
            match plane.samples() {
                Samples::Gray8(v) => write!(w, "{}", v[idx]).map_err(map_io)?,
                Samples::Gray16(v) => write!(w, "{}", v[idx]).map_err(map_io)?,
                Samples::Gray32(v) => write!(w, "{}", v[idx]).map_err(map_io)?,
                Samples::Rgb8(_) | Samples::Rgb16(_) | Samples::Rgba8(_) | Samples::Rgba16(_) => {
                    let val = match plane.samples().at(idx) {
                        Pixel::Rgb([r, g, b]) => (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0,
                        Pixel::Rgb16([r, g, b]) => {
                            (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0
                        }
                        Pixel::Rgba8([r, g, b, _]) => {
                            (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0
                        }
                        Pixel::Rgba16([r, g, b, _]) => {
                            (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0
                        }
                        _ => unreachable!(),
                    };
                    write!(w, "{val}").map_err(map_io)?;
                }
            }
        }
        w.write_all(b"\n").map_err(map_io)?;
    }
    Ok(())
}

/// Read an ImageJ tab-delimited (or whitespace-delimited) text image into a `Gray32` plane.
pub fn read_text_image(text: &str) -> Result<Plane, ImageError> {
    let trimmed = text.trim_end_matches(['\r', '\n']);
    if trimmed.trim().is_empty() {
        return Err(ImageError::Corrupt("text image is empty".into()));
    }

    let uses_tabs = trimmed.contains('\t');
    let mut expected_cols: Option<usize> = None;
    let mut rows = 0usize;
    let mut values = Vec::new();

    for (row_idx, raw_line) in trimmed.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let mut row_cols = 0usize;
        if uses_tabs {
            for cell in line.split('\t') {
                let token = cell.trim();
                let parsed = token.parse::<f32>().map_err(|_| {
                    ImageError::Corrupt(format!(
                        "invalid numeric token in text image at row {}",
                        row_idx + 1
                    ))
                })?;
                values.push(parsed);
                row_cols += 1;
            }
        } else {
            for token in line.split_whitespace() {
                let parsed = token.parse::<f32>().map_err(|_| {
                    ImageError::Corrupt(format!(
                        "invalid numeric token in text image at row {}",
                        row_idx + 1
                    ))
                })?;
                values.push(parsed);
                row_cols += 1;
            }
        }

        if row_cols == 0 {
            return Err(ImageError::Corrupt(format!(
                "empty row {} in text image",
                row_idx + 1
            )));
        }
        match expected_cols {
            None => expected_cols = Some(row_cols),
            Some(cols) if cols != row_cols => {
                return Err(ImageError::Corrupt(format!(
                    "ragged text image: row {} has {row_cols} columns, expected {cols}",
                    row_idx + 1
                )));
            }
            Some(_) => {}
        }
        rows += 1;
    }

    let cols = expected_cols.ok_or_else(|| ImageError::Corrupt("text image has no rows".into()))?;
    let width = u32::try_from(cols)
        .map_err(|_| ImageError::ResourceLimit("text image width exceeds u32".into()))?;
    let height = u32::try_from(rows)
        .map_err(|_| ImageError::ResourceLimit("text image height exceeds u32".into()))?;
    checked_pixels(width, height)?;
    Plane::from_samples(width, height, Samples::Gray32(values))
}

/// Decode raw uncompressed binary pixel buffers according to `opts`.
pub fn read_raw(bytes: &[u8], opts: &RawOptions) -> Result<Stack, ImageError> {
    let pixel_count = checked_pixels(opts.width, opts.height)?;
    if opts.count == 0 {
        return Err(ImageError::Unsupported(
            "raw image count must be at least 1".into(),
        ));
    }
    if opts.count > MAX_PLANES {
        return Err(ImageError::ResourceLimit(
            "raw image plane count exceeds stack limit".into(),
        ));
    }
    let plane_bytes = pixel_count
        .checked_mul(bytes_per_pixel(opts.pixel_type))
        .ok_or_else(|| ImageError::ResourceLimit("raw plane byte size overflow".into()))?;
    let total_decoded = (plane_bytes as u64)
        .checked_mul(opts.count as u64)
        .ok_or_else(|| ImageError::ResourceLimit("raw stack byte size overflow".into()))?;
    if total_decoded > MAX_DECODED_BYTES {
        return Err(ImageError::ResourceLimit(
            "decoded raw stack exceeds memory limit".into(),
        ));
    }

    let read_u16 = |chunk: [u8; 2]| -> u16 {
        let val = if opts.little_endian {
            u16::from_le_bytes(chunk)
        } else {
            u16::from_be_bytes(chunk)
        };
        if opts.signed_16 {
            val ^ 0x8000
        } else {
            val
        }
    };
    let read_f32 = |chunk: [u8; 4]| -> f32 {
        if opts.little_endian {
            f32::from_le_bytes(chunk)
        } else {
            f32::from_be_bytes(chunk)
        }
    };

    let mut planes = Vec::with_capacity(opts.count);
    let mut pos = opts.offset;
    for idx in 0..opts.count {
        let end = pos
            .checked_add(plane_bytes)
            .ok_or_else(|| ImageError::Corrupt("raw buffer offset overflow".into()))?;
        if end > bytes.len() {
            return Err(ImageError::Corrupt(format!(
                "raw buffer too short for plane {} (need {end} bytes, have {})",
                idx + 1,
                bytes.len()
            )));
        }
        let slice = &bytes[pos..end];
        let samples = match opts.pixel_type {
            PixelType::Gray8 => Samples::Gray8(slice.to_vec()),
            PixelType::Rgb8 => Samples::Rgb8(slice.to_vec()),
            PixelType::Rgba8 => Samples::Rgba8(slice.to_vec()),
            PixelType::Gray16 => Samples::Gray16(
                slice
                    .chunks_exact(2)
                    .map(|c| read_u16([c[0], c[1]]))
                    .collect(),
            ),
            PixelType::Rgb16 => Samples::Rgb16(
                slice
                    .chunks_exact(2)
                    .map(|c| read_u16([c[0], c[1]]))
                    .collect(),
            ),
            PixelType::Rgba16 => Samples::Rgba16(
                slice
                    .chunks_exact(2)
                    .map(|c| read_u16([c[0], c[1]]))
                    .collect(),
            ),
            PixelType::Gray32 => Samples::Gray32(
                slice
                    .chunks_exact(4)
                    .map(|c| read_f32([c[0], c[1], c[2], c[3]]))
                    .collect(),
            ),
        };
        planes.push(Plane::from_samples(opts.width, opts.height, samples)?);
        if idx + 1 < opts.count {
            pos = end
                .checked_add(opts.gap)
                .ok_or_else(|| ImageError::Corrupt("raw buffer gap overflow".into()))?;
        }
    }

    Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices: opts.count,
            frames: 1,
        },
    )
}

/// Write all stack planes as raw big-endian uncompressed binary pixels (ImageJ default order).
pub fn write_raw<W: Write>(mut w: W, stack: &Stack) -> Result<(), ImageError> {
    let planes = stack.planes();
    let Some(first) = planes.first() else {
        return Err(ImageError::Unsupported("stack cannot be empty".into()));
    };
    validate_plane(first)?;
    let dims = (first.width(), first.height());
    let kind = first.pixel_type();
    let map_io = |e: std::io::Error| ImageError::Corrupt(e.to_string());

    let mut scratch = Vec::new();
    for plane in planes {
        validate_plane(plane)?;
        if (plane.width(), plane.height()) != dims || plane.pixel_type() != kind {
            return Err(ImageError::Unsupported(
                "raw stack planes must have uniform dimensions and pixel type".into(),
            ));
        }
        match plane.samples() {
            Samples::Gray8(v) | Samples::Rgb8(v) | Samples::Rgba8(v) => {
                w.write_all(v).map_err(map_io)?;
            }
            Samples::Gray16(v) | Samples::Rgb16(v) | Samples::Rgba16(v) => {
                scratch.clear();
                scratch.reserve(v.len() * 2);
                for &sample in v {
                    scratch.extend_from_slice(&sample.to_be_bytes());
                }
                w.write_all(&scratch).map_err(map_io)?;
            }
            Samples::Gray32(v) => {
                scratch.clear();
                scratch.reserve(v.len() * 4);
                for &sample in v {
                    scratch.extend_from_slice(&sample.to_be_bytes());
                }
                w.write_all(&scratch).map_err(map_io)?;
            }
        }
    }
    Ok(())
}

/// Open an ordered sequence of image files and pack them into a Z-stack.
pub fn read_image_sequence(paths: &[PathBuf]) -> Result<Stack, ImageError> {
    if paths.is_empty() {
        return Err(ImageError::Unsupported(
            "image sequence path list cannot be empty".into(),
        ));
    }

    let mut planes = Vec::with_capacity(paths.len());
    let mut expected_dims: Option<(u32, u32)> = None;
    let mut expected_kind: Option<PixelType> = None;
    let mut total_bytes: u64 = 0;

    for path in paths {
        let stack = open_image(path)?;
        for plane in stack.planes() {
            let pixel_count = validate_plane(plane)?;
            let dims = (plane.width(), plane.height());
            let kind = plane.pixel_type();
            if let Some(exp_dims) = expected_dims {
                if dims != exp_dims {
                    return Err(ImageError::Unsupported(
                        "image sequence dimensions do not match".into(),
                    ));
                }
            } else {
                expected_dims = Some(dims);
            }
            if let Some(exp_kind) = expected_kind {
                if kind != exp_kind {
                    return Err(ImageError::Unsupported(
                        "image sequence pixel types do not match".into(),
                    ));
                }
            } else {
                expected_kind = Some(kind);
            }

            if planes.len() >= MAX_PLANES {
                return Err(ImageError::ResourceLimit(
                    "image sequence exceeds maximum plane limit".into(),
                ));
            }
            let plane_bytes = pixel_count as u64 * bytes_per_pixel(kind) as u64;
            total_bytes = total_bytes.saturating_add(plane_bytes);
            if total_bytes > MAX_DECODED_BYTES {
                return Err(ImageError::ResourceLimit(
                    "image sequence exceeds memory limit".into(),
                ));
            }
            planes.push(plane.clone());
        }
    }

    let slice_count = planes.len();
    Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices: slice_count,
            frames: 1,
        },
    )
}

// ============================================================================
// 2. Scientific Sample Generators (`Open Samples >`)
// ============================================================================

/// Built-in deterministic procedural scientific sample images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleKind {
    Blobs,
    FluorescentCells,
    ConfocalSeries,
    M51Galaxy,
    GelLanes,
    HeLaHyperstack,
    Ramp,
    ColorWheel,
    TestChart,
    Mandelbrot,
}

impl SampleKind {
    pub const ALL: &[SampleKind] = &[
        Self::Blobs,
        Self::FluorescentCells,
        Self::ConfocalSeries,
        Self::M51Galaxy,
        Self::GelLanes,
        Self::HeLaHyperstack,
        Self::Ramp,
        Self::ColorWheel,
        Self::TestChart,
        Self::Mandelbrot,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Blobs => "Blobs (25K)",
            Self::FluorescentCells => "Fluorescent Cells",
            Self::ConfocalSeries => "Confocal Series (256x256x16)",
            Self::M51Galaxy => "M51 Galaxy (16-bit)",
            Self::GelLanes => "Gel Lanes",
            Self::HeLaHyperstack => "HeLa Cells Hyperstack",
            Self::Ramp => "Ramp",
            Self::ColorWheel => "Color Wheel",
            Self::TestChart => "Test Chart",
            Self::Mandelbrot => "Mandelbrot Set",
        }
    }
}

struct Rng64(u64);

impl Rng64 {
    fn next_u32(&mut self) -> u32 {
        // Deterministic SplitMix64 step
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) as u32
    }

    fn next_f64(&mut self) -> f64 {
        f64::from(self.next_u32() >> 8) / f64::from(1u32 << 24)
    }

    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }
}

/// Generate a deterministic scientific test sample image or stack.
pub fn generate_sample(kind: SampleKind) -> (String, Stack) {
    let stack = match kind {
        SampleKind::Blobs => sample_blobs(),
        SampleKind::FluorescentCells => sample_fluorescent_cells(),
        SampleKind::ConfocalSeries => sample_confocal_series(),
        SampleKind::M51Galaxy => sample_m51_galaxy(),
        SampleKind::GelLanes => sample_gel_lanes(),
        SampleKind::HeLaHyperstack => sample_hela_hyperstack(),
        SampleKind::Ramp => sample_ramp(),
        SampleKind::ColorWheel => sample_color_wheel(),
        SampleKind::TestChart => sample_test_chart(),
        SampleKind::Mandelbrot => sample_mandelbrot(),
    };
    (kind.label().to_string(), stack)
}

fn sample_blobs() -> Stack {
    let (w, h) = (256u32, 256u32);
    let mut rng = Rng64(0xB10B_5250_0001);
    let mut blobs = Vec::with_capacity(30);
    for _ in 0..30 {
        let cx = rng.range_f64(22.0, 234.0);
        let cy = rng.range_f64(22.0, 234.0);
        let rx = rng.range_f64(6.0, 16.0);
        let ry = rx * rng.range_f64(0.75, 1.3);
        let amp = rng.range_f64(145.0, 235.0);
        blobs.push((cx, cy, rx, ry, amp));
    }

    let mut data = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut val = 24.0 + 4.0 * ((f64::from(x) * 0.04).sin() + (f64::from(y) * 0.04).cos());
            for &(cx, cy, rx, ry, amp) in &blobs {
                let dx = (f64::from(x) - cx) / rx;
                let dy = (f64::from(y) - cy) / ry;
                let r2 = dx * dx + dy * dy;
                if r2 < 6.0 {
                    val += amp * (-1.4 * r2 * r2.min(2.0) * 0.35 - 0.55 * r2).exp();
                }
            }
            let noise = (rng.next_f64() - 0.5) * 8.0;
            data[(y * w + x) as usize] = (val + noise).round().clamp(0.0, 255.0) as u8;
        }
    }
    Stack::from_plane(Plane::from_samples(w, h, Samples::Gray8(data)).expect("valid blobs plane"))
}

fn sample_fluorescent_cells() -> Stack {
    let (w, h) = (256u32, 256u32);
    let mut rng = Rng64(0xCE11_F100_0002);
    let centers: [(f64, f64, f64, f64, f64); 5] = [
        (68.0, 72.0, 22.0, 16.0, 0.3),
        (178.0, 66.0, 20.0, 24.0, -0.4),
        (124.0, 140.0, 25.0, 18.0, 0.7),
        (64.0, 198.0, 19.0, 21.0, -0.2),
        (194.0, 192.0, 23.0, 17.0, 0.5),
    ];
    let mut puncta = Vec::with_capacity(45);
    for &(cx, cy, ..) in &centers {
        for _ in 0..9 {
            let ang = rng.range_f64(0.0, 2.0 * PI);
            let rad = rng.range_f64(14.0, 34.0);
            puncta.push((
                cx + rad * ang.cos(),
                cy + rad * ang.sin(),
                rng.range_f64(2.2, 4.2),
                rng.range_f64(140.0, 240.0),
            ));
        }
    }

    let mut rgb = vec![0u8; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            let fx = f64::from(x);
            let fy = f64::from(y);
            let mut r = 8.0;
            let mut g = 10.0;
            let mut b = 12.0;

            for &(cx, cy, rx, ry, theta) in &centers {
                let dx = fx - cx;
                let dy = fy - cy;
                let ct = theta.cos();
                let st = theta.sin();
                let u = dx * ct + dy * st;
                let v = -dx * st + dy * ct;
                let nuc_d2 = (u / rx).powi(2) + (v / ry).powi(2);
                let cyto_d2 = (u / (rx * 2.15)).powi(2) + (v / (ry * 2.15)).powi(2);

                if nuc_d2 < 3.5 {
                    b += 225.0 * (-nuc_d2 * nuc_d2 * 0.85).exp();
                }
                if cyto_d2 < 3.5 {
                    let ring = (1.0 - (-nuc_d2 * 1.4).exp()) * (-cyto_d2 * 1.1).exp();
                    let filament = 0.7 + 0.3 * ((u * 0.45 + v * 0.25).sin()).abs();
                    g += 185.0 * ring * filament;
                }
            }

            for &(px, py, pr, amp) in &puncta {
                let d2 = ((fx - px) / pr).powi(2) + ((fy - py) / pr).powi(2);
                if d2 < 4.5 {
                    r += amp * (-1.3 * d2).exp();
                }
            }

            let idx = ((y * w + x) * 3) as usize;
            rgb[idx] = (r + rng.range_f64(-4.0, 4.0)).round().clamp(0.0, 255.0) as u8;
            rgb[idx + 1] = (g + rng.range_f64(-4.0, 4.0)).round().clamp(0.0, 255.0) as u8;
            rgb[idx + 2] = (b + rng.range_f64(-4.0, 4.0)).round().clamp(0.0, 255.0) as u8;
        }
    }
    Stack::from_plane(Plane::from_samples(w, h, Samples::Rgb8(rgb)).expect("valid cells plane"))
}

fn sample_confocal_series() -> Stack {
    let (w, h, slices) = (256u32, 256u32, 16usize);
    let mut rng = Rng64(0xC0AF_0CA1_0003);
    let mut spheres = Vec::with_capacity(28);
    for _ in 0..28 {
        spheres.push((
            rng.range_f64(24.0, 232.0),
            rng.range_f64(24.0, 232.0),
            rng.range_f64(1.5, 13.5),
            rng.range_f64(8.0, 20.0),
            rng.range_f64(1.4, 2.8),
            rng.range_f64(140.0, 235.0),
        ));
    }

    let mut planes = Vec::with_capacity(slices);
    for z in 0..slices {
        let fz = z as f64;
        let mut data = vec![0u8; (w * h) as usize];
        for y in 0..h {
            let fy = f64::from(y);
            for x in 0..w {
                let fx = f64::from(x);
                let mut val = 14.0;
                for &(cx, cy, cz, rxy, rz, amp) in &spheres {
                    let dz = (fz - cz) / rz;
                    if dz.abs() > 2.8 {
                        continue;
                    }
                    let d2 = ((fx - cx) / rxy).powi(2) + ((fy - cy) / rxy).powi(2) + dz * dz;
                    if d2 < 4.5 {
                        val += amp * (-1.15 * d2).exp();
                    }
                }
                let noise = (rng.next_f64() - 0.5) * 6.0;
                data[(y * w + x) as usize] = (val + noise).round().clamp(0.0, 255.0) as u8;
            }
        }
        planes.push(
            Plane::from_samples(w, h, Samples::Gray8(data)).expect("valid confocal slice plane"),
        );
    }

    let mut stack = Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices,
            frames: 1,
        },
    )
    .expect("valid confocal stack");
    stack.spacing = Some(0.5);
    stack.unit = Some("um".into());
    stack
}

fn sample_m51_galaxy() -> Stack {
    let (w, h) = (256u32, 256u32);
    let mut rng = Rng64(0x0051_6A1A_0004);
    let mut stars = Vec::with_capacity(60);
    for _ in 0..60 {
        stars.push((
            rng.range_f64(4.0, 252.0),
            rng.range_f64(4.0, 252.0),
            rng.range_f64(0.8, 1.8),
            rng.range_f64(8_000.0, 58_000.0),
        ));
    }

    let mut data = vec![0u16; (w * h) as usize];
    for y in 0..h {
        let fy = f64::from(y);
        for x in 0..w {
            let fx = f64::from(x);
            let dx = fx - 122.0;
            let dy = fy - 134.0;
            let r = (dx * dx + dy * dy).sqrt().max(0.5);
            let theta = dy.atan2(dx);

            // Core bulge + exponential disk + 2 logarithmic spiral arms
            let core = 52_000.0 * (-r / 12.0).exp();
            let disk = 14_000.0 * (-r / 55.0).exp();
            let spiral_phase = 2.0 * (theta - 2.4 * (r / 10.0).max(1.0).ln());
            let arm_mod = 0.5 + 0.5 * spiral_phase.cos();
            let arms = 18_000.0 * arm_mod.powf(2.4) * (-r / 68.0).exp() * (1.0 - (-r / 8.0).exp());

            // Companion galaxy NGC 5195
            let cdx = fx - 178.0;
            let cdy = fy - 62.0;
            let cr = (cdx * cdx + cdy * cdy).sqrt();
            let companion = 32_000.0 * (-cr / 14.0).exp();

            let mut val = 350.0 + core + disk + arms + companion;
            for &(sx, sy, sr, samp) in &stars {
                let d2 = ((fx - sx) / sr).powi(2) + ((fy - sy) / sr).powi(2);
                if d2 < 8.0 {
                    val += samp * (-d2).exp();
                }
            }
            let noise = (rng.next_f64() - 0.5) * 180.0;
            data[(y * w + x) as usize] = (val + noise).round().clamp(0.0, 65_535.0) as u16;
        }
    }

    Stack::from_plane(
        Plane::from_samples(w, h, Samples::Gray16(data)).expect("valid M51 galaxy plane"),
    )
}

fn sample_gel_lanes() -> Stack {
    let (w, h) = (256u32, 256u32);
    let mut rng = Rng64(0x6E11_1A4E_0005);
    let lane_centers = [32.0, 68.0, 104.0, 140.0, 176.0, 212.0];
    let lane_bands: [&[(f64, f64, f64)]; 6] = [
        // Ladder lane
        &[
            (32.0, 3.0, 195.0),
            (58.0, 3.0, 200.0),
            (88.0, 3.2, 215.0),
            (120.0, 3.5, 220.0),
            (158.0, 3.5, 210.0),
            (196.0, 4.0, 200.0),
            (226.0, 4.5, 185.0),
        ],
        // Sample 1
        &[(58.0, 3.8, 175.0), (120.0, 4.2, 210.0), (196.0, 4.5, 140.0)],
        // Sample 2
        &[(58.0, 3.8, 110.0), (140.0, 4.0, 225.0), (196.0, 4.5, 195.0)],
        // Sample 3
        &[(88.0, 3.8, 220.0), (120.0, 4.2, 165.0), (226.0, 5.0, 170.0)],
        // Sample 4
        &[(58.0, 3.8, 215.0), (158.0, 4.0, 190.0), (196.0, 4.8, 210.0)],
        // Sample 5
        &[(88.0, 4.0, 145.0), (140.0, 4.2, 180.0), (226.0, 5.0, 220.0)],
    ];

    let mut data = vec![0u8; (w * h) as usize];
    for y in 0..h {
        let fy = f64::from(y);
        for x in 0..w {
            let fx = f64::from(x);
            let mut val = 22.0 + 3.0 * (fy / 256.0);
            for (&cx, &bands) in lane_centers.iter().zip(lane_bands.iter()) {
                let dx = fx - cx;
                if dx.abs() > 14.0 {
                    continue;
                }
                let lane_profile = (1.0 - (dx / 12.0).powi(4)).max(0.0);
                let smile = 0.015 * dx * dx;
                for &(by, sigma, amp) in bands {
                    let dy = (fy - (by + smile)) / sigma;
                    if dy.abs() < 4.0 {
                        val += amp * lane_profile * (-0.5 * dy * dy).exp();
                    }
                }
            }
            let noise = (rng.next_f64() - 0.5) * 6.0;
            data[(y * w + x) as usize] = (val + noise).round().clamp(0.0, 255.0) as u8;
        }
    }
    Stack::from_plane(Plane::from_samples(w, h, Samples::Gray8(data)).expect("valid gel plane"))
}

fn sample_hela_hyperstack() -> Stack {
    let (w, h) = (128u32, 128u32);
    let (channels, slices, frames) = (3usize, 4usize, 1usize);
    let cells = [
        (38.0, 40.0, 1.5, 13.0, 10.0),
        (90.0, 46.0, 2.0, 14.0, 11.0),
        (64.0, 92.0, 1.8, 12.0, 15.0),
    ];

    let mut planes = Vec::with_capacity(channels * slices * frames);
    for _t in 0..frames {
        for z in 0..slices {
            let fz = z as f64;
            for c in 0..channels {
                let mut rng = Rng64(0x4E1A_0006 + (z as u64) * 17 + (c as u64) * 101);
                let mut data = vec![0u16; (w * h) as usize];
                for y in 0..h {
                    let fy = f64::from(y);
                    for x in 0..w {
                        let fx = f64::from(x);
                        let mut val = 220.0;
                        for &(cx, cy, cz, rx, ry) in &cells {
                            let dz = (fz - cz) / 1.4;
                            let z_att = (-0.5 * dz * dz).exp();
                            let d2 = ((fx - cx) / rx).powi(2) + ((fy - cy) / ry).powi(2);
                            match c {
                                // C0: Nuclei
                                0 => {
                                    if d2 < 3.0 {
                                        val += 42_000.0 * z_att * (-d2 * d2 * 0.9).exp();
                                    }
                                }
                                // C1: Actin cytoskeleton / cell body
                                1 => {
                                    let cd2 = ((fx - cx) / (rx * 2.1)).powi(2)
                                        + ((fy - cy) / (ry * 2.1)).powi(2);
                                    if cd2 < 3.0 {
                                        let fiber = 0.65
                                            + 0.35
                                                * ((fx * 0.35 + fy * 0.25 + fz * 0.4).sin()).abs();
                                        val += 28_000.0
                                            * z_att
                                            * fiber
                                            * (1.0 - (-d2 * 1.2).exp())
                                            * (-cd2 * 0.9).exp();
                                    }
                                }
                                // C2: Perinuclear Golgi / puncta
                                _ => {
                                    let gx = cx + rx * 0.85;
                                    let gy = cy - ry * 0.45;
                                    let gd2 = ((fx - gx) / 5.5).powi(2) + ((fy - gy) / 4.5).powi(2);
                                    if gd2 < 4.5 {
                                        val += 38_000.0 * z_att * (-gd2).exp();
                                    }
                                }
                            }
                        }
                        let noise = (rng.next_f64() - 0.5) * 160.0;
                        data[(y * w + x) as usize] =
                            (val + noise).round().clamp(0.0, 65_535.0) as u16;
                    }
                }
                planes.push(
                    Plane::from_samples(w, h, Samples::Gray16(data))
                        .expect("valid HeLa hyperstack plane"),
                );
            }
        }
    }

    let mut stack = Stack::from_planes(
        planes,
        Axes {
            channels,
            slices,
            frames,
        },
    )
    .expect("valid HeLa hyperstack");
    stack.spacing = Some(0.35);
    stack.unit = Some("um".into());
    stack
}

fn sample_ramp() -> Stack {
    let (w, h) = (256u32, 256u32);
    let mut data = Vec::with_capacity((w * h) as usize);
    for _y in 0..h {
        for x in 0..w {
            data.push(x as u8);
        }
    }
    Stack::from_plane(Plane::from_samples(w, h, Samples::Gray8(data)).expect("valid ramp plane"))
}

fn sample_color_wheel() -> Stack {
    let (w, h) = (256u32, 256u32);
    let cx = 127.5;
    let cy = 127.5;
    let radius = 116.0;
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let dx = f64::from(x) - cx;
            let dy = f64::from(y) - cy;
            let r = (dx * dx + dy * dy).sqrt();
            if r <= radius {
                let mut hue = dy.atan2(dx) / (2.0 * PI);
                if hue < 0.0 {
                    hue += 1.0;
                }
                let sat = (r / radius).clamp(0.0, 1.0);
                let [rr, gg, bb] = hsv_to_rgb(hue, sat, 1.0);
                rgb.extend_from_slice(&[rr, gg, bb]);
            } else {
                rgb.extend_from_slice(&[18, 18, 22]);
            }
        }
    }
    Stack::from_plane(
        Plane::from_samples(w, h, Samples::Rgb8(rgb)).expect("valid color wheel plane"),
    )
}

fn sample_test_chart() -> Stack {
    let (w, h) = (256u32, 256u32);
    let mut data = vec![128u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            // Border & crosshair
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 || x == 128 || y == 128 {
                data[idx] = 255;
                continue;
            }
            // Top-left: grayscale 8-step wedge
            if (12..116).contains(&x) && (12..44).contains(&y) {
                let step = ((x - 12) * 8) / 104;
                data[idx] = ((step * 255) / 7) as u8;
            // Top-right: vertical frequency bars
            } else if (140..244).contains(&x) && (12..116).contains(&y) {
                let period = match (y - 12) / 26 {
                    0 => 2,
                    1 => 4,
                    2 => 8,
                    _ => 16,
                };
                data[idx] = if ((x - 140) / period) % 2 == 0 {
                    240
                } else {
                    16
                };
            // Bottom-left: checkerboard
            } else if (12..116).contains(&x) && (140..244).contains(&y) {
                let cx = (x - 12) / 13;
                let cy = (y - 140) / 13;
                data[idx] = if (cx + cy) % 2 == 0 { 230 } else { 25 };
            // Bottom-right: concentric sine rings
            } else if (140..244).contains(&x) && (140..244).contains(&y) {
                let dx = f64::from(x) - 192.0;
                let dy = f64::from(y) - 192.0;
                let r = (dx * dx + dy * dy).sqrt();
                data[idx] = (127.5 + 115.0 * (r * 0.45).cos()).round() as u8;
            // Center: Siemens-like angular wedge
            } else {
                let dx = f64::from(x) - 128.0;
                let dy = f64::from(y) - 128.0;
                let r = (dx * dx + dy * dy).sqrt();
                if (12.0..=52.0).contains(&r) {
                    let ang = dy.atan2(dx);
                    data[idx] = if (ang * 12.0).sin() >= 0.0 { 245 } else { 15 };
                }
            }
        }
    }
    Stack::from_plane(
        Plane::from_samples(w, h, Samples::Gray8(data)).expect("valid test chart plane"),
    )
}

fn sample_mandelbrot() -> Stack {
    let (w, h) = (256u32, 256u32);
    const MAX_ITER: u32 = 128;
    let mut data = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let ci = -1.4 + 2.8 * (f64::from(y) / f64::from(h - 1));
        for x in 0..w {
            let cr = -2.1 + 2.8 * (f64::from(x) / f64::from(w - 1));
            let mut zr = 0.0f64;
            let mut zi = 0.0f64;
            let mut iter = 0u32;
            while zr * zr + zi * zi <= 4.0 && iter < MAX_ITER {
                let nr = zr * zr - zi * zi + cr;
                zi = 2.0 * zr * zi + ci;
                zr = nr;
                iter += 1;
            }
            let val = if iter == MAX_ITER {
                0
            } else {
                let mag2 = (zr * zr + zi * zi).max(1.0);
                let smooth = f64::from(iter) + 1.0 - mag2.sqrt().ln().ln() / 2.0f64.ln();
                ((smooth / f64::from(MAX_ITER)) * 255.0)
                    .round()
                    .clamp(1.0, 255.0) as u8
            };
            data.push(val);
        }
    }
    Stack::from_plane(
        Plane::from_samples(w, h, Samples::Gray8(data)).expect("valid Mandelbrot plane"),
    )
}

// ============================================================================
// 3. 26 Scientific LUTs & `.lut` I/O
// ============================================================================

/// Identifier for built-in 256-entry scientific Lookup Tables (LUTs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LutId {
    Grays,
    Invert,
    Fire,
    Red,
    Green,
    Blue,
    Cyan,
    Magenta,
    Yellow,
    Ice,
    Spectrum,
    Rgb332,
    RedGreen,
    CyanHot,
    MagentaHot,
    OrangeHot,
    YellowHot,
    HiLo,
    Physics,
    Thermal,
    Viridis,
    Magma,
    Inferno,
    Plasma,
    Turbo,
    Glasbey,
}

impl LutId {
    pub const ALL: &[LutId] = &[
        Self::Grays,
        Self::Invert,
        Self::Fire,
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::Cyan,
        Self::Magenta,
        Self::Yellow,
        Self::Ice,
        Self::Spectrum,
        Self::Rgb332,
        Self::RedGreen,
        Self::CyanHot,
        Self::MagentaHot,
        Self::OrangeHot,
        Self::YellowHot,
        Self::HiLo,
        Self::Physics,
        Self::Thermal,
        Self::Viridis,
        Self::Magma,
        Self::Inferno,
        Self::Plasma,
        Self::Turbo,
        Self::Glasbey,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Grays => "Grays",
            Self::Invert => "Invert",
            Self::Fire => "Fire",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Cyan => "Cyan",
            Self::Magenta => "Magenta",
            Self::Yellow => "Yellow",
            Self::Ice => "Ice",
            Self::Spectrum => "Spectrum",
            Self::Rgb332 => "RGB 3-3-2",
            Self::RedGreen => "Red/Green",
            Self::CyanHot => "Cyan Hot",
            Self::MagentaHot => "Magenta Hot",
            Self::OrangeHot => "Orange Hot",
            Self::YellowHot => "Yellow Hot",
            Self::HiLo => "HiLo",
            Self::Physics => "Physics",
            Self::Thermal => "Thermal",
            Self::Viridis => "Viridis",
            Self::Magma => "Magma",
            Self::Inferno => "Inferno",
            Self::Plasma => "Plasma",
            Self::Turbo => "Turbo",
            Self::Glasbey => "Glasbey",
        }
    }
}

/// Return the 256-entry RGB lookup table for `id`.
pub fn lut_table(id: LutId) -> [[u8; 3]; 256] {
    match id {
        LutId::Grays => std::array::from_fn(|i| [i as u8, i as u8, i as u8]),
        LutId::Invert => std::array::from_fn(|i| [(255 - i) as u8; 3]),
        LutId::Fire => FIRE_LUT,
        LutId::Red => std::array::from_fn(|i| [i as u8, 0, 0]),
        LutId::Green => std::array::from_fn(|i| [0, i as u8, 0]),
        LutId::Blue => std::array::from_fn(|i| [0, 0, i as u8]),
        LutId::Cyan => std::array::from_fn(|i| [0, i as u8, i as u8]),
        LutId::Magenta => std::array::from_fn(|i| [i as u8, 0, i as u8]),
        LutId::Yellow => std::array::from_fn(|i| [i as u8, i as u8, 0]),
        LutId::Ice => interpolate_stops(&[
            (0.0, [0, 0, 0]),
            (0.25, [0, 32, 160]),
            (0.50, [0, 128, 255]),
            (0.75, [96, 224, 255]),
            (1.0, [255, 255, 255]),
        ]),
        LutId::Spectrum => std::array::from_fn(|i| hsv_to_rgb(i as f64 / 255.0, 1.0, 1.0)),
        LutId::Rgb332 => std::array::from_fn(|i| {
            let r = (((i >> 5) & 0x07) * 255 + 3) / 7;
            let g = (((i >> 2) & 0x07) * 255 + 3) / 7;
            let b = ((i & 0x03) * 255 + 1) / 3;
            [r as u8, g as u8, b as u8]
        }),
        LutId::RedGreen => std::array::from_fn(|i| {
            if i < 128 {
                [(i * 2) as u8, 0, 0]
            } else {
                [0, ((i - 128) * 2) as u8, 0]
            }
        }),
        LutId::CyanHot => interpolate_stops(&[
            (0.0, [0, 0, 0]),
            (0.33, [0, 128, 255]),
            (0.67, [0, 255, 255]),
            (1.0, [255, 255, 255]),
        ]),
        LutId::MagentaHot => interpolate_stops(&[
            (0.0, [0, 0, 0]),
            (0.33, [180, 0, 255]),
            (0.67, [255, 0, 255]),
            (1.0, [255, 255, 255]),
        ]),
        LutId::OrangeHot => interpolate_stops(&[
            (0.0, [0, 0, 0]),
            (0.33, [255, 100, 0]),
            (0.67, [255, 180, 0]),
            (1.0, [255, 255, 255]),
        ]),
        LutId::YellowHot => interpolate_stops(&[
            (0.0, [0, 0, 0]),
            (0.33, [200, 200, 0]),
            (0.67, [255, 255, 0]),
            (1.0, [255, 255, 255]),
        ]),
        LutId::HiLo => std::array::from_fn(|i| match i {
            0 => [0, 0, 255],
            255 => [255, 0, 0],
            _ => [i as u8, i as u8, i as u8],
        }),
        LutId::Physics => interpolate_stops(&[
            (0.0, [0, 0, 128]),
            (0.125, [0, 0, 255]),
            (0.25, [0, 128, 255]),
            (0.375, [0, 255, 255]),
            (0.5, [0, 255, 0]),
            (0.625, [255, 255, 0]),
            (0.75, [255, 128, 0]),
            (0.875, [255, 0, 0]),
            (1.0, [128, 0, 0]),
        ]),
        LutId::Thermal => interpolate_stops(&[
            (0.0, [0, 0, 0]),
            (0.17, [50, 0, 150]),
            (0.33, [160, 0, 160]),
            (0.50, [230, 30, 30]),
            (0.67, [255, 140, 0]),
            (0.84, [255, 230, 40]),
            (1.0, [255, 255, 255]),
        ]),
        LutId::Viridis => interpolate_stops(&[
            (0.0, [68, 1, 84]),
            (0.125, [71, 45, 123]),
            (0.25, [49, 104, 142]),
            (0.375, [39, 126, 142]),
            (0.50, [33, 145, 140]),
            (0.625, [53, 183, 121]),
            (0.75, [109, 205, 89]),
            (0.875, [180, 222, 44]),
            (1.0, [253, 231, 37]),
        ]),
        LutId::Magma => interpolate_stops(&[
            (0.0, [0, 0, 4]),
            (0.125, [28, 16, 68]),
            (0.25, [79, 18, 123]),
            (0.375, [129, 37, 129]),
            (0.50, [181, 54, 122]),
            (0.625, [229, 80, 100]),
            (0.75, [251, 135, 97]),
            (0.875, [254, 194, 135]),
            (1.0, [252, 253, 191]),
        ]),
        LutId::Inferno => interpolate_stops(&[
            (0.0, [0, 0, 4]),
            (0.125, [31, 12, 72]),
            (0.25, [85, 15, 109]),
            (0.375, [136, 34, 106]),
            (0.50, [186, 54, 85]),
            (0.625, [227, 89, 51]),
            (0.75, [249, 140, 10]),
            (0.875, [249, 201, 50]),
            (1.0, [252, 255, 164]),
        ]),
        LutId::Plasma => interpolate_stops(&[
            (0.0, [13, 8, 135]),
            (0.125, [75, 3, 161]),
            (0.25, [125, 3, 168]),
            (0.375, [168, 34, 150]),
            (0.50, [203, 70, 121]),
            (0.625, [229, 107, 93]),
            (0.75, [248, 148, 65]),
            (0.875, [253, 195, 40]),
            (1.0, [240, 249, 33]),
        ]),
        LutId::Turbo => std::array::from_fn(|i| turbo_rgb(i as f64 / 255.0)),
        LutId::Glasbey => glasbey_table(),
    }
}

/// Read an ImageJ binary `.lut` (768 bytes planar R/G/B) or 256-line ASCII text LUT (`r g b` or `idx r g b`).
pub fn read_lut(bytes: &[u8]) -> Result<[[u8; 3]; 256], ImageError> {
    if bytes.len() == 768 {
        let mut table = [[0u8; 3]; 256];
        for i in 0..256 {
            table[i] = [bytes[i], bytes[256 + i], bytes[512 + i]];
        }
        return Ok(table);
    }
    if bytes.len() == 800 && bytes.starts_with(b"ICOL") {
        let mut table = [[0u8; 3]; 256];
        for i in 0..256 {
            table[i] = [bytes[32 + i], bytes[32 + 256 + i], bytes[32 + 512 + i]];
        }
        return Ok(table);
    }

    let text = std::str::from_utf8(bytes).map_err(|_| {
        ImageError::Corrupt("LUT is neither 768-byte binary nor valid UTF-8 text".into())
    })?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);

    let mut table = [[0u8; 3]; 256];
    let mut row_idx = 0usize;
    let mut header_checked = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !header_checked {
            header_checked = true;
            let lower = line.to_ascii_lowercase();
            if lower.contains("red") || lower.contains("index") {
                continue;
            }
        }
        if row_idx >= 256 {
            return Err(ImageError::Corrupt(
                "text LUT has more than 256 data lines".into(),
            ));
        }
        let rgb = parse_lut_row(line, row_idx)?;
        table[row_idx] = rgb;
        row_idx += 1;
    }

    if row_idx != 256 {
        return Err(ImageError::Corrupt(format!(
            "text LUT must contain exactly 256 entries, found {row_idx}"
        )));
    }
    Ok(table)
}

fn parse_lut_row(line: &str, expected_idx: usize) -> Result<[u8; 3], ImageError> {
    let parts: Vec<&str> = if line.contains(',') {
        line.split(',').map(str::trim).collect()
    } else {
        line.split_whitespace().collect()
    };

    match parts.as_slice() {
        [r_s, g_s, b_s] => Ok([parse_u8_col(r_s)?, parse_u8_col(g_s)?, parse_u8_col(b_s)?]),
        [idx_s, r_s, g_s, b_s] => {
            let idx = idx_s
                .parse::<usize>()
                .map_err(|_| ImageError::Corrupt("invalid LUT row index".into()))?;
            if idx != expected_idx {
                return Err(ImageError::Corrupt(format!(
                    "LUT index {idx} does not match expected row {expected_idx}"
                )));
            }
            Ok([parse_u8_col(r_s)?, parse_u8_col(g_s)?, parse_u8_col(b_s)?])
        }
        _ => Err(ImageError::Corrupt(format!(
            "LUT row {expected_idx} must have 3 or 4 columns"
        ))),
    }
}

fn parse_u8_col(s: &str) -> Result<u8, ImageError> {
    s.parse::<u8>()
        .map_err(|_| ImageError::Corrupt(format!("invalid LUT channel value '{s}'")))
}

/// Write a 256-entry RGB lookup table in classic 768-byte ImageJ planar R/G/B `.lut` format.
pub fn write_lut<W: Write>(mut w: W, table: &[[u8; 3]; 256]) -> Result<(), ImageError> {
    let mut planar = [0u8; 768];
    for i in 0..256 {
        planar[i] = table[i][0];
        planar[256 + i] = table[i][1];
        planar[512 + i] = table[i][2];
    }
    w.write_all(&planar)
        .map_err(|e| ImageError::Corrupt(e.to_string()))
}

fn interpolate_stops(stops: &[(f64, [u8; 3])]) -> [[u8; 3]; 256] {
    std::array::from_fn(|i| {
        let t = i as f64 / 255.0;
        let mut seg = 0usize;
        while seg + 2 < stops.len() && t > stops[seg + 1].0 {
            seg += 1;
        }
        let (t0, c0) = stops[seg];
        let (t1, c1) = stops[seg + 1];
        let u = if t1 > t0 {
            ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        [
            (f64::from(c0[0]) + u * (f64::from(c1[0]) - f64::from(c0[0]))).round() as u8,
            (f64::from(c0[1]) + u * (f64::from(c1[1]) - f64::from(c0[1]))).round() as u8,
            (f64::from(c0[2]) + u * (f64::from(c1[2]) - f64::from(c0[2]))).round() as u8,
        ]
    })
}

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> [u8; 3] {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let sector = h6.floor() as u8;
    let f = h6 - f64::from(sector);
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match sector % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn turbo_rgb(t: f64) -> [u8; 3] {
    let x = t.clamp(0.0, 1.0);
    let x2 = x * x;
    let x3 = x2 * x;
    let x4 = x2 * x2;
    let x5 = x4 * x;
    let r = 0.13572138 + 4.61539260 * x - 42.66032258 * x2 + 132.13108234 * x3 - 152.94239396 * x4
        + 59.28637943 * x5;
    let g = 0.09140261 + 2.19418839 * x + 4.84296658 * x2 - 14.18503333 * x3
        + 4.27729857 * x4
        + 2.82956604 * x5;
    let b = 0.10667330 + 12.64194608 * x - 60.58204836 * x2 + 110.36276771 * x3 - 89.90310912 * x4
        + 27.34824973 * x5;
    [
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn glasbey_table() -> [[u8; 3]; 256] {
    const LEVELS: [u8; 7] = [0, 42, 85, 128, 170, 212, 255];
    let mut candidates = Vec::with_capacity(343);
    for &r in &LEVELS {
        for &g in &LEVELS {
            for &b in &LEVELS {
                if r.max(g).max(b) >= 85 {
                    candidates.push([r, g, b]);
                }
            }
        }
    }

    let mut table = [[0u8; 3]; 256];
    table[0] = [0, 0, 0];

    let mut min_dist = vec![u32::MAX; candidates.len()];
    let dist_sq = |a: [u8; 3], b: [u8; 3]| -> u32 {
        let dr = i32::from(a[0]) - i32::from(b[0]);
        let dg = i32::from(a[1]) - i32::from(b[1]);
        let db = i32::from(a[2]) - i32::from(b[2]);
        (2 * dr * dr + 4 * dg * dg + 3 * db * db) as u32
    };

    for (d, &cand) in min_dist.iter_mut().zip(candidates.iter()) {
        *d = dist_sq(table[0], cand);
    }

    for entry in &mut table[1..] {
        let mut best_idx = 0usize;
        let mut best_dist = 0u32;
        for (idx, &d) in min_dist.iter().enumerate() {
            if d > best_dist {
                best_dist = d;
                best_idx = idx;
            }
        }
        let chosen = candidates[best_idx];
        *entry = chosen;
        min_dist[best_idx] = 0;
        for (d, &cand) in min_dist.iter_mut().zip(candidates.iter()) {
            if *d > 0 {
                *d = (*d).min(dist_sq(chosen, cand));
            }
        }
    }

    table
}

// Exact 256-entry Fire palette matching `crates/imagejrs-viewer/assets/fire.rgb`.
#[rustfmt::skip]
const FIRE_LUT: [[u8; 3]; 256] = [
    [0,0,0],[0,0,7],[0,0,15],[0,0,22],[0,0,30],[0,0,38],[0,0,45],[0,0,53],
    [0,0,61],[0,0,65],[0,0,69],[0,0,74],[0,0,78],[0,0,82],[0,0,87],[0,0,91],
    [1,0,96],[4,0,100],[7,0,104],[10,0,108],[13,0,113],[16,0,117],[19,0,121],[22,0,125],
    [25,0,130],[28,0,134],[31,0,138],[34,0,143],[37,0,147],[40,0,151],[43,0,156],[46,0,160],
    [49,0,165],[52,0,168],[55,0,171],[58,0,175],[61,0,178],[64,0,181],[67,0,185],[70,0,188],
    [73,0,192],[76,0,195],[79,0,199],[82,0,202],[85,0,206],[88,0,209],[91,0,213],[94,0,216],
    [98,0,220],[101,0,220],[104,0,221],[107,0,222],[110,0,223],[113,0,224],[116,0,225],[119,0,226],
    [122,0,227],[125,0,224],[128,0,222],[131,0,220],[134,0,218],[137,0,216],[140,0,214],[143,0,212],
    [146,0,210],[148,0,206],[150,0,202],[152,0,199],[154,0,195],[156,0,191],[158,0,188],[160,0,184],
    [162,0,181],[163,0,177],[164,0,173],[166,0,169],[167,0,166],[168,0,162],[170,0,158],[171,0,154],
    [173,0,151],[174,0,147],[175,0,143],[177,0,140],[178,0,136],[179,0,132],[181,0,129],[182,0,125],
    [184,0,122],[185,0,118],[186,0,114],[188,0,111],[189,0,107],[190,0,103],[192,0,100],[193,0,96],
    [195,0,93],[196,1,89],[198,3,85],[199,5,82],[201,7,78],[202,8,74],[204,10,71],[205,12,67],
    [207,14,64],[208,16,60],[209,19,56],[210,21,53],[212,24,49],[213,27,45],[214,29,42],[215,32,38],
    [217,35,35],[218,37,31],[220,40,27],[221,43,23],[223,46,20],[224,48,16],[226,51,12],[227,54,8],
    [229,57,5],[230,59,4],[231,62,3],[233,65,3],[234,68,2],[235,70,1],[237,73,1],[238,76,0],
    [240,79,0],[241,81,0],[243,84,0],[244,87,0],[246,90,0],[247,92,0],[249,95,0],[250,98,0],
    [252,101,0],[252,103,0],[252,105,0],[253,107,0],[253,109,0],[253,111,0],[254,113,0],[254,115,0],
    [255,117,0],[255,119,0],[255,121,0],[255,123,0],[255,125,0],[255,127,0],[255,129,0],[255,131,0],
    [255,133,0],[255,134,0],[255,136,0],[255,138,0],[255,140,0],[255,141,0],[255,143,0],[255,145,0],
    [255,147,0],[255,148,0],[255,150,0],[255,152,0],[255,154,0],[255,155,0],[255,157,0],[255,159,0],
    [255,161,0],[255,162,0],[255,164,0],[255,166,0],[255,168,0],[255,169,0],[255,171,0],[255,173,0],
    [255,175,0],[255,176,0],[255,178,0],[255,180,0],[255,182,0],[255,184,0],[255,186,0],[255,188,0],
    [255,190,0],[255,191,0],[255,193,0],[255,195,0],[255,197,0],[255,199,0],[255,201,0],[255,203,0],
    [255,205,0],[255,206,0],[255,208,0],[255,210,0],[255,212,0],[255,213,0],[255,215,0],[255,217,0],
    [255,219,0],[255,220,0],[255,222,0],[255,224,0],[255,226,0],[255,228,0],[255,230,0],[255,232,0],
    [255,234,0],[255,235,4],[255,237,8],[255,239,13],[255,241,17],[255,242,21],[255,244,26],[255,246,30],
    [255,248,35],[255,248,42],[255,249,50],[255,250,58],[255,251,66],[255,252,74],[255,253,82],[255,254,90],
    [255,255,98],[255,255,105],[255,255,113],[255,255,121],[255,255,129],[255,255,136],[255,255,144],[255,255,152],
    [255,255,160],[255,255,167],[255,255,175],[255,255,183],[255,255,191],[255,255,199],[255,255,207],[255,255,215],
    [255,255,223],[255,255,227],[255,255,231],[255,255,235],[255,255,239],[255,255,243],[255,255,247],[255,255,251],
    [255,255,255],[255,255,255],[255,255,255],[255,255,255],[255,255,255],[255,255,255],[255,255,255],[255,255,255],
];
