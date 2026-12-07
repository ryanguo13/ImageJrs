use crate::{raster::checked_pixels, ImageError, Operation, Plane, RectRoi, Samples};
use ::tiff::{
    decoder::{ifd::Value, Decoder, DecodingResult},
    encoder::{
        colortype::{
            ColorType as EncoderColor, Gray16, Gray32Float, Gray8, RGB16, RGB8, RGBA16, RGBA8,
        },
        Rational, TiffEncoder,
    },
    tags::Tag,
    ColorType, TiffError,
};
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    ops::{Range, RangeInclusive},
    path::Path,
};

pub(crate) const MAX_DECODED_BYTES: u64 = 768 * 1024 * 1024;
pub(crate) const MAX_PLANES: usize = 4096;
const PARALLEL_THRESHOLD: usize = 65_536;
const MAX_FAST_FILE_BYTES: u64 = MAX_DECODED_BYTES + 16 * 1024 * 1024;
const MAX_IFD_ENTRIES: usize = 256;

const TYPE_BYTE: u16 = 1;
const TYPE_ASCII: u16 = 2;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;

const TAG_NEW_SUBFILE_TYPE: u16 = 254;
const TAG_WIDTH: u16 = 256;
const TAG_HEIGHT: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_FILL_ORDER: u16 = 266;
const TAG_IMAGE_DESCRIPTION: u16 = 270;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_ORIENTATION: u16 = 274;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_X_RESOLUTION: u16 = 282;
const TAG_Y_RESOLUTION: u16 = 283;
const TAG_PLANAR_CONFIGURATION: u16 = 284;
const TAG_RESOLUTION_UNIT: u16 = 296;
const TAG_PREDICTOR: u16 = 317;
const TAG_TILE_WIDTH: u16 = 322;
const TAG_TILE_LENGTH: u16 = 323;
const TAG_TILE_OFFSETS: u16 = 324;
const TAG_TILE_BYTE_COUNTS: u16 = 325;
const TAG_EXTRA_SAMPLES: u16 = 338;
const TAG_SAMPLE_FORMAT: u16 = 339;

/// Intensity projection method along the Z-slice axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionMethod {
    Max,
    Min,
    Average,
    Sum,
    StdDev,
    Median,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axes {
    pub channels: usize,
    pub slices: usize,
    pub frames: usize,
}

#[derive(Debug)]
pub struct Stack {
    planes: Vec<Plane>,
    pub axes: Axes,
    pub spacing: Option<f64>,
    pub unit: Option<String>,
    pub display_range: Option<(u16, u16)>,
    pub calibration: Option<Calibration>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calibration {
    pub pixels_per_unit_x: (u32, u32),
    pub pixels_per_unit_y: (u32, u32),
    pub unit: String,
}

impl Calibration {
    pub fn pixel_size(&self) -> (f64, f64) {
        let (x_num, x_den) = self.pixels_per_unit_x;
        let (y_num, y_den) = self.pixels_per_unit_y;
        (
            f64::from(x_den) / f64::from(x_num),
            f64::from(y_den) / f64::from(y_num),
        )
    }

    pub fn pixel_area(&self) -> f64 {
        let (x, y) = self.pixel_size();
        x * y
    }
}

impl Stack {
    pub fn from_plane(plane: Plane) -> Self {
        Self::from_frames(vec![plane])
    }

    pub fn from_planes(planes: Vec<Plane>, axes: Axes) -> Result<Self, ImageError> {
        let Some(first) = planes.first() else {
            return Err(ImageError::Unsupported("stack cannot be empty".into()));
        };
        let expected = axes
            .channels
            .checked_mul(axes.slices)
            .and_then(|value| value.checked_mul(axes.frames));
        if expected != Some(planes.len()) {
            return Err(ImageError::Unsupported(
                "stack axes do not match plane count".into(),
            ));
        }
        let dims = (first.width, first.height);
        let kind = first.samples.pixel_type();
        for plane in &planes[1..] {
            if (plane.width, plane.height) != dims {
                return Err(ImageError::Unsupported(
                    "stack planes have different dimensions".into(),
                ));
            }
            if plane.samples.pixel_type() != kind {
                return Err(ImageError::Unsupported(
                    "stack planes have different sample types".into(),
                ));
            }
        }
        Ok(Self {
            planes,
            axes,
            spacing: None,
            unit: None,
            display_range: None,
            calibration: None,
        })
    }

    pub(crate) fn from_frames(planes: Vec<Plane>) -> Self {
        Self {
            axes: Axes {
                channels: 1,
                slices: 1,
                frames: planes.len(),
            },
            planes,
            spacing: None,
            unit: None,
            display_range: None,
            calibration: None,
        }
    }

    pub fn plane(&self, channel: usize, slice: usize, frame: usize) -> Option<&Plane> {
        self.index(channel, slice, frame)
            .and_then(|index| self.planes.get(index))
    }

    pub fn index(&self, channel: usize, slice: usize, frame: usize) -> Option<usize> {
        let axes = self.axes;
        if channel >= axes.channels || slice >= axes.slices || frame >= axes.frames {
            return None;
        }
        Some(channel + slice * axes.channels + frame * axes.channels * axes.slices)
    }

    pub fn planes(&self) -> &[Plane] {
        &self.planes
    }

    pub fn replace_plane(&mut self, index: usize, replacement: Plane) -> Option<Plane> {
        self.planes
            .get_mut(index)
            .map(|plane| std::mem::replace(plane, replacement))
    }

    pub fn maximum_projection(&self, channel: usize, frame: usize) -> Option<Plane> {
        let first = self.plane(channel, 0, frame)?;
        if self.axes.slices <= 1 {
            return Some(first.clone());
        }
        let mut sources = Vec::with_capacity(self.axes.slices - 1);
        let expected_len = sample_len(&first.samples);
        let expected_label = first.samples.label();
        let mut uniform_len = true;
        for slice in 1..self.axes.slices {
            let plane = self.plane(channel, slice, frame)?;
            if plane.samples.label() != expected_label {
                return None;
            }
            uniform_len &= sample_len(&plane.samples) == expected_len;
            sources.push(plane);
        }
        let mut maximum = first.clone();
        if !uniform_len {
            for plane in sources {
                combine(&mut maximum, plane).ok()?;
            }
            return Some(maximum);
        }

        let pixel_count = first.width as usize * first.height as usize;
        let workers = worker_count(pixel_count, pixel_count);
        let chunk_pixels = pixel_count.div_ceil(workers);
        macro_rules! project_variant {
            ($variant:ident, $stride:expr, $reduce:expr, $max:expr) => {{
                let slices: Vec<&_> = sources
                    .iter()
                    .map(|plane| match &plane.samples {
                        Samples::$variant(values) => values.as_slice(),
                        _ => unreachable!(),
                    })
                    .collect();
                reduce_chunks($max, workers, chunk_pixels * $stride, &slices, &$reduce);
            }};
        }
        match &mut maximum.samples {
            Samples::Gray16(max) => project_variant!(Gray16, 1, max_slice_ord, max),
            Samples::Gray8(max) => project_variant!(Gray8, 1, max_slice_ord, max),
            Samples::Rgb8(max) => project_variant!(Rgb8, 3, max_slice_ord, max),
            Samples::Rgb16(max) => project_variant!(Rgb16, 3, max_slice_ord, max),
            Samples::Rgba8(max) => project_variant!(Rgba8, 4, max_slice_ord, max),
            Samples::Rgba16(max) => project_variant!(Rgba16, 4, max_slice_ord, max),
            Samples::Gray32(max) => project_variant!(Gray32, 1, max_slice_f32, max),
        }
        Some(maximum)
    }

    /// Project Z slices `start_slice..=stop_slice` for every `(channel, frame)` in C-fastest order.
    ///
    /// For `Rgb8`, `Rgb16`, `Rgba8`, and `Rgba16` stacks, each color channel is projected
    /// independently while preserving the input `Samples` variant (`Sum` and `StdDev` are rounded
    /// half-up and clamped to the integer sample range).
    pub fn z_project(
        &self,
        method: ProjectionMethod,
        start_slice: usize,
        stop_slice: usize,
    ) -> Result<Stack, ImageError> {
        if self.axes.channels == 0
            || self.axes.frames == 0
            || start_slice > stop_slice
            || stop_slice >= self.axes.slices
        {
            return Err(ImageError::Unsupported(
                "invalid z-projection slice range or stack axes".into(),
            ));
        }
        let slice_count = stop_slice - start_slice + 1;
        let mut projected_planes = Vec::with_capacity(self.axes.channels * self.axes.frames);
        for frame in 0..self.axes.frames {
            for channel in 0..self.axes.channels {
                let mut sources = Vec::with_capacity(slice_count);
                for slice in start_slice..=stop_slice {
                    let plane = self.plane(channel, slice, frame).ok_or_else(|| {
                        ImageError::Unsupported("stack plane index out of bounds".into())
                    })?;
                    sources.push(plane);
                }
                projected_planes.push(project_plane_slices(&sources, method)?);
            }
        }
        Ok(Stack {
            planes: projected_planes,
            axes: Axes {
                channels: self.axes.channels,
                slices: 1,
                frames: self.axes.frames,
            },
            spacing: None,
            unit: self.unit.clone(),
            display_range: None,
            calibration: self.calibration.clone(),
        })
    }

    /// Copy and optionally crop selected channels, slices, and frames into a new stack.
    pub fn duplicate(
        &self,
        roi: Option<RectRoi>,
        channels: RangeInclusive<usize>,
        slices: RangeInclusive<usize>,
        frames: RangeInclusive<usize>,
    ) -> Result<Stack, ImageError> {
        if channels.is_empty()
            || slices.is_empty()
            || frames.is_empty()
            || *channels.end() >= self.axes.channels
            || *slices.end() >= self.axes.slices
            || *frames.end() >= self.axes.frames
        {
            return Err(ImageError::Unsupported(
                "duplicate range is empty or exceeds stack axes".into(),
            ));
        }
        let out_channels = channels.end() - channels.start() + 1;
        let out_slices = slices.end() - slices.start() + 1;
        let out_frames = frames.end() - frames.start() + 1;
        let mut duplicated = Vec::with_capacity(out_channels * out_slices * out_frames);
        for f in frames.clone() {
            for z in slices.clone() {
                for c in channels.clone() {
                    let source = self.plane(c, z, f).ok_or_else(|| {
                        ImageError::Unsupported("stack plane index out of bounds".into())
                    })?;
                    let plane = match roi {
                        Some(rect) => source.process(Operation::Crop(rect), None)?,
                        None => source.clone(),
                    };
                    duplicated.push(plane);
                }
            }
        }
        Ok(Stack {
            planes: duplicated,
            axes: Axes {
                channels: out_channels,
                slices: out_slices,
                frames: out_frames,
            },
            spacing: if out_slices > 1 { self.spacing } else { None },
            unit: self.unit.clone(),
            display_range: self.display_range,
            calibration: self.calibration.clone(),
        })
    }
}

trait IntSample: Copy + Ord + Default + Send + Sync {
    fn to_u64(self) -> u64;
    fn to_f64(self) -> f64;
    fn from_u64_clamped(value: u64) -> Self;
    fn from_f64_clamped(value: f64) -> Self;
}

impl IntSample for u8 {
    fn to_u64(self) -> u64 {
        u64::from(self)
    }

