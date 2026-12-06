use super::*;
use imagejrs_core::{
    Calibration, CustomHistogram, IntensityMeasurement, Operation, Point, histogram_stack,
    histogram_with, profile,
};

#[derive(Clone, Copy)]
pub(super) enum EditCommand {
    Undo,
    Copy,
    Paste,
    Duplicate,
    Crop,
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
    Threshold,
    Mask,
    Erode,
    Dilate,
    Particles,
}

impl ProcessingCommand {
    fn name(self) -> &'static str {
        match self {
            Self::Gaussian => "Gaussian Blur",
            Self::Median => "Median",
            Self::Add => "Add",
            Self::Subtract => "Subtract",
            Self::Threshold => "Threshold",
            Self::Mask => "Convert to Mask",
            Self::Erode => "Erode",
            Self::Dilate => "Dilate",
            Self::Particles => "Analyze Particles",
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

pub(super) enum CommandPanel {
    Process {
        kind: ProcessingCommand,
        a: f64,
        b: f64,
        stack: bool,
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
}

impl Default for ResultColumns {
    fn default() -> Self {
        Self {
            area: true,
            mean: true,
            min_max: true,
            std_dev: false,
            length: false,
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
    fn current(&self) -> usize {
        self.stack
            .index(self.channel, self.slice, self.frame)
            .expect("valid C/Z/T index")
    }

    fn replace_planes(&mut self, changes: Vec<(usize, Plane)>, reset_contrast: bool) {
        let original = changes
            .into_iter()
            .map(|(index, plane)| (index, self.stack.replace_plane(index, plane).unwrap()))
            .collect();
        self.undo = Some(Undo {
            planes: original,
            calibration: self.stack.calibration.clone(),
            dirty: self.dirty,
            selection: self.selection(),
            contrast: self.contrast,
            threshold: self.threshold,
        });
        self.dirty = true;
        self.threshold = None;
        if reset_contrast {
            self.contrast = Contrast::for_plane(self.plane());
        }
    }

    fn undo(&mut self) {
        let Some(state) = self.undo.take() else {
            return;
        };
        for (index, plane) in state.planes {
            self.stack.replace_plane(index, plane);
        }
        self.stack.calibration = state.calibration;
        self.contrast = state.contrast;
        self.threshold = state.threshold;
        self.dirty = state.dirty;
        self.roi = None;
        self.selection = None;
        if let Some(selection) = state.selection {
            self.set_selection(selection);
        }
    }
}

pub(super) fn line_length(selection: &Selection, calibration: Option<&Calibration>) -> Option<f64> {
    let points: &[Point] = match selection {
        Selection::Line(points) => points,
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

impl Desktop {
    pub(super) fn edit(&mut self, ctx: &Context, command: EditCommand) {
        let clipboard = self.clipboard.as_ref();
        let Some(index) = self
            .images
            .iter()
            .position(|image| Some(image.id) == self.active)
        else {
            return;
        };
        let image = &mut self.images[index];
        let crop = image.selection().as_ref().and_then(Selection::bounds);
        match command {
            EditCommand::Undo => {
                image.undo();
                update_texture(ctx, image);
            }
            EditCommand::Copy | EditCommand::Duplicate => {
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
                if matches!(command, EditCommand::Copy) {
                    self.clipboard = Some(plane);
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
                let Some(clipboard) = clipboard else { return };
                let position = crop.map_or([0, 0], |roi| [roi.x0, roi.y0]);
                match image.plane().paste(clipboard, position) {
                    Ok(plane) => {
                        image.replace_planes(vec![(image.current(), plane)], false);
                        update_texture(ctx, image);
                    }
                    Err(error) => self.report(Err(error.to_string())),
                }
            }
            _ => {
                let (black, white) = image.contrast.levels();
                let operation = match command {
                    EditCommand::FlipHorizontal => Operation::FlipHorizontal,
                    EditCommand::FlipVertical => Operation::FlipVertical,
                    EditCommand::RotateLeft => Operation::RotateLeft,
                    EditCommand::RotateRight => Operation::RotateRight,
                    EditCommand::To8 => {
                        let (black, white) = display_range(image.plane(), black, white);
                        Operation::To8 { black, white }
                    }
                    EditCommand::To16 => {
                        let (black, white) = display_range(image.plane(), black, white);
                        Operation::To16 { black, white }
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
                self.apply_operation(ctx, operation, true, reset, rotate, true);
            }
        }
    }

    pub(super) fn processing(&mut self, _ctx: &Context, command: ProcessingCommand) {
        let Some(image) = self.active_image() else {
            return;
        };
        let target = image.id;
        let default_range = image
            .threshold
            .unwrap_or_else(|| finite_intensity_range(std::iter::once(image.plane())));
        let (a, b) = match command {
            ProcessingCommand::Threshold | ProcessingCommand::Mask => default_range,
            ProcessingCommand::Particles => (0.0, 1e12),
            ProcessingCommand::Gaussian | ProcessingCommand::Median => (2.0, 0.0),
            _ => (0.0, 0.0),
        };
        self.command_panel = Some(CommandPanel::Process {
            kind: command,
            a,
            b,
            stack: false,
        });
        self.command_image = Some(target);
    }

    fn apply_operation(
        &mut self,
        ctx: &Context,
        operation: Operation,
        stack: bool,
        reset: bool,
        rotate: bool,
        whole_image: bool,
    ) {
        let Some(image) = self.active_image() else {
            return;
        };
        let selection = if whole_image { None } else { image.selection() };
        let changes = if stack {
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
                image.replace_planes(changes, reset);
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
            }
            Err(error) => self.report(Err(error.to_string())),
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
            CommandPanel::Process { kind, .. } => (kind.name(), [370.0, 210.0]),
            CommandPanel::Scale { .. } => ("Set Scale", [370.0, 210.0]),
            CommandPanel::Measurements => ("Set Measurements", [370.0, 210.0]),
            CommandPanel::MergeChannels { .. } => ("Merge Channels", [370.0, 310.0]),
            CommandPanel::ArrangeChannels { .. } => ("Arrange Channels", [370.0, 160.0]),
        };
        let stack_available = target_window.is_some_and(|image| image.stack.planes().len() > 1);
        let (closed, apply, preview) = ctx.show_viewport_immediate(
            ViewportId::from_hash_of(title),
            ViewportBuilder::default()
                .with_title(title)
                .with_inner_size(panel_size)
                .with_position([620.0, 145.0]),
            |ui, _| {
                panel_background(ui);
                let mut preview = false;
                match &mut panel {
                    CommandPanel::Process { kind, a, b, stack } => {
                        match kind {
                            ProcessingCommand::Threshold | ProcessingCommand::Mask => {
                                ui.add(egui::DragValue::new(a).prefix("Lower "));
                                ui.add(egui::DragValue::new(b).prefix("Upper "));
                                if *kind == ProcessingCommand::Threshold {
                                    ui.horizontal(|ui| {
                                        preview = ui.button("Preview").clicked();
                                        if stack_available
                                            && ui.checkbox(stack, "Process entire stack").changed()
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
                                ui.add(egui::DragValue::new(a).prefix("Minimum area "));
                                ui.add(egui::DragValue::new(b).prefix("Maximum area "));
                            }
                            ProcessingCommand::Gaussian => {
                                ui.add(egui::DragValue::new(a).prefix("Sigma ").speed(0.1));
                            }
                            ProcessingCommand::Median => {
                                ui.add(egui::DragValue::new(a).prefix("Radius ").speed(0.1));
                            }
                            ProcessingCommand::Add | ProcessingCommand::Subtract => {
                                ui.add(egui::DragValue::new(a).prefix("Value ").speed(0.25));
                            }
                            _ => {}
                        }
                        if stack_available && *kind != ProcessingCommand::Threshold {
                            ui.checkbox(stack, "Process entire stack");
                        }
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
                        ui.checkbox(&mut self.columns.area, "Area");
                        ui.checkbox(&mut self.columns.mean, "Mean gray value");
                        ui.checkbox(&mut self.columns.std_dev, "Standard deviation");
                        ui.checkbox(&mut self.columns.min_max, "Min & max gray value");
                        ui.checkbox(&mut self.columns.length, "Length");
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
                let apply = ui.button("OK").clicked();
                if let Some(name) = &target_name {
                    ui.label(name);
                }
                (
                    ui.input(|input| input.viewport().close_requested()),
                    apply,
                    preview,
                )
            },
        );
        if preview || apply {
            let previous = self.active;
            if target.is_some() {
                self.active = target;
            }
            match &panel {
                CommandPanel::Process { kind, a, b, stack } => match kind {
                    ProcessingCommand::Threshold => {
                        if a <= b && a.is_finite() && b.is_finite() {
                            if let Some(image) = self.active_image() {
                                image.threshold = Some((*a, *b));
                                update_texture(ctx, image);
                            }
                        } else {
                            self.report(Err("Threshold bounds must be finite and ordered".into()));
                        }
                    }
                    ProcessingCommand::Particles => self.analyze_particles(*a, *b, *stack),
                    _ => {
                        let operation = match kind {
                            ProcessingCommand::Gaussian => Operation::Gaussian(*a),
                            ProcessingCommand::Median => Operation::Median(*a),
                            ProcessingCommand::Add => Operation::Add(*a),
                            ProcessingCommand::Subtract => Operation::Add(-*a),
                            ProcessingCommand::Mask => Operation::Mask { low: *a, high: *b },
                            ProcessingCommand::Erode => Operation::Erode,
                            ProcessingCommand::Dilate => Operation::Dilate,
                            _ => unreachable!(),
                        };
                        self.apply_operation(
                            ctx,
                            operation,
                            *stack,
                            *kind == ProcessingCommand::Mask,
                            false,
                            false,
                        );
                    }
                },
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
            if target.is_some() {
                self.active = previous;
            }
        }
        if !closed && !apply {
            self.command_panel = Some(panel);
        }
    }

    fn analyze_particles(&mut self, minimum: f64, maximum: f64, stack: bool) {
        let Some(image) = self.active_image() else {
            return;
        };
        let selection = image.selection();
        let area = image
            .stack
            .calibration
            .as_ref()
            .map_or(1.0, Calibration::pixel_area);
        let unit = image
            .stack
            .calibration
            .as_ref()
            .map_or("pixel^2".to_owned(), |c| format!("{}^2", c.unit));
        let axes = image.stack.axes;
        let mut rows = Vec::new();
        let indices: Box<dyn Iterator<Item = usize>> = if stack {
            Box::new(0..image.stack.planes().len())
        } else {
            Box::new(std::iter::once(image.current()))
        };
        for index in indices {
            let plane = &image.stack.planes()[index];
            let particles = match plane.particles(selection.as_ref()) {
                Ok(particles) => particles,
                Err(error) => {
                    self.report(Err(error.to_string()));
                    return;
                }
            };
            for particle in particles {
                let particle_area = particle.count as f64 * area;
                if !(minimum..=maximum).contains(&particle_area) {
                    continue;
                }
                rows.push(ResultsRow {
                    source: image.source.clone(),
                    title: image.title(),
                    area: particle_area,
                    area_unit: unit.clone(),
                    length: None,
                    channel: index % axes.channels + 1,
                    slice: index / axes.channels % axes.slices + 1,
                    frame: index / (axes.channels * axes.slices) + 1,
                    measurement: IntensityMeasurement {
                        roi: particle.bounds,
                        count: particle.count,
                        sum: particle.count as f64 * 255.0,
                        mean: 255.0,
                        min: 255.0,
                        max: 255.0,
                        std_dev: 0.0,
                    },
                });
            }
        }
        let count = rows.len();
        self.results.extend(rows);
        self.results_open = true;
        self.report(Ok(format!("Found {count} particles")));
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
            }) if a == 42.0 && b == 42.0
        ));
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
