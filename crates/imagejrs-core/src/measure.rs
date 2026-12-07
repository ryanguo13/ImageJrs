use crate::{line_pixels, selection::polyline_pixels, Pixel, Plane, Selection};
use std::{error::Error, fmt};

/// A rectangle of source pixels using half-open bounds on both axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RectRoi {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl RectRoi {
    pub fn width(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    pub fn height(self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    pub fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

/// A measurement of the supplied plane in its original intensity units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoiMeasurement {
    pub roi: RectRoi,
    pub count: u64,
    pub sum: u64,
    pub mean: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasurementError {
    /// The rectangle is empty, reversed, or extends beyond the source plane.
    InvalidParameter {
        roi: RectRoi,
        width: u32,
        height: u32,
    },
    /// The source intensity sum exceeds the u64 accumulator.
    SumOverflow {
        roi: RectRoi,
    },
    UnsupportedSamples,
    NoFiniteSamples,
}

impl fmt::Display for MeasurementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidParameter {
                roi: RectRoi { x0, y0, x1, y1 },
                width,
                height,
            } => write!(
                f,
                "ROI [{x0}, {x1}) × [{y0}, {y1}) must have positive extents and fit within the {width} × {height} source plane"
            ),
            Self::SumOverflow {
                roi: RectRoi { x0, y0, x1, y1 },
            } => write!(
                f,
                "Source intensity sum for ROI [{x0}, {x1}) × [{y0}, {y1}) exceeds u64"
            ),
            Self::UnsupportedSamples => write!(f, "This operation requires unsigned 16-bit source samples"),
            Self::NoFiniteSamples => write!(f, "The selection contains no finite samples"),
        }
    }
}

impl Error for MeasurementError {}

#[derive(Clone, Copy, Debug)]
pub struct IntensityMeasurement {
    pub roi: RectRoi,
    pub count: u64,
    pub sum: f64,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    pub std_dev: f64,
}

pub fn measure_intensity(
    plane: &Plane,
    roi: RectRoi,
) -> Result<IntensityMeasurement, MeasurementError> {
    measure_selection(plane, &Selection::Rectangle(roi))
}

pub fn measure_selection(
    plane: &Plane,
    selection: &Selection,
) -> Result<IntensityMeasurement, MeasurementError> {
    let roi = selection_bounds(plane, Some(selection))?;
    let mut count = 0u64;
    let mut sum = 0.0;
    let mut squares = 0.0;
    let mut mean = 0.0;
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for sample in selection_samples(plane, Some(selection), roi).map(statistics_intensity) {
        if sample.is_finite() {
            count += 1;
            sum += sample;
            min = min.min(sample);
            max = max.max(sample);
            let delta = sample - mean;
            mean += delta / count as f64;
            squares += delta * (sample - mean);
        }
    }
    if count == 0 {
        return Err(MeasurementError::NoFiniteSamples);
    }
    Ok(IntensityMeasurement {
        roi,
        count,
        sum,
        mean: sum / count as f64,
        min,
        max,
        std_dev: if count > 1 {
            (squares / (count - 1) as f64).sqrt()
        } else {
            0.0
        },
    })
}

pub(crate) fn selection_bounds(
    plane: &Plane,
    selection: Option<&Selection>,
) -> Result<RectRoi, MeasurementError> {
    let (width, height) = (plane.width(), plane.height());
    let roi = match selection {
        Some(selection) => selection
            .bounds()
            .ok_or(MeasurementError::NoFiniteSamples)?,
        None => RectRoi {
            x0: 0,
            y0: 0,
            x1: width,
            y1: height,
        },
    };
    if roi.x0 >= roi.x1 || roi.y0 >= roi.y1 || roi.x1 > width || roi.y1 > height {
        return Err(MeasurementError::InvalidParameter { roi, width, height });
    }
    Ok(roi)
}

pub(crate) fn selection_samples<'a>(
    plane: &'a Plane,
    selection: Option<&'a Selection>,
    roi: RectRoi,
) -> impl Iterator<Item = Pixel> + 'a {
    let straight = match selection {
        Some(Selection::Line([start, end])) => Some(line_pixels(*start, *end)),
        _ => None,
    };
    let poly = match selection {
        Some(Selection::Polyline(points) | Selection::Freeline(points)) => {
            Some(polyline_pixels(points))
        }
        _ => None,
    };
    let angle = match selection {
        Some(Selection::Angle([p0, p1, p2])) => {
            Some(line_pixels(*p1, *p0).chain(line_pixels(*p1, *p2).skip(1)))
        }
        _ => None,
    };
    let multipoint = match selection {
        Some(Selection::MultiPoint(points)) => Some(points.iter().copied()),
        _ => None,
    };
    let y_end = if straight.is_some() || poly.is_some() || angle.is_some() || multipoint.is_some() {
        roi.y0
    } else {
        roi.y1
    };
    let area = (roi.y0..y_end)
        .flat_map(move |y| (roi.x0..roi.x1).map(move |x| [x, y]))
        .filter(move |&[x, y]| selection.is_none_or(|selection| selection.contains(x, y)));
    straight
        .into_iter()
        .flatten()
        .chain(poly.into_iter().flatten())
        .chain(angle.into_iter().flatten())
        .chain(multipoint.into_iter().flatten())
        .chain(area)
        .map(move |[x, y]| plane.sample(x, y).expect("validated ROI bounds"))
}

pub(crate) fn statistics_intensity(sample: Pixel) -> f64 {
    match sample {
        Pixel::Rgb(_) | Pixel::Rgb16(_) | Pixel::Rgba8(_) | Pixel::Rgba16(_) => {
            sample.intensity().round()
        }
        _ => sample.intensity(),
    }
}

/// Measure a rectangle on a single source plane without changing its pixels.
///
/// The right and bottom bounds are exclusive. The entire rectangle must fit
/// inside the plane and have positive width and height.
/// The current plane limits keep both the count and intensity sum exactly
/// representable in `f64` before division.
pub fn measure_rect(plane: &Plane, roi: RectRoi) -> Result<RoiMeasurement, MeasurementError> {
    let RectRoi { x0, y0, x1, y1 } = roi;
    let (width, height) = (plane.width(), plane.height());
    if x0 >= x1 || y0 >= y1 || x1 > width || y1 > height {
        return Err(MeasurementError::InvalidParameter { roi, width, height });
    }

    let count = u64::from(x1 - x0) * u64::from(y1 - y0);
    let stride = width as usize;
    let pixels = plane.gray16().ok_or(MeasurementError::UnsupportedSamples)?;
    let mut sum = 0u64;
    for y in y0..y1 {
        let row_start = y as usize * stride;
        for &sample in &pixels[row_start + x0 as usize..row_start + x1 as usize] {
            sum = sum
                .checked_add(u64::from(sample))
                .ok_or(MeasurementError::SumOverflow { roi })?;
        }
    }

    Ok(RoiMeasurement {
        roi,
        count,
        sum,
        mean: sum as f64 / count as f64,
    })
}