    fn to_f64(self) -> f64 {
        f64::from(self)
    }

    fn from_u64_clamped(value: u64) -> Self {
        value.min(u64::from(u8::MAX)) as u8
    }

    fn from_f64_clamped(value: f64) -> Self {
        value.round().clamp(0.0, f64::from(u8::MAX)) as u8
    }
}

impl IntSample for u16 {
    fn to_u64(self) -> u64 {
        u64::from(self)
    }

    fn to_f64(self) -> f64 {
        f64::from(self)
    }

    fn from_u64_clamped(value: u64) -> Self {
        value.min(u64::from(u16::MAX)) as u16
    }

    fn from_f64_clamped(value: f64) -> Self {
        value.round().clamp(0.0, f64::from(u16::MAX)) as u16
    }
}

fn welford_stddev(values: impl Iterator<Item = f64>, count: usize) -> f64 {
    if count <= 1 {
        return 0.0;
    }
    let mut mean = 0.0;
    let mut m2 = 0.0;
    for (idx, x) in values.enumerate() {
        let delta = x - mean;
        mean += delta / (idx + 1) as f64;
        m2 += delta * (x - mean);
    }
    (m2 / (count - 1) as f64).sqrt()
}

fn project_parallel<In: Sync, Out: Send + Clone + Default>(
    pixel_count: usize,
    stride: usize,
    slices: &[&[In]],
    worker_fn: impl Fn(&mut [Out], usize, &[&[In]]) + Sync,
) -> Vec<Out> {
    let mut out = vec![Out::default(); pixel_count * stride];
    let workers = worker_count(pixel_count, pixel_count);
    let chunk_elems = pixel_count.div_ceil(workers) * stride;
    if workers <= 1 || chunk_elems == 0 {
        worker_fn(&mut out, 0, slices);
        return out;
    }
    std::thread::scope(|scope| {
        let mut chunks = out.chunks_mut(chunk_elems).enumerate();
        let first = chunks.next();
        for (chunk_idx, dst_chunk) in chunks {
            let start = chunk_idx * chunk_elems;
            let worker_ref = &worker_fn;
            scope.spawn(move || worker_ref(dst_chunk, start, slices));
        }
        if let Some((chunk_idx, dst_chunk)) = first {
            let start = chunk_idx * chunk_elems;
            worker_fn(dst_chunk, start, slices);
        }
    });
    out
}

fn project_int_native<T: IntSample>(
    pixel_count: usize,
    stride: usize,
    slices: &[&[T]],
    method: ProjectionMethod,
) -> Vec<T> {
    let slice_count = slices.len();
    project_parallel(pixel_count, stride, slices, |dst_chunk, start, slices| {
        let mut scratch = if method == ProjectionMethod::Median {
            Vec::with_capacity(slice_count)
        } else {
            Vec::new()
        };
        for (local_idx, dst) in dst_chunk.iter_mut().enumerate() {
            let idx = start + local_idx;
            *dst = match method {
                ProjectionMethod::Max => {
                    let mut best = slices[0][idx];
                    for &s in &slices[1..] {
                        best = best.max(s[idx]);
                    }
                    best
                }
                ProjectionMethod::Min => {
                    let mut best = slices[0][idx];
                    for &s in &slices[1..] {
                        best = best.min(s[idx]);
                    }
                    best
                }
                ProjectionMethod::Average => {
                    let sum: u64 = slices.iter().map(|s| s[idx].to_u64()).sum();
                    let n = slice_count as u64;
                    T::from_u64_clamped((sum + n / 2) / n)
                }
                ProjectionMethod::Sum => {
                    let sum: u64 = slices.iter().map(|s| s[idx].to_u64()).sum();
                    T::from_u64_clamped(sum)
                }
                ProjectionMethod::StdDev => {
                    let sd = welford_stddev(slices.iter().map(|s| s[idx].to_f64()), slice_count);
                    T::from_f64_clamped(sd)
                }
                ProjectionMethod::Median => {
                    scratch.clear();
                    scratch.extend(slices.iter().map(|s| s[idx]));
                    scratch.sort_unstable();
                    if slice_count % 2 == 1 {
                        scratch[slice_count / 2]
                    } else {
                        let a = scratch[slice_count / 2 - 1].to_u64();
                        let b = scratch[slice_count / 2].to_u64();
                        T::from_u64_clamped((a + b).div_ceil(2))
                    }
                }
            };
        }
    })
}

fn project_int_f32<T: IntSample>(
    pixel_count: usize,
    slices: &[&[T]],
    method: ProjectionMethod,
) -> Vec<f32> {
    let slice_count = slices.len();
    project_parallel(pixel_count, 1, slices, |dst_chunk, start, slices| {
        let mut scratch = if method == ProjectionMethod::Median {
            Vec::with_capacity(slice_count)
        } else {
            Vec::new()
        };
        for (local_idx, dst) in dst_chunk.iter_mut().enumerate() {
            let idx = start + local_idx;
            *dst = match method {
                ProjectionMethod::Sum => slices.iter().map(|s| s[idx].to_f64()).sum::<f64>() as f32,
                ProjectionMethod::StdDev => {
                    welford_stddev(slices.iter().map(|s| s[idx].to_f64()), slice_count) as f32
                }
                ProjectionMethod::Median => {
                    scratch.clear();
                    scratch.extend(slices.iter().map(|s| s[idx]));
                    scratch.sort_unstable();
                    if slice_count % 2 == 1 {
                        scratch[slice_count / 2].to_f64() as f32
                    } else {
                        let a = scratch[slice_count / 2 - 1].to_f64();
                        let b = scratch[slice_count / 2].to_f64();
                        ((a + b) * 0.5) as f32
                    }
                }
                _ => unreachable!("project_int_f32 handles Sum, StdDev, Median"),
            };
        }
    })
}

fn project_f32_slices(pixel_count: usize, slices: &[&[f32]], method: ProjectionMethod) -> Vec<f32> {
    let slice_count = slices.len();
    project_parallel(pixel_count, 1, slices, |dst_chunk, start, slices| {
        let mut scratch = if method == ProjectionMethod::Median {
            Vec::with_capacity(slice_count)
        } else {
            Vec::new()
        };
        for (local_idx, dst) in dst_chunk.iter_mut().enumerate() {
            let idx = start + local_idx;
            *dst = match method {
                ProjectionMethod::Max => {
                    let mut best = slices[0][idx];
                    for &s in &slices[1..] {
                        best = best.max(s[idx]);
                    }
                    best
                }
                ProjectionMethod::Min => {
                    let mut best = slices[0][idx];
                    for &s in &slices[1..] {
                        best = best.min(s[idx]);
                    }
                    best
                }
                ProjectionMethod::Sum => {
                    slices.iter().map(|s| f64::from(s[idx])).sum::<f64>() as f32
                }
                ProjectionMethod::Average => {
                    let sum: f64 = slices.iter().map(|s| f64::from(s[idx])).sum();
                    (sum / slice_count as f64) as f32
                }
                ProjectionMethod::StdDev => {
                    welford_stddev(slices.iter().map(|s| f64::from(s[idx])), slice_count) as f32
                }
                ProjectionMethod::Median => {
                    scratch.clear();
                    scratch.extend(slices.iter().map(|s| s[idx]));
                    scratch.sort_unstable_by(f32::total_cmp);
                    if slice_count % 2 == 1 {
                        scratch[slice_count / 2]
                    } else {
                        let a = f64::from(scratch[slice_count / 2 - 1]);
                        let b = f64::from(scratch[slice_count / 2]);
                        ((a + b) * 0.5) as f32
                    }
                }
            };
        }
    })
}

fn project_plane_slices(sources: &[&Plane], method: ProjectionMethod) -> Result<Plane, ImageError> {
    let first = sources
        .first()
        .ok_or_else(|| ImageError::Unsupported("projection requires at least one slice".into()))?;
    let width = first.width;
    let height = first.height;
    let pixel_count = checked_pixels(width, height)?;
    let kind = first.samples.pixel_type();
    let expected_len = sample_len(&first.samples);

    for plane in &sources[1..] {
        if (plane.width, plane.height) != (width, height) {
            return Err(ImageError::Unsupported(
                "stack planes have different dimensions".into(),
            ));
        }
        if plane.samples.pixel_type() != kind {
            return Err(ImageError::Unsupported(
                "stack planes have different sample types".into(),
            ));
        }
        if sample_len(&plane.samples) != expected_len {
            return Err(ImageError::Corrupt(
                "sample buffer length does not match plane dimensions".into(),
            ));
        }
    }

    macro_rules! collect_slices {
        ($variant:ident) => {{
            let mut slices = Vec::with_capacity(sources.len());
            for plane in sources {
                match &plane.samples {
                    Samples::$variant(values) => slices.push(values.as_slice()),
                    _ => unreachable!(),
                }
            }
            slices
        }};
    }

    let samples = match &first.samples {
        Samples::Gray8(_) => {
            let slices = collect_slices!(Gray8);
            match method {
                ProjectionMethod::Max
                | ProjectionMethod::Min
                | ProjectionMethod::Average
                | ProjectionMethod::Median => {
                    Samples::Gray8(project_int_native(pixel_count, 1, &slices, method))
                }
                ProjectionMethod::Sum | ProjectionMethod::StdDev => {
                    Samples::Gray32(project_int_f32(pixel_count, &slices, method))
                }
            }
        }
        Samples::Gray16(_) => {
            let slices = collect_slices!(Gray16);
            match method {
                ProjectionMethod::Max | ProjectionMethod::Min | ProjectionMethod::Average => {
                    Samples::Gray16(project_int_native(pixel_count, 1, &slices, method))
                }
                ProjectionMethod::Sum | ProjectionMethod::StdDev | ProjectionMethod::Median => {
                    Samples::Gray32(project_int_f32(pixel_count, &slices, method))
                }
            }
        }
        Samples::Gray32(_) => {
            let slices = collect_slices!(Gray32);
            Samples::Gray32(project_f32_slices(pixel_count, &slices, method))
        }
        Samples::Rgb8(_) => {
            let slices = collect_slices!(Rgb8);
            Samples::Rgb8(project_int_native(pixel_count, 3, &slices, method))
        }
        Samples::Rgb16(_) => {
            let slices = collect_slices!(Rgb16);
            Samples::Rgb16(project_int_native(pixel_count, 3, &slices, method))
        }
        Samples::Rgba8(_) => {
            let slices = collect_slices!(Rgba8);
            Samples::Rgba8(project_int_native(pixel_count, 4, &slices, method))
        }
        Samples::Rgba16(_) => {
            let slices = collect_slices!(Rgba16);
            Samples::Rgba16(project_int_native(pixel_count, 4, &slices, method))
        }
    };

    Ok(Plane {
        width,
        height,
        samples,
    })
}

fn worker_count(pixel_count: usize, units: usize) -> usize {
    if pixel_count < PARALLEL_THRESHOLD || units <= 1 {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(units)
        .max(1)
}

fn sample_len(samples: &Samples) -> usize {
    match samples {
        Samples::Gray8(values) | Samples::Rgb8(values) | Samples::Rgba8(values) => values.len(),
        Samples::Gray16(values) | Samples::Rgb16(values) | Samples::Rgba16(values) => values.len(),
        Samples::Gray32(values) => values.len(),
    }
}

fn max_slice_ord<T: Ord + Copy>(dst: &mut [T], src: &[T]) {
    for (max, &sample) in dst.iter_mut().zip(src) {
        *max = (*max).max(sample);
    }
}

fn max_slice_f32(dst: &mut [f32], src: &[f32]) {
    for (max, &sample) in dst.iter_mut().zip(src) {
        *max = (*max).max(sample);
    }
}

fn reduce_chunks<T: Send + Sync>(
    dst: &mut [T],
    workers: usize,
    chunk_elems: usize,
    slices: &[&[T]],
    reduce: &(impl Fn(&mut [T], &[T]) + Sync),
) {
    if dst.is_empty() || slices.is_empty() {
        return;
    }
    if workers <= 1 || chunk_elems == 0 {
        for &src in slices {
            reduce(dst, src);
        }
        return;
    }
    std::thread::scope(|scope| {
        let mut chunks = dst.chunks_mut(chunk_elems).enumerate();
        let first = chunks.next();
        for (chunk_idx, dst_chunk) in chunks {
            let start = chunk_idx * chunk_elems;
            let end = start + dst_chunk.len();
            scope.spawn(move || {
                for &src in slices {
                    reduce(dst_chunk, &src[start..end]);
                }
            });
        }
        if let Some((chunk_idx, dst_chunk)) = first {
            let start = chunk_idx * chunk_elems;
            let end = start + dst_chunk.len();
            for &src in slices {
                reduce(dst_chunk, &src[start..end]);
            }
        }
    });
}

fn combine(maximum: &mut Plane, plane: &Plane) -> Result<(), ImageError> {
    macro_rules! combine_slices {
        ($max:expr, $next:expr, $stride:expr, $reduce:expr) => {{
            let len = $max.len().min($next.len());
            let pixels = len / $stride;
            let workers = worker_count(pixels, pixels);
            let chunk_elems = pixels.div_ceil(workers) * $stride;
            reduce_chunks(
                &mut $max[..len],
                workers,
                chunk_elems,
                &[&$next[..len]],
                &$reduce,
            );
        }};
    }
    match (&mut maximum.samples, &plane.samples) {
        (Samples::Gray16(max), Samples::Gray16(next)) => {
            combine_slices!(max, next, 1, max_slice_ord)
        }
        (Samples::Gray8(max), Samples::Gray8(next)) => combine_slices!(max, next, 1, max_slice_ord),
        (Samples::Rgb8(max), Samples::Rgb8(next)) => combine_slices!(max, next, 3, max_slice_ord),
        (Samples::Rgb16(max), Samples::Rgb16(next)) => {
            combine_slices!(max, next, 3, max_slice_ord)
        }
        (Samples::Rgba8(max), Samples::Rgba8(next)) => {
            combine_slices!(max, next, 4, max_slice_ord)
        }
        (Samples::Rgba16(max), Samples::Rgba16(next)) => {
            combine_slices!(max, next, 4, max_slice_ord)
        }
        (Samples::Gray32(max), Samples::Gray32(next)) => {
            combine_slices!(max, next, 1, max_slice_f32)
        }
        _ => {
            return Err(ImageError::Unsupported(
                "stack directories have different sample types".into(),
            ))
        }
    }
    Ok(())
}

type TiffDecoder = Decoder<BufReader<File>>;

fn decoder_error(error: TiffError) -> ImageError {
    match error {
        TiffError::UnsupportedError(error) => ImageError::Unsupported(error.to_string()),
        TiffError::LimitsExceeded => ImageError::ResourceLimit(error.to_string()),
        _ => ImageError::Corrupt(error.to_string()),
    }
}

fn decoder(path: &Path) -> Result<TiffDecoder, ImageError> {
    let io_error = |source| ImageError::Io {
        path: path.to_owned(),
        source,
    };
    if !fs::metadata(path).map_err(io_error)?.is_file() {
        return Err(ImageError::Unsupported("expected a regular file".into()));
    }
    let input = BufReader::with_capacity(64 * 1024, File::open(path).map_err(io_error)?);
    Decoder::new(input).map_err(decoder_error)
}

fn read_plane(
    decoder: &mut TiffDecoder,
    expected: Option<(u32, u32)>,
) -> Result<Plane, ImageError> {
    let (width, height) = decoder.dimensions().map_err(decoder_error)?;
    let count = checked_pixels(width, height)?;
    if expected.is_some_and(|expected| expected != (width, height)) {
        return Err(ImageError::Unsupported(
            "stack directories have different dimensions".into(),
        ));
    }
    if decoder
        .find_tag_unsigned::<u16>(Tag::Orientation)
        .map_err(decoder_error)?
        .unwrap_or(1)
        != 1
    {
        return Err(ImageError::Unsupported(
            "TIFF requires top-left orientation".into(),
        ));
    }
    let color = decoder.colortype().map_err(decoder_error)?;
    let samples = match (color, decoder.read_image().map_err(decoder_error)?) {
        (ColorType::Gray(8), DecodingResult::U8(values)) if values.len() == count => {
            Samples::Gray8(values)
        }
        (ColorType::Gray(16), DecodingResult::U16(values)) if values.len() == count => {
            Samples::Gray16(values)
        }
        (ColorType::Gray(32), DecodingResult::F32(values)) if values.len() == count => {
            Samples::Gray32(values)
        }
        (ColorType::RGB(8), DecodingResult::U8(values)) if values.len() == count * 3 => {
            Samples::Rgb8(values)
        }
        (ColorType::RGB(16), DecodingResult::U16(values)) if values.len() == count * 3 => {
            Samples::Rgb16(values)
        }
        (ColorType::RGBA(8), DecodingResult::U8(values)) if values.len() == count * 4 => {
            Samples::Rgba8(values)
        }
        (ColorType::RGBA(16), DecodingResult::U16(values)) if values.len() == count * 4 => {
            Samples::Rgba16(values)
        }
        _ => {
            return Err(ImageError::Unsupported(
                "expected 8/16-bit unsigned grayscale, float32 grayscale, RGB8/16, or RGBA8/16"
                    .into(),
            ))
        }
    };
    Ok(Plane {
        width,
        height,
        samples,
    })
}

fn description(decoder: &mut TiffDecoder) -> BTreeMap<String, String> {
    let Ok(description) = decoder.get_tag_ascii_string(Tag::ImageDescription) else {
        return BTreeMap::new();
    };
    parse_imagej_description(&description)
}

fn parse_imagej_description(description: &str) -> BTreeMap<String, String> {
    if !description.starts_with("ImageJ=") {
        return BTreeMap::new();
    }
    description
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.into(), value.trim_matches('\0').into()))
        .collect()
}

