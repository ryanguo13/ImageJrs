use super::*;
use crate::canvas::{CanvasLut, render_composite_plane_rgb8_luts};
use imagejrs_core::{
    Anchor, AutoThresholdMethod, Calibration, CustomHistogram, ImageError, IntensityMeasurement,
    LutId, MathUnary, Operation, ParticleOptions, ParticleOutput, PasteMode, Point,
    ProjectionMethod, RawOptions, add_gaussian_noise, add_slice, anisotropic_diffusion,
    apply_math_macro, apply_math_unary, auto_threshold, bilateral_filter, bin_stack,
    canvas_size_plane, canvas_size_stack, clahe, colocalization_metrics, color_threshold_mask,
    combine_stacks, concatenate_stacks, convert_stack_to_rgb8, convolve,
    create_mask_from_selection, depth_color_code, dog_filter, draw_bitmap_text,
    draw_calibration_bar, draw_scale_bar, draw_selection_outline, enhance_contrast,
    enlarge_selection, fft_bandpass, fft_fd_math, find_maxima, histogram_stack, histogram_with,
    image_calculator, kuwahara, log_filter, lut_table, make_band, make_montage, make_substack,
    max_filter, mean_filter, measure_extended, min_filter, paste_with_mode, profile,
    project_3d_rotation, read_raw, reduce_dimensionality, remove_nans, remove_outliers,
    remove_slices, render_surface_plot, reorder_hyperstack, resize_plane, resize_stack,
    reslice_stack, rgb_to_hsb_stack, rgb_to_rgb_stack, rotate_plane_arbitrary, rotate_selection,
    rotate_stack_arbitrary, scale_selection, stack_to_hyperstack, subtract_background, top_hat,
    translate_plane, translate_stack, unsharp_mask, variance_filter, z_axis_profile,
};
use imagejrs_document::save_plane_jpeg;
use std::ops::RangeInclusive;
use std::path::Path;

#[cfg(test)]
const MAX_UNDO_STEPS: usize = 10;

#[derive(Clone, Copy)]
pub(super) enum EditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Crop,
    Invert,
    Fill,
    Clear,
    ClearOutside,
    Draw,
    FlipHorizontal,
    FlipVertical,
    RotateLeft,
    RotateRight,
    To8,
    To16,
    To32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ProcessingCommand {
    Gaussian,
    Median,
    Add,
    Subtract,
    Multiply,
    Divide,
    Threshold,
    Mask,
    Open,
    Close,
    FillHoles,
    Outline,
    Particles,
}

impl ProcessingCommand {
    fn name(self) -> &'static str {
        match self {
            Self::Gaussian => "Gaussian Blur",
            Self::Median => "Median",
            Self::Add => "Add",
            Self::Subtract => "Subtract",
            Self::Multiply => "Multiply",
            Self::Divide => "Divide",
            Self::Threshold => "Threshold",
            Self::Mask => "Convert to Mask",
            Self::Open => "Open",
            Self::Close => "Close",
            Self::FillHoles => "Fill Holes",
            Self::Outline => "Outline",
            Self::Particles => "Analyze Particles",
        }
    }

    fn simple_operation(self) -> Option<Operation> {
        match self {
            Self::Open => Some(Operation::Open),
            Self::Close => Some(Operation::Close),
            Self::FillHoles => Some(Operation::FillHoles),
            Self::Outline => Some(Operation::Outline),
            _ => None,
        }
    }
}

pub(super) struct Undo {
    planes: Vec<(usize, Plane)>,
    calibration: Option<Calibration>,
    dirty: bool,
    selection: Option<Selection>,
    contrast: Contrast,
    threshold: Option<(f64, f64)>,
}

impl Undo {
    fn estimated_bytes(&self) -> usize {
        self.planes
            .iter()
            .map(|(_, plane)| plane_bytes(plane))
            .sum()
    }
}

fn plane_bytes(plane: &Plane) -> usize {
    let bpp = match plane.pixel_type() {
        PixelType::Gray8 => 1,
        PixelType::Gray16 => 2,
        PixelType::Gray32 => 4,
        PixelType::Rgb8 => 3,
        PixelType::Rgb16 => 6,
        PixelType::Rgba8 => 4,
        PixelType::Rgba16 => 8,
    };
    plane.width() as usize * plane.height() as usize * bpp
}

fn push_history_capped_with(
    history: &mut Vec<Undo>,
    entry: Undo,
    max_steps: usize,
    max_bytes: usize,
) {
    let steps_cap = max_steps.max(1);
    let bytes_cap = max_bytes.max(1024 * 1024);
    history.push(entry);
    while history.len() > steps_cap {
        history.remove(0);
    }
    let mut total_bytes: usize = history.iter().map(Undo::estimated_bytes).sum();
    while history.len() > 1 && total_bytes > bytes_cap {
        let removed = history.remove(0);
        total_bytes = total_bytes.saturating_sub(removed.estimated_bytes());
    }
}

#[derive(Clone, Copy)]
pub(super) struct ParticlePanelOptions {
    pub min_circularity: f64,
    pub max_circularity: f64,
    pub exclude_edges: bool,
    pub include_holes: bool,
    pub add_to_manager: bool,
    pub output: ParticleOutput,
}

impl Default for ParticlePanelOptions {
    fn default() -> Self {
        Self {
            min_circularity: 0.0,
            max_circularity: 1.0,
            exclude_edges: false,
            include_holes: false,
            add_to_manager: false,
            output: ParticleOutput::None,
        }
    }
}

pub(super) enum CommandPanel {
    Process {
        kind: ProcessingCommand,
        a: f64,
        b: f64,
        stack: bool,
        threshold_method: AutoThresholdMethod,
        particles: ParticlePanelOptions,
    },
    Duplicate {
        title: String,
        duplicate_stack: bool,
        range: String,
    },
    ZProject {
        start_slice: usize,
        stop_slice: usize,
        method: ProjectionMethod,
    },
    Scale {
        pixels: f64,
        distance: f64,
        aspect: f64,
        unit: String,
    },
    Measurements,
    MergeChannels {
        slots: [Option<ViewportId>; 7],
        create_composite: bool,
        keep_sources: bool,
    },
    ArrangeChannels {
        order: String,
    },
}

#[derive(Clone, Copy)]
pub(super) struct ResultColumns {
    pub area: bool,
    pub mean: bool,
    pub min_max: bool,
    pub std_dev: bool,
    pub length: bool,
    pub perimeter: bool,
    pub circularity: bool,
    pub area_fraction: bool,
    pub median: bool,
    pub mode: bool,
    pub int_den: bool,
    pub raw_int_den: bool,
    pub centroid: bool,
    pub center_of_mass: bool,
    pub bounding_rect: bool,
    pub feret: bool,
    pub shape_descriptors: bool,
    pub skewness: bool,
    pub kurtosis: bool,
    pub display_label: bool,
    pub stack_position: bool,
    pub limit_threshold: bool,
    pub scientific_notation: bool,
    pub decimals: usize,
}

impl Default for ResultColumns {
    fn default() -> Self {
        Self {
            area: true,
            mean: true,
            min_max: true,
            std_dev: false,
            length: false,
            perimeter: false,
            circularity: false,
            area_fraction: false,
            median: false,
            mode: false,
            int_den: false,
            raw_int_den: false,
            centroid: false,
            center_of_mass: false,
            bounding_rect: false,
            feret: false,
            shape_descriptors: false,
            skewness: false,
            kurtosis: false,
            display_label: false,
            stack_position: false,
            limit_threshold: false,
            scientific_notation: false,
            decimals: 3,
        }
    }
}

struct HistogramControls {
    image_id: ViewportId,
    bins: usize,
    use_range: bool,
    min: f64,
    max: f64,
    stack: bool,
    stack_available: bool,
}

pub(super) struct Plot {
    title: &'static str,
    values: Vec<f64>,
    x_min: f64,
    x_step: f64,
    x_label: String,
    y_label: &'static str,
    histogram: Option<HistogramControls>,
}

impl Plot {
    pub(super) fn simple(
        title: &'static str,
        values: Vec<f64>,
        x_min: f64,
        x_step: f64,
        x_label: String,
        y_label: &'static str,
    ) -> Self {
        Self {
            title,
            values,
            x_min,
            x_step,
            x_label,
            y_label,
            histogram: None,
        }
    }

    /// Formats plotted values as a tab-separated table matching the UI copy action.
    pub(super) fn to_tsv(&self) -> String {
        use std::fmt::Write;
        let mut text = format!("{}\t{}\n", self.x_label, self.y_label);
        for (index, value) in self.values.iter().enumerate() {
            let x = self.x_min + self.x_step * index as f64;
            let _ = writeln!(text, "{x}\t{value}");
        }
        text
    }

    /// Returns a compact summary string for automated smoke assertions.
    #[allow(dead_code)]
    pub(super) fn summary(&self) -> String {
        format!(
            "title={};count={};x_min={};x_step={};x_label={}",
            self.title,
            self.values.len(),
            self.x_min,
            self.x_step,
            self.x_label
        )
    }
}

fn histogram_plot(histogram: CustomHistogram, controls: HistogramControls) -> Plot {
    Plot {
        title: "Histogram",
        values: histogram
            .counts
            .into_iter()
            .map(|count| count as f64)
            .collect(),
        x_min: histogram.min,
        x_step: histogram.bin_size,
        x_label: "Value".into(),
        y_label: "Count",
        histogram: Some(controls),
    }
}

fn finite_intensity_range<'a>(planes: impl IntoIterator<Item = &'a Plane>) -> (f64, f64) {
    let (minimum, maximum) = planes
        .into_iter()
        .flat_map(Plane::intensities)
        .filter(|value| value.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), value| {
            (min.min(value), max.max(value))
        });
    if minimum <= maximum {
        (minimum, maximum)
    } else {
        (0.0, 255.0)
    }
}

impl ImageWindow {
    pub(super) fn current(&self) -> usize {
        self.stack
            .index(self.channel, self.slice, self.frame)
            .expect("valid C/Z/T index")
    }

    fn apply_history_state(&mut self, state: Undo) -> Undo {
        let reverse_planes = state
            .planes
            .into_iter()
            .map(|(index, plane)| {
                (
                    index,
                    self.stack
                        .replace_plane(index, plane)
                        .expect("valid history plane index"),
                )
            })
            .collect();
        let reverse = Undo {
            planes: reverse_planes,
            calibration: self.stack.calibration.clone(),
            dirty: self.dirty,
            selection: self.selection(),
            contrast: self.contrast,
            threshold: self.threshold,
        };
        self.stack.calibration = state.calibration;
        self.contrast = state.contrast;
        self.threshold = state.threshold;
        self.dirty = state.dirty;
        self.roi = None;
        self.selection = None;
        if let Some(selection) = state.selection {
            self.set_selection(selection);
        }
        reverse
    }

    pub(super) fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub(super) fn replace_planes_capped(
        &mut self,
        changes: Vec<(usize, Plane)>,
        reset_contrast: bool,
        max_steps: usize,
        max_bytes: usize,
    ) {
        let original = changes
            .into_iter()
            .map(|(index, plane)| (index, self.stack.replace_plane(index, plane).unwrap()))
            .collect();
        let selection = self.selection();
        self.redo_stack.clear();
        push_history_capped_with(
            &mut self.undo_stack,
            Undo {
                planes: original,
                calibration: self.stack.calibration.clone(),
                dirty: self.dirty,
                selection,
                contrast: self.contrast,
                threshold: self.threshold,
            },
            max_steps,
            max_bytes,
        );
        self.dirty = true;
        self.threshold = None;
        if reset_contrast {
            self.contrast = Contrast::for_plane(self.plane());
        }
    }

    pub(super) fn undo_with(&mut self, max_steps: usize, max_bytes: usize) -> bool {
        let Some(state) = self.undo_stack.pop() else {
            return false;
        };
        let reverse = self.apply_history_state(state);
        push_history_capped_with(&mut self.redo_stack, reverse, max_steps, max_bytes);
        true
    }

    pub(super) fn redo_with(&mut self, max_steps: usize, max_bytes: usize) -> bool {
        let Some(state) = self.redo_stack.pop() else {
            return false;
        };
        let reverse = self.apply_history_state(state);
        push_history_capped_with(&mut self.undo_stack, reverse, max_steps, max_bytes);
        true
    }
}

fn fmt_val(v: f64, columns: ResultColumns) -> String {
    if columns.scientific_notation {
        format!("{v:.prec$e}", prec = columns.decimals.min(12))
    } else {
        v.to_string()
    }
}

fn fmt_opt(v: Option<f64>, columns: ResultColumns) -> String {
    v.map(|x| fmt_val(x, columns)).unwrap_or_default()
}

pub(super) fn format_results_tsv(rows: &[ResultsRow], columns: ResultColumns) -> String {
    use std::fmt::Write;
    let mut headers = Vec::new();
    if columns.area {
        headers.push("Area");
    }
    if columns.mean {
        headers.push("Mean");
    }
    if columns.min_max {
        headers.push("Min");
        headers.push("Max");
    }
    if columns.std_dev {
        headers.push("StdDev");
    }
    if columns.median {
        headers.push("Median");
    }
    if columns.mode {
        headers.push("Mode");
    }
    if columns.area_fraction {
        headers.push("%Area");
    }
    if columns.int_den {
        headers.push("IntDen");
    }
    if columns.raw_int_den {
        headers.push("RawIntDen");
    }
    if columns.length {
        headers.push("Length");
    }
    if columns.perimeter {
        headers.push("Perimeter");
    }
    if columns.circularity {
        headers.push("Circularity");
    }
    if columns.centroid {
        headers.push("X");
        headers.push("Y");
    }
    if columns.center_of_mass {
        headers.push("XM");
        headers.push("YM");
    }
    if columns.bounding_rect {
        headers.push("BX");
        headers.push("BY");
        headers.push("Width");
        headers.push("Height");
    }
    if columns.shape_descriptors {
        headers.push("Major");
        headers.push("Minor");
        headers.push("Angle");
        headers.push("AR");
        headers.push("Round");
        headers.push("Solidity");
    }
    if columns.feret {
        headers.push("Feret");
        headers.push("FeretAngle");
        headers.push("MinFeret");
    }
    if columns.skewness {
        headers.push("Skew");
    }
    if columns.kurtosis {
        headers.push("Kurt");
    }
    if columns.stack_position {
        headers.push("Ch");
        headers.push("Slice");
        headers.push("Frame");
    }
    headers.push("Image");

    let mut text = headers.join("\t");
    text.push('\n');
    for row in rows {
        let mut cells: Vec<String> = Vec::new();
        if columns.area {
            cells.push(fmt_val(row.area, columns));
        }
        if columns.mean {
            cells.push(fmt_val(row.measurement.mean, columns));
        }
        if columns.min_max {
            cells.push(fmt_val(row.measurement.min, columns));
            cells.push(fmt_val(row.measurement.max, columns));
        }
        if columns.std_dev {
            cells.push(fmt_val(row.measurement.std_dev, columns));
        }
        if columns.median {
            cells.push(fmt_opt(row.median, columns));
        }
        if columns.mode {
            cells.push(fmt_opt(row.mode, columns));
        }
        if columns.area_fraction {
            cells.push(fmt_opt(row.area_fraction, columns));
        }
        if columns.int_den {
            cells.push(fmt_opt(row.int_den, columns));
        }
        if columns.raw_int_den {
            cells.push(fmt_opt(row.raw_int_den, columns));
        }
        if columns.length {
            cells.push(fmt_opt(row.length, columns));
        }
        if columns.perimeter {
            cells.push(fmt_opt(row.perimeter, columns));
        }
        if columns.circularity {
            cells.push(fmt_opt(row.circularity, columns));
        }
        if columns.centroid {
            cells.push(fmt_opt(row.centroid_x, columns));
            cells.push(fmt_opt(row.centroid_y, columns));
        }
        if columns.center_of_mass {
            cells.push(fmt_opt(row.xm, columns));
            cells.push(fmt_opt(row.ym, columns));
        }
        if columns.bounding_rect {
            cells.push(fmt_opt(row.bx, columns));
            cells.push(fmt_opt(row.by, columns));
            cells.push(row.measurement.roi.width().to_string());
            cells.push(row.measurement.roi.height().to_string());
        }
        if columns.shape_descriptors {
            cells.push(fmt_opt(row.major, columns));
            cells.push(fmt_opt(row.minor, columns));
            cells.push(fmt_opt(row.angle, columns));
            cells.push(fmt_opt(row.aspect_ratio, columns));
            cells.push(fmt_opt(row.roundness, columns));
            cells.push(fmt_opt(row.solidity, columns));
        }
        if columns.feret {
            cells.push(fmt_opt(row.feret, columns));
            cells.push(fmt_opt(row.feret_angle, columns));
            cells.push(fmt_opt(row.min_feret, columns));
        }
        if columns.skewness {
            cells.push(fmt_opt(row.skewness, columns));
        }
        if columns.kurtosis {
            cells.push(fmt_opt(row.kurtosis, columns));
        }
        if columns.stack_position {
            cells.push(row.channel.to_string());
            cells.push(row.slice.to_string());
            cells.push(row.frame.to_string());
        }
        cells.push(if columns.display_label {
            row.label.clone().unwrap_or_else(|| row.title.clone())
        } else {
            row.title.clone()
        });
        let _ = writeln!(text, "{}", cells.join("\t"));
    }
    text
}

pub(super) fn line_length(selection: &Selection, calibration: Option<&Calibration>) -> Option<f64> {
    let points: &[Point] = match selection {
        Selection::Line(points) => points,
        Selection::Angle(points) => points,
        Selection::Polyline(points) | Selection::Freeline(points) if points.len() >= 2 => points,
        _ => return None,
    };
    let (sx, sy) = calibration.map_or((1.0, 1.0), Calibration::pixel_size);
    Some(
        points
            .windows(2)
            .map(|segment| {
                (f64::from(segment[0][0].abs_diff(segment[1][0])) * sx)
                    .hypot(f64::from(segment[0][1].abs_diff(segment[1][1])) * sy)
            })
            .sum(),
    )
}

