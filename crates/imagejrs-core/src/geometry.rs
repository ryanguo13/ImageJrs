//! Geometric transforms, stack/hyperstack manipulation, color conversions, and drawing primitives.

use crate::{
    line_pixels, raster::checked_pixels, selection::polyline_pixels, Axes, Calibration, ImageError,
    PixelType, Plane, Point, Samples, Selection, Stack,
};
use std::collections::VecDeque;

// ============================================================================
// Public Enums & Options
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Nearest,
    Bilinear,
    Bicubic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinMethod {
    Average,
    Median,
    Min,
    Max,
    Sum,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteMode {
    Copy,
    Blend,
    Difference,
    TransparentWhite,
    TransparentZero,
    And,
    Or,
    Xor,
    Add,
    Subtract,
    Multiply,
    Min,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResliceFrom {
    Top,
    Left,
    Bottom,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyperstackOrder {
    Xyczt,
    Xyctz,
    Xyzct,
    Xyztc,
    Xytcz,
    Xytzc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorThresholdSpace {
    Hsb,
    Rgb,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleBarOptions {
    pub width_units: f64,
    pub height_px: u32,
    pub font_scale: u32,
    pub color: [u8; 3],
    pub bg_color: Option<[u8; 3]>,
    pub location: Anchor,
    pub hide_text: bool,
}

// ============================================================================
// Internal Validation & Metadata Helpers
// ============================================================================

const COORD_EPS: f64 = 1e-9;

fn invalid(reason: impl Into<String>) -> ImageError {
    ImageError::Unsupported(reason.into())
}

fn channel_stride(kind: PixelType) -> usize {
    match kind {
        PixelType::Gray8 | PixelType::Gray16 | PixelType::Gray32 => 1,
        PixelType::Rgb8 | PixelType::Rgb16 => 3,
        PixelType::Rgba8 | PixelType::Rgba16 => 4,
    }
}

fn sample_buffer_len(samples: &Samples) -> usize {
    match samples {
        Samples::Gray8(v) | Samples::Rgb8(v) | Samples::Rgba8(v) => v.len(),
        Samples::Gray16(v) | Samples::Rgb16(v) | Samples::Rgba16(v) => v.len(),
        Samples::Gray32(v) => v.len(),
    }
}

fn validate_plane(plane: &Plane) -> Result<(u32, u32, PixelType), ImageError> {
    let count = checked_pixels(plane.width, plane.height)?;
    let kind = plane.pixel_type();
    let expected = count * channel_stride(kind);
    if sample_buffer_len(&plane.samples) != expected {
        return Err(ImageError::Corrupt(
            "sample buffer length does not match plane dimensions".into(),
        ));
    }
    Ok((plane.width, plane.height, kind))
}

fn validate_stack(stack: &Stack) -> Result<(u32, u32, PixelType), ImageError> {
    let planes = stack.planes();
    let Some(first) = planes.first() else {
        return Err(invalid("stack cannot be empty"));
    };
    if stack.axes.channels == 0 || stack.axes.slices == 0 || stack.axes.frames == 0 {
        return Err(invalid("stack axes must be positive"));
    }
    let expected = stack
        .axes
        .channels
        .checked_mul(stack.axes.slices)
        .and_then(|v| v.checked_mul(stack.axes.frames));
    if expected != Some(planes.len()) {
        return Err(ImageError::Corrupt(
            "stack axes do not match plane count".into(),
        ));
    }
    let dims = validate_plane(first)?;
    for plane in &planes[1..] {
        let p_dims = validate_plane(plane)?;
        if (p_dims.0, p_dims.1) != (dims.0, dims.1) {
            return Err(invalid("stack planes have different dimensions"));
        }
        if p_dims.2 != dims.2 {
            return Err(invalid("stack planes have different sample types"));
        }
    }
    Ok(dims)
}

fn copy_metadata(dst: &mut Stack, src: &Stack) {
    dst.spacing = src.spacing;
    dst.unit = src.unit.clone();
    dst.display_range = src.display_range;
    dst.calibration = src.calibration.clone();
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn scale_rational(ratio: (u32, u32), mul: u32, div: u32) -> (u32, u32) {
    if ratio.0 == 0 || ratio.1 == 0 || mul == 0 || div == 0 {
        return ratio;
    }
    let mut num = u64::from(ratio.0) * u64::from(mul);
    let mut den = u64::from(ratio.1) * u64::from(div);
    let g = gcd_u64(num, den);
    num /= g;
    den /= g;
    let max_u32 = u64::from(u32::MAX);
    if num > max_u32 || den > max_u32 {
        let largest = num.max(den) as f64;
        let scale = f64::from(u32::MAX) / largest;
        num = ((num as f64 * scale).round() as u64).clamp(1, max_u32);
        den = ((den as f64 * scale).round() as u64).clamp(1, max_u32);
    }
    (num as u32, den as u32)
}

fn map_stack_planes(
    stack: &Stack,
    mut f: impl FnMut(&Plane) -> Result<Plane, ImageError>,
) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    let mut planes = Vec::with_capacity(stack.planes().len());
    for plane in stack.planes() {
        planes.push(f(plane)?);
    }
    let mut out = Stack::from_planes(planes, stack.axes)?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

// ============================================================================
// Interpolation & Resampling Primitives
// ============================================================================

#[inline]
fn cubic_weight(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn sample_nearest_val<T: Copy>(
    buf: &[T],
    w: usize,
    h: usize,
    stride: usize,
    ch: usize,
    sx: f64,
    sy: f64,
    to_f64: impl Fn(T) -> f64,
) -> f64 {
    let ix = (sx.round() as isize).clamp(0, w as isize - 1) as usize;
    let iy = (sy.round() as isize).clamp(0, h as isize - 1) as usize;
    to_f64(buf[(iy * w + ix) * stride + ch])
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn sample_bilinear_val<T: Copy>(
    buf: &[T],
    w: usize,
    h: usize,
    stride: usize,
    ch: usize,
    sx: f64,
    sy: f64,
    to_f64: impl Fn(T) -> f64,
) -> f64 {
    let sx = sx.clamp(0.0, (w - 1) as f64);
    let sy = sy.clamp(0.0, (h - 1) as f64);
    let x0 = sx.floor() as usize;
    let y0 = sy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = sx - x0 as f64;
    let fy = sy - y0 as f64;

    let weights = [
        ((1.0 - fx) * (1.0 - fy), x0, y0),
        (fx * (1.0 - fy), x1, y0),
        ((1.0 - fx) * fy, x0, y1),
        (fx * fy, x1, y1),
    ];
    let mut acc = 0.0;
    for (wt, ix, iy) in weights {
        if wt != 0.0 {
            acc += wt * to_f64(buf[(iy * w + ix) * stride + ch]);
        }
    }
    acc
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn sample_bicubic_val<T: Copy>(
    buf: &[T],
    w: usize,
    h: usize,
    stride: usize,
    ch: usize,
    sx: f64,
    sy: f64,
    to_f64: impl Fn(T) -> f64,
) -> f64 {
    let sx = sx.clamp(0.0, (w - 1) as f64);
    let sy = sy.clamp(0.0, (h - 1) as f64);
    let x_base = sx.floor() as isize;
    let y_base = sy.floor() as isize;
    let fx = sx - x_base as f64;
    let fy = sy - y_base as f64;

    let mut wx = [0.0; 4];
    let mut wy = [0.0; 4];
    for i in 0..4 {
        let offset = (i as isize - 1) as f64;
        wx[i] = cubic_weight(fx - offset);
        wy[i] = cubic_weight(fy - offset);
    }

    let mut acc = 0.0;
    for (j, &w_y) in wy.iter().enumerate() {
        if w_y == 0.0 {
            continue;
        }
        let iy = (y_base + j as isize - 1).clamp(0, h as isize - 1) as usize;
        let row = iy * w;
        let mut row_acc = 0.0;
        for (i, &w_x) in wx.iter().enumerate() {
            if w_x == 0.0 {
                continue;
            }
            let ix = (x_base + i as isize - 1).clamp(0, w as isize - 1) as usize;
            row_acc += w_x * to_f64(buf[(row + ix) * stride + ch]);
        }
        acc += w_y * row_acc;
    }
    acc
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn sample_interp<T: Copy>(
    buf: &[T],
    w: usize,
    h: usize,
    stride: usize,
    ch: usize,
    sx: f64,
    sy: f64,
    interp: Interpolation,
    to_f64: impl Fn(T) -> f64,
) -> f64 {
    match interp {
        Interpolation::Nearest => sample_nearest_val(buf, w, h, stride, ch, sx, sy, to_f64),
        Interpolation::Bilinear => sample_bilinear_val(buf, w, h, stride, ch, sx, sy, to_f64),
        Interpolation::Bicubic => sample_bicubic_val(buf, w, h, stride, ch, sx, sy, to_f64),
    }
}

#[inline]
fn round_to_u8(v: f64) -> u8 {
    if !v.is_finite() {
        if v.is_infinite() && v.is_sign_positive() {
            255
        } else {
            0
        }
    } else {
        v.round().clamp(0.0, 255.0) as u8
    }
}

#[inline]
fn round_to_u16(v: f64) -> u16 {
    if !v.is_finite() {
        if v.is_infinite() && v.is_sign_positive() {
            u16::MAX
        } else {
            0
        }
    } else {
        v.round().clamp(0.0, f64::from(u16::MAX)) as u16
    }
}

fn fill_channel_u8(fill: u16, ch: usize, stride: usize) -> u8 {
    if stride == 4 && ch == 3 {
        255
    } else {
        fill.min(255) as u8
    }
}

fn fill_channel_u16(fill: u16, ch: usize, stride: usize) -> u16 {
    if stride == 4 && ch == 3 {
        u16::MAX
    } else {
        fill
    }
}

#[inline]
fn coord_in_bounds(sx: f64, sy: f64, w: u32, h: u32, interp: Interpolation) -> bool {
    match interp {
        Interpolation::Nearest => {
            let ix = sx.round();
            let iy = sy.round();
            ix >= 0.0 && ix < f64::from(w) && iy >= 0.0 && iy < f64::from(h)
        }
        Interpolation::Bilinear | Interpolation::Bicubic => {
            sx > -0.5 + COORD_EPS
                && sx < f64::from(w) - 0.5 - COORD_EPS
                && sy > -0.5 + COORD_EPS
                && sy < f64::from(h) - 0.5 - COORD_EPS
        }
    }
}

fn resample_with_mapper(
    plane: &Plane,
    out_w: u32,
    out_h: u32,
    interp: Interpolation,
    fill: Option<u16>,
    map: impl Fn(u32, u32) -> (f64, f64),
) -> Result<Plane, ImageError> {
    let (src_w, src_h, _) = validate_plane(plane)?;
    let out_count = checked_pixels(out_w, out_h)?;
    let sw = src_w as usize;
    let sh = src_h as usize;

    macro_rules! run_resample {
        ($src:expr, $stride:expr, $to_f64:expr, $from_f64:expr, $fill_ch:expr) => {{
            let stride = $stride;
            let mut out = Vec::with_capacity(out_count * stride);
            for dy in 0..out_h {
                for dx in 0..out_w {
                    let (sx, sy) = map(dx, dy);
                    let inside = match fill {
                        None => true,
                        Some(_) => coord_in_bounds(sx, sy, src_w, src_h, interp),
                    };
                    if inside {
                        for ch in 0..stride {
                            let val =
                                sample_interp($src, sw, sh, stride, ch, sx, sy, interp, $to_f64);
                            out.push($from_f64(val));
                        }
                    } else {
                        let fv = fill.unwrap_or(0);
                        for ch in 0..stride {
                            out.push($fill_ch(fv, ch, stride));
                        }
                    }
                }
            }
            out
        }};
    }

    let samples = match &plane.samples {
        Samples::Gray8(v) => {
            Samples::Gray8(run_resample!(v, 1, f64::from, round_to_u8, fill_channel_u8))
        }
        Samples::Gray16(v) => Samples::Gray16(run_resample!(
            v,
            1,
            f64::from,
            round_to_u16,
            fill_channel_u16
        )),
        Samples::Gray32(v) => Samples::Gray32(run_resample!(
            v,
            1,
            f64::from,
            |x: f64| x as f32,
            |fv: u16, _, _| f32::from(fv)
        )),
        Samples::Rgb8(v) => {
            Samples::Rgb8(run_resample!(v, 3, f64::from, round_to_u8, fill_channel_u8))
        }
        Samples::Rgb16(v) => Samples::Rgb16(run_resample!(
            v,
            3,
            f64::from,
            round_to_u16,
            fill_channel_u16
        )),
        Samples::Rgba8(v) => {
            Samples::Rgba8(run_resample!(v, 4, f64::from, round_to_u8, fill_channel_u8))
        }
        Samples::Rgba16(v) => Samples::Rgba16(run_resample!(
            v,
            4,
            f64::from,
            round_to_u16,
            fill_channel_u16
        )),
    };

    Plane::from_samples(out_w, out_h, samples)
}

// ============================================================================
// Geometric Transforms
// ============================================================================

/// Resize a single plane using the specified interpolation kernel.
pub fn resize_plane(
    plane: &Plane,
    new_w: u32,
    new_h: u32,
    interp: Interpolation,
) -> Result<Plane, ImageError> {
    let (src_w, src_h, _) = validate_plane(plane)?;
    checked_pixels(new_w, new_h)?;
    if new_w == src_w && new_h == src_h {
        return Ok(plane.clone());
    }
    let sx_scale = f64::from(src_w) / f64::from(new_w);
    let sy_scale = f64::from(src_h) / f64::from(new_h);
    resample_with_mapper(plane, new_w, new_h, interp, None, |dx, dy| {
        let sx = (f64::from(dx) + 0.5) * sx_scale - 0.5;
        let sy = (f64::from(dy) + 0.5) * sy_scale - 0.5;
        (
            sx.clamp(0.0, f64::from(src_w - 1)),
            sy.clamp(0.0, f64::from(src_h - 1)),
        )
    })
}

/// Resize every plane in a stack and scale X/Y physical calibration proportionally.
pub fn resize_stack(
    stack: &Stack,
    new_w: u32,
    new_h: u32,
    interp: Interpolation,
) -> Result<Stack, ImageError> {
    let (old_w, old_h, _) = validate_stack(stack)?;
    let mut out = map_stack_planes(stack, |p| resize_plane(p, new_w, new_h, interp))?;
    if let Some(cal) = &mut out.calibration {
        cal.pixels_per_unit_x = scale_rational(cal.pixels_per_unit_x, new_w, old_w);
        cal.pixels_per_unit_y = scale_rational(cal.pixels_per_unit_y, new_h, old_h);
    }
    Ok(out)
}

fn anchor_offset(old_len: u32, new_len: u32, align: i32) -> i64 {
    let diff = i64::from(new_len) - i64::from(old_len);
    match align {
        0 => 0,
        1 => diff / 2,
        _ => diff,
    }
}

fn anchor_axes(anchor: Anchor) -> (i32, i32) {
    match anchor {
        Anchor::TopLeft => (0, 0),
        Anchor::TopCenter => (1, 0),
        Anchor::TopRight => (2, 0),
        Anchor::CenterLeft => (0, 1),
        Anchor::Center => (1, 1),
        Anchor::CenterRight => (2, 1),
        Anchor::BottomLeft => (0, 2),
        Anchor::BottomCenter => (1, 2),
        Anchor::BottomRight => (2, 2),
    }
}

/// Crop or pad a plane to `(new_w, new_h)` anchored by `anchor` with background `fill`.
pub fn canvas_size_plane(
    plane: &Plane,
    new_w: u32,
    new_h: u32,
    anchor: Anchor,
    fill: u16,
) -> Result<Plane, ImageError> {
    let (old_w, old_h, kind) = validate_plane(plane)?;
    checked_pixels(new_w, new_h)?;
    if old_w == new_w && old_h == new_h {
        return Ok(plane.clone());
    }
    let mut out = Plane::blank(new_w, new_h, kind, fill)?;
    let (ax, ay) = anchor_axes(anchor);
    let ox = anchor_offset(old_w, new_w, ax);
    let oy = anchor_offset(old_h, new_h, ay);

    let dst_x0 = ox.max(0);
    let dst_y0 = oy.max(0);
    let dst_x1 = (ox + i64::from(old_w)).min(i64::from(new_w));
    let dst_y1 = (oy + i64::from(old_h)).min(i64::from(new_h));
    if dst_x0 >= dst_x1 || dst_y0 >= dst_y1 {
        return Ok(out);
    }

    let copy_w = (dst_x1 - dst_x0) as usize;
    let copy_h = (dst_y1 - dst_y0) as usize;
    let sx0 = (dst_x0 - ox) as usize;
    let sy0 = (dst_y0 - oy) as usize;
    let dx0 = dst_x0 as usize;
    let dy0 = dst_y0 as usize;
    let ow = old_w as usize;
    let nw = new_w as usize;

    macro_rules! copy_rows {
        ($dst:expr, $src:expr, $stride:expr) => {{
            let stride = $stride;
            for r in 0..copy_h {
                let s_start = ((sy0 + r) * ow + sx0) * stride;
                let d_start = ((dy0 + r) * nw + dx0) * stride;
                $dst[d_start..d_start + copy_w * stride]
                    .copy_from_slice(&$src[s_start..s_start + copy_w * stride]);
            }
        }};
    }

    match (&mut out.samples, &plane.samples) {
        (Samples::Gray8(d), Samples::Gray8(s)) => copy_rows!(d, s, 1),
        (Samples::Gray16(d), Samples::Gray16(s)) => copy_rows!(d, s, 1),
        (Samples::Gray32(d), Samples::Gray32(s)) => copy_rows!(d, s, 1),
        (Samples::Rgb8(d), Samples::Rgb8(s)) => copy_rows!(d, s, 3),
        (Samples::Rgb16(d), Samples::Rgb16(s)) => copy_rows!(d, s, 3),
        (Samples::Rgba8(d), Samples::Rgba8(s)) => copy_rows!(d, s, 4),
        (Samples::Rgba16(d), Samples::Rgba16(s)) => copy_rows!(d, s, 4),
        _ => unreachable!("blank matched pixel type"),
    }

    Ok(out)
}

/// Crop or pad every plane in a stack to `(new_w, new_h)`.
pub fn canvas_size_stack(
    stack: &Stack,
    new_w: u32,
    new_h: u32,
    anchor: Anchor,
    fill: u16,
) -> Result<Stack, ImageError> {
    map_stack_planes(stack, |p| canvas_size_plane(p, new_w, new_h, anchor, fill))
}

fn snap_trig(v: f64) -> f64 {
    if v.abs() < 1e-12 {
        0.0
    } else if (v - 1.0).abs() < 1e-12 {
        1.0
    } else if (v + 1.0).abs() < 1e-12 {
        -1.0
    } else {
        v
    }
}

/// Rotate a plane clockwise by `angle_deg` degrees around its center.
pub fn rotate_plane_arbitrary(
    plane: &Plane,
    angle_deg: f64,
    interp: Interpolation,
    enlarge: bool,
    fill: u16,
) -> Result<Plane, ImageError> {
    if !angle_deg.is_finite() {
        return Err(invalid("rotation angle must be finite"));
    }
    let (src_w, src_h, _) = validate_plane(plane)?;
    let theta = -angle_deg.to_radians();
    let ca = snap_trig(theta.cos());
    let sa = snap_trig(theta.sin());

    let (dst_w, dst_h) = if enlarge {
        let abs_c = ca.abs();
        let abs_s = sa.abs();
        let w_f = f64::from(src_w) * abs_c + f64::from(src_h) * abs_s;
        let h_f = f64::from(src_w) * abs_s + f64::from(src_h) * abs_c;
        (
            ((w_f - 1e-9).ceil() as u32).max(1),
            ((h_f - 1e-9).ceil() as u32).max(1),
        )
    } else {
        (src_w, src_h)
    };
    checked_pixels(dst_w, dst_h)?;

    let src_cx = (f64::from(src_w) - 1.0) * 0.5;
    let src_cy = (f64::from(src_h) - 1.0) * 0.5;
    let dst_cx = (f64::from(dst_w) - 1.0) * 0.5;
    let dst_cy = (f64::from(dst_h) - 1.0) * 0.5;

    resample_with_mapper(plane, dst_w, dst_h, interp, Some(fill), |dx, dy| {
        let rx = f64::from(dx) - dst_cx;
        let ry = f64::from(dy) - dst_cy;
        let sx = src_cx + rx * ca - ry * sa;
        let sy = src_cy + rx * sa + ry * ca;
        (sx, sy)
    })
}

/// Rotate every plane in a stack clockwise by `angle_deg` degrees.
pub fn rotate_stack_arbitrary(
    stack: &Stack,
    angle_deg: f64,
    interp: Interpolation,
    enlarge: bool,
    fill: u16,
) -> Result<Stack, ImageError> {
    map_stack_planes(stack, |p| {
        rotate_plane_arbitrary(p, angle_deg, interp, enlarge, fill)
    })
}

/// Translate a plane by `(dx, dy)` pixels, filling newly exposed borders with `fill`.
pub fn translate_plane(
    plane: &Plane,
    dx: f64,
    dy: f64,
    interp: Interpolation,
    fill: u16,
) -> Result<Plane, ImageError> {
    if !dx.is_finite() || !dy.is_finite() {
        return Err(invalid("translation offsets must be finite"));
    }
    let (w, h, _) = validate_plane(plane)?;
    if dx == 0.0 && dy == 0.0 {
        return Ok(plane.clone());
    }
    resample_with_mapper(plane, w, h, interp, Some(fill), |x, y| {
        (f64::from(x) - dx, f64::from(y) - dy)
    })
}

/// Translate every plane in a stack by `(dx, dy)` pixels.
pub fn translate_stack(
    stack: &Stack,
    dx: f64,
    dy: f64,
    interp: Interpolation,
    fill: u16,
) -> Result<Stack, ImageError> {
    map_stack_planes(stack, |p| translate_plane(p, dx, dy, interp, fill))
}

fn aggregate_u64_bin(vals: &mut [u64], method: BinMethod) -> u64 {
    let count = vals.len() as u64;
    match method {
        BinMethod::Sum => vals.iter().copied().sum(),
        BinMethod::Average => {
            let sum: u64 = vals.iter().copied().sum();
            (sum + count / 2) / count
        }
        BinMethod::Min => vals.iter().copied().min().unwrap_or(0),
        BinMethod::Max => vals.iter().copied().max().unwrap_or(0),
        BinMethod::Median => {
            vals.sort_unstable();
            let n = vals.len();
            if n % 2 == 1 {
                vals[n / 2]
            } else {
                (vals[n / 2 - 1] + vals[n / 2]).div_ceil(2)
            }
        }
    }
}

fn aggregate_f32_bin(vals: &[f32], scratch: &mut Vec<f32>, method: BinMethod) -> f32 {
    scratch.clear();
    scratch.extend(vals.iter().copied().filter(|v| !v.is_nan()));
    if scratch.is_empty() {
        return f32::NAN;
    }
    match method {
        BinMethod::Sum => scratch.iter().map(|&v| f64::from(v)).sum::<f64>() as f32,
        BinMethod::Average => {
            let sum: f64 = scratch.iter().map(|&v| f64::from(v)).sum();
            (sum / scratch.len() as f64) as f32
        }
        BinMethod::Min => scratch.iter().copied().fold(f32::INFINITY, f32::min),
        BinMethod::Max => scratch.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        BinMethod::Median => {
            scratch.sort_unstable_by(f32::total_cmp);
            let n = scratch.len();
            if n % 2 == 1 {
                scratch[n / 2]
            } else {
                ((f64::from(scratch[n / 2 - 1]) + f64::from(scratch[n / 2])) * 0.5) as f32
            }
        }
    }
}

/// Downsample a stack by integer factors `(bx, by, bz)` using `method`.
pub fn bin_stack(
    stack: &Stack,
    bx: u32,
    by: u32,
    bz: u32,
    method: BinMethod,
) -> Result<Stack, ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    if bx == 0 || by == 0 || bz == 0 {
        return Err(invalid("bin factors must be greater than zero"));
    }
    let out_w = w / bx;
    let out_h = h / by;
    let out_z = stack.axes.slices / bz as usize;
    if out_w == 0 || out_h == 0 || out_z == 0 {
        return Err(invalid("bin factor exceeds stack dimensions"));
    }
    let out_count = checked_pixels(out_w, out_h)?;
    let channels = stack.axes.channels;
    let frames = stack.axes.frames;
    let stride = channel_stride(kind);
    let wu = w as usize;
    let bxu = bx as usize;
    let byu = by as usize;
    let bzu = bz as usize;
    let bin_len = bxu * byu * bzu;

    let mut planes = Vec::with_capacity(channels * out_z * frames);
    let mut int_scratch = Vec::with_capacity(bin_len);
    let mut f32_scratch = Vec::with_capacity(bin_len);
    let mut f32_vals = Vec::with_capacity(bin_len);

    for t in 0..frames {
        for oz in 0..out_z {
            let z0 = oz * bzu;
            for c in 0..channels {
                let mut z_planes = Vec::with_capacity(bzu);
                for dz in 0..bzu {
                    z_planes.push(
                        stack
                            .plane(c, z0 + dz, t)
                            .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?,
                    );
                }

                let samples = match kind {
                    PixelType::Gray8 | PixelType::Rgb8 | PixelType::Rgba8 => {
                        let mut out = Vec::with_capacity(out_count * stride);
                        for oy in 0..out_h as usize {
                            for ox in 0..out_w as usize {
                                for ch in 0..stride {
                                    int_scratch.clear();
                                    for p in &z_planes {
                                        let buf = match &p.samples {
                                            Samples::Gray8(v)
                                            | Samples::Rgb8(v)
                                            | Samples::Rgba8(v) => v.as_slice(),
                                            _ => unreachable!(),
                                        };
                                        for dy in 0..byu {
                                            let row = (oy * byu + dy) * wu;
                                            for dx in 0..bxu {
                                                int_scratch.push(u64::from(
                                                    buf[(row + ox * bxu + dx) * stride + ch],
                                                ));
                                            }
                                        }
                                    }
                                    let effective_method =
                                        if stride == 4 && ch == 3 && method == BinMethod::Sum {
                                            BinMethod::Average
                                        } else {
                                            method
                                        };
                                    let val = aggregate_u64_bin(&mut int_scratch, effective_method)
                                        .min(255)
                                        as u8;
                                    out.push(val);
                                }
                            }
                        }
                        match kind {
                            PixelType::Gray8 => Samples::Gray8(out),
                            PixelType::Rgb8 => Samples::Rgb8(out),
                            PixelType::Rgba8 => Samples::Rgba8(out),
                            _ => unreachable!(),
                        }
                    }
                    PixelType::Gray16 | PixelType::Rgb16 | PixelType::Rgba16 => {
                        let mut out = Vec::with_capacity(out_count * stride);
                        for oy in 0..out_h as usize {
                            for ox in 0..out_w as usize {
                                for ch in 0..stride {
                                    int_scratch.clear();
                                    for p in &z_planes {
                                        let buf = match &p.samples {
                                            Samples::Gray16(v)
                                            | Samples::Rgb16(v)
                                            | Samples::Rgba16(v) => v.as_slice(),
                                            _ => unreachable!(),
                                        };
                                        for dy in 0..byu {
                                            let row = (oy * byu + dy) * wu;
                                            for dx in 0..bxu {
                                                int_scratch.push(u64::from(
                                                    buf[(row + ox * bxu + dx) * stride + ch],
                                                ));
                                            }
                                        }
                                    }
                                    let effective_method =
                                        if stride == 4 && ch == 3 && method == BinMethod::Sum {
                                            BinMethod::Average
                                        } else {
                                            method
                                        };
                                    let val = aggregate_u64_bin(&mut int_scratch, effective_method)
                                        .min(u64::from(u16::MAX))
                                        as u16;
                                    out.push(val);
                                }
                            }
                        }
                        match kind {
                            PixelType::Gray16 => Samples::Gray16(out),
                            PixelType::Rgb16 => Samples::Rgb16(out),
                            PixelType::Rgba16 => Samples::Rgba16(out),
                            _ => unreachable!(),
                        }
                    }
                    PixelType::Gray32 => {
                        let mut out = Vec::with_capacity(out_count);
                        for oy in 0..out_h as usize {
                            for ox in 0..out_w as usize {
                                f32_vals.clear();
                                for p in &z_planes {
                                    let buf = match &p.samples {
                                        Samples::Gray32(v) => v.as_slice(),
                                        _ => unreachable!(),
                                    };
                                    for dy in 0..byu {
                                        let row = (oy * byu + dy) * wu;
                                        for dx in 0..bxu {
                                            f32_vals.push(buf[row + ox * bxu + dx]);
                                        }
                                    }
                                }
                                out.push(aggregate_f32_bin(&f32_vals, &mut f32_scratch, method));
                            }
                        }
                        Samples::Gray32(out)
                    }
                };

                planes.push(Plane::from_samples(out_w, out_h, samples)?);
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels,
            slices: out_z,
            frames,
        },
    )?;
    copy_metadata(&mut out, stack);
    if let Some(sp) = out.spacing {
        out.spacing = Some(sp * f64::from(bz));
    }
    if let Some(cal) = &mut out.calibration {
        cal.pixels_per_unit_x = scale_rational(cal.pixels_per_unit_x, 1, bx);
        cal.pixels_per_unit_y = scale_rational(cal.pixels_per_unit_y, 1, by);
    }
    Ok(out)
}

// ============================================================================
// Stack & Hyperstack Operations
// ============================================================================

/// Insert a blank Z-slice filled with `fill` after 0-based slice `after_z` across all C and T.
pub fn add_slice(stack: &Stack, after_z: usize, fill: u16) -> Result<Stack, ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    if after_z >= stack.axes.slices {
        return Err(invalid("slice index out of range"));
    }
    let blank = Plane::blank(w, h, kind, fill)?;
    let channels = stack.axes.channels;
    let slices = stack.axes.slices;
    let frames = stack.axes.frames;
    let mut planes = Vec::with_capacity(channels * (slices + 1) * frames);

    for t in 0..frames {
        for z in 0..slices {
            for c in 0..channels {
                planes.push(
                    stack
                        .plane(c, z, t)
                        .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                        .clone(),
                );
            }
            if z == after_z {
                for _ in 0..channels {
                    planes.push(blank.clone());
                }
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels,
            slices: slices + 1,
            frames,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Delete 0-based Z-slice `z` across all C and T. Fails if `slices <= 1`.
pub fn delete_slice(stack: &Stack, z: usize) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    if stack.axes.slices <= 1 {
        return Err(invalid("cannot delete the only slice in stack"));
    }
    if z >= stack.axes.slices {
        return Err(invalid("slice index out of range"));
    }
    let channels = stack.axes.channels;
    let slices = stack.axes.slices;
    let frames = stack.axes.frames;
    let mut planes = Vec::with_capacity(channels * (slices - 1) * frames);

    for t in 0..frames {
        for sz in 0..slices {
            if sz == z {
                continue;
            }
            for c in 0..channels {
                planes.push(
                    stack
                        .plane(c, sz, t)
                        .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                        .clone(),
                );
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels,
            slices: slices - 1,
            frames,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

fn substack_target_axis(axes: Axes) -> (bool, usize) {
    if axes.channels == 1 && axes.slices == 1 && axes.frames > 1 {
        (true, axes.frames)
    } else {
        (false, axes.slices)
    }
}

fn parse_slice_spec(spec: &str, max_n: usize) -> Result<Vec<usize>, ImageError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(invalid("slice specification cannot be empty"));
    }
    let mut indices = Vec::new();
    for raw_token in trimmed.split(',') {
        let token = raw_token.trim();
        if token.is_empty() {
            return Err(invalid("empty token in slice specification"));
        }
        let parts: Vec<&str> = token.split('-').collect();
        match parts.as_slice() {
            [single] => {
                let idx = single
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid slice index"))?;
                if idx == 0 || idx > max_n {
                    return Err(invalid("slice index out of range"));
                }
                indices.push(idx - 1);
            }
            [start_s, end_s] => {
                let start = start_s
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid range start"))?;
                let end = end_s
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid range end"))?;
                if start == 0 || end == 0 || start > end || end > max_n {
                    return Err(invalid("slice range out of bounds"));
                }
                for i in start..=end {
                    indices.push(i - 1);
                }
            }
            [start_s, end_s, inc_s] => {
                let start = start_s
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid range start"))?;
                let end = end_s
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid range end"))?;
                let inc = inc_s
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| invalid("invalid range increment"))?;
                if inc == 0 || start == 0 || end == 0 || start > end || end > max_n {
                    return Err(invalid("slice range out of bounds"));
                }
                for i in (start..=end).step_by(inc) {
                    indices.push(i - 1);
                }
            }
            _ => return Err(invalid("invalid slice range syntax")),
        }
    }
    if indices.is_empty() {
        return Err(invalid("slice specification selected zero slices"));
    }
    Ok(indices)
}

/// Extract a substack using 1-based ImageJ slice specs such as `"1-5,8,10-12"` or `"1-10-2"`.
pub fn make_substack(stack: &Stack, slice_spec: &str) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    let (over_frames, max_n) = substack_target_axis(stack.axes);
    let selected = parse_slice_spec(slice_spec, max_n)?;
    let channels = stack.axes.channels;

    let (out_axes, planes) = if over_frames {
        let mut out = Vec::with_capacity(selected.len());
        for &t in &selected {
            out.push(
                stack
                    .plane(0, 0, t)
                    .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                    .clone(),
            );
        }
        (
            Axes {
                channels: 1,
                slices: 1,
                frames: selected.len(),
            },
            out,
        )
    } else {
        let frames = stack.axes.frames;
        let mut out = Vec::with_capacity(channels * selected.len() * frames);
        for t in 0..frames {
            for &z in &selected {
                for c in 0..channels {
                    out.push(
                        stack
                            .plane(c, z, t)
                            .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                            .clone(),
                    );
                }
            }
        }
        (
            Axes {
                channels,
                slices: selected.len(),
                frames,
            },
            out,
        )
    };

    let mut out = Stack::from_planes(planes, out_axes)?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Remove 1-based slice range `first..=last` stepping by `inc`. Fails if all slices would be removed.
pub fn remove_slices(
    stack: &Stack,
    first: usize,
    last: usize,
    inc: usize,
) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    let (over_frames, max_n) = substack_target_axis(stack.axes);
    if inc == 0 || first == 0 || first > last || last > max_n {
        return Err(invalid("invalid slice removal range"));
    }
    let mut remove = vec![false; max_n];
    for idx in (first - 1..=last - 1).step_by(inc) {
        remove[idx] = true;
    }
    let kept: Vec<usize> = (0..max_n).filter(|&i| !remove[i]).collect();
    if kept.is_empty() {
        return Err(invalid("cannot remove all slices from stack"));
    }

    let channels = stack.axes.channels;
    let (out_axes, planes) = if over_frames {
        let mut out = Vec::with_capacity(kept.len());
        for &t in &kept {
            out.push(
                stack
                    .plane(0, 0, t)
                    .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                    .clone(),
            );
        }
        (
            Axes {
                channels: 1,
                slices: 1,
                frames: kept.len(),
            },
            out,
        )
    } else {
        let frames = stack.axes.frames;
        let mut out = Vec::with_capacity(channels * kept.len() * frames);
        for t in 0..frames {
            for &z in &kept {
                for c in 0..channels {
                    out.push(
                        stack
                            .plane(c, z, t)
                            .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                            .clone(),
                    );
                }
            }
        }
        (
            Axes {
                channels,
                slices: kept.len(),
                frames,
            },
            out,
        )
    };

    let mut out = Stack::from_planes(planes, out_axes)?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Concatenate multiple stacks of matching dimensions and pixel type.
pub fn concatenate_stacks(stacks: &[&Stack]) -> Result<Stack, ImageError> {
    let first = *stacks
        .first()
        .ok_or_else(|| invalid("concatenate_stacks requires at least one stack"))?;
    let (w, h, kind) = validate_stack(first)?;
    let channels = first.axes.channels;
    for &s in &stacks[1..] {
        let (sw, sh, sk) = validate_stack(s)?;
        if (sw, sh) != (w, h) || sk != kind {
            return Err(invalid(
                "concatenate_stacks requires matching dimensions and pixel types",
            ));
        }
        if s.axes.channels != channels {
            return Err(invalid(
                "concatenate_stacks requires matching channel counts",
            ));
        }
    }

    let same_frames = stacks.iter().all(|s| s.axes.frames == first.axes.frames);
    let same_slices = stacks.iter().all(|s| s.axes.slices == first.axes.slices);
    let any_multi_slice = stacks.iter().any(|s| s.axes.slices > 1);
    let any_multi_frame = stacks.iter().any(|s| s.axes.frames > 1);

    let (out_axes, planes) = if same_frames && (any_multi_slice || !any_multi_frame) {
        let frames = first.axes.frames;
        let total_slices: usize = stacks.iter().map(|s| s.axes.slices).sum();
        let mut out = Vec::with_capacity(channels * total_slices * frames);
        for t in 0..frames {
            for &s in stacks {
                for z in 0..s.axes.slices {
                    for c in 0..channels {
                        out.push(
                            s.plane(c, z, t)
                                .ok_or_else(|| {
                                    ImageError::Corrupt("missing plane in stack".into())
                                })?
                                .clone(),
                        );
                    }
                }
            }
        }
        (
            Axes {
                channels,
                slices: total_slices,
                frames,
            },
            out,
        )
    } else if same_slices {
        let slices = first.axes.slices;
        let total_frames: usize = stacks.iter().map(|s| s.axes.frames).sum();
        let mut out = Vec::with_capacity(channels * slices * total_frames);
        for &s in stacks {
            out.extend(s.planes().iter().cloned());
        }
        (
            Axes {
                channels,
                slices,
                frames: total_frames,
            },
            out,
        )
    } else {
        return Err(invalid(
            "concatenate_stacks requires compatible slice or frame axes",
        ));
    };

    let mut out = Stack::from_planes(planes, out_axes)?;
    copy_metadata(&mut out, first);
    Ok(out)
}

fn blit_plane_raw(dst: &mut Plane, src: &Plane, dst_x: u32, dst_y: u32) {
    let stride = channel_stride(dst.pixel_type());
    let dw = dst.width as usize;
    let sw = src.width as usize;
    let sh = src.height as usize;
    let dx0 = dst_x as usize;
    let dy0 = dst_y as usize;

    macro_rules! copy_rows {
        ($d:expr, $s:expr) => {
            for r in 0..sh {
                let d_start = ((dy0 + r) * dw + dx0) * stride;
                let s_start = r * sw * stride;
                $d[d_start..d_start + sw * stride]
                    .copy_from_slice(&$s[s_start..s_start + sw * stride]);
            }
        };
    }

    match (&mut dst.samples, &src.samples) {
        (Samples::Gray8(d), Samples::Gray8(s))
        | (Samples::Rgb8(d), Samples::Rgb8(s))
        | (Samples::Rgba8(d), Samples::Rgba8(s)) => copy_rows!(d, s),
        (Samples::Gray16(d), Samples::Gray16(s))
        | (Samples::Rgb16(d), Samples::Rgb16(s))
        | (Samples::Rgba16(d), Samples::Rgba16(s)) => copy_rows!(d, s),
        (Samples::Gray32(d), Samples::Gray32(s)) => copy_rows!(d, s),
        _ => {}
    }
}

/// Combine two stacks side-by-side (`horizontal = true`) or stacked vertically (`horizontal = false`).
pub fn combine_stacks(a: &Stack, b: &Stack, horizontal: bool) -> Result<Stack, ImageError> {
    let (aw, ah, ak) = validate_stack(a)?;
    let (bw, bh, bk) = validate_stack(b)?;
    if ak != bk {
        return Err(invalid("combine_stacks requires matching pixel types"));
    }
    if a.axes != b.axes {
        return Err(invalid("combine_stacks requires matching stack axes"));
    }
    let (out_w, out_h, bx, by) = if horizontal {
        let w = aw
            .checked_add(bw)
            .ok_or_else(|| ImageError::ResourceLimit("combined width overflow".into()))?;
        (w, ah.max(bh), aw, 0)
    } else {
        let h = ah
            .checked_add(bh)
            .ok_or_else(|| ImageError::ResourceLimit("combined height overflow".into()))?;
        (aw.max(bw), h, 0, ah)
    };
    checked_pixels(out_w, out_h)?;

    let mut planes = Vec::with_capacity(a.planes().len());
    for (pa, pb) in a.planes().iter().zip(b.planes().iter()) {
        let mut combined = Plane::blank(out_w, out_h, ak, 0)?;
        blit_plane_raw(&mut combined, pa, 0, 0);
        blit_plane_raw(&mut combined, pb, bx, by);
        planes.push(combined);
    }

    let mut out = Stack::from_planes(planes, a.axes)?;
    copy_metadata(&mut out, a);
    Ok(out)
}

/// Reverse the Z-slice order across all channels and frames.
pub fn reverse_stack(stack: &Stack) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    let channels = stack.axes.channels;
    let slices = stack.axes.slices;
    let frames = stack.axes.frames;
    let mut planes = Vec::with_capacity(channels * slices * frames);
    for t in 0..frames {
        for z in (0..slices).rev() {
            for c in 0..channels {
                planes.push(
                    stack
                        .plane(c, z, t)
                        .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                        .clone(),
                );
            }
        }
    }
    let mut out = Stack::from_planes(planes, stack.axes)?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Arrange a slice range `first..=last` (1-based) stepping by `inc` into a `cols × rows` montage plane.
#[allow(clippy::too_many_arguments)]
pub fn make_montage(
    stack: &Stack,
    cols: u32,
    rows: u32,
    scale: f64,
    border_width: u32,
    first: usize,
    last: usize,
    inc: usize,
    label: bool,
) -> Result<Plane, ImageError> {
    let (src_w, src_h, kind) = validate_stack(stack)?;
    if cols == 0 || rows == 0 {
        return Err(invalid("montage grid dimensions must be positive"));
    }
    if !scale.is_finite() || scale <= 0.0 {
        return Err(invalid("montage scale must be positive and finite"));
    }
    let total = stack.planes().len();
    if inc == 0 || first == 0 || first > last || last > total {
        return Err(invalid("invalid montage slice range"));
    }

    let tile_w = ((f64::from(src_w) * scale).round() as u32).max(1);
    let tile_h = ((f64::from(src_h) * scale).round() as u32).max(1);
    checked_pixels(tile_w, tile_h)?;

    let border_x = cols
        .saturating_sub(1)
        .checked_mul(border_width)
        .ok_or_else(|| ImageError::ResourceLimit("montage width overflow".into()))?;
    let border_y = rows
        .saturating_sub(1)
        .checked_mul(border_width)
        .ok_or_else(|| ImageError::ResourceLimit("montage height overflow".into()))?;
    let montage_w = cols
        .checked_mul(tile_w)
        .and_then(|v| v.checked_add(border_x))
        .ok_or_else(|| ImageError::ResourceLimit("montage width overflow".into()))?;
    let montage_h = rows
        .checked_mul(tile_h)
        .and_then(|v| v.checked_add(border_y))
        .ok_or_else(|| ImageError::ResourceLimit("montage height overflow".into()))?;
    checked_pixels(montage_w, montage_h)?;

    let mut out = Plane::blank(montage_w, montage_h, kind, 0)?;
    let max_tiles = (cols as usize).saturating_mul(rows as usize);

    for (slot, slice_1) in (first..=last).step_by(inc).take(max_tiles).enumerate() {
        let src_plane = &stack.planes()[slice_1 - 1];
        let tile = if tile_w == src_w && tile_h == src_h {
            src_plane.clone()
        } else {
            resize_plane(src_plane, tile_w, tile_h, Interpolation::Bilinear)?
        };
        let col = (slot as u32) % cols;
        let row = (slot as u32) / cols;
        let ox = col * (tile_w + border_width);
        let oy = row * (tile_h + border_width);
        blit_plane_raw(&mut out, &tile, ox, oy);
        if label && tile_w >= 6 && tile_h >= 8 {
            draw_bitmap_text(
                &mut out,
                ox + 1,
                oy + 1,
                &slice_1.to_string(),
                1,
                [255, 255, 255],
            );
        }
    }

    Ok(out)
}

fn copy_pixel_into<T: Copy>(dst: &mut [T], d_idx: usize, src: &[T], s_idx: usize, stride: usize) {
    let d0 = d_idx * stride;
    let s0 = s_idx * stride;
    dst[d0..d0 + stride].copy_from_slice(&src[s0..s0 + stride]);
}

/// Reslice a 3D stack from `Top`, `Left`, `Bottom`, or `Right`.
pub fn reslice_stack(stack: &Stack, from: ResliceFrom) -> Result<Stack, ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    let z_len = stack.axes.slices;
    let channels = stack.axes.channels;
    let frames = stack.axes.frames;
    let (out_w, out_h, out_slices) = match from {
        ResliceFrom::Top | ResliceFrom::Bottom => (w, z_len as u32, h as usize),
        ResliceFrom::Left | ResliceFrom::Right => (h, z_len as u32, w as usize),
    };
    let out_count = checked_pixels(out_w, out_h)?;
    let stride = channel_stride(kind);
    let wu = w as usize;
    let hu = h as usize;

    let mut planes = Vec::with_capacity(channels * out_slices * frames);

    for t in 0..frames {
        for out_z in 0..out_slices {
            for c in 0..channels {
                let mut z_refs = Vec::with_capacity(z_len);
                for z in 0..z_len {
                    z_refs.push(
                        stack
                            .plane(c, z, t)
                            .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?,
                    );
                }

                let coord_for = |ox: usize| -> (usize, usize) {
                    match from {
                        ResliceFrom::Top => (ox, out_z),
                        ResliceFrom::Bottom => (ox, hu - 1 - out_z),
                        ResliceFrom::Left => (out_z, ox),
                        ResliceFrom::Right => (wu - 1 - out_z, ox),
                    }
                };

                macro_rules! build_slice {
                    ($variant:ident) => {{
                        let mut buf = Vec::with_capacity(out_count * stride);
                        for oz in 0..z_len {
                            let src_buf = match &z_refs[oz].samples {
                                Samples::$variant(v) => v.as_slice(),
                                _ => unreachable!(),
                            };
                            for ox in 0..out_w as usize {
                                let (sx, sy) = coord_for(ox);
                                let s0 = (sy * wu + sx) * stride;
                                buf.extend_from_slice(&src_buf[s0..s0 + stride]);
                            }
                        }
                        Samples::$variant(buf)
                    }};
                }

                let samples = match kind {
                    PixelType::Gray8 => build_slice!(Gray8),
                    PixelType::Gray16 => build_slice!(Gray16),
                    PixelType::Gray32 => build_slice!(Gray32),
                    PixelType::Rgb8 => build_slice!(Rgb8),
                    PixelType::Rgb16 => build_slice!(Rgb16),
                    PixelType::Rgba8 => build_slice!(Rgba8),
                    PixelType::Rgba16 => build_slice!(Rgba16),
                };

                planes.push(Plane::from_samples(out_w, out_h, samples)?);
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels,
            slices: out_slices,
            frames,
        },
    )?;
    out.unit = stack.unit.clone();
    Ok(out)
}

/// Extract orthogonal XZ (`width × slices`) and YZ (`slices × height`) planes at `(x, y)`.
pub fn orthogonal_xz_yz(stack: &Stack, x: u32, y: u32) -> Result<(Plane, Plane), ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    if x >= w || y >= h {
        return Err(invalid("orthogonal slice coordinates out of bounds"));
    }
    let z_len = stack.axes.slices;
    let z_u32 = z_len as u32;
    let xz_count = checked_pixels(w, z_u32)?;
    let yz_count = checked_pixels(z_u32, h)?;
    let stride = channel_stride(kind);
    let wu = w as usize;
    let hu = h as usize;
    let xu = x as usize;
    let yu = y as usize;

    let mut z_planes = Vec::with_capacity(z_len);
    for z in 0..z_len {
        z_planes.push(
            stack
                .plane(0, z, 0)
                .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?,
        );
    }

    macro_rules! build_ortho {
        ($variant:ident, $zero:expr) => {{
            let mut xz = vec![$zero; xz_count * stride];
            let mut yz = vec![$zero; yz_count * stride];
            for (z, p) in z_planes.iter().enumerate() {
                let s = match &p.samples {
                    Samples::$variant(v) => v.as_slice(),
                    _ => unreachable!(),
                };
                for ix in 0..wu {
                    copy_pixel_into(&mut xz, z * wu + ix, s, yu * wu + ix, stride);
                }
                for iy in 0..hu {
                    copy_pixel_into(&mut yz, iy * z_len + z, s, iy * wu + xu, stride);
                }
            }
            (Samples::$variant(xz), Samples::$variant(yz))
        }};
    }

    let (xz_samples, yz_samples) = match kind {
        PixelType::Gray8 => build_ortho!(Gray8, 0u8),
        PixelType::Gray16 => build_ortho!(Gray16, 0u16),
        PixelType::Gray32 => build_ortho!(Gray32, 0.0f32),
        PixelType::Rgb8 => build_ortho!(Rgb8, 0u8),
        PixelType::Rgb16 => build_ortho!(Rgb16, 0u16),
        PixelType::Rgba8 => build_ortho!(Rgba8, 0u8),
        PixelType::Rgba16 => build_ortho!(Rgba16, 0u16),
    };

    Ok((
        Plane::from_samples(w, z_u32, xz_samples)?,
        Plane::from_samples(z_u32, h, yz_samples)?,
    ))
}

/// Convert a flat stack of `c * z * t` planes in `order` into ImageJ's C-fastest `Xyczt` hyperstack.
pub fn stack_to_hyperstack(
    stack: &Stack,
    order: HyperstackOrder,
    c: usize,
    z: usize,
    t: usize,
) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    if c == 0 || z == 0 || t == 0 {
        return Err(invalid("hyperstack dimensions must be positive"));
    }
    let expected = c
        .checked_mul(z)
        .and_then(|v| v.checked_mul(t))
        .ok_or_else(|| ImageError::ResourceLimit("hyperstack plane count overflow".into()))?;
    let src = stack.planes();
    if expected != src.len() {
        return Err(invalid("c * z * t does not match stack plane count"));
    }

    let mut planes = Vec::with_capacity(expected);
    for ti in 0..t {
        for zi in 0..z {
            for ci in 0..c {
                let src_idx = match order {
                    HyperstackOrder::Xyczt => ci + zi * c + ti * c * z,
                    HyperstackOrder::Xyctz => ci + ti * c + zi * c * t,
                    HyperstackOrder::Xyzct => zi + ci * z + ti * z * c,
                    HyperstackOrder::Xyztc => zi + ti * z + ci * z * t,
                    HyperstackOrder::Xytcz => ti + ci * t + zi * t * c,
                    HyperstackOrder::Xytzc => ti + zi * t + ci * t * z,
                };
                planes.push(src[src_idx].clone());
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels: c,
            slices: z,
            frames: t,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Flatten a hyperstack to `channels = 1, slices = total_planes, frames = 1`.
pub fn hyperstack_to_stack(stack: &Stack) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    let planes = stack.planes().to_vec();
    let total = planes.len();
    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices: total,
            frames: 1,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Permute `(C, Z, T)` axes according to `new_order` (a permutation of `[0, 1, 2]`).
pub fn reorder_hyperstack(stack: &Stack, new_order: [usize; 3]) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    let mut seen = [false; 3];
    for &axis in &new_order {
        if axis >= 3 || seen[axis] {
            return Err(invalid("new_order must be a permutation of [0, 1, 2]"));
        }
        seen[axis] = true;
    }

    let old_dims = [stack.axes.channels, stack.axes.slices, stack.axes.frames];
    let out_c = old_dims[new_order[0]];
    let out_z = old_dims[new_order[1]];
    let out_t = old_dims[new_order[2]];

    let mut planes = Vec::with_capacity(stack.planes().len());
    for nt in 0..out_t {
        for nz in 0..out_z {
            for nc in 0..out_c {
                let mut old_coords = [0usize; 3];
                old_coords[new_order[0]] = nc;
                old_coords[new_order[1]] = nz;
                old_coords[new_order[2]] = nt;
                let plane = stack
                    .plane(old_coords[0], old_coords[1], old_coords[2])
                    .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
                planes.push(plane.clone());
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels: out_c,
            slices: out_z,
            frames: out_t,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Reduce hyperstack dimensionality by keeping selected axes and fixing dropped axes at `(cur_c, cur_z, cur_t)`.
pub fn reduce_dimensionality(
    stack: &Stack,
    keep_c: bool,
    keep_z: bool,
    keep_t: bool,
    cur_c: usize,
    cur_z: usize,
    cur_t: usize,
) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    if cur_c >= stack.axes.channels || cur_z >= stack.axes.slices || cur_t >= stack.axes.frames {
        return Err(invalid("fixed axis index out of bounds"));
    }
    let c_range = if keep_c {
        0..stack.axes.channels
    } else {
        cur_c..cur_c + 1
    };
    let z_range = if keep_z {
        0..stack.axes.slices
    } else {
        cur_z..cur_z + 1
    };
    let t_range = if keep_t {
        0..stack.axes.frames
    } else {
        cur_t..cur_t + 1
    };

    let out_c = c_range.len();
    let out_z = z_range.len();
    let out_t = t_range.len();
    let mut planes = Vec::with_capacity(out_c * out_z * out_t);

    for t in t_range {
        for z in z_range.clone() {
            for c in c_range.clone() {
                planes.push(
                    stack
                        .plane(c, z, t)
                        .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?
                        .clone(),
                );
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels: out_c,
            slices: out_z,
            frames: out_t,
        },
    )?;
    copy_metadata(&mut out, stack);
    if out_z <= 1 {
        out.spacing = None;
    }
    Ok(out)
}

/// Render a rotating max-intensity 3D projection sequence around the Y (`axis_y = true`) or X axis.
pub fn project_3d_rotation(
    stack: &Stack,
    axis_y: bool,
    frames: usize,
    start_deg: f64,
    step_deg: f64,
) -> Result<Stack, ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    if frames == 0 {
        return Err(invalid("project_3d_rotation requires at least one frame"));
    }
    if !start_deg.is_finite() || !step_deg.is_finite() {
        return Err(invalid("rotation angles must be finite"));
    }
    let d = stack.axes.slices;
    let count = checked_pixels(w, h)?;
    let wu = w as usize;
    let hu = h as usize;
    let stride = channel_stride(kind);

    let mut z_planes = Vec::with_capacity(d);
    for z in 0..d {
        z_planes.push(
            stack
                .plane(0, z, 0)
                .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?,
        );
    }

    let cx = (f64::from(w) - 1.0) * 0.5;
    let cy = (f64::from(h) - 1.0) * 0.5;
    let cz = (d as f64 - 1.0) * 0.5;
    let half_ray = 0.5 * f64::from(w.max(h)).hypot(d as f64) + 1.0;

    let mut out_frames = Vec::with_capacity(frames);
    for f in 0..frames {
        let angle = start_deg + step_deg * (f as f64);
        let theta = angle.to_radians();
        let ca = snap_trig(theta.cos());
        let sa = snap_trig(theta.sin());

        let ray_steps = if sa == 0.0 && ca == 1.0 {
            None
        } else {
            let steps = ((2.0 * half_ray) / 0.5).ceil() as isize;
            Some(steps)
        };

        let samples = match kind {
            PixelType::Gray8 | PixelType::Rgb8 | PixelType::Rgba8 => {
                let mut buf = vec![0u8; count * stride];
                for oy in 0..hu {
                    let py = oy as f64 - cy;
                    for ox in 0..wu {
                        let px = ox as f64 - cx;
                        let dst = (oy * wu + ox) * stride;
                        let mut hit = false;
                        if let Some(steps) = ray_steps {
                            for s in 0..=steps {
                                let pz = -half_ray + 0.5 * (s as f64);
                                let (dx, dy, dz) = if axis_y {
                                    (px * ca - pz * sa, py, px * sa + pz * ca)
                                } else {
                                    (px, py * ca + pz * sa, -py * sa + pz * ca)
                                };
                                let sx = (cx + dx).round() as isize;
                                let sy = (cy + dy).round() as isize;
                                let sz = (cz + dz).round() as isize;
                                if sx >= 0
                                    && sx < wu as isize
                                    && sy >= 0
                                    && sy < hu as isize
                                    && sz >= 0
                                    && sz < d as isize
                                {
                                    hit = true;
                                    let src_buf = match &z_planes[sz as usize].samples {
                                        Samples::Gray8(v)
                                        | Samples::Rgb8(v)
                                        | Samples::Rgba8(v) => v.as_slice(),
                                        _ => unreachable!(),
                                    };
                                    let s0 = (sy as usize * wu + sx as usize) * stride;
                                    for ch in 0..stride {
                                        buf[dst + ch] = buf[dst + ch].max(src_buf[s0 + ch]);
                                    }
                                }
                            }
                        } else {
                            hit = true;
                            for p in &z_planes {
                                let src_buf = match &p.samples {
                                    Samples::Gray8(v) | Samples::Rgb8(v) | Samples::Rgba8(v) => {
                                        v.as_slice()
                                    }
                                    _ => unreachable!(),
                                };
                                for ch in 0..stride {
                                    buf[dst + ch] = buf[dst + ch].max(src_buf[dst + ch]);
                                }
                            }
                        }
                        if !hit && stride == 4 {
                            buf[dst + 3] = 255;
                        }
                    }
                }
                match kind {
                    PixelType::Gray8 => Samples::Gray8(buf),
                    PixelType::Rgb8 => Samples::Rgb8(buf),
                    PixelType::Rgba8 => Samples::Rgba8(buf),
                    _ => unreachable!(),
                }
            }
            PixelType::Gray16 | PixelType::Rgb16 | PixelType::Rgba16 => {
                let mut buf = vec![0u16; count * stride];
                for oy in 0..hu {
                    let py = oy as f64 - cy;
                    for ox in 0..wu {
                        let px = ox as f64 - cx;
                        let dst = (oy * wu + ox) * stride;
                        let mut hit = false;
                        if let Some(steps) = ray_steps {
                            for s in 0..=steps {
                                let pz = -half_ray + 0.5 * (s as f64);
                                let (dx, dy, dz) = if axis_y {
                                    (px * ca - pz * sa, py, px * sa + pz * ca)
                                } else {
                                    (px, py * ca + pz * sa, -py * sa + pz * ca)
                                };
                                let sx = (cx + dx).round() as isize;
                                let sy = (cy + dy).round() as isize;
                                let sz = (cz + dz).round() as isize;
                                if sx >= 0
                                    && sx < wu as isize
                                    && sy >= 0
                                    && sy < hu as isize
                                    && sz >= 0
                                    && sz < d as isize
                                {
                                    hit = true;
                                    let src_buf = match &z_planes[sz as usize].samples {
                                        Samples::Gray16(v)
                                        | Samples::Rgb16(v)
                                        | Samples::Rgba16(v) => v.as_slice(),
                                        _ => unreachable!(),
                                    };
                                    let s0 = (sy as usize * wu + sx as usize) * stride;
                                    for ch in 0..stride {
                                        buf[dst + ch] = buf[dst + ch].max(src_buf[s0 + ch]);
                                    }
                                }
                            }
                        } else {
                            hit = true;
                            for p in &z_planes {
                                let src_buf = match &p.samples {
                                    Samples::Gray16(v) | Samples::Rgb16(v) | Samples::Rgba16(v) => {
                                        v.as_slice()
                                    }
                                    _ => unreachable!(),
                                };
                                for ch in 0..stride {
                                    buf[dst + ch] = buf[dst + ch].max(src_buf[dst + ch]);
                                }
                            }
                        }
                        if !hit && stride == 4 {
                            buf[dst + 3] = u16::MAX;
                        }
                    }
                }
                match kind {
                    PixelType::Gray16 => Samples::Gray16(buf),
                    PixelType::Rgb16 => Samples::Rgb16(buf),
                    PixelType::Rgba16 => Samples::Rgba16(buf),
                    _ => unreachable!(),
                }
            }
            PixelType::Gray32 => {
                let mut buf = vec![0.0f32; count];
                for oy in 0..hu {
                    let py = oy as f64 - cy;
                    for ox in 0..wu {
                        let px = ox as f64 - cx;
                        let dst = oy * wu + ox;
                        let mut best = f32::NEG_INFINITY;
                        let mut has_finite = false;
                        if let Some(steps) = ray_steps {
                            for s in 0..=steps {
                                let pz = -half_ray + 0.5 * (s as f64);
                                let (dx, dy, dz) = if axis_y {
                                    (px * ca - pz * sa, py, px * sa + pz * ca)
                                } else {
                                    (px, py * ca + pz * sa, -py * sa + pz * ca)
                                };
                                let sx = (cx + dx).round() as isize;
                                let sy = (cy + dy).round() as isize;
                                let sz = (cz + dz).round() as isize;
                                if sx >= 0
                                    && sx < wu as isize
                                    && sy >= 0
                                    && sy < hu as isize
                                    && sz >= 0
                                    && sz < d as isize
                                {
                                    let src_buf = match &z_planes[sz as usize].samples {
                                        Samples::Gray32(v) => v.as_slice(),
                                        _ => unreachable!(),
                                    };
                                    let val = src_buf[sy as usize * wu + sx as usize];
                                    if !val.is_nan() {
                                        best = if has_finite { best.max(val) } else { val };
                                        has_finite = true;
                                    }
                                }
                            }
                        } else {
                            for p in &z_planes {
                                let src_buf = match &p.samples {
                                    Samples::Gray32(v) => v.as_slice(),
                                    _ => unreachable!(),
                                };
                                let val = src_buf[dst];
                                if !val.is_nan() {
                                    best = if has_finite { best.max(val) } else { val };
                                    has_finite = true;
                                }
                            }
                        }
                        buf[dst] = if has_finite { best } else { 0.0 };
                    }
                }
                Samples::Gray32(buf)
            }
        };

        out_frames.push(Plane::from_samples(w, h, samples)?);
    }

    let mut out = Stack::from_planes(
        out_frames,
        Axes {
            channels: 1,
            slices: 1,
            frames,
        },
    )?;
    out.unit = stack.unit.clone();
    out.calibration = stack.calibration.clone();
    Ok(out)
}

/// Produce an `Rgb8` depth/temporal color-coded max projection using `lut`.
pub fn depth_color_code(
    stack: &Stack,
    lut: &[[u8; 3]; 256],
    over_frames: bool,
) -> Result<Plane, ImageError> {
    let (w, h, _) = validate_stack(stack)?;
    let count = checked_pixels(w, h)?;
    let n = if over_frames {
        stack.axes.frames
    } else {
        stack.axes.slices
    };

    let mut slice_planes = Vec::with_capacity(n);
    let mut g_min = f64::INFINITY;
    let mut g_max = f64::NEG_INFINITY;
    for i in 0..n {
        let plane = if over_frames {
            stack.plane(0, 0, i)
        } else {
            stack.plane(0, i, 0)
        }
        .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
        for idx in 0..count {
            let v = plane.samples.at(idx).intensity();
            if v.is_finite() {
                g_min = g_min.min(v);
                g_max = g_max.max(v);
            }
        }
        slice_planes.push(plane);
    }

    let mut rgb = vec![0u8; count * 3];
    if !g_min.is_finite() || !g_max.is_finite() || g_max <= 0.0 && g_min >= 0.0 {
        return Plane::from_samples(w, h, Samples::Rgb8(rgb));
    }

    let base = g_min.min(0.0);
    let span = g_max - base;

    for (i, plane) in slice_planes.iter().enumerate() {
        let lut_idx = if n <= 1 {
            0
        } else {
            (i * 255 + (n - 1) / 2) / (n - 1)
        };
        let color = lut[lut_idx];
        for idx in 0..count {
            let v = plane.samples.at(idx).intensity();
            if !v.is_finite() {
                continue;
            }
            let weight = if span <= 0.0 {
                if v > 0.0 {
                    1.0
                } else {
                    0.0
                }
            } else {
                ((v - base) / span).clamp(0.0, 1.0)
            };
            let dst = idx * 3;
            for ch in 0..3 {
                let c_val = round_to_u8(weight * f64::from(color[ch]));
                rgb[dst + ch] = rgb[dst + ch].max(c_val);
            }
        }
    }

    Plane::from_samples(w, h, Samples::Rgb8(rgb))
}

// ============================================================================
// Color Conversions
// ============================================================================

fn contrast_map_u8(v: f64, black: u16, white: u16) -> u8 {
    if !v.is_finite() {
        return if v.is_infinite() && v.is_sign_positive() {
            255
        } else {
            0
        };
    }
    if black == white {
        return if v > f64::from(black) { 255 } else { 0 };
    }
    let t = ((v - f64::from(black)) / f64::from(white - black)).clamp(0.0, 1.0);
    (t * 255.0).round() as u8
}

/// Convert all planes of a stack to `Rgb8`, applying `[black, white]` contrast and `lut` to grayscale.
pub fn convert_stack_to_rgb8(
    stack: &Stack,
    black: u16,
    white: u16,
    lut: &[[u8; 3]; 256],
) -> Result<Stack, ImageError> {
    if black > white {
        return Err(invalid("black display level cannot exceed white"));
    }
    let (w, h, _) = validate_stack(stack)?;
    let count = checked_pixels(w, h)?;

    map_stack_planes(stack, |plane| {
        let mut rgb = Vec::with_capacity(count * 3);
        match &plane.samples {
            Samples::Gray8(vals) => {
                for &v in vals {
                    let idx = usize::from(contrast_map_u8(f64::from(v), black, white));
                    rgb.extend_from_slice(&lut[idx]);
                }
            }
            Samples::Gray16(vals) => {
                for &v in vals {
                    let idx = usize::from(contrast_map_u8(f64::from(v), black, white));
                    rgb.extend_from_slice(&lut[idx]);
                }
            }
            Samples::Gray32(vals) => {
                for &v in vals {
                    if v.is_nan() {
                        rgb.extend_from_slice(&[0, 0, 0]);
                    } else {
                        let idx = usize::from(contrast_map_u8(f64::from(v), black, white));
                        rgb.extend_from_slice(&lut[idx]);
                    }
                }
            }
            Samples::Rgb8(vals) => {
                if black == 0 && white == 255 {
                    rgb.extend_from_slice(vals);
                } else {
                    for px in vals.chunks_exact(3) {
                        rgb.push(contrast_map_u8(f64::from(px[0]), black, white));
                        rgb.push(contrast_map_u8(f64::from(px[1]), black, white));
                        rgb.push(contrast_map_u8(f64::from(px[2]), black, white));
                    }
                }
            }
            Samples::Rgba8(vals) => {
                for px in vals.chunks_exact(4) {
                    if black == 0 && white == 255 {
                        rgb.extend_from_slice(&px[..3]);
                    } else {
                        rgb.push(contrast_map_u8(f64::from(px[0]), black, white));
                        rgb.push(contrast_map_u8(f64::from(px[1]), black, white));
                        rgb.push(contrast_map_u8(f64::from(px[2]), black, white));
                    }
                }
            }
            Samples::Rgb16(vals) => {
                for px in vals.chunks_exact(3) {
                    rgb.push(contrast_map_u8(f64::from(px[0]), black, white));
                    rgb.push(contrast_map_u8(f64::from(px[1]), black, white));
                    rgb.push(contrast_map_u8(f64::from(px[2]), black, white));
                }
            }
            Samples::Rgba16(vals) => {
                for px in vals.chunks_exact(4) {
                    rgb.push(contrast_map_u8(f64::from(px[0]), black, white));
                    rgb.push(contrast_map_u8(f64::from(px[1]), black, white));
                    rgb.push(contrast_map_u8(f64::from(px[2]), black, white));
                }
            }
        }
        Plane::from_samples(w, h, Samples::Rgb8(rgb))
    })
}

fn plane_rgb_triplets_u8(plane: &Plane) -> Result<Vec<[u8; 3]>, ImageError> {
    let (_, _, kind) = validate_plane(plane)?;
    let count = plane.width as usize * plane.height as usize;
    let mut out = Vec::with_capacity(count);
    match &plane.samples {
        Samples::Rgb8(v) => {
            for px in v.chunks_exact(3) {
                out.push([px[0], px[1], px[2]]);
            }
        }
        Samples::Rgba8(v) => {
            for px in v.chunks_exact(4) {
                out.push([px[0], px[1], px[2]]);
            }
        }
        Samples::Rgb16(v) => {
            for px in v.chunks_exact(3) {
                out.push([
                    ((u32::from(px[0]) * 255 + 32767) / 65535) as u8,
                    ((u32::from(px[1]) * 255 + 32767) / 65535) as u8,
                    ((u32::from(px[2]) * 255 + 32767) / 65535) as u8,
                ]);
            }
        }
        Samples::Rgba16(v) => {
            for px in v.chunks_exact(4) {
                out.push([
                    ((u32::from(px[0]) * 255 + 32767) / 65535) as u8,
                    ((u32::from(px[1]) * 255 + 32767) / 65535) as u8,
                    ((u32::from(px[2]) * 255 + 32767) / 65535) as u8,
                ]);
            }
        }
        _ => {
            return Err(invalid(format!(
                "operation requires RGB or RGBA pixels, got {}",
                kind.label()
            )));
        }
    }
    Ok(out)
}

/// Split an RGB/RGBA stack into a 3-slice `(R, G, B)` `Gray8` stack.
pub fn rgb_to_rgb_stack(stack: &Stack) -> Result<Stack, ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    if !matches!(
        kind,
        PixelType::Rgb8 | PixelType::Rgba8 | PixelType::Rgb16 | PixelType::Rgba16
    ) {
        return Err(invalid("rgb_to_rgb_stack requires an RGB or RGBA stack"));
    }
    if stack.axes.channels != 1 {
        return Err(invalid("rgb_to_rgb_stack requires a single-channel stack"));
    }
    let count = checked_pixels(w, h)?;
    let slices = stack.axes.slices;
    let frames = stack.axes.frames;
    let mut out_planes = Vec::with_capacity(3 * slices * frames);

    for t in 0..frames {
        for z in 0..slices {
            let plane = stack
                .plane(0, z, t)
                .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
            let triplets = plane_rgb_triplets_u8(plane)?;
            let mut r = Vec::with_capacity(count);
            let mut g = Vec::with_capacity(count);
            let mut b = Vec::with_capacity(count);
            for px in triplets {
                r.push(px[0]);
                g.push(px[1]);
                b.push(px[2]);
            }
            out_planes.push(Plane::from_samples(w, h, Samples::Gray8(r))?);
            out_planes.push(Plane::from_samples(w, h, Samples::Gray8(g))?);
            out_planes.push(Plane::from_samples(w, h, Samples::Gray8(b))?);
        }
    }

    let mut out = Stack::from_planes(
        out_planes,
        Axes {
            channels: 1,
            slices: slices * 3,
            frames,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

#[inline]
fn rgb_to_hsb_u8(r: u8, g: u8, b: u8) -> [u8; 3] {
    let cmax = r.max(g).max(b);
    let cmin = r.min(g).min(b);
    if cmax == 0 {
        return [0, 0, 0];
    }
    let diff = cmax - cmin;
    let saturation = f64::from(diff) / f64::from(cmax);
    let hue = if diff == 0 {
        0.0
    } else {
        let span = f64::from(diff);
        let rc = f64::from(cmax - r) / span;
        let gc = f64::from(cmax - g) / span;
        let bc = f64::from(cmax - b) / span;
        let mut h = if r == cmax {
            bc - gc
        } else if g == cmax {
            2.0 + rc - bc
        } else {
            4.0 + gc - rc
        };
        h /= 6.0;
        if h < 0.0 {
            h += 1.0;
        }
        h
    };
    [
        (hue * 255.0).round().clamp(0.0, 255.0) as u8,
        (saturation * 255.0).round().clamp(0.0, 255.0) as u8,
        cmax,
    ]
}

/// Split an RGB/RGBA stack into a 3-slice `(Hue, Saturation, Brightness)` `Gray8` stack.
pub fn rgb_to_hsb_stack(stack: &Stack) -> Result<Stack, ImageError> {
    let (w, h, kind) = validate_stack(stack)?;
    if !matches!(
        kind,
        PixelType::Rgb8 | PixelType::Rgba8 | PixelType::Rgb16 | PixelType::Rgba16
    ) {
        return Err(invalid("rgb_to_hsb_stack requires an RGB or RGBA stack"));
    }
    if stack.axes.channels != 1 {
        return Err(invalid("rgb_to_hsb_stack requires a single-channel stack"));
    }
    let count = checked_pixels(w, h)?;
    let slices = stack.axes.slices;
    let frames = stack.axes.frames;
    let mut out_planes = Vec::with_capacity(3 * slices * frames);

    for t in 0..frames {
        for z in 0..slices {
            let plane = stack
                .plane(0, z, t)
                .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
            let triplets = plane_rgb_triplets_u8(plane)?;
            let mut hv = Vec::with_capacity(count);
            let mut sv = Vec::with_capacity(count);
            let mut bv = Vec::with_capacity(count);
            for px in triplets {
                let [h_u8, s_u8, b_u8] = rgb_to_hsb_u8(px[0], px[1], px[2]);
                hv.push(h_u8);
                sv.push(s_u8);
                bv.push(b_u8);
            }
            out_planes.push(Plane::from_samples(w, h, Samples::Gray8(hv))?);
            out_planes.push(Plane::from_samples(w, h, Samples::Gray8(sv))?);
            out_planes.push(Plane::from_samples(w, h, Samples::Gray8(bv))?);
        }
    }

    let mut out = Stack::from_planes(
        out_planes,
        Axes {
            channels: 1,
            slices: slices * 3,
            frames,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

/// Threshold an RGB/RGBA plane in `Hsb` or `Rgb` space (`0..=255` ranges), producing a `Gray8` 0/255 mask.
///
/// In `ColorThresholdSpace::Hsb`, if `c1.0 > c1.1` the hue interval wraps around `255 -> 0`.
pub fn color_threshold_mask(
    plane: &Plane,
    space: ColorThresholdSpace,
    c1: (f64, f64),
    c2: (f64, f64),
    c3: (f64, f64),
) -> Result<Plane, ImageError> {
    if ![c1.0, c1.1, c2.0, c2.1, c3.0, c3.1]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err(invalid("color threshold bounds must be finite"));
    }
    let (w, h, _) = validate_plane(plane)?;
    let triplets = plane_rgb_triplets_u8(plane)?;
    let mut mask = Vec::with_capacity(triplets.len());

    for [r, g, b] in triplets {
        let matched = match space {
            ColorThresholdSpace::Hsb => {
                let [hv, sv, bv] = rgb_to_hsb_u8(r, g, b);
                let hf = f64::from(hv);
                let sf = f64::from(sv);
                let bf = f64::from(bv);
                let h_ok = if c1.0 <= c1.1 {
                    hf >= c1.0 && hf <= c1.1
                } else {
                    hf >= c1.0 || hf <= c1.1
                };
                h_ok && sf >= c2.0 && sf <= c2.1 && bf >= c3.0 && bf <= c3.1
            }
            ColorThresholdSpace::Rgb => {
                let rf = f64::from(r);
                let gf = f64::from(g);
                let bf = f64::from(b);
                rf >= c1.0 && rf <= c1.1 && gf >= c2.0 && gf <= c2.1 && bf >= c3.0 && bf <= c3.1
            }
        };
        mask.push(if matched { 255 } else { 0 });
    }

    Plane::from_samples(w, h, Samples::Gray8(mask))
}

// ============================================================================
// Pixel Drawing Helpers
// ============================================================================

#[inline]
fn rgb_mean_u8(rgb: [u8; 3]) -> u8 {
    ((u16::from(rgb[0]) + u16::from(rgb[1]) + u16::from(rgb[2]) + 1) / 3) as u8
}

#[inline]
fn u8_to_u16_scaled(v: u8) -> u16 {
    u16::from(v) * 257
}

fn set_pixel_rgb(plane: &mut Plane, x: u32, y: u32, rgb: [u8; 3]) {
    if x >= plane.width || y >= plane.height {
        return;
    }
    let idx = y as usize * plane.width as usize + x as usize;
    match &mut plane.samples {
        Samples::Gray8(v) => v[idx] = rgb_mean_u8(rgb),
        Samples::Gray16(v) => v[idx] = u8_to_u16_scaled(rgb_mean_u8(rgb)),
        Samples::Gray32(v) => {
            v[idx] = (f32::from(rgb[0]) + f32::from(rgb[1]) + f32::from(rgb[2])) / 3.0;
        }
        Samples::Rgb8(v) => {
            let p = idx * 3;
            v[p] = rgb[0];
            v[p + 1] = rgb[1];
            v[p + 2] = rgb[2];
        }
        Samples::Rgb16(v) => {
            let p = idx * 3;
            v[p] = u8_to_u16_scaled(rgb[0]);
            v[p + 1] = u8_to_u16_scaled(rgb[1]);
            v[p + 2] = u8_to_u16_scaled(rgb[2]);
        }
        Samples::Rgba8(v) => {
            let p = idx * 4;
            v[p] = rgb[0];
            v[p + 1] = rgb[1];
            v[p + 2] = rgb[2];
        }
        Samples::Rgba16(v) => {
            let p = idx * 4;
            v[p] = u8_to_u16_scaled(rgb[0]);
            v[p + 1] = u8_to_u16_scaled(rgb[1]);
            v[p + 2] = u8_to_u16_scaled(rgb[2]);
        }
    }
}

fn draw_disk(plane: &mut Plane, cx: i64, cy: i64, line_width: u32, rgb: [u8; 3]) {
    if line_width <= 1 {
        if cx >= 0 && cy >= 0 && cx < i64::from(plane.width) && cy < i64::from(plane.height) {
            set_pixel_rgb(plane, cx as u32, cy as u32, rgb);
        }
        return;
    }
    let radius = (f64::from(line_width) - 1.0) * 0.5;
    let r_ceil = radius.ceil() as i64;
    let r_sq = radius * radius + 1e-6;
    let min_x = (cx - r_ceil).max(0);
    let max_x = (cx + r_ceil).min(i64::from(plane.width) - 1);
    let min_y = (cy - r_ceil).max(0);
    let max_y = (cy + r_ceil).min(i64::from(plane.height) - 1);
    for y in min_y..=max_y {
        let dy = (y - cy) as f64;
        for x in min_x..=max_x {
            let dx = (x - cx) as f64;
            if dx * dx + dy * dy <= r_sq {
                set_pixel_rgb(plane, x as u32, y as u32, rgb);
            }
        }
    }
}

fn draw_segment_thick(plane: &mut Plane, a: Point, b: Point, line_width: u32, rgb: [u8; 3]) {
    if line_width <= 1 {
        for [px, py] in line_pixels(a, b) {
            set_pixel_rgb(plane, px, py, rgb);
        }
    } else {
        paint_brush_stroke(
            plane,
            [f64::from(a[0]), f64::from(a[1])],
            [f64::from(b[0]), f64::from(b[1])],
            (f64::from(line_width) - 1.0) * 0.5,
            rgb,
        );
    }
}

fn fill_rect_rgb(plane: &mut Plane, x0: u32, y0: u32, x1: u32, y1: u32, rgb: [u8; 3]) {
    let xe = x1.min(plane.width);
    let ye = y1.min(plane.height);
    for y in y0..ye {
        for x in x0..xe {
            set_pixel_rgb(plane, x, y, rgb);
        }
    }
}

/// Draw the outline of `sel` onto `plane` using `rgb` and `line_width`.
pub fn draw_selection_outline(plane: &mut Plane, sel: &Selection, rgb: [u8; 3], line_width: u32) {
    if validate_plane(plane).is_err() || line_width == 0 {
        return;
    }
    match sel {
        Selection::Rectangle(roi) => {
            if roi.is_empty() {
                return;
            }
            let tl = [roi.x0, roi.y0];
            let tr = [roi.x1 - 1, roi.y0];
            let br = [roi.x1 - 1, roi.y1 - 1];
            let bl = [roi.x0, roi.y1 - 1];
            draw_segment_thick(plane, tl, tr, line_width, rgb);
            draw_segment_thick(plane, tr, br, line_width, rgb);
            draw_segment_thick(plane, br, bl, line_width, rgb);
            draw_segment_thick(plane, bl, tl, line_width, rgb);
        }
        Selection::Ellipse(roi) => {
            if roi.is_empty() {
                return;
            }
            let x_end = roi.x1.min(plane.width);
            let y_end = roi.y1.min(plane.height);
            let mut boundary = Vec::new();
            for y in roi.y0..y_end {
                for x in roi.x0..x_end {
                    if !sel.contains(x, y) {
                        continue;
                    }
                    let on_edge = x == 0
                        || y == 0
                        || !sel.contains(x - 1, y)
                        || !sel.contains(x + 1, y)
                        || !sel.contains(x, y - 1)
                        || !sel.contains(x, y + 1);
                    if on_edge {
                        boundary.push([x, y]);
                    }
                }
            }
            for [x, y] in boundary {
                draw_disk(plane, i64::from(x), i64::from(y), line_width, rgb);
            }
        }
        Selection::Polygon(points) | Selection::Freehand(points) => {
            if points.is_empty() {
                return;
            }
            if points.len() == 1 {
                draw_disk(
                    plane,
                    i64::from(points[0][0]),
                    i64::from(points[0][1]),
                    line_width,
                    rgb,
                );
                return;
            }
            for i in 0..points.len() {
                draw_segment_thick(
                    plane,
                    points[i],
                    points[(i + 1) % points.len()],
                    line_width,
                    rgb,
                );
            }
        }
        Selection::Line([a, b]) => {
            draw_segment_thick(plane, *a, *b, line_width, rgb);
        }
        Selection::Polyline(points) | Selection::Freeline(points) => {
            if points.len() == 1 {
                draw_disk(
                    plane,
                    i64::from(points[0][0]),
                    i64::from(points[0][1]),
                    line_width,
                    rgb,
                );
            } else if line_width <= 1 {
                for [px, py] in polyline_pixels(points) {
                    set_pixel_rgb(plane, px, py, rgb);
                }
            } else {
                for seg in points.windows(2) {
                    draw_segment_thick(plane, seg[0], seg[1], line_width, rgb);
                }
            }
        }
        Selection::Point(p) => {
            draw_disk(plane, i64::from(p[0]), i64::from(p[1]), line_width, rgb);
        }
        Selection::MultiPoint(points) => {
            for &p in points {
                draw_disk(plane, i64::from(p[0]), i64::from(p[1]), line_width, rgb);
            }
        }
        Selection::Angle([p0, p1, p2]) => {
            draw_segment_thick(plane, *p1, *p0, line_width, rgb);
            draw_segment_thick(plane, *p1, *p2, line_width, rgb);
        }
        Selection::Mask { bounds, mask } => {
            let expected = (bounds.width() as usize).checked_mul(bounds.height() as usize);
            if bounds.is_empty() || expected != Some(mask.len()) {
                return;
            }
            let x_end = bounds.x1.min(plane.width);
            let y_end = bounds.y1.min(plane.height);
            let mut boundary = Vec::new();
            for y in bounds.y0..y_end {
                for x in bounds.x0..x_end {
                    if !sel.contains(x, y) {
                        continue;
                    }
                    let on_edge = x == 0
                        || y == 0
                        || !sel.contains(x - 1, y)
                        || !sel.contains(x + 1, y)
                        || !sel.contains(x, y - 1)
                        || !sel.contains(x, y + 1);
                    if on_edge {
                        boundary.push([x, y]);
                    }
                }
            }
            for [x, y] in boundary {
                draw_disk(plane, i64::from(x), i64::from(y), line_width, rgb);
            }
        }
    }
}

/// Paint a circular brush stroke capsule from `p0` to `p1` with `radius` and `rgb`.
pub fn paint_brush_stroke(
    plane: &mut Plane,
    p0: [f64; 2],
    p1: [f64; 2],
    radius: f64,
    rgb: [u8; 3],
) {
    if validate_plane(plane).is_err()
        || !p0[0].is_finite()
        || !p0[1].is_finite()
        || !p1[0].is_finite()
        || !p1[1].is_finite()
        || !radius.is_finite()
        || radius < 0.0
    {
        return;
    }

    if radius <= 0.25 {
        let ax = p0[0].round();
        let ay = p0[1].round();
        let bx = p1[0].round();
        let by = p1[1].round();
        let steps = (bx - ax).abs().max((by - ay).abs()) as u32;
        for step in 0..=steps {
            let t = f64::from(step) / f64::from(steps.max(1));
            let px = (ax + (bx - ax) * t).round() as i64;
            let py = (ay + (by - ay) * t).round() as i64;
            if px >= 0 && py >= 0 && px < i64::from(plane.width) && py < i64::from(plane.height) {
                set_pixel_rgb(plane, px as u32, py as u32, rgb);
            }
        }
        return;
    }

    let min_x = (p0[0].min(p1[0]) - radius).floor().max(0.0) as i64;
    let max_x = (p0[0].max(p1[0]) + radius)
        .ceil()
        .min(f64::from(plane.width - 1)) as i64;
    let min_y = (p0[1].min(p1[1]) - radius).floor().max(0.0) as i64;
    let max_y = (p0[1].max(p1[1]) + radius)
        .ceil()
        .min(f64::from(plane.height - 1)) as i64;
    if min_x > max_x || min_y > max_y {
        return;
    }

    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let len_sq = dx * dx + dy * dy;
    let r_sq = radius * radius + 1e-9;

    for y in min_y..=max_y {
        let py = y as f64;
        for x in min_x..=max_x {
            let px = x as f64;
            let t = if len_sq == 0.0 {
                0.0
            } else {
                (((px - p0[0]) * dx + (py - p0[1]) * dy) / len_sq).clamp(0.0, 1.0)
            };
            let cx = p0[0] + t * dx;
            let cy = p0[1] + t * dy;
            let dist_sq = (px - cx) * (px - cx) + (py - cy) * (py - cy);
            if dist_sq <= r_sq {
                set_pixel_rgb(plane, x as u32, y as u32, rgb);
            }
        }
    }
}

fn pixel_within_tolerance(plane: &Plane, x: u32, y: u32, seed_idx: usize, tol: f64) -> bool {
    let idx = y as usize * plane.width as usize + x as usize;
    match &plane.samples {
        Samples::Gray8(v) => (f64::from(v[idx]) - f64::from(v[seed_idx])).abs() <= tol,
        Samples::Gray16(v) => (f64::from(v[idx]) - f64::from(v[seed_idx])).abs() <= tol,
        Samples::Gray32(v) => {
            let a = f64::from(v[idx]);
            a.is_finite() && (a - f64::from(v[seed_idx])).abs() <= tol
        }
        Samples::Rgb8(v) => {
            let p = idx * 3;
            let s = seed_idx * 3;
            (f64::from(v[p]) - f64::from(v[s])).abs() <= tol
                && (f64::from(v[p + 1]) - f64::from(v[s + 1])).abs() <= tol
                && (f64::from(v[p + 2]) - f64::from(v[s + 2])).abs() <= tol
        }
        Samples::Rgb16(v) => {
            let p = idx * 3;
            let s = seed_idx * 3;
            (f64::from(v[p]) - f64::from(v[s])).abs() <= tol
                && (f64::from(v[p + 1]) - f64::from(v[s + 1])).abs() <= tol
                && (f64::from(v[p + 2]) - f64::from(v[s + 2])).abs() <= tol
        }
        Samples::Rgba8(v) => {
            let p = idx * 4;
            let s = seed_idx * 4;
            (f64::from(v[p]) - f64::from(v[s])).abs() <= tol
                && (f64::from(v[p + 1]) - f64::from(v[s + 1])).abs() <= tol
                && (f64::from(v[p + 2]) - f64::from(v[s + 2])).abs() <= tol
        }
        Samples::Rgba16(v) => {
            let p = idx * 4;
            let s = seed_idx * 4;
            (f64::from(v[p]) - f64::from(v[s])).abs() <= tol
                && (f64::from(v[p + 1]) - f64::from(v[s + 1])).abs() <= tol
                && (f64::from(v[p + 2]) - f64::from(v[s + 2])).abs() <= tol
        }
    }
}

/// Flood-fill connected pixels within `tolerance` of `seed` using `rgb`.
pub fn flood_fill(
    plane: &mut Plane,
    seed: Point,
    tolerance: f64,
    eight_connected: bool,
    rgb: [u8; 3],
) {
    if validate_plane(plane).is_err()
        || seed[0] >= plane.width
        || seed[1] >= plane.height
        || !tolerance.is_finite()
        || tolerance < 0.0
    {
        return;
    }
    let w = plane.width;
    let h = plane.height;
    let wu = w as usize;
    let seed_idx = seed[1] as usize * wu + seed[0] as usize;
    if let Samples::Gray32(v) = &plane.samples {
        if !v[seed_idx].is_finite() {
            return;
        }
    }

    let mut visited = vec![false; wu * h as usize];
    let mut queue = VecDeque::new();
    let mut to_fill = Vec::new();
    visited[seed_idx] = true;
    queue.push_back(seed_idx);

    while let Some(idx) = queue.pop_front() {
        let x = (idx % wu) as u32;
        let y = (idx / wu) as u32;
        to_fill.push([x, y]);

        let x0 = x.saturating_sub(1);
        let x1 = (x + 1).min(w - 1);
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(h - 1);
        for ny in y0..=y1 {
            for nx in x0..=x1 {
                if !eight_connected && nx != x && ny != y {
                    continue;
                }
                let n_idx = ny as usize * wu + nx as usize;
                if !visited[n_idx] && pixel_within_tolerance(plane, nx, ny, seed_idx, tolerance) {
                    visited[n_idx] = true;
                    queue.push_back(n_idx);
                }
            }
        }
    }

    for [x, y] in to_fill {
        set_pixel_rgb(plane, x, y, rgb);
    }
}

#[inline]
fn paste_op_u8(d: u8, s: u8, mode: PasteMode) -> u8 {
    match mode {
        PasteMode::Copy | PasteMode::TransparentWhite | PasteMode::TransparentZero => s,
        PasteMode::Blend => ((u16::from(d) + u16::from(s)) / 2) as u8,
        PasteMode::Difference => d.abs_diff(s),
        PasteMode::And => d & s,
        PasteMode::Or => d | s,
        PasteMode::Xor => d ^ s,
        PasteMode::Add => d.saturating_add(s),
        PasteMode::Subtract => d.saturating_sub(s),
        PasteMode::Multiply => (u16::from(d) * u16::from(s)).min(255) as u8,
        PasteMode::Min => d.min(s),
        PasteMode::Max => d.max(s),
    }
}

#[inline]
fn paste_op_u16(d: u16, s: u16, mode: PasteMode) -> u16 {
    match mode {
        PasteMode::Copy | PasteMode::TransparentWhite | PasteMode::TransparentZero => s,
        PasteMode::Blend => ((u32::from(d) + u32::from(s)) / 2) as u16,
        PasteMode::Difference => d.abs_diff(s),
        PasteMode::And => d & s,
        PasteMode::Or => d | s,
        PasteMode::Xor => d ^ s,
        PasteMode::Add => d.saturating_add(s),
        PasteMode::Subtract => d.saturating_sub(s),
        PasteMode::Multiply => (u32::from(d) * u32::from(s)).min(u32::from(u16::MAX)) as u16,
        PasteMode::Min => d.min(s),
        PasteMode::Max => d.max(s),
    }
}

#[inline]
fn paste_op_f32(d: f32, s: f32, mode: PasteMode) -> f32 {
    match mode {
        PasteMode::Copy | PasteMode::TransparentWhite | PasteMode::TransparentZero => s,
        PasteMode::Blend => (d + s) * 0.5,
        PasteMode::Difference => (d - s).abs(),
        PasteMode::And => {
            if d.is_finite() && s.is_finite() {
                ((d as i64) & (s as i64)) as f32
            } else {
                d
            }
        }
        PasteMode::Or => {
            if d.is_finite() && s.is_finite() {
                ((d as i64) | (s as i64)) as f32
            } else {
                d
            }
        }
        PasteMode::Xor => {
            if d.is_finite() && s.is_finite() {
                ((d as i64) ^ (s as i64)) as f32
            } else {
                d
            }
        }
        PasteMode::Add => d + s,
        PasteMode::Subtract => d - s,
        PasteMode::Multiply => d * s,
        PasteMode::Min => {
            if d.is_nan() {
                s
            } else if s.is_nan() {
                d
            } else {
                d.min(s)
            }
        }
        PasteMode::Max => {
            if d.is_nan() {
                s
            } else if s.is_nan() {
                d
            } else {
                d.max(s)
            }
        }
    }
}

/// Paste `src` onto `dst` at `origin` using `mode`. Preserves destination alpha for blending/logic modes.
pub fn paste_with_mode(
    dst: &mut Plane,
    src: &Plane,
    origin: [u32; 2],
    mode: PasteMode,
) -> Result<(), ImageError> {
    let (dw, dh, dk) = validate_plane(dst)?;
    let (sw, sh, sk) = validate_plane(src)?;
    if dk != sk {
        return Err(invalid("paste requires matching pixel types"));
    }
    let ox = origin[0] as usize;
    let oy = origin[1] as usize;
    let copy_w = (sw as usize).min((dw as usize).saturating_sub(ox));
    let copy_h = (sh as usize).min((dh as usize).saturating_sub(oy));
    if copy_w == 0 || copy_h == 0 {
        return Err(invalid("paste position is outside the destination plane"));
    }
    let dwu = dw as usize;
    let swu = sw as usize;

    macro_rules! run_paste_scalar {
        ($d:expr, $s:expr, $op:expr, $white:expr, $zero:expr) => {
            for r in 0..copy_h {
                for c in 0..copy_w {
                    let di = (oy + r) * dwu + (ox + c);
                    let si = r * swu + c;
                    let sv = $s[si];
                    let skip = (mode == PasteMode::TransparentWhite && sv == $white)
                        || (mode == PasteMode::TransparentZero && sv == $zero);
                    if !skip {
                        $d[di] = $op($d[di], sv, mode);
                    }
                }
            }
        };
    }

    macro_rules! run_paste_vec {
        ($d:expr, $s:expr, $stride:expr, $op:expr, $white:expr, $zero:expr) => {{
            let stride = $stride;
            for r in 0..copy_h {
                for c in 0..copy_w {
                    let di = ((oy + r) * dwu + (ox + c)) * stride;
                    let si = (r * swu + c) * stride;
                    let sr = $s[si];
                    let sg = $s[si + 1];
                    let sb = $s[si + 2];
                    let skip = (mode == PasteMode::TransparentWhite
                        && sr == $white
                        && sg == $white
                        && sb == $white)
                        || (mode == PasteMode::TransparentZero
                            && sr == $zero
                            && sg == $zero
                            && sb == $zero);
                    if !skip {
                        for ch in 0..3 {
                            $d[di + ch] = $op($d[di + ch], $s[si + ch], mode);
                        }
                        if stride == 4 && mode == PasteMode::Copy {
                            $d[di + 3] = $s[si + 3];
                        }
                    }
                }
            }
        }};
    }

    match (&mut dst.samples, &src.samples) {
        (Samples::Gray8(d), Samples::Gray8(s)) => run_paste_scalar!(d, s, paste_op_u8, 255u8, 0u8),
        (Samples::Gray16(d), Samples::Gray16(s)) => {
            run_paste_scalar!(d, s, paste_op_u16, u16::MAX, 0u16)
        }
        (Samples::Gray32(d), Samples::Gray32(s)) => {
            run_paste_scalar!(d, s, paste_op_f32, 255.0f32, 0.0f32)
        }
        (Samples::Rgb8(d), Samples::Rgb8(s)) => run_paste_vec!(d, s, 3, paste_op_u8, 255u8, 0u8),
        (Samples::Rgb16(d), Samples::Rgb16(s)) => {
            run_paste_vec!(d, s, 3, paste_op_u16, u16::MAX, 0u16)
        }
        (Samples::Rgba8(d), Samples::Rgba8(s)) => run_paste_vec!(d, s, 4, paste_op_u8, 255u8, 0u8),
        (Samples::Rgba16(d), Samples::Rgba16(s)) => {
            run_paste_vec!(d, s, 4, paste_op_u16, u16::MAX, 0u16)
        }
        _ => unreachable!("validated matching pixel types"),
    }

    Ok(())
}

fn fill_triangle_rgb(plane: &mut Plane, a: [f64; 2], b: [f64; 2], c: [f64; 2], rgb: [u8; 3]) {
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i64;
    let max_x = a[0]
        .max(b[0])
        .max(c[0])
        .ceil()
        .min(f64::from(plane.width - 1)) as i64;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i64;
    let max_y = a[1]
        .max(b[1])
        .max(c[1])
        .ceil()
        .min(f64::from(plane.height - 1)) as i64;
    if min_x > max_x || min_y > max_y {
        return;
    }

    let edge = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| -> f64 {
        (r[0] - p[0]) * (q[1] - p[1]) - (r[1] - p[1]) * (q[0] - p[0])
    };
    let area = edge(a, b, c);
    if area.abs() > 1e-6 {
        let sign = area.signum();
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let p = [x as f64, y as f64];
                if edge(a, b, p) * sign >= -1e-6
                    && edge(b, c, p) * sign >= -1e-6
                    && edge(c, a, p) * sign >= -1e-6
                {
                    set_pixel_rgb(plane, x as u32, y as u32, rgb);
                }
            }
        }
    }
    paint_brush_stroke(plane, a, b, 0.0, rgb);
    paint_brush_stroke(plane, a, c, 0.0, rgb);
    paint_brush_stroke(plane, b, c, 0.0, rgb);
}

/// Draw an arrow from `p0` to `p1` with shaft `width` and triangular arrowhead `head_size`.
pub fn draw_arrow(
    plane: &mut Plane,
    p0: [f64; 2],
    p1: [f64; 2],
    width: u32,
    head_size: f64,
    rgb: [u8; 3],
) {
    if validate_plane(plane).is_err()
        || width == 0
        || !p0[0].is_finite()
        || !p0[1].is_finite()
        || !p1[0].is_finite()
        || !p1[1].is_finite()
        || !head_size.is_finite()
    {
        return;
    }

    let radius = (f64::from(width) - 1.0) * 0.5;
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let len = dx.hypot(dy);
    if len < 1e-9 {
        paint_brush_stroke(plane, p0, p0, radius, rgb);
        return;
    }

    if head_size <= 0.0 {
        paint_brush_stroke(plane, p0, p1, radius, rgb);
        return;
    }

    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;
    let h_len = head_size.min(len);
    let h_half = (h_len * 0.5).max(radius + 0.5);
    let base = [p1[0] - ux * h_len, p1[1] - uy * h_len];
    let w1 = [base[0] + nx * h_half, base[1] + ny * h_half];
    let w2 = [base[0] - nx * h_half, base[1] - ny * h_half];

    paint_brush_stroke(plane, p0, base, radius, rgb);
    fill_triangle_rgb(plane, p1, w1, w2, rgb);
}

// ============================================================================
// Built-in 5x7 ASCII Bitmap Font (0x20..=0x7E)
// ============================================================================

/// Row-major 5-bit-wide × 7-row-tall ASCII glyphs for printable characters `0x20..=0x7E`.
#[rustfmt::skip]
const FONT_5X7: [[u8; 7]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // 0x20 ' '
    [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04], // 0x21 '!'
    [0x0A, 0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00], // 0x22 '"'
    [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A], // 0x23 '#'
    [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04], // 0x24 '$'
    [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03], // 0x25 '%'
    [0x08, 0x14, 0x14, 0x08, 0x15, 0x12, 0x0D], // 0x26 '&'
    [0x0C, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00], // 0x27 '\''
    [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02], // 0x28 '('
    [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08], // 0x29 ')'
    [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00], // 0x2A '*'
    [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // 0x2B '+'
    [0x00, 0x00, 0x00, 0x00, 0x0C, 0x04, 0x08], // 0x2C ','
    [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00], // 0x2D '-'
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C], // 0x2E '.'
    [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10], // 0x2F '/'
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0x30 '0'
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 0x31 '1'
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F], // 0x32 '2'
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E], // 0x33 '3'
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 0x34 '4'
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 0x35 '5'
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 0x36 '6'
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 0x37 '7'
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 0x38 '8'
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 0x39 '9'
    [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00], // 0x3A ':'
    [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x04, 0x08], // 0x3B ';'
    [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02], // 0x3C '<'
    [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00], // 0x3D '='
    [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08], // 0x3E '>'
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04], // 0x3F '?'
    [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E], // 0x40 '@'
    [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // 0x41 'A'
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E], // 0x42 'B'
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E], // 0x43 'C'
    [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C], // 0x44 'D'
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F], // 0x45 'E'
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10], // 0x46 'F'
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F], // 0x47 'G'
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // 0x48 'H'
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // 0x49 'I'
    [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C], // 0x4A 'J'
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11], // 0x4B 'K'
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F], // 0x4C 'L'
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11], // 0x4D 'M'
    [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11], // 0x4E 'N'
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // 0x4F 'O'
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10], // 0x50 'P'
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D], // 0x51 'Q'
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11], // 0x52 'R'
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E], // 0x53 'S'
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04], // 0x54 'T'
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // 0x55 'U'
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04], // 0x56 'V'
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A], // 0x57 'W'
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11], // 0x58 'X'
    [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04], // 0x59 'Y'
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F], // 0x5A 'Z'
    [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E], // 0x5B '['
    [0x10, 0x10, 0x08, 0x04, 0x02, 0x01, 0x01], // 0x5C '\'
    [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E], // 0x5D ']'
    [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00], // 0x5E '^'
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F], // 0x5F '_'
    [0x08, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00], // 0x60 '`'
    [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F], // 0x61 'a'
    [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1E], // 0x62 'b'
    [0x00, 0x00, 0x0E, 0x10, 0x10, 0x11, 0x0E], // 0x63 'c'
    [0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F], // 0x64 'd'
    [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E], // 0x65 'e'
    [0x06, 0x09, 0x08, 0x1C, 0x08, 0x08, 0x08], // 0x66 'f'
    [0x00, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x0E], // 0x67 'g'
    [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11], // 0x68 'h'
    [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E], // 0x69 'i'
    [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C], // 0x6A 'j'
    [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12], // 0x6B 'k'
    [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // 0x6C 'l'
    [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11], // 0x6D 'm'
    [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11], // 0x6E 'n'
    [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E], // 0x6F 'o'
    [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10], // 0x70 'p'
    [0x00, 0x00, 0x0D, 0x13, 0x0F, 0x01, 0x01], // 0x71 'q'
    [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10], // 0x72 'r'
    [0x00, 0x00, 0x0E, 0x10, 0x0E, 0x01, 0x1E], // 0x73 's'
    [0x08, 0x08, 0x1C, 0x08, 0x08, 0x09, 0x06], // 0x74 't'
    [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D], // 0x75 'u'
    [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04], // 0x76 'v'
    [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A], // 0x77 'w'
    [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11], // 0x78 'x'
    [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E], // 0x79 'y'
    [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F], // 0x7A 'z'
    [0x02, 0x04, 0x04, 0x08, 0x04, 0x04, 0x02], // 0x7B '{'
    [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04], // 0x7C '|'
    [0x08, 0x04, 0x04, 0x02, 0x04, 0x04, 0x08], // 0x7D '}'
    [0x08, 0x15, 0x02, 0x00, 0x00, 0x00, 0x00], // 0x7E '~'
];

