//! Typed source planes, TIFF reading, and source-intensity measurements.

#![forbid(unsafe_code)]

mod analysis;
pub mod analysis_ext;
mod color;
pub mod fft;
pub mod filters_ext;
pub mod formats;
pub mod geometry;
mod measure;
mod processing;
mod raster;
mod selection;
mod stack;
mod tiff;

use std::{error::Error, fmt, io, path::PathBuf};

pub use analysis::{
    auto_threshold, histogram, histogram_stack, histogram_with, profile, AutoThresholdMethod,
    CustomHistogram, Histogram, Profile,
};
pub use analysis_ext::*;
pub use color::{arrange_channels, merge_channels, merge_to_rgb, rgb_to_composite, split_channels};
pub use fft::*;
pub use filters_ext::*;
pub use formats::*;
pub use geometry::*;
pub use measure::{
    measure_intensity, measure_rect, measure_selection, IntensityMeasurement, MeasurementError,
    RectRoi, RoiMeasurement,
};
pub use processing::{DetailedParticle, Operation, Particle, ParticleOptions, ParticleOutput};
pub use raster::{open_image, write_png, Pixel, PixelType, Samples};
pub use selection::{line_pixels, Point, Selection};
pub use stack::{
    open_u16_stack, project_u16_tiff, write_tiff, write_tiff_stack, Axes, Calibration,
    ProjectionMethod, Stack,
};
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

    pub fn pixel_type(&self) -> PixelType {
        self.samples.pixel_type()
    }

    pub fn sample(&self, x: u32, y: u32) -> Option<Pixel> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = y as usize * self.width as usize + x as usize;
        Some(self.samples.at(offset))
    }

    pub fn from_samples(width: u32, height: u32, samples: Samples) -> Result<Self, ImageError> {
        let count = raster::checked_pixels(width, height)?;
        let expected_len = match &samples {
            Samples::Gray8(_) | Samples::Gray16(_) | Samples::Gray32(_) => count,
            Samples::Rgb8(_) | Samples::Rgb16(_) => count * 3,
            Samples::Rgba8(_) | Samples::Rgba16(_) => count * 4,
        };
        let actual_len = match &samples {
            Samples::Gray8(v) | Samples::Rgb8(v) | Samples::Rgba8(v) => v.len(),
            Samples::Gray16(v) | Samples::Rgb16(v) | Samples::Rgba16(v) => v.len(),
            Samples::Gray32(v) => v.len(),
        };
        if actual_len != expected_len {
            return Err(ImageError::Corrupt(
                "sample buffer length does not match plane dimensions".into(),
            ));
        }
        Ok(Self {
            width,
            height,
            samples,
        })
    }

    pub fn blank(width: u32, height: u32, kind: PixelType, value: u16) -> Result<Self, ImageError> {
        let count = raster::checked_pixels(width, height)?;
        let samples = match kind {
            PixelType::Gray8 => Samples::Gray8(vec![value.min(255) as u8; count]),
            PixelType::Gray16 => Samples::Gray16(vec![value; count]),
            PixelType::Gray32 => Samples::Gray32(vec![f32::from(value); count]),
            PixelType::Rgb8 => Samples::Rgb8(vec![value.min(255) as u8; count * 3]),
            PixelType::Rgb16 => Samples::Rgb16(vec![value; count * 3]),
            PixelType::Rgba8 => {
                let v = value.min(255) as u8;
                let mut rgba = Vec::with_capacity(count * 4);
                for _ in 0..count {
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
                Samples::Rgba8(rgba)
            }
            PixelType::Rgba16 => {
                let mut rgba = Vec::with_capacity(count * 4);
                for _ in 0..count {
                    rgba.extend_from_slice(&[value, value, value, 65535]);
                }
                Samples::Rgba16(rgba)
            }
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
