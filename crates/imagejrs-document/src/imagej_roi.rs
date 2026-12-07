use imagejrs_core::{Point, RectRoi, Selection};
use std::{
    io::{self, Read, Write},
    path::Path,
};

const HEADER: usize = 64;
const MAX_ENTRY: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ImagejRoi {
    pub name: String,
    pub selection: Selection,
    /// Zero indicates an unspecified C/Z/T position.
    pub position: [u32; 3],
}

pub fn read_rois(path: &Path) -> io::Result<Vec<ImagejRoi>> {
    let file = std::fs::File::open(path)?;
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        let mut zip = zip::ZipArchive::new(file).map_err(io::Error::other)?;
        if zip.len() > 4096 {
            return Err(invalid("too many ROI entries"));
        }
        let mut rois = Vec::new();
        let mut total_bytes = 0u64;
        for index in 0..zip.len() {
            let entry = zip.by_index(index).map_err(io::Error::other)?;
            if !entry.is_file() || !entry.name().to_ascii_lowercase().ends_with(".roi") {
                continue;
            }
            let name = entry.name().to_owned();
            let data = read_bounded(entry)?;
            total_bytes += data.len() as u64;
            if total_bytes > 32 * 1024 * 1024 {
                return Err(invalid("ROI archive expansion limit reached"));
            }
            rois.push(decode(&data, &name)?);
        }
        Ok(rois)
    } else {
        Ok(vec![decode(
            &read_bounded(file)?,
            &path.file_name().unwrap_or_default().to_string_lossy(),
        )?])
    }
}

pub fn write_rois(path: &Path, rois: &[ImagejRoi]) -> Result<(), crate::DocumentError> {
    let archive = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    crate::output::replace_protecting(path, [], |file| {
        if archive {
            let mut zip = zip::ZipWriter::new(file);
            for (index, roi) in rois.iter().enumerate() {
                // Use the header to retain the original name, independently of archive entry names.
                zip.start_file(
                    format!("{:04}.roi", index + 1),
                    zip::write::SimpleFileOptions::default(),
                )
                .map_err(io::Error::other)?;
                zip.write_all(&encode(roi)?)?;
            }
            zip.finish().map_err(io::Error::other)?;
        } else {
            let [roi] = rois else {
                return Err(invalid("a .roi file stores one selection"));
            };
            file.write_all(&encode(roi)?)?;
        }
        Ok(())
    })
}

fn read_bounded(input: impl Read) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    input.take(MAX_ENTRY + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_ENTRY {
        return Err(invalid("ROI file exceeds the size limit"));
    }
    Ok(data)
}

