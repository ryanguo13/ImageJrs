//! Extended filters, noise, contrast, background subtraction, math macro, and binary tools.

use crate::raster::checked_pixels;
use crate::{ImageError, Plane, Point, Samples, Selection};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};
use std::f64::consts::PI;

const MAX_RADIUS: f64 = 512.0;

fn invalid(reason: impl Into<String>) -> ImageError {
    ImageError::Unsupported(reason.into())
}

fn validate_plane(plane: &Plane) -> Result<(usize, usize), ImageError> {
    let count = checked_pixels(plane.width(), plane.height())?;
    let expected = match plane.samples() {
        Samples::Gray8(_) | Samples::Gray16(_) | Samples::Gray32(_) => count,
        Samples::Rgb8(_) | Samples::Rgb16(_) => count * 3,
        Samples::Rgba8(_) | Samples::Rgba16(_) => count * 4,
    };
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
    Ok((plane.width() as usize, plane.height() as usize))
}

fn validate_radius(radius: f64) -> Result<(), ImageError> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err(invalid("radius must be finite and positive"));
    }
    if radius > MAX_RADIUS {
        return Err(ImageError::ResourceLimit(format!(
            "radius {radius} exceeds limit {MAX_RADIUS}"
        )));
    }
    Ok(())
}

fn selected(selection: Option<&Selection>, width: u32, index: usize) -> bool {
    selection.is_none_or(|shape| shape.contains(index as u32 % width, index as u32 / width))
}

#[inline]
fn clamp_u8(value: f64) -> u8 {
    if value.is_nan() {
        0
    } else {
        value.round().clamp(0.0, 255.0) as u8
    }
}

#[inline]
fn clamp_u16(value: f64) -> u16 {
    if value.is_nan() {
        0
    } else {
        value.round().clamp(0.0, 65535.0) as u16
    }
}

#[inline]
fn clamp_coord(pos: isize, len: usize) -> usize {
    pos.clamp(0, len as isize - 1) as usize
}

fn map_channels(
    plane: &Plane,
    sel: Option<&Selection>,
    op: impl Fn(&[f64], &mut [f64], usize, usize),
) -> Result<Plane, ImageError> {
    let (w, h) = validate_plane(plane)?;
    let count = w * h;
    let width_u32 = plane.width();

    let run_single = |input: Vec<f64>| -> Vec<f64> {
        let mut output = input.clone();
        op(&input, &mut output, w, h);
        if sel.is_some() {
            for (idx, val) in output.iter_mut().enumerate() {
                if !selected(sel, width_u32, idx) {
                    *val = input[idx];
                }
            }
        }
        output
    };

    let samples = match plane.samples() {
        Samples::Gray8(vals) => {
            let out = run_single(vals.iter().map(|&v| f64::from(v)).collect());
            Samples::Gray8(out.into_iter().map(clamp_u8).collect())
        }
        Samples::Gray16(vals) => {
            let out = run_single(vals.iter().map(|&v| f64::from(v)).collect());
            Samples::Gray16(out.into_iter().map(clamp_u16).collect())
        }
        Samples::Gray32(vals) => {
            let out = run_single(vals.iter().map(|&v| f64::from(v)).collect());
            Samples::Gray32(out.into_iter().map(|v| v as f32).collect())
        }
        Samples::Rgb8(vals) => Samples::Rgb8(map_rgb_channels(
            vals,
            3,
            count,
            f64::from,
            clamp_u8,
            &run_single,
        )),
        Samples::Rgb16(vals) => Samples::Rgb16(map_rgb_channels(
            vals,
            3,
            count,
            f64::from,
            clamp_u16,
            &run_single,
        )),
        Samples::Rgba8(vals) => Samples::Rgba8(map_rgb_channels(
            vals,
            4,
            count,
            f64::from,
            clamp_u8,
            &run_single,
        )),
        Samples::Rgba16(vals) => Samples::Rgba16(map_rgb_channels(
            vals,
            4,
            count,
            f64::from,
            clamp_u16,
            &run_single,
        )),
    };
    Plane::from_samples(plane.width(), plane.height(), samples)
}

fn map_rgb_channels<T: Copy>(
    values: &[T],
    stride: usize,
    count: usize,
    to_f64: impl Fn(T) -> f64,
    from_f64: impl Fn(f64) -> T,
    run: &impl Fn(Vec<f64>) -> Vec<f64>,
) -> Vec<T> {
    let mut out = values.to_vec();
    for ch in 0..3 {
        let mut channel = Vec::with_capacity(count);
        for px in values.chunks_exact(stride) {
            channel.push(to_f64(px[ch]));
        }
        let mapped = run(channel);
        for (dst, val) in out.chunks_exact_mut(stride).zip(mapped) {
            dst[ch] = from_f64(val);
        }
    }
    out
}

fn binary_slice(plane: &Plane) -> Result<(&[u8], usize, usize), ImageError> {
    let (w, h) = validate_plane(plane)?;
    match plane.samples() {
        Samples::Gray8(values) if values.iter().all(|&v| matches!(v, 0 | 255)) => {
            Ok((values.as_slice(), w, h))
        }
        _ => Err(invalid("expected an 8-bit binary image")),
    }
}

// ============================================================================
// 1. Spatial Convolutions
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn convolve_kernel_slice(
    input: &[f64],
    output: &mut [f64],
    w: usize,
    h: usize,
    kernel: &[f64],
    kw: usize,
    kh: usize,
    scale: f64,
) {
    let rx = (kw / 2) as isize;
    let ry = (kh / 2) as isize;
    for y in 0..h {
        let yi = y as isize;
        for x in 0..w {
            let idx = y * w + x;
            let center = input[idx];
            if !center.is_finite() {
                output[idx] = center;
                continue;
            }
            let xi = x as isize;
            let mut sum = 0.0;
            for ky in 0..kh {
                let sy = clamp_coord(yi + ky as isize - ry, h);
                let row = sy * w;
                let krow = ky * kw;
                for kx in 0..kw {
                    let sx = clamp_coord(xi + kx as isize - rx, w);
                    let sample = input[row + sx];
                    let val = if sample.is_finite() { sample } else { center };
                    sum += val * kernel[krow + kx];
                }
            }
            output[idx] = sum * scale;
        }
    }
}

/// 3x3 uniform mean smoothing filter.
pub fn smooth_3x3(plane: &Plane, sel: Option<&Selection>) -> Result<Plane, ImageError> {
    const KERNEL: [f64; 9] = [1.0; 9];
    convolve(plane, &KERNEL, 3, 3, true, sel)
}

/// Classic ImageJ 3x3 sharpening filter (`[-1,-1,-1,-1,12,-1,-1,-1,-1] / 4`).
pub fn sharpen_3x3(plane: &Plane, sel: Option<&Selection>) -> Result<Plane, ImageError> {
    const KERNEL: [f64; 9] = [-1.0, -1.0, -1.0, -1.0, 12.0, -1.0, -1.0, -1.0, -1.0];
    convolve(plane, &KERNEL, 3, 3, true, sel)
}

/// 3x3 Sobel gradient magnitude `sqrt(gx^2 + gy^2)`.
pub fn find_edges_sobel(plane: &Plane, sel: Option<&Selection>) -> Result<Plane, ImageError> {
    map_channels(plane, sel, |input, output, w, h| {
        for y in 0..h {
            let ym = clamp_coord(y as isize - 1, h) * w;
            let y0 = y * w;
            let yp = clamp_coord(y as isize + 1, h) * w;
            for x in 0..w {
                let idx = y0 + x;
                let center = input[idx];
                if !center.is_finite() {
                    output[idx] = center;
                    continue;
                }
                let xm = clamp_coord(x as isize - 1, w);
                let xp = clamp_coord(x as isize + 1, w);
                let s = |row: usize, col: usize| -> f64 {
                    let v = input[row + col];
                    if v.is_finite() {
                        v
                    } else {
                        center
                    }
                };
                let p1 = s(ym, xm);
                let p2 = s(ym, x);
                let p3 = s(ym, xp);
                let p4 = s(y0, xm);
                let p6 = s(y0, xp);
                let p7 = s(yp, xm);
                let p8 = s(yp, x);
                let p9 = s(yp, xp);
                let gx = (p3 + 2.0 * p6 + p9) - (p1 + 2.0 * p4 + p7);
                let gy = (p7 + 2.0 * p8 + p9) - (p1 + 2.0 * p2 + p3);
                output[idx] = gx.hypot(gy);
            }
        }
    })
}

/// General 2D spatial convolution with odd positive kernel dimensions.
pub fn convolve(
    plane: &Plane,
    kernel: &[f64],
    kw: usize,
    kh: usize,
    normalize: bool,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    if kw == 0 || kh == 0 || kw % 2 == 0 || kh % 2 == 0 {
        return Err(invalid("kernel dimensions must be odd and positive"));
    }
    if kw.checked_mul(kh) != Some(kernel.len()) {
        return Err(invalid("kernel length must equal kw * kh"));
    }
    if kernel.iter().any(|k| !k.is_finite()) {
        return Err(invalid("kernel weights must be finite"));
    }
    let scale = if normalize {
        let sum: f64 = kernel.iter().sum();
        if sum.abs() > 1e-12 {
            1.0 / sum
        } else {
            1.0
        }
    } else {
        1.0
    };
    map_channels(plane, sel, |input, output, w, h| {
        convolve_kernel_slice(input, output, w, h, kernel, kw, kh, scale);
    })
}

// ============================================================================
// 2. Circular-Mask & Advanced Filters
// ============================================================================

fn circular_offsets(radius: f64) -> Vec<(isize, isize)> {
    let effective_radius = if (1.5..1.75).contains(&radius) {
        1.75
    } else if (2.5..2.85).contains(&radius) {
        2.85
    } else {
        radius
    };
    let radius_sq = (effective_radius * effective_radius).floor() + 1.0;
    let limit = (radius_sq + 1e-10).sqrt() as isize;
    let mut offsets = Vec::new();
    for dy in -limit..=limit {
        for dx in -limit..=limit {
            if (dx * dx + dy * dy) as f64 <= radius_sq {
                offsets.push((dx, dy));
            }
        }
    }
    offsets
}

/// Circular-mask mean filter.
pub fn mean_filter(
    plane: &Plane,
    radius: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(radius)?;
    let offsets = circular_offsets(radius);
    map_channels(plane, sel, |input, output, w, h| {
        for y in 0..h {
            let yi = y as isize;
            for x in 0..w {
                let idx = y * w + x;
                if !input[idx].is_finite() {
                    output[idx] = input[idx];
                    continue;
                }
                let xi = x as isize;
                let mut sum = 0.0;
                let mut count = 0usize;
                for &(dx, dy) in &offsets {
                    let sx = clamp_coord(xi + dx, w);
                    let sy = clamp_coord(yi + dy, h);
                    let v = input[sy * w + sx];
                    if v.is_finite() {
                        sum += v;
                        count += 1;
                    }
                }
                output[idx] = if count > 0 {
                    sum / count as f64
                } else {
                    input[idx]
                };
            }
        }
    })
}

fn rank_extrema(
    input: &[f64],
    output: &mut [f64],
    w: usize,
    h: usize,
    offsets: &[(isize, isize)],
    find_max: bool,
) {
    for y in 0..h {
        let yi = y as isize;
        for x in 0..w {
            let idx = y * w + x;
            if !input[idx].is_finite() {
                output[idx] = input[idx];
                continue;
            }
            let xi = x as isize;
            let mut best = if find_max {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
            let mut found = false;
            for &(dx, dy) in offsets {
                let sx = clamp_coord(xi + dx, w);
                let sy = clamp_coord(yi + dy, h);
                let v = input[sy * w + sx];
                if v.is_finite() {
                    best = if find_max { best.max(v) } else { best.min(v) };
                    found = true;
                }
            }
            output[idx] = if found { best } else { input[idx] };
        }
    }
}

/// Circular-mask minimum (grayscale erosion) filter.
pub fn min_filter(
    plane: &Plane,
    radius: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(radius)?;
    let offsets = circular_offsets(radius);
    map_channels(plane, sel, |input, output, w, h| {
        rank_extrema(input, output, w, h, &offsets, false);
    })
}

/// Circular-mask maximum (grayscale dilation) filter.
pub fn max_filter(
    plane: &Plane,
    radius: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(radius)?;
    let offsets = circular_offsets(radius);
    map_channels(plane, sel, |input, output, w, h| {
        rank_extrema(input, output, w, h, &offsets, true);
    })
}

/// Circular-mask local population variance filter (Welford online algorithm).
pub fn variance_filter(
    plane: &Plane,
    radius: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(radius)?;
    let offsets = circular_offsets(radius);
    map_channels(plane, sel, |input, output, w, h| {
        for y in 0..h {
            let yi = y as isize;
            for x in 0..w {
                let idx = y * w + x;
                if !input[idx].is_finite() {
                    output[idx] = input[idx];
                    continue;
                }
                let xi = x as isize;
                let mut count = 0usize;
                let mut mean = 0.0;
                let mut m2 = 0.0;
                for &(dx, dy) in &offsets {
                    let sx = clamp_coord(xi + dx, w);
                    let sy = clamp_coord(yi + dy, h);
                    let v = input[sy * w + sx];
                    if v.is_finite() {
                        count += 1;
                        let delta = v - mean;
                        mean += delta / count as f64;
                        m2 += delta * (v - mean);
                    }
                }
                output[idx] = if count > 1 {
                    (m2 / count as f64).max(0.0)
                } else {
                    0.0
                };
            }
        }
    })
}

fn gaussian_kernel_1d(sigma: f64, accuracy: f64) -> Vec<f64> {
    let radius = (sigma * (-2.0 * accuracy.ln()).sqrt()).ceil().max(1.0) as isize;
    let mut weights: Vec<f64> = (-radius..=radius)
        .map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp())
        .collect();
    let mass: f64 = weights.iter().sum();
    if mass > 0.0 {
        for w in &mut weights {
            *w /= mass;
        }
    }
    weights
}