fn auto_threshold_label(method: AutoThresholdMethod) -> &'static str {
    match method {
        AutoThresholdMethod::Default => "Default",
        AutoThresholdMethod::Otsu => "Otsu",
        AutoThresholdMethod::Triangle => "Triangle",
    }
}

fn projection_label(method: ProjectionMethod) -> &'static str {
    match method {
        ProjectionMethod::Max => "Max Intensity",
        ProjectionMethod::Min => "Min Intensity",
        ProjectionMethod::Average => "Average Intensity",
        ProjectionMethod::Sum => "Sum Slices",
        ProjectionMethod::StdDev => "Standard Deviation",
        ProjectionMethod::Median => "Median",
    }
}

fn projection_prefix(method: ProjectionMethod) -> &'static str {
    match method {
        ProjectionMethod::Max => "MAX",
        ProjectionMethod::Min => "MIN",
        ProjectionMethod::Average => "AVG",
        ProjectionMethod::Sum => "SUM",
        ProjectionMethod::StdDev => "STD",
        ProjectionMethod::Median => "MED",
    }
}

fn particle_output_label(output: ParticleOutput) -> &'static str {
    match output {
        ParticleOutput::None => "Nothing",
        ParticleOutput::Masks => "Masks",
        ParticleOutput::Outlines => "Outlines",
    }
}

pub(super) fn parse_one_based_range(
    text: &str,
    max: usize,
) -> Result<RangeInclusive<usize>, String> {
    if max == 0 {
        return Err("Image has no slices".into());
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Slice range cannot be empty".into());
    }
    let (start_str, stop_str) = if let Some((a, b)) = trimmed.split_once("..=") {
        (a, b)
    } else if let Some((a, b)) = trimmed.split_once('-') {
        (a, b)
    } else {
        (trimmed, trimmed)
    };
    let start: usize = start_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid start slice '{start_str}'"))?;
    let stop: usize = stop_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid stop slice '{stop_str}'"))?;
    if start == 0 || stop == 0 || start > stop || stop > max {
        return Err(format!(
            "Slice range must be within 1..={max}, got {start}..={stop}"
        ));
    }
    Ok((start - 1)..=(stop - 1))
}

pub(super) fn clone_stack(stack: &Stack) -> Stack {
    let mut out = Stack::from_planes(stack.planes().to_vec(), stack.axes).expect("valid stack");
    out.spacing = stack.spacing;
    out.unit = stack.unit.clone();
    out.display_range = stack.display_range;
    out.calibration = stack.calibration.clone();
    out
}

impl Desktop {
    pub(super) fn edit(&mut self, ctx: &Context, command: EditCommand) {
        let Some(index) = self
            .images
            .iter()
            .position(|image| Some(image.id) == self.active)
        else {
            return;
        };
        let crop = self.images[index]
            .selection()
            .as_ref()
            .and_then(Selection::bounds);
        let max_steps = self.options.undo_max_steps.max(1);
        let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
        match command {
            EditCommand::Undo => {
                let image = &mut self.images[index];
                if image.undo_with(max_steps, max_bytes) {
                    update_texture(ctx, image);
                }
            }
            EditCommand::Redo => {
                let image = &mut self.images[index];
                if image.redo_with(max_steps, max_bytes) {
                    update_texture(ctx, image);
                }
            }
            EditCommand::Duplicate if self.images[index].stack.planes().len() > 1 => {
                let target = self.images[index].id;
                let title = format!("{}-1", self.images[index].title());
                let range = format!("1-{}", self.images[index].stack.axes.slices);
                self.command_image = Some(target);
                self.command_panel = Some(CommandPanel::Duplicate {
                    title,
                    duplicate_stack: true,
                    range,
                });
            }
            EditCommand::Cut | EditCommand::Copy | EditCommand::Duplicate => {
                let image = &self.images[index];
                let copied = crop.map_or_else(
                    || Ok(image.plane().clone()),
                    |roi| image.plane().process(Operation::Crop(roi), None),
                );
                let plane = match copied {
                    Ok(plane) => plane,
                    Err(error) => {
                        self.report(Err(error.to_string()));
                        return;
                    }
                };
                if matches!(command, EditCommand::Copy | EditCommand::Cut) {
                    self.clipboard = Some(plane);
                    if matches!(command, EditCommand::Cut) {
                        let sel = self.images[index].selection();
                        let bg = self.options.bg_color;
                        self.apply_color_fill(ctx, bg, sel, false);
                    }
                } else {
                    let mut stack = Stack::from_plane(plane);
                    stack.calibration = image.stack.calibration.clone();
                    let opened = Opened {
                        source: image.source.clone(),
                        title: Some(format!("{}-1", image.title())),
                        stack,
                        roi: None,
                        contrast: image.contrast,
                    };
                    self.add_image(ctx, opened);
                }
            }
            EditCommand::Paste => {
                let Some(clipboard) = self.clipboard.clone() else {
                    return;
                };
                let position = crop.map_or([0, 0], |roi| [roi.x0, roi.y0]);
                let mode = self.options.paste_mode;
                let image = &mut self.images[index];
                let mut dst = image.plane().clone();
                let res = if mode == PasteMode::Copy && dst.pixel_type() != clipboard.pixel_type() {
                    image.plane().paste(&clipboard, position)
                } else {
                    paste_with_mode(&mut dst, &clipboard, position, mode).map(|()| dst)
                };
                match res {
                    Ok(plane) => {
                        image.replace_planes_capped(
                            vec![(image.current(), plane)],
                            false,
                            max_steps,
                            max_bytes,
                        );
                        update_texture(ctx, image);
                    }
                    Err(error) => self.report(Err(error.to_string())),
                }
            }
            EditCommand::Draw => {
                let Some(sel) = self.images[index].selection() else {
                    self.report(Err("Create a selection before Edit > Draw".into()));
                    return;
                };
                let fg = self.options.fg_color;
                let lw = self.options.line_width.max(1);
                let image = &mut self.images[index];
                let mut drawn = image.plane().clone();
                draw_selection_outline(&mut drawn, &sel, fg, lw);
                image.replace_planes_capped(
                    vec![(image.current(), drawn)],
                    false,
                    max_steps,
                    max_bytes,
                );
                update_texture(ctx, image);
            }
            EditCommand::Fill => {
                let sel = self.images[index].selection();
                let fg = self.options.fg_color;
                self.apply_color_fill(ctx, fg, sel, false);
            }
            EditCommand::Clear => {
                let sel = self.images[index].selection();
                let bg = self.options.bg_color;
                self.apply_color_fill(ctx, bg, sel, false);
            }
            EditCommand::ClearOutside => {
                let sel = self.images[index].selection();
                let bg = self.options.bg_color;
                self.apply_color_fill(ctx, bg, sel, true);
            }
            EditCommand::Invert => {
                let _ = self.apply_operation(ctx, Operation::Invert, false, false, false, false);
            }
            _ => {
                let scale_convert = self.options.scale_on_convert;
                let image = &self.images[index];
                let (black, white) = image.contrast.levels();
                let operation = match command {
                    EditCommand::FlipHorizontal => Operation::FlipHorizontal,
                    EditCommand::FlipVertical => Operation::FlipVertical,
                    EditCommand::RotateLeft => Operation::RotateLeft,
                    EditCommand::RotateRight => Operation::RotateRight,
                    EditCommand::To8 => {
                        if scale_convert {
                            let (black, white) = display_range(image.plane(), black, white);
                            Operation::To8 { black, white }
                        } else {
                            Operation::To8 {
                                black: 0.0,
                                white: 255.0,
                            }
                        }
                    }
                    EditCommand::To16 => {
                        if scale_convert {
                            let (black, white) = display_range(image.plane(), black, white);
                            Operation::To16 { black, white }
                        } else {
                            Operation::To16 {
                                black: 0.0,
                                white: 65535.0,
                            }
                        }
                    }
                    EditCommand::To32 => Operation::To32,
                    EditCommand::Crop => {
                        let Some(roi) = crop else { return };
                        Operation::Crop(roi)
                    }
                    _ => unreachable!(),
                };
                let reset = matches!(
                    command,
                    EditCommand::To8 | EditCommand::To16 | EditCommand::To32
                );
                let rotate = matches!(command, EditCommand::RotateLeft | EditCommand::RotateRight);
                let _ = self.apply_operation(ctx, operation, true, reset, rotate, true);
            }
        }
    }

    pub(super) fn processing(&mut self, ctx: &Context, command: ProcessingCommand) {
        let Some(image) = self.active_image() else {
            return;
        };
        if matches!(
            command,
            ProcessingCommand::Open
                | ProcessingCommand::Close
                | ProcessingCommand::FillHoles
                | ProcessingCommand::Outline
        ) && image.stack.planes().len() == 1
        {
            let operation = command.simple_operation().expect("simple binary operation");
            let _ = self.apply_operation(ctx, operation, false, false, false, false);
            return;
        }
        let target = image.id;
        let default_range = image
            .threshold
            .unwrap_or_else(|| finite_intensity_range(std::iter::once(image.plane())));
        let (a, b) = match command {
            ProcessingCommand::Threshold | ProcessingCommand::Mask => default_range,
            ProcessingCommand::Particles => (0.0, 1e12),
            ProcessingCommand::Gaussian | ProcessingCommand::Median => (2.0, 0.0),
            ProcessingCommand::Multiply | ProcessingCommand::Divide => (2.0, 0.0),
            _ => (0.0, 0.0),
        };
        self.command_panel = Some(CommandPanel::Process {
            kind: command,
            a,
            b,
            stack: false,
            threshold_method: AutoThresholdMethod::Default,
            particles: ParticlePanelOptions::default(),
        });
        self.command_image = Some(target);
    }

    pub(super) fn open_z_project(&mut self) {
        let Some(image) = self.active_image() else {
            return;
        };
        if image.stack.axes.slices <= 1 {
            return;
        }
        let target = image.id;
        let stop_slice = image.stack.axes.slices;
        self.command_image = Some(target);
        self.command_panel = Some(CommandPanel::ZProject {
            start_slice: 1,
            stop_slice,
            method: ProjectionMethod::Max,
        });
    }

    pub(super) fn apply_z_project(
        &mut self,
        ctx: &Context,
        method: ProjectionMethod,
        start_slice_1: usize,
        stop_slice_1: usize,
    ) -> Result<String, String> {
        let Some(source_idx) = self
            .images
            .iter()
            .position(|image| Some(image.id) == self.active)
        else {
            return Err("No active image window".into());
        };
        let slices = self.images[source_idx].stack.axes.slices;
        if slices <= 1 {
            return Err("Z Project requires a stack with slices > 1".into());
        }
        if start_slice_1 == 0
            || stop_slice_1 == 0
            || start_slice_1 > stop_slice_1
            || stop_slice_1 > slices
        {
            return Err(format!(
                "Z Project slice range must be within 1..={slices}, got {start_slice_1}..={stop_slice_1}"
            ));
        }
        let projected = self.images[source_idx]
            .stack
            .z_project(method, start_slice_1 - 1, stop_slice_1 - 1)
            .map_err(|error| {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                msg
            })?;
        let title = format!(
            "{}_{}",
            projection_prefix(method),
            self.images[source_idx].title()
        );
        let source = self.images[source_idx].source.clone();
        let luts = self.images[source_idx].channel_luts.clone();
        let enabled = self.images[source_idx].channel_enabled.clone();
        let color_mode = self.images[source_idx].color_mode;
        let contrast = Contrast::for_stack(&projected);
        self.add_image(
            ctx,
            Opened {
                source,
                title: Some(title.clone()),
                stack: projected,
                roi: None,
                contrast,
            },
        );
        if let Some(window) = self.images.last_mut()
            && window.stack.axes.channels > 1
            && window.stack.axes.channels == luts.len()
        {
            window.channel_luts = luts;
            window.channel_enabled = enabled;
            window.color_mode = color_mode;
            window.refresh_channel_contrasts();
            update_texture(ctx, window);
        }
        self.report(Ok(format!("Projected {title}")));
        Ok(title)
    }

    pub(super) fn apply_duplicate(
        &mut self,
        ctx: &Context,
        title: &str,
        duplicate_stack: bool,
        range_str: &str,
    ) -> Result<String, String> {
        let Some(source_idx) = self
            .images
            .iter()
            .position(|image| Some(image.id) == self.active)
        else {
            return Err("No active image window".into());
        };
        let (
            axes,
            roi,
            channel,
            slice,
            frame,
            source,
            default_title,
            luts,
            enabled,
            color_mode,
            contrast,
        ) = {
            let image = &self.images[source_idx];
            (
                image.stack.axes,
                image.selection().as_ref().and_then(Selection::bounds),
                image.channel,
                image.slice,
                image.frame,
                image.source.clone(),
                format!("{}-1", image.title()),
                image.channel_luts.clone(),
                image.channel_enabled.clone(),
                image.color_mode,
                image.contrast,
            )
        };
        let (channels, slices, frames) = if duplicate_stack {
            let slice_range = if axes.slices <= 1 {
                0..=0
            } else {
                parse_one_based_range(range_str, axes.slices).inspect_err(|msg| {
                    self.report(Err(msg.clone()));
                })?
            };
            (0..=(axes.channels - 1), slice_range, 0..=(axes.frames - 1))
        } else {
            (channel..=channel, slice..=slice, frame..=frame)
        };
        let duplicated = self.images[source_idx]
            .stack
            .duplicate(roi, channels, slices, frames)
            .map_err(|error| {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                msg
            })?;
        let final_title = if title.trim().is_empty() {
            default_title
        } else {
            title.trim().to_owned()
        };
        let out_contrast = if duplicated.axes.channels == 1 && !duplicate_stack {
            contrast
        } else {
            Contrast::for_stack(&duplicated)
        };
        self.add_image(
            ctx,
            Opened {
                source,
                title: Some(final_title.clone()),
                stack: duplicated,
                roi: None,
                contrast: out_contrast,
            },
        );
        if let Some(window) = self.images.last_mut() {
            if duplicate_stack && window.stack.axes.channels == luts.len() && luts.len() > 1 {
                window.channel_luts = luts;
                window.channel_enabled = enabled;
                window.color_mode = color_mode;
                window.refresh_channel_contrasts();
                update_texture(ctx, window);
            } else if !duplicate_stack && let Some(lut) = luts.get(channel) {
                window.channel_luts = vec![lut.clone()];
                window.lut = lut.clone();
                update_texture(ctx, window);
            }
        }
        self.report(Ok(format!("Duplicated {final_title}")));
        Ok(final_title)
    }

    pub(super) fn compute_auto_threshold(
        &mut self,
        ctx: &Context,
        method: AutoThresholdMethod,
    ) -> Result<(f64, f64), String> {
        let Some(image) = self.active_image() else {
            return Err("No active image window".into());
        };
        let selection = image.selection();
        match auto_threshold(image.plane(), method, selection.as_ref()) {
            Ok((low, high)) => {
                image.threshold = Some((low, high));
                update_texture(ctx, image);
                Ok((low, high))
            }
            Err(err) => {
                let msg = err.to_string();
                self.report(Err(msg.clone()));
                Err(msg)
            }
        }
    }

    pub(super) fn apply_operation(
        &mut self,
        ctx: &Context,
        operation: Operation,
        stack: bool,
        reset: bool,
        rotate: bool,
        whole_image: bool,
    ) -> Result<(), String> {
        let max_steps = self.options.undo_max_steps.max(1);
        let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
        let Some(image) = self.active_image() else {
            return Err("No active image window".into());
        };
        let selection = if whole_image { None } else { image.selection() };
        let changes: Result<Vec<(usize, Plane)>, _> = if stack {
            image
                .stack
                .planes()
                .iter()
                .enumerate()
                .map(|(index, plane)| {
                    plane
                        .process(operation, selection.as_ref())
                        .map(|result| (index, result))
                })
                .collect()
        } else {
            image
                .plane()
                .process(operation, selection.as_ref())
                .map(|plane| vec![(image.current(), plane)])
        };
        match changes {
            Ok(changes) => {
                image.replace_planes_capped(changes, reset, max_steps, max_bytes);
                if rotate && let Some(calibration) = &mut image.stack.calibration {
                    std::mem::swap(
                        &mut calibration.pixels_per_unit_x,
                        &mut calibration.pixels_per_unit_y,
                    );
                }
                if whole_image {
                    image.roi = None;
                    image.selection = None;
                    image.canvas.fit();
                }
                update_texture(ctx, image);
                Ok(())
            }
            Err(error) => {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                Err(msg)
            }
        }
    }

    pub(super) fn open_scale(&mut self) {
        let Some(image) = self.active_image() else {
            return;
        };
        let target = image.id;
        let pixels = image
            .selection()
            .as_ref()
            .and_then(|roi| line_length(roi, None))
            .unwrap_or(1.0);
        let (distance, aspect, unit) =
            image
                .stack
                .calibration
                .as_ref()
                .map_or((pixels, 1.0, "pixel".into()), |calibration| {
                    let (xn, xd) = calibration.pixels_per_unit_x;
                    let (yn, yd) = calibration.pixels_per_unit_y;
                    let sx = f64::from(xd) / f64::from(xn);
                    let sy = f64::from(yd) / f64::from(yn);
                    (pixels * sx, sy / sx, calibration.unit.clone())
                });
        self.command_panel = Some(CommandPanel::Scale {
            pixels,
            distance,
            aspect,
            unit,
        });
        self.command_image = Some(target);
    }

