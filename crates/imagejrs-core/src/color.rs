use crate::{Axes, ImageError, PixelType, Plane, Samples, Stack};

/// Split a multi-channel stack into per-channel stacks, or split a single-channel RGB/RGBA stack into grayscale channel stacks.
pub fn split_channels(stack: &Stack) -> Result<Vec<(String, Stack)>, ImageError> {
    let (width, height, kind) = validate_stack(stack)?;
    let axes = stack.axes;
    let out_axes = Axes {
        channels: 1,
        slices: axes.slices,
        frames: axes.frames,
    };

    if axes.channels > 1 {
        let mut result = Vec::with_capacity(axes.channels);
        for channel in 0..axes.channels {
            let mut planes = Vec::with_capacity(axes.slices * axes.frames);
            for frame in 0..axes.frames {
                for slice in 0..axes.slices {
                    let plane = stack
                        .plane(channel, slice, frame)
                        .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
                    planes.push(plane.clone());
                }
            }
            let mut out = Stack::from_planes(planes, out_axes)?;
            copy_metadata(&mut out, stack);
            result.push((format!("C{}", channel + 1), out));
        }
        return Ok(result);
    }

    let names: &[&str] = match kind {
        PixelType::Rgb8 | PixelType::Rgb16 => &["red", "green", "blue"],
        PixelType::Rgba8 | PixelType::Rgba16 => &["red", "green", "blue", "alpha"],
        PixelType::Gray8 | PixelType::Gray16 | PixelType::Gray32 => {
            return Err(ImageError::Unsupported(
                "cannot split single-channel grayscale stack".into(),
            ))
        }
    };

    let channel_count = names.len();
    let plane_count = axes.slices * axes.frames;
    let mut channel_planes: Vec<Vec<Plane>> = (0..channel_count)
        .map(|_| Vec::with_capacity(plane_count))
        .collect();

    for frame in 0..axes.frames {
        for slice in 0..axes.slices {
            let plane = stack
                .plane(0, slice, frame)
                .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
            match plane.samples() {
                Samples::Rgb8(values) | Samples::Rgba8(values) => {
                    for (comp, target) in channel_planes.iter_mut().enumerate() {
                        target.push(Plane {
                            width,
                            height,
                            samples: Samples::Gray8(extract_component(values, channel_count, comp)),
                        });
                    }
                }
                Samples::Rgb16(values) | Samples::Rgba16(values) => {
                    for (comp, target) in channel_planes.iter_mut().enumerate() {
                        target.push(Plane {
                            width,
                            height,
                            samples: Samples::Gray16(extract_component(
                                values,
                                channel_count,
                                comp,
                            )),
                        });
                    }
                }
                _ => unreachable!("validated RGB/RGBA sample type"),
            }
        }
    }

    names
        .iter()
        .zip(channel_planes)
        .map(|(&name, planes)| {
            let mut out = Stack::from_planes(planes, out_axes)?;
            copy_metadata(&mut out, stack);
            Ok((name.to_string(), out))
        })
        .collect()
}

/// Merge two or more single-channel stacks of matching geometry and pixel type into a C-fastest multi-channel stack.
pub fn merge_channels(channels: &[&Stack]) -> Result<Stack, ImageError> {
    if channels.len() < 2 {
        return Err(ImageError::Unsupported(
            "merge_channels requires at least two single-channel stacks".into(),
        ));
    }
    let first = channels[0];
    let (width, height, kind) = validate_stack(first)?;
    if first.axes.channels != 1 {
        return Err(ImageError::Unsupported(
            "merge_channels requires single-channel input stacks".into(),
        ));
    }
    let slices = first.axes.slices;
    let frames = first.axes.frames;

    for &stack in &channels[1..] {
        let (w, h, k) = validate_stack(stack)?;
        if stack.axes.channels != 1 || stack.axes.slices != slices || stack.axes.frames != frames {
            return Err(ImageError::Unsupported(
                "merge_channels requires matching single-channel stack axes".into(),
            ));
        }
        if (w, h) != (width, height) || k != kind {
            return Err(ImageError::Unsupported(
                "merge_channels requires matching dimensions and pixel types".into(),
            ));
        }
    }

    let mut planes = Vec::with_capacity(channels.len() * slices * frames);
    for frame in 0..frames {
        for slice in 0..slices {
            for &stack in channels {
                let plane = stack
                    .plane(0, slice, frame)
                    .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
                planes.push(plane.clone());
            }
        }
    }

    let mut merged = Stack::from_planes(
        planes,
        Axes {
            channels: channels.len(),
            slices,
            frames,
        },
    )?;
    copy_metadata(&mut merged, first);
    Ok(merged)
}