fn convolve_1d_axis(
    input: &[f64],
    output: &mut [f64],
    w: usize,
    h: usize,
    weights: &[f64],
    horizontal: bool,
    zero_sum: bool,
) {
    let radius = (weights.len() / 2) as isize;
    if horizontal {
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let idx = row + x;
                let center = input[idx];
                if !center.is_finite() {
                    output[idx] = center;
                    continue;
                }
                let xi = x as isize;
                let mut sum = 0.0;
                let mut w_sum = 0.0;
                let mut had_nonfinite = false;
                for (tap, &wt) in weights.iter().enumerate() {
                    let sx = clamp_coord(xi + tap as isize - radius, w);
                    let sample = input[row + sx];
                    if sample.is_finite() {
                        sum += sample * wt;
                        w_sum += wt;
                    } else if zero_sum {
                        sum += center * wt;
                    } else {
                        had_nonfinite = true;
                    }
                }
                output[idx] = if !zero_sum && had_nonfinite && w_sum > 1e-12 {
                    sum / w_sum
                } else {
                    sum
                };
            }
        }
    } else {
        for y in 0..h {
            let yi = y as isize;
            for x in 0..w {
                let idx = y * w + x;
                let center = input[idx];
                if !center.is_finite() {
                    output[idx] = center;
                    continue;
                }
                let mut sum = 0.0;
                let mut w_sum = 0.0;
                let mut had_nonfinite = false;
                for (tap, &wt) in weights.iter().enumerate() {
                    let sy = clamp_coord(yi + tap as isize - radius, h);
                    let sample = input[sy * w + x];
                    if sample.is_finite() {
                        sum += sample * wt;
                        w_sum += wt;
                    } else if zero_sum {
                        sum += center * wt;
                    } else {
                        had_nonfinite = true;
                    }
                }
                output[idx] = if !zero_sum && had_nonfinite && w_sum > 1e-12 {
                    sum / w_sum
                } else {
                    sum
                };
            }
        }
    }
}

fn gaussian_blur_slice(
    input: &[f64],
    output: &mut [f64],
    w: usize,
    h: usize,
    sigma: f64,
    acc: f64,
) {
    let weights = gaussian_kernel_1d(sigma, acc);
    let mut tmp = vec![0.0; input.len()];
    convolve_1d_axis(input, &mut tmp, w, h, &weights, true, false);
    convolve_1d_axis(&tmp, output, w, h, &weights, false, false);
}

fn gaussian_accuracy(plane: &Plane) -> f64 {
    match plane.samples() {
        Samples::Gray8(_) | Samples::Rgb8(_) | Samples::Rgba8(_) => 0.002,
        _ => 0.0002,
    }
}

/// Unsharp mask sharpening: `(img - weight * blur) / (1 - weight)` for `weight` in `0.1..=0.9`.
pub fn unsharp_mask(
    plane: &Plane,
    sigma: f64,
    weight: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(sigma)?;
    if !weight.is_finite() || !(0.1..=0.9).contains(&weight) {
        return Err(invalid("unsharp mask weight must be in 0.1..=0.9"));
    }
    let acc = gaussian_accuracy(plane);
    let inv = 1.0 / (1.0 - weight);
    map_channels(plane, sel, |input, output, w, h| {
        let mut blurred = vec![0.0; input.len()];
        gaussian_blur_slice(input, &mut blurred, w, h, sigma, acc);
        for i in 0..input.len() {
            if !input[i].is_finite() {
                output[i] = input[i];
            } else {
                output[i] = (input[i] - weight * blurred[i]) * inv;
            }
        }
    })
}

/// Morphological top-hat filter (`I - open(I)` when `!light_bg`, `close(I) - I` when `light_bg`).
pub fn top_hat(
    plane: &Plane,
    radius: f64,
    light_bg: bool,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(radius)?;
    let offsets = circular_offsets(radius);
    map_channels(plane, sel, |input, output, w, h| {
        let mut step1 = vec![0.0; input.len()];
        let mut step2 = vec![0.0; input.len()];
        if light_bg {
            rank_extrema(input, &mut step1, w, h, &offsets, true);
            rank_extrema(&step1, &mut step2, w, h, &offsets, false);
            for i in 0..input.len() {
                output[i] = if input[i].is_finite() {
                    step2[i] - input[i]
                } else {
                    input[i]
                };
            }
        } else {
            rank_extrema(input, &mut step1, w, h, &offsets, false);
            rank_extrema(&step1, &mut step2, w, h, &offsets, true);
            for i in 0..input.len() {
                output[i] = if input[i].is_finite() {
                    input[i] - step2[i]
                } else {
                    input[i]
                };
            }
        }
    })
}

/// Edge-preserving Kuwahara filter selecting the lowest-variance quadrant mean.
pub fn kuwahara(
    plane: &Plane,
    radius: usize,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    if radius == 0 {
        return Err(invalid("kuwahara radius must be > 0"));
    }
    if radius > 256 {
        return Err(ImageError::ResourceLimit(
            "kuwahara radius exceeds 256".into(),
        ));
    }
    let r = radius as isize;
    let quadrants = [(-r, 0, -r, 0), (0, r, -r, 0), (-r, 0, 0, r), (0, r, 0, r)];
    map_channels(plane, sel, |input, output, w, h| {
        for y in 0..h {
            let yi = y as isize;
            for x in 0..w {
                let idx = y * w + x;
                if !input[idx].is_finite() {
                    output[idx] = input[idx];
                    continue;
                }
                let xi = x as isize;
                let mut best_var = f64::INFINITY;
                let mut best_mean = input[idx];
                let mut has_best = false;
                for &(dx0, dx1, dy0, dy1) in &quadrants {
                    let mut count = 0usize;
                    let mut mean = 0.0;
                    let mut m2 = 0.0;
                    for dy in dy0..=dy1 {
                        let sy = clamp_coord(yi + dy, h);
                        let row = sy * w;
                        for dx in dx0..=dx1 {
                            let sx = clamp_coord(xi + dx, w);
                            let v = input[row + sx];
                            if v.is_finite() {
                                count += 1;
                                let delta = v - mean;
                                mean += delta / count as f64;
                                m2 += delta * (v - mean);
                            }
                        }
                    }
                    if count > 0 {
                        let var = (m2 / count as f64).max(0.0);
                        if !has_best || var < best_var {
                            best_var = var;
                            best_mean = mean;
                            has_best = true;
                        }
                    }
                }
                output[idx] = best_mean;
            }
        }
    })
}

/// Separable Laplacian of Gaussian (LoG) filter: `G''_x * G_y + G_x * G''_y`.
pub fn log_filter(plane: &Plane, sigma: f64, sel: Option<&Selection>) -> Result<Plane, ImageError> {
    validate_radius(sigma)?;
    let radius = (sigma * (-2.0 * 0.0002_f64.ln()).sqrt()).ceil().max(1.0) as isize;
    let mut g: Vec<f64> = (-radius..=radius)
        .map(|t| (-0.5 * (t as f64 / sigma).powi(2)).exp())
        .collect();
    let mass: f64 = g.iter().sum();
    if mass > 0.0 {
        for v in &mut g {
            *v /= mass;
        }
    }
    let s2 = sigma * sigma;
    let s4 = s2 * s2;
    let mut g2: Vec<f64> = (-radius..=radius)
        .zip(&g)
        .map(|(t, &gv)| (((t as f64).powi(2) - s2) / s4) * gv)
        .collect();
    let mean_g2 = g2.iter().sum::<f64>() / g2.len() as f64;
    for v in &mut g2 {
        *v -= mean_g2;
    }

    map_channels(plane, sel, |input, output, w, h| {
        let n = input.len();
        let mut tmp_x = vec![0.0; n];
        let mut term1 = vec![0.0; n];
        let mut term2 = vec![0.0; n];
        convolve_1d_axis(input, &mut tmp_x, w, h, &g2, true, true);
        convolve_1d_axis(&tmp_x, &mut term1, w, h, &g, false, false);

        convolve_1d_axis(input, &mut tmp_x, w, h, &g, true, false);
        convolve_1d_axis(&tmp_x, &mut term2, w, h, &g2, false, true);

        for i in 0..n {
            output[i] = if input[i].is_finite() {
                term1[i] + term2[i]
            } else {
                input[i]
            };
        }
    })
}

/// Difference of Gaussians (DoG) filter: `G(sigma1) - G(sigma2)`.
pub fn dog_filter(
    plane: &Plane,
    sigma1: f64,
    sigma2: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(sigma1)?;
    validate_radius(sigma2)?;
    let acc = gaussian_accuracy(plane);
    map_channels(plane, sel, |input, output, w, h| {
        let mut b1 = vec![0.0; input.len()];
        let mut b2 = vec![0.0; input.len()];
        gaussian_blur_slice(input, &mut b1, w, h, sigma1, acc);
        gaussian_blur_slice(input, &mut b2, w, h, sigma2, acc);
        for i in 0..input.len() {
            output[i] = if input[i].is_finite() {
                b1[i] - b2[i]
            } else {
                input[i]
            };
        }
    })
}