fn calibration(
    decoder: &mut TiffDecoder,
    metadata: &BTreeMap<String, String>,
) -> Option<Calibration> {
    let unit = match decoder
        .find_tag_unsigned::<u16>(Tag::ResolutionUnit)
        .ok()
        .flatten()
    {
        Some(2) => "inch".to_string(),
        Some(3) => "cm".to_string(),
        _ => metadata.get("unit")?.clone(),
    };
    let mut ratio = |tag| match decoder.get_tag(tag).ok()? {
        Value::Rational(number, denominator) if number > 0 && denominator > 0 => {
            Some((number, denominator))
        }
        _ => None,
    };
    Some(Calibration {
        pixels_per_unit_x: ratio(Tag::XResolution)?,
        pixels_per_unit_y: ratio(Tag::YResolution)?,
        unit,
    })
}

fn axes(metadata: &BTreeMap<String, String>, count: usize) -> Result<Axes, ImageError> {
    let read = |key, default| {
        metadata.get(key).map_or(Ok(default), |value| {
            value
                .parse::<usize>()
                .ok()
                .filter(|&number| number > 0)
                .ok_or_else(|| ImageError::Corrupt(format!("invalid ImageJ {key} value")))
        })
    };
    let channels = read("channels", 1)?;
    let frames = read("frames", 1)?;
    let slots = channels
        .checked_mul(frames)
        .filter(|&value| value <= count)
        .ok_or_else(|| ImageError::Corrupt("invalid ImageJ channel/frame dimensions".into()))?;
    let slices = read("slices", count / slots)?;
    if read("images", count)? != count || slices.checked_mul(slots) != Some(count) {
        return Err(ImageError::Unsupported(
            "ImageJ dimensions do not match TIFF directories".into(),
        ));
    }
    Ok(Axes {
        channels,
        slices,
        frames,
    })
}

/// Decode a regular IFD sequence in ImageJ's channel-fastest C/Z/T order.
pub fn open_u16_stack(path: &Path) -> Result<Stack, ImageError> {
    let stack = open_tiff_stack(path)?;
    if stack.planes[0].gray16().is_none() {
        return Err(ImageError::Unsupported(
            "stack requires unsigned 16-bit grayscale".into(),
        ));
    }
    Ok(stack)
}

