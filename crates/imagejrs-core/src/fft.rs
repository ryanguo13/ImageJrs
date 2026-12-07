//! Pure-Rust 2D Radix-2 Cooley-Tukey FFT, inverse FFT, frequency filtering,
//! and frequency-domain math operations.
//!
//! # Padding and Normalization Conventions
//! - Inputs of dimension `w × h` are padded to a square power-of-2 canvas of
//!   size `N = w.max(h).next_power_of_two().max(2)` (enforced via
//!   [`crate::raster::checked_pixels`]).
//! - Spatial pixels are centered at offset `(N / 2 - w / 2, N / 2 - h / 2)`
//!   and surrounding padding is filled with the mean of all finite input
//!   intensities (or `0.0` if no finite samples exist).
//! - Forward 2D DFT is unnormalized (`X[0, 0] = sum(x)`), and inverse 2D DFT
//!   divides by `N * N`, satisfying Parseval's identity:
//!   `sum(|x_padded|^2) == (1 / N^2) * sum(|X|^2)`.

use crate::{raster::checked_pixels, ImageError, Plane, Samples};
use std::f64::consts::PI;

/// Complex 2D frequency-domain spectrum produced by [`fft_forward`].
#[derive(Clone, Debug, PartialEq)]
pub struct FftSpectrum {
    /// Side length of the square power-of-2 FFT grid (`N × N`).
    pub size: usize,
    /// Original unpadded plane width before FFT padding.
    pub orig_width: u32,
    /// Original unpadded plane height before FFT padding.
    pub orig_height: u32,
    /// Row-major unshifted complex frequency bins (`(re, im)`) of length `size * size`.
    pub data: Vec<(f64, f64)>,
}

/// Directional stripe-suppression mode for [`fft_bandpass`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripeSuppression {
    /// Do not suppress directional stripes.
    None,
    /// Suppress horizontal spatial stripes (attenuates vertical frequency axis `u ≈ 0`, excluding DC).
    Horizontal,
    /// Suppress vertical spatial stripes (attenuates horizontal frequency axis `v ≈ 0`, excluding DC).
    Vertical,
}

/// Frequency-domain binary operation for [`fft_fd_math`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FdMathOp {
    /// Cross-correlation (`F(a) * conj(F(b))`) with zero-lag quadrant-swapped to `(w / 2, h / 2)`.
    Correlate,
    /// Convolution (`F(a) * F(b)`) with kernel `b` centered at `(bw / 2, bh / 2)`.
    Convolve,
    /// Regularized Wiener deconvolution (`F(a) * conj(F(b)) / (|F(b)|^2 + eps)`).
    Deconvolve,
}

/// Computes the padded square power-of-2 dimension (`>= 2`) and checks memory bounds.
fn fft_size_for_dims(width: u32, height: u32) -> Result<usize, ImageError> {
    checked_pixels(width, height)?;
    let max_dim = width.max(height) as usize;
    let size = max_dim
        .checked_next_power_of_two()
        .ok_or_else(|| ImageError::ResourceLimit("FFT size overflows usize".into()))?
        .max(2);
    let size_u32 = u32::try_from(size)
        .map_err(|_| ImageError::ResourceLimit("FFT size exceeds u32 bounds".into()))?;
    checked_pixels(size_u32, size_u32)?;
    Ok(size)
}

/// Computes `(x_offset, y_offset)` centering a `w × h` region in an `N × N` grid.
#[inline]
fn centered_offset(size: usize, width: u32, height: u32) -> (usize, usize) {
    let half = size / 2;
    (half - (width as usize) / 2, half - (height as usize) / 2)
}

/// Validates that `plane`'s underlying sample buffer length matches `checked_pixels`.
fn validate_plane_buffer(plane: &Plane) -> Result<(u32, u32, usize), ImageError> {
    let w = plane.width();
    let h = plane.height();
    let count = checked_pixels(w, h)?;
    let valid = match plane.samples() {
        Samples::Gray8(v) => v.len() == count,
        Samples::Gray16(v) => v.len() == count,
        Samples::Gray32(v) => v.len() == count,
        Samples::Rgb8(v) => v.len() == count * 3,
        Samples::Rgb16(v) => v.len() == count * 3,
        Samples::Rgba8(v) => v.len() == count * 4,
        Samples::Rgba16(v) => v.len() == count * 4,
    };
    if !valid {
        return Err(ImageError::Corrupt(
            "sample buffer length does not match plane dimensions".into(),
        ));
    }
    Ok((w, h, count))
}