/// Edge-preserving bilateral filter with spatial and range Gaussian kernels.
pub fn bilateral_filter(
    plane: &Plane,
    spatial_sigma: f64,
    range_sigma: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(spatial_sigma)?;
    if !range_sigma.is_finite() || range_sigma <= 0.0 {
        return Err(invalid("range_sigma must be finite and positive"));
    }
    let r = (spatial_sigma * 2.5).ceil().clamp(1.0, 64.0) as isize;
    let inv_two_s2 = -0.5 / (spatial_sigma * spatial_sigma);
    let inv_two_r2 = -0.5 / (range_sigma * range_sigma);
    let r_sq = r * r;
    let mut spatial_taps = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = dx * dx + dy * dy;
            if d2 <= r_sq {
                spatial_taps.push((dx, dy, ((d2 as f64) * inv_two_s2).exp()));
            }
        }
    }

    map_channels(plane, sel, |input, output, w, h| {
        for y in 0..h {
            let yi = y as isize;
            for x in 0..w {
                let idx = y * w + x;
                let center = input[idx];
                if !center.is_finite() {
                    output[idx] = center;
                    continue;
                }
                let xi = x as isize;
                let mut w_sum = 0.0;
                let mut v_sum = 0.0;
                for &(dx, dy, sw) in &spatial_taps {
                    let sx = clamp_coord(xi + dx, w);
                    let sy = clamp_coord(yi + dy, h);
                    let sample = input[sy * w + sx];
                    if !sample.is_finite() {
                        continue;
                    }
                    let diff = sample - center;
                    let rw = (diff * diff * inv_two_r2).exp();
                    let wt = sw * rw;
                    w_sum += wt;
                    v_sum += wt * sample;
                }
                output[idx] = if w_sum > 0.0 { v_sum / w_sum } else { center };
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn clahe_channel(
    input: &[f64],
    w: usize,
    h: usize,
    block_size: usize,
    bins: usize,
    max_slope: f64,
    min_val: f64,
    max_val: f64,
) -> Vec<f64> {
    if max_val <= min_val {
        return input.to_vec();
    }
    let nx = w.div_ceil(block_size).max(1);
    let ny = h.div_ceil(block_size).max(1);
    let mut x_bounds = Vec::with_capacity(nx + 1);
    let mut cx = Vec::with_capacity(nx);
    for tx in 0..=nx {
        x_bounds.push(tx * w / nx);
    }
    for tx in 0..nx {
        cx.push(0.5 * (x_bounds[tx] as f64 + (x_bounds[tx + 1].saturating_sub(1)) as f64));
    }
    let mut y_bounds = Vec::with_capacity(ny + 1);
    let mut cy = Vec::with_capacity(ny);
    for ty in 0..=ny {
        y_bounds.push(ty * h / ny);
    }
    for ty in 0..ny {
        cy.push(0.5 * (y_bounds[ty] as f64 + (y_bounds[ty + 1].saturating_sub(1)) as f64));
    }

    let range = max_val - min_val;
    let bin_scale = (bins - 1) as f64 / range;
    let value_to_bin = |v: f64| -> usize {
        if bins == 1 {
            0
        } else {
            ((v - min_val) * bin_scale)
                .round()
                .clamp(0.0, (bins - 1) as f64) as usize
        }
    };

    let mut cdfs = vec![vec![0.0; bins]; nx * ny];
    for ty in 0..ny {
        for tx in 0..nx {
            let mut hist = vec![0.0_f64; bins];
            let mut total = 0usize;
            for y in y_bounds[ty]..y_bounds[ty + 1] {
                let row = y * w;
                for x in x_bounds[tx]..x_bounds[tx + 1] {
                    let v = input[row + x];
                    if v.is_finite() {
                        hist[value_to_bin(v)] += 1.0;
                        total += 1;
                    }
                }
            }
            if total == 0 {
                continue;
            }
            let total_f = total as f64;
            let clip = max_slope * total_f / bins as f64;
            // Iteratively clip excess above `clip` and redistribute uniformly.
            for _ in 0..24 {
                let mut excess = 0.0;
                for hval in &mut hist {
                    if *hval > clip {
                        excess += *hval - clip;
                        *hval = clip;
                    }
                }
                if excess <= 1e-9 {
                    break;
                }
                let add = excess / bins as f64;
                for hval in &mut hist {
                    *hval += add;
                }
            }
            // Assign any tiny residual without exceeding clip.
            let residual: f64 = hist
                .iter()
                .map(|&v| if v > clip { v - clip } else { 0.0 })
                .sum();
            if residual > 1e-12 {
                for hval in &mut hist {
                    if *hval > clip {
                        *hval = clip;
                    }
                }
                let headroom: f64 = hist.iter().map(|&v| (clip - v).max(0.0)).sum();
                if headroom > 0.0 {
                    let factor = (residual / headroom).min(1.0);
                    for hval in &mut hist {
                        let room = (clip - *hval).max(0.0);
                        *hval += room * factor;
                    }
                }
            }

            let cdf = &mut cdfs[ty * nx + tx];
            let mut cum = 0.0;
            for (b, &cnt) in hist.iter().enumerate() {
                // Midpoint CDF preserves identity when max_slope == 1.0.
                cdf[b] = ((cum + 0.5 * cnt) / total_f).clamp(0.0, 1.0);
                cum += cnt;
            }
        }
    }

    let mut out = input.to_vec();
    for y in 0..h {
        let yf = y as f64;
        let (ty0, ty1, wy) = interp_indices(&cy, yf);
        let row = y * w;
        for x in 0..w {
            let v = input[row + x];
            if !v.is_finite() {
                continue;
            }
            let xf = x as f64;
            let (tx0, tx1, wx) = interp_indices(&cx, xf);
            let b = value_to_bin(v);
            let c00 = cdfs[ty0 * nx + tx0][b];
            let c10 = cdfs[ty0 * nx + tx1][b];
            let c01 = cdfs[ty1 * nx + tx0][b];
            let c11 = cdfs[ty1 * nx + tx1][b];
            let top = c00 + (c10 - c00) * wx;
            let bot = c01 + (c11 - c01) * wx;
            let mapped = top + (bot - top) * wy;
            out[row + x] = min_val + mapped * range;
        }
    }
    out
}

fn interp_indices(centers: &[f64], pos: f64) -> (usize, usize, f64) {
    let n = centers.len();
    if n <= 1 || pos <= centers[0] {
        return (0, 0, 0.0);
    }
    if pos >= centers[n - 1] {
        return (n - 1, n - 1, 0.0);
    }
    let idx = centers.partition_point(|&c| c <= pos);
    let i0 = idx.saturating_sub(1);
    let i1 = idx.min(n - 1);
    let span = centers[i1] - centers[i0];
    let w = if span > 1e-12 {
        ((pos - centers[i0]) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (i0, i1, w)
}

/// Contrast Limited Adaptive Histogram Equalization (Zuiderveld 1994).
pub fn clahe(
    plane: &Plane,
    block_size: u32,
    bins: usize,
    max_slope: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    let (w, h) = validate_plane(plane)?;
    if block_size == 0 {
        return Err(invalid("block_size must be > 0"));
    }
    if bins == 0 {
        return Err(invalid("bins must be > 0"));
    }
    if bins > 65_536 {
        return Err(ImageError::ResourceLimit("bins exceeds 65536".into()));
    }
    if !max_slope.is_finite() || max_slope < 1.0 {
        return Err(invalid("max_slope must be finite and >= 1.0"));
    }
    let bs = block_size as usize;
    let width_u32 = plane.width();

    let apply_mask = |orig: &[f64], mapped: &mut [f64]| {
        if sel.is_some() {
            for (idx, val) in mapped.iter_mut().enumerate() {
                if !selected(sel, width_u32, idx) {
                    *val = orig[idx];
                }
            }
        }
    };

    let samples = match plane.samples() {
        Samples::Gray8(vals) => {
            let input: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
            let mut mapped = clahe_channel(&input, w, h, bs, bins, max_slope, 0.0, 255.0);
            apply_mask(&input, &mut mapped);
            Samples::Gray8(mapped.into_iter().map(clamp_u8).collect())
        }
        Samples::Gray16(vals) => {
            let input: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
            let mut mapped = clahe_channel(&input, w, h, bs, bins, max_slope, 0.0, 65535.0);
            apply_mask(&input, &mut mapped);
            Samples::Gray16(mapped.into_iter().map(clamp_u16).collect())
        }
        Samples::Gray32(vals) => {
            let input: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
            let (min_v, max_v) = finite_min_max(&input);
            let mut mapped = if min_v < max_v {
                clahe_channel(&input, w, h, bs, bins, max_slope, min_v, max_v)
            } else {
                input.clone()
            };
            apply_mask(&input, &mut mapped);
            Samples::Gray32(mapped.into_iter().map(|v| v as f32).collect())
        }
        Samples::Rgb8(vals) => Samples::Rgb8(clahe_color(
            vals,
            3,
            w,
            h,
            bs,
            bins,
            max_slope,
            255.0,
            sel,
            width_u32,
            f64::from,
            clamp_u8,
        )),
        Samples::Rgb16(vals) => Samples::Rgb16(clahe_color(
            vals,
            3,
            w,
            h,
            bs,
            bins,
            max_slope,
            65535.0,
            sel,
            width_u32,
            f64::from,
            clamp_u16,
        )),
        Samples::Rgba8(vals) => Samples::Rgba8(clahe_color(
            vals,
            4,
            w,
            h,
            bs,
            bins,
            max_slope,
            255.0,
            sel,
            width_u32,
            f64::from,
            clamp_u8,
        )),
        Samples::Rgba16(vals) => Samples::Rgba16(clahe_color(
            vals,
            4,
            w,
            h,
            bs,
            bins,
            max_slope,
            65535.0,
            sel,
            width_u32,
            f64::from,
            clamp_u16,
        )),
    };
    Plane::from_samples(plane.width(), plane.height(), samples)
}

#[allow(clippy::too_many_arguments)]
fn clahe_color<T: Copy>(
    values: &[T],
    stride: usize,
    w: usize,
    h: usize,
    bs: usize,
    bins: usize,
    max_slope: f64,
    max_val: f64,
    sel: Option<&Selection>,
    width_u32: u32,
    to_f64: impl Fn(T) -> f64,
    from_f64: impl Fn(f64) -> T,
) -> Vec<T> {
    // Scale RGB channels by luminance CLAHE ratio to avoid hue distortion while keeping alpha untouched.
    let luma: Vec<f64> = values
        .chunks_exact(stride)
        .map(|px| 0.299 * to_f64(px[0]) + 0.587 * to_f64(px[1]) + 0.114 * to_f64(px[2]))
        .collect();
    let enhanced = clahe_channel(&luma, w, h, bs, bins, max_slope, 0.0, max_val);
    let mut out = values.to_vec();
    for (idx, (dst, src)) in out
        .chunks_exact_mut(stride)
        .zip(values.chunks_exact(stride))
        .enumerate()
    {
        if !selected(sel, width_u32, idx) {
            continue;
        }
        let y0 = luma[idx];
        let y1 = enhanced[idx];
        if y0 > 1e-12 {
            let scale = y1 / y0;
            dst[0] = from_f64(to_f64(src[0]) * scale);
            dst[1] = from_f64(to_f64(src[1]) * scale);
            dst[2] = from_f64(to_f64(src[2]) * scale);
        } else {
            dst[0] = from_f64(y1);
            dst[1] = from_f64(y1);
            dst[2] = from_f64(y1);
        }
    }
    out
}

/// Perona-Malik anisotropic diffusion edge-preserving smoothing.
pub fn anisotropic_diffusion(
    plane: &Plane,
    iterations: usize,
    kappa: f64,
    lambda: f64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_plane(plane)?;
    if !kappa.is_finite() || kappa <= 0.0 {
        return Err(invalid("kappa must be finite and positive"));
    }
    if !lambda.is_finite() || lambda <= 0.0 || lambda > 0.25 {
        return Err(invalid("lambda must be finite and in (0.0, 0.25]"));
    }
    if iterations == 0 {
        return Ok(plane.clone());
    }
    let inv_k2 = -1.0 / (kappa * kappa);
    let width_u32 = plane.width();
    map_channels(plane, sel, |input, output, w, h| {
        let mut curr = input.to_vec();
        let mut next = input.to_vec();
        for _ in 0..iterations {
            for y in 0..h {
                let ym = y.saturating_sub(1) * w;
                let y0 = y * w;
                let yp = (y + 1).min(h - 1) * w;
                for x in 0..w {
                    let idx = y0 + x;
                    if !selected(sel, width_u32, idx) {
                        next[idx] = curr[idx];
                        continue;
                    }
                    let c = curr[idx];
                    if !c.is_finite() {
                        next[idx] = c;
                        continue;
                    }
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let neighbors = [curr[ym + x], curr[yp + x], curr[y0 + xm], curr[y0 + xp]];
                    let mut flux = 0.0;
                    for &nb in &neighbors {
                        if nb.is_finite() {
                            let d = nb - c;
                            let cond = (d * d * inv_k2).exp();
                            flux += cond * d;
                        }
                    }
                    next[idx] = c + lambda * flux;
                }
            }
            std::mem::swap(&mut curr, &mut next);
        }
        output.copy_from_slice(&curr);
    })
}

// ============================================================================
// 3. Noise & Shadows
// ============================================================================

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    fn next_gaussian(&mut self) -> f64 {
        let u1 = (1.0 - self.next_f64()).max(1e-300);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

/// Add deterministic zero-mean Gaussian noise with standard deviation `sigma`.
pub fn add_gaussian_noise(
    plane: &Plane,
    sigma: f64,
    seed: u64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    let (w, h) = validate_plane(plane)?;
    if !sigma.is_finite() || sigma < 0.0 {
        return Err(invalid("sigma must be finite and non-negative"));
    }
    if sigma == 0.0 {
        return Ok(plane.clone());
    }
    let count = w * h;
    let width_u32 = plane.width();
    let mut rng = SplitMix64(seed);

    let mut apply_gray = |vals: &[f64]| -> Vec<f64> {
        vals.iter()
            .enumerate()
            .map(|(idx, &v)| {
                if selected(sel, width_u32, idx) && v.is_finite() {
                    v + sigma * rng.next_gaussian()
                } else {
                    v
                }
            })
            .collect()
    };

    let samples = match plane.samples() {
        Samples::Gray8(vals) => {
            let out = apply_gray(&vals.iter().map(|&v| f64::from(v)).collect::<Vec<_>>());
            Samples::Gray8(out.into_iter().map(clamp_u8).collect())
        }
        Samples::Gray16(vals) => {
            let out = apply_gray(&vals.iter().map(|&v| f64::from(v)).collect::<Vec<_>>());
            Samples::Gray16(out.into_iter().map(clamp_u16).collect())
        }
        Samples::Gray32(vals) => {
            let out = apply_gray(&vals.iter().map(|&v| f64::from(v)).collect::<Vec<_>>());
            Samples::Gray32(out.into_iter().map(|v| v as f32).collect())
        }
        Samples::Rgb8(vals) => Samples::Rgb8(noise_rgb(
            vals,
            3,
            count,
            sigma,
            sel,
            width_u32,
            &mut rng,
            f64::from,
            clamp_u8,
        )),
        Samples::Rgb16(vals) => Samples::Rgb16(noise_rgb(
            vals,
            3,
            count,
            sigma,
            sel,
            width_u32,
            &mut rng,
            f64::from,
            clamp_u16,
        )),
        Samples::Rgba8(vals) => Samples::Rgba8(noise_rgb(
            vals,
            4,
            count,
            sigma,
            sel,
            width_u32,
            &mut rng,
            f64::from,
            clamp_u8,
        )),
        Samples::Rgba16(vals) => Samples::Rgba16(noise_rgb(
            vals,
            4,
            count,
            sigma,
            sel,
            width_u32,
            &mut rng,
            f64::from,
            clamp_u16,
        )),
    };
    Plane::from_samples(plane.width(), plane.height(), samples)
}

#[allow(clippy::too_many_arguments)]
fn noise_rgb<T: Copy>(
    vals: &[T],
    stride: usize,
    count: usize,
    sigma: f64,
    sel: Option<&Selection>,
    width_u32: u32,
    rng: &mut SplitMix64,
    to_f64: impl Fn(T) -> f64,
    from_f64: impl Fn(f64) -> T,
) -> Vec<T> {
    let mut out = vals.to_vec();
    for idx in 0..count {
        if !selected(sel, width_u32, idx) {
            continue;
        }
        let base = idx * stride;
        for c in 0..3 {
            out[base + c] = from_f64(to_f64(vals[base + c]) + sigma * rng.next_gaussian());
        }
    }
    out
}

/// Add deterministic salt-and-pepper impulse noise to `fraction` (`0.0..=1.0`) of selected pixels.
pub fn salt_and_pepper(
    plane: &Plane,
    fraction: f64,
    seed: u64,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    let (w, h) = validate_plane(plane)?;
    if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
        return Err(invalid("fraction must be finite and in 0.0..=1.0"));
    }
    if fraction == 0.0 {
        return Ok(plane.clone());
    }
    let count = w * h;
    let width_u32 = plane.width();
    let half = fraction * 0.5;
    let mut rng = SplitMix64(seed);

    let samples = match plane.samples() {
        Samples::Gray8(vals) => {
            let mut out = vals.clone();
            for (idx, dst) in out.iter_mut().enumerate() {
                if !selected(sel, width_u32, idx) {
                    continue;
                }
                let u = rng.next_f64();
                if u < half {
                    *dst = 0;
                } else if u < fraction {
                    *dst = 255;
                }
            }
            Samples::Gray8(out)
        }
        Samples::Gray16(vals) => {
            let mut out = vals.clone();
            for (idx, dst) in out.iter_mut().enumerate() {
                if !selected(sel, width_u32, idx) {
                    continue;
                }
                let u = rng.next_f64();
                if u < half {
                    *dst = 0;
                } else if u < fraction {
                    *dst = 65535;
                }
            }
            Samples::Gray16(out)
        }
        Samples::Gray32(vals) => {
            let f64_vals: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
            let (min_v, max_v) = finite_min_max(&f64_vals);
            let (lo, hi) = if min_v < max_v {
                (min_v as f32, max_v as f32)
            } else {
                (0.0_f32, 255.0_f32)
            };
            let mut out = vals.clone();
            for (idx, dst) in out.iter_mut().enumerate() {
                if !selected(sel, width_u32, idx) || !dst.is_finite() {
                    continue;
                }
                let u = rng.next_f64();
                if u < half {
                    *dst = lo;
                } else if u < fraction {
                    *dst = hi;
                }
            }
            Samples::Gray32(out)
        }
        Samples::Rgb8(vals) => Samples::Rgb8(sp_rgb(
            vals, 3, count, 0u8, 255u8, fraction, sel, width_u32, &mut rng,
        )),
        Samples::Rgb16(vals) => Samples::Rgb16(sp_rgb(
            vals, 3, count, 0u16, 65535u16, fraction, sel, width_u32, &mut rng,
        )),
        Samples::Rgba8(vals) => Samples::Rgba8(sp_rgb(
            vals, 4, count, 0u8, 255u8, fraction, sel, width_u32, &mut rng,
        )),
        Samples::Rgba16(vals) => Samples::Rgba16(sp_rgb(
            vals, 4, count, 0u16, 65535u16, fraction, sel, width_u32, &mut rng,
        )),
    };
    Plane::from_samples(plane.width(), plane.height(), samples)
}

#[allow(clippy::too_many_arguments)]
fn sp_rgb<T: Copy>(
    vals: &[T],
    stride: usize,
    count: usize,
    lo: T,
    hi: T,
    fraction: f64,
    sel: Option<&Selection>,
    width_u32: u32,
    rng: &mut SplitMix64,
) -> Vec<T> {
    let mut out = vals.to_vec();
    let half = fraction * 0.5;
    for idx in 0..count {
        if !selected(sel, width_u32, idx) {
            continue;
        }
        let u = rng.next_f64();
        let base = idx * stride;
        if u < half {
            out[base] = lo;
            out[base + 1] = lo;
            out[base + 2] = lo;
        } else if u < fraction {
            out[base] = hi;
            out[base + 1] = hi;
            out[base + 2] = hi;
        }
    }
    out
}

fn median_in_offsets(
    input: &[f64],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    offsets: &[(isize, isize)],
    buf: &mut Vec<f64>,
) -> Option<f64> {
    buf.clear();
    let xi = x as isize;
    let yi = y as isize;
    for &(dx, dy) in offsets {
        let sx = clamp_coord(xi + dx, w);
        let sy = clamp_coord(yi + dy, h);
        let v = input[sy * w + sx];
        if v.is_finite() {
            buf.push(v);
        }
    }
    let n = buf.len();
    if n == 0 {
        return None;
    }
    let mid = n / 2;
    let (_, &mut upper, _) = buf.select_nth_unstable_by(mid, f64::total_cmp);
    if n % 2 == 1 {
        Some(upper)
    } else {
        let (_, &mut lower, _) = buf[..mid].select_nth_unstable_by(mid - 1, f64::total_cmp);
        Some(0.5 * (lower + upper))
    }
}

/// 3x3 median filter (ImageJ Despeckle).
pub fn despeckle(plane: &Plane, sel: Option<&Selection>) -> Result<Plane, ImageError> {
    let offsets = circular_offsets(1.0);
    map_channels(plane, sel, |input, output, w, h| {
        let mut buf = Vec::with_capacity(offsets.len());
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if !input[idx].is_finite() {
                    output[idx] = input[idx];
                    continue;
                }
                output[idx] =
                    median_in_offsets(input, w, h, x, y, &offsets, &mut buf).unwrap_or(input[idx]);
            }
        }
    })
}

/// Replace bright (`bright = true`) or dark (`bright = false`) outliers differing from local median by `> threshold`.
pub fn remove_outliers(
    plane: &Plane,
    radius: f64,
    threshold: f64,
    bright: bool,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_radius(radius)?;
    if !threshold.is_finite() || threshold < 0.0 {
        return Err(invalid("threshold must be finite and non-negative"));
    }
    let offsets = circular_offsets(radius);
    map_channels(plane, sel, |input, output, w, h| {
        let mut buf = Vec::with_capacity(offsets.len());
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let center = input[idx];
                if !center.is_finite() {
                    output[idx] = center;
                    continue;
                }
                if let Some(med) = median_in_offsets(input, w, h, x, y, &offsets, &mut buf) {
                    let is_outlier = if bright {
                        center - med > threshold
                    } else {
                        med - center > threshold
                    };
                    output[idx] = if is_outlier { med } else { center };
                } else {
                    output[idx] = center;
                }
            }
        }
    })
}

/// Replace non-finite `Gray32` pixels with local circular-mask median of finite neighbors.
pub fn remove_nans(plane: &Plane, radius: f64) -> Result<Plane, ImageError> {
    let (w, h) = validate_plane(plane)?;
    validate_radius(radius)?;
    let Samples::Gray32(vals) = plane.samples() else {
        return Ok(plane.clone());
    };
    let offsets = circular_offsets(radius);
    let input: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
    let mut out = vals.clone();
    let mut buf = Vec::with_capacity(offsets.len());
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if vals[idx].is_finite() {
                continue;
            }
            if let Some(med) = median_in_offsets(&input, w, h, x, y, &offsets, &mut buf) {
                out[idx] = med as f32;
            }
        }
    }
    Plane::from_samples(plane.width(), plane.height(), Samples::Gray32(out))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowDirection {
    North,
    Northeast,
    East,
    Southeast,
    South,
    Southwest,
    West,
    Northwest,
}

/// Classic 3x3 ImageJ directional shadow/emboss convolution.
pub fn shadow_filter(
    plane: &Plane,
    dir: ShadowDirection,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    let kernel: [f64; 9] = match dir {
        ShadowDirection::North => [1.0, 2.0, 1.0, 0.0, 1.0, 0.0, -1.0, -2.0, -1.0],
        ShadowDirection::Northeast => [0.0, 1.0, 2.0, -1.0, 1.0, 1.0, -2.0, -1.0, 0.0],
        ShadowDirection::East => [-1.0, 0.0, 1.0, -2.0, 1.0, 2.0, -1.0, 0.0, 1.0],
        ShadowDirection::Southeast => [-2.0, -1.0, 0.0, -1.0, 1.0, 1.0, 0.0, 1.0, 2.0],
        ShadowDirection::South => [-1.0, -2.0, -1.0, 0.0, 1.0, 0.0, 1.0, 2.0, 1.0],
        ShadowDirection::Southwest => [0.0, -1.0, -2.0, 1.0, 1.0, -1.0, 2.0, 1.0, 0.0],
        ShadowDirection::West => [1.0, 0.0, -1.0, 2.0, 1.0, -2.0, 1.0, 0.0, -1.0],
        ShadowDirection::Northwest => [2.0, 1.0, 0.0, 1.0, 1.0, -1.0, 0.0, -1.0, -2.0],
    };
    convolve(plane, &kernel, 3, 3, false, sel)
}

// ============================================================================
// 4. Contrast & Rolling Ball Background
// ============================================================================

fn finite_min_max(values: &[f64]) -> (f64, f64) {
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &v in values {
        if v.is_finite() {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
    }
    (min_v, max_v)
}

#[allow(clippy::too_many_arguments)]
fn stretch_or_equalize_channel(
    input: &[f64],
    output: &mut [f64],
    sel: Option<&Selection>,
    width_u32: u32,
    saturated_pct: f64,
    normalize: bool,
    equalize: bool,
    target_max: f64,
) {
    let mut finite_vals: Vec<f64> = input
        .iter()
        .enumerate()
        .filter_map(|(idx, &v)| (selected(sel, width_u32, idx) && v.is_finite()).then_some(v))
        .collect();
    let n = finite_vals.len();
    if n == 0 {
        return;
    }

    if equalize {
        const EQ_BINS: usize = 65_536;
        let (min_v, max_v) = finite_min_max(&finite_vals);
        if max_v <= min_v {
            return;
        }
        let scale = (EQ_BINS - 1) as f64 / (max_v - min_v);
        let mut hist = vec![0usize; EQ_BINS];
        for &v in &finite_vals {
            let b = ((v - min_v) * scale)
                .round()
                .clamp(0.0, (EQ_BINS - 1) as f64) as usize;
            hist[b] += 1;
        }
        let mut cdf = vec![0.0_f64; EQ_BINS];
        let mut cum = 0usize;
        let mut cdf_min = None;
        for (b, &cnt) in hist.iter().enumerate() {
            cum += cnt;
            if cnt > 0 && cdf_min.is_none() {
                cdf_min = Some(cum);
            }
            cdf[b] = cum as f64;
        }
        let cmin = cdf_min.unwrap_or(0) as f64;
        let denom = n as f64 - cmin;
        if denom <= 0.0 {
            return;
        }
        let out_range = if target_max > 0.0 {
            target_max
        } else {
            max_v - min_v
        };
        let out_min = if target_max > 0.0 { 0.0 } else { min_v };
        for (idx, &v) in input.iter().enumerate() {
            if !selected(sel, width_u32, idx) || !v.is_finite() {
                continue;
            }
            let b = ((v - min_v) * scale)
                .round()
                .clamp(0.0, (EQ_BINS - 1) as f64) as usize;
            let norm = ((cdf[b] - cmin) / denom).clamp(0.0, 1.0);
            output[idx] = out_min + norm * out_range;
        }
        return;
    }

    if !normalize {
        return;
    }

    finite_vals.sort_by(f64::total_cmp);
    let drop = ((n as f64) * (saturated_pct / 200.0)).floor() as usize;
    let lo_idx = drop.min(n - 1);
    let hi_idx = (n - 1).saturating_sub(drop).max(lo_idx);
    let min_sat = finite_vals[lo_idx];
    let max_sat = finite_vals[hi_idx];
    if max_sat <= min_sat {
        return;
    }
    let out_max = if target_max > 0.0 { target_max } else { 1.0 };
    let scale = out_max / (max_sat - min_sat);
    for (idx, &v) in input.iter().enumerate() {
        if !selected(sel, width_u32, idx) || !v.is_finite() {
            continue;
        }
        output[idx] = ((v - min_sat) * scale).clamp(0.0, out_max);
    }
}

/// Contrast stretching / histogram equalization (`saturated_pct` in `[0.0, 100.0)`).
pub fn enhance_contrast(
    plane: &Plane,
    saturated_pct: f64,
    normalize: bool,
    equalize: bool,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_plane(plane)?;
    if !saturated_pct.is_finite() || !(0.0..100.0).contains(&saturated_pct) {
        return Err(invalid("saturated_pct must be finite and in [0.0, 100.0)"));
    }
    if !normalize && !equalize {
        return Ok(plane.clone());
    }
    let width_u32 = plane.width();
    let target_max = match plane.pixel_type() {
        crate::PixelType::Gray8 | crate::PixelType::Rgb8 | crate::PixelType::Rgba8 => 255.0,
        crate::PixelType::Gray16 | crate::PixelType::Rgb16 | crate::PixelType::Rgba16 => 65535.0,
        crate::PixelType::Gray32 => 0.0,
    };
    map_channels(plane, sel, |input, output, _, _| {
        stretch_or_equalize_channel(
            input,
            output,
            sel,
            width_u32,
            saturated_pct,
            normalize,
            equalize,
            target_max,
        );
    })
}

/// 1D lower envelope of parabolas `f[q] + scale * (x - q)^2` evaluated at `x = out_start..out_start+out.len()`.
fn parabola_lower_envelope(
    f: &[f64],
    scale: f64,
    out_start: isize,
    out: &mut [f64],
    winners: Option<&mut [usize]>,
) {
    let n = f.len();
    let mut v = Vec::with_capacity(n);
    let mut z = Vec::with_capacity(n + 1);

    for (q, &fq) in f.iter().enumerate() {
        if !fq.is_finite() {
            continue;
        }
        if v.is_empty() {
            v.push(q);
            z.push(f64::NEG_INFINITY);
            z.push(f64::INFINITY);
            continue;
        }
        let qf = q as f64;
        loop {
            let r = *v.last().expect("non-empty hull");
            let rf = r as f64;
            let s = ((fq - f[r]) / scale + (qf * qf - rf * rf)) / (2.0 * (qf - rf));
            let z_prev = z[v.len() - 1];
            if s <= z_prev {
                v.pop();
                z.pop();
                if v.is_empty() {
                    v.push(q);
                    z[0] = f64::NEG_INFINITY;
                    z.push(f64::INFINITY);
                    break;
                }
            } else {
                v.push(q);
                *z.last_mut().expect("z has tail") = s;
                z.push(f64::INFINITY);
                break;
            }
        }
    }

    if v.is_empty() {
        out.fill(f64::INFINITY);
        if let Some(w_out) = winners {
            w_out.fill(usize::MAX);
        }
        return;
    }

    let mut k = 0usize;
    match winners {
        Some(w_out) => {
            for (i, slot) in out.iter_mut().enumerate() {
                let x = (out_start + i as isize) as f64;
                while z[k + 1] < x {
                    k += 1;
                }
                let r = v[k];
                let dx = x - r as f64;
                *slot = f[r] + scale * dx * dx;
                w_out[i] = r;
            }
        }
        None => {
            for (i, slot) in out.iter_mut().enumerate() {
                let x = (out_start + i as isize) as f64;
                while z[k + 1] < x {
                    k += 1;
                }
                let r = v[k];
                let dx = x - r as f64;
                *slot = f[r] + scale * dx * dx;
            }
        }
    }
}

fn sliding_paraboloid_open(input: &[f64], w: usize, h: usize, radius: f64) -> Vec<f64> {
    let scale = 0.5 / radius;
    let pad_x = (radius.ceil() as usize).clamp(1, w);
    let pad_y = (radius.ceil() as usize).clamp(1, h);

    // 1. 2D parabolic erosion on padded grid: X pass -> Y pass.
    let ew = w + 2 * pad_x;
    let eh = h + 2 * pad_y;
    let mut erode_x = vec![f64::NAN; h * ew];
    for y in 0..h {
        let row = &input[y * w..(y + 1) * w];
        parabola_lower_envelope(
            row,
            scale,
            -(pad_x as isize),
            &mut erode_x[y * ew..(y + 1) * ew],
            None,
        );
    }

    let mut erode_xy = vec![f64::NAN; eh * ew];
    let mut col_in = vec![0.0; h];
    let mut col_out = vec![0.0; eh];
    for x in 0..ew {
        for y in 0..h {
            col_in[y] = erode_x[y * ew + x];
        }
        parabola_lower_envelope(&col_in, scale, -(pad_y as isize), &mut col_out, None);
        for y in 0..eh {
            let v = col_out[y];
            erode_xy[y * ew + x] = if v.is_finite() { -v } else { f64::NAN };
        }
    }

    // 2. 2D parabolic dilation back to [0..w) x [0..h): negate -> lower envelope -> negate.
    let mut dilate_x = vec![f64::NAN; eh * w];
    for y in 0..eh {
        let row = &erode_xy[y * ew..(y + 1) * ew];
        parabola_lower_envelope(
            row,
            scale,
            pad_x as isize,
            &mut dilate_x[y * w..(y + 1) * w],
            None,
        );
    }

    let mut bg = vec![0.0; w * h];
    let mut dcol_in = vec![0.0; eh];
    let mut dcol_out = vec![0.0; h];
    for x in 0..w {
        for y in 0..eh {
            dcol_in[y] = dilate_x[y * w + x];
        }
        parabola_lower_envelope(&dcol_in, scale, pad_y as isize, &mut dcol_out, None);
        for (y, &dc) in dcol_out.iter().enumerate() {
            let idx = y * w + x;
            let orig = input[idx];
            bg[idx] = if orig.is_finite() && dc.is_finite() {
                -dc
            } else {
                orig
            };
        }
    }
    bg
}

fn rolling_ball_open(input: &[f64], w: usize, h: usize, radius: f64) -> Vec<f64> {
    let approx_ops = (w as f64) * (h as f64) * PI * radius * radius;
    let max_sf = (w.min(h) / 8).max(1);
    let sf = if approx_ops <= 10_000_000.0 || max_sf == 1 {
        1
    } else if radius <= 35.0 {
        2.min(max_sf)
    } else if radius <= 100.0 {
        4.min(max_sf)
    } else {
        8.min(max_sf)
    };

    let (sw, sh, small) = if sf == 1 {
        (w, h, input.to_vec())
    } else {
        let sw = w.div_ceil(sf);
        let sh = h.div_ceil(sf);
        let mut down = vec![0.0; sw * sh];
        for by in 0..sh {
            let y0 = by * sf;
            let y1 = (y0 + sf).min(h);
            for bx in 0..sw {
                let x0 = bx * sf;
                let x1 = (x0 + sf).min(w);
                let mut m = f64::INFINITY;
                let mut any = false;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let v = input[y * w + x];
                        if v.is_finite() {
                            m = m.min(v);
                            any = true;
                        }
                    }
                }
                down[by * sw + bx] = if any { m } else { f64::NAN };
            }
        }
        (sw, sh, down)
    };

    let r_shrunk = (radius / sf as f64).ceil() as isize;
    let r2 = radius * radius;
    let sf_f = sf as f64;
    let mut ball_offsets = Vec::new();
    for dy in -r_shrunk..=r_shrunk {
        let y_full = (dy as f64) * sf_f;
        for dx in -r_shrunk..=r_shrunk {
            let x_full = (dx as f64) * sf_f;
            let d2 = x_full * x_full + y_full * y_full;
            if d2 <= r2 {
                ball_offsets.push((dx, dy, (r2 - d2).sqrt()));
            }
        }
    }

    let pad_x = r_shrunk.min(sw as isize);
    let pad_y = r_shrunk.min(sh as isize);
    let cw = (sw as isize + 2 * pad_x) as usize;
    let ch = (sh as isize + 2 * pad_y) as usize;
    let mut centers = vec![f64::NEG_INFINITY; cw * ch];

    for cy_idx in 0..ch {
        let cy = cy_idx as isize - pad_y;
        for cx_idx in 0..cw {
            let cx = cx_idx as isize - pad_x;
            let mut min_c = f64::INFINITY;
            let mut has_finite = false;
            for &(dx, dy, h_off) in &ball_offsets {
                let px = cx + dx;
                let py = cy + dy;
                if px >= 0 && px < sw as isize && py >= 0 && py < sh as isize {
                    let v = small[py as usize * sw + px as usize];
                    if v.is_finite() {
                        min_c = min_c.min(v - h_off);
                        has_finite = true;
                    }
                }
            }
            if has_finite {
                centers[cy_idx * cw + cx_idx] = min_c;
            }
        }
    }

    let mut small_bg = vec![f64::NAN; sw * sh];
    for py in 0..sh {
        for px in 0..sw {
            if !small[py * sw + px].is_finite() {
                continue;
            }
            let mut max_z = f64::NEG_INFINITY;
            for &(dx, dy, h_off) in &ball_offsets {
                let cx = px as isize - dx + pad_x;
                let cy = py as isize - dy + pad_y;
                if cx >= 0 && cx < cw as isize && cy >= 0 && cy < ch as isize {
                    let c = centers[cy as usize * cw + cx as usize];
                    if c.is_finite() {
                        max_z = max_z.max(c + h_off);
                    }
                }
            }
            if max_z.is_finite() {
                small_bg[py * sw + px] = max_z;
            }
        }
    }

    if sf == 1 {
        return small_bg;
    }

    let mut cx_pos = Vec::with_capacity(sw);
    for bx in 0..sw {
        let x0 = bx * sf;
        let x1 = (x0 + sf).min(w) - 1;
        cx_pos.push(0.5 * (x0 as f64 + x1 as f64));
    }
    let mut cy_pos = Vec::with_capacity(sh);
    for by in 0..sh {
        let y0 = by * sf;
        let y1 = (y0 + sf).min(h) - 1;
        cy_pos.push(0.5 * (y0 as f64 + y1 as f64));
    }

    let mut bg = vec![0.0; w * h];
    for y in 0..h {
        let (by0, by1, wy) = interp_indices(&cy_pos, y as f64);
        for x in 0..w {
            let idx = y * w + x;
            if !input[idx].is_finite() {
                bg[idx] = input[idx];
                continue;
            }
            let (bx0, bx1, wx) = interp_indices(&cx_pos, x as f64);
            let v00 = small_bg[by0 * sw + bx0];
            let v10 = small_bg[by0 * sw + bx1];
            let v01 = small_bg[by1 * sw + bx0];
            let v11 = small_bg[by1 * sw + bx1];
            if v00.is_finite() && v10.is_finite() && v01.is_finite() && v11.is_finite() {
                let top = v00 + (v10 - v00) * wx;
                let bot = v01 + (v11 - v01) * wx;
                bg[idx] = top + (bot - top) * wy;
            } else {
                bg[idx] = input[idx];
            }
        }
    }
    bg
}