pub(crate) fn open_tiff_stack(path: &Path) -> Result<Stack, ImageError> {
    let io_error = |source| ImageError::Io {
        path: path.to_owned(),
        source,
    };
    let meta = fs::metadata(path).map_err(io_error)?;
    if !meta.is_file() {
        return Err(ImageError::Unsupported("expected a regular file".into()));
    }
    let file = File::open(path).map_err(io_error)?;
    open_tiff_stack_from_file(path, file, meta.len(), None)
}

pub(crate) fn open_tiff_stack_from_file(
    path: &Path,
    mut file: File,
    file_len: u64,
    prefix: Option<[u8; 4]>,
) -> Result<Stack, ImageError> {
    if let Some(stack) = try_open_fast_tiff_stack_from_file(path, &mut file, file_len, prefix)? {
        return Ok(stack);
    }
    let io_error = |source| ImageError::Io {
        path: path.to_owned(),
        source,
    };
    file.seek(SeekFrom::Start(0)).map_err(io_error)?;
    let input = BufReader::with_capacity(64 * 1024, file);
    let mut decoder = Decoder::new(input).map_err(decoder_error)?;
    let metadata = description(&mut decoder);
    let calibration = calibration(&mut decoder, &metadata);
    let first = read_plane(&mut decoder, None)?;
    let dimensions = (first.width, first.height);
    let bytes_per_plane =
        u64::from(first.width) * u64::from(first.height) * first.samples.bytes_per_pixel();
    let kind = first.samples.label();
    let mut planes = vec![first];
    while decoder.more_images() {
        if planes.len() >= MAX_PLANES
            || bytes_per_plane * (planes.len() as u64 + 1) > MAX_DECODED_BYTES
        {
            return Err(ImageError::ResourceLimit(
                "decoded stack limit reached".into(),
            ));
        }
        decoder.next_image().map_err(decoder_error)?;
        let plane = read_plane(&mut decoder, Some(dimensions))?;
        if plane.samples.label() != kind {
            return Err(ImageError::Unsupported(
                "stack directories have different sample types".into(),
            ));
        }
        planes.push(plane);
    }
    let axes = axes(&metadata, planes.len())?;
    Ok(build_stack(planes, axes, &metadata, calibration))
}

fn build_stack(
    planes: Vec<Plane>,
    axes: Axes,
    metadata: &BTreeMap<String, String>,
    calibration: Option<Calibration>,
) -> Stack {
    let numeric = |key| {
        metadata
            .get(key)
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite())
    };
    let display_level = |key| {
        numeric(key)
            .filter(|value| (0.0..=65535.0).contains(value))
            .map(|value| value.round() as u16)
    };
    Stack {
        planes,
        axes,
        spacing: numeric("spacing").filter(|&spacing| spacing > 0.0),
        unit: metadata.get("unit").cloned(),
        display_range: display_level("min")
            .zip(display_level("max"))
            .filter(|(min, max)| min < max),
        calibration,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn u16(self, bytes: [u8; 2]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes(bytes),
            Self::Big => u16::from_be_bytes(bytes),
        }
    }

    fn u32(self, bytes: [u8; 4]) -> u32 {
        match self {
            Self::Little => u32::from_le_bytes(bytes),
            Self::Big => u32::from_be_bytes(bytes),
        }
    }

    fn f32(self, bytes: [u8; 4]) -> f32 {
        match self {
            Self::Little => f32::from_le_bytes(bytes),
            Self::Big => f32::from_be_bytes(bytes),
        }
    }

    fn u16_at(self, bytes: &[u8], offset: usize) -> Option<u16> {
        let slice = bytes.get(offset..offset.checked_add(2)?)?;
        Some(self.u16([slice[0], slice[1]]))
    }

    fn u32_at(self, bytes: &[u8], offset: usize) -> Option<u32> {
        let slice = bytes.get(offset..offset.checked_add(4)?)?;
        Some(self.u32([slice[0], slice[1], slice[2], slice[3]]))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FastSampleKind {
    Gray8,
    Gray16,
    Gray32,
}

impl FastSampleKind {
    fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Gray8 => 1,
            Self::Gray16 => 2,
            Self::Gray32 => 4,
        }
    }
}

#[derive(Clone, Copy)]
struct RawIfdEntry {
    tag: u16,
    field_type: u16,
    count: u32,
    raw: [u8; 4],
}

impl RawIfdEntry {
    fn parse(endian: Endian, bytes: &[u8]) -> Self {
        Self {
            tag: endian.u16([bytes[0], bytes[1]]),
            field_type: endian.u16([bytes[2], bytes[3]]),
            count: endian.u32([bytes[4], bytes[5], bytes[6], bytes[7]]),
            raw: [bytes[8], bytes[9], bytes[10], bytes[11]],
        }
    }

    fn scalar_u32(self, endian: Endian) -> Option<u32> {
        if self.count != 1 {
            return None;
        }
        match self.field_type {
            TYPE_BYTE => Some(u32::from(self.raw[0])),
            TYPE_SHORT => Some(u32::from(endian.u16([self.raw[0], self.raw[1]]))),
            TYPE_LONG => Some(endian.u32(self.raw)),
            _ => None,
        }
    }

    fn strip_table<'a>(
        &'a self,
        bytes: &'a [u8],
        endian: Endian,
        expected_count: u32,
    ) -> Option<(&'a [u8], usize)> {
        if self.count != expected_count {
            return None;
        }
        let elem_size = match self.field_type {
            TYPE_SHORT => 2usize,
            TYPE_LONG => 4usize,
            _ => return None,
        };
        let byte_len = (expected_count as usize).checked_mul(elem_size)?;
        if byte_len <= 4 {
            return Some((&self.raw[..byte_len], elem_size));
        }
        let offset = endian.u32(self.raw) as usize;
        let end = offset.checked_add(byte_len)?;
        Some((bytes.get(offset..end)?, elem_size))
    }
}

enum StripLayout {
    Contiguous(Range<usize>),
    Scattered(Vec<Range<usize>>),
}

struct FastPlaneSpec {
    width: u32,
    height: u32,
    kind: FastSampleKind,
    strips: StripLayout,
}

fn read_strip_value(endian: Endian, slice: &[u8], index: usize, elem_size: usize) -> Option<usize> {
    let offset = index * elem_size;
    match elem_size {
        2 => Some(usize::from(endian.u16([slice[offset], slice[offset + 1]]))),
        4 => Some(endian.u32([
            slice[offset],
            slice[offset + 1],
            slice[offset + 2],
            slice[offset + 3],
        ]) as usize),
        _ => None,
    }
}

fn parse_strip_layout(
    bytes: &[u8],
    endian: Endian,
    offsets: &RawIfdEntry,
    counts: &RawIfdEntry,
    dims: (u32, u32),
    rows_per_strip: u32,
    bytes_per_pixel: usize,
) -> Option<StripLayout> {
    let (width, height) = dims;
    let strip_count = height.div_ceil(rows_per_strip);
    let (off_bytes, off_size) = offsets.strip_table(bytes, endian, strip_count)?;
    let (cnt_bytes, cnt_size) = counts.strip_table(bytes, endian, strip_count)?;

    let mut rows_remaining = height;
    let mut contiguous: Option<Range<usize>> = None;
    let mut scattered: Option<Vec<Range<usize>>> = None;

    for strip_idx in 0..strip_count as usize {
        let rows = rows_remaining.min(rows_per_strip);
        rows_remaining -= rows;
        let expected = (width as usize)
            .checked_mul(rows as usize)?
            .checked_mul(bytes_per_pixel)?;
        let start = read_strip_value(endian, off_bytes, strip_idx, off_size)?;
        let count = read_strip_value(endian, cnt_bytes, strip_idx, cnt_size)?;
        if count != expected {
            return None;
        }
        let end = start.checked_add(expected)?;
        if end > bytes.len() {
            return None;
        }
        let range = start..end;
        if let Some(ranges) = &mut scattered {
            if let Some(last) = ranges.last_mut() {
                if last.end == range.start {
                    last.end = range.end;
                    continue;
                }
            }
            ranges.push(range);
        } else if let Some(prev) = &mut contiguous {
            if prev.end == range.start {
                prev.end = range.end;
            } else {
                let mut vec = Vec::with_capacity(strip_count as usize);
                vec.push(prev.clone());
                vec.push(range);
                contiguous = None;
                scattered = Some(vec);
            }
        } else {
            contiguous = Some(range);
        }
    }

    if let Some(ranges) = scattered {
        Some(StripLayout::Scattered(ranges))
    } else {
        contiguous.map(StripLayout::Contiguous)
    }
}

fn fast_description(
    bytes: &[u8],
    endian: Endian,
    entry: Option<RawIfdEntry>,
) -> BTreeMap<String, String> {
    let Some(entry) = entry else {
        return BTreeMap::new();
    };
    if entry.field_type != TYPE_ASCII || entry.count <= 4 {
        return BTreeMap::new();
    }
    let offset = endian.u32(entry.raw) as usize;
    let Some(end) = offset.checked_add(entry.count as usize) else {
        return BTreeMap::new();
    };
    let Some(raw) = bytes.get(offset..end) else {
        return BTreeMap::new();
    };
    let trimmed = raw.split(|&byte| byte == 0).next().unwrap_or(raw);
    let Ok(text) = std::str::from_utf8(trimmed) else {
        return BTreeMap::new();
    };
    parse_imagej_description(text)
}

fn fast_calibration(
    bytes: &[u8],
    endian: Endian,
    metadata: &BTreeMap<String, String>,
    resolution_unit: Option<RawIfdEntry>,
    x_resolution: Option<RawIfdEntry>,
    y_resolution: Option<RawIfdEntry>,
) -> Option<Calibration> {
    let unit = match resolution_unit
        .and_then(|entry| entry.scalar_u32(endian))
        .and_then(|value| u16::try_from(value).ok())
    {
        Some(2) => "inch".to_string(),
        Some(3) => "cm".to_string(),
        _ => metadata.get("unit")?.clone(),
    };
    let ratio = |entry: Option<RawIfdEntry>| -> Option<(u32, u32)> {
        let entry = entry?;
        if entry.field_type != TYPE_RATIONAL || entry.count != 1 {
            return None;
        }
        let offset = endian.u32(entry.raw) as usize;
        let num = endian.u32_at(bytes, offset)?;
        let den = endian.u32_at(bytes, offset.checked_add(4)?)?;
        (num > 0 && den > 0).then_some((num, den))
    };
    Some(Calibration {
        pixels_per_unit_x: ratio(x_resolution)?,
        pixels_per_unit_y: ratio(y_resolution)?,
        unit,
    })
}