/// Extracts finite-sanitized scalar intensities `(row-major)` and their finite mean.
fn extract_intensity_and_mean(plane: &Plane) -> Result<(Vec<f64>, f64), ImageError> {
    let (_, _, count) = validate_plane_buffer(plane)?;
    let mut vals = Vec::with_capacity(count);
    let mut sum = 0.0_f64;
    let mut finite_count = 0usize;

    for i in 0..count {
        let raw = plane.samples().at(i).intensity();
        if raw.is_finite() {
            sum += raw;
            finite_count += 1;
        }
        vals.push(raw);
    }

    let mean = if finite_count > 0 {
        sum / (finite_count as f64)
    } else {
        0.0
    };
    for v in &mut vals {
        if !v.is_finite() {
            *v = mean;
        }
    }
    Ok((vals, mean))
}

/// Embeds `vals` (`w × h`) centered into a `size × size` complex buffer padded with `pad_value`.
fn embed_centered_real(
    vals: &[f64],
    width: u32,
    height: u32,
    size: usize,
    pad_value: f64,
) -> Vec<(f64, f64)> {
    let mut grid = vec![(pad_value, 0.0); size * size];
    let (ox, oy) = centered_offset(size, width, height);
    let w = width as usize;
    let h = height as usize;
    for y in 0..h {
        let dst_row = (oy + y) * size + ox;
        let src_row = y * w;
        for x in 0..w {
            grid[dst_row + x] = (vals[src_row + x], 0.0);
        }
    }
    grid
}

/// Precomputes radix-2 stage twiddle factors `(cos, sin)` for `len = 2, 4, ..., n`.
fn build_twiddles(n: usize, inverse: bool) -> Vec<Vec<(f64, f64)>> {
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut stages = Vec::new();
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let step = sign * 2.0 * PI / (len as f64);
        let mut stage = Vec::with_capacity(half);
        for k in 0..half {
            let (s, c) = (step * (k as f64)).sin_cos();
            stage.push((c, s));
        }
        stages.push(stage);
        len <<= 1;
    }
    stages
}

/// In-place iterative radix-2 Cooley-Tukey 1D FFT/IFFT on a power-of-2 slice.
fn fft_1d_with_twiddles(buf: &mut [(f64, f64)], stages: &[Vec<(f64, f64)>], inverse: bool) {
    let n = buf.len();
    debug_assert!(n.is_power_of_two());
    if n <= 1 {
        return;
    }

    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buf.swap(i, j);
        }
    }

    let mut len = 2usize;
    for twiddles in stages {
        let half = len >> 1;
        for start in (0..n).step_by(len) {
            for (k, &(cos_a, sin_a)) in twiddles.iter().enumerate() {
                let u = buf[start + k];
                let v = buf[start + k + half];
                let t_re = cos_a * v.0 - sin_a * v.1;
                let t_im = cos_a * v.1 + sin_a * v.0;
                buf[start + k] = (u.0 + t_re, u.1 + t_im);
                buf[start + k + half] = (u.0 - t_re, u.1 - t_im);
            }
        }
        len <<= 1;
    }

    if inverse {
        let inv_n = 1.0 / (n as f64);
        for c in buf.iter_mut() {
            c.0 *= inv_n;
            c.1 *= inv_n;
        }
    }
}

/// In-place square matrix transpose for `size × size` row-major buffer.
fn transpose_square(grid: &mut [(f64, f64)], size: usize) {
    for y in 0..size {
        for x in (y + 1)..size {
            grid.swap(y * size + x, x * size + y);
        }
    }
}

/// In-place 2D radix-2 FFT (`inverse == false`) or IFFT (`inverse == true`) on `size × size`.
fn fft_2d_in_place(grid: &mut [(f64, f64)], size: usize, inverse: bool) {
    debug_assert!(size.is_power_of_two());
    debug_assert_eq!(grid.len(), size * size);
    if size <= 1 {
        return;
    }
    let stages = build_twiddles(size, inverse);
    for row in grid.chunks_exact_mut(size) {
        fft_1d_with_twiddles(row, &stages, inverse);
    }
    transpose_square(grid, size);
    for col in grid.chunks_exact_mut(size) {
        fft_1d_with_twiddles(col, &stages, inverse);
    }
    transpose_square(grid, size);
}

/// Crops the real part of the centered `orig_width × orig_height` region into `f64`.
fn crop_centered_real(
    grid: &[(f64, f64)],
    size: usize,
    orig_width: u32,
    orig_height: u32,
) -> Vec<f64> {
    let (ox, oy) = centered_offset(size, orig_width, orig_height);
    let w = orig_width as usize;
    let h = orig_height as usize;
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = (oy + y) * size + ox;
        for x in 0..w {
            out.push(grid[row + x].0);
        }
    }
    out
}

/// Converts cropped `f64` values to a `Gray32` [`Plane`].
fn real_vec_to_gray32(values: &[f64], width: u32, height: u32) -> Result<Plane, ImageError> {
    let out: Vec<f32> = values.iter().map(|&v| v as f32).collect();
    Plane::from_samples(width, height, Samples::Gray32(out))
}

