use crate::{ImageError, Plane};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

const HEADER_BYTES: u64 = 8;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_AXIS: u32 = 32_768;
const MAX_IFD_ENTRIES: u16 = 256;

const WIDTH: u16 = 256;
const HEIGHT: u16 = 257;
const BITS_PER_SAMPLE: u16 = 258;
const COMPRESSION: u16 = 259;
const PHOTOMETRIC: u16 = 262;
const STRIP_OFFSETS: u16 = 273;
const ORIENTATION: u16 = 274;
const SAMPLES_PER_PIXEL: u16 = 277;
const ROWS_PER_STRIP: u16 = 278;
const STRIP_BYTE_COUNTS: u16 = 279;
const PLANAR_CONFIGURATION: u16 = 284;
const SAMPLE_FORMAT: u16 = 339;

/// Open one classic TIFF plane of uncompressed grayscale u16 samples.
///
/// Both little-endian and big-endian byte orders are supported. The reader
/// checks the strip layout, IFD, metadata and limits before allocating pixels.
pub fn open_tiff(path: &Path) -> Result<Plane, ImageError> {
    let to_io_error = |source| ImageError::Io {
        path: path.to_path_buf(),
        source,
    };
    let require_regular = |metadata: fs::Metadata| {
        if metadata.is_file() {
            Ok(metadata)
        } else {
            Err(to_io_error(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular file",
            )))
        }
    };
    // Check the path before opening, since opening a named pipe can block.
    require_regular(fs::metadata(path).map_err(to_io_error)?)?;
    let file = File::open(path).map_err(to_io_error)?;
    let metadata = require_regular(file.metadata().map_err(to_io_error)?)?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(ImageError::ResourceLimit(format!(
            "encoded file exceeds {MAX_FILE_BYTES} bytes"
        )));
    }
    Tiff {
        file,
        len: metadata.len(),
        path,
    }
    .read_plane()
}

struct Tiff<'a> {
    file: File,
    len: u64,
    path: &'a Path,
}