/// Rolling ball or sliding paraboloid background estimator and subtractor.
pub fn subtract_background(
    plane: &Plane,
    radius: f64,
    light_bg: bool,
    create_bg: bool,
    sliding_paraboloid: bool,
) -> Result<Plane, ImageError> {
    validate_plane(plane)?;
    validate_radius(radius)?;
    let type_max = match plane.pixel_type() {
        crate::PixelType::Gray8 | crate::PixelType::Rgb8 | crate::PixelType::Rgba8 => Some(255.0),
        crate::PixelType::Gray16 | crate::PixelType::Rgb16 | crate::PixelType::Rgba16 => {
            Some(65535.0)
        }
        crate::PixelType::Gray32 => None,
    };

    map_channels(plane, None, |input, output, w, h| {
        let offset = if light_bg {
            type_max.unwrap_or_else(|| {
                let (_, mx) = finite_min_max(input);
                if mx.is_finite() {
                    mx
                } else {
                    0.0
                }
            })
        } else {
            0.0
        };
        let work: Vec<f64> = if light_bg {
            input
                .iter()
                .map(|&v| if v.is_finite() { offset - v } else { v })
                .collect()
        } else {
            input.to_vec()
        };

        let bg_work = if sliding_paraboloid {
            sliding_paraboloid_open(&work, w, h, radius)
        } else {
            rolling_ball_open(&work, w, h, radius)
        };

        for i in 0..input.len() {
            if !input[i].is_finite() {
                output[i] = input[i];
                continue;
            }
            let bg_val = bg_work[i];
            if !bg_val.is_finite() {
                output[i] = input[i];
                continue;
            }
            output[i] = match (light_bg, create_bg) {
                (false, true) => bg_val,
                (false, false) => work[i] - bg_val,
                (true, true) => offset - bg_val,
                (true, false) => offset - (work[i] - bg_val),
            };
        }
    })
}