/// Computes the 2D forward FFT of `plane`.
///
/// Pads `plane` to a square power-of-2 grid of side
/// `size = width.max(height).next_power_of_two().max(2)` centered with finite-mean padding,
/// and returns `(power_spectrum_plane, spectrum)`:
/// - `power_spectrum_plane`: an 8-bit (`Gray8`) `size × size` DC-centered log-magnitude
///   spectrum `log(1 + |F|)` linearly auto-scaled to `[0..=255]`.
/// - `spectrum`: full unshifted complex `size × size` frequency bins for exact inverse
///   reconstruction via [`fft_inverse`].
pub fn fft_forward(plane: &Plane) -> Result<(Plane, FftSpectrum), ImageError> {
    let (orig_width, orig_height, _) = validate_plane_buffer(plane)?;
    let size = fft_size_for_dims(orig_width, orig_height)?;
    let (vals, mean) = extract_intensity_and_mean(plane)?;
    let mut data = embed_centered_real(&vals, orig_width, orig_height, size, mean);
    fft_2d_in_place(&mut data, size, false);

    // Build DC-centered (quadrant-swapped) log-magnitude power spectrum.
    let total = size * size;
    let half = size / 2;
    let mut logs = Vec::with_capacity(total);
    let mut min_log = f64::INFINITY;
    let mut max_log = f64::NEG_INFINITY;

    for sy in 0..size {
        let fy = (sy + half) % size;
        let row_off = fy * size;
        for sx in 0..size {
            let fx = (sx + half) % size;
            let (re, im) = data[row_off + fx];
            let mag = re.hypot(im);
            let log_mag = if mag.is_finite() { mag.ln_1p() } else { 0.0 };
            if log_mag.is_finite() {
                min_log = min_log.min(log_mag);
                max_log = max_log.max(log_mag);
            }
            logs.push(log_mag);
        }
    }

    let span = max_log - min_log;
    let ps_bytes: Vec<u8> = if span > 0.0 && span.is_finite() {
        logs.into_iter()
            .map(|v| {
                if v.is_finite() {
                    ((v - min_log) * 255.0 / span).round().clamp(0.0, 255.0) as u8
                } else {
                    0
                }
            })
            .collect()
    } else {
        vec![0u8; total]
    };

    let size_u32 = size as u32;
    let power_spectrum = Plane::from_samples(size_u32, size_u32, Samples::Gray8(ps_bytes))?;
    let spectrum = FftSpectrum {
        size,
        orig_width,
        orig_height,
        data,
    };
    Ok((power_spectrum, spectrum))
}

/// Computes the 2D inverse FFT of `spec`, optionally applying a frequency-domain `mask`.
///
/// If `mask` is `Some(mask_plane)`, its dimensions must match `spec.size × spec.size`.
/// Mask coordinates are interpreted in DC-centered (quadrant-swapped) space matching the
/// power spectrum from [`fft_forward`]: pixels whose intensity is `<= 0.0` (or non-finite)
/// zero out the corresponding frequency bin, while intensities `> 0.0` pass unchanged.
/// Returns a [`crate::PixelType::Gray32`] plane cropped back to
/// `spec.orig_width × spec.orig_height`.
pub fn fft_inverse(spec: &FftSpectrum, mask: Option<&Plane>) -> Result<Plane, ImageError> {
    if !spec.size.is_power_of_two() {
        return Err(ImageError::Corrupt(format!(
            "FFT spectrum size {} is not a power of 2",
            spec.size
        )));
    }
    let size_u32 = u32::try_from(spec.size)
        .map_err(|_| ImageError::ResourceLimit("FFT size exceeds u32 bounds".into()))?;
    let total = checked_pixels(size_u32, size_u32)?;
    if spec.data.len() != total {
        return Err(ImageError::Corrupt(format!(
            "FFT spectrum data length {} does not match {} × {}",
            spec.data.len(),
            spec.size,
            spec.size
        )));
    }
    checked_pixels(spec.orig_width, spec.orig_height)?;
    if spec.orig_width > size_u32 || spec.orig_height > size_u32 {
        return Err(ImageError::Corrupt(format!(
            "original dimensions {} × {} exceed spectrum size {}",
            spec.orig_width, spec.orig_height, spec.size
        )));
    }

    let mut grid = Vec::with_capacity(total);
    for &(re, im) in &spec.data {
        if !re.is_finite() || !im.is_finite() {
            return Err(ImageError::Corrupt(
                "FFT spectrum contains non-finite frequency bins".into(),
            ));
        }
        grid.push((re, im));
    }

    if let Some(mask_plane) = mask {
        validate_plane_buffer(mask_plane)?;
        if mask_plane.width() != size_u32 || mask_plane.height() != size_u32 {
            return Err(ImageError::Unsupported(format!(
                "FFT mask dimensions {} × {} must match spectrum size {} × {}",
                mask_plane.width(),
                mask_plane.height(),
                spec.size,
                spec.size
            )));
        }
        let half = spec.size / 2;
        let samples = mask_plane.samples();
        for sy in 0..spec.size {
            let fy = (sy + half) % spec.size;
            let dst_row = fy * spec.size;
            let mask_row = sy * spec.size;
            for sx in 0..spec.size {
                let fx = (sx + half) % spec.size;
                let intensity = samples.at(mask_row + sx).intensity();
                if !intensity.is_finite() || intensity <= 0.0 {
                    grid[dst_row + fx] = (0.0, 0.0);
                }
            }
        }
    }

    fft_2d_in_place(&mut grid, spec.size, true);
    let cropped = crop_centered_real(&grid, spec.size, spec.orig_width, spec.orig_height);
    real_vec_to_gray32(&cropped, spec.orig_width, spec.orig_height)
}