fn decode_fast_plane(
    bytes: &[u8],
    endian: Endian,
    spec: &FastPlaneSpec,
) -> Result<Plane, ImageError> {
    let pixel_count = spec.width as usize * spec.height as usize;
    let samples = match spec.kind {
        FastSampleKind::Gray8 => {
            let mut out = Vec::new();
            out.try_reserve_exact(pixel_count)
                .map_err(|_| ImageError::ResourceLimit("cannot allocate pixel buffer".into()))?;
            match &spec.strips {
                StripLayout::Contiguous(range) => out.extend_from_slice(&bytes[range.clone()]),
                StripLayout::Scattered(ranges) => {
                    for range in ranges {
                        out.extend_from_slice(&bytes[range.clone()]);
                    }
                }
            }
            Samples::Gray8(out)
        }
        FastSampleKind::Gray16 => {
            let mut out = Vec::new();
            out.try_reserve_exact(pixel_count)
                .map_err(|_| ImageError::ResourceLimit("cannot allocate pixel buffer".into()))?;
            let push_slice = |out: &mut Vec<u16>, slice: &[u8]| {
                out.extend(
                    slice
                        .chunks_exact(2)
                        .map(|chunk| endian.u16([chunk[0], chunk[1]])),
                );
            };
            match &spec.strips {
                StripLayout::Contiguous(range) => push_slice(&mut out, &bytes[range.clone()]),
                StripLayout::Scattered(ranges) => {
                    for range in ranges {
                        push_slice(&mut out, &bytes[range.clone()]);
                    }
                }
            }
            Samples::Gray16(out)
        }
        FastSampleKind::Gray32 => {
            let mut out = Vec::new();
            out.try_reserve_exact(pixel_count)
                .map_err(|_| ImageError::ResourceLimit("cannot allocate pixel buffer".into()))?;
            let push_slice = |out: &mut Vec<f32>, slice: &[u8]| {
                out.extend(
                    slice
                        .chunks_exact(4)
                        .map(|chunk| endian.f32([chunk[0], chunk[1], chunk[2], chunk[3]])),
                );
            };
            match &spec.strips {
                StripLayout::Contiguous(range) => push_slice(&mut out, &bytes[range.clone()]),
                StripLayout::Scattered(ranges) => {
                    for range in ranges {
                        push_slice(&mut out, &bytes[range.clone()]);
                    }
                }
            }
            Samples::Gray32(out)
        }
    };
    Ok(Plane {
        width: spec.width,
        height: spec.height,
        samples,
    })
}

fn try_open_fast_tiff_stack_from_file(
    path: &Path,
    file: &mut File,
    file_len: u64,
    prefix: Option<[u8; 4]>,
) -> Result<Option<Stack>, ImageError> {
    let io_error = |source| ImageError::Io {
        path: path.to_owned(),
        source,
    };
    if !(8..=MAX_FAST_FILE_BYTES).contains(&file_len) {
        return Ok(None);
    }
    let Ok(len_usize) = usize::try_from(file_len) else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(len_usize).is_err() {
        return Ok(None);
    }
    if let Some(magic) = prefix {
        bytes.extend_from_slice(&magic);
    }
    file.read_to_end(&mut bytes).map_err(io_error)?;
    if bytes.len() < 8 {
        return Ok(None);
    }

    let endian = match &bytes[..4] {
        [b'I', b'I', 42, 0] => Endian::Little,
        [b'M', b'M', 0, 42] => Endian::Big,
        _ => return Ok(None),
    };
    let mut ifd_offset = endian.u32([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if ifd_offset == 0 {
        return Ok(None);
    }

    let mut seen_ifds = HashSet::new();
    let mut specs: Vec<FastPlaneSpec> = Vec::new();
    let mut first_dims: Option<(u32, u32)> = None;
    let mut first_kind: Option<FastSampleKind> = None;
    let mut bytes_per_plane = 0u64;

    let mut desc_entry = None;
    let mut x_res_entry = None;
    let mut y_res_entry = None;
    let mut res_unit_entry = None;

    while ifd_offset != 0 {
        if ifd_offset < 8 || !seen_ifds.insert(ifd_offset) {
            return Ok(None);
        }
        let Some(entry_count_u16) = endian.u16_at(&bytes, ifd_offset) else {
            return Ok(None);
        };
        let entry_count = usize::from(entry_count_u16);
        if entry_count == 0 || entry_count > MAX_IFD_ENTRIES {
            return Ok(None);
        }
        let Some(entries_start) = ifd_offset.checked_add(2) else {
            return Ok(None);
        };
        let Some(next_ptr_offset) = entries_start.checked_add(entry_count * 12) else {
            return Ok(None);
        };
        let Some(next_ifd_u32) = endian.u32_at(&bytes, next_ptr_offset) else {
            return Ok(None);
        };

        let mut width_entry = None;
        let mut height_entry = None;
        let mut bits_entry = None;
        let mut compression_entry = None;
        let mut photometric_entry = None;
        let mut fill_order_entry = None;
        let mut strip_offsets_entry = None;
        let mut orientation_entry = None;
        let mut samples_entry = None;
        let mut rows_per_strip_entry = None;
        let mut strip_counts_entry = None;
        let mut planar_entry = None;
        let mut predictor_entry = None;
        let mut sample_format_entry = None;
        let mut subfile_entry = None;

        for idx in 0..entry_count {
            let entry = RawIfdEntry::parse(
                endian,
                &bytes[entries_start + idx * 12..entries_start + (idx + 1) * 12],
            );
            let slot = match entry.tag {
                TAG_NEW_SUBFILE_TYPE => &mut subfile_entry,
                TAG_WIDTH => &mut width_entry,
                TAG_HEIGHT => &mut height_entry,
                TAG_BITS_PER_SAMPLE => &mut bits_entry,
                TAG_COMPRESSION => &mut compression_entry,
                TAG_PHOTOMETRIC => &mut photometric_entry,
                TAG_FILL_ORDER => &mut fill_order_entry,
                TAG_IMAGE_DESCRIPTION if specs.is_empty() => &mut desc_entry,
                TAG_STRIP_OFFSETS => &mut strip_offsets_entry,
                TAG_ORIENTATION => &mut orientation_entry,
                TAG_SAMPLES_PER_PIXEL => &mut samples_entry,
                TAG_ROWS_PER_STRIP => &mut rows_per_strip_entry,
                TAG_STRIP_BYTE_COUNTS => &mut strip_counts_entry,
                TAG_X_RESOLUTION if specs.is_empty() => &mut x_res_entry,
                TAG_Y_RESOLUTION if specs.is_empty() => &mut y_res_entry,
                TAG_PLANAR_CONFIGURATION => &mut planar_entry,
                TAG_RESOLUTION_UNIT if specs.is_empty() => &mut res_unit_entry,
                TAG_PREDICTOR => &mut predictor_entry,
                TAG_TILE_WIDTH | TAG_TILE_LENGTH | TAG_TILE_OFFSETS | TAG_TILE_BYTE_COUNTS
                | TAG_EXTRA_SAMPLES => return Ok(None),
                TAG_SAMPLE_FORMAT => &mut sample_format_entry,
                _ => continue,
            };
            if slot.is_some() {
                return Ok(None);
            }
            *slot = Some(entry);
        }

        if subfile_entry.is_some_and(|e| e.scalar_u32(endian) != Some(0)) {
            return Ok(None);
        }
        if compression_entry.is_some_and(|e| e.scalar_u32(endian) != Some(1)) {
            return Ok(None);
        }
        if photometric_entry.and_then(|e| e.scalar_u32(endian)) != Some(1) {
            return Ok(None);
        }
        if fill_order_entry.is_some_and(|e| e.scalar_u32(endian) != Some(1)) {
            return Ok(None);
        }
        if orientation_entry.is_some_and(|e| e.scalar_u32(endian) != Some(1)) {
            return Ok(None);
        }
        if samples_entry.is_some_and(|e| e.scalar_u32(endian) != Some(1)) {
            return Ok(None);
        }
        if planar_entry.is_some_and(|e| e.scalar_u32(endian) != Some(1)) {
            return Ok(None);
        }
        if predictor_entry.is_some_and(|e| e.scalar_u32(endian) != Some(1)) {
            return Ok(None);
        }

        let Some(bits) = bits_entry.and_then(|e| e.scalar_u32(endian)) else {
            return Ok(None);
        };
        let sample_format = match sample_format_entry {
            Some(entry) => match entry.scalar_u32(endian) {
                Some(value) => value,
                None => return Ok(None),
            },
            None => 1,
        };
        let kind = match (bits, sample_format) {
            (8, 1) => FastSampleKind::Gray8,
            (16, 1) => FastSampleKind::Gray16,
            (32, 3) => FastSampleKind::Gray32,
            _ => return Ok(None),
        };

        let Some(width) = width_entry.and_then(|e| e.scalar_u32(endian)) else {
            return Ok(None);
        };
        let Some(height) = height_entry.and_then(|e| e.scalar_u32(endian)) else {
            return Ok(None);
        };
        checked_pixels(width, height)?;

        let rows_per_strip = match rows_per_strip_entry {
            Some(entry) => match entry.scalar_u32(endian) {
                Some(value) if value > 0 => value,
                _ => return Ok(None),
            },
            None => u32::MAX,
        };
        let (Some(strip_offsets), Some(strip_counts)) = (strip_offsets_entry, strip_counts_entry)
        else {
            return Ok(None);
        };
        let Some(strips) = parse_strip_layout(
            &bytes,
            endian,
            &strip_offsets,
            &strip_counts,
            (width, height),
            rows_per_strip,
            kind.bytes_per_pixel(),
        ) else {
            return Ok(None);
        };

        if let (Some(dims0), Some(kind0)) = (first_dims, first_kind) {
            if (width, height) != dims0 || kind != kind0 {
                return Ok(None);
            }
            if specs.len() >= MAX_PLANES
                || bytes_per_plane * (specs.len() as u64 + 1) > MAX_DECODED_BYTES
            {
                return Err(ImageError::ResourceLimit(
                    "decoded stack limit reached".into(),
                ));
            }
        } else {
            first_dims = Some((width, height));
            first_kind = Some(kind);
            bytes_per_plane = u64::from(width) * u64::from(height) * kind.bytes_per_pixel() as u64;
        }

        specs.push(FastPlaneSpec {
            width,
            height,
            kind,
            strips,
        });
        ifd_offset = next_ifd_u32 as usize;
    }

    if specs.is_empty() {
        return Ok(None);
    }

    let metadata = fast_description(&bytes, endian, desc_entry);
    let calibration = fast_calibration(
        &bytes,
        endian,
        &metadata,
        res_unit_entry,
        x_res_entry,
        y_res_entry,
    );
    let axes = axes(&metadata, specs.len())?;

    let (width, height) = first_dims.expect("specs is non-empty");
    let total_pixels = width as usize * height as usize * specs.len();
    let workers = worker_count(total_pixels, specs.len());
    let planes = if workers <= 1 {
        let mut planes = Vec::with_capacity(specs.len());
        for spec in &specs {
            planes.push(decode_fast_plane(&bytes, endian, spec)?);
        }
        planes
    } else {
        let mut slots: Vec<Option<Result<Plane, ImageError>>> =
            (0..specs.len()).map(|_| None).collect();
        let chunk_planes = specs.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let mut pairs = slots
                .chunks_mut(chunk_planes)
                .zip(specs.chunks(chunk_planes));
            let first_pair = pairs.next();
            let bytes_ref = &bytes;
            for (slot_chunk, spec_chunk) in pairs {
                scope.spawn(move || {
                    for (slot, spec) in slot_chunk.iter_mut().zip(spec_chunk) {
                        *slot = Some(decode_fast_plane(bytes_ref, endian, spec));
                    }
                });
            }
            if let Some((slot_chunk, spec_chunk)) = first_pair {
                for (slot, spec) in slot_chunk.iter_mut().zip(spec_chunk) {
                    *slot = Some(decode_fast_plane(bytes_ref, endian, spec));
                }
            }
        });
        slots
            .into_iter()
            .map(|slot| slot.expect("worker populated plane slot"))
            .collect::<Result<Vec<_>, _>>()?
    };

    Ok(Some(build_stack(planes, axes, &metadata, calibration)))
}