/// Render ASCII `text` using the built-in 5×7 bitmap font at `(x, y)` scaled by `scale`.
pub fn draw_bitmap_text(plane: &mut Plane, x: u32, y: u32, text: &str, scale: u32, rgb: [u8; 3]) {
    if validate_plane(plane).is_err() || scale == 0 || text.is_empty() {
        return;
    }
    let scale64 = u64::from(scale);
    let mut cx = u64::from(x);
    let mut cy = u64::from(y);
    let origin_x = u64::from(x);
    let w64 = u64::from(plane.width);
    let h64 = u64::from(plane.height);

    for ch in text.chars() {
        if ch == '\n' {
            cx = origin_x;
            cy = cy.saturating_add(8 * scale64);
            continue;
        }
        let code = ch as u32;
        let glyph_idx = if (0x20..=0x7E).contains(&code) {
            (code - 0x20) as usize
        } else {
            (b'?' - 0x20) as usize
        };
        let glyph = &FONT_5X7[glyph_idx];
        for (row_idx, &row_bits) in glyph.iter().enumerate() {
            for col_idx in 0..5u64 {
                if (row_bits & (1 << (4 - col_idx))) != 0 {
                    let bx = cx.saturating_add(col_idx * scale64);
                    let by = cy.saturating_add(row_idx as u64 * scale64);
                    if bx < w64 && by < h64 {
                        let ex = bx.saturating_add(scale64).min(w64) as u32;
                        let ey = by.saturating_add(scale64).min(h64) as u32;
                        fill_rect_rgb(plane, bx as u32, by as u32, ex, ey, rgb);
                    }
                }
            }
        }
        cx = cx.saturating_add(6 * scale64);
    }
}