// ============================================================================
// 5. Extended Math, Macro Parser & Image Calculator
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MathUnary {
    Log,
    Exp,
    Sqrt,
    Square,
    Reciprocal,
    Abs,
    Gamma(f64),
    MinClamp(f64),
    MaxClamp(f64),
    Set(f64),
    BitAnd(u32),
    BitOr(u32),
    BitXor(u32),
    NanBackground(f64, f64),
}

/// Apply a unary mathematical or bitwise operation across selected pixels.
pub fn apply_math_unary(
    plane: &Plane,
    op: MathUnary,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_plane(plane)?;
    match op {
        MathUnary::Gamma(g) if !g.is_finite() || g <= 0.0 => {
            return Err(invalid("gamma must be finite and positive"));
        }
        MathUnary::MinClamp(v) | MathUnary::MaxClamp(v) | MathUnary::Set(v) if !v.is_finite() => {
            return Err(invalid("math constant must be finite"));
        }
        MathUnary::NanBackground(lo, hi) => {
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return Err(invalid("NaN background bounds must be finite and ordered"));
            }
            if !matches!(plane.samples(), Samples::Gray32(_)) {
                return Err(invalid("NanBackground requires a Gray32 plane"));
            }
        }
        _ => {}
    }

    let is_float = matches!(plane.samples(), Samples::Gray32(_));
    let int_scale: f64 = match plane.pixel_type() {
        crate::PixelType::Gray8 | crate::PixelType::Rgb8 | crate::PixelType::Rgba8 => 255.0,
        crate::PixelType::Gray16 | crate::PixelType::Rgb16 | crate::PixelType::Rgba16 => 65535.0,
        crate::PixelType::Gray32 => 1.0,
    };
    let log_scale = if !is_float {
        int_scale / int_scale.ln()
    } else {
        1.0
    };

    map_channels(plane, sel, |input, output, _, _| {
        for (&v, dst) in input.iter().zip(output.iter_mut()) {
            if let MathUnary::Set(val) = op {
                *dst = val;
                continue;
            }
            if let MathUnary::NanBackground(lo, hi) = op {
                *dst = if v.is_finite() && (lo..=hi).contains(&v) {
                    v
                } else {
                    f64::NAN
                };
                continue;
            }
            if v.is_nan() {
                *dst = f64::NAN;
                continue;
            }
            *dst = match op {
                MathUnary::Log => {
                    if v <= 0.0 {
                        0.0
                    } else if is_float {
                        v.ln()
                    } else {
                        v.ln() * log_scale
                    }
                }
                MathUnary::Exp => {
                    if is_float {
                        v.exp()
                    } else {
                        (v / log_scale).exp()
                    }
                }
                MathUnary::Sqrt => v.sqrt(),
                MathUnary::Square => v * v,
                MathUnary::Reciprocal => {
                    if v == 0.0 {
                        0.0
                    } else {
                        1.0 / v
                    }
                }
                MathUnary::Abs => v.abs(),
                MathUnary::Gamma(g) => {
                    if v <= 0.0 {
                        0.0
                    } else if is_float {
                        v.powf(g)
                    } else {
                        (v / int_scale).powf(g) * int_scale
                    }
                }
                MathUnary::MinClamp(lo) => v.max(lo),
                MathUnary::MaxClamp(hi) => v.min(hi),
                MathUnary::BitAnd(mask) => bitwise_op(v, mask, is_float, |a, b| a & b),
                MathUnary::BitOr(mask) => bitwise_op(v, mask, is_float, |a, b| a | b),
                MathUnary::BitXor(mask) => bitwise_op(v, mask, is_float, |a, b| a ^ b),
                MathUnary::Set(_) | MathUnary::NanBackground(_, _) => unreachable!(),
            };
        }
    })
}