/// Read a single-channel, single-timepoint TIFF and project it while holding two planes.
pub fn project_u16_tiff(path: &Path) -> Result<Plane, ImageError> {
    let mut decoder = decoder(path)?;
    let metadata = description(&mut decoder);
    let mut maximum = read_plane(&mut decoder, None)?;
    if maximum.gray16().is_none() {
        return Err(ImageError::Unsupported(
            "projection benchmark requires unsigned 16-bit grayscale".into(),
        ));
    }
    let dimensions = (maximum.width, maximum.height);
    let mut count = 1;
    while decoder.more_images() {
        if count == MAX_PLANES {
            return Err(ImageError::ResourceLimit(
                "stack directory limit reached".into(),
            ));
        }
        decoder.next_image().map_err(decoder_error)?;
        combine(&mut maximum, &read_plane(&mut decoder, Some(dimensions))?)?;
        count += 1;
    }
    let axes = axes(&metadata, count)?;
    if axes.channels != 1 || axes.frames != 1 {
        return Err(ImageError::Unsupported(
            "full-stack projection requires one channel and one timepoint".into(),
        ));
    }
    Ok(maximum)
}

/// Encode one plane into a TIFF writer without mutating the source.
pub fn write_tiff(
    writer: impl Write + Seek,
    plane: &Plane,
    calibration: Option<&Calibration>,
) -> Result<(), ImageError> {
    let mut tiff = TiffEncoder::new(writer).map_err(decoder_error)?;
    let description = calibration.map(|cal| format!("ImageJ=1.54p\nunit={}\n", cal.unit));
    encode_plane_ifd(&mut tiff, plane, calibration, description.as_deref())
}

/// Encode all planes of a stack in C-fastest order as sequential TIFF IFDs with ImageJ metadata.
pub fn write_tiff_stack<W: Write + Seek>(writer: W, stack: &Stack) -> Result<(), ImageError> {
    let planes = stack.planes();
    if planes.is_empty() {
        return Err(ImageError::Unsupported("stack cannot be empty".into()));
    }
    let description = format_imagej_description(stack, planes.len());
    let mut tiff = TiffEncoder::new(writer).map_err(decoder_error)?;
    for (index, plane) in planes.iter().enumerate() {
        let desc = (index == 0).then_some(description.as_str());
        encode_plane_ifd(&mut tiff, plane, stack.calibration.as_ref(), desc)?;
    }
    Ok(())
}

fn format_imagej_description(stack: &Stack, count: usize) -> String {
    let mut desc = String::new();
    let _ = writeln!(desc, "ImageJ=1.54p");
    // Omit `images=<count>` so ImageJ1/Fiji `TiffDecoder` reads each IFD's actual `StripOffsets`
    // rather than assuming contiguous raw planes starting at IFD 0's strip offset.
    let Axes {
        channels,
        slices,
        frames,
    } = stack.axes;
    if count > 1 || channels > 1 || slices > 1 || frames > 1 {
        let _ = writeln!(desc, "channels={channels}");
        let _ = writeln!(desc, "slices={slices}");
        let _ = writeln!(desc, "frames={frames}");
        let _ = writeln!(desc, "hyperstack=true");
    }
    if let Some(spacing) = stack.spacing {
        let _ = writeln!(desc, "spacing={spacing}");
    }
    let unit = stack
        .calibration
        .as_ref()
        .map(|cal| cal.unit.as_str())
        .filter(|unit| !unit.is_empty())
        .or_else(|| stack.unit.as_deref().filter(|unit| !unit.is_empty()));
    if let Some(unit) = unit {
        let _ = writeln!(desc, "unit={unit}");
    }
    if let Some((min, max)) = stack.display_range {
        let _ = writeln!(desc, "min={min}.0");
        let _ = writeln!(desc, "max={max}.0");
    }
    desc
}

fn encode_plane_ifd<W: Write + Seek>(
    tiff: &mut TiffEncoder<W>,
    plane: &Plane,
    calibration: Option<&Calibration>,
    description: Option<&str>,
) -> Result<(), ImageError> {
    match &plane.samples {
        Samples::Gray8(values) => {
            encode_ifd::<Gray8, W>(tiff, plane, calibration, description, values)
        }
        Samples::Gray16(values) => {
            encode_ifd::<Gray16, W>(tiff, plane, calibration, description, values)
        }
        Samples::Gray32(values) => {
            encode_ifd::<Gray32Float, W>(tiff, plane, calibration, description, values)
        }
        Samples::Rgb8(values) => {
            encode_ifd::<RGB8, W>(tiff, plane, calibration, description, values)
        }
        Samples::Rgb16(values) => {
            encode_ifd::<RGB16, W>(tiff, plane, calibration, description, values)
        }
        Samples::Rgba8(values) => {
            encode_ifd::<RGBA8, W>(tiff, plane, calibration, description, values)
        }
        Samples::Rgba16(values) => {
            encode_ifd::<RGBA16, W>(tiff, plane, calibration, description, values)
        }
    }
}