impl Tiff<'_> {
    fn read_plane(&mut self) -> Result<Plane, ImageError> {
        let byte_order = self.read_byte_order()?;
        let (entries, directory) = self.read_directory(byte_order)?;
        let width = required(&entries, WIDTH)?.scalar(&[SHORT, LONG])?;
        let height = required(&entries, HEIGHT)?.scalar(&[SHORT, LONG])?;
        if width == 0 || height == 0 {
            return Err(corrupt("image dimensions must be nonzero"));
        }
        let pixel_count = u64::from(width) * u64::from(height);
        if width > MAX_AXIS || height > MAX_AXIS || pixel_count > MAX_PIXELS {
            return Err(ImageError::ResourceLimit(format!(
                "{width} × {height} exceeds the {MAX_AXIS}-pixel axis or {MAX_PIXELS}-pixel plane limit"
            )));
        }

        let rows_per_strip = scalar_or(&entries, ROWS_PER_STRIP, &[SHORT, LONG], u32::MAX)?;
        if rows_per_strip == 0 {
            return Err(corrupt("RowsPerStrip must be nonzero"));
        }
        validate_sample_layout(&entries)?;
        let strips = self.read_strip_ranges(&entries, directory, width, height, rows_per_strip)?;

        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(pixel_count as usize)
            .map_err(|_| ImageError::ResourceLimit("cannot allocate pixel buffer".into()))?;
        let mut buffer = [0u8; 16 * 1024];
        for strip in strips {
            self.seek(strip.start)?;
            let mut remaining = (strip.end - strip.start) as usize;
            while remaining > 0 {
                let length = remaining.min(buffer.len());
                self.read_exact(&mut buffer[..length], "strip samples")?;
                pixels.extend(
                    buffer[..length]
                        .chunks_exact(2)
                        .map(|sample| byte_order.u16([sample[0], sample[1]])),
                );
                remaining -= length;
            }
        }
        Ok(Plane {
            width,
            height,
            samples: crate::Samples::Gray16(pixels),
        })
    }

    fn read_byte_order(&mut self) -> Result<ByteOrder, ImageError> {
        let mut signature = [0; 4];
        let prefix_len = self.len.min(4) as usize;
        self.read_exact(&mut signature[..prefix_len], "TIFF signature")?;
        match &signature[..prefix_len] {
            [b'I', b'I', 42, 0] => Ok(ByteOrder::Little),
            [b'M', b'M', 0, 42] => Ok(ByteOrder::Big),
            [b'I', b'I', 43, 0] | [b'M', b'M', 0, 43] => Err(unsupported("BigTIFF")),
            [b'I', b'I', ..] | [b'M', b'M', ..] if prefix_len < 4 => {
                Err(corrupt("incomplete TIFF signature"))
            }
            _ => Err(ImageError::UnrecognizedFormat),
        }
    }

    fn read_directory(
        &mut self,
        byte_order: ByteOrder,
    ) -> Result<(Vec<Entry>, Range<u64>), ImageError> {
        let offset = u64::from(byte_order.u32(self.read_field("first IFD pointer")?));
        let count_range = self.ifd_count_range(offset)?;
        self.seek(offset)?;
        let count = byte_order.u16(self.read_field("IFD entry count")?);
        if count == 0 {
            return Err(corrupt("empty image directory"));
        }
        if count > MAX_IFD_ENTRIES {
            return Err(ImageError::ResourceLimit(format!(
                "more than {MAX_IFD_ENTRIES} IFD entries"
            )));
        }
        let directory = self.file_range(
            count_range.start,
            2 + 12 * u64::from(count) + 4,
            "image directory",
        )?;

        let mut entries = Vec::with_capacity(usize::from(count));
        let mut previous_tag = 0;
        for _ in 0..count {
            let entry = Entry::parse(byte_order, self.read_field("IFD entry")?);
            if entry.tag <= previous_tag {
                return Err(corrupt("IFD entries must have unique ascending tag IDs"));
            }
            previous_tag = entry.tag;
            entries.push(entry);
        }
        let next = u64::from(byte_order.u32(self.read_field("next IFD pointer")?));
        if next != 0 {
            let next_count_range = self.ifd_count_range(next)?;
            if next_count_range.start < directory.end && directory.start < next_count_range.end {
                return Err(corrupt("next IFD overlaps the first IFD"));
            }
            self.seek(next)?;
            let next_count = byte_order.u16(self.read_field("next IFD entry count")?);
            if next_count == 0 {
                return Err(corrupt("empty next image directory"));
            }
            let next_directory = self.file_range(
                next,
                2 + 12 * u64::from(next_count) + 4,
                "next image directory",
            )?;
            if next_directory.start < directory.end && directory.start < next_directory.end {
                return Err(corrupt("next IFD overlaps the first IFD"));
            }
            return Err(unsupported("multipage TIFF (additional IFD)"));
        }
        if let Some(entry) = entries.iter().find(|entry| !entry.is_supported_tag()) {
            return Err(unsupported(unsupported_tag(entry.tag)));
        }
        Ok((entries, directory))
    }

    fn read_strip_ranges(
        &mut self,
        entries: &[Entry],
        directory: Range<u64>,
        width: u32,
        height: u32,
        rows_per_strip: u32,
    ) -> Result<Vec<Range<u64>>, ImageError> {
        let strip_count = height.div_ceil(rows_per_strip);
        let offsets = required(entries, STRIP_OFFSETS)?;
        let counts = required(entries, STRIP_BYTE_COUNTS)?;
        let mut occupied = vec![0..HEADER_BYTES, directory];
        for field in [offsets, counts] {
            let bytes = field.array_bytes(strip_count)?;
            if bytes > 4 {
                let start = field.value_offset();
                if start % 2 != 0 {
                    return Err(corrupt("strip table offset must be word-aligned"));
                }
                occupied.push(self.file_range(start, bytes, "strip table")?);
            }
        }
        check_disjoint(&mut occupied)?;

        let offsets = self.read_strip_table(offsets)?;
        let counts = self.read_strip_table(counts)?;
        let mut strips = Vec::with_capacity(strip_count as usize);
        let mut rows_remaining = height;
        for (offset, count) in offsets.into_iter().zip(counts) {
            let rows = rows_remaining.min(rows_per_strip);
            let expected = u64::from(width) * u64::from(rows) * 2;
            if u64::from(count) != expected {
                return Err(corrupt(format!(
                    "strip byte count is {count}, expected {expected}"
                )));
            }
            let strip = self.file_range(u64::from(offset), expected, "strip samples")?;
            occupied.push(strip.clone());
            strips.push(strip);
            rows_remaining -= rows;
        }
        check_disjoint(&mut occupied)?;
        Ok(strips)
    }

    fn read_strip_table(&mut self, entry: &Entry) -> Result<Vec<u32>, ImageError> {
        let size = entry.element_size()?;
        let byte_len = entry.count as usize * size;
        let mut table = vec![0; byte_len];
        if byte_len <= 4 {
            table.copy_from_slice(&entry.value[..byte_len]);
        } else {
            self.seek(entry.value_offset())?;
            self.read_exact(&mut table, "strip table")?;
        }
        Ok(table
            .chunks_exact(size)
            .map(|bytes| entry.byte_order.unsigned(bytes))
            .collect())
    }

    fn ifd_count_range(&self, offset: u64) -> Result<Range<u64>, ImageError> {
        if offset < HEADER_BYTES || offset % 2 != 0 {
            return Err(corrupt("invalid IFD offset"));
        }
        self.file_range(offset, 2, "IFD entry count")
    }

    fn file_range(&self, start: u64, size: u64, label: &str) -> Result<Range<u64>, ImageError> {
        if start > self.len || size > self.len - start {
            return Err(corrupt(format!("{label} extends past end of file")));
        }
        Ok(start..start + size)
    }

    fn read_field<const N: usize>(&mut self, label: &str) -> Result<[u8; N], ImageError> {
        let mut bytes = [0; N];
        self.read_exact(&mut bytes, label)?;
        Ok(bytes)
    }

    fn read_exact(&mut self, bytes: &mut [u8], label: &str) -> Result<(), ImageError> {
        self.file.read_exact(bytes).map_err(|source| {
            if source.kind() == io::ErrorKind::UnexpectedEof {
                corrupt(format!("incomplete {label}"))
            } else {
                self.io_error(source)
            }
        })
    }

    fn seek(&mut self, offset: u64) -> Result<(), ImageError> {
        self.file
            .seek(SeekFrom::Start(offset))
            .map(|_| ())
            .map_err(|source| self.io_error(source))
    }

    fn io_error(&self, source: io::Error) -> ImageError {
        ImageError::Io {
            path: self.path.to_path_buf(),
            source,
        }
    }
}