fn bitwise_op(v: f64, mask: u32, is_float: bool, op: impl Fn(u32, u32) -> u32) -> f64 {
    if !v.is_finite() {
        return v;
    }
    let lhs = v.trunc().clamp(i32::MIN as f64, u32::MAX as f64);
    let bits = if lhs < 0.0 {
        (lhs as i32) as u32
    } else {
        lhs as u32
    };
    let res = op(bits, mask);
    if is_float && lhs < 0.0 {
        f64::from(res as i32)
    } else {
        f64::from(res)
    }
}

#[derive(Clone, Debug)]
enum Token {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Eq,
    LParen,
    RParen,
    Comma,
}

fn tokenize_macro(expr: &str) -> Result<Vec<Token>, ImageError> {
    let mut tokens = Vec::new();
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match b {
            b'+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            b'-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            b'*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            b'/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            b'%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            b'^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            b'=' => {
                tokens.push(Token::Eq);
                i += 1;
            }
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            b',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            b';' if expr[i + 1..].trim().is_empty() => {
                i += 1;
            }
            b'0'..=b'9' | b'.' => {
                let start = i;
                let mut seen_dot = b == b'.';
                let mut seen_digit = b.is_ascii_digit();
                i += 1;
                while i < bytes.len() {
                    let c = bytes[i];
                    if c.is_ascii_digit() {
                        seen_digit = true;
                        i += 1;
                    } else if c == b'.' && !seen_dot {
                        seen_dot = true;
                        i += 1;
                    } else if (c == b'e' || c == b'E') && seen_digit {
                        i += 1;
                        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                            i += 1;
                        }
                        if i >= bytes.len() || !bytes[i].is_ascii_digit() {
                            return Err(invalid("malformed exponent in macro expression"));
                        }
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                        break;
                    } else {
                        break;
                    }
                }
                if !seen_digit {
                    return Err(invalid("unexpected '.' in macro expression"));
                }
                let val: f64 = expr[start..i]
                    .parse()
                    .map_err(|_| invalid("invalid number in macro expression"))?;
                tokens.push(Token::Num(val));
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                tokens.push(Token::Ident(expr[start..i].to_string()));
            }
            other => {
                return Err(invalid(format!(
                    "unexpected character '{}' in macro expression",
                    other as char
                )));
            }
        }
    }
    Ok(tokens)
}

#[derive(Clone, Copy, Debug)]
enum Var {
    V,
    X,
    Y,
    W,
    H,
    Z,
    D,
    A,
}

#[derive(Clone, Copy, Debug)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

#[derive(Clone, Copy, Debug)]
enum Func1 {
    Sin,
    Cos,
    Tan,
    Sqrt,
    Abs,
    Log,
    Exp,
}

#[derive(Clone, Copy, Debug)]
enum Func2 {
    Min,
    Max,
    Pow,
}

