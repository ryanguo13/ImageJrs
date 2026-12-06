use crate::{ImageError, Plane, RectRoi, Samples, Selection};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    FlipHorizontal,
    FlipVertical,
    RotateRight,
    RotateLeft,
    Crop(RectRoi),
    To8 { black: f64, white: f64 },
    To16 { black: f64, white: f64 },
    To32,
    Add(f64),
    Gaussian(f64),
    Median(f64),
    Mask { low: f64, high: f64 },
    Erode,
    Dilate,
}

impl Plane {
    pub fn process(
        &self,
        operation: Operation,
        selection: Option<&Selection>,
    ) -> Result<Plane, ImageError> {
        match operation {
            Operation::FlipHorizontal
            | Operation::FlipVertical
            | Operation::RotateRight
            | Operation::RotateLeft
            | Operation::Crop(_) => self.transform(operation),
            Operation::To8 { black, white }
                if black.is_finite() && white.is_finite() && black <= white =>
            {
                let values = match self.samples {
                    Samples::Gray8(_) => return Ok(self.clone()),
                    Samples::Gray32(_) if white == black => self
                        .intensities()
                        .map(|value| if value > black { 255 } else { 0 })
                        .collect(),
                    Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_) => {
                        let scale = 256.0 / (white - black + 1.0);
                        self.intensities()
                            .map(|value| ((value - black) * scale).round() as u8)
                            .collect()
                    }
                    Samples::Gray32(_) => {
                        let scale = 255.0 / (white - black);
                        self.intensities()
                            .map(|value| ((value - black) * scale).round() as u8)
                            .collect()
                    }
                    Samples::Rgb8(_) | Samples::Rgba8(_) => self
                        .intensities()
                        .map(|value| value.round() as u8)
                        .collect(),
                };
                Ok(self.with_samples(Samples::Gray8(values)))
            }
            Operation::To8 { .. } => Err(invalid("invalid display range for 8-bit conversion")),
            Operation::To16 { black, white }
                if black.is_finite() && white.is_finite() && white >= black =>
            {
                let (offset, scale) = match self.samples {
                    Samples::Gray16(_) => return Ok(self.clone()),
                    Samples::Gray32(_) if white > black => (black, 65535.0 / (white - black)),
                    Samples::Gray32(_) => (black, 1.0),
                    _ => (0.0, 1.0),
                };
                let values = self
                    .intensities()
                    .map(|value| ((value - offset) * scale).round() as u16)
                    .collect();
                Ok(self.with_samples(Samples::Gray16(values)))
            }
            Operation::To16 { .. } => Err(invalid("invalid display range for 16-bit conversion")),
            Operation::To32 => Ok(self.with_samples(Samples::Gray32(
                self.intensities().map(|value| value as f32).collect(),
            ))),
            Operation::Mask { low, high } if low.is_finite() && high.is_finite() && low <= high => {
                let values = self
                    .intensities()
                    .enumerate()
                    .map(|(index, value)| {
                        if selected(selection, self.width, index) && (low..=high).contains(&value) {
                            255
                        } else {
                            0
                        }
                    })
                    .collect();
                Ok(self.with_samples(Samples::Gray8(values)))
            }
            Operation::Mask { .. } => Err(invalid("threshold bounds must be finite and ordered")),
            Operation::Erode | Operation::Dilate => {
                self.morphology(operation == Operation::Dilate, selection)
            }
            Operation::Add(constant) if constant.is_finite() => {
                let delta = match self.samples {
                    Samples::Gray32(_) => constant,
                    _ => constant.trunc(),
                };
                self.map_components(selection, |input, output| {
                    for (value, &source) in output.iter_mut().zip(input) {
                        *value = source + delta;
                    }
                })
            }
            Operation::Gaussian(sigma) if sigma.is_finite() && (0.1..=64.0).contains(&sigma) => {
                let accuracy = match self.samples {
                    Samples::Gray8(_) | Samples::Rgb8(_) | Samples::Rgba8(_) => 0.002,
                    Samples::Gray16(_)
                    | Samples::Gray32(_)
                    | Samples::Rgb16(_)
                    | Samples::Rgba16(_) => 0.0002,
                };
                self.map_components(selection, |input, output| {
                    gaussian(input, output, self.width as usize, sigma, accuracy)
                })
            }
            Operation::Median(radius) if radius.is_finite() && (0.5..=10.0).contains(&radius) => {
                self.map_components(selection, |input, output| {
                    median(input, output, self.width as usize, radius)
                })
            }
            _ => Err(invalid("invalid processing parameter")),
        }
    }

    fn transform(&self, operation: Operation) -> Result<Plane, ImageError> {
        let (w, h) = (self.width, self.height);
        let (width, height) = match operation {
            Operation::RotateRight | Operation::RotateLeft => (h, w),
            Operation::Crop(roi)
                if roi.x0 < roi.x1 && roi.y0 < roi.y1 && roi.x1 <= w && roi.y1 <= h =>
            {
                (roi.x1 - roi.x0, roi.y1 - roi.y0)
            }
            Operation::Crop(_) => return Err(invalid("crop selection is outside the image")),
            _ => (w, h),
        };
        let source_index = |i: usize| {
            let x = i as u32 % width;
            let y = i as u32 / width;
            let (sx, sy) = match operation {
                Operation::FlipHorizontal => (w - 1 - x, y),
                Operation::FlipVertical => (x, h - 1 - y),
                Operation::RotateRight => (y, h - 1 - x),
                Operation::RotateLeft => (w - 1 - y, x),
                Operation::Crop(roi) => (x + roi.x0, y + roi.y0),
                _ => unreachable!(),
            };
            (sy * w + sx) as usize
        };
        let indices = || (0..width as usize * height as usize).map(source_index);
        let permute_stride = |values: &[u8], stride: usize| -> Vec<u8> {
            indices()
                .flat_map(|i| values[i * stride..i * stride + stride].iter().copied())
                .collect()
        };
        let permute_stride_u16 = |values: &[u16], stride: usize| -> Vec<u16> {
            indices()
                .flat_map(|i| values[i * stride..i * stride + stride].iter().copied())
                .collect()
        };
        let samples = match &self.samples {
            Samples::Gray8(values) => Samples::Gray8(indices().map(|i| values[i]).collect()),
            Samples::Gray16(values) => Samples::Gray16(indices().map(|i| values[i]).collect()),
            Samples::Gray32(values) => Samples::Gray32(indices().map(|i| values[i]).collect()),
            Samples::Rgb8(values) => Samples::Rgb8(permute_stride(values, 3)),
            Samples::Rgb16(values) => Samples::Rgb16(permute_stride_u16(values, 3)),
            Samples::Rgba8(values) => Samples::Rgba8(permute_stride(values, 4)),
            Samples::Rgba16(values) => Samples::Rgba16(permute_stride_u16(values, 4)),
        };
        Ok(Plane {
            width,
            height,
            samples,
        })
    }

    pub fn paste(&self, other: &Plane, [x, y]: [u32; 2]) -> Result<Plane, ImageError> {
        let mut target = self.clone();
        let start_x = x as usize;
        let start_y = y as usize;
        let width = self.width as usize;
        let other_width = other.width as usize;
        let copy_width = other_width.min(width.saturating_sub(start_x));
        let copy_height =
            (other.height as usize).min((self.height as usize).saturating_sub(start_y));
        if copy_width == 0 || copy_height == 0 {
            return Err(invalid("paste position is outside the image"));
        }
        macro_rules! copy_rows {
            ($dest:expr, $source:expr, $channels:expr) => {{
                let channels = $channels;
                for row in 0..copy_height {
                    let start = ((start_y + row) * width + start_x) * channels;
                    let base = row * other_width * channels;
                    $dest[start..start + copy_width * channels]
                        .copy_from_slice(&$source[base..base + copy_width * channels]);
                }
            }};
        }
        match (&mut target.samples, &other.samples) {
            (Samples::Gray8(dest), Samples::Gray8(source)) => copy_rows!(dest, source, 1),
            (Samples::Gray16(dest), Samples::Gray16(source)) => copy_rows!(dest, source, 1),
            (Samples::Gray32(dest), Samples::Gray32(source)) => copy_rows!(dest, source, 1),
            (Samples::Rgb8(dest), Samples::Rgb8(source)) => copy_rows!(dest, source, 3),
            (Samples::Rgb16(dest), Samples::Rgb16(source)) => copy_rows!(dest, source, 3),
            (Samples::Rgba8(dest), Samples::Rgba8(source)) => copy_rows!(dest, source, 4),
            (Samples::Rgba16(dest), Samples::Rgba16(source)) => copy_rows!(dest, source, 4),
            _ => return Err(invalid("paste requires matching image types")),
        }
        Ok(target)
    }

    pub fn intensities(&self) -> impl Iterator<Item = f64> + '_ {
        (0..self.width as usize * self.height as usize)
            .map(|index| self.samples.at(index).intensity())
    }

    fn with_samples(&self, samples: Samples) -> Plane {
        Plane {
            width: self.width,
            height: self.height,
            samples,
        }
    }

    fn map_components(
        &self,
        selection: Option<&Selection>,
        transform: impl Fn(&[f64], &mut [f64]),
    ) -> Result<Plane, ImageError> {
        let map = |input: Vec<f64>| {
            let mut output = vec![0.0; input.len()];
            transform(&input, &mut output);
            for (index, value) in output.iter_mut().enumerate() {
                if !selected(selection, self.width, index) {
                    *value = input[index];
                }
            }
            output
        };
        let samples = match &self.samples {
            Samples::Gray8(values) => Samples::Gray8(
                map(values.iter().map(|&value| f64::from(value)).collect())
                    .into_iter()
                    .map(|value| value.round() as u8)
                    .collect(),
            ),
            Samples::Gray16(values) => Samples::Gray16(
                map(values.iter().map(|&value| f64::from(value)).collect())
                    .into_iter()
                    .map(|value| value.round() as u16)
                    .collect(),
            ),
            Samples::Gray32(values) => Samples::Gray32(
                map(values.iter().map(|&value| f64::from(value)).collect())
                    .into_iter()
                    .map(|value| value as f32)
                    .collect(),
            ),
            Samples::Rgb8(values) => Samples::Rgb8(map_rgb_components(
                values,
                3,
                f64::from,
                |v| v.round() as u8,
                &map,
            )),
            Samples::Rgb16(values) => Samples::Rgb16(map_rgb_components(
                values,
                3,
                f64::from,
                |v| v.round() as u16,
                &map,
            )),
            Samples::Rgba8(values) => Samples::Rgba8(map_rgb_components(
                values,
                4,
                f64::from,
                |v| v.round() as u8,
                &map,
            )),
            Samples::Rgba16(values) => Samples::Rgba16(map_rgb_components(
                values,
                4,
                f64::from,
                |v| v.round() as u16,
                &map,
            )),
        };
        Ok(self.with_samples(samples))
    }

    fn morphology(&self, dilate: bool, selection: Option<&Selection>) -> Result<Plane, ImageError> {
        let input = self.binary()?;
        let width = self.width as usize;
        let height = self.height as usize;
        let mut output = input.to_vec();
        for (index, pixel) in output.iter_mut().enumerate() {
            if !selected(selection, self.width, index) {
                continue;
            }
            let x = index % width;
            let y = index / width;
            let neighbors = neighborhood(x, y, width, height, 1);
            let value = if dilate {
                neighbors.into_iter().any(|neighbor| input[neighbor] == 255)
            } else {
                x > 0
                    && y > 0
                    && x + 1 < width
                    && y + 1 < height
                    && neighbors.into_iter().all(|neighbor| input[neighbor] == 255)
            };
            *pixel = if value { 255 } else { 0 };
        }
        Ok(self.with_samples(Samples::Gray8(output)))
    }

    fn binary(&self) -> Result<&[u8], ImageError> {
        match &self.samples {
            Samples::Gray8(values) if values.iter().all(|&value| matches!(value, 0 | 255)) => {
                Ok(values)
            }
            _ => Err(invalid("expected an 8-bit binary image")),
        }
    }

    pub fn particles(&self, selection: Option<&Selection>) -> Result<Vec<Particle>, ImageError> {
        let pixels = self.binary()?;
        let mut visited = vec![false; pixels.len()];
        let mut queue = VecDeque::new();
        let mut particles = Vec::new();
        let width = self.width as usize;
        let height = self.height as usize;
        for start in 0..pixels.len() {
            if visited[start] || pixels[start] == 0 || !selected(selection, self.width, start) {
                continue;
            }
            queue.push_back(start);
            visited[start] = true;
            let mut count = 0;
            let mut bounds = RectRoi {
                x0: self.width,
                y0: self.height,
                x1: 0,
                y1: 0,
            };
            while let Some(index) = queue.pop_front() {
                count += 1;
                let (x, y) = (index % width, index / width);
                bounds.x0 = bounds.x0.min(x as u32);
                bounds.y0 = bounds.y0.min(y as u32);
                bounds.x1 = bounds.x1.max(x as u32 + 1);
                bounds.y1 = bounds.y1.max(y as u32 + 1);
                for neighbor in neighborhood(x, y, width, height, 1) {
                    if !visited[neighbor]
                        && pixels[neighbor] == 255
                        && selected(selection, self.width, neighbor)
                    {
                        queue.push_back(neighbor);
                        visited[neighbor] = true;
                    }
                }
            }
            particles.push(Particle { count, bounds });
        }
        Ok(particles)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Particle {
    pub count: u64,
    pub bounds: RectRoi,
}

fn map_rgb_components<T: Copy>(
    values: &[T],
    stride: usize,
    to_f64: impl Fn(T) -> f64,
    from_f64: impl Fn(f64) -> T,
    map: &impl Fn(Vec<f64>) -> Vec<f64>,
) -> Vec<T> {
    let mut out = values.to_vec();
    for component in 0..3 {
        let input = values
            .chunks_exact(stride)
            .map(|pixel| to_f64(pixel[component]))
            .collect();
        for (target, value) in out.chunks_exact_mut(stride).zip(map(input)) {
            target[component] = from_f64(value);
        }
    }
    out
}

fn selected(selection: Option<&Selection>, width: u32, index: usize) -> bool {
    selection.is_none_or(|shape| shape.contains(index as u32 % width, index as u32 / width))
}

fn neighborhood(
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    radius: usize,
) -> impl Iterator<Item = usize> {
    (y.saturating_sub(radius)..=(y + radius).min(height - 1)).flat_map(move |row| {
        (x.saturating_sub(radius)..=(x + radius).min(width - 1)).map(move |col| row * width + col)
    })
}

const PARALLEL_THRESHOLD: usize = 65_536;

fn worker_count(pixel_count: usize, bands: usize) -> usize {
    if pixel_count < PARALLEL_THRESHOLD || bands <= 1 {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(bands)
        .max(1)
}

fn parallel_row_bands(
    output: &mut [f64],
    width: usize,
    height: usize,
    work: &(impl Fn(usize, &mut [f64]) + Sync),
) {
    let workers = worker_count(output.len(), height);
    if workers <= 1 {
        work(0, output);
        return;
    }
    let rows_per_band = height.div_ceil(workers);
    let band_len = rows_per_band * width;
    std::thread::scope(|scope| {
        let mut bands = output.chunks_mut(band_len).enumerate();
        let first = bands.next();
        for (band_idx, band) in bands {
            let start_row = band_idx * rows_per_band;
            scope.spawn(move || work(start_row, band));
        }
        if let Some((band_idx, band)) = first {
            let start_row = band_idx * rows_per_band;
            work(start_row, band);
        }
    });
}

fn gaussian(input: &[f64], output: &mut [f64], width: usize, sigma: f64, accuracy: f64) {
    if input.is_empty() || width == 0 {
        return;
    }
    let height = input.len() / width;
    let radius = (sigma * (-2.0 * accuracy.ln()).sqrt()).ceil() as isize;
    let mut weights: Vec<_> = (-radius..=radius)
        .map(|offset| (-0.5 * (offset as f64 / sigma).powi(2)).exp())
        .collect();
    let mass: f64 = weights.iter().sum();
    weights.iter_mut().for_each(|weight| *weight /= mass);
    let mut temporary = vec![0.0; input.len()];
    convolve(input, &mut temporary, width, height, &weights, true);
    convolve(&temporary, output, width, height, &weights, false);
}

fn convolve(
    input: &[f64],
    output: &mut [f64],
    width: usize,
    height: usize,
    weights: &[f64],
    horizontal: bool,
) {
    if output.is_empty() || width == 0 || height == 0 {
        return;
    }
    parallel_row_bands(output, width, height, &|start_row, band| {
        convolve_rows(input, band, start_row, width, height, weights, horizontal);
    });
}

fn convolve_rows(
    input: &[f64],
    output: &mut [f64],
    start_row: usize,
    width: usize,
    height: usize,
    weights: &[f64],
    horizontal: bool,
) {
    let radius = (weights.len() / 2) as isize;
    if horizontal {
        let r = radius as usize;
        let odd_kernel = weights.len() == 2 * r + 1;
        for (local_row, row_out) in output.chunks_exact_mut(width).enumerate() {
            let row_offset = (start_row + local_row) * width;
            let row_in = &input[row_offset..row_offset + width];
            let convolve_x = |x: usize| {
                let xi = x as isize;
                weights
                    .iter()
                    .enumerate()
                    .map(|(tap, weight)| {
                        let sx = (xi + tap as isize - radius).clamp(0, width as isize - 1) as usize;
                        row_in[sx] * weight
                    })
                    .sum()
            };
            if odd_kernel && width > 2 * r {
                for (x, value) in row_out[..r].iter_mut().enumerate() {
                    *value = convolve_x(x);
                }
                for (offset, value) in row_out[r..width - r].iter_mut().enumerate() {
                    let x = r + offset;
                    *value = row_in[x - r..=x + r]
                        .iter()
                        .zip(weights)
                        .map(|(sample, weight)| sample * weight)
                        .sum();
                }
                for (offset, value) in row_out[width - r..].iter_mut().enumerate() {
                    *value = convolve_x(width - r + offset);
                }
            } else {
                for (x, value) in row_out.iter_mut().enumerate() {
                    *value = convolve_x(x);
                }
            }
        }
    } else {
        let mut tap_rows: Vec<&[f64]> = Vec::with_capacity(weights.len());
        for (local_row, row_out) in output.chunks_exact_mut(width).enumerate() {
            let y = (start_row + local_row) as isize;
            tap_rows.clear();
            for tap in 0..weights.len() {
                let sy = (y + tap as isize - radius).clamp(0, height as isize - 1) as usize;
                tap_rows.push(&input[sy * width..(sy + 1) * width]);
            }
            for (x, value) in row_out.iter_mut().enumerate() {
                *value = tap_rows
                    .iter()
                    .zip(weights)
                    .map(|(row, weight)| row[x] * weight)
                    .sum();
            }
        }
    }
}

fn median(input: &[f64], output: &mut [f64], width: usize, radius: f64) {
    if input.is_empty() || width == 0 {
        return;
    }
    let height = input.len() / width;
    let offsets = median_offsets(radius);
    parallel_row_bands(output, width, height, &|start_row, band| {
        median_rows(input, band, start_row, width, height, &offsets);
    });
}

fn median_offsets(radius: f64) -> Vec<(isize, isize)> {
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
    offsets
}

fn median_rows(
    input: &[f64],
    output: &mut [f64],
    start_row: usize,
    width: usize,
    height: usize,
    offsets: &[(isize, isize)],
) {
    let mut above = Vec::with_capacity(offsets.len());
    let mut below = Vec::with_capacity(offsets.len());
    for (local_row, row_out) in output.chunks_exact_mut(width).enumerate() {
        let row_index = start_row + local_row;
        let y = row_index as isize;
        let row_in = &input[row_index * width..(row_index + 1) * width];
        for (x_usize, value) in row_out.iter_mut().enumerate() {
            let center = row_in[x_usize];
            if center.is_nan() {
                *value = f64::NAN;
                continue;
            }
            let x = x_usize as isize;
            above.clear();
            below.clear();
            let mut non_nan = 0usize;
            for &(dx, dy) in offsets {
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
    }
}

fn invalid(reason: &str) -> ImageError {
    ImageError::Unsupported(reason.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_convolve_and_median_are_bit_identical_to_serial_512x512() {
        let width = 512usize;
        let height = 512usize;
        let mut input: Vec<f64> = (0..width * height)
            .map(|i| ((i.wrapping_mul(37) % 1009) as f64) * 0.25 - 50.0)
            .collect();
        input[12 * width + 13] = f64::NAN;
        input[12 * width + 14] = f64::INFINITY;
        input[250 * width + 250] = f64::NEG_INFINITY;
        input[500 * width + 500] = -0.0;

        let sigma = 2.0_f64;
        let accuracy = 0.0002_f64;
        let radius = (sigma * (-2.0 * accuracy.ln()).sqrt()).ceil() as isize;
        let mut weights: Vec<_> = (-radius..=radius)
            .map(|offset| (-0.5 * (offset as f64 / sigma).powi(2)).exp())
            .collect();
        let mass: f64 = weights.iter().sum();
        weights.iter_mut().for_each(|w| *w /= mass);

        let mut serial_h = vec![0.0; input.len()];
        let mut parallel_h = vec![0.0; input.len()];
        convolve_rows(&input, &mut serial_h, 0, width, height, &weights, true);
        convolve(&input, &mut parallel_h, width, height, &weights, true);
        for (s, p) in serial_h.iter().zip(&parallel_h) {
            assert_eq!(s.to_bits(), p.to_bits());
        }

        let mut serial_v = vec![0.0; input.len()];
        let mut parallel_v = vec![0.0; input.len()];
        convolve_rows(&serial_h, &mut serial_v, 0, width, height, &weights, false);
        convolve(&parallel_h, &mut parallel_v, width, height, &weights, false);
        for (s, p) in serial_v.iter().zip(&parallel_v) {
            assert_eq!(s.to_bits(), p.to_bits());
        }

        let offsets = median_offsets(2.0);
        let mut serial_med = vec![0.0; input.len()];
        let mut parallel_med = vec![0.0; input.len()];
        median_rows(&input, &mut serial_med, 0, width, height, &offsets);
        median(&input, &mut parallel_med, width, 2.0);
        for (s, p) in serial_med.iter().zip(&parallel_med) {
            assert_eq!(s.to_bits(), p.to_bits());
        }
    }
}