#[derive(Clone, Copy)]
enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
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

    fn unsigned(self, bytes: &[u8]) -> u32 {
        match *bytes {
            [a, b] => u32::from(self.u16([a, b])),
            [a, b, c, d] => self.u32([a, b, c, d]),
            _ => unreachable!("SHORT and LONG are the only supported field types"),
        }
    }
}

struct Entry {
    byte_order: ByteOrder,
    tag: u16,
    kind: u16,
    count: u32,
    value: [u8; 4],
}

impl Entry {
    fn parse(byte_order: ByteOrder, entry: [u8; 12]) -> Self {
        let [a, b, c, d, e, f, g, h, i, j, k, l] = entry;
        Self {
            byte_order,
            tag: byte_order.u16([a, b]),
            kind: byte_order.u16([c, d]),
            count: byte_order.u32([e, f, g, h]),
            value: [i, j, k, l],
        }
    }

    fn is_supported_tag(&self) -> bool {
        matches!(
            self.tag,
            WIDTH
                | HEIGHT
                | BITS_PER_SAMPLE
                | COMPRESSION
                | PHOTOMETRIC
                | STRIP_OFFSETS
                | ORIENTATION
                | SAMPLES_PER_PIXEL
                | ROWS_PER_STRIP
                | STRIP_BYTE_COUNTS
                | PLANAR_CONFIGURATION
                | SAMPLE_FORMAT
        )
    }