#[derive(Clone, Debug)]
enum Expr {
    Const(f64),
    Var(Var),
    Neg(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Call1(Func1, Box<Expr>),
    Call2(Func2, Box<Expr>, Box<Expr>),
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos);
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_expr(&mut self) -> Result<Expr, ImageError> {
        let mut lhs = self.parse_term()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Plus => BinOp::Add,
                Token::Minus => BinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_term()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<Expr, ImageError> {
        let mut lhs = self.parse_unary()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Star => BinOp::Mul,
                Token::Slash => BinOp::Div,
                Token::Percent => BinOp::Mod,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ImageError> {
        match self.peek() {
            Some(Token::Minus) => {
                self.pos += 1;
                Ok(Expr::Neg(Box::new(self.parse_unary()?)))
            }
            Some(Token::Plus) => {
                self.pos += 1;
                self.parse_unary()
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<Expr, ImageError> {
        let base = self.parse_primary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.pos += 1;
            let exp = self.parse_unary()?;
            Ok(Expr::Binary(BinOp::Pow, Box::new(base), Box::new(exp)))
        } else {
            Ok(base)
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, ImageError> {
        let tok = self
            .next()
            .ok_or_else(|| invalid("unexpected end of macro expression"))?
            .clone();
        match tok {
            Token::Num(val) => Ok(Expr::Const(val)),
            Token::LParen => {
                let inner = self.parse_expr()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    return Err(invalid("missing closing ')' in macro expression"));
                }
                Ok(inner)
            }
            Token::Ident(name) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            match self.peek() {
                                Some(Token::Comma) => self.pos += 1,
                                Some(Token::RParen) => break,
                                _ => {
                                    return Err(invalid(
                                        "expected ',' or ')' in macro function call",
                                    ))
                                }
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Token::RParen)) {
                        return Err(invalid("missing ')' after function arguments"));
                    }
                    match (name.as_str(), args.len()) {
                        ("sin", 1) => Ok(Expr::Call1(Func1::Sin, Box::new(args.remove(0)))),
                        ("cos", 1) => Ok(Expr::Call1(Func1::Cos, Box::new(args.remove(0)))),
                        ("tan", 1) => Ok(Expr::Call1(Func1::Tan, Box::new(args.remove(0)))),
                        ("sqrt", 1) => Ok(Expr::Call1(Func1::Sqrt, Box::new(args.remove(0)))),
                        ("abs", 1) => Ok(Expr::Call1(Func1::Abs, Box::new(args.remove(0)))),
                        ("log", 1) => Ok(Expr::Call1(Func1::Log, Box::new(args.remove(0)))),
                        ("exp", 1) => Ok(Expr::Call1(Func1::Exp, Box::new(args.remove(0)))),
                        ("min", 2) => {
                            let b = args.pop().expect("len 2");
                            let a = args.pop().expect("len 2");
                            Ok(Expr::Call2(Func2::Min, Box::new(a), Box::new(b)))
                        }
                        ("max", 2) => {
                            let b = args.pop().expect("len 2");
                            let a = args.pop().expect("len 2");
                            Ok(Expr::Call2(Func2::Max, Box::new(a), Box::new(b)))
                        }
                        ("pow", 2) => {
                            let b = args.pop().expect("len 2");
                            let a = args.pop().expect("len 2");
                            Ok(Expr::Call2(Func2::Pow, Box::new(a), Box::new(b)))
                        }
                        _ => Err(invalid(format!(
                            "unknown function or wrong arity: {name}({} args)",
                            args.len()
                        ))),
                    }
                } else {
                    match name.as_str() {
                        "v" => Ok(Expr::Var(Var::V)),
                        "x" => Ok(Expr::Var(Var::X)),
                        "y" => Ok(Expr::Var(Var::Y)),
                        "w" => Ok(Expr::Var(Var::W)),
                        "h" => Ok(Expr::Var(Var::H)),
                        "z" => Ok(Expr::Var(Var::Z)),
                        "d" => Ok(Expr::Var(Var::D)),
                        "a" => Ok(Expr::Var(Var::A)),
                        "PI" | "pi" => Ok(Expr::Const(PI)),
                        _ => Err(invalid(format!("unknown identifier '{name}'"))),
                    }
                }
            }
            _ => Err(invalid("unexpected token in macro expression")),
        }
    }
}

fn compile_macro(expr: &str) -> Result<Expr, ImageError> {
    let tokens = tokenize_macro(expr)?;
    let slice = match tokens.as_slice() {
        [Token::Ident(name), Token::Eq, rest @ ..] if name == "v" => rest,
        other => other,
    };
    if slice.is_empty() {
        return Err(invalid("empty macro expression"));
    }
    let mut parser = Parser {
        tokens: slice,
        pos: 0,
    };
    let ast = parser.parse_expr()?;
    if parser.pos != slice.len() {
        return Err(invalid("unexpected trailing tokens in macro expression"));
    }
    Ok(ast)
}

#[derive(Clone, Copy)]
struct EvalEnv {
    v: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    z: f64,
    d: f64,
    a: f64,
}

fn eval_expr(expr: &Expr, env: EvalEnv) -> f64 {
    match expr {
        Expr::Const(c) => *c,
        Expr::Var(var) => match var {
            Var::V => env.v,
            Var::X => env.x,
            Var::Y => env.y,
            Var::W => env.w,
            Var::H => env.h,
            Var::Z => env.z,
            Var::D => env.d,
            Var::A => env.a,
        },
        Expr::Neg(inner) => -eval_expr(inner, env),
        Expr::Binary(op, lhs, rhs) => {
            let l = eval_expr(lhs, env);
            let r = eval_expr(rhs, env);
            match op {
                BinOp::Add => l + r,
                BinOp::Sub => l - r,
                BinOp::Mul => l * r,
                BinOp::Div => {
                    if r == 0.0 {
                        0.0
                    } else {
                        l / r
                    }
                }
                BinOp::Mod => {
                    if r == 0.0 {
                        0.0
                    } else {
                        l % r
                    }
                }
                BinOp::Pow => l.powf(r),
            }
        }
        Expr::Call1(func, arg) => {
            let x = eval_expr(arg, env);
            match func {
                Func1::Sin => x.sin(),
                Func1::Cos => x.cos(),
                Func1::Tan => x.tan(),
                Func1::Sqrt => x.sqrt(),
                Func1::Abs => x.abs(),
                Func1::Log => x.ln(),
                Func1::Exp => x.exp(),
            }
        }
        Expr::Call2(func, a, b) => {
            let va = eval_expr(a, env);
            let vb = eval_expr(b, env);
            match func {
                Func2::Min => {
                    if va.is_nan() || vb.is_nan() {
                        f64::NAN
                    } else {
                        va.min(vb)
                    }
                }
                Func2::Max => {
                    if va.is_nan() || vb.is_nan() {
                        f64::NAN
                    } else {
                        va.max(vb)
                    }
                }
                Func2::Pow => va.powf(vb),
            }
        }
    }
}

/// Evaluate an ImageJ Math Macro expression per pixel over selected pixels.
pub fn apply_math_macro(
    plane: &Plane,
    expr: &str,
    z: usize,
    sel: Option<&Selection>,
) -> Result<Plane, ImageError> {
    validate_plane(plane)?;
    let ast = compile_macro(expr)?;
    let zf = z as f64;
    map_channels(plane, sel, |input, output, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        let cx = wf * 0.5;
        let cy = hf * 0.5;
        for y in 0..h {
            let yf = y as f64;
            let dy = yf - cy;
            let row = y * w;
            for x in 0..w {
                let xf = x as f64;
                let dx = xf - cx;
                let idx = row + x;
                let env = EvalEnv {
                    v: input[idx],
                    x: xf,
                    y: yf,
                    w: wf,
                    h: hf,
                    z: zf,
                    d: dx.hypot(dy),
                    a: dy.atan2(dx),
                };
                output[idx] = eval_expr(&ast, env);
            }
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    And,
    Or,
    Xor,
    Min,
    Max,
    Average,
    Difference,
    Copy,
    TransparentZero,
}

fn eval_calc_op(va: f64, vb: f64, op: CalcOp, is_float: bool) -> f64 {
    match op {
        CalcOp::Add => va + vb,
        CalcOp::Subtract => va - vb,
        CalcOp::Multiply => va * vb,
        CalcOp::Divide => {
            if va.is_nan() || vb.is_nan() {
                f64::NAN
            } else if vb == 0.0 {
                0.0
            } else {
                va / vb
            }
        }
        CalcOp::And | CalcOp::Or | CalcOp::Xor => {
            if !va.is_finite() || !vb.is_finite() {
                f64::NAN
            } else {
                let a = va.trunc().clamp(0.0, u32::MAX as f64) as u32;
                let b = vb.trunc().clamp(0.0, u32::MAX as f64) as u32;
                let r = match op {
                    CalcOp::And => a & b,
                    CalcOp::Or => a | b,
                    CalcOp::Xor => a ^ b,
                    _ => unreachable!(),
                };
                f64::from(r)
            }
        }
        CalcOp::Min => {
            if va.is_nan() || vb.is_nan() {
                f64::NAN
            } else {
                va.min(vb)
            }
        }
        CalcOp::Max => {
            if va.is_nan() || vb.is_nan() {
                f64::NAN
            } else {
                va.max(vb)
            }
        }
        CalcOp::Average => 0.5 * (va + vb),
        CalcOp::Difference => (va - vb).abs(),
        CalcOp::Copy => vb,
        CalcOp::TransparentZero => {
            if vb == 0.0 || (is_float && vb.is_nan()) {
                va
            } else {
                vb
            }
        }
    }
}

fn gray_to_f64(samples: &Samples) -> Option<Vec<f64>> {
    match samples {
        Samples::Gray8(v) => Some(v.iter().map(|&x| f64::from(x)).collect()),
        Samples::Gray16(v) => Some(v.iter().map(|&x| f64::from(x)).collect()),
        Samples::Gray32(v) => Some(v.iter().map(|&x| f64::from(x)).collect()),
        _ => None,
    }
}

fn channel_to_f64(samples: &Samples, ch: usize, count: usize) -> Vec<f64> {
    match samples {
        Samples::Gray8(v) => v.iter().map(|&x| f64::from(x)).collect(),
        Samples::Gray16(v) => v.iter().map(|&x| f64::from(x)).collect(),
        Samples::Gray32(v) => v.iter().map(|&x| f64::from(x)).collect(),
        Samples::Rgb8(v) => (0..count).map(|i| f64::from(v[i * 3 + ch])).collect(),
        Samples::Rgb16(v) => (0..count).map(|i| f64::from(v[i * 3 + ch])).collect(),
        Samples::Rgba8(v) => (0..count).map(|i| f64::from(v[i * 4 + ch])).collect(),
        Samples::Rgba16(v) => (0..count).map(|i| f64::from(v[i * 4 + ch])).collect(),
    }
}

/// Two-image pixelwise Image Calculator matching ImageJ `CalcOp` semantics.
pub fn image_calculator(
    a: &Plane,
    b: &Plane,
    op: CalcOp,
    float_result: bool,
) -> Result<Plane, ImageError> {
    let (w, h) = validate_plane(a)?;
    let (wb, hb) = validate_plane(b)?;
    if w != wb || h != hb {
        return Err(invalid("image dimensions must match for image calculator"));
    }
    let count = w * h;

    if let (Some(fa), Some(fb)) = (gray_to_f64(a.samples()), gray_to_f64(b.samples())) {
        let is_float = float_result || matches!(a.samples(), Samples::Gray32(_));
        let vals: Vec<f64> = fa
            .iter()
            .zip(&fb)
            .map(|(&va, &vb)| eval_calc_op(va, vb, op, is_float))
            .collect();
        let samples = if float_result {
            Samples::Gray32(vals.into_iter().map(|v| v as f32).collect())
        } else {
            match a.samples() {
                Samples::Gray8(_) => Samples::Gray8(vals.into_iter().map(clamp_u8).collect()),
                Samples::Gray16(_) => Samples::Gray16(vals.into_iter().map(clamp_u16).collect()),
                Samples::Gray32(_) => Samples::Gray32(vals.into_iter().map(|v| v as f32).collect()),
                _ => unreachable!(),
            }
        };
        return Plane::from_samples(a.width(), a.height(), samples);
    }

    if float_result {
        return Err(invalid(
            "float_result is only supported when both planes are grayscale",
        ));
    }
    if gray_to_f64(a.samples()).is_some() {
        return Err(invalid("cannot write RGB image into grayscale plane"));
    }

    let stride_a = match a.samples() {
        Samples::Rgb8(_) | Samples::Rgb16(_) => 3,
        Samples::Rgba8(_) | Samples::Rgba16(_) => 4,
        _ => unreachable!(),
    };
    let mut chans = [Vec::new(), Vec::new(), Vec::new()];
    for (ch, chan) in chans.iter_mut().enumerate() {
        let fa = channel_to_f64(a.samples(), ch, count);
        let fb = channel_to_f64(b.samples(), ch, count);
        *chan = fa
            .iter()
            .zip(&fb)
            .map(|(&va, &vb)| eval_calc_op(va, vb, op, false))
            .collect();
    }

    let samples = match a.samples() {
        Samples::Rgb8(_) => {
            let mut out = vec![0u8; count * 3];
            for i in 0..count {
                out[i * 3] = clamp_u8(chans[0][i]);
                out[i * 3 + 1] = clamp_u8(chans[1][i]);
                out[i * 3 + 2] = clamp_u8(chans[2][i]);
            }
            Samples::Rgb8(out)
        }
        Samples::Rgb16(_) => {
            let mut out = vec![0u16; count * 3];
            for i in 0..count {
                out[i * 3] = clamp_u16(chans[0][i]);
                out[i * 3 + 1] = clamp_u16(chans[1][i]);
                out[i * 3 + 2] = clamp_u16(chans[2][i]);
            }
            Samples::Rgb16(out)
        }
        Samples::Rgba8(orig) => {
            let mut out = orig.clone();
            for i in 0..count {
                out[i * stride_a] = clamp_u8(chans[0][i]);
                out[i * stride_a + 1] = clamp_u8(chans[1][i]);
                out[i * stride_a + 2] = clamp_u8(chans[2][i]);
            }
            Samples::Rgba8(out)
        }
        Samples::Rgba16(orig) => {
            let mut out = orig.clone();
            for i in 0..count {
                out[i * stride_a] = clamp_u16(chans[0][i]);
                out[i * stride_a + 1] = clamp_u16(chans[1][i]);
                out[i * stride_a + 2] = clamp_u16(chans[2][i]);
            }
            Samples::Rgba16(out)
        }
        _ => unreachable!(),
    };
    Plane::from_samples(a.width(), a.height(), samples)
}

// ============================================================================
// 6. Extended Binary & Find Maxima
// ============================================================================

/// Zhang-Suen binary thinning to 1-pixel skeletons.
pub fn skeletonize(plane: &Plane) -> Result<Plane, ImageError> {
    let (src, w, h) = binary_slice(plane)?;
    let mut grid: Vec<u8> = src.iter().map(|&v| u8::from(v == 255)).collect();
    let mut to_clear = Vec::new();

    let at = |buf: &[u8], x: isize, y: isize| -> u8 {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            0
        } else {
            buf[y as usize * w + x as usize]
        }
    };

    loop {
        let mut changed = false;
        for step in 0..2 {
            to_clear.clear();
            for y in 0..h {
                let yi = y as isize;
                for x in 0..w {
                    let idx = y * w + x;
                    if grid[idx] == 0 {
                        continue;
                    }
                    let xi = x as isize;
                    let p2 = at(&grid, xi, yi - 1);
                    let p3 = at(&grid, xi + 1, yi - 1);
                    let p4 = at(&grid, xi + 1, yi);
                    let p5 = at(&grid, xi + 1, yi + 1);
                    let p6 = at(&grid, xi, yi + 1);
                    let p7 = at(&grid, xi - 1, yi + 1);
                    let p8 = at(&grid, xi - 1, yi);
                    let p9 = at(&grid, xi - 1, yi - 1);

                    let b = p2 + p3 + p4 + p5 + p6 + p7 + p8 + p9;
                    if !(2..=6).contains(&b) {
                        continue;
                    }
                    let ring = [p2, p3, p4, p5, p6, p7, p8, p9, p2];
                    let a = ring
                        .windows(2)
                        .filter(|pair| pair[0] == 0 && pair[1] == 1)
                        .count();
                    if a != 1 {
                        continue;
                    }
                    let cond = if step == 0 {
                        p2 * p4 * p6 == 0 && p4 * p6 * p8 == 0
                    } else {
                        p2 * p4 * p8 == 0 && p2 * p6 * p8 == 0
                    };
                    if cond {
                        to_clear.push(idx);
                    }
                }
            }
            if !to_clear.is_empty() {
                changed = true;
                for &idx in &to_clear {
                    grid[idx] = 0;
                }
            }
        }
        if !changed {
            break;
        }
    }

    let out: Vec<u8> = grid
        .into_iter()
        .map(|v| if v != 0 { 255 } else { 0 })
        .collect();
    Plane::from_samples(plane.width(), plane.height(), Samples::Gray8(out))
}

fn edt_squared(binary: &[u8], w: usize, h: usize) -> Option<Vec<f64>> {
    if !binary.contains(&0) {
        return None;
    }
    let mut col_dist = vec![f64::INFINITY; w * h];
    let mut col_in = vec![0.0; h];
    let mut col_out = vec![0.0; h];
    for x in 0..w {
        for y in 0..h {
            col_in[y] = if binary[y * w + x] == 0 {
                0.0
            } else {
                f64::INFINITY
            };
        }
        parabola_lower_envelope(&col_in, 1.0, 0, &mut col_out, None);
        for y in 0..h {
            col_dist[y * w + x] = col_out[y];
        }
    }

    let mut dist_sq = vec![0.0; w * h];
    for y in 0..h {
        let row = &col_dist[y * w..(y + 1) * w];
        parabola_lower_envelope(row, 1.0, 0, &mut dist_sq[y * w..(y + 1) * w], None);
    }
    Some(dist_sq)
}

/// Exact Felzenszwalb-Huttenlocher 2D Euclidean Distance Transform on foreground (`255`) pixels.
pub fn distance_map_edt(plane: &Plane) -> Result<Plane, ImageError> {
    let (src, w, h) = binary_slice(plane)?;
    let out = match edt_squared(src, w, h) {
        Some(sq) => sq
            .into_iter()
            .map(|d2| (d2.max(0.0).sqrt()) as f32)
            .collect(),
        None => vec![0.0_f32; w * h],
    };
    Plane::from_samples(plane.width(), plane.height(), Samples::Gray32(out))
}

/// Local maxima plateaus of the Euclidean Distance Transform.
pub fn ultimate_points(plane: &Plane) -> Result<Plane, ImageError> {
    let (src, w, h) = binary_slice(plane)?;
    let mut out = vec![0u8; w * h];
    let Some(dist_sq) = edt_squared(src, w, h) else {
        return Plane::from_samples(plane.width(), plane.height(), Samples::Gray8(out));
    };

    let mut visited = vec![false; w * h];
    let mut queue = VecDeque::new();
    let mut plateau = Vec::new();
    for start in 0..src.len() {
        if visited[start] || src[start] == 0 || dist_sq[start] <= 0.0 {
            continue;
        }
        let target = dist_sq[start];
        visited[start] = true;
        queue.clear();
        plateau.clear();
        queue.push_back(start);
        let mut is_max = true;

        while let Some(idx) = queue.pop_front() {
            plateau.push(idx);
            let x = idx % w;
            let y = idx / w;
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    if nx == x && ny == y {
                        continue;
                    }
                    let nb = ny * w + nx;
                    if src[nb] == 0 {
                        continue;
                    }
                    let nd = dist_sq[nb];
                    if nd > target + 1e-9 {
                        is_max = false;
                    } else if (nd - target).abs() <= 1e-9 && !visited[nb] {
                        visited[nb] = true;
                        queue.push_back(nb);
                    }
                }
            }
        }
        if is_max {
            for &idx in &plateau {
                out[idx] = 255;
            }
        }
    }
    Plane::from_samples(plane.width(), plane.height(), Samples::Gray8(out))
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct WatershedEntry {
    edt_bits: u64,
    seq: u64,
    idx: usize,
}

impl Ord for WatershedEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Max-heap on EDT height, tie-break by FIFO insertion sequence.
        self.edt_bits
            .cmp(&other.edt_bits)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

impl PartialOrd for WatershedEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// EDT-based Meyer priority-queue watershed splitting touching binary objects with 1-px dams.
pub fn watershed(plane: &Plane) -> Result<Plane, ImageError> {
    let (src, w, h) = binary_slice(plane)?;
    let Some(dist_sq) = edt_squared(src, w, h) else {
        return Ok(plane.clone());
    };
    let edt: Vec<f64> = dist_sq
        .iter()
        .enumerate()
        .map(|(i, &d2)| {
            if src[i] == 255 {
                d2.max(0.0).sqrt()
            } else {
                f64::NAN
            }
        })
        .collect();

    // Find prominence-filtered EDT peaks (prominence 0.4 suppresses discrete circle ripples).
    let peaks = maxima_from_scalar(&edt, w, h, 0.4, false, false, true);
    if peaks.is_empty() {
        return Ok(plane.clone());
    }

    let mut labels = vec![0i32; w * h];
    for (i, &v) in src.iter().enumerate() {
        if v == 255 {
            labels[i] = -1;
        }
    }
    let mut heap = BinaryHeap::new();
    let mut seq = 0u64;

    for (peak_idx, plateau) in peaks.into_iter().enumerate() {
        let label = (peak_idx + 1) as i32;
        for &p in &plateau.pixels {
            labels[p] = label;
        }
        for &p in &plateau.pixels {
            let x = p % w;
            let y = p / w;
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let nb = ny * w + nx;
                    if labels[nb] == -1 {
                        seq += 1;
                        heap.push(WatershedEntry {
                            edt_bits: edt[nb].to_bits(),
                            seq,
                            idx: nb,
                        });
                    }
                }
            }
        }
    }