/// Merge up to three optional single-channel `Gray8` or `Gray16` stacks into an `Rgb8` or `Rgb16` stack.
pub fn merge_to_rgb(
    red: Option<&Stack>,
    green: Option<&Stack>,
    blue: Option<&Stack>,
) -> Result<Stack, ImageError> {
    let candidates = [red, green, blue];
    let Some(reference) = candidates.into_iter().flatten().next() else {
        return Err(ImageError::Unsupported(
            "merge_to_rgb requires at least one input channel".into(),
        ));
    };
    let (width, height, kind) = validate_stack(reference)?;
    if !matches!(kind, PixelType::Gray8 | PixelType::Gray16) {
        return Err(ImageError::Unsupported(
            "merge_to_rgb requires Gray8 or Gray16 input stacks".into(),
        ));
    }
    if reference.axes.channels != 1 {
        return Err(ImageError::Unsupported(
            "merge_to_rgb requires single-channel input stacks".into(),
        ));
    }
    let slices = reference.axes.slices;
    let frames = reference.axes.frames;

    for stack in [red, green, blue].into_iter().flatten() {
        let (w, h, k) = validate_stack(stack)?;
        if stack.axes.channels != 1 || stack.axes.slices != slices || stack.axes.frames != frames {
            return Err(ImageError::Unsupported(
                "merge_to_rgb requires matching single-channel stack axes".into(),
            ));
        }
        if (w, h) != (width, height) || k != kind {
            return Err(ImageError::Unsupported(
                "merge_to_rgb requires matching dimensions and pixel types".into(),
            ));
        }
    }

    let pixel_count = width as usize * height as usize;
    let mut planes = Vec::with_capacity(slices * frames);
    for frame in 0..frames {
        for slice in 0..slices {
            let r_plane = red.and_then(|s| s.plane(0, slice, frame));
            let g_plane = green.and_then(|s| s.plane(0, slice, frame));
            let b_plane = blue.and_then(|s| s.plane(0, slice, frame));
            let samples = match kind {
                PixelType::Gray8 => Samples::Rgb8(interleave_rgb(
                    pixel_count,
                    r_plane.map(gray8_slice),
                    g_plane.map(gray8_slice),
                    b_plane.map(gray8_slice),
                    0u8,
                )),
                PixelType::Gray16 => Samples::Rgb16(interleave_rgb(
                    pixel_count,
                    r_plane.map(gray16_slice),
                    g_plane.map(gray16_slice),
                    b_plane.map(gray16_slice),
                    0u16,
                )),
                _ => unreachable!("validated Gray8/Gray16"),
            };
            planes.push(Plane {
                width,
                height,
                samples,
            });
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices,
            frames,
        },
    )?;
    copy_metadata(&mut out, reference);
    Ok(out)
}

