use crate::{
    measure::{selection_bounds, selection_samples, statistics_intensity},
    Calibration, ImageError, MeasurementError, Plane, Point, RectRoi, Samples, Selection, Stack,
};

const BINS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoThresholdMethod {
    Default,
    Otsu,
    Triangle,
}

/// Compute an automatic `(low, high)` dark-background threshold range matching ImageJ's `AutoThresholder`.
pub fn auto_threshold(
    plane: &Plane,
    method: AutoThresholdMethod,
    selection: Option<&Selection>,
) -> Result<(f64, f64), ImageError> {
    match plane.samples() {
        Samples::Gray8(_) | Samples::Rgb8(_) | Samples::Rgba8(_) => {
            let hist = histogram(plane, selection)
                .map_err(|err| ImageError::Unsupported(err.to_string()))?;
            let bin = threshold_bin(&hist.counts, method);
            let low = f64::from((bin + 1).min(BINS - 1) as u8);
            Ok((low, 255.0))
        }
        Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_) | Samples::Gray32(_) => {
            let roi = selection_bounds(plane, selection)
                .map_err(|err| ImageError::Unsupported(err.to_string()))?;
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for value in selection_samples(plane, selection, roi)
                .map(statistics_intensity)
                .filter(|value| value.is_finite())
            {
                min = min.min(value);
                max = max.max(value);
            }
            if min > max {
                return Err(ImageError::Unsupported(
                    MeasurementError::NoFiniteSamples.to_string(),
                ));
            }
            let mut counts = [0u64; BINS];
            let span = max - min;
            for value in selection_samples(plane, selection, roi)
                .map(statistics_intensity)
                .filter(|value| value.is_finite())
            {
                let bin = if span > 0.0 {
                    (((value - min) * 255.0 / span).round() as usize).min(BINS - 1)
                } else {
                    0
                };
                counts[bin] += 1;
            }
            let bin = threshold_bin(&counts, method);
            let raw_low = if span > 0.0 {
                min + ((bin + 1) as f64) * span / 255.0
            } else {
                min
            };
            if matches!(plane.samples(), Samples::Gray32(_)) {
                Ok((raw_low.min(max), max))
            } else {
                Ok((raw_low.round().clamp(0.0, 65535.0), 65535.0))
            }
        }
    }
}

fn threshold_bin(counts: &[u64; BINS], method: AutoThresholdMethod) -> usize {
    match method {
        AutoThresholdMethod::Default => default_isodata(counts),
        AutoThresholdMethod::Otsu => otsu_threshold(counts),
        AutoThresholdMethod::Triangle => triangle_threshold(counts),
    }
}

fn default_isodata(counts: &[u64; BINS]) -> usize {
    let mut data = *counts;
    let max_value = BINS - 1;
    data[0] = 0;
    data[max_value] = 0;
    let mut min_val = 0;
    while min_val < max_value && data[min_val] == 0 {
        min_val += 1;
    }
    let mut max_val = max_value;
    while max_val > min_val && data[max_val] == 0 {
        max_val -= 1;
    }
    if min_val >= max_val {
        return BINS / 2;
    }
    let mut moving = min_val;
    let mut result;
    loop {
        let (mut sum1, mut sum2, mut sum3, mut sum4) = (0.0, 0.0, 0.0, 0.0);
        for (i, &c) in data.iter().enumerate().take(moving + 1).skip(min_val) {
            sum1 += (i as f64) * (c as f64);
            sum2 += c as f64;
        }
        for (i, &c) in data.iter().enumerate().take(max_val + 1).skip(moving + 1) {
            sum3 += (i as f64) * (c as f64);
            sum4 += c as f64;
        }
        result = (sum1 / sum2 + sum3 / sum4) / 2.0;
        moving += 1;
        if (moving as f64 + 1.0) > result || moving >= max_val - 1 {
            break;
        }
    }
    (result + 0.5).floor() as usize
}

fn otsu_threshold(counts: &[u64; BINS]) -> usize {
    let total: u64 = counts.iter().sum();
    if total == 0 {
        return 0;
    }
    let total_f = total as f64;
    let mut cnh = [0.0_f64; BINS];
    let mut mean = [0.0_f64; BINS];
    cnh[0] = counts[0] as f64 / total_f;
    for ih in 1..BINS {
        let p = counts[ih] as f64 / total_f;
        cnh[ih] = cnh[ih - 1] + p;
        mean[ih] = mean[ih - 1] + (ih as f64) * p;
    }
    let total_mean = mean[BINS - 1];
    let mut threshold = 0;
    let mut max_bcv = 0.0;
    for ih in 0..BINS {
        let denom = cnh[ih] * (1.0 - cnh[ih]);
        let bcv = if denom > 1e-6 {
            let num = mean[ih] - cnh[ih] * total_mean;
            (num * num) / denom
        } else {
            0.0
        };
        if bcv > max_bcv {
            max_bcv = bcv;
            threshold = ih;
        }
    }
    threshold
}