    while let Some(entry) = heap.pop() {
        let idx = entry.idx;
        if labels[idx] != -1 {
            continue;
        }
        let x = idx % w;
        let y = idx / w;
        let mut found_label = 0i32;
        let mut is_dam = false;
        for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let nb = ny * w + nx;
                let nl = labels[nb];
                if nl > 0 {
                    if found_label == 0 {
                        found_label = nl;
                    } else if nl != found_label {
                        is_dam = true;
                        break;
                    }
                }
            }
            if is_dam {
                break;
            }
        }
        if is_dam {
            labels[idx] = 0;
        } else if found_label > 0 {
            labels[idx] = found_label;
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let nb = ny * w + nx;
                    if labels[nb] == -1 {
                        seq += 1;
                        heap.push(WatershedEntry {
                            edt_bits: edt[nb].to_bits(),
                            seq,
                            idx: nb,
                        });
                    }
                }
            }
        }
    }

    let out: Vec<u8> = labels
        .into_iter()
        .map(|l| if l > 0 { 255 } else { 0 })
        .collect();
    Plane::from_samples(plane.width(), plane.height(), Samples::Gray8(out))
}

/// Multi-source exact EDT Voronoi cell boundaries (`255`) between foreground components.
pub fn voronoi(plane: &Plane) -> Result<Plane, ImageError> {
    let (src, w, h) = binary_slice(plane)?;
    let mut comp = vec![0u32; w * h];
    let mut next_id = 0u32;
    let mut queue = VecDeque::new();
    for start in 0..src.len() {
        if src[start] == 0 || comp[start] != 0 {
            continue;
        }
        next_id += 1;
        comp[start] = next_id;
        queue.push_back(start);
        while let Some(idx) = queue.pop_front() {
            let x = idx % w;
            let y = idx / w;
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let nb = ny * w + nx;
                    if src[nb] == 255 && comp[nb] == 0 {
                        comp[nb] = next_id;
                        queue.push_back(nb);
                    }
                }
            }
        }
    }

    let mut out = vec![0u8; w * h];
    if next_id < 2 {
        return Plane::from_samples(plane.width(), plane.height(), Samples::Gray8(out));
    }

    // Column pass records nearest foreground row and component in each column.
    let mut col_dist = vec![f64::INFINITY; w * h];
    let mut col_comp = vec![0u32; w * h];
    let mut col_in = vec![0.0; h];
    let mut col_out = vec![0.0; h];
    let mut col_win = vec![0usize; h];
    for x in 0..w {
        for y in 0..h {
            col_in[y] = if src[y * w + x] == 255 {
                0.0
            } else {
                f64::INFINITY
            };
        }
        parabola_lower_envelope(&col_in, 1.0, 0, &mut col_out, Some(&mut col_win));
        for y in 0..h {
            col_dist[y * w + x] = col_out[y];
            let sy = col_win[y];
            if sy < h {
                col_comp[y * w + x] = comp[sy * w + x];
            }
        }
    }

    // Row pass finds exact 2D nearest component owner for every pixel.
    let mut owner = vec![0u32; w * h];
    let mut row_out = vec![0.0; w];
    let mut row_win = vec![0usize; w];
    for y in 0..h {
        let row = &col_dist[y * w..(y + 1) * w];
        parabola_lower_envelope(row, 1.0, 0, &mut row_out, Some(&mut row_win));
        for x in 0..w {
            let sx = row_win[x];
            owner[y * w + x] = col_comp[y * w + sx];
        }
    }

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let o = owner[idx];
            if (x + 1 < w && owner[idx + 1] != o) || (y + 1 < h && owner[idx + w] != o) {
                out[idx] = 255;
            }
        }
    }
    Plane::from_samples(plane.width(), plane.height(), Samples::Gray8(out))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FindMaximaOptions {
    pub prominence: f64,
    pub strict: bool,
    pub exclude_edges: bool,
    pub light_background: bool,
}

struct PeakPlateau {
    max_val: f64,
    rep: Point,
    pixels: Vec<usize>,
}

struct DsuNode {
    parent: usize,
    max_val: f64,
    min_val: f64,
    rep_idx: usize,
    sum_x: f64,
    sum_y: f64,
    plateau_count: usize,
    touches_edge: bool,
    plateau_pixels: Vec<usize>,
}

fn dsu_find(nodes: &mut [DsuNode], mut x: usize) -> usize {
    while nodes[x].parent != x {
        nodes[x].parent = nodes[nodes[x].parent].parent;
        x = nodes[x].parent;
    }
    x
}

#[allow(clippy::too_many_arguments)]
fn maxima_from_scalar(
    values: &[f64],
    w: usize,
    h: usize,
    prominence: f64,
    strict: bool,
    exclude_edges: bool,
    collect_pixels: bool,
) -> Vec<PeakPlateau> {
    let n = w * h;
    let mut order: Vec<usize> = (0..n).filter(|&i| values[i].is_finite()).collect();
    if order.is_empty() {
        return Vec::new();
    }
    order.sort_by(|&a, &b| values[b].total_cmp(&values[a]).then_with(|| a.cmp(&b)));

    let mut active = vec![false; n];
    let mut nodes: Vec<DsuNode> = (0..n)
        .map(|i| {
            let x = i % w;
            let y = i / w;
            let v = if values[i].is_finite() {
                values[i]
            } else {
                0.0
            };
            DsuNode {
                parent: i,
                max_val: v,
                min_val: v,
                rep_idx: i,
                sum_x: x as f64,
                sum_y: y as f64,
                plateau_count: 1,
                touches_edge: x == 0 || y == 0 || x + 1 == w || y + 1 == h,
                plateau_pixels: if collect_pixels { vec![i] } else { Vec::new() },
            }
        })
        .collect();

    let mut confirmed: Vec<PeakPlateau> = Vec::new();
    let mut neighbor_roots: Vec<usize> = Vec::with_capacity(8);

    for &idx in &order {
        let val = values[idx];
        let x = idx % w;
        let y = idx / w;
        active[idx] = true;
        neighbor_roots.clear();
        for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                if nx == x && ny == y {
                    continue;
                }
                let nb = ny * w + nx;
                if active[nb] {
                    let r = dsu_find(&mut nodes, nb);
                    if !neighbor_roots.contains(&r) {
                        neighbor_roots.push(r);
                    }
                }
            }
        }
        if neighbor_roots.is_empty() {
            continue;
        }

        // Tallest neighboring peak absorbs `idx` and all shorter peaks meeting at this saddle.
        let mut best_root = neighbor_roots[0];
        for &r in &neighbor_roots[1..] {
            if nodes[r].max_val > nodes[best_root].max_val
                || (nodes[r].max_val == nodes[best_root].max_val
                    && nodes[r].rep_idx < nodes[best_root].rep_idx)
            {
                best_root = r;
            }
        }

        // Merge `idx` into `best_root`.
        nodes[idx].parent = best_root;
        nodes[best_root].min_val = nodes[best_root].min_val.min(val);
        if (val - nodes[best_root].max_val).abs() == 0.0 {
            nodes[best_root].sum_x += x as f64;
            nodes[best_root].sum_y += y as f64;
            nodes[best_root].plateau_count += 1;
            nodes[best_root].touches_edge |= nodes[idx].touches_edge;
            if collect_pixels {
                nodes[best_root].plateau_pixels.push(idx);
            }
        }

        for &r in &neighbor_roots {
            if r == best_root {
                continue;
            }
            let r_max = nodes[r].max_val;
            let prom = r_max - val;
            if (r_max - nodes[best_root].max_val).abs() == 0.0 && (val - r_max).abs() == 0.0 {
                // Equal-height connected top plateau merges into one peak.
                nodes[best_root].sum_x += nodes[r].sum_x;
                nodes[best_root].sum_y += nodes[r].sum_y;
                nodes[best_root].plateau_count += nodes[r].plateau_count;
                nodes[best_root].touches_edge |= nodes[r].touches_edge;
                if collect_pixels {
                    let moved = std::mem::take(&mut nodes[r].plateau_pixels);
                    nodes[best_root].plateau_pixels.extend(moved);
                }
            } else if prom > prominence {
                let cx = nodes[r].sum_x / nodes[r].plateau_count as f64;
                let cy = nodes[r].sum_y / nodes[r].plateau_count as f64;
                let rep = pick_plateau_rep(&nodes[r].plateau_pixels, nodes[r].rep_idx, cx, cy, w);
                let touches = nodes[r].touches_edge;
                let pixels = std::mem::take(&mut nodes[r].plateau_pixels);
                if !exclude_edges || !touches {
                    confirmed.push(PeakPlateau {
                        max_val: r_max,
                        rep,
                        pixels,
                    });
                }
            }
            nodes[r].parent = best_root;
            nodes[best_root].min_val = nodes[best_root].min_val.min(nodes[r].min_val);
        }
    }

    // Check remaining global root of each connected valid region.
    let mut seen_roots = vec![false; n];
    for &idx in &order {
        let r = dsu_find(&mut nodes, idx);
        if seen_roots[r] {
            continue;
        }
        seen_roots[r] = true;
        let span = nodes[r].max_val - nodes[r].min_val;
        if strict && span <= prominence {
            continue;
        }
        let cx = nodes[r].sum_x / nodes[r].plateau_count as f64;
        let cy = nodes[r].sum_y / nodes[r].plateau_count as f64;
        let rep = pick_plateau_rep(&nodes[r].plateau_pixels, nodes[r].rep_idx, cx, cy, w);
        let touches = nodes[r].touches_edge;
        if !exclude_edges || !touches {
            confirmed.push(PeakPlateau {
                max_val: nodes[r].max_val,
                rep,
                pixels: std::mem::take(&mut nodes[r].plateau_pixels),
            });
        }
    }

    confirmed.sort_by(|a, b| {
        b.max_val
            .total_cmp(&a.max_val)
            .then_with(|| a.rep[1].cmp(&b.rep[1]))
            .then_with(|| a.rep[0].cmp(&b.rep[0]))
    });
    confirmed
}

fn pick_plateau_rep(
    plateau_pixels: &[usize],
    fallback_idx: usize,
    cx: f64,
    cy: f64,
    w: usize,
) -> Point {
    if plateau_pixels.is_empty() {
        return [(fallback_idx % w) as u32, (fallback_idx / w) as u32];
    }
    let mut best = plateau_pixels[0];
    let mut best_d2 = f64::INFINITY;
    for &p in plateau_pixels {
        let x = (p % w) as f64;
        let y = (p / w) as f64;
        let d2 = (x - cx).powi(2) + (y - cy).powi(2);
        if d2 < best_d2 - 1e-12 || ((d2 - best_d2).abs() <= 1e-12 && p < best) {
            best_d2 = d2;
            best = p;
        }
    }
    [(best % w) as u32, (best / w) as u32]
}

/// ImageJ prominence-based flood-fill local maxima finder.
pub fn find_maxima(
    plane: &Plane,
    sel: Option<&Selection>,
    opts: &FindMaximaOptions,
) -> Result<Vec<Point>, ImageError> {
    let (w, h) = validate_plane(plane)?;
    if !opts.prominence.is_finite() || opts.prominence < 0.0 {
        return Err(invalid("prominence must be finite and non-negative"));
    }
    let width_u32 = plane.width();
    let values: Vec<f64> = plane
        .intensities()
        .enumerate()
        .map(|(idx, v)| {
            if !selected(sel, width_u32, idx) || !v.is_finite() {
                f64::NAN
            } else if opts.light_background {
                -v
            } else {
                v
            }
        })
        .collect();

    // Collect plateau pixels so multi-pixel peak plateaus resolve to their centroid pixel.
    let peaks = maxima_from_scalar(
        &values,
        w,
        h,
        opts.prominence,
        opts.strict,
        opts.exclude_edges,
        true,
    );
    Ok(peaks.into_iter().map(|p| p.rep).collect())
}
