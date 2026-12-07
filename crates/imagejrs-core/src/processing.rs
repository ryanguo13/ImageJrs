use crate::{Calibration, ImageError, Plane, Point, RectRoi, Samples, Selection};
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
    Multiply(f64),
    Divide(f64),
    Invert,
    Fill(f64),
    Clear(f64),
    ClearOutside(f64),
    Gaussian(f64),
    Median(f64),
    Mask { low: f64, high: f64 },
    Erode,
    Dilate,
    Open,
    Close,
    FillHoles,
    Outline,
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
            Operation::Open => self
                .morphology(false, selection)?
                .morphology(true, selection),
            Operation::Close => self
                .morphology(true, selection)?
                .morphology(false, selection),
            Operation::FillHoles => self.fill_holes(selection),
            Operation::Outline => self.outline(selection),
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
            Operation::Multiply(factor) if factor.is_finite() => {
                self.map_components(selection, |input, output| {
                    for (value, &source) in output.iter_mut().zip(input) {
                        *value = source * factor;
                    }
                })
            }
            Operation::Divide(divisor) if divisor.is_finite() => {
                if divisor == 0.0 && !matches!(self.samples, Samples::Gray32(_)) {
                    return Ok(self.clone());
                }
                self.map_components(selection, |input, output| {
                    for (value, &source) in output.iter_mut().zip(input) {
                        *value = source / divisor;
                    }
                })
            }
            Operation::Invert => self.invert(selection),
            Operation::Fill(fill) | Operation::Clear(fill) if fill.is_finite() => self
                .map_components(selection, |_, output| {
                    output.fill(fill);
                }),
            Operation::ClearOutside(fill) if fill.is_finite() => {
                let Some(sel) = selection else {
                    return Ok(self.clone());
                };
                self.map_components_masked(Some(sel), false, |_, output| {
                    output.fill(fill);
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
        self.map_components_masked(selection, true, transform)
    }

    fn map_components_masked(
        &self,
        selection: Option<&Selection>,
        apply_inside: bool,
        transform: impl Fn(&[f64], &mut [f64]),
    ) -> Result<Plane, ImageError> {
        let map = |input: Vec<f64>| {
            let mut output = vec![0.0; input.len()];
            transform(&input, &mut output);
            for (index, value) in output.iter_mut().enumerate() {
                if selected(selection, self.width, index) != apply_inside {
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

    fn invert(&self, selection: Option<&Selection>) -> Result<Plane, ImageError> {
        match &self.samples {
            Samples::Gray8(_) | Samples::Rgb8(_) | Samples::Rgba8(_) => {
                self.map_components(selection, |input, output| {
                    for (value, &source) in output.iter_mut().zip(input) {
                        *value = 255.0 - source;
                    }
                })
            }
            Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_) => {
                self.map_components(selection, |input, output| {
                    for (value, &source) in output.iter_mut().zip(input) {
                        *value = 65535.0 - source;
                    }
                })
            }
            Samples::Gray32(values) => {
                let mut min = f64::INFINITY;
                let mut max = f64::NEG_INFINITY;
                let mut has_finite = false;
                let mut has_non_nan = false;
                for (index, &raw) in values.iter().enumerate() {
                    if !selected(selection, self.width, index) || raw.is_nan() {
                        continue;
                    }
                    if raw.is_finite() {
                        has_finite = true;
                    }
                    let v = f64::from(raw);
                    if !has_non_nan {
                        min = v;
                        max = v;
                        has_non_nan = true;
                    } else {
                        min = min.min(v);
                        max = max.max(v);
                    }
                }
                if !has_finite {
                    return Ok(self.clone());
                }
                let sum = min + max;
                let mut out = values.clone();
                for (index, value) in out.iter_mut().enumerate() {
                    if selected(selection, self.width, index) {
                        *value = (sum - f64::from(*value)) as f32;
                    }
                }
                Ok(self.with_samples(Samples::Gray32(out)))
            }
        }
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

    fn fill_holes(&self, selection: Option<&Selection>) -> Result<Plane, ImageError> {
        let input = self.binary()?;
        let width = self.width as usize;
        let height = self.height as usize;
        let exterior = flood_fill_exterior(width, height, |idx| input[idx] == 0);
        let mut output = input.to_vec();
        for (index, pixel) in output.iter_mut().enumerate() {
            if input[index] == 0 && !exterior[index] && selected(selection, self.width, index) {
                *pixel = 255;
            }
        }
        Ok(self.with_samples(Samples::Gray8(output)))
    }

    fn outline(&self, selection: Option<&Selection>) -> Result<Plane, ImageError> {
        let input = self.binary()?;
        let width = self.width as usize;
        let height = self.height as usize;
        let mut output = input.to_vec();
        if width > 2 && height > 2 {
            for y in 1..height - 1 {
                for x in 1..width - 1 {
                    let index = y * width + x;
                    if !selected(selection, self.width, index) {
                        continue;
                    }
                    let is_edge = input[index] == 0
                        && neighborhood(x, y, width, height, 1).any(|n| input[n] == 255);
                    output[index] = if is_edge { 255 } else { 0 };
                }
            }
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

    fn collect_components(
        &self,
        selection: Option<&Selection>,
    ) -> Result<Vec<Component>, ImageError> {
        let pixels = self.binary()?;
        let mut visited = vec![false; pixels.len()];
        let mut queue = VecDeque::new();
        let mut components = Vec::new();
        let width = self.width as usize;
        for start in 0..pixels.len() {
            if visited[start] || pixels[start] == 0 || !selected(selection, self.width, start) {
                continue;
            }
            queue.push_back(start);
            visited[start] = true;
            let mut component_pixels = Vec::new();
            let mut bounds = RectRoi {
                x0: self.width,
                y0: self.height,
                x1: 0,
                y1: 0,
            };
            while let Some(index) = queue.pop_front() {
                component_pixels.push(index);
                let (x, y) = (index % width, index / width);
                bounds.x0 = bounds.x0.min(x as u32);
                bounds.y0 = bounds.y0.min(y as u32);
                bounds.x1 = bounds.x1.max(x as u32 + 1);
                bounds.y1 = bounds.y1.max(y as u32 + 1);
                for neighbor in neighborhood(x, y, width, self.height as usize, 1) {
                    if !visited[neighbor]
                        && pixels[neighbor] == 255
                        && selected(selection, self.width, neighbor)
                    {
                        queue.push_back(neighbor);
                        visited[neighbor] = true;
                    }
                }
            }
            components.push(Component {
                bounds,
                pixels: component_pixels,
            });
        }
        Ok(components)
    }

    pub fn particles(&self, selection: Option<&Selection>) -> Result<Vec<Particle>, ImageError> {
        Ok(self
            .collect_components(selection)?
            .into_iter()
            .map(|c| Particle {
                count: c.pixels.len() as u64,
                bounds: c.bounds,
            })
            .collect())
    }

    pub fn analyze_particles(
        &self,
        selection: Option<&Selection>,
        calibration: Option<&Calibration>,
        options: &ParticleOptions,
        output: ParticleOutput,
    ) -> Result<(Vec<DetailedParticle>, Option<Plane>), ImageError> {
        let components = self.collect_components(selection)?;
        let (px_w, px_h) = calibration.map_or((1.0, 1.0), Calibration::pixel_size);
        let pixel_area = px_w * px_h;
        let width = self.width as usize;
        let mut out_pixels = match output {
            ParticleOutput::None => None,
            ParticleOutput::Masks | ParticleOutput::Outlines => {
                Some(vec![0u8; width * self.height as usize])
            }
        };
        let mut results = Vec::new();

        for comp in components {
            let b = comp.bounds;
            if options.exclude_edges
                && (b.x0 == 0 || b.y0 == 0 || b.x1 == self.width || b.y1 == self.height)
            {
                continue;
            }
            let bw = (b.x1 - b.x0) as usize;
            let bh = (b.y1 - b.y0) as usize;
            let gw = bw + 2;
            let gh = bh + 2;
            let mut local = vec![false; gw * gh];
            for &idx in &comp.pixels {
                let lx = (idx % width) - b.x0 as usize + 1;
                let ly = (idx / width) - b.y0 as usize + 1;
                local[ly * gw + lx] = true;
            }

            let (dirs, vertices) = trace_outer_boundary(&local, gw, gh, b.x0, b.y0);
            let perimeter = traced_perimeter(&dirs, px_w, px_h);

            if options.include_holes {
                let exterior = flood_fill_exterior(gw, gh, |idx| !local[idx]);
                for ly in 1..=bh {
                    for lx in 1..=bw {
                        let idx = ly * gw + lx;
                        if !exterior[idx] {
                            local[idx] = true;
                        }
                    }
                }
            }

            let mut count = 0u64;
            let mut sum_x = 0.0;
            let mut sum_y = 0.0;
            for ly in 1..=bh {
                for lx in 1..=bw {
                    if local[ly * gw + lx] {
                        count += 1;
                        sum_x += f64::from(b.x0) + (lx as f64 - 0.5);
                        sum_y += f64::from(b.y0) + (ly as f64 - 0.5);
                    }
                }
            }

            let area = count as f64 * pixel_area;
            let circularity = if perimeter > 0.0 {
                (4.0 * std::f64::consts::PI * area / (perimeter * perimeter)).min(1.0)
            } else {
                0.0
            };

            if !(options.min_area..=options.max_area).contains(&area)
                || !(options.min_circularity..=options.max_circularity).contains(&circularity)
            {
                continue;
            }

            let centroid = [(sum_x / count as f64) * px_w, (sum_y / count as f64) * px_h];
            let particle_selection = if vertices.len() >= 3 {
                Selection::Polygon(vertices)
            } else {
                Selection::Rectangle(b)
            };

            if let Some(buf) = out_pixels.as_mut() {
                for ly in 1..=bh {
                    for lx in 1..=bw {
                        let lidx = ly * gw + lx;
                        if !local[lidx] {
                            continue;
                        }
                        let draw = match output {
                            ParticleOutput::Masks => true,
                            ParticleOutput::Outlines => {
                                !local[lidx - 1]
                                    || !local[lidx + 1]
                                    || !local[lidx - gw]
                                    || !local[lidx + gw]
                            }
                            ParticleOutput::None => false,
                        };
                        if draw {
                            let gx = b.x0 as usize + lx - 1;
                            let gy = b.y0 as usize + ly - 1;
                            buf[gy * width + gx] = 255;
                        }
                    }
                }
            }

            results.push(DetailedParticle {
                count,
                area,
                bounds: b,
                centroid,
                perimeter,
                circularity,
                selection: particle_selection,
            });
        }

        let plane = out_pixels.map(|pixels| self.with_samples(Samples::Gray8(pixels)));
        Ok((results, plane))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Particle {
    pub count: u64,
    pub bounds: RectRoi,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleOptions {
    pub min_area: f64,
    pub max_area: f64,
    pub min_circularity: f64,
    pub max_circularity: f64,
    pub exclude_edges: bool,
    pub include_holes: bool,
}

impl Default for ParticleOptions {
    fn default() -> Self {
        Self {
            min_area: 0.0,
            max_area: f64::INFINITY,
            min_circularity: 0.0,
            max_circularity: 1.0,
            exclude_edges: false,
            include_holes: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetailedParticle {
    pub count: u64,
    pub area: f64,
    pub bounds: RectRoi,
    pub centroid: [f64; 2],
    pub perimeter: f64,
    pub circularity: f64,
    pub selection: Selection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleOutput {
    None,
    Masks,
    Outlines,
}

struct Component {
    bounds: RectRoi,
    pixels: Vec<usize>,
}

pub(crate) fn flood_fill_exterior(
    width: usize,
    height: usize,
    is_passable: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let mut visited = vec![false; width * height];
    let mut queue = VecDeque::new();
    for y in 0..height {
        for x in 0..width {
            if x != 0 && y != 0 && x + 1 != width && y + 1 != height {
                continue;
            }
            let idx = y * width + x;
            if !visited[idx] && is_passable(idx) {
                visited[idx] = true;
                queue.push_back(idx);
            }
        }
    }
    while let Some(idx) = queue.pop_front() {
        let x = idx % width;
        let y = idx / width;
        let neighbors = [
            (x > 0).then(|| idx - 1),
            (x + 1 < width).then(|| idx + 1),
            (y > 0).then(|| idx - width),
            (y + 1 < height).then(|| idx + width),
        ];
        for neighbor in neighbors.into_iter().flatten() {
            if !visited[neighbor] && is_passable(neighbor) {
                visited[neighbor] = true;
                queue.push_back(neighbor);
            }
        }
    }
    visited
}

pub(crate) fn trace_outer_boundary(
    local: &[bool],
    gw: usize,
    gh: usize,
    bx0: u32,
    by0: u32,
) -> (Vec<u8>, Vec<Point>) {
    let mut start = None;
    'outer: for ly in 1..gh - 1 {
        for lx in 1..gw - 1 {
            if local[ly * gw + lx] {
                start = Some((lx, ly));
                break 'outer;
            }
        }
    }
    let Some((sx, sy)) = start else {
        return (Vec::new(), Vec::new());
    };

    const DELTA: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let mut vx = sx;
    let mut vy = sy;
    let mut dir = 0u8;
    let mut dirs = Vec::new();
    let mut vertices = vec![[bx0 + vx as u32 - 1, by0 + vy as u32 - 1]];

    let sample = |px: isize, py: isize| -> bool {
        if px < 0 || py < 0 || px >= gw as isize || py >= gh as isize {
            false
        } else {
            local[py as usize * gw + px as usize]
        }
    };

    loop {
        dirs.push(dir);
        let (dx, dy) = DELTA[dir as usize];
        vx = (vx as isize + dx) as usize;
        vy = (vy as isize + dy) as usize;

        let (vxi, vyi) = (vx as isize, vy as isize);
        let (fl, fr) = match dir {
            0 => (sample(vxi, vyi - 1), sample(vxi, vyi)),
            1 => (sample(vxi, vyi), sample(vxi - 1, vyi)),
            2 => (sample(vxi - 1, vyi), sample(vxi - 1, vyi - 1)),
            _ => (sample(vxi - 1, vyi - 1), sample(vxi, vyi - 1)),
        };
        let next_dir = if fl {
            (dir + 3) % 4
        } else if fr {
            dir
        } else {
            (dir + 1) % 4
        };

        if vx == sx && vy == sy && next_dir == 0 {
            break;
        }
        if next_dir != dir {
            vertices.push([bx0 + vx as u32 - 1, by0 + vy as u32 - 1]);
        }
        dir = next_dir;
    }

    (dirs, vertices)
}

pub(crate) fn traced_perimeter(dirs: &[u8], px_w: f64, px_h: f64) -> f64 {
    let n = dirs.len();
    if n == 0 {
        return 0.0;
    }
    let start = (0..n)
        .find(|&i| dirs[(i + n - 1) % n] == dirs[i])
        .unwrap_or(0);
    let diag = px_w.hypot(px_h);
    let mut total = 0.0;
    let mut i = 0;
    while i < n {
        let d0 = dirs[(start + i) % n];
        if i + 1 < n {
            let d1 = dirs[(start + i + 1) % n];
            if (d0 % 2) != (d1 % 2) {
                total += diag;
                i += 2;
                continue;
            }
        }
        total += if d0 % 2 == 0 { px_w } else { px_h };
        i += 1;
    }
    total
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

    fn gray8_plane(width: u32, height: u32, pixels: Vec<u8>) -> Plane {
        Plane::from_samples(width, height, Samples::Gray8(pixels)).unwrap()
    }

    fn assert_f32_slice_eq(actual: &[f32], expected: &[f32]) {
        assert_eq!(actual.len(), expected.len());
        for (idx, (a, e)) in actual.iter().zip(expected).enumerate() {
            if e.is_nan() {
                assert!(a.is_nan(), "index {idx}: expected NaN, got {a}");
            } else {
                assert_eq!(a, e, "index {idx}: expected {e}, got {a}");
            }
        }
    }

    #[test]
    fn math_operations_match_fiji_reference_and_preserve_alpha() {
        let u8_in = gray8_plane(4, 2, vec![0, 1, 100, 127, 170, 200, 254, 255]);
        assert_eq!(
            u8_in
                .process(Operation::Multiply(1.5), None)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![0, 2, 150, 191, 255, 255, 255, 255])
        );
        assert_eq!(
            u8_in
                .process(Operation::Multiply(2.0), None)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![0, 2, 200, 254, 255, 255, 255, 255])
        );
        assert_eq!(
            u8_in
                .process(Operation::Divide(2.0), None)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![0, 1, 50, 64, 85, 100, 127, 128])
        );
        assert_eq!(
            u8_in
                .process(Operation::Divide(0.0), None)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![0, 1, 100, 127, 170, 200, 254, 255])
        );
        assert_eq!(
            u8_in.process(Operation::Invert, None).unwrap().samples(),
            &Samples::Gray8(vec![255, 254, 155, 128, 85, 55, 1, 0])
        );

        let u16_in = Plane::from_samples(
            4,
            2,
            Samples::Gray16(vec![0, 1, 200, 255, 32768, 45000, 60000, 65535]),
        )
        .unwrap();
        assert_eq!(
            u16_in
                .process(Operation::Multiply(1.5), None)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![0, 2, 300, 383, 49152, 65535, 65535, 65535])
        );
        assert_eq!(
            u16_in
                .process(Operation::Multiply(2.0), None)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![0, 2, 400, 510, 65535, 65535, 65535, 65535])
        );
        assert_eq!(
            u16_in
                .process(Operation::Divide(2.0), None)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![0, 1, 100, 128, 16384, 22500, 30000, 32768])
        );
        assert_eq!(
            u16_in
                .process(Operation::Divide(0.0), None)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![0, 1, 200, 255, 32768, 45000, 60000, 65535])
        );
        assert_eq!(
            u16_in.process(Operation::Invert, None).unwrap().samples(),
            &Samples::Gray16(vec![65535, 65534, 65335, 65280, 32767, 20535, 5535, 0])
        );

        let f32_nonfinite = Plane::from_samples(
            4,
            2,
            Samples::Gray32(vec![
                -1.5,
                0.0,
                0.25,
                200.0,
                255.0,
                60000.0,
                f32::NAN,
                f32::INFINITY,
            ]),
        )
        .unwrap();
        let Samples::Gray32(mul15) = f32_nonfinite
            .process(Operation::Multiply(1.5), None)
            .unwrap()
            .samples
        else {
            unreachable!();
        };
        assert_f32_slice_eq(
            &mul15,
            &[
                -2.25,
                0.0,
                0.375,
                300.0,
                382.5,
                90000.0,
                f32::NAN,
                f32::INFINITY,
            ],
        );
        let Samples::Gray32(div0) = f32_nonfinite
            .process(Operation::Divide(0.0), None)
            .unwrap()
            .samples
        else {
            unreachable!();
        };
        assert_f32_slice_eq(
            &div0,
            &[
                f32::NEG_INFINITY,
                f32::NAN,
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::NAN,
                f32::INFINITY,
            ],
        );
        let Samples::Gray32(inv_nf) = f32_nonfinite
            .process(Operation::Invert, None)
            .unwrap()
            .samples
        else {
            unreachable!();
        };
        assert_f32_slice_eq(
            &inv_nf,
            &[
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::INFINITY,
                f32::NAN,
                f32::NAN,
            ],
        );

        let f32_finite = Plane::from_samples(
            4,
            2,
            Samples::Gray32(vec![-1.5, 0.0, 0.25, 200.0, 255.0, 60000.0, -7.0, 1.0]),
        )
        .unwrap();
        let Samples::Gray32(inv_fin) = f32_finite.process(Operation::Invert, None).unwrap().samples
        else {
            unreachable!();
        };
        assert_f32_slice_eq(
            &inv_fin,
            &[
                59994.5, 59993.0, 59992.75, 59793.0, 59738.0, -7.0, 60000.0, 59992.0,
            ],
        );

        let all_nonfinite =
            Plane::from_samples(2, 1, Samples::Gray32(vec![f32::NAN, f32::INFINITY])).unwrap();
        let Samples::Gray32(inv_all_nf) = all_nonfinite
            .process(Operation::Invert, None)
            .unwrap()
            .samples
        else {
            unreachable!();
        };
        assert_f32_slice_eq(&inv_all_nf, &[f32::NAN, f32::INFINITY]);

        let rgba8 = Plane::from_samples(
            2,
            1,
            Samples::Rgba8(vec![10, 100, 200, 42, 50, 127, 255, 99]),
        )
        .unwrap();
        assert_eq!(
            rgba8
                .process(Operation::Multiply(1.5), None)
                .unwrap()
                .samples(),
            &Samples::Rgba8(vec![15, 150, 255, 42, 75, 191, 255, 99])
        );
        assert_eq!(
            rgba8.process(Operation::Invert, None).unwrap().samples(),
            &Samples::Rgba8(vec![245, 155, 55, 42, 205, 128, 0, 99])
        );
        let sel = Selection::Rectangle(RectRoi {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        });
        assert_eq!(
            rgba8
                .process(Operation::Fill(77.0), Some(&sel))
                .unwrap()
                .samples(),
            &Samples::Rgba8(vec![77, 77, 77, 42, 50, 127, 255, 99])
        );
        assert_eq!(
            rgba8
                .process(Operation::Clear(0.0), Some(&sel))
                .unwrap()
                .samples(),
            &Samples::Rgba8(vec![0, 0, 0, 42, 50, 127, 255, 99])
        );
        assert_eq!(
            rgba8
                .process(Operation::ClearOutside(255.0), Some(&sel))
                .unwrap()
                .samples(),
            &Samples::Rgba8(vec![10, 100, 200, 42, 255, 255, 255, 99])
        );
        assert_eq!(
            rgba8
                .process(Operation::ClearOutside(0.0), None)
                .unwrap()
                .samples(),
            rgba8.samples()
        );

        let rgba16 = Plane::from_samples(
            2,
            1,
            Samples::Rgba16(vec![100, 32768, 60000, 1234, 1, 2, 3, 5678]),
        )
        .unwrap();
        assert_eq!(
            rgba16
                .process(Operation::Divide(2.0), None)
                .unwrap()
                .samples(),
            &Samples::Rgba16(vec![50, 16384, 30000, 1234, 1, 1, 2, 5678])
        );
        assert_eq!(
            rgba16.process(Operation::Invert, None).unwrap().samples(),
            &Samples::Rgba16(vec![65435, 32767, 5535, 1234, 65534, 65533, 65532, 5678])
        );
    }

    #[test]
    fn binary_operations_match_fiji_reference_12x10() {
        #[rustfmt::skip]
        let input: Vec<u8> = vec![
            255, 255, 255,   0,   0,   0,   0,   0,   0,   0,   0, 0,
            255, 255, 255,   0, 255, 255, 255, 255, 255,   0, 255, 0,
            255, 255, 255,   0, 255,   0,   0,   0, 255,   0,   0, 0,
              0,   0,   0,   0, 255,   0,   0,   0, 255,   0,   0, 0,
              0,   0,   0,   0, 255,   0,   0,   0, 255,   0,   0, 0,
              0,   0,   0,   0, 255, 255, 255, 255, 255,   0,   0, 0,
              0, 255, 255,   0, 255, 255,   0,   0, 255, 255, 255, 0,
              0, 255, 255, 255, 255, 255,   0,   0, 255, 255, 255, 0,
              0,   0,   0,   0,   0,   0,   0,   0, 255, 255, 255, 0,
              0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0, 0,
        ];
        #[rustfmt::skip]
        let expected_open: Vec<u8> = vec![
            255, 255, 255, 0, 0, 0, 0, 0,   0,   0,   0, 0,
            255, 255, 255, 0, 0, 0, 0, 0,   0,   0,   0, 0,
            255, 255, 255, 0, 0, 0, 0, 0,   0,   0,   0, 0,
              0,   0,   0, 0, 0, 0, 0, 0,   0,   0,   0, 0,
              0,   0,   0, 0, 0, 0, 0, 0,   0,   0,   0, 0,
              0,   0,   0, 0, 0, 0, 0, 0,   0,   0,   0, 0,
              0,   0,   0, 0, 0, 0, 0, 0, 255, 255, 255, 0,
              0,   0,   0, 0, 0, 0, 0, 0, 255, 255, 255, 0,
              0,   0,   0, 0, 0, 0, 0, 0, 255, 255, 255, 0,
              0,   0,   0, 0, 0, 0, 0, 0,   0,   0,   0, 0,
        ];
        #[rustfmt::skip]
        let expected_close: Vec<u8> = vec![
            0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0, 0,
            0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0,
            0, 255, 255, 255, 255,   0,   0,   0, 255,   0,   0, 0,
            0,   0,   0,   0, 255,   0,   0,   0, 255,   0,   0, 0,
            0,   0,   0,   0, 255,   0,   0,   0, 255,   0,   0, 0,
            0,   0,   0,   0, 255, 255, 255, 255, 255,   0,   0, 0,
            0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0,
            0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0,
            0,   0,   0,   0,   0,   0,   0,   0, 255, 255, 255, 0,
            0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0, 0,
        ];
        #[rustfmt::skip]
        let expected_fill_holes: Vec<u8> = vec![
            255, 255, 255,   0,   0,   0,   0,   0,   0,   0,   0, 0,
            255, 255, 255,   0, 255, 255, 255, 255, 255,   0, 255, 0,
            255, 255, 255,   0, 255, 255, 255, 255, 255,   0,   0, 0,
              0,   0,   0,   0, 255, 255, 255, 255, 255,   0,   0, 0,
              0,   0,   0,   0, 255, 255, 255, 255, 255,   0,   0, 0,
              0,   0,   0,   0, 255, 255, 255, 255, 255,   0,   0, 0,
              0, 255, 255,   0, 255, 255,   0,   0, 255, 255, 255, 0,
              0, 255, 255, 255, 255, 255,   0,   0, 255, 255, 255, 0,
              0,   0,   0,   0,   0,   0,   0,   0, 255, 255, 255, 0,
              0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0, 0,
        ];
        #[rustfmt::skip]
        let expected_outline: Vec<u8> = vec![
            255, 255, 255,   0,   0,   0,   0,   0, 0,   0,   0, 0,
            255,   0,   0, 255,   0,   0,   0,   0, 0, 255,   0, 0,
            255,   0,   0, 255,   0, 255, 255, 255, 0, 255, 255, 0,
              0, 255, 255, 255,   0, 255,   0, 255, 0, 255,   0, 0,
              0,   0,   0, 255,   0, 255, 255, 255, 0, 255,   0, 0,
              0, 255, 255, 255,   0,   0,   0,   0, 0, 255, 255, 0,
              0,   0,   0, 255,   0,   0, 255, 255, 0,   0,   0, 0,
              0,   0,   0,   0,   0,   0, 255, 255, 0,   0,   0, 0,
              0, 255, 255, 255, 255, 255, 255, 255, 0,   0,   0, 0,
              0,   0,   0,   0,   0,   0,   0,   0, 0,   0,   0, 0,
        ];

        let plane = gray8_plane(12, 10, input);
        assert_eq!(
            plane.process(Operation::Open, None).unwrap().samples(),
            &Samples::Gray8(expected_open)
        );
        assert_eq!(
            plane.process(Operation::Close, None).unwrap().samples(),
            &Samples::Gray8(expected_close)
        );
        assert_eq!(
            plane.process(Operation::FillHoles, None).unwrap().samples(),
            &Samples::Gray8(expected_fill_holes)
        );
        assert_eq!(
            plane.process(Operation::Outline, None).unwrap().samples(),
            &Samples::Gray8(expected_outline)
        );

        let non_binary = gray8_plane(2, 1, vec![0, 128]);
        assert!(non_binary.process(Operation::FillHoles, None).is_err());
        assert!(non_binary.process(Operation::Outline, None).is_err());
    }

    #[test]
    fn analyze_particles_matches_fiji_reference_and_outputs() {
        let mut pixels = vec![0u8; 24 * 16];
        let mut paint_rect = |x0: usize, y0: usize, x1: usize, y1: usize, val: u8| {
            for y in y0..y1 {
                for x in x0..x1 {
                    pixels[y * 24 + x] = val;
                }
            }
        };
        paint_rect(2, 2, 6, 5, 255); // 4x3 solid
        paint_rect(9, 2, 14, 7, 255); // 5x5 outer
        paint_rect(10, 3, 13, 6, 0); // 3x3 hole
        paint_rect(18, 3, 19, 11, 255); // 1x8 bar
        paint_rect(0, 10, 3, 14, 255); // 3x4 touching left edge

        let plane = gray8_plane(24, 16, pixels);

        // Legacy particles() stays intact.
        let legacy = plane.particles(None).unwrap();
        assert_eq!(legacy.len(), 4);
        assert_eq!(legacy[0].count, 12);

        let assert_close = |a: f64, b: f64| {
            assert!((a - b).abs() < 1e-12, "expected {b}, got {a}");
        };

        // 1. Default options
        let (all, none_out) = plane
            .analyze_particles(
                None,
                None,
                &ParticleOptions::default(),
                ParticleOutput::None,
            )
            .unwrap();
        assert!(none_out.is_none());
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].count, 12);
        assert_close(all[0].area, 12.0);
        assert_close(all[0].perimeter, 11.65685424949238);
        assert_close(all[0].circularity, 1.0);
        assert_eq!(all[0].centroid, [4.0, 3.5]);
        assert_eq!(
            all[0].bounds,
            RectRoi {
                x0: 2,
                y0: 2,
                x1: 6,
                y1: 5
            }
        );

        assert_eq!(all[1].count, 16);
        assert_close(all[1].area, 16.0);
        assert_close(all[1].perimeter, 17.65685424949238);
        assert_close(all[1].circularity, 0.6449160457581656);
        assert_eq!(all[1].centroid, [11.5, 4.5]);

        assert_eq!(all[2].count, 8);
        assert_close(all[2].area, 8.0);
        assert_close(all[2].perimeter, 16.82842712474619);
        assert_close(all[2].circularity, 0.35498728546441755);
        assert_eq!(all[2].centroid, [18.5, 7.0]);

        assert_eq!(all[3].count, 12);
        assert_close(all[3].area, 12.0);
        assert_close(all[3].perimeter, 11.65685424949238);
        assert_close(all[3].circularity, 1.0);
        assert_eq!(all[3].centroid, [1.5, 12.0]);

        // Every traced polygon selection covers the outer bounding footprint accurately.
        for x in 2..6 {
            for y in 2..5 {
                assert!(all[0].selection.contains(x, y));
            }
        }
        assert!(!all[0].selection.contains(1, 2));
        assert!(!all[0].selection.contains(6, 2));

        // 2. exclude_edges
        let (no_edges, _) = plane
            .analyze_particles(
                None,
                None,
                &ParticleOptions {
                    exclude_edges: true,
                    ..ParticleOptions::default()
                },
                ParticleOutput::None,
            )
            .unwrap();
        assert_eq!(no_edges.len(), 3);

        // 3. include_holes + Masks output
        let (filled, masks) = plane
            .analyze_particles(
                None,
                None,
                &ParticleOptions {
                    include_holes: true,
                    ..ParticleOptions::default()
                },
                ParticleOutput::Masks,
            )
            .unwrap();
        assert_eq!(filled.len(), 4);
        assert_eq!(filled[1].count, 25);
        assert_close(filled[1].area, 25.0);
        assert_close(filled[1].perimeter, 17.65685424949238);
        assert_close(filled[1].circularity, 1.0);
        let mask_plane = masks.unwrap();
        assert_eq!(mask_plane.sample(11, 4).unwrap().intensity(), 255.0);

        // 4. Circularity filter + Outlines output
        let (round_only, outlines) = plane
            .analyze_particles(
                None,
                None,
                &ParticleOptions {
                    min_circularity: 0.50,
                    max_circularity: 1.0,
                    ..ParticleOptions::default()
                },
                ParticleOutput::Outlines,
            )
            .unwrap();
        assert_eq!(round_only.len(), 3);
        let outline_plane = outlines.unwrap();
        // Interior of 4x3 rect (x=3..5, y=3) is 0, border is 255, excluded 1x8 bar (x=18, y=3) is 0.
        assert_eq!(outline_plane.sample(2, 2).unwrap().intensity(), 255.0);
        assert_eq!(outline_plane.sample(3, 3).unwrap().intensity(), 0.0);
        assert_eq!(outline_plane.sample(18, 3).unwrap().intensity(), 0.0);

        // 5. Anisotropic calibration
        let cal = Calibration {
            pixels_per_unit_x: (2, 1), // 0.5 unit/px
            pixels_per_unit_y: (1, 2), // 2.0 unit/px
            unit: "um".into(),
        };
        let (cal_res, _) = plane
            .analyze_particles(
                Some(&Selection::Rectangle(RectRoi {
                    x0: 1,
                    y0: 1,
                    x1: 7,
                    y1: 6,
                })),
                Some(&cal),
                &ParticleOptions::default(),
                ParticleOutput::None,
            )
            .unwrap();
        assert_eq!(cal_res.len(), 1);
        assert_close(cal_res[0].area, 12.0); // 12 * 0.5 * 2.0
        assert_eq!(cal_res[0].centroid, [2.0, 7.0]); // [4.0 * 0.5, 3.5 * 2.0]
    }
}