/// Computes unshifted `[0..size × 0..size]` symmetric bandpass + stripe weights.
fn build_bandpass_weights(
    size: usize,
    filter_large: f64,
    filter_small: f64,
    suppress: StripeSuppression,
) -> Vec<f64> {
    let size_f = size as f64;
    let half = size / 2;
    let scale_large = if filter_large > 0.0 {
        let factor = filter_large / size_f;
        factor * factor
    } else {
        0.0
    };
    let scale_small = if filter_small > 0.0 {
        let factor = filter_small / size_f;
        factor * factor
    } else {
        0.0
    };

    let mut weights = Vec::with_capacity(size * size);
    for fy in 0..size {
        let dfy = if fy <= half {
            fy as f64
        } else {
            (fy as f64) - size_f
        };
        let dfy2 = dfy * dfy;
        for fx in 0..size {
            let dfx = if fx <= half {
                fx as f64
            } else {
                (fx as f64) - size_f
            };
            let r2 = dfx * dfx + dfy2;

            let highpass = if scale_large > 0.0 {
                1.0 - (-r2 * scale_large).exp()
            } else {
                1.0
            };
            let lowpass = if scale_small > 0.0 {
                (-r2 * scale_small).exp()
            } else {
                1.0
            };
            let stripe = match suppress {
                StripeSuppression::None => 1.0,
                StripeSuppression::Horizontal => {
                    if dfy == 0.0 {
                        1.0
                    } else {
                        let sigma = (0.1 * dfy.abs()).max(1.8);
                        let ratio = dfx / sigma;
                        1.0 - (-ratio * ratio).exp()
                    }
                }
                StripeSuppression::Vertical => {
                    if dfx == 0.0 {
                        1.0
                    } else {
                        let sigma = (0.1 * dfx.abs()).max(1.8);
                        let ratio = dfy / sigma;
                        1.0 - (-ratio * ratio).exp()
                    }
                }
            };
            weights.push(highpass * lowpass * stripe);
        }
    }
    weights
}

/// Reflects an out-of-bounds index symmetrically into `[0, len)` (half-sample symmetric).
#[inline]
fn reflect_index(idx: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let period = (len * 2) as isize;
    let m = idx.rem_euclid(period) as usize;
    if m < len {
        m
    } else {
        len * 2 - 1 - m
    }
}

/// Embeds `vals` (`w × h`) centered into a `size × size` complex buffer with mirror-reflected borders.
fn embed_mirrored_real(vals: &[f64], width: u32, height: u32, size: usize) -> Vec<(f64, f64)> {
    let mut grid = Vec::with_capacity(size * size);
    let (ox, oy) = centered_offset(size, width, height);
    let w = width as usize;
    let h = height as usize;
    let ox_i = ox as isize;
    let oy_i = oy as isize;

    for gy in 0..size {
        let sy = reflect_index((gy as isize) - oy_i, h);
        let src_row = sy * w;
        for gx in 0..size {
            let sx = reflect_index((gx as isize) - ox_i, w);
            grid.push((vals[src_row + sx], 0.0));
        }
    }
    grid
}

/// Applies the bandpass frequency weights to a single spatial channel vector.
fn apply_weights_to_channel(
    vals: &[f64],
    width: u32,
    height: u32,
    size: usize,
    weights: &[f64],
) -> Vec<f64> {
    let mut grid = embed_mirrored_real(vals, width, height, size);
    fft_2d_in_place(&mut grid, size, false);
    for (bin, &w) in grid.iter_mut().zip(weights.iter()) {
        bin.0 *= w;
        bin.1 *= w;
    }
    fft_2d_in_place(&mut grid, size, true);
    crop_centered_real(&grid, size, width, height)
}