fn format_clean_float(val: f64) -> String {
    if (val - val.round()).abs() < 1e-9 && val.abs() < 1e12 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn anchor_box_origin(
    plane_w: u32,
    plane_h: u32,
    box_w: u32,
    box_h: u32,
    anchor: Anchor,
) -> (u32, u32) {
    let margin = 4u32
        .min(plane_w.saturating_sub(box_w) / 2)
        .min(plane_h.saturating_sub(box_h) / 2);
    let (ax, ay) = anchor_axes(anchor);
    let bx = match ax {
        0 => margin,
        1 => plane_w.saturating_sub(box_w) / 2,
        _ => plane_w.saturating_sub(box_w + margin),
    };
    let by = match ay {
        0 => margin,
        1 => plane_h.saturating_sub(box_h) / 2,
        _ => plane_h.saturating_sub(box_h + margin),
    };
    (bx, by)
}

/// Draw a physical scale bar onto `plane` using optional `Calibration` and `ScaleBarOptions`.
pub fn draw_scale_bar(plane: &mut Plane, cal: Option<&Calibration>, opts: &ScaleBarOptions) {
    if validate_plane(plane).is_err()
        || !opts.width_units.is_finite()
        || opts.width_units <= 0.0
        || opts.height_px == 0
    {
        return;
    }

    let (px_w, unit) = match cal {
        Some(c) if c.pixels_per_unit_x.0 > 0 && c.pixels_per_unit_x.1 > 0 => {
            (c.pixel_size().0, c.unit.as_str())
        }
        _ => (1.0, "px"),
    };
    let bar_w = ((opts.width_units / px_w).round() as u32).clamp(1, plane.width);
    let bar_h = opts.height_px.min(plane.height);

    let show_text = !opts.hide_text && opts.font_scale > 0;
    let label = if show_text {
        let num = format_clean_float(opts.width_units);
        if unit.is_empty() {
            num
        } else {
            format!("{num} {unit}")
        }
    } else {
        String::new()
    };

    let text_len = label.chars().count() as u32;
    let text_w = if show_text && text_len > 0 {
        (text_len * 6 - 1).saturating_mul(opts.font_scale)
    } else {
        0
    };
    let text_h = if show_text {
        7u32.saturating_mul(opts.font_scale)
    } else {
        0
    };
    let gap = if show_text {
        2u32.saturating_mul(opts.font_scale)
    } else {
        0
    };
    let pad = if opts.bg_color.is_some() { 2 } else { 0 };
    let content_w = bar_w.max(text_w);
    let content_h = bar_h.saturating_add(if show_text { text_h + gap } else { 0 });
    let box_w = content_w.saturating_add(2 * pad).min(plane.width);
    let box_h = content_h.saturating_add(2 * pad).min(plane.height);

    let (box_x, box_y) = anchor_box_origin(plane.width, plane.height, box_w, box_h, opts.location);
    if let Some(bg) = opts.bg_color {
        fill_rect_rgb(plane, box_x, box_y, box_x + box_w, box_y + box_h, bg);
    }

    let bar_x = box_x + box_w.saturating_sub(bar_w) / 2;
    let bar_y = box_y + pad.min(box_h.saturating_sub(bar_h));
    fill_rect_rgb(
        plane,
        bar_x,
        bar_y,
        bar_x + bar_w,
        bar_y + bar_h,
        opts.color,
    );

    if show_text {
        let text_x = box_x + box_w.saturating_sub(text_w) / 2;
        let text_y = bar_y.saturating_add(bar_h).saturating_add(gap);
        draw_bitmap_text(plane, text_x, text_y, &label, opts.font_scale, opts.color);
    }
}

/// Draw a vertical LUT calibration bar with `min` and `max` labels anchored at `location`.
pub fn draw_calibration_bar(
    plane: &mut Plane,
    min: f64,
    max: f64,
    lut: &[[u8; 3]; 256],
    location: Anchor,
) {
    if validate_plane(plane).is_err() || !min.is_finite() || !max.is_finite() {
        return;
    }
    let w = plane.width;
    let h = plane.height;
    let bar_h = ((h * 60) / 100).clamp(16, 256).min(h).max(1);
    let bar_w = (w / 16).clamp(6, 20).min(w).max(1);

    let max_label = format_clean_float(max);
    let min_label = format_clean_float(min);
    let max_text_len = max_label.chars().count().max(min_label.chars().count()) as u32;
    let text_w = if max_text_len > 0 {
        max_text_len * 6 - 1
    } else {
        0
    };
    let show_labels = bar_h >= 16 && bar_w + 4 + text_w <= w;

    let pad = 2u32;
    let content_w = if show_labels {
        bar_w + 4 + text_w
    } else {
        bar_w
    };
    let box_w = (content_w + 2 * pad).min(w);
    let box_h = (bar_h + 2 * pad).min(h);
    let (box_x, box_y) = anchor_box_origin(w, h, box_w, box_h, location);

    fill_rect_rgb(plane, box_x, box_y, box_x + box_w, box_y + box_h, [0, 0, 0]);
    let bar_x = box_x + pad.min(box_w.saturating_sub(bar_w));
    let bar_y = box_y + pad.min(box_h.saturating_sub(bar_h));

    for row in 0..bar_h {
        let lut_idx = if bar_h <= 1 {
            255
        } else {
            (((bar_h - 1 - row) as usize) * 255 + (bar_h as usize - 1) / 2) / (bar_h as usize - 1)
        };
        let color = lut[lut_idx];
        fill_rect_rgb(
            plane,
            bar_x,
            bar_y + row,
            bar_x + bar_w,
            bar_y + row + 1,
            color,
        );
    }

    if show_labels {
        let label_x = bar_x + bar_w + 4;
        draw_bitmap_text(plane, label_x, bar_y, &max_label, 1, [255, 255, 255]);
        let min_y = bar_y + bar_h.saturating_sub(7);
        draw_bitmap_text(plane, label_x, min_y, &min_label, 1, [255, 255, 255]);
    }
}