/// Convert a single-channel `Rgb8`, `Rgb16`, `Rgba8`, or `Rgba16` stack into a multi-channel grayscale stack.
pub fn rgb_to_composite(stack: &Stack) -> Result<Stack, ImageError> {
    let (_, _, kind) = validate_stack(stack)?;
    if stack.axes.channels != 1
        || !matches!(
            kind,
            PixelType::Rgb8 | PixelType::Rgb16 | PixelType::Rgba8 | PixelType::Rgba16
        )
    {
        return Err(ImageError::Unsupported(
            "rgb_to_composite requires a single-channel RGB or RGBA stack".into(),
        ));
    }
    let split = split_channels(stack)?;
    let refs: Vec<&Stack> = split.iter().map(|(_, s)| s).collect();
    merge_channels(&refs)
}

/// Reorder or subset 0-based channels into a new multi-channel stack.
pub fn arrange_channels(stack: &Stack, order: &[usize]) -> Result<Stack, ImageError> {
    validate_stack(stack)?;
    if order.is_empty() {
        return Err(ImageError::Unsupported(
            "channel order cannot be empty".into(),
        ));
    }
    for &channel in order {
        if channel >= stack.axes.channels {
            return Err(ImageError::Unsupported(format!(
                "channel index {channel} is out of range for {} channels",
                stack.axes.channels
            )));
        }
    }

    let slices = stack.axes.slices;
    let frames = stack.axes.frames;
    let mut planes = Vec::with_capacity(order.len() * slices * frames);
    for frame in 0..frames {
        for slice in 0..slices {
            for &channel in order {
                let plane = stack
                    .plane(channel, slice, frame)
                    .ok_or_else(|| ImageError::Corrupt("missing plane in stack".into()))?;
                planes.push(plane.clone());
            }
        }
    }

    let mut out = Stack::from_planes(
        planes,
        Axes {
            channels: order.len(),
            slices,
            frames,
        },
    )?;
    copy_metadata(&mut out, stack);
    Ok(out)
}

fn validate_stack(stack: &Stack) -> Result<(u32, u32, PixelType), ImageError> {
    let planes = stack.planes();
    let Some(first) = planes.first() else {
        return Err(ImageError::Unsupported("stack cannot be empty".into()));
    };
    let expected = stack
        .axes
        .channels
        .checked_mul(stack.axes.slices)
        .and_then(|v| v.checked_mul(stack.axes.frames));
    if expected != Some(planes.len()) {
        return Err(ImageError::Corrupt(
            "stack axes do not match plane count".into(),
        ));
    }
    let dims = (first.width(), first.height());
    let kind = first.pixel_type();
    for plane in &planes[1..] {
        if (plane.width(), plane.height()) != dims {
            return Err(ImageError::Unsupported(
                "stack planes have different dimensions".into(),
            ));
        }
        if plane.pixel_type() != kind {
            return Err(ImageError::Unsupported(
                "stack planes have different sample types".into(),
            ));
        }
    }
    Ok((dims.0, dims.1, kind))
}

fn copy_metadata(dst: &mut Stack, src: &Stack) {
    dst.spacing = src.spacing;
    dst.unit = src.unit.clone();
    dst.calibration = src.calibration.clone();
}

fn extract_component<T: Copy>(values: &[T], stride: usize, component: usize) -> Vec<T> {
    values
        .chunks_exact(stride)
        .map(|pixel| pixel[component])
        .collect()
}

fn gray8_slice(plane: &Plane) -> &[u8] {
    match plane.samples() {
        Samples::Gray8(values) => values,
        _ => unreachable!("validated Gray8"),
    }
}

fn gray16_slice(plane: &Plane) -> &[u16] {
    match plane.samples() {
        Samples::Gray16(values) => values,
        _ => unreachable!("validated Gray16"),
    }
}

fn interleave_rgb<T: Copy>(
    pixel_count: usize,
    red: Option<&[T]>,
    green: Option<&[T]>,
    blue: Option<&[T]>,
    zero: T,
) -> Vec<T> {
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for idx in 0..pixel_count {
        rgb.push(red.map_or(zero, |s| s[idx]));
        rgb.push(green.map_or(zero, |s| s[idx]));
        rgb.push(blue.map_or(zero, |s| s[idx]));
    }
    rgb
}
