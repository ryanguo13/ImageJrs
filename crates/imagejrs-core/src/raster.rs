use crate::{
    stack::{open_tiff_stack_from_file, MAX_DECODED_BYTES, MAX_PLANES},
    ImageError, Plane, Stack,
};
use image::{
    codecs::gif::GifDecoder, AnimationDecoder, DynamicImage, ExtendedColorType, ImageDecoder,
    ImageEncoder, ImageFormat, ImageReader, Limits,
};
use std::{
    fmt,
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Samples {
    Gray8(Vec<u8>),
    Gray16(Vec<u16>),
    Gray32(Vec<f32>),
    Rgb8(Vec<u8>),
    Rgb16(Vec<u16>),
    Rgba8(Vec<u8>),
    Rgba16(Vec<u16>),
}

impl Samples {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Gray8(_) => "8-bit",
            Self::Gray16(_) => "16-bit",
            Self::Gray32(_) => "32-bit",
            Self::Rgb8(_) => "RGB",
            Self::Rgb16(_) => "RGB 16-bit",
            Self::Rgba8(_) => "RGBA",
            Self::Rgba16(_) => "RGBA 16-bit",
        }
    }

    pub fn pixel_type(&self) -> PixelType {
        match self {
            Self::Gray8(_) => PixelType::Gray8,
            Self::Gray16(_) => PixelType::Gray16,
            Self::Gray32(_) => PixelType::Gray32,
            Self::Rgb8(_) => PixelType::Rgb8,
            Self::Rgb16(_) => PixelType::Rgb16,
            Self::Rgba8(_) => PixelType::Rgba8,
            Self::Rgba16(_) => PixelType::Rgba16,
        }
    }

    pub fn at(&self, index: usize) -> Pixel {
        match self {
            Self::Gray8(values) => Pixel::Gray(u16::from(values[index])),
            Self::Gray16(values) => Pixel::Gray(values[index]),
            Self::Gray32(values) => Pixel::Float(values[index]),
            Self::Rgb8(values) => {
                let index = index * 3;
                Pixel::Rgb([values[index], values[index + 1], values[index + 2]])
            }
            Self::Rgb16(values) => {
                let index = index * 3;
                Pixel::Rgb16([values[index], values[index + 1], values[index + 2]])
            }
            Self::Rgba8(values) => {
                let index = index * 4;
                Pixel::Rgba8([
                    values[index],
                    values[index + 1],
                    values[index + 2],
                    values[index + 3],
                ])
            }
            Self::Rgba16(values) => {
                let index = index * 4;
                Pixel::Rgba16([
                    values[index],
                    values[index + 1],
                    values[index + 2],
                    values[index + 3],
                ])
            }
        }
    }

    pub(crate) fn bytes_per_pixel(&self) -> u64 {
        match self {
            Self::Gray8(_) => 1,
            Self::Gray16(_) => 2,
            Self::Gray32(_) => 4,
            Self::Rgb8(_) => 3,
            Self::Rgb16(_) => 6,
            Self::Rgba8(_) => 4,
            Self::Rgba16(_) => 8,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Pixel {
    Gray(u16),
    Float(f32),
    Rgb([u8; 3]),
    Rgb16([u16; 3]),
    Rgba8([u8; 4]),
    Rgba16([u16; 4]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelType {
    Gray8,
    Gray16,
    Gray32,
    Rgb8,
    Rgb16,
    Rgba8,
    Rgba16,
}

impl PixelType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gray8 => "8-bit",
            Self::Gray16 => "16-bit",
            Self::Gray32 => "32-bit",
            Self::Rgb8 => "RGB",
            Self::Rgb16 => "RGB 16-bit",
            Self::Rgba8 => "RGBA",
            Self::Rgba16 => "RGBA 16-bit",
        }
    }
}

impl fmt::Display for Pixel {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gray(value) => write!(out, "{value}"),
            Self::Float(value) => write!(out, "{value}"),
            Self::Rgb([r, g, b]) => write!(out, "({r}, {g}, {b})"),
            Self::Rgb16([r, g, b]) => write!(out, "({r}, {g}, {b})"),
            Self::Rgba8([r, g, b, a]) => write!(out, "({r}, {g}, {b}, {a})"),
            Self::Rgba16([r, g, b, a]) => write!(out, "({r}, {g}, {b}, {a})"),
        }
    }
}