struct ExtractedChannels {
    channels: Vec<(Vec<f64>, f64)>,
    min: f64,
    max: f64,
}

/// Extracts `c` scalar channel buffers (`0..count`) and overall finite `[min, max]` bounds.
fn extract_channels_and_bounds(plane: &Plane) -> Result<ExtractedChannels, ImageError> {
    let (_, _, count) = validate_plane_buffer(plane)?;
    let (channels, n_ch): (Vec<Vec<f64>>, usize) = match plane.samples() {
        Samples::Gray8(v) => (vec![v.iter().map(|&x| f64::from(x)).collect()], 1),
        Samples::Gray16(v) => (vec![v.iter().map(|&x| f64::from(x)).collect()], 1),
        Samples::Gray32(v) => (vec![v.iter().map(|&x| f64::from(x)).collect()], 1),
        Samples::Rgb8(v) => (split_rgb_channels(v, count, 3, f64::from), 3),
        Samples::Rgb16(v) => (split_rgb_channels(v, count, 3, f64::from), 3),
        Samples::Rgba8(v) => (split_rgb_channels(v, count, 4, f64::from), 3),
        Samples::Rgba16(v) => (split_rgb_channels(v, count, 4, f64::from), 3),
    };

    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;
    let mut out = Vec::with_capacity(n_ch);

    for mut ch in channels {
        let mut sum = 0.0_f64;
        let mut finite_count = 0usize;
        for &val in &ch {
            if val.is_finite() {
                min_val = min_val.min(val);
                max_val = max_val.max(val);
                sum += val;
                finite_count += 1;
            }
        }
        let mean = if finite_count > 0 {
            sum / (finite_count as f64)
        } else {
            0.0
        };
        for val in &mut ch {
            if !val.is_finite() {
                *val = mean;
            }
        }
        out.push((ch, mean));
    }

    if min_val > max_val {
        min_val = 0.0;
        max_val = 0.0;
    }
    Ok(ExtractedChannels {
        channels: out,
        min: min_val,
        max: max_val,
    })
}

fn split_rgb_channels<T: Copy>(
    data: &[T],
    count: usize,
    stride: usize,
    to_f64: impl Fn(T) -> f64,
) -> Vec<Vec<f64>> {
    let mut r = Vec::with_capacity(count);
    let mut g = Vec::with_capacity(count);
    let mut b = Vec::with_capacity(count);
    for chunk in data.chunks_exact(stride) {
        r.push(to_f64(chunk[0]));
        g.push(to_f64(chunk[1]));
        b.push(to_f64(chunk[2]));
    }
    vec![r, g, b]
}

/// Rescales filtered channels linearly into `[orig_min, orig_max]` and restores the original [`Samples`] type.
fn autoscale_channels_to_plane(
    plane: &Plane,
    filtered: &[Vec<f64>],
    orig_min: f64,
    orig_max: f64,
) -> Result<Plane, ImageError> {
    let w = plane.width();
    let h = plane.height();
    let count = (w as usize) * (h as usize);

    let mut out_min = f64::INFINITY;
    let mut out_max = f64::NEG_INFINITY;
    for ch in filtered {
        for &v in ch {
            if v.is_finite() {
                out_min = out_min.min(v);
                out_max = out_max.max(v);
            }
        }
    }

    let in_span = orig_max - orig_min;
    let out_span = out_max - out_min;
    let map_val = |v: f64| -> f64 {
        if !v.is_finite() {
            orig_min
        } else if out_span > 1e-12 && in_span > 0.0 {
            orig_min + (v - out_min) * in_span / out_span
        } else {
            v
        }
    };

    let samples = match plane.samples() {
        Samples::Gray8(_) => Samples::Gray8(
            filtered[0]
                .iter()
                .map(|&v| map_val(v).round().clamp(0.0, 255.0) as u8)
                .collect(),
        ),
        Samples::Gray16(_) => Samples::Gray16(
            filtered[0]
                .iter()
                .map(|&v| map_val(v).round().clamp(0.0, 65535.0) as u16)
                .collect(),
        ),
        Samples::Gray32(_) => {
            Samples::Gray32(filtered[0].iter().map(|&v| map_val(v) as f32).collect())
        }
        Samples::Rgb8(_) => {
            let mut rgb = Vec::with_capacity(count * 3);
            for i in 0..count {
                for ch in filtered.iter().take(3) {
                    rgb.push(map_val(ch[i]).round().clamp(0.0, 255.0) as u8);
                }
            }
            Samples::Rgb8(rgb)
        }
        Samples::Rgb16(_) => {
            let mut rgb = Vec::with_capacity(count * 3);
            for i in 0..count {
                for ch in filtered.iter().take(3) {
                    rgb.push(map_val(ch[i]).round().clamp(0.0, 65535.0) as u16);
                }
            }
            Samples::Rgb16(rgb)
        }
        Samples::Rgba8(orig) => {
            let mut rgba = Vec::with_capacity(count * 4);
            for i in 0..count {
                for ch in filtered.iter().take(3) {
                    rgba.push(map_val(ch[i]).round().clamp(0.0, 255.0) as u8);
                }
                rgba.push(orig[i * 4 + 3]);
            }
            Samples::Rgba8(rgba)
        }
        Samples::Rgba16(orig) => {
            let mut rgba = Vec::with_capacity(count * 4);
            for i in 0..count {
                for ch in filtered.iter().take(3) {
                    rgba.push(map_val(ch[i]).round().clamp(0.0, 65535.0) as u16);
                }
                rgba.push(orig[i * 4 + 3]);
            }
            Samples::Rgba16(rgba)
        }
    };
    Plane::from_samples(w, h, samples)
}