fn triangle_threshold(counts: &[u64; BINS]) -> usize {
    let mut data = *counts;
    let mut min_i = 0usize;
    for (i, &c) in data.iter().enumerate() {
        if c > 0 {
            min_i = i;
            break;
        }
    }
    min_i = min_i.saturating_sub(1);
    let mut min2 = 0usize;
    for i in (1..BINS).rev() {
        if data[i] > 0 {
            min2 = i;
            break;
        }
    }
    if min2 < BINS - 1 {
        min2 += 1;
    }
    let mut dmax = 0u64;
    let mut max_i = 0usize;
    for (i, &c) in data.iter().enumerate() {
        if c > dmax {
            dmax = c;
            max_i = i;
        }
    }
    let mut inverted = false;
    if (max_i.saturating_sub(min_i)) < (min2.saturating_sub(max_i)) {
        inverted = true;
        data.reverse();
        min_i = BINS - 1 - min2;
        max_i = BINS - 1 - max_i;
    }
    if min_i == max_i {
        return min_i;
    }
    let mut nx = data[max_i] as f64;
    let mut ny = (min_i as f64) - (max_i as f64);
    let norm = nx.hypot(ny);
    nx /= norm;
    ny /= norm;
    let d = nx * (min_i as f64) + ny * (data[min_i] as f64);
    let mut split = min_i;
    let mut split_distance = 0.0;
    for (i, &c) in data.iter().enumerate().take(max_i + 1).skip(min_i + 1) {
        let new_distance = nx * (i as f64) + ny * (c as f64) - d;
        if new_distance > split_distance {
            split = i;
            split_distance = new_distance;
        }
    }
    let split = split.saturating_sub(1);
    if inverted {
        BINS - 1 - split
    } else {
        split
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    pub min: f64,
    pub max: f64,
    pub bin_size: f64,
    pub counts: [u64; BINS],
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomHistogram {
    pub min: f64,
    pub max: f64,
    pub bin_size: f64,
    pub counts: Vec<u64>,
}

/// Compute the default 256-bin ImageJ histogram for a plane or selection.
pub fn histogram(
    plane: &Plane,
    selection: Option<&Selection>,
) -> Result<Histogram, MeasurementError> {
    let custom = histogram_with(plane, selection, BINS, None)?;
    let counts: [u64; BINS] = custom
        .counts
        .try_into()
        .expect("fixed 256-bin histogram length");
    Ok(Histogram {
        min: custom.min,
        max: custom.max,
        bin_size: custom.bin_size,
        counts,
    })
}

/// Compute a histogram with custom bin count and optional explicit `(min, max)` range.
pub fn histogram_with(
    plane: &Plane,
    selection: Option<&Selection>,
    bins: usize,
    range: Option<(f64, f64)>,
) -> Result<CustomHistogram, MeasurementError> {
    let roi = selection_bounds(plane, selection)?;
    histogram_planes(
        std::slice::from_ref(plane),
        &[roi],
        selection,
        bins,
        range,
        false,
    )
}

/// Aggregate a histogram across all planes of a `Stack`.
pub fn histogram_stack(
    stack: &Stack,
    selection: Option<&Selection>,
    bins: usize,
    range: Option<(f64, f64)>,
) -> Result<CustomHistogram, MeasurementError> {
    let planes = stack.planes();
    let Some(first) = planes.first() else {
        return Err(MeasurementError::NoFiniteSamples);
    };
    let kind = first.samples().label();
    let mut rois = Vec::with_capacity(planes.len());
    for plane in planes {
        if plane.samples().label() != kind {
            return Err(MeasurementError::UnsupportedSamples);
        }
        rois.push(selection_bounds(plane, selection)?);
    }
    histogram_planes(planes, &rois, selection, bins, range, true)
}

fn histogram_planes(
    planes: &[Plane],
    rois: &[RectRoi],
    selection: Option<&Selection>,
    bins: usize,
    range: Option<(f64, f64)>,
    whole_stack: bool,
) -> Result<CustomHistogram, MeasurementError> {
    let first = &planes[0];
    let first_roi = rois[0];
    if bins == 0 {
        return Err(MeasurementError::InvalidParameter {
            roi: first_roi,
            width: first.width(),
            height: first.height(),
        });
    }
    if range.is_some_and(|(min, max)| !min.is_finite() || !max.is_finite() || min > max) {
        return Err(MeasurementError::InvalidParameter {
            roi: first_roi,
            width: first.width(),
            height: first.height(),
        });
    }

    let is_float = matches!(first.samples(), Samples::Gray32(_));
    let inclusive = if is_float { 0.0 } else { 1.0 };
    let (min, max) = if let Some((min, max)) = range {
        (min, max)
    } else if !whole_stack
        && bins == BINS
        && matches!(
            first.samples(),
            Samples::Gray8(_) | Samples::Rgb8(_) | Samples::Rgba8(_)
        )
    {
        (0.0, 255.0)
    } else {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for (plane, &roi) in planes.iter().zip(rois) {
            for value in selection_samples(plane, selection, roi)
                .map(statistics_intensity)
                .filter(|value| value.is_finite())
            {
                min = min.min(value);
                max = max.max(value);
            }
        }
        if min > max {
            return Err(MeasurementError::NoFiniteSamples);
        }
        (min, max)
    };
    let span = max - min + inclusive;
    let half_span = max * 0.5 - min * 0.5 + inclusive * 0.5;
    let bin_size = if span.is_finite() {
        span / bins as f64
    } else {
        (half_span / bins as f64) * 2.0
    };
    let index_span = if whole_stack { max - min } else { span };
    let index_half_span = if whole_stack {
        max * 0.5 - min * 0.5
    } else {
        half_span
    };
    let index_bin_size = if index_span.is_finite() {
        index_span / bins as f64
    } else {
        (index_half_span / bins as f64) * 2.0
    };

    let mut counts = vec![0u64; bins];
    let scale = if index_bin_size.is_finite() && index_bin_size > 0.0 {
        Some(index_bin_size.recip())
    } else {
        None
    };
    for (plane, &roi) in planes.iter().zip(rois) {
        for value in selection_samples(plane, selection, roi).map(statistics_intensity) {
            if value.is_finite() && value >= min && value <= max {
                let raw = match scale {
                    Some(scale) if (value - min).is_finite() && scale >= f64::MIN_POSITIVE => {
                        (value - min) * scale
                    }
                    Some(_) if (value - min).is_finite() => (value - min) / index_bin_size,
                    _ if index_bin_size > 0.0 => {
                        ((value * 0.5 - min * 0.5) / index_half_span) * bins as f64
                    }
                    _ => 0.0,
                };
                let index = (raw as usize).min(bins - 1);
                counts[index] += 1;
            }
        }
    }
    Ok(CustomHistogram {
        min,
        max,
        bin_size,
        counts,
    })
}

pub struct Profile {
    pub step: f64,
    pub values: Vec<f64>,
}

/// Average each column of a rectangle or sample a line ROI with bilinear interpolation.
pub fn profile(
    plane: &Plane,
    selection: &Selection,
    calibration: Option<&Calibration>,
) -> Result<Option<Profile>, MeasurementError> {
    let roi = selection_bounds(plane, Some(selection))?;
    let (sx, sy) = calibration.map_or((1.0, 1.0), Calibration::pixel_size);
    let sample = |x, y| {
        plane
            .sample(x, y)
            .expect("validated ROI bounds")
            .intensity() as f32 as f64
    };
    let bilinear = |x: f64, y: f64| {
        let left = (x.max(0.0) as u32).min(plane.width() - 1);
        let top = (y.max(0.0) as u32).min(plane.height() - 1);
        let right = (left + 1).min(plane.width() - 1);
        let bottom = (top + 1).min(plane.height() - 1);
        let fx = (x - f64::from(left)).max(0.0);
        let fy = (y - f64::from(top)).max(0.0);
        let top_value = sample(left, top) + fx * (sample(right, top) - sample(left, top));
        let bottom_value =
            sample(left, bottom) + fx * (sample(right, bottom) - sample(left, bottom));
        top_value + fy * (bottom_value - top_value)
    };
    match selection {
        Selection::Rectangle(_) => {
            let values = (roi.x0..roi.x1)
                .map(|x| {
                    let (sum, count) = (roi.y0..roi.y1)
                        .map(|y| sample(x, y))
                        .filter(|value| !value.is_nan())
                        .fold((0.0, 0), |(sum, count), value| (sum + value, count + 1));
                    sum / f64::from(count)
                })
                .collect();
            Ok(Some(Profile { step: sx, values }))
        }
        Selection::Line([[x0, y0], [x1, y1]]) => {
            let dx = f64::from(*x1) - f64::from(*x0);
            let dy = f64::from(*y1) - f64::from(*y0);
            let length = dx.hypot(dy);
            let count = length.round() as usize;
            let divisor = count.max(1) as f64;
            let step = if sx == sy || length == 0.0 {
                sx
            } else {
                (dx * sx).hypot(dy * sy) / length
            };
            let (mut x, mut y) = (f64::from(*x0), f64::from(*y0));
            let values = (0..=count)
                .map(|_| {
                    let value = bilinear(x, y);
                    x += dx / divisor;
                    y += dy / divisor;
                    value
                })
                .collect();
            Ok(Some(Profile { step, values }))
        }
        Selection::Polyline(points) | Selection::Freeline(points) if points.len() >= 2 => {
            Ok(Some(Profile {
                step: sx,
                values: irregular_profile(points, &bilinear),
            }))
        }
        Selection::Angle(points) => {
            let mut path: Vec<Point> = Vec::with_capacity(3);
            for &pt in points {
                if path.last() != Some(&pt) {
                    path.push(pt);
                }
            }
            if path.len() >= 2 {
                Ok(Some(Profile {
                    step: sx,
                    values: irregular_profile(&path, &bilinear),
                }))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

/// Match ImageJ1's `ProfilePlot.getIrregularProfile` 0.01-px marching and 1-px distance threshold.
fn irregular_profile(points: &[Point], sample: &impl Fn(f64, f64) -> f64) -> Vec<f64> {
    const INC: f64 = 0.01;
    let n = points.len();
    let mut x0 = 0.0_f64;
    let mut y0 = 0.0_f64;
    let mut x2 = f64::from(points[0][0]);
    let mut y2 = f64::from(points[0][1]);
    let mut values = Vec::new();
    for &[px, py] in &points[1..] {
        let x1 = x2;
        let y1 = y2;
        let mut x = x1;
        let mut y = y1;
        x2 = f64::from(px);
        y2 = f64::from(py);
        let dx = x2 - x1;
        let dy = y2 - y1;
        let length = (dx * dx + dy * dy).sqrt();
        if length == 0.0 {
            continue;
        }
        let xinc = dx * INC / length;
        let yinc = dy * INC / length;
        let mut n2 = (length / INC) as i32;
        if n == 2 {
            n2 += 1;
        }
        loop {
            let distance = ((x - x0) * (x - x0) + (y - y0) * (y - y0)).sqrt();
            if distance >= 1.0 - INC / 2.0 {
                values.push(sample(x, y));
                x0 = x;
                y0 = y;
            }
            x += xinc;
            y += yinc;
            n2 -= 1;
            if n2 <= 0 {
                break;
            }
        }
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{open_image, Operation};
    use std::path::PathBuf;

    fn repo_path(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(rel)
    }

    #[test]
    fn auto_threshold_matches_fiji_reference_8bit_and_16bit() {
        // 1. Synthetic bimodal_u8 from fiji-wave4-ref.json
        let bimodal = Plane::from_samples(
            8,
            4,
            Samples::Gray8(vec![
                20, 20, 21, 22, 22, 23, 24, 24, 25, 25, 26, 27, 27, 28, 29, 30, 200, 200, 201, 202,
                202, 203, 204, 204, 205, 205, 206, 207, 207, 208, 209, 210,
            ]),
        )
        .unwrap();
        assert_eq!(
            auto_threshold(&bimodal, AutoThresholdMethod::Default, None).unwrap(),
            (116.0, 255.0)
        );
        assert_eq!(
            auto_threshold(&bimodal, AutoThresholdMethod::Otsu, None).unwrap(),
            (31.0, 255.0)
        );
        assert_eq!(
            auto_threshold(&bimodal, AutoThresholdMethod::Triangle, None).unwrap(),
            (33.0, 255.0)
        );
        let (bimodal_low, bimodal_high) =
            auto_threshold(&bimodal, AutoThresholdMethod::Default, None).unwrap();
        let bimodal_masked = bimodal
            .process(
                Operation::Mask {
                    low: bimodal_low,
                    high: bimodal_high,
                },
                None,
            )
            .unwrap();
        assert_eq!(
            bimodal_masked.intensities().filter(|&v| v == 255.0).count(),
            16
        );

        // 2. gray8.tif (optional local Fiji fixture)
        let gray8_path = repo_path("target/fiji-r2/fixtures/gray8.tif");
        if gray8_path.is_file() {
            let gray8 = open_image(&gray8_path).unwrap().planes()[0].clone();
            assert_eq!(
                auto_threshold(&gray8, AutoThresholdMethod::Default, None).unwrap(),
                (52.0, 255.0)
            );
            assert_eq!(
                auto_threshold(&gray8, AutoThresholdMethod::Otsu, None).unwrap(),
                (65.0, 255.0)
            );
            assert_eq!(
                auto_threshold(&gray8, AutoThresholdMethod::Triangle, None).unwrap(),
                (8.0, 255.0)
            );
        }

        // 3. two-particles.tif (16-bit, optional local Fiji fixture)
        let two_particles_path = repo_path("target/fiji-r2/fixtures/two-particles.tif");
        if two_particles_path.is_file() {
            let two_particles = open_image(&two_particles_path).unwrap().planes()[0].clone();
            assert_eq!(
                auto_threshold(&two_particles, AutoThresholdMethod::Default, None).unwrap(),
                (106.0, 65535.0)
            );
            assert_eq!(
                auto_threshold(&two_particles, AutoThresholdMethod::Otsu, None).unwrap(),
                (1.0, 65535.0)
            );
            assert_eq!(
                auto_threshold(&two_particles, AutoThresholdMethod::Triangle, None).unwrap(),
                (2.0, 65535.0)
            );

            // Verify Mask integration isolates the two particles (236 foreground pixels).
            let (low, high) =
                auto_threshold(&two_particles, AutoThresholdMethod::Default, None).unwrap();
            let masked = two_particles
                .process(Operation::Mask { low, high }, None)
                .unwrap();
            let fg_count = masked.intensities().filter(|&v| v == 255.0).count();
            assert_eq!(fg_count, 236);
        }

        // 4. calibration-slide-16bit.tif (committed testdata fixture)
        let cal_slide = open_image(&repo_path("testdata/calibration-slide-16bit.tif"))
            .unwrap()
            .planes()[0]
            .clone();
        assert_eq!(
            auto_threshold(&cal_slide, AutoThresholdMethod::Default, None).unwrap(),
            (26728.0, 65535.0)
        );
        assert_eq!(
            auto_threshold(&cal_slide, AutoThresholdMethod::Otsu, None).unwrap(),
            (16705.0, 65535.0)
        );
        assert_eq!(
            auto_threshold(&cal_slide, AutoThresholdMethod::Triangle, None).unwrap(),
            (1028.0, 65535.0)
        );

        // 5. t1-layer-65.tif (optional local Fiji fixture)
        let t1_65_path = repo_path("target/fiji-r2/fixtures/t1-layer-65.tif");
        if t1_65_path.is_file() {
            let t1_65 = open_image(&t1_65_path).unwrap().planes()[0].clone();
            assert_eq!(
                auto_threshold(&t1_65, AutoThresholdMethod::Default, None).unwrap(),
                (184.0, 65535.0)
            );
            assert_eq!(
                auto_threshold(&t1_65, AutoThresholdMethod::Otsu, None).unwrap(),
                (131.0, 65535.0)
            );
            assert_eq!(
                auto_threshold(&t1_65, AutoThresholdMethod::Triangle, None).unwrap(),
                (8.0, 65535.0)
            );
        }
    }

    #[test]
    fn auto_threshold_handles_float32_and_selections() {
        let f32_plane = Plane::from_samples(
            4,
            2,
            Samples::Gray32(vec![
                10.0,
                10.0,
                11.0,
                12.0,
                100.0,
                110.0,
                f32::NAN,
                f32::INFINITY,
            ]),
        )
        .unwrap();
        let (low, high) = auto_threshold(&f32_plane, AutoThresholdMethod::Otsu, None).unwrap();
        assert!((low - (10.0 + 6.0 * 100.0 / 255.0)).abs() < 1e-12);
        assert_eq!(high, 110.0);

        let all_nonfinite =
            Plane::from_samples(2, 1, Samples::Gray32(vec![f32::NAN, f32::INFINITY])).unwrap();
        assert!(auto_threshold(&all_nonfinite, AutoThresholdMethod::Otsu, None).is_err());

        let roi = Selection::Rectangle(RectRoi {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        });
        let (roi_low, roi_high) =
            auto_threshold(&f32_plane, AutoThresholdMethod::Otsu, Some(&roi)).unwrap();
        assert_eq!((roi_low, roi_high), (10.0, 10.0));
    }
}