fn encode_ifd<C: EncoderColor, W: Write + Seek>(
    tiff: &mut TiffEncoder<W>,
    plane: &Plane,
    calibration: Option<&Calibration>,
    description: Option<&str>,
    samples: &[C::Inner],
) -> Result<(), ImageError>
where
    [C::Inner]: ::tiff::encoder::TiffValue,
{
    let mut image = tiff
        .new_image::<C>(plane.width, plane.height)
        .map_err(decoder_error)?;
    image.resolution_unit(::tiff::tags::ResolutionUnit::None);
    if let Some(calibration) = calibration {
        let (n, d) = calibration.pixels_per_unit_x;
        image.x_resolution(Rational { n, d });
        let (n, d) = calibration.pixels_per_unit_y;
        image.y_resolution(Rational { n, d });
    } else {
        image.x_resolution(Rational { n: 1, d: 1 });
        image.y_resolution(Rational { n: 1, d: 1 });
    }
    if let Some(description) = description {
        image
            .encoder()
            .write_tag(Tag::ImageDescription, description)
            .map_err(decoder_error)?;
    }
    image.write_data(samples).map_err(decoder_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_maximum_projection_and_combine_are_bit_identical_to_serial_512x512() {
        let width = 512u32;
        let height = 512u32;
        let n = width as usize * height as usize;

        let make_f32_plane = |seed: usize| {
            let mut v: Vec<f32> = (0..n)
                .map(|i| ((i.wrapping_mul(17 + seed) % 997) as f32) - 200.0)
                .collect();
            v[10] = f32::NAN;
            v[11] = if seed == 0 { f32::NAN } else { 42.0 };
            v[12] = if seed == 1 { f32::INFINITY } else { -5.0 };
            v[13] = f32::NEG_INFINITY;
            v[14] = if seed == 0 { -0.0 } else { 0.0 };
            Plane {
                width,
                height,
                samples: Samples::Gray32(v),
            }
        };

        let planes: Vec<Plane> = (0..5).map(make_f32_plane).collect();
        let stack = Stack {
            axes: Axes {
                channels: 1,
                slices: planes.len(),
                frames: 1,
            },
            planes: planes.clone(),
            spacing: None,
            unit: None,
            display_range: None,
            calibration: None,
        };

        let parallel = stack.maximum_projection(0, 0).unwrap();

        let mut serial = match &planes[0].samples {
            Samples::Gray32(v) => v.clone(),
            _ => unreachable!(),
        };
        for p in &planes[1..] {
            let Samples::Gray32(next) = &p.samples else {
                unreachable!();
            };
            max_slice_f32(&mut serial, next);
        }

        let Samples::Gray32(par_vals) = parallel.samples() else {
            unreachable!();
        };
        for (a, b) in par_vals.iter().zip(&serial) {
            assert_eq!(a.to_bits(), b.to_bits());
        }

        let mut combined = planes[0].clone();
        for p in &planes[1..] {
            combine(&mut combined, p).unwrap();
        }
        let Samples::Gray32(comb_vals) = combined.samples() else {
            unreachable!();
        };
        for (a, b) in comb_vals.iter().zip(&serial) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    struct TempTiff(std::path::PathBuf);

    impl TempTiff {
        fn new(tag: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "imagejrs_stack_test_{}_{}_{}.tif",
                tag,
                std::process::id(),
                id
            ));
            Self(path)
        }
    }

    impl Drop for TempTiff {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn assert_f32_close(actual: &[f32], expected: &[f32], tol: f32) {
        assert_eq!(actual.len(), expected.len());
        for (i, (&a, &e)) in actual.iter().zip(expected).enumerate() {
            assert!(
                (a - e).abs() <= tol,
                "index {i}: actual {a} != expected {e} (tol {tol})"
            );
        }
    }

    #[test]
    fn write_tiff_stack_round_trips_all_sample_variants() {
        let sample_planes = vec![
            Plane::from_samples(2, 2, Samples::Gray8(vec![0, 64, 128, 255])).unwrap(),
            Plane::from_samples(2, 2, Samples::Gray16(vec![0, 1024, 32768, 65535])).unwrap(),
            Plane::from_samples(2, 2, Samples::Gray32(vec![-1.5, 0.0, 42.25, 1000.5])).unwrap(),
            Plane::from_samples(
                2,
                2,
                Samples::Rgb8(vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
            )
            .unwrap(),
            Plane::from_samples(
                2,
                2,
                Samples::Rgb16(vec![
                    100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 2000, 65535,
                ]),
            )
            .unwrap(),
            Plane::from_samples(
                2,
                2,
                Samples::Rgba8(vec![1, 2, 3, 255, 4, 5, 6, 128, 7, 8, 9, 64, 10, 11, 12, 0]),
            )
            .unwrap(),
            Plane::from_samples(
                2,
                2,
                Samples::Rgba16(vec![
                    10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 65535,
                ]),
            )
            .unwrap(),
        ];

        for plane in sample_planes {
            let second_plane = plane.clone();
            let stack = Stack::from_planes(
                vec![plane.clone(), second_plane.clone()],
                Axes {
                    channels: 1,
                    slices: 2,
                    frames: 1,
                },
            )
            .unwrap();
            let temp = TempTiff::new("variants");
            {
                let file = File::create(&temp.0).unwrap();
                write_tiff_stack(std::io::BufWriter::new(file), &stack).unwrap();
            }
            let reopened = crate::open_image(&temp.0).unwrap();
            assert_eq!(reopened.axes, stack.axes);
            assert_eq!(reopened.planes().len(), 2);
            assert_eq!(reopened.plane(0, 0, 0).unwrap(), &plane);
            assert_eq!(reopened.plane(0, 1, 0).unwrap(), &second_plane);
        }

        // Single-plane u16 round-trips through open_image and open_u16_stack, and write_tiff remains compatible
        let single_u16 = Plane::from_samples(2, 2, Samples::Gray16(vec![11, 22, 33, 44])).unwrap();
        let single_stack = Stack::from_plane(single_u16.clone());
        let temp_single = TempTiff::new("single_u16");
        {
            let file = File::create(&temp_single.0).unwrap();
            write_tiff_stack(std::io::BufWriter::new(file), &single_stack).unwrap();
        }
        assert_eq!(
            crate::open_image(&temp_single.0)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap(),
            &single_u16
        );
        assert_eq!(
            open_u16_stack(&temp_single.0)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap(),
            &single_u16
        );

        let temp_legacy = TempTiff::new("legacy_write_tiff");
        {
            let file = File::create(&temp_legacy.0).unwrap();
            write_tiff(std::io::BufWriter::new(file), &single_u16, None).unwrap();
        }
        assert_eq!(
            crate::open_image(&temp_legacy.0)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap(),
            &single_u16
        );
        assert_eq!(
            open_u16_stack(&temp_legacy.0)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap(),
            &single_u16
        );
    }

    #[test]
    fn write_tiff_stack_round_trips_2x3x2_hyperstack_and_metadata() {
        let mut planes = Vec::with_capacity(12);
        for t in 0..2u16 {
            for z in 0..3u16 {
                for c in 0..2u16 {
                    let val = t * 100 + z * 10 + c;
                    planes.push(Plane::from_samples(4, 3, Samples::Gray16(vec![val; 12])).unwrap());
                }
            }
        }
        let cal = Calibration {
            pixels_per_unit_x: (10, 3),
            pixels_per_unit_y: (20, 7),
            unit: "micron".into(),
        };
        let mut stack = Stack::from_planes(
            planes.clone(),
            Axes {
                channels: 2,
                slices: 3,
                frames: 2,
            },
        )
        .unwrap();
        stack.spacing = Some(2.5);
        stack.unit = Some("micron".into());
        stack.display_range = Some((5, 500));
        stack.calibration = Some(cal.clone());

        let temp = TempTiff::new("hyperstack");
        {
            let file = File::create(&temp.0).unwrap();
            write_tiff_stack(std::io::BufWriter::new(file), &stack).unwrap();
        }

        // Verify ImageDescription directly via tiff Decoder
        {
            let mut dec = Decoder::new(BufReader::new(File::open(&temp.0).unwrap())).unwrap();
            let desc = dec.get_tag_ascii_string(Tag::ImageDescription).unwrap();
            assert!(desc.contains("ImageJ=1.54p\n"));
            assert!(!desc.contains("images="));
            assert!(desc.contains("channels=2\n"));
            assert!(desc.contains("slices=3\n"));
            assert!(desc.contains("frames=2\n"));
            assert!(desc.contains("hyperstack=true\n"));
            assert!(desc.contains("spacing=2.5\n"));
            assert!(desc.contains("unit=micron\n"));
            assert!(desc.contains("min=5.0\n"));
            assert!(desc.contains("max=500.0\n"));
        }

        let reopened = open_u16_stack(&temp.0).unwrap();
        assert_eq!(
            reopened.axes,
            Axes {
                channels: 2,
                slices: 3,
                frames: 2,
            }
        );
        assert_eq!(reopened.spacing, Some(2.5));
        assert_eq!(reopened.unit.as_deref(), Some("micron"));
        assert_eq!(reopened.display_range, Some((5, 500)));
        assert_eq!(reopened.calibration.as_ref(), Some(&cal));
        assert_eq!(reopened.planes(), planes.as_slice());

        // Also test Stack with unit but no calibration
        let mut unit_only = Stack::from_planes(
            vec![
                Plane::from_samples(2, 2, Samples::Gray8(vec![1, 2, 3, 4])).unwrap(),
                Plane::from_samples(2, 2, Samples::Gray8(vec![5, 6, 7, 8])).unwrap(),
            ],
            Axes {
                channels: 1,
                slices: 2,
                frames: 1,
            },
        )
        .unwrap();
        unit_only.unit = Some("mm".into());
        let temp_unit = TempTiff::new("unit_only");
        {
            let file = File::create(&temp_unit.0).unwrap();
            write_tiff_stack(std::io::BufWriter::new(file), &unit_only).unwrap();
        }
        let reopened_unit = crate::open_image(&temp_unit.0).unwrap();
        assert_eq!(reopened_unit.unit.as_deref(), Some("mm"));
        assert_eq!(
            reopened_unit.calibration,
            Some(Calibration {
                pixels_per_unit_x: (1, 1),
                pixels_per_unit_y: (1, 1),
                unit: "mm".into(),
            })
        );
    }

    #[test]
    fn z_project_matches_fiji_reference_u8_and_u16() {
        // Synthetic u8 from fiji-wave4-ref.json
        let u8_slices = vec![
            Plane::from_samples(4, 2, Samples::Gray8(vec![10, 10, 0, 1, 200, 100, 5, 0])).unwrap(),
            Plane::from_samples(4, 2, Samples::Gray8(vec![11, 12, 1, 2, 201, 150, 5, 0])).unwrap(),
            Plane::from_samples(4, 2, Samples::Gray8(vec![14, 13, 2, 4, 202, 200, 5, 255]))
                .unwrap(),
            Plane::from_samples(4, 2, Samples::Gray8(vec![20, 20, 4, 5, 203, 255, 5, 255]))
                .unwrap(),
        ];
        let u8_stack = Stack::from_planes(
            u8_slices,
            Axes {
                channels: 1,
                slices: 4,
                frames: 1,
            },
        )
        .unwrap();

        assert_eq!(
            u8_stack
                .z_project(ProjectionMethod::Max, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![20, 20, 4, 5, 203, 255, 5, 255])
        );
        assert_eq!(
            u8_stack
                .z_project(ProjectionMethod::Min, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![10, 10, 0, 1, 200, 100, 5, 0])
        );
        assert_eq!(
            u8_stack
                .z_project(ProjectionMethod::Average, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![14, 14, 2, 3, 202, 176, 5, 128])
        );
        assert_eq!(
            u8_stack
                .z_project(ProjectionMethod::Median, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray8(vec![13, 13, 2, 3, 202, 175, 5, 128])
        );
        assert_eq!(
            u8_stack
                .z_project(ProjectionMethod::Sum, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray32(vec![55.0, 55.0, 7.0, 12.0, 806.0, 705.0, 20.0, 510.0])
        );
        let u8_sd_stack = u8_stack.z_project(ProjectionMethod::StdDev, 0, 3).unwrap();
        let Samples::Gray32(u8_sd) = u8_sd_stack.plane(0, 0, 0).unwrap().samples() else {
            panic!("expected Gray32 for StdDev");
        };
        assert_f32_close(
            u8_sd,
            &[
                4.5, 4.3493295, 1.7078252, 1.8257419, 1.2909944, 66.50501, 0.0, 147.22432,
            ],
            1e-5,
        );

        // Synthetic u16 from fiji-wave4-ref.json
        let u16_slices = vec![
            Plane::from_samples(4, 2, Samples::Gray16(vec![10, 10, 0, 1, 200, 60000, 5, 0]))
                .unwrap(),
            Plane::from_samples(4, 2, Samples::Gray16(vec![11, 12, 1, 2, 201, 60001, 5, 0]))
                .unwrap(),
            Plane::from_samples(
                4,
                2,
                Samples::Gray16(vec![14, 13, 2, 4, 202, 60004, 5, 65535]),
            )
            .unwrap(),
            Plane::from_samples(
                4,
                2,
                Samples::Gray16(vec![20, 20, 4, 5, 203, 60010, 5, 65535]),
            )
            .unwrap(),
        ];
        let u16_stack = Stack::from_planes(
            u16_slices,
            Axes {
                channels: 1,
                slices: 4,
                frames: 1,
            },
        )
        .unwrap();

        assert_eq!(
            u16_stack
                .z_project(ProjectionMethod::Max, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![20, 20, 4, 5, 203, 60010, 5, 65535])
        );
        assert_eq!(
            u16_stack
                .z_project(ProjectionMethod::Min, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![10, 10, 0, 1, 200, 60000, 5, 0])
        );
        assert_eq!(
            u16_stack
                .z_project(ProjectionMethod::Average, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray16(vec![14, 14, 2, 3, 202, 60004, 5, 32768])
        );
        assert_eq!(
            u16_stack
                .z_project(ProjectionMethod::Sum, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray32(vec![55.0, 55.0, 7.0, 12.0, 806.0, 240015.0, 20.0, 131070.0])
        );
        let u16_sd_stack = u16_stack.z_project(ProjectionMethod::StdDev, 0, 3).unwrap();
        let Samples::Gray32(u16_sd) = u16_sd_stack.plane(0, 0, 0).unwrap().samples() else {
            panic!("expected Gray32 for StdDev");
        };
        assert_f32_close(
            u16_sd,
            &[
                4.5, 4.3493295, 1.7078252, 1.8257419, 1.2909944, 4.5, 0.0, 37836.65,
            ],
            1e-2,
        );
        assert_eq!(
            u16_stack
                .z_project(ProjectionMethod::Median, 0, 3)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Gray32(vec![12.5, 12.5, 1.5, 3.0, 201.5, 60002.5, 5.0, 32767.5])
        );
    }

    #[test]
    fn z_project_czt_hyperstack_and_subrange_and_color_and_errors() {
        // czt 2x3x2 matching fiji-wave4-ref.json
        let values = [0u16, 1, 10, 11, 20, 21, 100, 101, 110, 111, 120, 121];
        let planes: Vec<Plane> = values
            .iter()
            .map(|&v| Plane::from_samples(4, 3, Samples::Gray16(vec![v; 12])).unwrap())
            .collect();
        let cal = Calibration {
            pixels_per_unit_x: (2, 1),
            pixels_per_unit_y: (2, 1),
            unit: "um".into(),
        };
        let mut czt = Stack::from_planes(
            planes,
            Axes {
                channels: 2,
                slices: 3,
                frames: 2,
            },
        )
        .unwrap();
        czt.spacing = Some(1.5);
        czt.unit = Some("um".into());
        czt.calibration = Some(cal.clone());

        for (method, expected) in [
            (ProjectionMethod::Max, [20.0f32, 21.0, 120.0, 121.0]),
            (ProjectionMethod::Min, [0.0, 1.0, 100.0, 101.0]),
            (ProjectionMethod::Average, [10.0, 11.0, 110.0, 111.0]),
            (ProjectionMethod::Sum, [30.0, 33.0, 330.0, 333.0]),
            (ProjectionMethod::StdDev, [10.0, 10.0, 10.0, 10.0]),
            (ProjectionMethod::Median, [10.0, 11.0, 110.0, 111.0]),
        ] {
            let proj = czt.z_project(method, 0, 2).unwrap();
            assert_eq!(
                proj.axes,
                Axes {
                    channels: 2,
                    slices: 1,
                    frames: 2,
                }
            );
            assert_eq!(proj.spacing, None);
            assert_eq!(proj.unit.as_deref(), Some("um"));
            assert_eq!(proj.calibration.as_ref(), Some(&cal));
            for (idx, &exp) in expected.iter().enumerate() {
                let c = idx % 2;
                let t = idx / 2;
                let plane = proj.plane(c, 0, t).unwrap();
                match plane.samples() {
                    Samples::Gray16(v) => assert!(v.iter().all(|&x| f32::from(x) == exp)),
                    Samples::Gray32(v) => assert!(v.iter().all(|&x| x == exp)),
                    other => panic!("unexpected sample type {other:?}"),
                }
            }
        }

        // Single-slice projection -> StdDev must be 0.0
        let single_sd = czt.z_project(ProjectionMethod::StdDev, 1, 1).unwrap();
        assert_eq!(
            single_sd.plane(0, 0, 0).unwrap().samples(),
            &Samples::Gray32(vec![0.0; 12])
        );

        // Invalid ranges
        assert!(czt.z_project(ProjectionMethod::Max, 2, 1).is_err());
        assert!(czt.z_project(ProjectionMethod::Max, 0, 3).is_err());

        // RGB8 / RGBA16 per-channel projection
        let rgb_stack = Stack::from_planes(
            vec![
                Plane::from_samples(1, 1, Samples::Rgb8(vec![10, 200, 0])).unwrap(),
                Plane::from_samples(1, 1, Samples::Rgb8(vec![20, 100, 5])).unwrap(),
            ],
            Axes {
                channels: 1,
                slices: 2,
                frames: 1,
            },
        )
        .unwrap();
        assert_eq!(
            rgb_stack
                .z_project(ProjectionMethod::Sum, 0, 1)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Rgb8(vec![30, 255, 5])
        );
        assert_eq!(
            rgb_stack
                .z_project(ProjectionMethod::Average, 0, 1)
                .unwrap()
                .plane(0, 0, 0)
                .unwrap()
                .samples(),
            &Samples::Rgb8(vec![15, 150, 3])
        );
    }

    #[test]
    fn z_project_parallel_is_bit_identical_to_serial_512x512() {
        let width = 512u32;
        let height = 512u32;
        let n = width as usize * height as usize;

        let make_f32_plane = |seed: usize| {
            let mut v: Vec<f32> = (0..n)
                .map(|i| ((i.wrapping_mul(31 + seed * 7) % 1009) as f32) - 250.0)
                .collect();
            v[3] = f32::NAN;
            v[4] = if seed == 0 { f32::NAN } else { 12.5 };
            Plane {
                width,
                height,
                samples: Samples::Gray32(v),
            }
        };
        let planes: Vec<Plane> = (0..4).map(make_f32_plane).collect();
        let stack = Stack::from_planes(
            planes.clone(),
            Axes {
                channels: 1,
                slices: 4,
                frames: 1,
            },
        )
        .unwrap();
        let slice_refs: Vec<&[f32]> = planes
            .iter()
            .map(|p| match p.samples() {
                Samples::Gray32(v) => v.as_slice(),
                _ => unreachable!(),
            })
            .collect();

        for method in [
            ProjectionMethod::Max,
            ProjectionMethod::Min,
            ProjectionMethod::Average,
            ProjectionMethod::Sum,
            ProjectionMethod::StdDev,
            ProjectionMethod::Median,
        ] {
            let proj = stack.z_project(method, 0, 3).unwrap();
            let Samples::Gray32(par) = proj.plane(0, 0, 0).unwrap().samples() else {
                unreachable!();
            };

            // Serial ground truth
            let mut serial = Vec::with_capacity(n);
            for i in 0..n {
                let vals = [
                    slice_refs[0][i],
                    slice_refs[1][i],
                    slice_refs[2][i],
                    slice_refs[3][i],
                ];
                let out = match method {
                    ProjectionMethod::Max => vals.into_iter().reduce(f32::max).unwrap(),
                    ProjectionMethod::Min => vals.into_iter().reduce(f32::min).unwrap(),
                    ProjectionMethod::Sum => vals.into_iter().map(f64::from).sum::<f64>() as f32,
                    ProjectionMethod::Average => {
                        (vals.into_iter().map(f64::from).sum::<f64>() / 4.0) as f32
                    }
                    ProjectionMethod::StdDev => {
                        welford_stddev(vals.into_iter().map(f64::from), 4) as f32
                    }
                    ProjectionMethod::Median => {
                        let mut s = vals;
                        s.sort_unstable_by(f32::total_cmp);
                        ((f64::from(s[1]) + f64::from(s[2])) * 0.5) as f32
                    }
                };
                serial.push(out);
            }

            for (idx, (a, b)) in par.iter().zip(&serial).enumerate() {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "method {method:?} mismatch at {idx}: {a} vs {b}"
                );
            }
        }
    }

    #[test]
    fn stack_duplicate_full_subrange_single_roi_and_errors() {
        let mut planes = Vec::with_capacity(12);
        for t in 0..2u16 {
            for z in 0..3u16 {
                for c in 0..2u16 {
                    let base = t * 1000 + z * 100 + c * 10;
                    let data: Vec<u16> = (0..12).map(|p| base + p as u16).collect();
                    planes.push(Plane::from_samples(4, 3, Samples::Gray16(data)).unwrap());
                }
            }
        }
        let cal = Calibration {
            pixels_per_unit_x: (4, 1),
            pixels_per_unit_y: (4, 1),
            unit: "um".into(),
        };
        let mut stack = Stack::from_planes(
            planes,
            Axes {
                channels: 2,
                slices: 3,
                frames: 2,
            },
        )
        .unwrap();
        stack.spacing = Some(3.0);
        stack.unit = Some("um".into());
        stack.display_range = Some((0, 2000));
        stack.calibration = Some(cal.clone());

        // Full duplicate
        let full = stack.duplicate(None, 0..=1, 0..=2, 0..=1).unwrap();
        assert_eq!(full.axes, stack.axes);
        assert_eq!(full.spacing, Some(3.0));
        assert_eq!(full.unit.as_deref(), Some("um"));
        assert_eq!(full.display_range, Some((0, 2000)));
        assert_eq!(full.calibration.as_ref(), Some(&cal));
        assert_eq!(full.planes(), stack.planes());

        // Sub-range with multiple slices preserves spacing
        let sub = stack.duplicate(None, 1..=1, 1..=2, 0..=1).unwrap();
        assert_eq!(
            sub.axes,
            Axes {
                channels: 1,
                slices: 2,
                frames: 2,
            }
        );
        assert_eq!(sub.spacing, Some(3.0));
        assert_eq!(sub.plane(0, 0, 0), stack.plane(1, 1, 0));
        assert_eq!(sub.plane(0, 1, 1), stack.plane(1, 2, 1));

        // Single-slice duplicate with ROI crop clears spacing and crops planes
        let roi = RectRoi {
            x0: 1,
            y0: 1,
            x1: 3,
            y1: 3,
        };
        let cropped = stack.duplicate(Some(roi), 0..=1, 1..=1, 1..=1).unwrap();
        assert_eq!(
            cropped.axes,
            Axes {
                channels: 2,
                slices: 1,
                frames: 1,
            }
        );
        assert_eq!(cropped.spacing, None);
        assert_eq!(cropped.display_range, Some((0, 2000)));
        // Original c=1, z=1, t=1 has base 1110; row 1 cols 1..3 => indices 5,6; row 2 cols 1..3 => indices 9,10
        assert_eq!(
            cropped.plane(1, 0, 0).unwrap(),
            &Plane::from_samples(2, 2, Samples::Gray16(vec![1115, 1116, 1119, 1120])).unwrap()
        );

        // Invalid ranges / ROI
        #[allow(clippy::reversed_empty_ranges)]
        let empty_range = 2..=1;
        assert!(stack.duplicate(None, empty_range, 0..=2, 0..=1).is_err());
        assert!(stack.duplicate(None, 0..=2, 0..=2, 0..=1).is_err());
        assert!(stack.duplicate(None, 0..=1, 0..=3, 0..=1).is_err());
        assert!(stack.duplicate(None, 0..=1, 0..=2, 0..=2).is_err());
        assert!(stack
            .duplicate(
                Some(RectRoi {
                    x0: 0,
                    y0: 0,
                    x1: 5,
                    y1: 2
                }),
                0..=0,
                0..=0,
                0..=0
            )
            .is_err());
    }
}