/// Applies ImageJ's frequency-domain Gaussian bandpass and optional stripe suppression filter.
///
/// - `filter_large`: attenuates spatial structures larger than `filter_large` pixels when `> 0.0`
///   (smooth Gaussian high-pass `1 - exp(-(filter_large / N * r)^2)`, removing DC).
/// - `filter_small`: attenuates spatial structures smaller than `filter_small` pixels when `> 0.0`
///   (smooth Gaussian low-pass `exp(-(filter_small / N * r)^2)`).
/// - `suppress`: optional [`StripeSuppression`] along the vertical (`Horizontal`) or horizontal
///   (`Vertical`) frequency axis excluding DC.
/// - `autoscale`: when `false`, returns an unscaled [`crate::PixelType::Gray32`] plane of the
///   filtered intensity (preserving negative values after DC removal); when `true`, linearly
///   rescales the filtered output to the input plane's `[min, max]` dynamic range and preserves
///   the original [`crate::PixelType`] (filtering RGB channels and keeping alpha intact).
pub fn fft_bandpass(
    plane: &Plane,
    filter_large: f64,
    filter_small: f64,
    suppress: StripeSuppression,
    autoscale: bool,
) -> Result<Plane, ImageError> {
    if !filter_large.is_finite() || !filter_small.is_finite() {
        return Err(ImageError::Unsupported(
            "bandpass filter cutoffs must be finite".into(),
        ));
    }
    let (w, h, _) = validate_plane_buffer(plane)?;
    let size = fft_size_for_dims(w, h)?;
    let weights = build_bandpass_weights(size, filter_large, filter_small, suppress);

    if !autoscale {
        let (vals, _) = extract_intensity_and_mean(plane)?;
        let filtered = apply_weights_to_channel(&vals, w, h, size, &weights);
        return real_vec_to_gray32(&filtered, w, h);
    }

    let extracted = extract_channels_and_bounds(plane)?;
    let mut filtered_channels = Vec::with_capacity(extracted.channels.len());
    for (vals, _) in extracted.channels {
        filtered_channels.push(apply_weights_to_channel(&vals, w, h, size, &weights));
    }
    autoscale_channels_to_plane(plane, &filtered_channels, extracted.min, extracted.max)
}