    pub(super) fn render_command_panel(&mut self, ctx: &Context) {
        let Some(mut panel) = self.command_panel.take() else {
            return;
        };
        let target = self.command_image;
        let target_window = target.and_then(|id| self.images.iter().find(|image| image.id == id));
        if target.is_some() && target_window.is_none() {
            return;
        }
        let target_name = target_window.map(ImageWindow::title);
        let target_slices = target_window.map_or(1, |image| image.stack.axes.slices.max(1));
        let merge_candidates: Vec<(ViewportId, String)> =
            if matches!(panel, CommandPanel::MergeChannels { .. }) {
                self.images
                    .iter()
                    .filter(|image| image.stack.axes.channels == 1)
                    .map(|image| (image.id, image.title()))
                    .collect()
            } else {
                Vec::new()
            };
        let (title, panel_size) = match &panel {
            CommandPanel::Process {
                kind: ProcessingCommand::Threshold,
                ..
            } => ("Threshold", [440.0, 175.0]),
            CommandPanel::Process {
                kind: ProcessingCommand::Particles,
                ..
            } => ("Analyze Particles", [430.0, 225.0]),
            CommandPanel::Process { kind, .. } => (kind.name(), [370.0, 210.0]),
            CommandPanel::Duplicate { .. } => ("Duplicate", [350.0, 175.0]),
            CommandPanel::ZProject { .. } => ("Z Project", [350.0, 185.0]),
            CommandPanel::Scale { .. } => ("Set Scale", [370.0, 210.0]),
            CommandPanel::Measurements => ("Set Measurements", [540.0, 320.0]),
            CommandPanel::MergeChannels { .. } => ("Merge Channels", [370.0, 310.0]),
            CommandPanel::ArrangeChannels { .. } => ("Arrange Channels", [370.0, 160.0]),
        };
        let stack_available = target_window.is_some_and(|image| image.stack.planes().len() > 1);
        let (closed, apply, preview, auto_threshold_clicked, apply_threshold_mask) = ctx
            .show_viewport_immediate(
                ViewportId::from_hash_of(title),
                ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size(panel_size)
                    .with_position([620.0, 145.0]),
                |ui, _| {
                    panel_background(ui);
                    let mut preview = false;
                    let mut auto_threshold_clicked = false;
                    let mut apply_threshold_mask = false;
                    let mut custom_ok = None;
                    match &mut panel {
                        CommandPanel::Process {
                            kind,
                            a,
                            b,
                            stack,
                            threshold_method,
                            particles,
                        } => {
                            match kind {
                                ProcessingCommand::Threshold | ProcessingCommand::Mask => {
                                    ui.add(egui::DragValue::new(a).prefix("Lower "));
                                    ui.add(egui::DragValue::new(b).prefix("Upper "));
                                    if *kind == ProcessingCommand::Threshold {
                                        ui.horizontal(|ui| {
                                            preview = ui.button("Preview").clicked();
                                            auto_threshold_clicked = ui.button("Auto").clicked();
                                            apply_threshold_mask = ui.button("Apply").clicked();
                                            egui::ComboBox::from_id_salt("threshold_method")
                                                .width(84.0)
                                                .selected_text(auto_threshold_label(
                                                    *threshold_method,
                                                ))
                                                .show_ui(ui, |ui| {
                                                    for method in [
                                                        AutoThresholdMethod::Default,
                                                        AutoThresholdMethod::Otsu,
                                                        AutoThresholdMethod::Triangle,
                                                    ] {
                                                        ui.selectable_value(
                                                            threshold_method,
                                                            method,
                                                            auto_threshold_label(method),
                                                        );
                                                    }
                                                });
                                            if stack_available
                                                && ui
                                                    .checkbox(stack, "Process entire stack")
                                                    .changed()
                                                && let Some(image) = target_window
                                                && image.threshold.is_none()
                                            {
                                                let prev_range = if *stack {
                                                    finite_intensity_range(std::iter::once(
                                                        image.plane(),
                                                    ))
                                                } else {
                                                    finite_intensity_range(image.stack.planes())
                                                };
                                                if (*a, *b) == prev_range {
                                                    (*a, *b) = if *stack {
                                                        finite_intensity_range(image.stack.planes())
                                                    } else {
                                                        finite_intensity_range(std::iter::once(
                                                            image.plane(),
                                                        ))
                                                    };
                                                }
                                            }
                                        });
                                    }
                                }
                                ProcessingCommand::Particles => {
                                    let ok = ui
                                        .horizontal(|ui| {
                                            let left_ok = ui
                                                .vertical(|ui| {
                                                    ui.add(
                                                        egui::DragValue::new(a)
                                                            .prefix("Minimum area "),
                                                    );
                                                    ui.add(
                                                        egui::DragValue::new(b)
                                                            .prefix("Maximum area "),
                                                    );
                                                    if stack_available {
                                                        ui.checkbox(stack, "Process entire stack");
                                                    }
                                                    ui.button("OK").clicked()
                                                })
                                                .inner;
                                            ui.vertical(|ui| {
                                                ui.add(
                                                    egui::DragValue::new(
                                                        &mut particles.min_circularity,
                                                    )
                                                    .range(0.0..=1.0)
                                                    .speed(0.01)
                                                    .prefix("Min circularity "),
                                                );
                                                ui.add(
                                                    egui::DragValue::new(
                                                        &mut particles.max_circularity,
                                                    )
                                                    .range(0.0..=1.0)
                                                    .speed(0.01)
                                                    .prefix("Max circularity "),
                                                );
                                                ui.checkbox(
                                                    &mut particles.exclude_edges,
                                                    "Exclude on edges",
                                                );
                                                ui.checkbox(
                                                    &mut particles.include_holes,
                                                    "Include holes",
                                                );
                                                ui.checkbox(
                                                    &mut particles.add_to_manager,
                                                    "Add to Manager",
                                                );
                                                egui::ComboBox::from_label("Show")
                                                    .selected_text(particle_output_label(
                                                        particles.output,
                                                    ))
                                                    .show_ui(ui, |ui| {
                                                        for out in [
                                                            ParticleOutput::None,
                                                            ParticleOutput::Masks,
                                                            ParticleOutput::Outlines,
                                                        ] {
                                                            ui.selectable_value(
                                                                &mut particles.output,
                                                                out,
                                                                particle_output_label(out),
                                                            );
                                                        }
                                                    });
                                            });
                                            left_ok
                                        })
                                        .inner;
                                    custom_ok = Some(ok);
                                }
                                ProcessingCommand::Gaussian => {
                                    ui.add(egui::DragValue::new(a).prefix("Sigma ").speed(0.1));
                                }
                                ProcessingCommand::Median => {
                                    ui.add(egui::DragValue::new(a).prefix("Radius ").speed(0.1));
                                }
                                ProcessingCommand::Add
                                | ProcessingCommand::Subtract
                                | ProcessingCommand::Multiply
                                | ProcessingCommand::Divide => {
                                    ui.add(egui::DragValue::new(a).prefix("Value ").speed(0.25));
                                }
                                _ => {}
                            }
                            if stack_available
                                && *kind != ProcessingCommand::Threshold
                                && *kind != ProcessingCommand::Particles
                            {
                                ui.checkbox(stack, "Process entire stack");
                            }
                        }
                        CommandPanel::Duplicate {
                            title,
                            duplicate_stack,
                            range,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("Title");
                                ui.text_edit_singleline(title);
                            });
                            ui.checkbox(duplicate_stack, "Duplicate stack");
                            ui.add_enabled_ui(*duplicate_stack && target_slices > 1, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Slices");
                                    ui.text_edit_singleline(range);
                                });
                            });
                        }
                        CommandPanel::ZProject {
                            start_slice,
                            stop_slice,
                            method,
                        } => {
                            ui.add(
                                egui::DragValue::new(start_slice)
                                    .range(1..=target_slices)
                                    .prefix("Start slice "),
                            );
                            ui.add(
                                egui::DragValue::new(stop_slice)
                                    .range(1..=target_slices)
                                    .prefix("Stop slice "),
                            );
                            egui::ComboBox::from_label("Projection type")
                                .selected_text(projection_label(*method))
                                .show_ui(ui, |ui| {
                                    for variant in [
                                        ProjectionMethod::Max,
                                        ProjectionMethod::Min,
                                        ProjectionMethod::Average,
                                        ProjectionMethod::Sum,
                                        ProjectionMethod::StdDev,
                                        ProjectionMethod::Median,
                                    ] {
                                        ui.selectable_value(
                                            method,
                                            variant,
                                            projection_label(variant),
                                        );
                                    }
                                });
                        }
                        CommandPanel::Scale {
                            pixels,
                            distance,
                            aspect,
                            unit,
                        } => {
                            ui.add(
                                egui::DragValue::new(pixels)
                                    .prefix("Distance in pixels ")
                                    .speed(0.1),
                            );
                            ui.add(
                                egui::DragValue::new(distance)
                                    .prefix("Known distance ")
                                    .speed(0.1),
                            );
                            ui.add(
                                egui::DragValue::new(aspect)
                                    .prefix("Pixel aspect ratio ")
                                    .speed(0.05),
                            );
                            ui.horizontal(|ui| {
                                ui.label("Unit");
                                ui.text_edit_singleline(unit);
                            });
                        }
                        CommandPanel::Measurements => {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.checkbox(&mut self.columns.area, "Area");
                                    ui.checkbox(&mut self.columns.mean, "Mean gray value");
                                    ui.checkbox(&mut self.columns.std_dev, "Standard deviation");
                                    ui.checkbox(&mut self.columns.min_max, "Min & max gray value");
                                    ui.checkbox(&mut self.columns.median, "Median");
                                    ui.checkbox(&mut self.columns.mode, "Modal gray value");
                                    ui.checkbox(&mut self.columns.area_fraction, "Area fraction");
                                });
                                ui.vertical(|ui| {
                                    ui.checkbox(&mut self.columns.int_den, "Integrated density");
                                    ui.checkbox(&mut self.columns.raw_int_den, "RawIntDen");
                                    ui.checkbox(&mut self.columns.length, "Length");
                                    ui.checkbox(&mut self.columns.perimeter, "Perimeter");
                                    ui.checkbox(&mut self.columns.circularity, "Circularity");
                                    ui.checkbox(&mut self.columns.centroid, "Centroid");
                                    ui.checkbox(&mut self.columns.center_of_mass, "Center of mass");
                                });
                                ui.vertical(|ui| {
                                    ui.checkbox(
                                        &mut self.columns.bounding_rect,
                                        "Bounding rectangle",
                                    );
                                    ui.checkbox(&mut self.columns.feret, "Feret's diameter");
                                    ui.checkbox(
                                        &mut self.columns.shape_descriptors,
                                        "Shape descriptors",
                                    );
                                    ui.checkbox(&mut self.columns.skewness, "Skewness");
                                    ui.checkbox(&mut self.columns.kurtosis, "Kurtosis");
                                    ui.checkbox(&mut self.columns.display_label, "Display label");
                                    ui.checkbox(&mut self.columns.stack_position, "Stack position");
                                });
                            });
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut self.columns.limit_threshold,
                                    "Limit to threshold",
                                );
                                ui.checkbox(
                                    &mut self.columns.scientific_notation,
                                    "Scientific notation",
                                );
                                ui.add(
                                    egui::DragValue::new(&mut self.columns.decimals)
                                        .range(0..=12)
                                        .prefix("Decimals "),
                                );
                            });
                        }
                        CommandPanel::MergeChannels {
                            slots,
                            create_composite,
                            keep_sources,
                        } => {
                            const LABELS: [&str; 7] = [
                                "C1 (red)",
                                "C2 (green)",
                                "C3 (blue)",
                                "C4 (gray)",
                                "C5 (cyan)",
                                "C6 (magenta)",
                                "C7 (yellow)",
                            ];
                            for (index, label) in LABELS.iter().enumerate() {
                                let selected = slots[index]
                                    .and_then(|id| {
                                        merge_candidates
                                            .iter()
                                            .find(|(cid, _)| *cid == id)
                                            .map(|(_, name)| name.as_str())
                                    })
                                    .unwrap_or("*None*");
                                egui::ComboBox::from_label(*label)
                                    .selected_text(selected)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut slots[index], None, "*None*");
                                        for (cid, name) in &merge_candidates {
                                            ui.selectable_value(
                                                &mut slots[index],
                                                Some(*cid),
                                                name.as_str(),
                                            );
                                        }
                                    });
                            }
                            ui.checkbox(create_composite, "Create composite");
                            ui.checkbox(keep_sources, "Keep source images");
                        }
                        CommandPanel::ArrangeChannels { order } => {
                            ui.horizontal(|ui| {
                                ui.label("New order");
                                ui.text_edit_singleline(order);
                            });
                            ui.label("1-based comma-separated indices (e.g. 2,1)");
                        }
                    }
                    let apply = custom_ok.unwrap_or_else(|| ui.button("OK").clicked());
                    if let Some(name) = &target_name {
                        ui.label(name);
                    }
                    (
                        ui.input(|input| input.viewport().close_requested()),
                        apply,
                        preview,
                        auto_threshold_clicked,
                        apply_threshold_mask,
                    )
                },
            );
        if preview || auto_threshold_clicked || apply_threshold_mask || apply {
            let previous = self.active;
            if target.is_some() {
                self.active = target;
            }
            match &mut panel {
                CommandPanel::Process {
                    kind,
                    a,
                    b,
                    stack,
                    threshold_method,
                    particles,
                } => match kind {
                    ProcessingCommand::Threshold => {
                        if auto_threshold_clicked {
                            if let Ok((low, high)) =
                                self.compute_auto_threshold(ctx, *threshold_method)
                            {
                                *a = low;
                                *b = high;
                            }
                        } else if apply_threshold_mask {
                            let _ = self.apply_operation(
                                ctx,
                                Operation::Mask { low: *a, high: *b },
                                *stack,
                                true,
                                false,
                                false,
                            );
                        } else if *a <= *b && a.is_finite() && b.is_finite() {
                            if let Some(image) = self.active_image() {
                                image.threshold = Some((*a, *b));
                                update_texture(ctx, image);
                            }
                        } else {
                            self.report(Err("Threshold bounds must be finite and ordered".into()));
                        }
                    }
                    ProcessingCommand::Particles => {
                        let options = ParticleOptions {
                            min_area: *a,
                            max_area: *b,
                            min_circularity: particles.min_circularity,
                            max_circularity: particles.max_circularity,
                            exclude_edges: particles.exclude_edges,
                            include_holes: particles.include_holes,
                        };
                        let _ = self.run_analyze_particles(
                            ctx,
                            options,
                            particles.output,
                            particles.add_to_manager,
                            *stack,
                        );
                    }
                    _ => {
                        let operation = match kind {
                            ProcessingCommand::Gaussian => Operation::Gaussian(*a),
                            ProcessingCommand::Median => Operation::Median(*a),
                            ProcessingCommand::Add => Operation::Add(*a),
                            ProcessingCommand::Subtract => Operation::Add(-*a),
                            ProcessingCommand::Multiply => Operation::Multiply(*a),
                            ProcessingCommand::Divide => Operation::Divide(*a),
                            ProcessingCommand::Mask => Operation::Mask { low: *a, high: *b },
                            ProcessingCommand::Open => Operation::Open,
                            ProcessingCommand::Close => Operation::Close,
                            ProcessingCommand::FillHoles => Operation::FillHoles,
                            ProcessingCommand::Outline => Operation::Outline,
                            _ => unreachable!(),
                        };
                        let _ = self.apply_operation(
                            ctx,
                            operation,
                            *stack,
                            *kind == ProcessingCommand::Mask,
                            false,
                            false,
                        );
                    }
                },
                CommandPanel::Duplicate {
                    title,
                    duplicate_stack,
                    range,
                } => {
                    let _ = self.apply_duplicate(ctx, title, *duplicate_stack, range);
                }
                CommandPanel::ZProject {
                    start_slice,
                    stop_slice,
                    method,
                } => {
                    let _ = self.apply_z_project(ctx, *method, *start_slice, *stop_slice);
                }
                CommandPanel::Scale {
                    pixels,
                    distance,
                    aspect,
                    unit,
                } => {
                    if [*pixels, *distance, *aspect]
                        .into_iter()
                        .all(|value| value.is_finite() && value > 0.0)
                        && !unit.is_empty()
                        && unit.is_ascii()
                        && !unit.contains(['\r', '\n'])
                    {
                        let ratio = |value: f64| {
                            let denominator =
                                (1_000_000.0 / value.max(1.0)).round().max(1.0) as u32;
                            (
                                (value * f64::from(denominator)).round().max(1.0) as u32,
                                denominator,
                            )
                        };
                        if let Some(image) = self.active_image() {
                            image.stack.calibration = Some(Calibration {
                                pixels_per_unit_x: ratio(*pixels / *distance),
                                pixels_per_unit_y: ratio(*pixels / (*distance * *aspect)),
                                unit: unit.clone(),
                            });
                        }
                    } else {
                        self.report(Err("Scale values must be positive and the unit must be a single line of text".into()));
                    }
                }
                CommandPanel::Measurements => {}
                CommandPanel::MergeChannels {
                    slots,
                    create_composite,
                    keep_sources,
                } => {
                    let _ =
                        self.apply_merge_channels(ctx, *slots, *create_composite, *keep_sources);
                }
                CommandPanel::ArrangeChannels { order } => {
                    let _ = self.apply_arrange_channels(ctx, order);
                }
            }
            if target.is_some() && self.active == target {
                self.active = previous;
            }
        }
        if !closed && !apply && !apply_threshold_mask {
            self.command_panel = Some(panel);
        }
    }

    pub(super) fn run_analyze_particles(
        &mut self,
        ctx: &Context,
        options: ParticleOptions,
        output: ParticleOutput,
        add_to_manager: bool,
        stack: bool,
    ) -> Result<usize, String> {
        let Some(image_idx) = self
            .images
            .iter()
            .position(|image| Some(image.id) == self.active)
        else {
            return Err("No active image window".into());
        };
        let (source, title, selection, calibration, axes, indices, spacing, unit_str) = {
            let image = &self.images[image_idx];
            let indices: Vec<usize> = if stack {
                (0..image.stack.planes().len()).collect()
            } else {
                vec![image.current()]
            };
            (
                image.source.clone(),
                image.title(),
                image.selection(),
                image.stack.calibration.clone(),
                image.stack.axes,
                indices,
                image.stack.spacing,
                image.stack.unit.clone(),
            )
        };
        let unit = calibration
            .as_ref()
            .map_or("pixel^2".to_owned(), |c| format!("{}^2", c.unit));
        let mut rows = Vec::new();
        let mut out_planes = Vec::new();
        let mut added_rois = Vec::new();

        for index in indices {
            let plane = &self.images[image_idx].stack.planes()[index];
            let (particles, out_plane) = plane
                .analyze_particles(selection.as_ref(), calibration.as_ref(), &options, output)
                .map_err(|error| {
                    let msg = error.to_string();
                    self.report(Err(msg.clone()));
                    msg
                })?;
            if let Some(out_plane) = out_plane {
                out_planes.push(out_plane);
            }
            let channel = index % axes.channels + 1;
            let slice = index / axes.channels % axes.slices + 1;
            let frame = index / (axes.channels * axes.slices) + 1;
            for particle in particles {
                if add_to_manager {
                    added_rois.push((
                        particle.selection,
                        [channel as u32, slice as u32, frame as u32],
                    ));
                }
                rows.push(ResultsRow {
                    source: source.clone(),
                    title: title.clone(),
                    area: particle.area,
                    area_unit: unit.clone(),
                    length: None,
                    perimeter: Some(particle.perimeter),
                    circularity: Some(particle.circularity),
                    channel,
                    slice,
                    frame,
                    measurement: IntensityMeasurement {
                        roi: particle.bounds,
                        count: particle.count,
                        sum: particle.count as f64 * 255.0,
                        mean: 255.0,
                        min: 255.0,
                        max: 255.0,
                        std_dev: 0.0,
                    },
                    ..Default::default()
                });
            }
        }
        let count = rows.len();
        self.results.extend(rows);
        self.results_open = true;

        if !added_rois.is_empty() {
            let first_new = self.roi_entries.len();
            for (sel, pos) in added_rois {
                let number = self.roi_entries.len() + 1;
                self.roi_entries.push(ImagejRoi {
                    name: format!("Particle {number}"),
                    selection: sel,
                    position: pos,
                });
            }
            self.roi_manager_open = true;
            if self.roi_selected.is_none() {
                self.roi_selected = Some(first_new);
            }
        }

        if output != ParticleOutput::None && !out_planes.is_empty() {
            let mut out_stack = if stack {
                Stack::from_planes(out_planes, axes).map_err(|error| {
                    let msg = error.to_string();
                    self.report(Err(msg.clone()));
                    msg
                })?
            } else {
                Stack::from_plane(out_planes.into_iter().next().unwrap())
            };
            out_stack.calibration = calibration;
            if stack {
                out_stack.spacing = spacing;
                out_stack.unit = unit_str;
            }
            let out_title = match output {
                ParticleOutput::Masks => format!("Mask of {title}"),
                ParticleOutput::Outlines => format!("Drawing of {title}"),
                ParticleOutput::None => unreachable!(),
            };
            self.add_image(
                ctx,
                Opened {
                    source,
                    title: Some(out_title),
                    stack: out_stack,
                    roi: None,
                    contrast: Contrast::from_levels(0, 255),
                },
            );
        }

        self.report(Ok(format!("Found {count} particles")));
        Ok(count)
    }

    pub(super) fn plot(&mut self, is_profile: bool) {
        let Some(image) = self.active_image() else {
            return;
        };
        let plane = image.plane();
        let selection = image.selection();
        let calibration = image.stack.calibration.as_ref();
        let plot = if is_profile {
            selection
                .as_ref()
                .map(|selection| profile(plane, selection, calibration))
                .transpose()
                .map_err(|error| error.to_string())
                .and_then(|profile| {
                    profile.flatten().ok_or_else(|| {
                        "Select a straight line, segmented line, freehand line, or rectangle for Plot Profile".into()
                    })
                })
                .map(|profile| Plot {
                    title: "Plot Profile",
                    values: profile.values,
                    x_min: 0.0,
                    x_step: profile.step,
                    x_label: format!(
                        "Distance ({})",
                        calibration.map_or("pixels", |c| c.unit.as_str())
                    ),
                    y_label: "Intensity",
                    histogram: None,
                })
        } else {
            let image_id = image.id;
            let stack_available = image.stack.planes().len() > 1;
            histogram_with(plane, selection.as_ref(), 256, None)
                .map(|histogram| {
                    let controls = HistogramControls {
                        image_id,
                        bins: 256,
                        use_range: false,
                        min: histogram.min,
                        max: histogram.max,
                        stack: false,
                        stack_available,
                    };
                    histogram_plot(histogram, controls)
                })
                .map_err(|error| error.to_string())
        };
        match plot {
            Ok(plot) => self.plot = Some(plot),
            Err(error) => self.report(Err(error)),
        }
    }

    pub(super) fn render_plot(&mut self, ctx: &Context) {
        let Some(mut plot) = self.plot.take() else {
            return;
        };
        let window_width = if plot.histogram.is_some() {
            580.0
        } else {
            520.0
        };
        let mut recompute = false;
        let mut capture = self.capture.take();
        let plot_id = ViewportId::from_hash_of("plot");
        let closed = ctx.show_viewport_immediate(
            plot_id,
            ViewportBuilder::default()
                .with_title(plot.title)
                .with_inner_size([window_width, 340.0]),
            |ui, _| {
                panel_background(ui);
                let (area, _) = ui.allocate_exact_size(
                    vec2(
                        ui.available_width() - 12.0,
                        (ui.available_height() - 43.0).max(40.0),
                    ),
                    Sense::hover(),
                );
                let (min, max) = plot
                    .values
                    .iter()
                    .copied()
                    .filter(|value| value.is_finite())
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| {
                        (a.min(value), b.max(value))
                    });
                let y_span = (max - min).max(1.0);
                let color = Color32::from_rgb(28, 88, 134);
                let painter = ui.painter();
                let width = plot.values.len().saturating_sub(1).max(1) as f32;
                let mut previous = None;
                for (index, &value) in plot.values.iter().enumerate() {
                    if !value.is_finite() {
                        previous = None;
                        continue;
                    }
                    let point = pos2(
                        area.left() + area.width() * index as f32 / width,
                        area.bottom() - area.height() * ((value - min) / y_span) as f32,
                    );
                    if let Some(start) = previous {
                        painter.line_segment([start, point], Stroke::new(1.4, color));
                    } else {
                        painter.circle_filled(point, 1.0, color);
                    }
                    previous = Some(point);
                }
                let x_max = plot.x_min + plot.x_step * plot.values.len().saturating_sub(1) as f64;
                let y_range = if min.is_finite() {
                    format!("{min:.3} – {max:.3}")
                } else {
                    "No finite values".into()
                };
                ui.label(format!(
                    "{} {:.3} – {:.3}    {} {}",
                    plot.x_label, plot.x_min, x_max, plot.y_label, y_range
                ));
                ui.horizontal(|ui| {
                    if ui.button("Copy values").clicked() {
                        ui.ctx().copy_text(plot.to_tsv());
                    }
                    if let Some(controls) = &mut plot.histogram {
                        recompute |= ui
                            .add(
                                egui::DragValue::new(&mut controls.bins)
                                    .range(1..=65536)
                                    .prefix("Bins "),
                            )
                            .changed();
                        recompute |= ui.checkbox(&mut controls.use_range, "Range").changed();
                        if controls.use_range {
                            recompute |= ui
                                .add(
                                    egui::DragValue::new(&mut controls.min)
                                        .prefix("Min ")
                                        .speed(0.1),
                                )
                                .changed();
                            recompute |= ui
                                .add(
                                    egui::DragValue::new(&mut controls.max)
                                        .prefix("Max ")
                                        .speed(0.1),
                                )
                                .changed();
                        }
                        if controls.stack_available {
                            recompute |= ui.checkbox(&mut controls.stack, "Stack").changed();
                        }
                    }
                });
                super::automation::attach_capture(&mut capture, ui, plot_id);
                ui.input(|input| input.viewport().close_requested())
            },
        );
        self.capture = capture;
        if !closed {
            if recompute
                && let Some(controls) = &mut plot.histogram
                && let Some(image) = self
                    .images
                    .iter()
                    .find(|image| image.id == controls.image_id)
            {
                let selection = image.selection();
                let range = controls.use_range.then_some((controls.min, controls.max));
                let result = if controls.stack {
                    histogram_stack(&image.stack, selection.as_ref(), controls.bins, range)
                } else {
                    histogram_with(image.plane(), selection.as_ref(), controls.bins, range)
                };
                match result {
                    Ok(computed) => {
                        if !controls.use_range {
                            controls.min = computed.min;
                            controls.max = computed.max;
                        }
                        plot.values = computed
                            .counts
                            .into_iter()
                            .map(|count| count as f64)
                            .collect();
                        plot.x_min = computed.min;
                        plot.x_step = computed.bin_size;
                    }
                    Err(error) => self.report(Err(error.to_string())),
                }
            }
            self.plot = Some(plot);
        }
    }
}