fn decode(bytes: &[u8], fallback: &str) -> io::Result<ImagejRoi> {
    if bytes.len() < HEADER || &bytes[..4] != b"Iout" || short(bytes, 4)? < 217 {
        return Err(invalid("invalid ImageJ ROI header"));
    }
    let options = short(bytes, 50)?;
    let kind = bytes[6];
    if word(bytes, 36)? != 0 || short(bytes, 48)? != 0 || options & 1 != 0 || short(bytes, 54)? != 0
    {
        return Err(invalid(
            "unsupported composite, subtype, rounded or spline ROI",
        ));
    }
    let origin = [u32::from(short(bytes, 10)?), u32::from(short(bytes, 8)?)];
    let bounds = RectRoi {
        x0: origin[0],
        y0: origin[1],
        x1: u32::from(short(bytes, 14)?),
        y1: u32::from(short(bytes, 12)?),
    };
    let count = usize::from(short(bytes, 16)?);
    let coords = |min_vertices| {
        if options & 128 != 0 {
            return Err(invalid(
                "subpixel polygon coordinates require explicit conversion",
            ));
        }
        if count < min_vertices {
            return Err(invalid(if min_vertices == 3 {
                "polygon needs three vertices"
            } else {
                "polyline needs two vertices"
            }));
        }
        (0..count)
            .map(|index| point(bytes, origin, count, index))
            .collect::<io::Result<Vec<_>>>()
    };
    let selection = match kind {
        0 => Selection::Polygon(coords(3)?),
        1 | 2 => {
            if options & 128 != 0 || bounds.x0 >= bounds.x1 || bounds.y0 >= bounds.y1 {
                return Err(invalid("expected a positive integer rectangle or ellipse"));
            }
            if kind == 1 {
                Selection::Rectangle(bounds)
            } else {
                Selection::Ellipse(bounds)
            }
        }
        3 => Selection::Line([
            [float_coordinate(bytes, 18)?, float_coordinate(bytes, 22)?],
            [float_coordinate(bytes, 26)?, float_coordinate(bytes, 30)?],
        ]),
        4 => Selection::Freeline(coords(2)?),
        5 => Selection::Polyline(coords(2)?),
        7 => Selection::Freehand(coords(3)?),
        9 => {
            if count != 3 {
                return Err(invalid("angle ROI needs three coordinates"));
            }
            let pts = coords(3)?;
            Selection::Angle([pts[0], pts[1], pts[2]])
        }
        10 => {
            if count == 0 {
                return Err(invalid("point ROI needs at least one coordinate"));
            }
            let pts = if options & 128 == 0 {
                (0..count)
                    .map(|index| point(bytes, origin, count, index))
                    .collect::<io::Result<Vec<_>>>()?
            } else {
                (0..count)
                    .map(|index| {
                        Ok([
                            float_coordinate(bytes, 64 + count * 4 + index * 4)?,
                            float_coordinate(bytes, 64 + count * 8 + index * 4)?,
                        ])
                    })
                    .collect::<io::Result<Vec<_>>>()?
            };
            if pts.len() == 1 {
                Selection::Point(pts[0])
            } else {
                Selection::MultiPoint(pts)
            }
        }
        _ => return Err(invalid("unsupported ImageJ ROI type")),
    };
    let mut position = [0, word(bytes, 56)?, 0];
    let mut name = Path::new(fallback)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let header2 = word(bytes, 60)? as usize;
    if header2 > 0 {
        let header_position = [
            word(bytes, header2 + 4)?,
            word(bytes, header2 + 8)?,
            word(bytes, header2 + 12)?,
        ];
        if header_position != [0; 3] {
            position = header_position;
        }
        let offset = word(bytes, header2 + 16)? as usize;
        let count = word(bytes, header2 + 20)? as usize;
        if count > 0 && count <= 4096 {
            let utf16 = (0..count)
                .map(|index| short(bytes, offset + 2 * index))
                .collect::<io::Result<Vec<_>>>()?;
            name = String::from_utf16(&utf16).map_err(io::Error::other)?;
        }
    }
    if selection
        .bounds()
        .is_none_or(|roi| roi.x1 > 32_768 || roi.y1 > 32_768)
    {
        return Err(invalid("ROI coordinates exceed the supported range"));
    }
    Ok(ImagejRoi {
        name,
        selection,
        position,
    })
}

fn encode(roi: &ImagejRoi) -> io::Result<Vec<u8>> {
    let bounds = roi
        .selection
        .bounds()
        .ok_or_else(|| invalid("empty or invalid ROI"))?;
    if bounds.x1 > 32767 || bounds.y1 > 32767 {
        return Err(invalid("ROI exceeds signed short coordinate range"));
    }
    let (kind, points): (u8, &[Point]) = match &roi.selection {
        Selection::Rectangle(_) => (1, &[]),
        Selection::Ellipse(_) => (2, &[]),
        Selection::Polygon(points) => {
            if points.len() < 3 {
                return Err(invalid("polygon needs three vertices"));
            }
            (0, points)
        }
        Selection::Freehand(points) => {
            if points.len() < 3 {
                return Err(invalid("polygon needs three vertices"));
            }
            (7, points)
        }
        Selection::Line(_) => (3, &[]),
        Selection::Polyline(points) => {
            if points.len() < 2 {
                return Err(invalid("polyline needs two vertices"));
            }
            (5, points)
        }
        Selection::Freeline(points) => {
            if points.len() < 2 {
                return Err(invalid("polyline needs two vertices"));
            }
            (4, points)
        }
        Selection::Point(point) => (10, std::slice::from_ref(point)),
        Selection::Angle(points) => (9, points.as_slice()),
        Selection::MultiPoint(points) => {
            if points.is_empty() {
                return Err(invalid("multipoint ROI needs at least one point"));
            }
            (10, points.as_slice())
        }
        Selection::Mask { .. } => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "mask selections cannot be serialized as ImageJ ROI files",
            ));
        }
    };
    let count = u16::try_from(points.len()).map_err(|_| invalid("ROI has too many vertices"))?;
    let name: Vec<_> = roi.name.encode_utf16().collect();
    if name.len() > 4096 {
        return Err(invalid("ROI name is too long"));
    }
    let header2 = HEADER + points.len() * 4;
    let name_offset = header2 + HEADER;
    let mut bytes = vec![0; name_offset + name.len() * 2];
    bytes[..4].copy_from_slice(b"Iout");
    bytes[6] = kind;
    for (offset, value) in [
        (4, 228),
        (8, bounds.y0 as u16),
        (10, bounds.x0 as u16),
        (12, bounds.y1 as u16),
        (14, bounds.x1 as u16),
        (16, count),
    ] {
        bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }
    if let Selection::Line([[x1, y1], [x2, y2]]) = roi.selection {
        for (offset, value) in [(18, x1), (22, y1), (26, x2), (30, y2)] {
            bytes[offset..offset + 4].copy_from_slice(&(value as f32).to_be_bytes());
        }
    }
    for (offset, value) in [
        (56, roi.position[1]),
        (60, header2 as u32),
        (header2 + 4, roi.position[0]),
        (header2 + 8, roi.position[1]),
        (header2 + 12, roi.position[2]),
        (header2 + 16, name_offset as u32),
        (header2 + 20, name.len() as u32),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    for (index, &[x, y]) in points.iter().enumerate() {
        let offsets = [64 + index * 2, 64 + points.len() * 2 + index * 2];
        for (offset, value) in offsets.into_iter().zip([x - bounds.x0, y - bounds.y0]) {
            bytes[offset..offset + 2].copy_from_slice(&(value as u16).to_be_bytes());
        }
    }
    for (index, value) in name.into_iter().enumerate() {
        let at = name_offset + index * 2;
        bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }
    Ok(bytes)
}

