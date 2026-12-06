//! Typed source planes, TIFF reading, and source-intensity measurements.

#![forbid(unsafe_code)]

mod analysis;
mod measure;
mod processing;
mod raster;
mod selection;
mod stack;
mod tiff;

use std::{error::Error, fmt, io, path::PathBuf};

pub use analysis::{
    histogram, histogram_stack, histogram_with, profile, CustomHistogram, Histogram, Profile,
};
pub use measure::{
    measure_intensity, measure_rect, measure_selection, IntensityMeasurement, MeasurementError,
    RectRoi, RoiMeasurement,
};
pub use processing::{Operation, Particle};
pub use raster::{open_image, write_png, Pixel, PixelType, Samples};
pub use selection::{line_pixels, Point, Selection};
pub use stack::{open_u16_stack, project_u16_tiff, write_tiff, Axes, Calibration, Stack};
pub use tiff::open_tiff;

/// A typed plane on an X/Y grid.
///
/// Pixels are in row-major order with X increasing to the right and Y increasing
/// down. Physical spacing is tracked by the containing stack.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    width: u32,
    height: u32,
    samples: Samples,
}

impl Plane {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u16] {
        self.gray16()
            .expect("legacy TIFF reader returns unsigned 16-bit samples")
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<u16> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.gray16()
            .map(|pixels| pixels[y as usize * self.width as usize + x as usize])
    }

    pub fn gray16(&self) -> Option<&[u16]> {
        match &self.samples {
            Samples::Gray16(pixels) => Some(pixels),
            _ => None,
        }
    }

    pub fn samples(&self) -> &Samples {
        &self.samples
    }

    pub fn sample(&self, x: u32, y: u32) -> Option<Pixel> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = y as usize * self.width as usize + x as usize;
        Some(self.samples.at(offset))
    }

    pub fn blank(width: u32, height: u32, kind: PixelType, value: u16) -> Result<Self, ImageError> {
        let count = raster::checked_pixels(width, height)?;
        let samples = match kind {
            PixelType::Gray8 => Samples::Gray8(vec![value.min(255) as u8; count]),
            PixelType::Gray16 => Samples::Gray16(vec![value; count]),
            PixelType::Gray32 => Samples::Gray32(vec![f32::from(value); count]),
            PixelType::Rgb8 => Samples::Rgb8(vec![value.min(255) as u8; count * 3]),
        };
        Ok(Self {
            width,
            height,
            samples,
        })
    }

    /// Physical spacing (X, Y) is unknown for this profile.
    pub fn physical_spacing(&self) -> Option<[f64; 2]> {
        None
    }
}

#[derive(Debug)]
pub enum ImageError {
    Io { path: PathBuf, source: io::Error },
    UnrecognizedFormat,
    Corrupt(String),
    Unsupported(String),
    ResourceLimit(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "Cannot read {}: {source}", path.display()),
            Self::UnrecognizedFormat => write!(f, "Unrecognized TIFF signature"),
            Self::Corrupt(reason) => write!(f, "Corrupt TIFF: {reason}"),
            Self::Unsupported(reason) => write!(f, "Unsupported TIFF: {reason}"),
            Self::ResourceLimit(reason) => write!(f, "TIFF resource limit: {reason}"),
        }
    }
}

impl Error for ImageError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