fn display_range(plane: &Plane, black: u16, white: u16) -> (f64, f64) {
    if matches!(plane.samples(), Samples::Gray32(_)) {
        let (min, max) = plane
            .intensities()
            .filter(|value| value.is_finite())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| {
                (a.min(value), b.max(value))
            });
        if min <= max {
            let span = (max - min) / 65535.0;
            return (min + f64::from(black) * span, min + f64::from(white) * span);
        }
    }
    (f64::from(black), f64::from(white))
}

fn fill_plane_rgb(
    plane: &Plane,
    sel: Option<&Selection>,
    rgb: [u8; 3],
    outside: bool,
) -> Result<Plane, String> {
    if outside && sel.is_none() {
        return Err("Selection required for Clear Outside".into());
    }
    let is_gray = matches!(
        plane.pixel_type(),
        PixelType::Gray8 | PixelType::Gray16 | PixelType::Gray32
    );
    if is_gray && !outside && rgb == [255, 255, 255] {
        return plane
            .process(Operation::Fill(255.0), sel)
            .map_err(|e| e.to_string());
    }
    if is_gray && !outside && rgb == [0, 0, 0] {
        return plane
            .process(Operation::Clear(0.0), sel)
            .map_err(|e| e.to_string());
    }
    if is_gray && outside && rgb == [0, 0, 0] {
        return plane
            .process(Operation::ClearOutside(0.0), sel)
            .map_err(|e| e.to_string());
    }
    let w = plane.width();
    let h = plane.height();
    let mut samples = plane.samples().clone();
    let gray_u8 = ((u16::from(rgb[0]) + u16::from(rgb[1]) + u16::from(rgb[2]) + 1) / 3) as u8;
    let gray_u16 = u16::from(gray_u8) * 257;
    let gray_f32 = (f32::from(rgb[0]) + f32::from(rgb[1]) + f32::from(rgb[2])) / 3.0;
    let rgb16 = [
        u16::from(rgb[0]) * 257,
        u16::from(rgb[1]) * 257,
        u16::from(rgb[2]) * 257,
    ];
    for y in 0..h {
        for x in 0..w {
            let inside = sel.is_none_or(|s| s.contains(x, y));
            if inside == outside {
                continue;
            }
            let idx = y as usize * w as usize + x as usize;
            match &mut samples {
                Samples::Gray8(v) => v[idx] = gray_u8,
                Samples::Gray16(v) => v[idx] = gray_u16,
                Samples::Gray32(v) => v[idx] = gray_f32,
                Samples::Rgb8(v) => {
                    let p = idx * 3;
                    v[p..p + 3].copy_from_slice(&rgb);
                }
                Samples::Rgb16(v) => {
                    let p = idx * 3;
                    v[p..p + 3].copy_from_slice(&rgb16);
                }
                Samples::Rgba8(v) => {
                    let p = idx * 4;
                    v[p..p + 3].copy_from_slice(&rgb);
                }
                Samples::Rgba16(v) => {
                    let p = idx * 4;
                    v[p..p + 3].copy_from_slice(&rgb16);
                }
            }
        }
    }
    Plane::from_samples(w, h, samples).map_err(|e| e.to_string())
}

fn draw_grid_on_rgb8(
    plane: &mut Plane,
    style: state::GridStyle,
    area_per_point: f64,
    rgb: [u8; 3],
) {
    let w = plane.width();
    let h = plane.height();
    if w == 0 || h == 0 || !area_per_point.is_finite() || area_per_point <= 0.0 {
        return;
    }
    let step = area_per_point.sqrt().round().max(4.0) as u32;
    let mut samples = plane.samples().clone();
    let Samples::Rgb8(buf) = &mut samples else {
        return;
    };
    let mut paint = |x: u32, y: u32| {
        if x < w && y < h {
            let p = (y as usize * w as usize + x as usize) * 3;
            buf[p..p + 3].copy_from_slice(&rgb);
        }
    };
    match style {
        state::GridStyle::Lines => {
            for x in (0..w).step_by(step as usize) {
                for y in 0..h {
                    paint(x, y);
                }
            }
            for y in (0..h).step_by(step as usize) {
                for x in 0..w {
                    paint(x, y);
                }
            }
        }
        state::GridStyle::HorizontalLines => {
            for y in (0..h).step_by(step as usize) {
                for x in 0..w {
                    paint(x, y);
                }
            }
        }
        state::GridStyle::Crosses => {
            let half = (step / 6).clamp(2, 6);
            for y in (step / 2..h).step_by(step as usize) {
                for x in (step / 2..w).step_by(step as usize) {
                    for d in 0..=half {
                        paint(x.saturating_add(d), y);
                        paint(x.saturating_sub(d), y);
                        paint(x, y.saturating_add(d));
                        paint(x, y.saturating_sub(d));
                    }
                }
            }
        }
        state::GridStyle::Points => {
            for y in (step / 2..h).step_by(step as usize) {
                for x in (step / 2..w).step_by(step as usize) {
                    paint(x, y);
                    paint(x + 1, y);
                    paint(x, y + 1);
                    paint(x + 1, y + 1);
                }
            }
        }
    }
    if let Ok(updated) = Plane::from_samples(w, h, samples) {
        *plane = updated;
    }
}