fn point(bytes: &[u8], origin: Point, count: usize, index: usize) -> io::Result<Point> {
    Ok([
        origin[0] + u32::from(short(bytes, 64 + index * 2)?),
        origin[1] + u32::from(short(bytes, 64 + (index + count) * 2)?),
    ])
}

fn float_coordinate(bytes: &[u8], offset: usize) -> io::Result<u32> {
    let value = f32::from_bits(word(bytes, offset)?);
    if !(0.0..=32767.0).contains(&value) || value.fract() != 0.0 {
        return Err(invalid("expected integer ROI coordinates"));
    }
    Ok(value as u32)
}

fn short(bytes: &[u8], offset: usize) -> io::Result<u16> {
    Ok(u16::from_be_bytes(field(bytes, offset)?))
}

fn word(bytes: &[u8], offset: usize) -> io::Result<u32> {
    Ok(u32::from_be_bytes(field(bytes, offset)?))
}

fn field<const N: usize>(bytes: &[u8], offset: usize) -> io::Result<[u8; N]> {
    bytes
        .get(offset..offset.saturating_add(N))
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(|| invalid("truncated ImageJ ROI data"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_and_multipoint_round_trip_and_mask_returns_unsupported() {
        let angle = ImagejRoi {
            name: "angle-1".into(),
            selection: Selection::Angle([[10, 5], [2, 5], [2, 15]]),
            position: [1, 2, 3],
        };
        let encoded_angle = encode(&angle).unwrap();
        assert_eq!(encoded_angle[6], 9);
        let decoded_angle = decode(&encoded_angle, "fallback.roi").unwrap();
        assert_eq!(decoded_angle.name, angle.name);
        assert_eq!(decoded_angle.selection, angle.selection);
        assert_eq!(decoded_angle.position, angle.position);

        let mp = ImagejRoi {
            name: "points-1".into(),
            selection: Selection::MultiPoint(vec![[3, 4], [12, 8], [7, 19]]),
            position: [0, 3, 0],
        };
        let encoded_mp = encode(&mp).unwrap();
        assert_eq!(encoded_mp[6], 10);
        let decoded_mp = decode(&encoded_mp, "fallback.roi").unwrap();
        assert_eq!(decoded_mp.name, mp.name);
        assert_eq!(decoded_mp.selection, mp.selection);
        assert_eq!(decoded_mp.position, mp.position);

        let mask = ImagejRoi {
            name: "mask-1".into(),
            selection: Selection::Mask {
                bounds: RectRoi {
                    x0: 0,
                    y0: 0,
                    x1: 2,
                    y1: 2,
                },
                mask: vec![true, false, false, true],
            },
            position: [0, 0, 0],
        };
        let err = encode(&mask).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);

        // Corrupt angle count != 3 and point count == 0
        let mut bad_angle = encoded_angle.clone();
        bad_angle[16..18].copy_from_slice(&2u16.to_be_bytes());
        assert!(decode(&bad_angle, "bad.roi").is_err());

        let mut bad_mp = encoded_mp.clone();
        bad_mp[16..18].copy_from_slice(&0u16.to_be_bytes());
        assert!(decode(&bad_mp, "bad.roi").is_err());
    }
}