impl Pixel {
    pub fn intensity(self) -> f64 {
        match self {
            Self::Gray(value) => f64::from(value),
            Self::Float(value) => f64::from(value),
            Self::Rgb([r, g, b]) => (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0,
            Self::Rgb16([r, g, b]) => (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0,
            Self::Rgba8([r, g, b, _]) => (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0,
            Self::Rgba16([r, g, b, _]) => (f64::from(r) + f64::from(g) + f64::from(b)) / 3.0,
        }
    }
}

pub(crate) fn checked_pixels(width: u32, height: u32) -> Result<usize, ImageError> {
    let count = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || width > 32_768 || height > 32_768 || count > 16 * 1024 * 1024 {
        return Err(ImageError::ResourceLimit(format!(
            "unsupported dimensions {width} × {height}"
        )));
    }
    Ok(count as usize)
}

/// Open an image based on its file signature. TIFF supports regular IFD stacks.
pub fn open_image(path: &Path) -> Result<Stack, ImageError> {
    let io_error = |source| ImageError::Io {
        path: path.to_owned(),
        source,
    };
    let meta = fs::metadata(path).map_err(io_error)?;
    if !meta.is_file() {
        return Err(ImageError::Unsupported(
            "expected a regular image file".into(),
        ));
    }
    let file_len = meta.len();
    let mut file = File::open(path).map_err(io_error)?;
    let mut magic = [0u8; 4];
    let mut read_len = 0;
    while read_len < magic.len() {
        let n = file.read(&mut magic[read_len..]).map_err(io_error)?;
        if n == 0 {
            break;
        }
        read_len += n;
    }
    if read_len == 4 && matches!(magic, [b'I', b'I', 42, 0] | [b'M', b'M', 0, 42]) {
        return open_tiff_stack_from_file(path, file, file_len, Some(magic));
    }
    file.seek(SeekFrom::Start(0)).map_err(io_error)?;
    let mut reader = ImageReader::new(BufReader::new(file));
    if let Ok(ext_format) = ImageFormat::from_path(path) {
        reader.set_format(ext_format);
    }
    let mut reader = reader.with_guessed_format().map_err(io_error)?;
    if reader.format() == Some(ImageFormat::Tiff) {
        let mut file = reader.into_inner().into_inner();
        file.seek(SeekFrom::Start(0)).map_err(io_error)?;
        return open_tiff_stack_from_file(path, file, file_len, None);
    }
    let format = reader.format().ok_or(ImageError::UnrecognizedFormat)?;
    if format == ImageFormat::Gif {
        let mut buf = reader.into_inner();
        buf.seek(SeekFrom::Start(0)).map_err(io_error)?;
        return open_gif_stack(buf);
    }
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Bmp
    ) {
        return Err(ImageError::Unsupported(format!("image format {format:?}")));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|error| ImageError::Corrupt(error.to_string()))?;
    let height = image.height();
    let width = image.width();
    checked_pixels(width, height)?;
    let samples = match image {
        DynamicImage::ImageLuma8(values) => Samples::Gray8(values.into_raw()),
        DynamicImage::ImageLuma16(values) => Samples::Gray16(values.into_raw()),
        DynamicImage::ImageRgb8(values) => Samples::Rgb8(values.into_raw()),
        DynamicImage::ImageRgba8(values) if values.pixels().all(|pixel| pixel.0[3] == 255) => {
            let mut colors = Vec::with_capacity(width as usize * height as usize * 3);
            for pixel in values.pixels() {
                colors.extend_from_slice(&pixel.0[..3]);
            }
            Samples::Rgb8(colors)
        }
        DynamicImage::ImageRgba8(values) => Samples::Rgba8(values.into_raw()),
        DynamicImage::ImageRgb16(values) => Samples::Rgb16(values.into_raw()),
        DynamicImage::ImageRgba16(values) => Samples::Rgba16(values.into_raw()),
        DynamicImage::ImageLumaA8(values) => Samples::Rgba8(expand_luma_alpha(&values.into_raw())),
        DynamicImage::ImageLumaA16(values) => {
            Samples::Rgba16(expand_luma_alpha(&values.into_raw()))
        }
        _ => {
            return Err(ImageError::Unsupported(
                "expected 8/16-bit RGB, RGBA, or grayscale pixels".into(),
            ))
        }
    };
    Ok(Stack::from_plane(Plane {
        width,
        height,
        samples,
    }))
}

fn expand_luma_alpha<T: Copy>(raw: &[T]) -> Vec<T> {
    let mut rgba = Vec::with_capacity(raw.len() * 2);
    for chunk in raw.chunks_exact(2) {
        let luma = chunk[0];
        let alpha = chunk[1];
        rgba.extend_from_slice(&[luma, luma, luma, alpha]);
    }
    rgba
}

fn gif_decode_error(error: image::ImageError) -> ImageError {
    match error {
        image::ImageError::Limits(limit) => ImageError::ResourceLimit(limit.to_string()),
        other => ImageError::Corrupt(other.to_string()),
    }
}

fn open_gif_stack(file: BufReader<File>) -> Result<Stack, ImageError> {
    let mut decoder = GifDecoder::new(file).map_err(gif_decode_error)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    limits.max_alloc = Some(64 * 1024 * 1024);
    decoder.set_limits(limits).map_err(gif_decode_error)?;

    let (width, height) = decoder.dimensions();
    let pixel_count = checked_pixels(width, height)?;

    let mut all_gray = true;
    let mut gray_frames: Vec<Vec<u8>> = Vec::new();
    let mut rgb_frames: Vec<Vec<u8>> = Vec::new();

    for frame in decoder.into_frames() {
        let frame_count = if all_gray {
            gray_frames.len()
        } else {
            rgb_frames.len()
        };
        if frame_count >= MAX_PLANES {
            return Err(ImageError::ResourceLimit(
                "decoded stack limit reached".into(),
            ));
        }
        let rgba = frame.map_err(gif_decode_error)?.into_buffer();
        if rgba.dimensions() != (width, height) {
            return Err(ImageError::Corrupt(
                "GIF frame dimensions do not match screen".into(),
            ));
        }

        let raw = rgba.as_raw();
        let mut frame_is_gray = all_gray;
        for pixel in raw.chunks_exact(4) {
            if !matches!(pixel[3], 0 | 255) {
                return Err(ImageError::Unsupported(
                    "expected opaque 8-bit RGB or grayscale pixels".into(),
                ));
            }
            if frame_is_gray {
                let rgb = if pixel[3] == 0 {
                    [0, 0, 0]
                } else {
                    [pixel[0], pixel[1], pixel[2]]
                };
                frame_is_gray = rgb[0] == rgb[1] && rgb[1] == rgb[2];
            }
        }

        if all_gray && frame_is_gray {
            let next_bytes = (gray_frames.len() as u64 + 1) * pixel_count as u64;
            if next_bytes > MAX_DECODED_BYTES {
                return Err(ImageError::ResourceLimit(
                    "decoded stack limit reached".into(),
                ));
            }
            let mut luma = Vec::with_capacity(pixel_count);
            for pixel in raw.chunks_exact(4) {
                luma.push(if pixel[3] == 0 { 0 } else { pixel[0] });
            }
            gray_frames.push(luma);
        } else {
            let next_count = if all_gray {
                gray_frames.len() as u64 + 1
            } else {
                rgb_frames.len() as u64 + 1
            };
            if next_count * (pixel_count as u64 * 3) > MAX_DECODED_BYTES {
                return Err(ImageError::ResourceLimit(
                    "decoded stack limit reached".into(),
                ));
            }
            if all_gray {
                all_gray = false;
                rgb_frames.reserve(gray_frames.len() + 1);
                for prev in gray_frames.drain(..) {
                    let mut rgb = Vec::with_capacity(pixel_count * 3);
                    for value in prev {
                        rgb.extend_from_slice(&[value, value, value]);
                    }
                    rgb_frames.push(rgb);
                }
            }
            let mut rgb = Vec::with_capacity(pixel_count * 3);
            for pixel in raw.chunks_exact(4) {
                if pixel[3] == 0 {
                    rgb.extend_from_slice(&[0, 0, 0]);
                } else {
                    rgb.extend_from_slice(&pixel[..3]);
                }
            }
            rgb_frames.push(rgb);
        }
    }

    let planes: Vec<Plane> = if all_gray {
        if gray_frames.is_empty() {
            return Err(ImageError::Corrupt("GIF contains no frames".into()));
        }
        gray_frames
            .into_iter()
            .map(|values| Plane {
                width,
                height,
                samples: Samples::Gray8(values),
            })
            .collect()
    } else {
        rgb_frames
            .into_iter()
            .map(|values| Plane {
                width,
                height,
                samples: Samples::Rgb8(values),
            })
            .collect()
    };
    Ok(Stack::from_frames(planes))
}

pub fn write_png(writer: impl Write, plane: &Plane) -> Result<(), ImageError> {
    let converted;
    let to_ne = |values: &[u16]| {
        values
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect::<Vec<_>>()
    };
    let (bytes, color) = match &plane.samples {
        Samples::Gray8(values) => (values.as_slice(), ExtendedColorType::L8),
        Samples::Gray16(values) => {
            converted = to_ne(values);
            (converted.as_slice(), ExtendedColorType::L16)
        }
        Samples::Rgb8(values) => (values.as_slice(), ExtendedColorType::Rgb8),
        Samples::Rgb16(values) => {
            converted = to_ne(values);
            (converted.as_slice(), ExtendedColorType::Rgb16)
        }
        Samples::Rgba8(values) => (values.as_slice(), ExtendedColorType::Rgba8),
        Samples::Rgba16(values) => {
            converted = to_ne(values);
            (converted.as_slice(), ExtendedColorType::Rgba16)
        }
        Samples::Gray32(_) => {
            return Err(ImageError::Unsupported(
                "PNG cannot store 32-bit float grayscale".into(),
            ))
        }
    };
    image::codecs::png::PngEncoder::new(writer)
        .write_image(bytes, plane.width, plane.height, color)
        .map_err(|error| ImageError::Corrupt(error.to_string()))
}
