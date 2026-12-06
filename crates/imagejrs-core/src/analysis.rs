use crate::{
    measure::{selection_bounds, selection_samples, statistics_intensity},
    Calibration, MeasurementError, Plane, Point, RectRoi, Samples, Selection, Stack,
};

const BINS: usize = 256;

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