    fn scalar(&self, types: &[u16]) -> Result<u32, ImageError> {
        if self.count != 1 || !types.contains(&self.kind) {
            return Err(corrupt(format!(
                "invalid type or count for tag {}",
                self.tag
            )));
        }
        Ok(self
            .byte_order
            .unsigned(&self.value[..self.element_size()?]))
    }

    fn value_offset(&self) -> u64 {
        u64::from(self.byte_order.u32(self.value))
    }

    fn array_bytes(&self, count: u32) -> Result<u64, ImageError> {
        if self.count != count {
            return Err(corrupt(format!(
                "tag {} has {} entries, expected {count}",
                self.tag, self.count
            )));
        }
        Ok(u64::from(count) * self.element_size()? as u64)
    }

    fn element_size(&self) -> Result<usize, ImageError> {
        match self.kind {
            SHORT => Ok(2),
            LONG => Ok(4),
            _ => Err(corrupt(format!(
                "invalid integer field type for tag {}",
                self.tag
            ))),
        }
    }
}

fn required(entries: &[Entry], tag: u16) -> Result<&Entry, ImageError> {
    entries
        .iter()
        .find(|entry| entry.tag == tag)
        .ok_or_else(|| corrupt(format!("required TIFF tag {tag} is missing")))
}

fn scalar_or(entries: &[Entry], tag: u16, types: &[u16], default: u32) -> Result<u32, ImageError> {
    entries
        .iter()
        .find(|entry| entry.tag == tag)
        .map_or(Ok(default), |entry| entry.scalar(types))
}

fn validate_sample_layout(entries: &[Entry]) -> Result<(), ImageError> {
    let samples = scalar_or(entries, SAMPLES_PER_PIXEL, &[SHORT], 1)?;
    if samples != 1 {
        return Err(unsupported(format!(
            "SamplesPerPixel={samples}, expected 1"
        )));
    }
    let photometric = required(entries, PHOTOMETRIC)?.scalar(&[SHORT])?;
    if photometric != 1 {
        return Err(unsupported(format!(
            "PhotometricInterpretation={photometric}, expected BlackIsZero"
        )));
    }
    for (tag, name, default, supported) in [
        (BITS_PER_SAMPLE, "BitsPerSample", 1, 16),
        (COMPRESSION, "Compression", 1, 1),
        (ORIENTATION, "Orientation", 1, 1),
        (PLANAR_CONFIGURATION, "PlanarConfiguration", 1, 1),
        (SAMPLE_FORMAT, "SampleFormat", 1, 1),
    ] {
        let value = scalar_or(entries, tag, &[SHORT], default)?;
        if value != supported {
            return Err(unsupported(format!("{name}={value}, expected {supported}")));
        }
    }
    Ok(())
}

fn check_disjoint(ranges: &mut [Range<u64>]) -> Result<(), ImageError> {
    ranges.sort_unstable_by_key(|range| range.start);
    if ranges.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Err(corrupt(
            "overlapping TIFF header, IFD, strip table or strip data",
        ));
    }
    Ok(())
}

fn unsupported_tag(tag: u16) -> String {
    match tag {
        254 | 255 | 330 => format!("subfile or SubIFD tag {tag}"),
        270 => "ImageDescription metadata (tag 270)".into(),
        282 | 283 | 286 | 287 | 296 => format!("spatial calibration metadata (tag {tag})"),
        322..=325 => format!("tiled image layout (tag {tag})"),
        _ => format!("tag {tag} is outside the reader profile"),
    }
}

fn corrupt(reason: impl Into<String>) -> ImageError {
    ImageError::Corrupt(reason.into())
}

fn unsupported(reason: impl Into<String>) -> ImageError {
    ImageError::Unsupported(reason.into())
}