/// Converts `filter` intensities into normalized `[0.0..=1.0]` weights.
fn normalize_filter_weights(filter: &Plane) -> Result<(u32, u32, Vec<f64>), ImageError> {
    let (fw, fh, count) = validate_plane_buffer(filter)?;
    let samples = filter.samples();
    let mut raw = Vec::with_capacity(count);
    let mut max_f32 = 0.0_f64;

    for i in 0..count {
        let val = samples.at(i).intensity();
        if val.is_finite() {
            max_f32 = max_f32.max(val);
        }
        raw.push(val);
    }

    let scale = match filter.pixel_type() {
        crate::PixelType::Gray8 | crate::PixelType::Rgb8 | crate::PixelType::Rgba8 => 1.0 / 255.0,
        crate::PixelType::Gray16 | crate::PixelType::Rgb16 | crate::PixelType::Rgba16 => {
            1.0 / 65535.0
        }
        crate::PixelType::Gray32 => {
            if max_f32 > 1.0 {
                1.0 / max_f32
            } else {
                1.0
            }
        }
    };

    let weights = raw
        .into_iter()
        .map(|v| {
            if v.is_finite() {
                (v * scale).clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .collect();
    Ok((fw, fh, weights))
}

/// Bilinearly samples a `fw × fh` slice at `(sx, sy)` mapped onto a `size × size` grid.
fn sample_filter_bilinear(
    weights: &[f64],
    fw: u32,
    fh: u32,
    sx: usize,
    sy: usize,
    size: usize,
) -> f64 {
    let fw_u = fw as usize;
    let fh_u = fh as usize;
    if fw_u == size && fh_u == size {
        return weights[sy * fw_u + sx];
    }

    let gx =
        ((sx as f64 + 0.5) * (fw_u as f64) / (size as f64) - 0.5).clamp(0.0, (fw_u - 1) as f64);
    let gy =
        ((sy as f64 + 0.5) * (fh_u as f64) / (size as f64) - 0.5).clamp(0.0, (fh_u - 1) as f64);
    let x0 = gx.floor() as usize;
    let y0 = gy.floor() as usize;
    let x1 = (x0 + 1).min(fw_u - 1);
    let y1 = (y0 + 1).min(fh_u - 1);
    let tx = gx - (x0 as f64);
    let ty = gy - (y0 as f64);

    let v00 = weights[y0 * fw_u + x0];
    let v10 = weights[y0 * fw_u + x1];
    let v01 = weights[y1 * fw_u + x0];
    let v11 = weights[y1 * fw_u + x1];
    let top = v00 + (v10 - v00) * tx;
    let bot = v01 + (v11 - v01) * tx;
    top + (bot - top) * ty
}

/// Multiplies the DC-centered FFT spectrum of `plane` by normalized `[0.0..=1.0]` weights
/// from `filter`, resizing `filter` bilinearly to `size × size` if needed, then transforms
/// back to a [`crate::PixelType::Gray32`] plane cropped to `plane`'s dimensions.
pub fn fft_custom_filter(plane: &Plane, filter: &Plane) -> Result<Plane, ImageError> {
    let (w, h, _) = validate_plane_buffer(plane)?;
    let size = fft_size_for_dims(w, h)?;
    let (fw, fh, f_weights) = normalize_filter_weights(filter)?;
    let (vals, mean) = extract_intensity_and_mean(plane)?;

    let mut grid = embed_centered_real(&vals, w, h, size, mean);
    fft_2d_in_place(&mut grid, size, false);

    let half = size / 2;
    for sy in 0..size {
        let fy = (sy + half) % size;
        let row_off = fy * size;
        for sx in 0..size {
            let fx = (sx + half) % size;
            let weight = sample_filter_bilinear(&f_weights, fw, fh, sx, sy, size);
            grid[row_off + fx].0 *= weight;
            grid[row_off + fx].1 *= weight;
        }
    }

    fft_2d_in_place(&mut grid, size, true);
    let cropped = crop_centered_real(&grid, size, w, h);
    real_vec_to_gray32(&cropped, w, h)
}

/// Embeds kernel `b` (`bw × bh`) zero-padded into `size × size` with `(bw / 2, bh / 2)` mapped to `(0, 0)`.
fn embed_kernel_centered_origin(vals: &[f64], bw: u32, bh: u32, size: usize) -> Vec<(f64, f64)> {
    let mut grid = vec![(0.0, 0.0); size * size];
    let w = bw as usize;
    let h = bh as usize;
    let cx = w / 2;
    let cy = h / 2;
    for y in 0..h {
        let dy = (y + size - cy) % size;
        let dst_row = dy * size;
        let src_row = y * w;
        for x in 0..w {
            let dx = (x + size - cx) % size;
            grid[dst_row + dx] = (vals[src_row + x], 0.0);
        }
    }
    grid
}

/// Computes frequency-domain correlation, convolution, or Wiener deconvolution of `a` and `b`.
///
/// Both inputs are padded to the common square power-of-2 grid
/// `size = a.width().max(a.height()).max(b.width()).max(b.height()).next_power_of_two().max(2)`:
/// - `Correlate`: computes `F(a) * conj(F(b))` with mean-value padding and quadrant-swaps the
///   output so zero-lag rests at `(a.width() / 2, a.height() / 2)`; a shift `(dx, dy)` of `a`
///   relative to `b` produces a peak at `(a.width() / 2 + dx, a.height() / 2 + dy)`.
/// - `Convolve`: convolves `a` with kernel/PSF `b` (zero-padded outside `b` and centered at
///   `(b.width() / 2, b.height() / 2)` so centered kernels introduce no spatial shift).
/// - `Deconvolve`: applies regularized Wiener deconvolution
///   `F(a) * conj(F(b)) / (|F(b)|^2 + eps)` with `eps = (max(|F(b)|^2) * 1e-8).max(1e-12)`.
///
/// Returns a [`crate::PixelType::Gray32`] plane of dimensions `a.width() × a.height()`.
pub fn fft_fd_math(a: &Plane, b: &Plane, op: FdMathOp) -> Result<Plane, ImageError> {
    let (aw, ah, _) = validate_plane_buffer(a)?;
    let (bw, bh, _) = validate_plane_buffer(b)?;
    let size = fft_size_for_dims(aw.max(bw), ah.max(bh))?;

    let (vals_a, mean_a) = extract_intensity_and_mean(a)?;
    let mut spec_a = embed_centered_real(&vals_a, aw, ah, size, mean_a);
    fft_2d_in_place(&mut spec_a, size, false);

    let mut spec_b = match op {
        FdMathOp::Correlate => {
            let (vals_b, mean_b) = extract_intensity_and_mean(b)?;
            embed_centered_real(&vals_b, bw, bh, size, mean_b)
        }
        FdMathOp::Convolve | FdMathOp::Deconvolve => {
            // For PSF/kernel inputs, non-finite values default to 0.0 so kernel support stays zero-padded.
            let (_, _, b_count) = validate_plane_buffer(b)?;
            let mut vals_b = Vec::with_capacity(b_count);
            for i in 0..b_count {
                let raw = b.samples().at(i).intensity();
                vals_b.push(if raw.is_finite() { raw } else { 0.0 });
            }
            embed_kernel_centered_origin(&vals_b, bw, bh, size)
        }
    };
    fft_2d_in_place(&mut spec_b, size, false);

    match op {
        FdMathOp::Correlate => {
            for (ca, &cb) in spec_a.iter_mut().zip(spec_b.iter()) {
                let (ar, ai) = *ca;
                let (br, bi) = cb;
                *ca = (ar * br + ai * bi, ai * br - ar * bi);
            }
        }
        FdMathOp::Convolve => {
            for (ca, &cb) in spec_a.iter_mut().zip(spec_b.iter()) {
                let (ar, ai) = *ca;
                let (br, bi) = cb;
                *ca = (ar * br - ai * bi, ar * bi + ai * br);
            }
        }
        FdMathOp::Deconvolve => {
            let max_mag2 = spec_b
                .iter()
                .map(|&(br, bi)| br * br + bi * bi)
                .fold(0.0_f64, f64::max);
            let eps = (max_mag2 * 1e-8).max(1e-12);
            for (ca, &cb) in spec_a.iter_mut().zip(spec_b.iter()) {
                let (ar, ai) = *ca;
                let (br, bi) = cb;
                let denom = br * br + bi * bi + eps;
                *ca = ((ar * br + ai * bi) / denom, (ai * br - ar * bi) / denom);
            }
        }
    }

    fft_2d_in_place(&mut spec_a, size, true);

    let cropped = if op == FdMathOp::Correlate {
        let half = size / 2;
        let (ox, oy) = centered_offset(size, aw, ah);
        let w = aw as usize;
        let h = ah as usize;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let src_y = (oy + y + half) % size;
            let row = src_y * size;
            for x in 0..w {
                let src_x = (ox + x + half) % size;
                out.push(spec_a[row + src_x].0);
            }
        }
        out
    } else {
        crop_centered_real(&spec_a, size, aw, ah)
    };

    real_vec_to_gray32(&cropped, aw, ah)
}

/// Cyclically shifts `src` by `(w / 2, h / 2)` for multi-channel pixel buffers.
fn swap_quadrants_slice<T: Copy>(src: &[T], w: usize, h: usize, channels: usize) -> Vec<T> {
    let half_x = w / 2;
    let half_y = h / 2;
    let mut dst = Vec::with_capacity(src.len());
    for y in 0..h {
        let sy = (y + half_y) % h;
        let row = sy * w;
        for x in 0..w {
            let sx = (x + half_x) % w;
            let idx = (row + sx) * channels;
            dst.extend_from_slice(&src[idx..idx + channels]);
        }
    }
    dst
}

/// Swaps quadrants Q1<->Q3 and Q2<->Q4 using generalized half-shift `(width / 2, height / 2)`,
/// preserving exact [`crate::PixelType`] and RGB/RGBA alpha channels.
pub fn swap_quadrants(plane: &Plane) -> Result<Plane, ImageError> {
    let (w, h, _) = validate_plane_buffer(plane)?;
    let wu = w as usize;
    let hu = h as usize;
    let samples = match plane.samples() {
        Samples::Gray8(v) => Samples::Gray8(swap_quadrants_slice(v, wu, hu, 1)),
        Samples::Gray16(v) => Samples::Gray16(swap_quadrants_slice(v, wu, hu, 1)),
        Samples::Gray32(v) => Samples::Gray32(swap_quadrants_slice(v, wu, hu, 1)),
        Samples::Rgb8(v) => Samples::Rgb8(swap_quadrants_slice(v, wu, hu, 3)),
        Samples::Rgb16(v) => Samples::Rgb16(swap_quadrants_slice(v, wu, hu, 3)),
        Samples::Rgba8(v) => Samples::Rgba8(swap_quadrants_slice(v, wu, hu, 4)),
        Samples::Rgba16(v) => Samples::Rgba16(swap_quadrants_slice(v, wu, hu, 4)),
    };
    Plane::from_samples(w, h, samples)
}