fn blend_image_overlay_rgb8(dst: &mut Plane, overlay: &Plane, origin: [u32; 2], opacity: f32) {
    let dw = dst.width();
    let dh = dst.height();
    let ow = overlay.width();
    let oh = overlay.height();
    let alpha = opacity.clamp(0.0, 1.0);
    if dw == 0 || dh == 0 || ow == 0 || oh == 0 || alpha <= 0.0 {
        return;
    }
    let mut samples = dst.samples().clone();
    let Samples::Rgb8(buf) = &mut samples else {
        return;
    };
    let copy_w = ow.min(dw.saturating_sub(origin[0]));
    let copy_h = oh.min(dh.saturating_sub(origin[1]));
    for y in 0..copy_h {
        for x in 0..copy_w {
            let Some(px) = overlay.sample(x, y) else {
                continue;
            };
            let [sr, sg, sb, sa] = match px {
                Pixel::Gray(v) => {
                    let b = if overlay.pixel_type() == PixelType::Gray16 {
                        (v >> 8) as u8
                    } else {
                        v.min(255) as u8
                    };
                    [b, b, b, 255]
                }
                Pixel::Float(v) => {
                    let b = if v.is_finite() {
                        v.clamp(0.0, 255.0).round() as u8
                    } else {
                        0
                    };
                    [b, b, b, 255]
                }
                Pixel::Rgb([r, g, b]) => [r, g, b, 255],
                Pixel::Rgb16([r, g, b]) => [(r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8, 255],
                Pixel::Rgba8([r, g, b, a]) => [r, g, b, a],
                Pixel::Rgba16([r, g, b, a]) => [
                    (r >> 8) as u8,
                    (g >> 8) as u8,
                    (b >> 8) as u8,
                    (a >> 8) as u8,
                ],
            };
            let w_alpha = alpha * (f32::from(sa) / 255.0);
            let di = ((origin[1] + y) as usize * dw as usize + (origin[0] + x) as usize) * 3;
            buf[di] = ((1.0 - w_alpha) * f32::from(buf[di]) + w_alpha * f32::from(sr))
                .round()
                .clamp(0.0, 255.0) as u8;
            buf[di + 1] = ((1.0 - w_alpha) * f32::from(buf[di + 1]) + w_alpha * f32::from(sg))
                .round()
                .clamp(0.0, 255.0) as u8;
            buf[di + 2] = ((1.0 - w_alpha) * f32::from(buf[di + 2]) + w_alpha * f32::from(sb))
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
    if let Ok(updated) = Plane::from_samples(dw, dh, samples) {
        *dst = updated;
    }
}

fn fill_selection_rgba_rgb8(plane: &mut Plane, sel: &Selection, fill: [u8; 4]) {
    let w = plane.width();
    let h = plane.height();
    let a = f32::from(fill[3]) / 255.0;
    if w == 0 || h == 0 || a <= 0.0 {
        return;
    }
    let Some(bounds) = sel.bounds() else {
        return;
    };
    let mut samples = plane.samples().clone();
    let Samples::Rgb8(buf) = &mut samples else {
        return;
    };
    let xe = bounds.x1.min(w);
    let ye = bounds.y1.min(h);
    for y in bounds.y0..ye {
        for x in bounds.x0..xe {
            if sel.contains(x, y) {
                let p = (y as usize * w as usize + x as usize) * 3;
                for ch in 0..3 {
                    buf[p + ch] = ((1.0 - a) * f32::from(buf[p + ch]) + a * f32::from(fill[ch]))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    if let Ok(updated) = Plane::from_samples(w, h, samples) {
        *plane = updated;
    }
}

fn copy_stack_metadata(dst: &mut Stack, src: &Stack) {
    dst.spacing = src.spacing;
    dst.unit = src.unit.clone();
    dst.calibration = src.calibration.clone();
}

impl Desktop {
    pub(super) fn apply_color_fill(
        &mut self,
        ctx: &Context,
        rgb: [u8; 3],
        selection: Option<Selection>,
        outside: bool,
    ) {
        let max_steps = self.options.undo_max_steps.max(1);
        let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
        let Some(image) = self.active_image() else {
            return;
        };
        match fill_plane_rgb(image.plane(), selection.as_ref(), rgb, outside) {
            Ok(updated) => {
                image.replace_planes_capped(
                    vec![(image.current(), updated)],
                    false,
                    max_steps,
                    max_bytes,
                );
                update_texture(ctx, image);
            }
            Err(err) => self.report(Err(err)),
        }
    }

    pub(super) fn apply_plane_filter(
        &mut self,
        ctx: &Context,
        stack: bool,
        reset_contrast: bool,
        whole_image: bool,
        op: impl Fn(&Plane, Option<&Selection>) -> Result<Plane, ImageError>,
    ) -> Result<(), String> {
        let max_steps = self.options.undo_max_steps.max(1);
        let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
        let Some(image) = self.active_image() else {
            return Err("No active image window".into());
        };
        let selection = if whole_image { None } else { image.selection() };
        let changes: Result<Vec<(usize, Plane)>, _> = if stack {
            image
                .stack
                .planes()
                .iter()
                .enumerate()
                .map(|(index, plane)| op(plane, selection.as_ref()).map(|p| (index, p)))
                .collect()
        } else {
            op(image.plane(), selection.as_ref()).map(|p| vec![(image.current(), p)])
        };
        match changes {
            Ok(changes) => {
                image.replace_planes_capped(changes, reset_contrast, max_steps, max_bytes);
                if whole_image {
                    image.roi = None;
                    image.selection = None;
                    image.canvas.fit();
                }
                update_texture(ctx, image);
                Ok(())
            }
            Err(error) => {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                Err(msg)
            }
        }
    }

    pub(super) fn apply_binary_repeated(&mut self, ctx: &Context, op: Operation) {
        let iters = self.options.binary_iterations.max(1);
        let _ = self.apply_plane_filter(ctx, false, false, true, |plane, sel| {
            let mut cur = plane.clone();
            for _ in 0..iters {
                cur = cur.process(op, sel)?;
            }
            Ok(cur)
        });
    }

    pub(super) fn convert_image_type(&mut self, ctx: &Context, target: menus::ImageTypeTarget) {
        match target {
            menus::ImageTypeTarget::Gray8 => {
                self.edit(ctx, EditCommand::To8);
                if let Some(image) = self.active_image()
                    && image.stack.axes.channels > 1
                {
                    image.refresh_channel_contrasts();
                    update_texture(ctx, image);
                }
            }
            menus::ImageTypeTarget::Gray16 => {
                self.edit(ctx, EditCommand::To16);
                if let Some(image) = self.active_image()
                    && image.stack.axes.channels > 1
                {
                    image.refresh_channel_contrasts();
                    update_texture(ctx, image);
                }
            }
            menus::ImageTypeTarget::Gray32 => {
                self.edit(ctx, EditCommand::To32);
                if let Some(image) = self.active_image()
                    && image.stack.axes.channels > 1
                {
                    image.refresh_channel_contrasts();
                    update_texture(ctx, image);
                }
            }
            menus::ImageTypeTarget::Color8 => {
                self.edit(ctx, EditCommand::To8);
                if let Some(image) = self.active_image() {
                    let lut = state::LutChoice::Builtin(LutId::Rgb332);
                    image.sync_channel_metadata();
                    if let Some(slot) = image.channel_luts.get_mut(image.channel) {
                        *slot = lut.clone();
                    }
                    image.lut = lut;
                    image.color_mode = ColorMode::Color;
                    update_texture(ctx, image);
                }
                self.report(Ok("Converted to 8-bit Color".into()));
            }
            menus::ImageTypeTarget::RgbColor => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let (black, white) = image.contrast.levels();
                let table = image.lut.table();
                match convert_stack_to_rgb8(&image.stack, black, white, &table) {
                    Ok(rgb_stack) => {
                        image.stack = rgb_stack;
                        image.channel = 0;
                        image.color_mode = ColorMode::Color;
                        image.channel_luts = vec![state::LutChoice::default()];
                        image.lut = state::LutChoice::default();
                        image.channel_enabled = vec![true];
                        image.contrast = Contrast::for_stack(&image.stack);
                        image.original_contrast = image.contrast;
                        image.refresh_channel_contrasts();
                        image.clear_history();
                        image.dirty = true;
                        update_texture(ctx, image);
                        self.report(Ok("Converted to RGB Color".into()));
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            menus::ImageTypeTarget::RgbStack => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match rgb_to_rgb_stack(&image.stack) {
                    Ok(out) => {
                        image.stack = out;
                        image.channel = 0;
                        image.slice = 0;
                        image.color_mode = ColorMode::Grayscale;
                        image.channel_luts = vec![state::LutChoice::default()];
                        image.lut = state::LutChoice::default();
                        image.channel_enabled = vec![true];
                        image.contrast = Contrast::for_stack(&image.stack);
                        image.original_contrast = image.contrast;
                        image.refresh_channel_contrasts();
                        image.clear_history();
                        image.dirty = true;
                        update_texture(ctx, image);
                        self.report(Ok("Converted to RGB Stack".into()));
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            menus::ImageTypeTarget::HsbStack => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match rgb_to_hsb_stack(&image.stack) {
                    Ok(out) => {
                        image.stack = out;
                        image.channel = 0;
                        image.slice = 0;
                        image.color_mode = ColorMode::Grayscale;
                        image.channel_luts = vec![state::LutChoice::default()];
                        image.lut = state::LutChoice::default();
                        image.channel_enabled = vec![true];
                        image.contrast = Contrast::for_stack(&image.stack);
                        image.original_contrast = image.contrast;
                        image.refresh_channel_contrasts();
                        image.clear_history();
                        image.dirty = true;
                        update_texture(ctx, image);
                        self.report(Ok("Converted to HSB Stack".into()));
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
        }
    }

    pub(super) fn measure_extended_row(&mut self) {
        let limit_thresh = self.columns.limit_threshold;
        let Some(image) = self.active_image() else {
            return;
        };
        let plane = image.plane();
        let selection = image.selection();
        let cal = image.stack.calibration.as_ref();
        let intensity_cal = image.intensity_calibration.clone();
        let thresh = if limit_thresh { image.threshold } else { None };
        match measure_extended(plane, selection.as_ref(), cal, thresh) {
            Ok(ext) => {
                let cal_val = |v: f64| intensity_cal.as_ref().map_or(v, |ic| ic.apply(v));
                let mean_cal = cal_val(ext.mean);
                let min_cal = cal_val(ext.min);
                let max_cal = cal_val(ext.max);
                let mode_cal = cal_val(ext.mode);
                let median_cal = cal_val(ext.median);
                let int_den_cal = if intensity_cal.is_some() {
                    ext.area * mean_cal
                } else {
                    ext.int_den
                };
                let fallback_sel = selection.clone().unwrap_or(Selection::Rectangle(RectRoi {
                    x0: 0,
                    y0: 0,
                    x1: plane.width(),
                    y1: plane.height(),
                }));
                let sum = ext.raw_int_den;
                let row = ResultsRow {
                    source: image.source.clone(),
                    title: image.title(),
                    measurement: IntensityMeasurement {
                        roi: RectRoi {
                            x0: ext.bounding_rect[0].round().max(0.0) as u32,
                            y0: ext.bounding_rect[1].round().max(0.0) as u32,
                            x1: (ext.bounding_rect[0] + ext.bounding_rect[2])
                                .round()
                                .max(0.0) as u32,
                            y1: (ext.bounding_rect[1] + ext.bounding_rect[3])
                                .round()
                                .max(0.0) as u32,
                        },
                        count: ext.count,
                        sum,
                        mean: mean_cal,
                        min: min_cal,
                        max: max_cal,
                        std_dev: ext.std_dev,
                    },
                    channel: image.channel + 1,
                    slice: image.slice + 1,
                    frame: image.frame + 1,
                    area: ext.area,
                    area_unit: cal.map_or("pixel^2".into(), |c| format!("{}^2", c.unit)),
                    length: line_length(&fallback_sel, cal),
                    perimeter: (ext.perimeter > 0.0).then_some(ext.perimeter),
                    circularity: (ext.circularity > 0.0).then_some(ext.circularity),
                    mode: Some(mode_cal),
                    median: Some(median_cal),
                    centroid_x: Some(ext.centroid[0]),
                    centroid_y: Some(ext.centroid[1]),
                    xm: Some(ext.center_of_mass[0]),
                    ym: Some(ext.center_of_mass[1]),
                    bx: Some(ext.bounding_rect[0]),
                    by: Some(ext.bounding_rect[1]),
                    major: Some(ext.major),
                    minor: Some(ext.minor),
                    angle: ext.angle_deg.or(Some(ext.ellipse_angle)),
                    aspect_ratio: Some(ext.aspect_ratio),
                    roundness: Some(ext.roundness),
                    solidity: Some(ext.solidity),
                    feret: Some(ext.feret),
                    min_feret: Some(ext.min_feret),
                    feret_angle: Some(ext.feret_angle),
                    int_den: Some(int_den_cal),
                    raw_int_den: Some(ext.raw_int_den),
                    skewness: Some(ext.skewness),
                    kurtosis: Some(ext.kurtosis),
                    area_fraction: Some(ext.area_fraction),
                    label: Some(format!(
                        "{}:{}:{}:{}",
                        image.title(),
                        image.channel + 1,
                        image.slice + 1,
                        image.frame + 1
                    )),
                };
                self.results.push(row);
                self.results_open = true;
                self.status = format!("Measured row {}", self.results.len());
                self.error = false;
            }
            Err(error) => self.report(Err(error.to_string())),
        }
    }

    pub(super) fn summarize_results(&mut self) {
        if self.results.is_empty() {
            self.report(Err("Results table is empty".into()));
            return;
        }
        let n = self.results.len() as f64;
        let mean_area = self.results.iter().map(|r| r.area).sum::<f64>() / n;
        let mean_val = self.results.iter().map(|r| r.measurement.mean).sum::<f64>() / n;
        let min_val = self
            .results
            .iter()
            .map(|r| r.measurement.min)
            .fold(f64::INFINITY, f64::min);
        let max_val = self
            .results
            .iter()
            .map(|r| r.measurement.max)
            .fold(f64::NEG_INFINITY, f64::max);
        let sd_val = if self.results.len() > 1 {
            let var = self
                .results
                .iter()
                .map(|r| (r.measurement.mean - mean_val).powi(2))
                .sum::<f64>()
                / (n - 1.0);
            var.sqrt()
        } else {
            0.0
        };
        let unit = self
            .results
            .first()
            .map(|r| r.area_unit.clone())
            .unwrap_or_else(|| "pixel^2".into());
        let mk_row = |name: &str, area: f64, mean: f64, min: f64, max: f64, sd: f64| ResultsRow {
            source: PathBuf::new(),
            title: name.into(),
            measurement: IntensityMeasurement {
                roi: RectRoi {
                    x0: 0,
                    y0: 0,
                    x1: 0,
                    y1: 0,
                },
                count: 0,
                sum: 0.0,
                mean,
                min,
                max,
                std_dev: sd,
            },
            channel: 0,
            slice: 0,
            frame: 0,
            area,
            area_unit: unit.clone(),
            label: Some(name.into()),
            ..Default::default()
        };
        let min_area = self
            .results
            .iter()
            .map(|r| r.area)
            .fold(f64::INFINITY, f64::min);
        let max_area = self
            .results
            .iter()
            .map(|r| r.area)
            .fold(f64::NEG_INFINITY, f64::max);
        let sd_area = if self.results.len() > 1 {
            let var = self
                .results
                .iter()
                .map(|r| (r.area - mean_area).powi(2))
                .sum::<f64>()
                / (n - 1.0);
            var.sqrt()
        } else {
            0.0
        };
        self.results.push(mk_row(
            "Mean", mean_area, mean_val, min_val, max_val, sd_val,
        ));
        self.results
            .push(mk_row("SD", sd_area, sd_val, 0.0, 0.0, 0.0));
        self.results
            .push(mk_row("Min", min_area, min_val, min_val, min_val, 0.0));
        self.results
            .push(mk_row("Max", max_area, max_val, max_val, max_val, 0.0));
        self.results_open = true;
        self.report(Ok(format!("Summarized {} rows", n as usize)));
    }

    pub(super) fn show_distribution_plot(
        &mut self,
        column: dialogs::DistributionColumn,
        bins: usize,
        range: Option<(f64, f64)>,
    ) {
        let values: Vec<f64> = self
            .results
            .iter()
            .filter_map(|row| match column {
                dialogs::DistributionColumn::Area => Some(row.area),
                dialogs::DistributionColumn::Mean => Some(row.measurement.mean),
                dialogs::DistributionColumn::Min => Some(row.measurement.min),
                dialogs::DistributionColumn::Max => Some(row.measurement.max),
                dialogs::DistributionColumn::StdDev => Some(row.measurement.std_dev),
                dialogs::DistributionColumn::Length => row.length,
                dialogs::DistributionColumn::Perimeter => row.perimeter,
                dialogs::DistributionColumn::Circularity => row.circularity,
            })
            .filter(|v| v.is_finite())
            .collect();
        if values.is_empty() {
            self.report(Err("No finite measurement values for Distribution".into()));
            return;
        }
        let bins = bins.clamp(1, 256);
        let (lo, hi) = range.unwrap_or_else(|| {
            let min = values.iter().copied().fold(f64::INFINITY, f64::min);
            let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if max <= min {
                (min, min + 1.0)
            } else {
                (min, max)
            }
        });
        let span = (hi - lo).max(1e-9);
        let step = span / bins as f64;
        let mut counts = vec![0.0_f64; bins];
        for v in values {
            if v < lo || v > hi {
                continue;
            }
            let idx = (((v - lo) / span) * bins as f64)
                .floor()
                .clamp(0.0, (bins - 1) as f64) as usize;
            counts[idx] += 1.0;
        }
        self.plot = Some(Plot {
            title: "Distribution",
            values: counts,
            x_min: lo,
            x_step: step,
            x_label: format!("{column:?}"),
            y_label: "Count",
            histogram: None,
        });
        self.report(Ok(format!("Plotted {column:?} distribution ({bins} bins)")));
    }

    pub(super) fn show_z_axis_profile_plot(&mut self) {
        let Some(image) = self.active_image() else {
            return;
        };
        let sel = image.selection();
        match z_axis_profile(&image.stack, sel.as_ref(), image.channel, image.frame) {
            Ok(prof) => {
                self.plot = Some(Plot {
                    title: "Z-axis Profile",
                    values: prof.values,
                    x_min: 1.0,
                    x_step: 1.0,
                    x_label: "Slice".into(),
                    y_label: "Mean Intensity",
                    histogram: None,
                });
            }
            Err(e) => self.report(Err(e.to_string())),
        }
    }

    pub(super) fn flatten_active_overlay(&mut self, ctx: &Context) {
        let max_steps = self.options.undo_max_steps.max(1);
        let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
        let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active) else {
            return;
        };
        let (width, height, cal, title, source, is_single_non_comp) = {
            let win = &self.images[idx];
            let p = win.plane();
            (
                p.width(),
                p.height(),
                win.stack.calibration.clone(),
                win.title(),
                win.source.clone(),
                win.stack.planes().len() == 1 && !win.is_composite(),
            )
        };
        let mut rgb_plane = {
            let win = &self.images[idx];
            if win.is_composite() {
                let channels: Vec<(&Plane, Contrast, CanvasLut)> = (0..win.stack.axes.channels)
                    .filter(|&c| win.channel_enabled.get(c).copied().unwrap_or(true))
                    .map(|c| {
                        let p = win
                            .stack
                            .plane(c, win.slice, win.frame)
                            .expect("valid C/Z/T");
                        let ct = win
                            .channel_contrasts
                            .get(c)
                            .copied()
                            .unwrap_or(win.contrast);
                        let lut = win
                            .channel_luts
                            .get(c)
                            .map(lut_choice_to_canvas)
                            .unwrap_or_else(|| CanvasLut::from_lut(Lut::default_composite(c)));
                        (p, ct, lut)
                    })
                    .collect();
                render_composite_plane_rgb8_luts(width, height, &channels)
            } else {
                let lut = match win.color_mode {
                    ColorMode::Grayscale => CanvasLut::from_lut_id(LutId::Grays),
                    ColorMode::Color | ColorMode::Composite => win
                        .channel_luts
                        .get(win.channel)
                        .map(lut_choice_to_canvas)
                        .unwrap_or_else(|| CanvasLut::from_lut_id(LutId::Grays)),
                };
                render_composite_plane_rgb8_luts(width, height, &[(win.plane(), win.contrast, lut)])
            }
        };
        let items = self.images[idx].overlay.items.clone();
        let show_labels = self.images[idx].overlay.show_labels;
        let cur_lut_table = self.images[idx].lut.table();
        for item in &items {
            match item {
                state::OverlayItem::Roi {
                    selection,
                    stroke,
                    width: lw,
                    fill,
                    label,
                } => {
                    if let Some(rgba) = fill {
                        fill_selection_rgba_rgb8(&mut rgb_plane, selection, *rgba);
                    }
                    draw_selection_outline(&mut rgb_plane, selection, *stroke, (*lw).max(1));
                    if show_labels
                        && let Some(lbl) = label
                        && let Some(b) = selection.bounds()
                    {
                        draw_bitmap_text(&mut rgb_plane, b.x0, b.y0, lbl, 1, *stroke);
                    }
                }
                state::OverlayItem::Text {
                    pos,
                    text,
                    scale,
                    color,
                } => {
                    let x = pos[0]
                        .round()
                        .clamp(0.0, f64::from(width.saturating_sub(1)))
                        as u32;
                    let y = pos[1]
                        .round()
                        .clamp(0.0, f64::from(height.saturating_sub(1)))
                        as u32;
                    draw_bitmap_text(&mut rgb_plane, x, y, text, (*scale).max(1), *color);
                }
                state::OverlayItem::Arrow {
                    start,
                    end,
                    width: aw,
                    head_size,
                    color,
                } => {
                    draw_arrow(
                        &mut rgb_plane,
                        *start,
                        *end,
                        (*aw).max(1),
                        *head_size,
                        *color,
                    );
                }
                state::OverlayItem::ScaleBar(opts) => {
                    draw_scale_bar(&mut rgb_plane, cal.as_ref(), opts);
                }
                state::OverlayItem::CalibrationBar { min, max, location } => {
                    draw_calibration_bar(&mut rgb_plane, *min, *max, &cur_lut_table, *location);
                }
                state::OverlayItem::Grid {
                    style,
                    area_per_point,
                    color,
                } => {
                    draw_grid_on_rgb8(&mut rgb_plane, *style, *area_per_point, *color);
                }
                state::OverlayItem::ImageOverlay {
                    plane,
                    origin,
                    opacity,
                } => {
                    blend_image_overlay_rgb8(&mut rgb_plane, plane, *origin, *opacity);
                }
            }
        }
        if is_single_non_comp {
            let win = &mut self.images[idx];
            win.replace_planes_capped(vec![(0, rgb_plane)], true, max_steps, max_bytes);
            win.overlay.clear();
            win.color_mode = ColorMode::Color;
            win.channel_luts = vec![state::LutChoice::default()];
            win.lut = state::LutChoice::default();
            win.contrast = Contrast::from_levels(0, 255);
            win.original_contrast = win.contrast;
            win.refresh_channel_contrasts();
            update_texture(ctx, win);
        } else {
            let mut stack = Stack::from_plane(rgb_plane);
            stack.calibration = cal;
            self.add_image(
                ctx,
                Opened {
                    source,
                    title: Some(format!("{title} (flattened)")),
                    stack,
                    roi: None,
                    contrast: Contrast::from_levels(0, 255),
                },
            );
        }
        self.report(Ok("Flattened overlay".into()));
    }

    pub(super) fn replace_active_stack(&mut self, ctx: &Context, new_stack: Stack, label: &str) {
        let Some(image) = self.active_image() else {
            return;
        };
        let prev_luts = image.channel_luts.clone();
        let prev_enabled = image.channel_enabled.clone();
        let prev_mode = image.color_mode;
        image.stack = new_stack;
        image.channel = image
            .channel
            .min(image.stack.axes.channels.saturating_sub(1));
        image.slice = image.slice.min(image.stack.axes.slices.saturating_sub(1));
        image.frame = image.frame.min(image.stack.axes.frames.saturating_sub(1));
        if image.stack.axes.channels == prev_luts.len() && !prev_luts.is_empty() {
            image.channel_luts = prev_luts;
            image.channel_enabled = prev_enabled;
            image.color_mode = prev_mode;
        } else {
            image.channel_luts = (0..image.stack.axes.channels.max(1))
                .map(|c| {
                    if image.stack.axes.channels == 1 {
                        state::LutChoice::default()
                    } else {
                        default_composite_lut(c)
                    }
                })
                .collect();
            image.channel_enabled = vec![true; image.stack.axes.channels.max(1)];
            image.color_mode = if image.stack.axes.channels > 1 {
                ColorMode::Composite
            } else {
                ColorMode::Color
            };
        }
        image.contrast = Contrast::for_stack(&image.stack);
        image.original_contrast = image.contrast;
        image.refresh_channel_contrasts();
        image.roi = None;
        image.selection = None;
        image.clear_history();
        image.dirty = true;
        image.canvas.fit();
        update_texture(ctx, image);
        self.report(Ok(label.to_owned()));
    }

    pub(super) fn apply_extended_dialog(
        &mut self,
        ctx: &Context,
        apply: dialogs::ExtendedDialogApply,
    ) {
        use dialogs::ExtendedDialogApply as Apply;
        match apply {
            Apply::Scale {
                width,
                height,
                interpolation,
                process_stack,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                if process_stack || image.stack.planes().len() == 1 {
                    match resize_stack(&image.stack, width, height, interpolation) {
                        Ok(out) => self.replace_active_stack(
                            ctx,
                            out,
                            &format!("Scaled to {width}x{height}"),
                        ),
                        Err(e) => self.report(Err(e.to_string())),
                    }
                } else {
                    match resize_plane(image.plane(), width, height, interpolation) {
                        Ok(p) => {
                            let title = format!("{} ({width}x{height})", image.title());
                            let source = image.source.clone();
                            let contrast = Contrast::for_plane(&p);
                            self.add_image(
                                ctx,
                                Opened {
                                    source,
                                    title: Some(title),
                                    stack: Stack::from_plane(p),
                                    roi: None,
                                    contrast,
                                },
                            );
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Apply::CanvasSize {
                width,
                height,
                anchor,
                fill,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let res = if image.stack.planes().len() == 1 {
                    canvas_size_plane(image.plane(), width, height, anchor, fill)
                        .map(Stack::from_plane)
                } else {
                    canvas_size_stack(&image.stack, width, height, anchor, fill)
                };
                match res {
                    Ok(mut out) => {
                        let old_cal = image.stack.calibration.clone();
                        let old_spacing = image.stack.spacing;
                        let old_unit = image.stack.unit.clone();
                        out.calibration = old_cal;
                        out.spacing = old_spacing;
                        out.unit = old_unit;
                        self.replace_active_stack(
                            ctx,
                            out,
                            &format!("Canvas size {width}x{height}"),
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::RotateArbitrary {
                angle_deg,
                interpolation,
                enlarge,
                fill,
                process_stack,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                if enlarge || process_stack {
                    match rotate_stack_arbitrary(
                        &image.stack,
                        angle_deg,
                        interpolation,
                        enlarge,
                        fill,
                    ) {
                        Ok(mut out) => {
                            copy_stack_metadata(&mut out, &image.stack);
                            self.replace_active_stack(
                                ctx,
                                out,
                                &format!("Rotated {angle_deg:.1} deg"),
                            );
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                } else {
                    let _ = self.apply_plane_filter(ctx, false, false, true, |plane, _| {
                        rotate_plane_arbitrary(plane, angle_deg, interpolation, false, fill)
                    });
                }
            }
            Apply::Translate {
                dx,
                dy,
                interpolation,
                fill,
                process_stack,
            } => {
                if process_stack {
                    let Some(image) = self.active_image() else {
                        return;
                    };
                    match translate_stack(&image.stack, dx, dy, interpolation, fill) {
                        Ok(mut out) => {
                            copy_stack_metadata(&mut out, &image.stack);
                            self.replace_active_stack(ctx, out, "Translated stack");
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                } else {
                    let _ = self.apply_plane_filter(ctx, false, false, true, |plane, _| {
                        translate_plane(plane, dx, dy, interpolation, fill)
                    });
                }
            }
            Apply::Bin { bx, by, bz, method } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match bin_stack(&image.stack, bx, by, bz, method) {
                    Ok(out) => self.replace_active_stack(ctx, out, "Binned stack"),
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::NewHyperstack {
                title,
                kind,
                width,
                height,
                channels,
                slices,
                frames,
                composite,
                fill_label,
            } => {
                let c = channels.max(1);
                let z = slices.max(1);
                let t = frames.max(1);
                let total = match c.checked_mul(z).and_then(|v| v.checked_mul(t)) {
                    Some(n) => n,
                    None => {
                        self.report(Err("Hyperstack dimensions overflow".into()));
                        return;
                    }
                };
                let mut planes = Vec::with_capacity(total);
                for ti in 0..t {
                    for zi in 0..z {
                        for ci in 0..c {
                            let val = if fill_label {
                                (((ci * 50 + zi * 15 + ti * 5) % 240) + 10) as u16
                            } else {
                                0
                            };
                            match Plane::blank(width, height, kind, val) {
                                Ok(mut p) => {
                                    if fill_label {
                                        draw_bitmap_text(
                                            &mut p,
                                            4,
                                            4,
                                            &format!("c{}/z{}/t{}", ci + 1, zi + 1, ti + 1),
                                            1,
                                            [255, 255, 255],
                                        );
                                    }
                                    planes.push(p);
                                }
                                Err(e) => {
                                    self.report(Err(e.to_string()));
                                    return;
                                }
                            }
                        }
                    }
                }
                match Stack::from_planes(
                    planes,
                    Axes {
                        channels: c,
                        slices: z,
                        frames: t,
                    },
                ) {
                    Ok(stack) => {
                        let contrast = Contrast::for_stack(&stack);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack,
                                roi: None,
                                contrast,
                            },
                        );
                        if let Some(win) = self.images.last_mut() {
                            win.color_mode = if composite && c > 1 {
                                ColorMode::Composite
                            } else if c > 1 {
                                ColorMode::Grayscale
                            } else {
                                ColorMode::Color
                            };
                            update_texture(ctx, win);
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::StackToHyperstack {
                order,
                channels,
                slices,
                frames,
                display_composite,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match stack_to_hyperstack(&image.stack, order, channels, slices, frames) {
                    Ok(out) => {
                        self.replace_active_stack(ctx, out, "Converted to Hyperstack");
                        if let Some(win) = self.active_image()
                            && display_composite
                            && win.stack.axes.channels > 1
                        {
                            win.color_mode = ColorMode::Composite;
                            update_texture(ctx, win);
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::ReorderHyperstack { order } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match reorder_hyperstack(&image.stack, order) {
                    Ok(out) => self.replace_active_stack(ctx, out, "Reordered Hyperstack"),
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::ReduceDim {
                keep_c,
                keep_z,
                keep_t,
                keep_source,
            } => {
                let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active) else {
                    return;
                };
                let (reduced, source, title) = {
                    let win = &self.images[idx];
                    (
                        reduce_dimensionality(
                            &win.stack,
                            keep_c,
                            keep_z,
                            keep_t,
                            win.channel,
                            win.slice,
                            win.frame,
                        ),
                        win.source.clone(),
                        format!("{}-reduced", win.title()),
                    )
                };
                match reduced {
                    Ok(out) => {
                        if keep_source {
                            let contrast = Contrast::for_stack(&out);
                            self.add_image(
                                ctx,
                                Opened {
                                    source,
                                    title: Some(title),
                                    stack: out,
                                    roi: None,
                                    contrast,
                                },
                            );
                        } else {
                            self.replace_active_stack(ctx, out, "Reduced dimensionality");
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::MakeSubstack {
                spec,
                delete_slices,
            } => {
                let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active) else {
                    return;
                };
                let (sub, source, title) = {
                    let win = &self.images[idx];
                    (
                        make_substack(&win.stack, &spec),
                        win.source.clone(),
                        format!("Substack ({spec}) {}", win.title()),
                    )
                };
                match sub {
                    Ok(out) => {
                        let contrast = Contrast::for_stack(&out);
                        self.add_image(
                            ctx,
                            Opened {
                                source,
                                title: Some(title),
                                stack: out,
                                roi: None,
                                contrast,
                            },
                        );
                        if delete_slices {
                            // Remove the parsed range if specified as "first-last"
                            if let Some((a, b)) = spec.trim().split_once('-')
                                && let (Ok(f), Ok(l)) =
                                    (a.trim().parse::<usize>(), b.trim().parse::<usize>())
                                && let Ok(rem) = remove_slices(&self.images[idx].stack, f, l, 1)
                            {
                                let prev = self.active;
                                self.active = Some(self.images[idx].id);
                                self.replace_active_stack(ctx, rem, "Removed substack slices");
                                self.active = prev;
                            }
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::SliceRemover {
                first,
                last,
                increment,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match remove_slices(&image.stack, first, last, increment) {
                    Ok(out) => self.replace_active_stack(ctx, out, "Removed slices"),
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::Concatenate {
                idx_a,
                idx_b,
                title,
                keep_sources,
            } => {
                if idx_a >= self.images.len() || idx_b >= self.images.len() {
                    self.report(Err("Selected stack index out of range".into()));
                    return;
                }
                let id_a = self.images[idx_a].id;
                let id_b = self.images[idx_b].id;
                let res =
                    concatenate_stacks(&[&self.images[idx_a].stack, &self.images[idx_b].stack]);
                match res {
                    Ok(out) => {
                        let contrast = Contrast::for_stack(&out);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: out,
                                roi: None,
                                contrast,
                            },
                        );
                        if !keep_sources {
                            self.close_image(id_a);
                            ctx.send_viewport_cmd_to(id_a, ViewportCommand::Close);
                            if id_b != id_a {
                                self.close_image(id_b);
                                ctx.send_viewport_cmd_to(id_b, ViewportCommand::Close);
                            }
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::Combine {
                idx_a,
                idx_b,
                horizontal,
            } => {
                if idx_a >= self.images.len() || idx_b >= self.images.len() {
                    self.report(Err("Selected stack index out of range".into()));
                    return;
                }
                match combine_stacks(
                    &self.images[idx_a].stack,
                    &self.images[idx_b].stack,
                    horizontal,
                ) {
                    Ok(out) => {
                        let contrast = Contrast::for_stack(&out);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("Combined Stacks".into()),
                                stack: out,
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::MakeMontage {
                cols,
                rows,
                scale,
                first,
                last,
                increment,
                border_width,
                label,
            } => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                match make_montage(
                    &win.stack,
                    cols,
                    rows,
                    scale,
                    border_width,
                    first,
                    last,
                    increment,
                    label,
                ) {
                    Ok(plane) => {
                        let title = format!("Montage of {}", win.title());
                        let contrast = Contrast::for_plane(&plane);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: Stack::from_plane(plane),
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::Reslice {
                from,
                output_spacing: _,
                avoid_interpolation: _,
            } => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                match reslice_stack(&win.stack, from) {
                    Ok(out) => {
                        let title = format!("Reslice of {}", win.title());
                        let contrast = Contrast::for_stack(&out);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: out,
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::Project3D {
                axis_y,
                frames,
                start_deg,
                step_deg,
            } => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                match project_3d_rotation(&win.stack, axis_y, frames, start_deg, step_deg) {
                    Ok(out) => {
                        let title = format!("3D Project of {}", win.title());
                        let contrast = Contrast::for_stack(&out);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: out,
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::DepthColorCode {
                lut,
                start_slice,
                end_slice,
                over_frames,
                create_bar,
            } => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                let table = lut_table(lut);
                let slice_spec = format!(
                    "{}-{}",
                    start_slice.max(1),
                    end_slice.max(start_slice.max(1))
                );
                let src_stack = if over_frames {
                    Ok(clone_stack(&win.stack))
                } else {
                    make_substack(&win.stack, &slice_spec).or_else(|_| Ok(clone_stack(&win.stack)))
                };
                match src_stack.and_then(|s| depth_color_code(&s, &table, over_frames)) {
                    Ok(mut plane) => {
                        if create_bar {
                            draw_calibration_bar(
                                &mut plane,
                                start_slice as f64,
                                end_slice as f64,
                                &table,
                                Anchor::BottomRight,
                            );
                        }
                        let title = format!(
                            "{} ({})",
                            if over_frames {
                                "Temporal Color Code"
                            } else {
                                "Z-Code"
                            },
                            win.title()
                        );
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: Stack::from_plane(plane),
                                roi: None,
                                contrast: Contrast::from_levels(0, 255),
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::ImportRaw {
                path,
                pixel_type,
                width,
                height,
                offset,
                count,
                gap,
                little_endian,
                signed_16,
            } => {
                let chosen = path.or_else(|| self.chooser("Import Raw").pick_file());
                let Some(raw_path) = chosen else {
                    return;
                };
                let opts = RawOptions {
                    pixel_type,
                    width,
                    height,
                    offset,
                    count,
                    gap,
                    little_endian,
                    signed_16,
                };
                match std::fs::read(&raw_path)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| read_raw(&bytes, &opts).map_err(|e| e.to_string()))
                {
                    Ok(stack) => {
                        let contrast = Contrast::for_stack(&stack);
                        self.recent_files.record(raw_path.clone());
                        self.recent_files.save_default();
                        self.add_image(
                            ctx,
                            Opened {
                                source: raw_path,
                                title: None,
                                stack,
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e)),
                }
            }
            Apply::SaveJpeg { quality } => {
                let dialog = self
                    .chooser("Save as JPEG")
                    .add_filter("JPEG", &["jpg", "jpeg"])
                    .set_file_name("Image.jpg");
                let Some(path) = dialog.save_file() else {
                    return;
                };
                let Some(image) = self.active_image() else {
                    return;
                };
                let res = save_plane_jpeg(
                    &path,
                    (!image.source.as_os_str().is_empty()).then_some(image.source.as_path()),
                    image.plane(),
                    quality,
                );
                self.report(
                    res.map(|()| format!("Saved {}", filename(&path)))
                        .map_err(|e| e.to_string()),
                );
            }
            Apply::Rename { title } => {
                if let Some(image) = self.active_image() {
                    let clean = title.trim();
                    if !clean.is_empty() {
                        image.title = Some(clean.to_owned());
                        ctx.send_viewport_cmd_to(
                            image.id,
                            ViewportCommand::Title(clean.to_owned()),
                        );
                        self.report(Ok(format!("Renamed to {clean}")));
                    }
                }
            }
            Apply::AddSlice {
                after_current,
                fill,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let pos = if after_current {
                    image.slice
                } else {
                    image.slice.saturating_sub(1)
                };
                match add_slice(&image.stack, pos, fill) {
                    Ok(out) => {
                        let target_slice = if after_current {
                            image.slice + 1
                        } else {
                            image.slice
                        };
                        self.replace_active_stack(ctx, out, "Added slice");
                        if let Some(win) = self.active_image() {
                            win.slice = target_slice.min(win.stack.axes.slices.saturating_sub(1));
                            update_texture(ctx, win);
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::SetSlice {
                channel,
                slice,
                frame,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let prev_ch = image.channel;
                image.channel = channel
                    .saturating_sub(1)
                    .min(image.stack.axes.channels.saturating_sub(1));
                image.slice = slice
                    .saturating_sub(1)
                    .min(image.stack.axes.slices.saturating_sub(1));
                image.frame = frame
                    .saturating_sub(1)
                    .min(image.stack.axes.frames.saturating_sub(1));
                if prev_ch != image.channel {
                    image.sync_channel_switch(prev_ch);
                }
                update_texture(ctx, image);
            }
            Apply::SpecifyRoi {
                width,
                height,
                x,
                y,
                oval,
                centered,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let pw = image.plane().width();
                let ph = image.plane().height();
                let x0 = if centered {
                    x.saturating_sub(width / 2)
                } else {
                    x
                }
                .min(pw.saturating_sub(1));
                let y0 = if centered {
                    y.saturating_sub(height / 2)
                } else {
                    y
                }
                .min(ph.saturating_sub(1));
                let x1 = x0.saturating_add(width.max(1)).min(pw);
                let y1 = y0.saturating_add(height.max(1)).min(ph);
                if x0 < x1 && y0 < y1 {
                    let roi = RectRoi { x0, y0, x1, y1 };
                    let sel = if oval {
                        Selection::Ellipse(roi)
                    } else {
                        Selection::Rectangle(roi)
                    };
                    image.set_selection(sel);
                }
            }
            Apply::EnlargeRoi { pixels } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let Some(sel) = image.selection() else {
                    return;
                };
                let (w, h) = (image.plane().width(), image.plane().height());
                if let Some(next) = enlarge_selection(&sel, pixels, w, h) {
                    image.set_selection(next);
                } else {
                    self.report(Err("Enlarge resulted in empty selection".into()));
                }
            }
            Apply::MakeBand { thickness } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let Some(sel) = image.selection() else {
                    return;
                };
                let (w, h) = (image.plane().width(), image.plane().height());
                if let Some(band) = make_band(&sel, thickness, w, h) {
                    image.set_selection(band);
                } else {
                    self.report(Err("Make Band requires an area selection".into()));
                }
            }
            Apply::RotateRoi { angle_deg } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let Some(sel) = image.selection() else {
                    return;
                };
                let (w, h) = (image.plane().width(), image.plane().height());
                if let Some(rot) = rotate_selection(&sel, angle_deg, w, h) {
                    image.set_selection(rot);
                }
            }
            Apply::ScaleRoi { sx, sy, centered } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let Some(sel) = image.selection() else {
                    return;
                };
                let (w, h) = (image.plane().width(), image.plane().height());
                if let Some(scaled) = scale_selection(&sel, sx, sy, centered, w, h) {
                    image.set_selection(scaled);
                }
            }
            Apply::OverlayAddSelection {
                stroke,
                width,
                fill,
                label,
            } => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let Some(sel) = image.selection() else {
                    self.report(Err("Create a selection first".into()));
                    return;
                };
                image.overlay.push(state::OverlayItem::Roi {
                    selection: sel,
                    stroke,
                    width: width.max(1),
                    fill,
                    label,
                });
                image.overlay.visible = true;
                ctx.request_repaint_of(image.id);
                self.report(Ok("Added selection to Overlay".into()));
            }
            Apply::OverlayLabels {
                show_labels,
                color: _,
                font_scale: _,
            } => {
                if let Some(image) = self.active_image() {
                    image.overlay.show_labels = show_labels;
                    ctx.request_repaint_of(image.id);
                }
            }
            Apply::PasteControl { mode } => {
                self.options.paste_mode = mode;
                self.report(Ok(format!("Paste mode: {mode:?}")));
            }
            Apply::PageSetup { setup } => {
                self.print_setup = setup;
                self.report(Ok("Updated Page Setup".into()));
            }
            Apply::PrintDialog {
                setup,
                copy_summary,
            } => {
                self.print_setup = setup;
                let orient = if self.print_setup.landscape {
                    "Landscape"
                } else {
                    "Portrait"
                };
                let summary = if let Some(image) = self.active_image() {
                    format!(
                        "Print Job: {} ({}x{}, C{}xZ{}xT{}, orient={orient})",
                        image.title(),
                        image.plane().width(),
                        image.plane().height(),
                        image.stack.axes.channels,
                        image.stack.axes.slices,
                        image.stack.axes.frames,
                    )
                } else {
                    "Print Job: No active image".into()
                };
                if copy_summary {
                    ctx.copy_text(summary.clone());
                }
                self.log_window.push(summary.clone());
                self.report(Ok(summary));
            }
            Apply::OptionsDialog {
                options,
                fft_display_spectrum: _,
                fft_display_raw_power: _,
            } => {
                self.options = options;
                let show_labels = self.options.point_show_labels;
                for win in &mut self.images {
                    win.shape_input.set_show_point_labels(show_labels);
                }
                self.report(Ok("Updated Options".into()));
            }
            Apply::ColorThreshold { space, c1, c2, c3 } => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                match color_threshold_mask(win.plane(), space, c1, c2, c3) {
                    Ok(mask) => {
                        let title = format!("{} Threshold Mask", win.title());
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: Stack::from_plane(mask),
                                roi: None,
                                contrast: Contrast::from_levels(0, 255),
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::WindowLevel { low, high } => {
                if let Some(image) = self.active_image() {
                    image.contrast = Contrast::from_levels(low, high.max(low.saturating_add(1)));
                    update_texture(ctx, image);
                }
            }
            Apply::ColorBalance { channel, min, max } => {
                if let Some(image) = self.active_image() {
                    let ch = channel.min(image.stack.axes.channels.saturating_sub(1));
                    let c = Contrast::from_levels(min, max.max(min.saturating_add(1)));
                    image.sync_channel_metadata();
                    if let Some(slot) = image.channel_contrasts.get_mut(ch) {
                        *slot = c;
                    }
                    if ch == image.channel {
                        image.contrast = c;
                    }
                    update_texture(ctx, image);
                }
            }
            Apply::EditLut { name, table } => {
                if let Some(image) = self.active_image() {
                    let choice = state::LutChoice::Custom {
                        name,
                        table: *table,
                    };
                    image.sync_channel_metadata();
                    if let Some(slot) = image.channel_luts.get_mut(image.channel) {
                        *slot = choice.clone();
                    }
                    image.lut = choice;
                    if image.color_mode == ColorMode::Grayscale {
                        image.color_mode = ColorMode::Color;
                    }
                    update_texture(ctx, image);
                }
            }
            Apply::FindMaxima { options, output } => {
                let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active) else {
                    return;
                };
                let (w, h, sel, title, source, max_res) = {
                    let win = &self.images[idx];
                    let p = win.plane();
                    let sel = win.selection();
                    (
                        p.width(),
                        p.height(),
                        sel.clone(),
                        win.title(),
                        win.source.clone(),
                        find_maxima(p, sel.as_ref(), &options),
                    )
                };
                match max_res {
                    Ok(pts) => {
                        let count = pts.len();
                        match output {
                            dialogs::MaximaOutput::PointSelection => {
                                if pts.is_empty() {
                                    self.images[idx].selection = None;
                                    self.images[idx].roi = None;
                                } else {
                                    self.images[idx].set_selection(Selection::MultiPoint(pts));
                                }
                            }
                            dialogs::MaximaOutput::SinglePoints => {
                                let mut buf = vec![0u8; w as usize * h as usize];
                                for [x, y] in pts {
                                    if x < w && y < h {
                                        buf[y as usize * w as usize + x as usize] = 255;
                                    }
                                }
                                if let Ok(p) = Plane::from_samples(w, h, Samples::Gray8(buf)) {
                                    self.add_image(
                                        ctx,
                                        Opened {
                                            source,
                                            title: Some(format!("{title} Maxima")),
                                            stack: Stack::from_plane(p),
                                            roi: None,
                                            contrast: Contrast::from_levels(0, 255),
                                        },
                                    );
                                }
                            }
                            dialogs::MaximaOutput::MaximaWithinTolerance => {
                                if let Some(first) = pts.first()
                                    && let Ok(mask_p) = create_mask_from_selection(
                                        sel.as_ref()
                                            .unwrap_or(&Selection::MultiPoint(vec![*first])),
                                        w,
                                        h,
                                    )
                                {
                                    self.add_image(
                                        ctx,
                                        Opened {
                                            source,
                                            title: Some(format!("{title} Tolerance Mask")),
                                            stack: Stack::from_plane(mask_p),
                                            roi: None,
                                            contrast: Contrast::from_levels(0, 255),
                                        },
                                    );
                                }
                            }
                            dialogs::MaximaOutput::Count => {
                                self.log_window
                                    .push(format!("{title} Maxima count: {count}"));
                                self.log_window.open = true;
                            }
                            dialogs::MaximaOutput::List => {
                                for (i, [x, y]) in pts.iter().enumerate() {
                                    self.log_window.push(format!("Max {}: ({x}, {y})", i + 1));
                                }
                                self.log_window.open = true;
                            }
                        }
                        self.report(Ok(format!("Found {count} maxima")));
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::EnhanceContrast {
                saturated_pct,
                normalize,
                equalize,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, true, false, |p, sel| {
                    enhance_contrast(p, saturated_pct, normalize, equalize, sel)
                });
            }
            Apply::Convolve {
                kernel,
                kw,
                kh,
                normalize,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    convolve(p, &kernel, kw, kh, normalize, sel)
                });
            }
            Apply::UnsharpMask {
                sigma,
                weight,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    unsharp_mask(p, sigma, weight, sel)
                });
            }
            Apply::TopHat {
                radius,
                light_bg,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    top_hat(p, radius, light_bg, sel)
                });
            }
            Apply::Kuwahara {
                radius,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    kuwahara(p, radius, sel)
                });
            }
            Apply::MeanMinMaxVar {
                kind,
                radius,
                process_stack,
            } => {
                let _ =
                    self.apply_plane_filter(
                        ctx,
                        process_stack,
                        false,
                        false,
                        |p, sel| match kind {
                            dialogs::RankFilterKind::Mean => mean_filter(p, radius, sel),
                            dialogs::RankFilterKind::Minimum => min_filter(p, radius, sel),
                            dialogs::RankFilterKind::Maximum => max_filter(p, radius, sel),
                            dialogs::RankFilterKind::Variance => variance_filter(p, radius, sel),
                        },
                    );
            }
            Apply::LogDogFilter {
                is_dog,
                sigma1,
                sigma2,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    if is_dog {
                        dog_filter(p, sigma1, sigma2, sel)
                    } else {
                        log_filter(p, sigma1, sel)
                    }
                });
            }
            Apply::BilateralClaheDiffusion {
                kind,
                param_a,
                param_b,
                param_c,
                process_stack,
            } => {
                let _ =
                    self.apply_plane_filter(
                        ctx,
                        process_stack,
                        false,
                        false,
                        |p, sel| match kind {
                            dialogs::EdgeFilterKind::Bilateral => {
                                bilateral_filter(p, param_a, param_b, sel)
                            }
                            dialogs::EdgeFilterKind::Clahe => clahe(
                                p,
                                param_a.round().max(1.0) as u32,
                                param_b.round().max(2.0) as usize,
                                param_c,
                                sel,
                            ),
                            dialogs::EdgeFilterKind::AnisotropicDiffusion => anisotropic_diffusion(
                                p,
                                param_a.round().max(1.0) as usize,
                                param_b,
                                param_c,
                                sel,
                            ),
                        },
                    );
            }
            Apply::SpecifiedNoise {
                sigma,
                seed,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    add_gaussian_noise(p, sigma, seed, sel)
                });
            }
            Apply::RemoveOutliers {
                nan_only,
                radius,
                threshold,
                bright,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, false, |p, sel| {
                    if nan_only {
                        remove_nans(p, radius)
                    } else {
                        remove_outliers(p, radius, threshold, bright, sel)
                    }
                });
            }
            Apply::SubtractBackground {
                radius,
                light_bg,
                create_bg,
                sliding_paraboloid,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, false, true, |p, _| {
                    subtract_background(p, radius, light_bg, create_bg, sliding_paraboloid)
                });
            }
            Apply::MathUnaryValue {
                kind,
                value,
                upper,
                process_stack,
            } => {
                let op = match kind {
                    dialogs::MathUnaryParamKind::And => MathUnary::BitAnd(value.max(0.0) as u32),
                    dialogs::MathUnaryParamKind::Or => MathUnary::BitOr(value.max(0.0) as u32),
                    dialogs::MathUnaryParamKind::Xor => MathUnary::BitXor(value.max(0.0) as u32),
                    dialogs::MathUnaryParamKind::Min => MathUnary::MinClamp(value),
                    dialogs::MathUnaryParamKind::Max => MathUnary::MaxClamp(value),
                    dialogs::MathUnaryParamKind::Gamma => MathUnary::Gamma(value),
                    dialogs::MathUnaryParamKind::Set => MathUnary::Set(value),
                    dialogs::MathUnaryParamKind::NanBackground => {
                        MathUnary::NanBackground(value, upper)
                    }
                };
                let reset = matches!(kind, dialogs::MathUnaryParamKind::NanBackground);
                let _ = self.apply_plane_filter(ctx, process_stack, reset, false, |p, sel| {
                    apply_math_unary(p, op, sel)
                });
            }
            Apply::MathMacro {
                expr,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, true, false, |p, sel| {
                    apply_math_macro(p, &expr, 0, sel)
                });
            }
            Apply::FftBandpass {
                filter_large,
                filter_small,
                suppress,
                autoscale,
                process_stack,
            } => {
                let _ = self.apply_plane_filter(ctx, process_stack, true, true, |p, _| {
                    fft_bandpass(p, filter_large, filter_small, suppress, autoscale)
                });
            }
            Apply::FdMath { idx_a, idx_b, op } => {
                if idx_a >= self.images.len() || idx_b >= self.images.len() {
                    self.report(Err("Selected FD Math image index out of range".into()));
                    return;
                }
                match fft_fd_math(self.images[idx_a].plane(), self.images[idx_b].plane(), op) {
                    Ok(plane) => {
                        let contrast = Contrast::for_plane(&plane);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("FD Math Result".into()),
                                stack: Stack::from_plane(plane),
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::ImageCalculator {
                idx_a,
                idx_b,
                op,
                create_new_window,
                float_result,
            } => {
                if idx_a >= self.images.len() || idx_b >= self.images.len() {
                    self.report(Err("Selected Image Calculator window out of range".into()));
                    return;
                }
                match image_calculator(
                    self.images[idx_a].plane(),
                    self.images[idx_b].plane(),
                    op,
                    float_result,
                ) {
                    Ok(plane) => {
                        if create_new_window {
                            let contrast = Contrast::for_plane(&plane);
                            self.add_image(
                                ctx,
                                Opened {
                                    source: PathBuf::new(),
                                    title: Some(format!(
                                        "Result of {}",
                                        self.images[idx_a].title()
                                    )),
                                    stack: Stack::from_plane(plane),
                                    roi: None,
                                    contrast,
                                },
                            );
                        } else {
                            let max_steps = self.options.undo_max_steps.max(1);
                            let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
                            let same_shape = {
                                let win = &self.images[idx_a];
                                win.plane().pixel_type() == plane.pixel_type()
                                    && win.plane().width() == plane.width()
                                    && win.plane().height() == plane.height()
                            };
                            if same_shape {
                                let win = &mut self.images[idx_a];
                                win.replace_planes_capped(
                                    vec![(win.current(), plane)],
                                    true,
                                    max_steps,
                                    max_bytes,
                                );
                                update_texture(ctx, win);
                            } else {
                                let win_title = self.images[idx_a].title();
                                let contrast = Contrast::for_plane(&plane);
                                self.add_image(
                                    ctx,
                                    Opened {
                                        source: PathBuf::new(),
                                        title: Some(format!("Result of {win_title}")),
                                        stack: Stack::from_plane(plane),
                                        roi: None,
                                        contrast,
                                    },
                                );
                            }
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::BatchWorkflow {
                mode,
                input_dir,
                output_dir,
                output_format,
                macro_code,
            } => {
                self.execute_batch_workflow(
                    ctx,
                    mode,
                    &input_dir,
                    &output_dir,
                    output_format,
                    &macro_code,
                );
            }
            Apply::Calibrate { calibration } => {
                if let Some(image) = self.active_image() {
                    image.intensity_calibration = Some(calibration.clone());
                }
                self.ext_settings.calibration = calibration;
                self.report(Ok("Applied intensity calibration".into()));
            }
            Apply::Distribution {
                column,
                bins,
                range,
            } => {
                self.show_distribution_plot(column, bins, range);
            }
            Apply::SurfacePlot { opts } => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                let sel = win.selection();
                match render_surface_plot(win.plane(), sel.as_ref(), &opts) {
                    Ok(plane) => {
                        let title = format!("Surface Plot of {}", win.title());
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: Stack::from_plane(plane),
                                roi: None,
                                contrast: Contrast::from_levels(0, 255),
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::ScaleBar { opts, overlay } => {
                let max_steps = self.options.undo_max_steps.max(1);
                let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
                let Some(image) = self.active_image() else {
                    return;
                };
                if overlay {
                    image.overlay.push(state::OverlayItem::ScaleBar(opts));
                    image.overlay.visible = true;
                    ctx.request_repaint_of(image.id);
                } else {
                    let mut p = image.plane().clone();
                    draw_scale_bar(&mut p, image.stack.calibration.as_ref(), &opts);
                    image.replace_planes_capped(
                        vec![(image.current(), p)],
                        false,
                        max_steps,
                        max_bytes,
                    );
                    update_texture(ctx, image);
                }
            }
            Apply::CalibrationBar {
                location,
                min,
                max,
                overlay,
            } => {
                let max_steps = self.options.undo_max_steps.max(1);
                let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
                let Some(image) = self.active_image() else {
                    return;
                };
                if overlay {
                    image
                        .overlay
                        .push(state::OverlayItem::CalibrationBar { min, max, location });
                    image.overlay.visible = true;
                    ctx.request_repaint_of(image.id);
                } else {
                    let mut p = image.plane().clone();
                    let table = image.lut.table();
                    draw_calibration_bar(&mut p, min, max, &table, location);
                    image.replace_planes_capped(
                        vec![(image.current(), p)],
                        false,
                        max_steps,
                        max_bytes,
                    );
                    update_texture(ctx, image);
                }
            }
            Apply::Grid {
                style,
                area_per_point,
                color,
                random_offset: _,
            } => {
                if let Some(image) = self.active_image() {
                    image
                        .overlay
                        .items
                        .retain(|item| !matches!(item, state::OverlayItem::Grid { .. }));
                    image.overlay.push(state::OverlayItem::Grid {
                        style,
                        area_per_point,
                        color,
                    });
                    image.overlay.visible = true;
                    ctx.request_repaint_of(image.id);
                }
            }
            Apply::Colocalization {
                idx_a,
                idx_b,
                use_selection,
            } => {
                if idx_a >= self.images.len() || idx_b >= self.images.len() {
                    self.report(Err("Selected colocalization window out of range".into()));
                    return;
                }
                let sel = if use_selection {
                    self.images[idx_a].selection()
                } else {
                    None
                };
                match colocalization_metrics(
                    self.images[idx_a].plane(),
                    self.images[idx_b].plane(),
                    sel.as_ref(),
                ) {
                    Ok(m) => {
                        let line = format!(
                            "Colocalization ({} vs {}): Pearson r={:.4}, Manders M1={:.4}, M2={:.4}, Overlap={:.4}",
                            self.images[idx_a].title(),
                            self.images[idx_b].title(),
                            m.pearson_r,
                            m.manders_m1,
                            m.manders_m2,
                            m.overlap_r
                        );
                        self.log_window.push(line.clone());
                        self.log_window.open = true;
                        self.report(Ok(line));
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Apply::AnimationOptions {
                fps,
                oscillate,
                start_immediately,
            } => {
                self.stack_animation.fps = fps.max(0.1);
                self.stack_animation.oscillate = oscillate;
                if start_immediately {
                    self.stack_animation.running = true;
                    self.stack_animation.last_tick_secs = ctx.input(|i| i.time);
                    ctx.request_repaint();
                }
            }
            Apply::CustomSlotAssign { slot, name, code } => {
                self.toolbar_slots.set_custom_tool(slot, name, code);
                self.report(Ok(format!("Configured toolbar slot {}", slot + 1)));
            }
            Apply::ShortcutAdd {
                remove_mode,
                command_id,
                shortcut,
            } => {
                if remove_mode {
                    let target = command_id.trim();
                    let sc = shortcut.trim();
                    self.shortcuts.custom_bindings.retain(|(id, k)| {
                        !(id.eq_ignore_ascii_case(target)
                            || (!sc.is_empty() && k.eq_ignore_ascii_case(sc)))
                    });
                    self.report(Ok("Removed custom shortcut".into()));
                } else if !command_id.trim().is_empty() && !shortcut.trim().is_empty() {
                    self.shortcuts
                        .custom_bindings
                        .push((command_id.trim().to_owned(), shortcut.trim().to_owned()));
                    self.report(Ok(format!("Added shortcut {shortcut} -> {command_id}")));
                }
            }
        }
    }

    pub(super) fn execute_batch_workflow(
        &mut self,
        ctx: &Context,
        mode: dialogs::BatchMode,
        input_dir: &str,
        output_dir: &str,
        output_format: dialogs::BatchOutputFormat,
        macro_code: &str,
    ) {
        let in_dir = Path::new(input_dir.trim());
        if !in_dir.is_dir() {
            self.report(Err(format!("Invalid input folder: '{input_dir}'")));
            return;
        }
        let Ok(entries) = std::fs::read_dir(in_dir) else {
            self.report(Err(format!("Cannot read folder '{}'", in_dir.display())));
            return;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "tif" | "tiff" | "png" | "jpg" | "jpeg" | "bmp" | "gif"
                        )
                    })
            })
            .collect();
        files.sort();
        if files.is_empty() {
            self.report(Err("No supported image files found in input folder".into()));
            return;
        }
        let out_dir = Path::new(output_dir.trim());
        let write_out = !output_dir.trim().is_empty();
        if write_out && let Err(e) = std::fs::create_dir_all(out_dir) {
            self.report(Err(format!("Cannot create output folder: {e}")));
            return;
        }
        let mut processed = 0usize;
        for file_path in files {
            let Ok(stack) = open_image(&file_path) else {
                continue;
            };
            let stem = file_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("image");
            match mode {
                dialogs::BatchMode::Measure => {
                    if let Some(plane) = stack.planes().first()
                        && let Ok(ext) =
                            measure_extended(plane, None, stack.calibration.as_ref(), None)
                    {
                        self.results.push(ResultsRow {
                            source: file_path.clone(),
                            title: filename(&file_path),
                            measurement: IntensityMeasurement {
                                roi: RectRoi {
                                    x0: 0,
                                    y0: 0,
                                    x1: plane.width(),
                                    y1: plane.height(),
                                },
                                count: ext.count,
                                sum: ext.raw_int_den,
                                mean: ext.mean,
                                min: ext.min,
                                max: ext.max,
                                std_dev: ext.std_dev,
                            },
                            channel: 1,
                            slice: 1,
                            frame: 1,
                            area: ext.area,
                            area_unit: stack
                                .calibration
                                .as_ref()
                                .map_or("pixel^2".into(), |c| format!("{}^2", c.unit)),
                            ..Default::default()
                        });
                        processed += 1;
                    }
                }
                dialogs::BatchMode::Convert => {
                    if write_out {
                        let res = save_stack_or_plane_format(
                            out_dir,
                            stem,
                            &file_path,
                            &stack,
                            output_format,
                        );
                        if res.is_ok() {
                            processed += 1;
                        }
                    }
                }
                dialogs::BatchMode::Macro => {
                    let contrast = Contrast::for_stack(&stack);
                    self.add_image(
                        ctx,
                        Opened {
                            source: file_path.clone(),
                            title: None,
                            stack,
                            roi: None,
                            contrast,
                        },
                    );
                    let target_id = self.active;
                    let _ = self.execute_macro_source(ctx, macro_code);
                    if write_out
                        && let Some(id) = target_id
                        && let Some(win) = self.images.iter().find(|i| i.id == id)
                    {
                        let _ = save_stack_or_plane_format(
                            out_dir,
                            stem,
                            &file_path,
                            &win.stack,
                            output_format,
                        );
                    }
                    if let Some(id) = target_id {
                        self.close_image(id);
                    }
                    processed += 1;
                }
            }
        }
        if matches!(mode, dialogs::BatchMode::Measure) && processed > 0 {
            self.results_open = true;
            if write_out {
                let _ = export_results_csv(&out_dir.join("results.csv"), &self.results);
            }
        }
        self.report(Ok(format!("Batch completed ({processed} images)")));
    }
}

fn save_stack_or_plane_format(
    out_dir: &Path,
    stem: &str,
    source: &Path,
    stack: &Stack,
    fmt: dialogs::BatchOutputFormat,
) -> Result<(), String> {
    let plane = stack
        .planes()
        .first()
        .ok_or_else(|| "Empty stack".to_owned())?;
    match fmt {
        dialogs::BatchOutputFormat::Tiff => {
            let dest = out_dir.join(format!("{stem}.tif"));
            if stack.planes().len() > 1 {
                save_stack_tiff(&dest, stack, &[source.to_path_buf()])
            } else {
                save_plane_tiff(&dest, Some(source), plane, stack.calibration.as_ref())
            }
        }
        dialogs::BatchOutputFormat::Png => {
            save_plane_png(&out_dir.join(format!("{stem}.png")), Some(source), plane)
        }
        dialogs::BatchOutputFormat::Jpeg => save_plane_jpeg(
            &out_dir.join(format!("{stem}.jpg")),
            Some(source),
            plane,
            85,
        ),
        dialogs::BatchOutputFormat::Bmp => {
            save_plane_bmp(&out_dir.join(format!("{stem}.bmp")), Some(source), plane)
        }
        dialogs::BatchOutputFormat::Gif => {
            save_plane_gif(&out_dir.join(format!("{stem}.gif")), Some(source), plane)
        }
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_range_and_custom_histogram_plot_wiring() {
        let low = Plane::blank(2, 2, PixelType::Gray16, 10).unwrap();
        let high = Plane::blank(2, 2, PixelType::Gray16, 200).unwrap();
        assert_eq!(finite_intensity_range([&low, &high]), (10.0, 200.0));

        let custom = histogram_with(&high, None, 10, Some((100.0, 300.0))).unwrap();
        let plot = histogram_plot(
            custom,
            HistogramControls {
                image_id: ViewportId::from_hash_of("test"),
                bins: 10,
                use_range: true,
                min: 100.0,
                max: 300.0,
                stack: false,
                stack_available: true,
            },
        );
        assert_eq!(plot.values.len(), 10);
        assert_eq!(plot.x_min, 100.0);
        assert_eq!(plot.values.iter().sum::<f64>(), 4.0);
    }

    #[test]
    fn desktop_plot_and_threshold_stack_panel_initialize() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(4, 3, PixelType::Gray16, 42).unwrap();
        let stack = Stack::from_plane(plane);
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("sample.tif"),
                title: None,
                stack,
                roi: None,
                contrast: Contrast::default(),
            },
        );
        desktop.plot(false);
        let plot = desktop.plot.as_ref().expect("histogram plot created");
        assert_eq!(plot.title, "Histogram");
        assert_eq!(plot.values.len(), 256);
        assert_eq!(plot.values.iter().sum::<f64>(), 12.0);
        let controls = plot.histogram.as_ref().expect("histogram controls present");
        assert_eq!(controls.bins, 256);
        assert!(!controls.use_range);
        assert!(!controls.stack);

        desktop.processing(&ctx, ProcessingCommand::Threshold);
        assert!(matches!(
            desktop.command_panel,
            Some(CommandPanel::Process {
                kind: ProcessingCommand::Threshold,
                a,
                b,
                stack: false,
                ..
            }) if a == 42.0 && b == 42.0
        ));
    }

    #[test]
    fn results_copy_tsv_respects_selected_columns() {
        let row = ResultsRow {
            source: PathBuf::from("cell.tif"),
            title: "cell.tif".into(),
            measurement: IntensityMeasurement {
                roi: RectRoi {
                    x0: 0,
                    y0: 0,
                    x1: 2,
                    y1: 2,
                },
                count: 4,
                sum: 100.0,
                mean: 25.0,
                min: 10.0,
                max: 40.0,
                std_dev: 5.5,
            },
            channel: 1,
            slice: 1,
            frame: 1,
            area: 4.0,
            area_unit: "pixel^2".into(),
            length: Some(3.25),
            perimeter: Some(8.0),
            circularity: Some(0.785),
            ..Default::default()
        };
        let tsv_default = format_results_tsv(std::slice::from_ref(&row), ResultColumns::default());
        assert_eq!(
            tsv_default,
            "Area\tMean\tMin\tMax\tImage\n4\t25\t10\t40\tcell.tif\n"
        );

        let cols = ResultColumns {
            area: false,
            mean: true,
            min_max: false,
            std_dev: true,
            length: true,
            perimeter: true,
            circularity: true,
            ..Default::default()
        };
        let tsv_custom = format_results_tsv(&[row], cols);
        assert_eq!(
            tsv_custom,
            "Mean\tStdDev\tLength\tPerimeter\tCircularity\tImage\n25\t5.5\t3.25\t8\t0.785\tcell.tif\n"
        );
    }

    #[test]
    fn multi_step_undo_redo_cap_and_clear_on_new_edit() {
        use imagejrs_core::Pixel;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(4, 4, PixelType::Gray8, 10).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("undo.tif"),
                title: None,
                stack: Stack::from_plane(plane),
                roi: None,
                contrast: Contrast::from_levels(0, 255),
            },
        );

        for step in 1..=12 {
            desktop
                .apply_operation(&ctx, Operation::Add(1.0), false, false, false, false)
                .unwrap();
            let image = desktop.active_image().unwrap();
            assert_eq!(
                image.undo_stack.len(),
                step.min(MAX_UNDO_STEPS),
                "undo stack should cap at {MAX_UNDO_STEPS}"
            );
            assert!(image.redo_stack.is_empty());
        }

        // At value 22 (10 + 12). Undo 2 steps -> 20.
        desktop.edit(&ctx, EditCommand::Undo);
        desktop.edit(&ctx, EditCommand::Undo);
        let image = desktop.active_image().unwrap();
        assert!(matches!(image.plane().sample(0, 0), Some(Pixel::Gray(20))));
        assert_eq!(image.undo_stack.len(), 8);
        assert_eq!(image.redo_stack.len(), 2);

        // Redo 1 step -> 21.
        desktop.edit(&ctx, EditCommand::Redo);
        let image = desktop.active_image().unwrap();
        assert!(matches!(image.plane().sample(0, 0), Some(Pixel::Gray(21))));
        assert_eq!(image.undo_stack.len(), 9);
        assert_eq!(image.redo_stack.len(), 1);

        // New edit clears redo_stack.
        desktop
            .apply_operation(&ctx, Operation::Add(5.0), false, false, false, false)
            .unwrap();
        let image = desktop.active_image().unwrap();
        assert!(matches!(image.plane().sample(0, 0), Some(Pixel::Gray(26))));
        assert!(image.redo_stack.is_empty());
        assert_eq!(image.undo_stack.len(), 10);
    }

    #[test]
    fn threshold_auto_apply_z_project_duplicate_and_analyze_particles() {
        use imagejrs_core::Pixel;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);

        // Build a 3-slice 8x8 stack: slice 0 has a 4x4 donut (with hole) + an edge pixel;
        // slice 1/2 have higher intensities for projection tests.
        let mut p0 = vec![0u8; 64];
        for y in 2..6 {
            for x in 2..6 {
                if !(x == 3 && y == 3) {
                    p0[y * 8 + x] = 200;
                }
            }
        }
        p0[0] = 200; // touches top-left edge
        let p1 = vec![40u8; 64];
        let p2 = vec![80u8; 64];
        let stack = Stack::from_planes(
            vec![
                Plane::from_samples(8, 8, Samples::Gray8(p0)).unwrap(),
                Plane::from_samples(8, 8, Samples::Gray8(p1)).unwrap(),
                Plane::from_samples(8, 8, Samples::Gray8(p2)).unwrap(),
            ],
            Axes {
                channels: 1,
                slices: 3,
                frames: 1,
            },
        )
        .unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("cells.tif"),
                title: None,
                stack,
                roi: None,
                contrast: Contrast::from_levels(0, 255),
            },
        );
        let root_id = desktop.active.unwrap();

        // Duplicate on multi-plane stack opens CommandPanel::Duplicate instead of instant copy.
        desktop.edit(&ctx, EditCommand::Duplicate);
        assert!(matches!(
            desktop.command_panel,
            Some(CommandPanel::Duplicate {
                duplicate_stack: true,
                ..
            })
        ));
        desktop.command_panel = None;

        // Duplicate slices 2..=3 with ROI crop -> 2 slices of 4x4.
        desktop
            .active_image()
            .unwrap()
            .set_selection(Selection::Rectangle(RectRoi {
                x0: 1,
                y0: 1,
                x1: 5,
                y1: 5,
            }));
        let dup_title = desktop
            .apply_duplicate(&ctx, "cells-sub", true, "2-3")
            .unwrap();
        assert_eq!(dup_title, "cells-sub");
        let dup = desktop.active_image().unwrap();
        assert_eq!(dup.stack.axes.slices, 2);
        assert_eq!(dup.plane().width(), 4);
        assert_eq!(dup.plane().height(), 4);

        // Z Project Average across slices 1..=2 on duplicated stack -> mean=60.
        let avg_title = desktop
            .apply_z_project(&ctx, ProjectionMethod::Average, 1, 2)
            .unwrap();
        assert_eq!(avg_title, "AVG_cells-sub");
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(0, 0),
            Some(Pixel::Gray(60))
        ));

        // Switch back to cells.tif (slice 0) and test Auto Threshold + Apply Mask.
        desktop.active = Some(root_id);
        desktop.active_image().unwrap().roi = None;
        desktop.active_image().unwrap().selection = None;
        let (low, high) = desktop
            .compute_auto_threshold(&ctx, AutoThresholdMethod::Otsu)
            .unwrap();
        assert!(low > 0.0 && high == 255.0);
        assert_eq!(desktop.active_image().unwrap().threshold, Some((low, high)));
        desktop
            .apply_operation(
                &ctx,
                Operation::Mask { low, high },
                false,
                true,
                false,
                false,
            )
            .unwrap();
        assert!(desktop.active_image().unwrap().threshold.is_none());

        // Analyze Particles with exclude_edges=true, include_holes=true, add_to_manager=true, Show Outlines.
        let options = ParticleOptions {
            min_area: 1.0,
            max_area: 1000.0,
            min_circularity: 0.0,
            max_circularity: 1.0,
            exclude_edges: true,
            include_holes: true,
        };
        let count = desktop
            .run_analyze_particles(&ctx, options, ParticleOutput::Outlines, true, false)
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(desktop.roi_entries.len(), 1);
        let row = desktop.results.last().unwrap();
        assert_eq!(row.measurement.count, 16); // 4x4 hole filled!
        assert!(row.perimeter.is_some_and(|p| p > 0.0));
        assert!(row.circularity.is_some_and(|c| c > 0.0 && c <= 1.0));
        assert_eq!(
            desktop.active_image().unwrap().title(),
            "Drawing of cells.tif"
        );
    }

    #[test]
    fn polyline_and_freeline_length_and_plot_profile() {
        let cal = Calibration {
            pixels_per_unit_x: (2, 1),
            pixels_per_unit_y: (2, 3),
            unit: "mm".into(),
        };
        let poly = Selection::Polyline(vec![[1, 1], [4, 1], [4, 3]]);
        // Segment 1: dx=3*0.5=1.5; Segment 2: dy=2*1.5=3.0 => 4.5 mm
        assert!((line_length(&poly, Some(&cal)).unwrap() - 4.5).abs() <= 1e-12);
        assert!((line_length(&poly, None).unwrap() - 5.0).abs() <= 1e-12);

        let free = Selection::Freeline(vec![[1, 1], [4, 5], [7, 5]]);
        // Uncalibrated: 5.0 + 3.0 = 8.0
        assert!((line_length(&free, None).unwrap() - 8.0).abs() <= 1e-12);

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(8, 8, PixelType::Gray16, 15).unwrap();
        let mut stack = Stack::from_plane(plane);
        stack.calibration = Some(cal);
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("line.tif"),
                title: None,
                stack,
                roi: None,
                contrast: Contrast::default(),
            },
        );
        desktop.active_image().unwrap().set_selection(poly);
        desktop.plot(true);
        let plot = desktop.plot.as_ref().expect("polyline profile created");
        assert_eq!(plot.title, "Plot Profile");
        assert_eq!(plot.x_step, 0.5);
        assert_eq!(plot.x_label, "Distance (mm)");
        assert!(!plot.values.is_empty());
        assert_eq!(
            plot.summary(),
            format!(
                "title=Plot Profile;count={};x_min=0;x_step=0.5;x_label=Distance (mm)",
                plot.values.len()
            )
        );
        let tsv = plot.to_tsv();
        assert!(tsv.starts_with("Distance (mm)\tIntensity\n0\t15\n0.5\t15\n"));

        desktop.active_image().unwrap().set_selection(free);
        desktop.plot(true);
        let free_plot = desktop.plot.as_ref().expect("freeline profile created");
        assert_eq!(free_plot.title, "Plot Profile");
        assert_eq!(free_plot.x_step, 0.5);
        assert!(!free_plot.values.is_empty());
    }
}
