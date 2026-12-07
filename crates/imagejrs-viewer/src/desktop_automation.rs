use crate::canvas::{Contrast, Lut};
use eframe::egui::{self, Context, ViewportId};
use imagejrs_core::{
    AutoThresholdMethod, Interpolation, LutId, Operation, ParticleOptions, ParticleOutput,
    PixelType, Plane, Point, ProjectionMethod, RectRoi, SampleKind, Selection, Stack, WandMode,
    wand_trace,
};
use imagejrs_document::{
    export_results_csv, read_rois, save_plane_bmp, save_plane_gif, save_plane_jpeg, save_plane_png,
    save_plane_tiff, save_stack_tiff, write_rois,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use super::dialogs::ExtendedDialogApply;
use super::menus::Action;
use super::state::{ActiveTool, LutChoice};
use super::{ColorMode, Desktop, ImageWindow, Opened, update_texture};

/// Outcome returned by executing a single desktop automation command.
pub(crate) enum AutomationOutcome {
    Immediate(String),
    WaitForLoad,
    WaitForCapture {
        rx: mpsc::Receiver<egui::ColorImage>,
        save_path: Option<PathBuf>,
    },
    Quit(String),
}

/// Attaches a one-shot OpenGL framebuffer readback callback when `slot` targets `id`.
pub(super) fn attach_capture(
    slot: &mut Option<(ViewportId, mpsc::Sender<egui::ColorImage>)>,
    ui: &egui::Ui,
    id: ViewportId,
) {
    if !slot.as_ref().is_some_and(|(target, _)| *target == id) {
        return;
    }
    let (_, tx) = slot.take().expect("capture slot present");
    let sender = Mutex::new(Some(tx));
    let callback = eframe::egui_glow::CallbackFn::new(move |info, painter| {
        if let Ok(mut guard) = sender.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(painter.read_screen_rgba(info.screen_size_px));
        }
    });
    ui.ctx()
        .layer_painter(egui::LayerId::new(
            egui::Order::Debug,
            ui.scope_id().with("smoke_capture"),
        ))
        .add(egui::PaintCallback {
            rect: ui.max_rect(),
            callback: Arc::new(callback),
        });
}

impl Desktop {
    /// Returns whether an asynchronous image load is still in progress.
    pub(crate) fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Returns the result of the most recently completed asynchronous `open` command.
    pub(crate) fn open_outcome(&self) -> Result<String, String> {
        if self.error {
            Err(self.status.clone())
        } else {
            Ok(self
                .images
                .iter()
                .find(|image| Some(image.id) == self.active)
                .map_or_else(|| self.status.clone(), ImageWindow::title))
        }
    }

    /// Executes a single line command from the isolated-desktop smoke harness.
    pub(crate) fn run_automation(
        &mut self,
        ctx: &Context,
        line: &str,
    ) -> Result<AutomationOutcome, String> {
        let trimmed = line.trim();
        let (verb, rest) = split_command(trimmed);
        if verb.is_empty() {
            return Err("Empty automation command".into());
        }
        match verb {
            "open" => {
                if self.loading.is_some() {
                    return Err("Another image load is already in progress".into());
                }
                if rest.is_empty() {
                    return Err("open requires a file path".into());
                }
                self.load(ctx, PathBuf::from(rest), false);
                Ok(AutomationOutcome::WaitForLoad)
            }
            "activate" => {
                if rest.is_empty() {
                    return Err("activate requires a window title".into());
                }
                let id = self
                    .images
                    .iter()
                    .find(|image| image.title() == rest)
                    .map(|image| image.id)
                    .ok_or_else(|| format!("Image '{rest}' is not open"))?;
                self.active = Some(id);
                ctx.request_repaint_of(id);
                Ok(AutomationOutcome::Immediate(rest.to_owned()))
            }
            "close" => {
                if let Some(image) = self.active_image() {
                    image.dirty = false;
                }
                self.perform(ctx, Action::Close);
                Ok(AutomationOutcome::Immediate("closed".into()))
            }
            "quit" => {
                for image in &mut self.images {
                    image.dirty = false;
                }
                self.perform(ctx, Action::Quit);
                Ok(AutomationOutcome::Quit("quit".into()))
            }
            "slice" => {
                let index = parse_one_based(rest, "slice")?;
                let image = self.require_active_image()?;
                if index > image.stack.axes.slices {
                    return Err(format!(
                        "slice {index} exceeds stack slices ({})",
                        image.stack.axes.slices
                    ));
                }
                image.slice = index - 1;
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(format!("slice={index}")))
            }
            "next_slice" => {
                self.require_active_image()?;
                self.perform(ctx, Action::NextSlice);
                let slice = self.require_active_image()?.slice + 1;
                Ok(AutomationOutcome::Immediate(format!("slice={slice}")))
            }
            "prev_slice" => {
                self.require_active_image()?;
                self.perform(ctx, Action::PreviousSlice);
                let slice = self.require_active_image()?.slice + 1;
                Ok(AutomationOutcome::Immediate(format!("slice={slice}")))
            }
            "channel" => {
                let index = parse_one_based(rest, "channel")?;
                let image = self.require_active_image()?;
                if index > image.stack.axes.channels {
                    return Err(format!(
                        "channel {index} exceeds stack channels ({})",
                        image.stack.axes.channels
                    ));
                }
                let prev = image.channel;
                image.channel = index - 1;
                if image.channel != prev {
                    image.sync_channel_switch(prev);
                }
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(format!("channel={index}")))
            }
            "frame" => {
                let index = parse_one_based(rest, "frame")?;
                let image = self.require_active_image()?;
                if index > image.stack.axes.frames {
                    return Err(format!(
                        "frame {index} exceeds stack frames ({})",
                        image.stack.axes.frames
                    ));
                }
                image.frame = index - 1;
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(format!("frame={index}")))
            }
            "zoom_in" => {
                self.require_active_image()?;
                self.perform(ctx, Action::ZoomIn);
                let scale = self.require_active_image()?.canvas.scale();
                Ok(AutomationOutcome::Immediate(format!("scale={scale:.4}")))
            }
            "zoom_out" => {
                self.require_active_image()?;
                self.perform(ctx, Action::ZoomOut);
                let scale = self.require_active_image()?.canvas.scale();
                Ok(AutomationOutcome::Immediate(format!("scale={scale:.4}")))
            }
            "fit" => {
                self.require_active_image()?;
                self.perform(ctx, Action::ZoomFit);
                let scale = self.require_active_image()?.canvas.scale();
                Ok(AutomationOutcome::Immediate(format!("scale={scale:.4}")))
            }
            "contrast_open" => {
                self.require_active_image()?;
                self.perform(ctx, Action::BrightnessContrast);
                Ok(AutomationOutcome::Immediate("contrast_open".into()))
            }
            "contrast_set" => {
                let [black, white] = parse_u16s::<2>(rest, "contrast_set <black> <white>")?;
                if black >= white {
                    return Err(format!(
                        "contrast_set requires black < white, got {black}..={white}"
                    ));
                }
                let image = self.require_active_image()?;
                let contrast = Contrast::from_levels(black, white);
                image.contrast = contrast;
                if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                    *slot = contrast;
                }
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(format!(
                    "contrast={black}..{white}"
                )))
            }
            "contrast_auto" => {
                let image = self.require_active_image()?;
                let contrast = Contrast::for_plane(image.plane());
                image.contrast = contrast;
                if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                    *slot = contrast;
                }
                update_texture(ctx, image);
                let (black, white) = contrast.levels();
                Ok(AutomationOutcome::Immediate(format!(
                    "contrast={black}..{white}"
                )))
            }
            "contrast_reset" => {
                let image = self.require_active_image()?;
                let contrast = image.original_contrast;
                image.contrast = contrast;
                if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                    *slot = contrast;
                }
                update_texture(ctx, image);
                let (black, white) = contrast.levels();
                Ok(AutomationOutcome::Immediate(format!(
                    "contrast={black}..{white}"
                )))
            }
            "lut" => {
                let (lut_id, display_name) = if let Ok(legacy) = parse_lut(rest) {
                    let id = match LutChoice::from_canvas_lut(legacy) {
                        LutChoice::Builtin(id) => id,
                        LutChoice::Custom { .. } => LutId::Grays,
                    };
                    (id, format!("{legacy:?}"))
                } else if let Some(&id) = LutId::ALL
                    .iter()
                    .find(|id| id.label().eq_ignore_ascii_case(rest.trim()))
                {
                    (id, id.label().to_owned())
                } else {
                    return Err(format!("Unknown LUT '{}'", rest.trim()));
                };
                self.require_active_image()?;
                self.perform(ctx, Action::SetLut(lut_id));
                Ok(AutomationOutcome::Immediate(format!("lut={display_name}")))
            }
            "composite" => {
                let image = self.require_active_image()?;
                if image.stack.axes.channels <= 1 {
                    return Err("composite requires an image with more than 1 channel".into());
                }
                let current = image.is_composite();
                let enabled = match rest.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    "toggle" | "" => !current,
                    other => {
                        return Err(format!(
                            "composite expects on, off, or toggle; got '{other}'"
                        ));
                    }
                };
                if current != enabled {
                    self.perform(ctx, Action::ToggleComposite);
                }
                let composite = self.require_active_image()?.is_composite();
                Ok(AutomationOutcome::Immediate(format!(
                    "composite={composite}"
                )))
            }
            "new_image" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 5 {
                    return Err(
                        "Usage: new_image <title> <gray8|gray16|gray32|rgb8|rgb16|rgba8|rgba16> <width> <height> <fill>"
                            .into(),
                    );
                }
                let title = parts[0].to_owned();
                let kind = parse_pixel_type(parts[1])?;
                let width: u32 = parts[2]
                    .parse()
                    .map_err(|_| format!("Invalid width '{}'", parts[2]))?;
                let height: u32 = parts[3]
                    .parse()
                    .map_err(|_| format!("Invalid height '{}'", parts[3]))?;
                let fill: u16 = parts[4]
                    .parse()
                    .map_err(|_| format!("Invalid fill '{}'", parts[4]))?;
                let plane = Plane::blank(width, height, kind, fill).map_err(|e| e.to_string())?;
                let contrast = Contrast::for_plane(&plane);
                self.add_image(
                    ctx,
                    Opened {
                        source: PathBuf::new(),
                        title: Some(title.clone()),
                        stack: Stack::from_plane(plane),
                        roi: None,
                        contrast,
                    },
                );
                Ok(AutomationOutcome::Immediate(title))
            }
            "channels_open" => {
                self.perform(ctx, Action::ChannelsTool);
                Ok(AutomationOutcome::Immediate("channels_open".into()))
            }
            "channels_close" => {
                self.channels_tool_open = false;
                Ok(AutomationOutcome::Immediate("channels_close".into()))
            }
            "color_mode" => {
                let mode = match rest.trim().to_ascii_lowercase().as_str() {
                    "composite" => ColorMode::Composite,
                    "color" => ColorMode::Color,
                    "grayscale" | "gray" => ColorMode::Grayscale,
                    other => {
                        return Err(format!(
                            "color_mode expects composite, color, or grayscale; got '{other}'"
                        ));
                    }
                };
                let image = self.require_active_image()?;
                if mode == ColorMode::Composite && image.stack.axes.channels <= 1 {
                    return Err("composite color_mode requires more than 1 channel".into());
                }
                image.color_mode = mode;
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(format!("color_mode={mode:?}")))
            }
            "channel_visible" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() != 2 {
                    return Err("Usage: channel_visible <1-based-channel> <on|off|toggle>".into());
                }
                let index = parse_one_based(parts[0], "channel_visible")?;
                let image = self.require_active_image()?;
                image.sync_channel_metadata();
                if index > image.stack.axes.channels {
                    return Err(format!(
                        "channel {index} exceeds stack channels ({})",
                        image.stack.axes.channels
                    ));
                }
                let slot = index - 1;
                let next = match parts[1].to_ascii_lowercase().as_str() {
                    "on" | "true" => true,
                    "off" | "false" => false,
                    "toggle" => !image.channel_enabled[slot],
                    other => {
                        return Err(format!(
                            "channel_visible expects on, off, or toggle; got '{other}'"
                        ));
                    }
                };
                image.channel_enabled[slot] = next;
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(format!("c{index}={next}")))
            }
            "split_channels" => {
                let titles = self.split_channels(ctx)?;
                Ok(AutomationOutcome::Immediate(titles.join(",")))
            }
            "merge_channels" => {
                let parts = split_quoted_args(rest)?;
                if parts.len() < 3 {
                    return Err(
                        "Usage: merge_channels <composite|rgb> <keep|close> c1=<title> ...".into(),
                    );
                }
                let create_composite = match parts[0].to_ascii_lowercase().as_str() {
                    "composite" => true,
                    "rgb" => false,
                    other => {
                        return Err(format!(
                            "merge_channels mode expects composite or rgb, got '{other}'"
                        ));
                    }
                };
                let keep_sources = match parts[1].to_ascii_lowercase().as_str() {
                    "keep" => true,
                    "close" => false,
                    other => {
                        return Err(format!(
                            "merge_channels source handling expects keep or close, got '{other}'"
                        ));
                    }
                };
                let mut slots = [None; 7];
                for spec in &parts[2..] {
                    let (key, title) = spec
                        .split_once('=')
                        .ok_or_else(|| format!("Expected slot=title, got '{spec}'"))?;
                    let slot_idx = match key.to_ascii_lowercase().as_str() {
                        "c1" | "red" => 0,
                        "c2" | "green" => 1,
                        "c3" | "blue" => 2,
                        "c4" | "gray" => 3,
                        "c5" | "cyan" => 4,
                        "c6" | "magenta" => 5,
                        "c7" | "yellow" => 6,
                        other => return Err(format!("Unknown merge channel slot '{other}'")),
                    };
                    if title != "*None*" {
                        let id = self
                            .images
                            .iter()
                            .find(|img| img.title() == title)
                            .map(|img| img.id)
                            .ok_or_else(|| format!("Merge source '{title}' is not open"))?;
                        slots[slot_idx] = Some(id);
                    }
                }
                let merged_title =
                    self.apply_merge_channels(ctx, slots, create_composite, keep_sources)?;
                Ok(AutomationOutcome::Immediate(merged_title))
            }
            "make_composite" => {
                let title = self.make_composite(ctx)?;
                let channels = self.require_active_image()?.stack.axes.channels;
                Ok(AutomationOutcome::Immediate(format!(
                    "{title};channels={channels}"
                )))
            }
            "stack_to_rgb" => {
                let title = self.stack_to_rgb(ctx)?;
                Ok(AutomationOutcome::Immediate(title))
            }
            "arrange_channels" => {
                if rest.trim().is_empty() {
                    return Err("Usage: arrange_channels <1-based-comma-order>".into());
                }
                let count = self.apply_arrange_channels(ctx, rest)?;
                Ok(AutomationOutcome::Immediate(format!("channels={count}")))
            }
            "select_rect" => {
                let [x0, y0, x1, y1] = parse_u32s::<4>(rest, "select_rect <x0> <y0> <x1> <y1>")?;
                let roi = valid_rect(x0, y0, x1, y1)?;
                self.set_active_selection(ctx, Selection::Rectangle(roi))?;
                Ok(AutomationOutcome::Immediate(format!(
                    "rect={x0},{y0}..{x1},{y1}"
                )))
            }
            "select_ellipse" => {
                let [x0, y0, x1, y1] = parse_u32s::<4>(rest, "select_ellipse <x0> <y0> <x1> <y1>")?;
                let roi = valid_rect(x0, y0, x1, y1)?;
                self.set_active_selection(ctx, Selection::Ellipse(roi))?;
                Ok(AutomationOutcome::Immediate(format!(
                    "ellipse={x0},{y0}..{x1},{y1}"
                )))
            }
            "select_line" => {
                let [x0, y0, x1, y1] = parse_u32s::<4>(rest, "select_line <x0> <y0> <x1> <y1>")?;
                self.set_active_selection(ctx, Selection::Line([[x0, y0], [x1, y1]]))?;
                Ok(AutomationOutcome::Immediate(format!(
                    "line={x0},{y0}->{x1},{y1}"
                )))
            }
            "select_polyline" => {
                let points = parse_points(rest, 2, "select_polyline")?;
                let len = points.len();
                self.set_active_selection(ctx, Selection::Polyline(points))?;
                Ok(AutomationOutcome::Immediate(format!("polyline={len}")))
            }
            "select_freeline" => {
                let points = parse_points(rest, 2, "select_freeline")?;
                let len = points.len();
                self.set_active_selection(ctx, Selection::Freeline(points))?;
                Ok(AutomationOutcome::Immediate(format!("freeline={len}")))
            }
            "select_polygon" => {
                let points = parse_points(rest, 3, "select_polygon")?;
                let len = points.len();
                self.set_active_selection(ctx, Selection::Polygon(points))?;
                Ok(AutomationOutcome::Immediate(format!("polygon={len}")))
            }
            "select_freehand" => {
                let points = parse_points(rest, 3, "select_freehand")?;
                let len = points.len();
                self.set_active_selection(ctx, Selection::Freehand(points))?;
                Ok(AutomationOutcome::Immediate(format!("freehand={len}")))
            }
            "select_point" => {
                let [x, y] = parse_u32s::<2>(rest, "select_point <x> <y>")?;
                self.set_active_selection(ctx, Selection::Point([x, y]))?;
                Ok(AutomationOutcome::Immediate(format!("point={x},{y}")))
            }
            "deselect" => {
                self.perform(ctx, Action::SelectNone);
                if let Some(image) = self.active_image() {
                    ctx.request_repaint_of(image.id);
                }
                Ok(AutomationOutcome::Immediate("deselected".into()))
            }
            "measure" => {
                self.require_active_image()?;
                let before = self.results.len();
                self.error = false;
                self.perform(ctx, Action::Measure);
                if self.error {
                    return Err(self.status.clone());
                }
                if self.results.len() == before {
                    return Err("measure did not append a Results row".into());
                }
                let row = self.results.last().expect("new measurement row");
                let length = row
                    .length
                    .map_or_else(|| "none".into(), |value| format!("{value:.12}"));
                Ok(AutomationOutcome::Immediate(format!(
                    "rows={};count={};sum={};mean={};area={};unit={};length={length};c={};z={};t={};title={}",
                    self.results.len(),
                    row.measurement.count,
                    row.measurement.sum,
                    row.measurement.mean,
                    row.area,
                    row.area_unit,
                    row.channel,
                    row.slice,
                    row.frame,
                    row.title
                )))
            }
            "export_results" => {
                if rest.is_empty() {
                    return Err("export_results requires a path".into());
                }
                export_results_csv(Path::new(rest), &self.results)
                    .map_err(|error| error.to_string())?;
                Ok(AutomationOutcome::Immediate(format!(
                    "exported_rows={}",
                    self.results.len()
                )))
            }
            "roi_add" => {
                let before = self.roi_entries.len();
                self.perform(ctx, Action::AddToManager);
                if self.roi_entries.len() == before {
                    return Err("roi_add requires an active image with a selection".into());
                }
                Ok(AutomationOutcome::Immediate(format!(
                    "rois={}",
                    self.roi_entries.len()
                )))
            }
            "roi_open" => {
                if rest.is_empty() {
                    return Err("roi_open requires a path".into());
                }
                let rois = read_rois(Path::new(rest)).map_err(|error| error.to_string())?;
                self.roi_entries.extend(rois);
                self.roi_manager_open = true;
                if !self.roi_entries.is_empty() && self.roi_selected.is_none() {
                    self.roi_selected = Some(0);
                }
                Ok(AutomationOutcome::Immediate(format!(
                    "rois={}",
                    self.roi_entries.len()
                )))
            }
            "roi_restore" => {
                let index: usize = rest
                    .parse()
                    .map_err(|_| format!("Invalid 0-based ROI index '{rest}'"))?;
                let entry = self
                    .roi_entries
                    .get(index)
                    .cloned()
                    .ok_or_else(|| format!("ROI index {index} out of range"))?;
                self.roi_selected = Some(index);
                let image = self.require_active_image()?;
                if !image.restore_roi(&entry) {
                    return Err(format!(
                        "ROI {} does not fit this image or slice",
                        entry.name
                    ));
                }
                update_texture(ctx, image);
                Ok(AutomationOutcome::Immediate(entry.name))
            }
            "roi_save" => {
                if rest.is_empty() {
                    return Err("roi_save requires a path".into());
                }
                write_rois(Path::new(rest), &self.roi_entries)
                    .map_err(|error| error.to_string())?;
                Ok(AutomationOutcome::Immediate(format!(
                    "saved_rois={}",
                    self.roi_entries.len()
                )))
            }
            "histogram" | "profile" => {
                self.require_active_image()?;
                self.error = false;
                let action = if verb == "histogram" {
                    Action::Histogram
                } else {
                    Action::PlotProfile
                };
                self.perform(ctx, action);
                if self.error {
                    return Err(self.status.clone());
                }
                let summary = self
                    .plot
                    .as_ref()
                    .map(super::Plot::summary)
                    .ok_or_else(|| format!("{verb} did not open a plot"))?;
                Ok(AutomationOutcome::Immediate(summary))
            }
            "export_plot" => {
                if rest.is_empty() {
                    return Err("export_plot requires a path".into());
                }
                let plot = self
                    .plot
                    .as_ref()
                    .ok_or_else(|| "No plot is currently open".to_owned())?;
                std::fs::write(Path::new(rest), plot.to_tsv())
                    .map_err(|error| error.to_string())?;
                Ok(AutomationOutcome::Immediate(plot.summary()))
            }
            "project" => {
                let slices = self.require_active_image()?.stack.axes.slices;
                if slices <= 1 {
                    return Err("project requires a stack with slices > 1".into());
                }
                let title = self.apply_z_project(ctx, ProjectionMethod::Max, 1, slices)?;
                Ok(AutomationOutcome::Immediate(title))
            }
            "z_project" => {
                let parts = split_quoted_args(rest)?;
                if parts.is_empty() || parts.len() > 3 {
                    return Err(
                        "Usage: z_project <max|min|average|sum|stddev|median> [start_slice] [stop_slice]"
                            .into(),
                    );
                }
                let method = parse_projection_method(&parts[0])?;
                let slices = self.require_active_image()?.stack.axes.slices;
                let start = if parts.len() >= 2 {
                    parse_one_based(&parts[1], "start_slice")?
                } else {
                    1
                };
                let stop = if parts.len() == 3 {
                    parse_one_based(&parts[2], "stop_slice")?
                } else {
                    slices
                };
                let title = self.apply_z_project(ctx, method, start, stop)?;
                Ok(AutomationOutcome::Immediate(title))
            }
            "duplicate" => {
                let parts = split_quoted_args(rest)?;
                let (default_title, is_stack, slices) = {
                    let image = self.require_active_image()?;
                    (
                        format!("{}-1", image.title()),
                        image.stack.planes().len() > 1,
                        image.stack.axes.slices,
                    )
                };
                let mut title = default_title;
                let mut duplicate_stack = is_stack;
                let mut range = format!("1-{slices}");
                for arg in parts {
                    if arg.eq_ignore_ascii_case("stack") {
                        duplicate_stack = true;
                    } else if arg.eq_ignore_ascii_case("plane") {
                        duplicate_stack = false;
                    } else if let Some(val) = arg.strip_prefix("title=") {
                        title = val.to_owned();
                    } else if let Some(val) = arg.strip_prefix("slices=") {
                        range = val.to_owned();
                        duplicate_stack = true;
                    } else {
                        return Err(format!("Unknown duplicate option '{arg}'"));
                    }
                }
                let out_title = self.apply_duplicate(ctx, &title, duplicate_stack, &range)?;
                Ok(AutomationOutcome::Immediate(out_title))
            }
            "undo" => {
                let image = self.require_active_image()?;
                if image.undo_stack.is_empty() {
                    return Err("Nothing to undo".into());
                }
                self.perform(ctx, Action::Undo);
                let image = self.require_active_image()?;
                Ok(AutomationOutcome::Immediate(format!(
                    "undo;undo_steps={};redo_steps={}",
                    image.undo_stack.len(),
                    image.redo_stack.len()
                )))
            }
            "redo" => {
                let image = self.require_active_image()?;
                if image.redo_stack.is_empty() {
                    return Err("Nothing to redo".into());
                }
                self.perform(ctx, Action::Redo);
                let image = self.require_active_image()?;
                Ok(AutomationOutcome::Immediate(format!(
                    "redo;undo_steps={};redo_steps={}",
                    image.undo_stack.len(),
                    image.redo_stack.len()
                )))
            }
            "invert" => {
                self.require_active_image()?;
                self.error = false;
                self.perform(ctx, Action::Invert);
                if self.error {
                    return Err(self.status.clone());
                }
                Ok(AutomationOutcome::Immediate("invert".into()))
            }
            "fill" | "clear" | "clear_outside" => {
                let default_val = if verb == "fill" { 255.0 } else { 0.0 };
                let value = if rest.trim().is_empty() {
                    default_val
                } else {
                    rest.trim()
                        .parse::<f64>()
                        .map_err(|_| format!("Invalid {verb} value '{rest}'"))?
                };
                if verb == "clear_outside" && self.require_active_image()?.selection().is_none() {
                    return Err("clear_outside requires an active selection".into());
                }
                let op = match verb {
                    "fill" => Operation::Fill(value),
                    "clear" => Operation::Clear(value),
                    _ => Operation::ClearOutside(value),
                };
                self.apply_operation(ctx, op, false, false, false, false)?;
                Ok(AutomationOutcome::Immediate(format!("{verb}={value}")))
            }
            "auto_threshold" => {
                let parts = split_quoted_args(rest)?;
                let mut method = AutoThresholdMethod::Default;
                let mut apply = false;
                let mut stack = false;
                for arg in parts {
                    match arg.to_ascii_lowercase().as_str() {
                        "default" => method = AutoThresholdMethod::Default,
                        "otsu" => method = AutoThresholdMethod::Otsu,
                        "triangle" => method = AutoThresholdMethod::Triangle,
                        "apply" => apply = true,
                        "preview" => apply = false,
                        "stack" => stack = true,
                        other => return Err(format!("Unknown auto_threshold option '{other}'")),
                    }
                }
                let (low, high) = self.compute_auto_threshold(ctx, method)?;
                if apply {
                    self.apply_operation(
                        ctx,
                        Operation::Mask { low, high },
                        stack,
                        true,
                        false,
                        false,
                    )?;
                    Ok(AutomationOutcome::Immediate(format!(
                        "low={low};high={high};applied=true"
                    )))
                } else {
                    Ok(AutomationOutcome::Immediate(format!(
                        "low={low};high={high};applied=false"
                    )))
                }
            }
            "math_op" => {
                let parts = split_quoted_args(rest)?;
                if parts.len() < 2 || parts.len() > 3 {
                    return Err("Usage: math_op <add|sub|mul|div> <value> [stack]".into());
                }
                let value: f64 = parts[1]
                    .parse()
                    .map_err(|_| format!("Invalid math_op value '{}'", parts[1]))?;
                let stack = match parts.get(2).map(|s| s.to_ascii_lowercase()).as_deref() {
                    None => false,
                    Some("stack") => true,
                    Some(other) => return Err(format!("Unknown math_op flag '{other}'")),
                };
                let op = match parts[0].to_ascii_lowercase().as_str() {
                    "add" => Operation::Add(value),
                    "sub" | "subtract" => Operation::Add(-value),
                    "mul" | "multiply" => Operation::Multiply(value),
                    "div" | "divide" => Operation::Divide(value),
                    other => return Err(format!("Unknown math_op '{other}'")),
                };
                self.apply_operation(ctx, op, stack, false, false, false)?;
                Ok(AutomationOutcome::Immediate(format!(
                    "{}={value}",
                    parts[0]
                )))
            }
            "binary_op" => {
                let parts = split_quoted_args(rest)?;
                if parts.is_empty() || parts.len() > 2 {
                    return Err(
                        "Usage: binary_op <erode|dilate|open|close|fill_holes|outline> [stack]"
                            .into(),
                    );
                }
                let stack = match parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
                    None => false,
                    Some("stack") => true,
                    Some(other) => return Err(format!("Unknown binary_op flag '{other}'")),
                };
                let op = match parts[0].to_ascii_lowercase().as_str() {
                    "erode" => Operation::Erode,
                    "dilate" => Operation::Dilate,
                    "open" => Operation::Open,
                    "close" => Operation::Close,
                    "fill_holes" | "fillholes" => Operation::FillHoles,
                    "outline" => Operation::Outline,
                    other => return Err(format!("Unknown binary_op '{other}'")),
                };
                self.apply_operation(ctx, op, stack, false, false, false)?;
                Ok(AutomationOutcome::Immediate(format!("binary={}", parts[0])))
            }
            "analyze_particles" => {
                let parts = split_quoted_args(rest)?;
                let mut options = ParticleOptions::default();
                let mut output = ParticleOutput::None;
                let mut add_to_manager = false;
                let mut stack = false;
                for arg in parts {
                    if arg.eq_ignore_ascii_case("exclude_edges") {
                        options.exclude_edges = true;
                    } else if arg.eq_ignore_ascii_case("include_holes") {
                        options.include_holes = true;
                    } else if arg.eq_ignore_ascii_case("add_to_manager") {
                        add_to_manager = true;
                    } else if arg.eq_ignore_ascii_case("stack") {
                        stack = true;
                    } else if let Some((k, v)) = arg.split_once('=') {
                        match k.to_ascii_lowercase().as_str() {
                            "min_area" => {
                                options.min_area =
                                    v.parse().map_err(|_| format!("Invalid min_area '{v}'"))?;
                            }
                            "max_area" => {
                                options.max_area =
                                    v.parse().map_err(|_| format!("Invalid max_area '{v}'"))?;
                            }
                            "min_circ" | "min_circularity" => {
                                options.min_circularity =
                                    v.parse().map_err(|_| format!("Invalid min_circ '{v}'"))?;
                            }
                            "max_circ" | "max_circularity" => {
                                options.max_circularity =
                                    v.parse().map_err(|_| format!("Invalid max_circ '{v}'"))?;
                            }
                            "show" => {
                                output = match v.to_ascii_lowercase().as_str() {
                                    "nothing" | "none" => ParticleOutput::None,
                                    "masks" => ParticleOutput::Masks,
                                    "outlines" => ParticleOutput::Outlines,
                                    _ => return Err(format!("Unknown show mode '{v}'")),
                                };
                            }
                            other => {
                                return Err(format!("Unknown analyze_particles key '{other}'"));
                            }
                        }
                    } else {
                        return Err(format!("Unknown analyze_particles option '{arg}'"));
                    }
                }
                let found =
                    self.run_analyze_particles(ctx, options, output, add_to_manager, stack)?;
                let active_title = self
                    .images
                    .iter()
                    .find(|image| Some(image.id) == self.active)
                    .map_or_else(String::new, ImageWindow::title);
                Ok(AutomationOutcome::Immediate(format!(
                    "particles={found};results={};rois={};active={active_title}",
                    self.results.len(),
                    self.roi_entries.len()
                )))
            }
            "save_tiff" | "save_tiff_stack" | "save_png" => {
                if rest.is_empty() {
                    return Err(format!("{verb} requires a path"));
                }
                let image = self.require_active_image()?;
                let source =
                    (!image.source.as_os_str().is_empty()).then_some(image.source.as_path());
                let path = Path::new(rest);
                if verb == "save_tiff" {
                    save_plane_tiff(
                        path,
                        source,
                        image.plane(),
                        image.stack.calibration.as_ref(),
                    )
                    .map_err(|error| error.to_string())?;
                } else if verb == "save_tiff_stack" {
                    let protected = source.map(|p| vec![p.to_path_buf()]).unwrap_or_default();
                    save_stack_tiff(path, &image.stack, &protected)
                        .map_err(|error| error.to_string())?;
                    image.dirty = false;
                } else {
                    save_plane_png(path, source, image.plane())
                        .map_err(|error| error.to_string())?;
                }
                Ok(AutomationOutcome::Immediate(rest.to_owned()))
            }
            "capture" => {
                let (target, save_path) = split_command(rest);
                if target.is_empty() {
                    return Err(
                        "Usage: capture <root|active|plot|results|roi_manager|contrast|channels> [bmp_path]"
                            .into(),
                    );
                }
                let viewport_id = match target {
                    "root" => ViewportId::ROOT,
                    "active" => self
                        .active
                        .ok_or_else(|| "No active image window to capture".to_owned())?,
                    "plot" => {
                        if self.plot.is_none() {
                            return Err("Plot window is not open".into());
                        }
                        ViewportId::from_hash_of("plot")
                    }
                    "results" => {
                        if !self.results_open {
                            return Err("Results window is not open".into());
                        }
                        ViewportId::from_hash_of("results")
                    }
                    "roi_manager" => {
                        if !self.roi_manager_open {
                            return Err("ROI Manager window is not open".into());
                        }
                        ViewportId::from_hash_of("roi manager")
                    }
                    "contrast" => {
                        if !self.contrast_open {
                            return Err("B&C window is not open".into());
                        }
                        ViewportId::from_hash_of("contrast")
                    }
                    "channels" => {
                        if !self.channels_tool_open {
                            return Err("Channels window is not open".into());
                        }
                        ViewportId::from_hash_of("channels")
                    }
                    other => return Err(format!("Unknown capture target '{other}'")),
                };
                let (tx, rx) = mpsc::channel();
                self.capture = Some((viewport_id, tx));
                ctx.request_repaint_of(viewport_id);
                ctx.request_repaint_of(ViewportId::ROOT);
                let save_path = (!save_path.is_empty()).then(|| PathBuf::from(save_path));
                Ok(AutomationOutcome::WaitForCapture { rx, save_path })
            }
            "tool" => {
                let tool = parse_active_tool(rest)?;
                self.active_tool = tool;
                self.report(Ok(format!("Tool: {}", tool.label())));
                Ok(AutomationOutcome::Immediate(format!(
                    "tool={}",
                    tool.label()
                )))
            }
            "wand" => {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() < 2 || parts.len() > 4 {
                    return Err("Usage: wand <x> <y> [tolerance] [four|eight|legacy]".into());
                }
                let x: u32 = parts[0]
                    .parse()
                    .map_err(|_| format!("Invalid x '{}'", parts[0]))?;
                let y: u32 = parts[1]
                    .parse()
                    .map_err(|_| format!("Invalid y '{}'", parts[1]))?;
                let tol: f64 = parts
                    .get(2)
                    .map(|s| s.parse::<f64>())
                    .transpose()
                    .map_err(|_| "Invalid wand tolerance".to_owned())?
                    .unwrap_or(self.options.wand_tolerance);
                let mode = match parts.get(3).map(|s| s.to_ascii_lowercase()).as_deref() {
                    Some("eight") => WandMode::EightConnected,
                    Some("legacy") => WandMode::Legacy,
                    Some("four") | None => WandMode::FourConnected,
                    Some(other) => return Err(format!("Unknown wand mode '{other}'")),
                };
                let sel = {
                    let image = self.require_active_image()?;
                    wand_trace(image.plane(), [x, y], tol, mode)
                        .ok_or_else(|| "Wand trace produced no region".to_owned())?
                };
                self.set_active_selection(ctx, sel)?;
                Ok(AutomationOutcome::Immediate(format!("wand={x},{y}")))
            }
            "select_angle" => {
                let pts = parse_points(rest, 3, "select_angle")?;
                if pts.len() != 3 {
                    return Err("select_angle requires exactly 3 points".into());
                }
                self.set_active_selection(ctx, Selection::Angle([pts[0], pts[1], pts[2]]))?;
                Ok(AutomationOutcome::Immediate("angle=3".into()))
            }
            "select_multipoint" => {
                let pts = parse_points(rest, 1, "select_multipoint")?;
                let count = pts.len();
                self.set_active_selection(ctx, Selection::MultiPoint(pts))?;
                Ok(AutomationOutcome::Immediate(format!("multipoint={count}")))
            }
            "sample" => {
                let sample = parse_sample_kind(rest)?;
                self.error = false;
                self.perform(ctx, Action::OpenSample(sample));
                if self.error {
                    return Err(self.status.clone());
                }
                let title = self.require_active_image()?.title();
                Ok(AutomationOutcome::Immediate(title))
            }
            "save_jpeg" | "save_bmp" | "save_gif" => {
                if rest.is_empty() {
                    return Err(format!("{verb} requires a path"));
                }
                let image = self.require_active_image()?;
                let source =
                    (!image.source.as_os_str().is_empty()).then_some(image.source.as_path());
                let path = Path::new(rest);
                let res = match verb {
                    "save_jpeg" => save_plane_jpeg(path, source, image.plane(), 85),
                    "save_bmp" => save_plane_bmp(path, source, image.plane()),
                    _ => save_plane_gif(path, source, image.plane()),
                };
                res.map_err(|error| error.to_string())?;
                Ok(AutomationOutcome::Immediate(rest.to_owned()))
            }
            "overlay_add" => {
                self.require_active_image()?;
                let stroke = self.options.selection_color;
                let width = self.options.line_width.max(1);
                self.error = false;
                self.apply_extended_dialog(
                    ctx,
                    ExtendedDialogApply::OverlayAddSelection {
                        stroke,
                        width,
                        fill: None,
                        label: None,
                    },
                );
                if self.error {
                    return Err(self.status.clone());
                }
                Ok(AutomationOutcome::Immediate(self.status.clone()))
            }
            "smooth" | "sharpen" | "find_edges" | "enhance_contrast" | "skeletonize"
            | "distance_map" | "watershed" | "voronoi" | "fft" | "ifft" | "flatten"
            | "summarize" | "clear_results" | "repeat_command" | "show_info" | "cascade"
            | "tile" => {
                let action = match verb {
                    "smooth" => Action::Smooth,
                    "sharpen" => Action::Sharpen,
                    "find_edges" => Action::FindEdges,
                    "enhance_contrast" => Action::EnhanceContrast,
                    "skeletonize" => Action::Skeletonize,
                    "distance_map" => Action::DistanceMap,
                    "watershed" => Action::Watershed,
                    "voronoi" => Action::Voronoi,
                    "fft" => Action::FftForward,
                    "ifft" => Action::FftInverse,
                    "flatten" => Action::OverlayFlatten,
                    "summarize" => Action::Summarize,
                    "clear_results" => Action::ClearResults,
                    "repeat_command" => Action::RepeatCommand,
                    "show_info" => Action::ShowInfo,
                    "cascade" => Action::WindowCascade,
                    _ => Action::WindowTile,
                };
                self.error = false;
                self.perform(ctx, action);
                if self.error {
                    return Err(self.status.clone());
                }
                Ok(AutomationOutcome::Immediate(self.status.clone()))
            }
            "scale_image" => {
                let [width, height] = parse_u32s::<2>(rest, "scale_image <width> <height>")?;
                self.require_active_image()?;
                self.error = false;
                self.apply_extended_dialog(
                    ctx,
                    ExtendedDialogApply::Scale {
                        width: width.max(1),
                        height: height.max(1),
                        interpolation: Interpolation::Bilinear,
                        process_stack: true,
                    },
                );
                if self.error {
                    return Err(self.status.clone());
                }
                Ok(AutomationOutcome::Immediate(format!(
                    "scale={width}x{height}"
                )))
            }
            "rotate_image" => {
                let angle_deg: f64 = rest
                    .trim()
                    .parse()
                    .map_err(|_| "Usage: rotate_image <angle_deg>".to_owned())?;
                self.require_active_image()?;
                self.error = false;
                self.apply_extended_dialog(
                    ctx,
                    ExtendedDialogApply::RotateArbitrary {
                        angle_deg,
                        interpolation: Interpolation::Bilinear,
                        enlarge: false,
                        fill: 0,
                        process_stack: true,
                    },
                );
                if self.error {
                    return Err(self.status.clone());
                }
                Ok(AutomationOutcome::Immediate(format!("rotate={angle_deg}")))
            }
            "run_macro" => {
                if rest.trim().is_empty() {
                    return Err("run_macro requires macro source".into());
                }
                let msg = self.execute_macro_source(ctx, rest)?;
                Ok(AutomationOutcome::Immediate(msg))
            }
            "run_extension" => {
                if rest.trim().is_empty() {
                    return Err("run_extension requires JSON manifest".into());
                }
                self.error = false;
                self.run_extension_json(ctx, rest);
                if self.error {
                    return Err(self.status.clone());
                }
                Ok(AutomationOutcome::Immediate(self.status.clone()))
            }
            "state" => {
                let images = self.images.len();
                let results = self.results.len();
                let rois = self.roi_entries.len();
                let status = &self.status;
                let error = self.error;
                let summary = if let Some(image) = self
                    .images
                    .iter()
                    .find(|image| Some(image.id) == self.active)
                {
                    let lut_str = image
                        .lut
                        .to_canvas_lut()
                        .map_or_else(|| image.lut.label().to_owned(), |l| format!("{l:?}"));
                    format!(
                        "active={};images={images};c={};z={};t={};composite={};lut={lut_str};scale={:.4};results={results};rois={rois};status={status};error={error};color_mode={:?};dirty={};undo={};redo={}",
                        image.title(),
                        image.channel + 1,
                        image.slice + 1,
                        image.frame + 1,
                        image.is_composite(),
                        image.canvas.scale(),
                        image.color_mode,
                        image.dirty,
                        image.undo_stack.len(),
                        image.redo_stack.len(),
                    )
                } else {
                    format!(
                        "active=;images={images};results={results};rois={rois};status={status};error={error}"
                    )
                };
                Ok(AutomationOutcome::Immediate(summary))
            }
            other => Err(format!("Unknown automation command '{other}'")),
        }
    }

    fn require_active_image(&mut self) -> Result<&mut ImageWindow, String> {
        self.active_image()
            .ok_or_else(|| "No active image window".to_owned())
    }

    fn set_active_selection(&mut self, ctx: &Context, selection: Selection) -> Result<(), String> {
        let image = self.require_active_image()?;
        image.set_selection(selection);
        ctx.request_repaint_of(image.id);
        Ok(())
    }
}

fn split_command(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(index) => (&line[..index], line[index..].trim()),
        None => (line, ""),
    }
}

fn split_quoted_args(input: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if in_quotes {
        return Err("Unterminated quote in command arguments".into());
    }
    if has_token {
        args.push(current);
    }
    Ok(args)
}

fn parse_one_based(value: &str, name: &str) -> Result<usize, String> {
    let index: usize = value
        .parse()
        .map_err(|_| format!("{name} expects a positive 1-based integer, got '{value}'"))?;
    if index == 0 {
        return Err(format!("{name} index must be >= 1"));
    }
    Ok(index)
}

fn parse_u16s<const N: usize>(rest: &str, usage: &str) -> Result<[u16; N], String> {
    let values: Vec<u16> = rest
        .split_whitespace()
        .map(|part| part.parse::<u16>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("Usage: {usage}"))?;
    values.try_into().map_err(|_| format!("Usage: {usage}"))
}

fn parse_u32s<const N: usize>(rest: &str, usage: &str) -> Result<[u32; N], String> {
    let values: Vec<u32> = rest
        .split_whitespace()
        .map(|part| part.parse::<u32>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("Usage: {usage}"))?;
    values.try_into().map_err(|_| format!("Usage: {usage}"))
}

fn valid_rect(x0: u32, y0: u32, x1: u32, y1: u32) -> Result<RectRoi, String> {
    if x0 >= x1 || y0 >= y1 {
        return Err(format!(
            "Invalid rectangle bounds ({x0}, {y0})..({x1}, {y1})"
        ));
    }
    Ok(RectRoi { x0, y0, x1, y1 })
}

pub(crate) fn parse_pixel_type(name: &str) -> Result<PixelType, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "gray8" | "8-bit" => Ok(PixelType::Gray8),
        "gray16" | "16-bit" => Ok(PixelType::Gray16),
        "gray32" | "32-bit" => Ok(PixelType::Gray32),
        "rgb8" | "rgb" => Ok(PixelType::Rgb8),
        "rgb16" => Ok(PixelType::Rgb16),
        "rgba8" | "rgba" => Ok(PixelType::Rgba8),
        "rgba16" => Ok(PixelType::Rgba16),
        other => Err(format!("Unknown pixel type '{other}'")),
    }
}

pub(crate) fn parse_lut(name: &str) -> Result<Lut, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "gray" => Ok(Lut::Gray),
        "inverted" => Ok(Lut::Inverted),
        "fire" => Ok(Lut::Fire),
        "red" => Ok(Lut::Red),
        "green" => Ok(Lut::Green),
        "blue" => Ok(Lut::Blue),
        "cyan" => Ok(Lut::Cyan),
        "magenta" => Ok(Lut::Magenta),
        "yellow" => Ok(Lut::Yellow),
        other => Err(format!("Unknown LUT '{other}'")),
    }
}

fn parse_active_tool(name: &str) -> Result<ActiveTool, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "rectangle" | "rect" => Ok(ActiveTool::Rectangle),
        "rounded_rect" | "roundedrect" => Ok(ActiveTool::RoundedRect),
        "oval" | "ellipse" => Ok(ActiveTool::Oval),
        "selection_brush" | "selectionbrush" | "brush" => Ok(ActiveTool::SelectionBrush),
        "polygon" => Ok(ActiveTool::Polygon),
        "freehand" => Ok(ActiveTool::Freehand),
        "line" | "straight_line" => Ok(ActiveTool::Line),
        "polyline" | "segmented_line" => Ok(ActiveTool::Polyline),
        "freeline" | "freehand_line" => Ok(ActiveTool::Freeline),
        "angle" => Ok(ActiveTool::Angle),
        "point" => Ok(ActiveTool::Point),
        "multipoint" | "multi_point" => Ok(ActiveTool::MultiPoint),
        "wand" => Ok(ActiveTool::Wand),
        "text" => Ok(ActiveTool::Text),
        "zoom" => Ok(ActiveTool::Zoom),
        "pan" | "hand" => Ok(ActiveTool::Pan),
        "color_picker" | "picker" => Ok(ActiveTool::ColorPicker),
        "paintbrush" => Ok(ActiveTool::Paintbrush),
        "flood_fill" | "flood" => Ok(ActiveTool::FloodFill),
        "arrow" => Ok(ActiveTool::Arrow),
        other => Err(format!("Unknown active tool '{other}'")),
    }
}

fn parse_sample_kind(name: &str) -> Result<SampleKind, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "blobs" => Ok(SampleKind::Blobs),
        "fluorescent_cells" | "fluorescent" | "cells" => Ok(SampleKind::FluorescentCells),
        "confocal_series" | "confocal" => Ok(SampleKind::ConfocalSeries),
        "m51_galaxy" | "m51" => Ok(SampleKind::M51Galaxy),
        "gel_lanes" | "gel" => Ok(SampleKind::GelLanes),
        "hela_hyperstack" | "hela" => Ok(SampleKind::HeLaHyperstack),
        "ramp" => Ok(SampleKind::Ramp),
        "color_wheel" | "colorwheel" => Ok(SampleKind::ColorWheel),
        "test_chart" | "testchart" => Ok(SampleKind::TestChart),
        "mandelbrot" => Ok(SampleKind::Mandelbrot),
        other => Err(format!("Unknown sample '{other}'")),
    }
}

fn parse_projection_method(name: &str) -> Result<ProjectionMethod, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "max" | "maximum" => Ok(ProjectionMethod::Max),
        "min" | "minimum" => Ok(ProjectionMethod::Min),
        "average" | "avg" | "mean" => Ok(ProjectionMethod::Average),
        "sum" => Ok(ProjectionMethod::Sum),
        "stddev" | "std" | "sd" => Ok(ProjectionMethod::StdDev),
        "median" | "med" => Ok(ProjectionMethod::Median),
        other => Err(format!("Unknown z_project method '{other}'")),
    }
}

pub(crate) fn parse_points(
    rest: &str,
    minimum: usize,
    command: &str,
) -> Result<Vec<Point>, String> {
    let mut points = Vec::new();
    for pair in rest.split(';').filter(|item| !item.trim().is_empty()) {
        let (x_str, y_str) = pair
            .split_once(',')
            .ok_or_else(|| format!("{command} expects x,y;... pairs, got '{pair}'"))?;
        let x: u32 = x_str
            .trim()
            .parse()
            .map_err(|_| format!("{command} invalid x coordinate '{x_str}'"))?;
        let y: u32 = y_str
            .trim()
            .parse()
            .map_err(|_| format!("{command} invalid y coordinate '{y_str}'"))?;
        points.push([x, y]);
    }
    if points.len() < minimum {
        return Err(format!(
            "{command} requires at least {minimum} points, got {}",
            points.len()
        ));
    }
    Ok(points)
}

/// Computes frame pixel hash, central canvas color stats, and optionally writes a 32-bit BMP.
pub(crate) fn summarize_and_save_capture(
    image: &egui::ColorImage,
    save_path: Option<&Path>,
) -> Result<String, String> {
    let [w, h] = image.size;
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut non_bg = 0usize;
    for pixel in &image.pixels {
        let rgba = pixel.to_array();
        for byte in rgba {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        if !matches!(
            (rgba[0], rgba[1], rgba[2]),
            (242, 242, 242) | (255, 255, 255)
        ) {
            non_bg += 1;
        }
    }

    let x0 = w * 3 / 10;
    let x1 = (w * 7 / 10).max(x0);
    let y0 = h * 3 / 10;
    let y1 = (h * 7 / 10).max(y0);
    let (mut gray, mut red, mut green, mut blue) = (0usize, 0usize, 0usize, 0usize);
    let (mut cyan, mut magenta, mut yellow, mut rg) = (0usize, 0usize, 0usize, 0usize);
    for y in (y0..y1).step_by(2) {
        for x in (x0..x1).step_by(2) {
            let [r, g, b, _] = image.pixels[y * w + x].to_array();
            let (ri, gi, bi) = (i16::from(r), i16::from(g), i16::from(b));
            if (ri - gi).abs() <= 2 && (gi - bi).abs() <= 2 && r > 0 {
                gray += 1;
            }
            if ri > gi + 15 && ri > bi + 15 {
                red += 1;
            }
            if gi > ri + 15 && gi > bi + 15 {
                green += 1;
            }
            if bi > ri + 15 && bi > gi + 15 {
                blue += 1;
            }
            if gi > ri + 15 && bi > ri + 15 {
                cyan += 1;
            }
            if ri > gi + 15 && bi > gi + 15 {
                magenta += 1;
            }
            if ri > bi + 15 && gi > bi + 15 {
                yellow += 1;
            }
            if r > 20 && g > 20 {
                rg += 1;
            }
        }
    }

    if let Some(path) = save_path {
        write_bmp_rgba(path, w, h, &image.pixels)?;
    }

    Ok(format!(
        "hash={hash:016x};w={w};h={h};non_bg={non_bg};gray={gray};red={red};green={green};blue={blue};cyan={cyan};magenta={magenta};yellow={yellow};rg={rg}"
    ))
}

fn write_bmp_rgba(
    path: &Path,
    width: usize,
    height: usize,
    pixels: &[egui::Color32],
) -> Result<(), String> {
    let pixel_bytes = width
        .checked_mul(height)
        .and_then(|count| count.checked_mul(4))
        .ok_or_else(|| "Captured frame too large for BMP".to_owned())?;
    let file_size = u32::try_from(54 + pixel_bytes)
        .map_err(|_| "Captured frame exceeds 4 GiB BMP limit".to_owned())?;
    let w = i32::try_from(width).map_err(|_| "BMP width overflow".to_owned())?;
    let h = i32::try_from(height).map_err(|_| "BMP height overflow".to_owned())?;
    let mut out = Vec::with_capacity(54 + pixel_bytes);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&(-h).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for pixel in pixels {
        let [r, g, b, a] = pixel.to_array();
        out.extend_from_slice(&[b, g, r, a]);
    }
    std::fs::write(path, out).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{parse_lut, parse_points, summarize_and_save_capture};
    use crate::canvas::Lut;
    use eframe::egui::{Color32, ColorImage};

    #[test]
    fn summarize_and_save_capture_hashes_classifies_and_writes_bmp() {
        let mut img = ColorImage::filled([10, 10], Color32::from_rgb(200, 180, 0));
        let summary_yellow = summarize_and_save_capture(&img, None).unwrap();
        assert!(summary_yellow.contains("w=10;h=10;non_bg=100;"));
        assert!(summary_yellow.contains("yellow=4;rg=4"));

        let bmp_path = std::env::temp_dir().join("imagejrs_capture_test.bmp");
        img.pixels[55] = Color32::from_rgb(0, 200, 220);
        let summary_changed = summarize_and_save_capture(&img, Some(&bmp_path)).unwrap();
        assert_ne!(
            summary_yellow.split(';').next(),
            summary_changed.split(';').next()
        );
        let bytes = std::fs::read(&bmp_path).unwrap();
        let _ = std::fs::remove_file(&bmp_path);
        assert_eq!(&bytes[0..2], b"BM");
        assert_eq!(bytes.len(), 54 + 10 * 10 * 4);
    }

    #[test]
    fn parse_lut_accepts_all_wave2_and_base_variants() {
        for (name, expected) in [
            ("gray", Lut::Gray),
            ("Inverted", Lut::Inverted),
            ("FIRE", Lut::Fire),
            ("red", Lut::Red),
            ("green", Lut::Green),
            ("blue", Lut::Blue),
            ("cyan", Lut::Cyan),
            ("magenta", Lut::Magenta),
            ("yellow", Lut::Yellow),
        ] {
            assert_eq!(parse_lut(name).unwrap(), expected);
        }
        assert!(parse_lut("plasma").is_err());
    }

    #[test]
    fn parse_points_enforces_minimum_and_coordinates() {
        assert_eq!(
            parse_points("1,1; 4,3; 6,2", 2, "select_polyline").unwrap(),
            vec![[1, 1], [4, 3], [6, 2]]
        );
        assert!(parse_points("1,1", 2, "select_polyline").is_err());
        assert!(parse_points("1,1;2,2", 3, "select_polygon").is_err());
        assert!(parse_points("1;2,3", 2, "select_polyline").is_err());
    }

    #[test]
    fn wave3_automation_commands_exercise_color_and_rgb16_alpha() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);

        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };

        assert_eq!(
            ok(desktop.run_automation(&ctx, "new_image rgba16_sample rgba16 8 8 40000")),
            "rgba16_sample"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "make_composite")),
            "rgba16_sample;channels=4"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "channels_open")),
            "channels_open"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "channel_visible 1 off")),
            "c1=false"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "color_mode color")),
            "color_mode=Color"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "color_mode grayscale")),
            "color_mode=Grayscale"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "color_mode composite")),
            "color_mode=Composite"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "arrange_channels 2,1")),
            "channels=2"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "stack_to_rgb")),
            "rgba16_sample (RGB)"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "activate rgba16_sample")),
            "rgba16_sample"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "split_channels")),
            "C1-rgba16_sample,C2-rgba16_sample"
        );
        assert_eq!(
            ok(desktop.run_automation(
                &ctx,
                "merge_channels composite close c1=C1-rgba16_sample c2=C2-rgba16_sample"
            )),
            "Composite"
        );
        let state = ok(desktop.run_automation(&ctx, "state"));
        assert!(state.contains("composite=true;"));
        assert!(state.contains("color_mode=Composite"));
    }

    #[test]
    fn wave4_automation_verbs_cover_edit_stack_binary_and_particles() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;
        use imagejrs_core::{Axes, PixelType, Plane, Samples, Stack, open_image};

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };

        assert_eq!(
            ok(desktop.run_automation(&ctx, "new_image w4 gray8 8 8 10")),
            "w4"
        );
        assert_eq!(ok(desktop.run_automation(&ctx, "math_op mul 3")), "mul=3");
        assert_eq!(ok(desktop.run_automation(&ctx, "math_op div 2")), "div=2");
        assert_eq!(ok(desktop.run_automation(&ctx, "invert")), "invert");
        assert_eq!(
            ok(desktop.run_automation(&ctx, "select_rect 1 1 4 4")),
            "rect=1,1..4,4"
        );
        assert_eq!(ok(desktop.run_automation(&ctx, "fill 200")), "fill=200");
        assert_eq!(
            ok(desktop.run_automation(&ctx, "clear_outside 0")),
            "clear_outside=0"
        );
        assert!(ok(desktop.run_automation(&ctx, "undo")).contains("undo_steps="));
        assert!(ok(desktop.run_automation(&ctx, "redo")).contains("redo_steps="));

        // Build a 3-slice stack for z_project, duplicate, save_tiff_stack, auto_threshold, binary_op, analyze_particles.
        let mut donut = vec![0u8; 64];
        for y in 2..6 {
            for x in 2..6 {
                if !(x == 3 && y == 3) {
                    donut[y * 8 + x] = 220;
                }
            }
        }
        donut[0] = 220; // edge pixel
        let s0 = Plane::from_samples(8, 8, Samples::Gray8(donut)).unwrap();
        let s1 = Plane::blank(8, 8, PixelType::Gray8, 20).unwrap();
        let s2 = Plane::blank(8, 8, PixelType::Gray8, 60).unwrap();
        let stack = Stack::from_planes(
            vec![s0, s1, s2],
            Axes {
                channels: 1,
                slices: 3,
                frames: 1,
            },
        )
        .unwrap();
        desktop.add_image(
            &ctx,
            super::Opened {
                source: std::path::PathBuf::new(),
                title: Some("stk".into()),
                stack,
                roi: None,
                contrast: super::Contrast::from_levels(0, 255),
            },
        );

        let stack_path = std::env::temp_dir().join("imagejrs_wave4_stack.tif");
        let _ = std::fs::remove_file(&stack_path);
        ok(desktop.run_automation(&ctx, &format!("save_tiff_stack {}", stack_path.display())));
        let reopened = open_image(&stack_path).unwrap();
        let _ = std::fs::remove_file(&stack_path);
        assert_eq!(reopened.axes.slices, 3);

        assert_eq!(
            ok(desktop.run_automation(&ctx, "duplicate title=stk-sub slices=2-3")),
            "stk-sub"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "z_project average 1 2")),
            "AVG_stk-sub"
        );
        let avg_meas = ok(desktop.run_automation(&ctx, "measure"));
        assert!(avg_meas.contains("mean=40;"));

        assert_eq!(ok(desktop.run_automation(&ctx, "activate stk")), "stk");
        assert!(
            ok(desktop.run_automation(&ctx, "auto_threshold otsu apply")).contains("applied=true")
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "binary_op fill_holes")),
            "binary=fill_holes"
        );
        let ap = ok(desktop.run_automation(
            &ctx,
            "analyze_particles exclude_edges add_to_manager show=masks",
        ));
        assert!(ap.contains("particles=1;"));
        assert!(ap.contains("active=Mask of stk"));
    }

    #[test]
    fn wave3_automation_tool_selection_and_wand_angle_multipoint() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };

        assert!(ok(desktop.run_automation(&ctx, "tool wand")).contains("Wand"));
        assert!(ok(desktop.run_automation(&ctx, "tool paintbrush")).contains("Paintbrush"));
        assert_eq!(
            ok(desktop.run_automation(&ctx, "sample blobs")),
            "Blobs (25K)"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "select_angle 10,10;20,10;20,20")),
            "angle=3"
        );
        assert_eq!(
            ok(desktop.run_automation(&ctx, "select_multipoint 5,5;15,15;25,25")),
            "multipoint=3"
        );
        let w = ok(desktop.run_automation(&ctx, "wand 128 128 20 four"));
        assert_eq!(w, "wand=128,128");
    }

    #[test]
    fn wave3_automation_sample_loader_and_26_luts() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };

        assert_eq!(ok(desktop.run_automation(&ctx, "sample ramp")), "Ramp");
        assert_eq!(
            ok(desktop.run_automation(&ctx, "lut Viridis")),
            "lut=Viridis"
        );
        let st = ok(desktop.run_automation(&ctx, "state"));
        assert!(st.contains("lut=Viridis"));
        assert_eq!(ok(desktop.run_automation(&ctx, "lut fire")), "lut=Fire");
        let st2 = ok(desktop.run_automation(&ctx, "state"));
        assert!(st2.contains("lut=Fire"));
    }

    #[test]
    fn wave3_automation_filters_edges_sharpen_enhance_contrast() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "sample blobs"));
        ok(desktop.run_automation(&ctx, "smooth"));
        ok(desktop.run_automation(&ctx, "sharpen"));
        ok(desktop.run_automation(&ctx, "find_edges"));
        ok(desktop.run_automation(&ctx, "enhance_contrast"));
    }

    #[test]
    fn wave3_automation_binary_skeletonize_distance_watershed_voronoi() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "sample blobs"));
        ok(desktop.run_automation(&ctx, "auto_threshold otsu apply"));
        ok(desktop.run_automation(&ctx, "distance_map"));
        ok(desktop.run_automation(&ctx, "auto_threshold otsu apply"));
        ok(desktop.run_automation(&ctx, "watershed"));
        ok(desktop.run_automation(&ctx, "voronoi"));
        ok(desktop.run_automation(&ctx, "skeletonize"));
    }

    #[test]
    fn wave3_automation_fft_and_ifft_roundtrip() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "sample blobs"));
        let fft_msg = ok(desktop.run_automation(&ctx, "fft"));
        assert!(fft_msg.contains("FFT"));
        let ifft_msg = ok(desktop.run_automation(&ctx, "ifft"));
        assert!(ifft_msg.contains("Inverse FFT"));
    }

    #[test]
    fn wave3_automation_overlay_flatten_and_summarize() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "new_image ov gray8 16 16 40"));
        ok(desktop.run_automation(&ctx, "select_rect 2 2 12 12"));
        ok(desktop.run_automation(&ctx, "measure"));
        ok(desktop.run_automation(&ctx, "measure"));
        ok(desktop.run_automation(&ctx, "summarize"));
        assert_eq!(desktop.results.len(), 6);
        ok(desktop.run_automation(&ctx, "overlay_add"));
        ok(desktop.run_automation(&ctx, "flatten"));
        ok(desktop.run_automation(&ctx, "clear_results"));
        assert!(desktop.results.is_empty());
    }

    #[test]
    fn wave3_automation_scale_and_rotate_image() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "new_image geo gray8 16 16 10"));
        assert_eq!(
            ok(desktop.run_automation(&ctx, "scale_image 32 24")),
            "scale=32x24"
        );
        let dims = {
            let p = desktop.active_image().unwrap().plane();
            (p.width(), p.height())
        };
        assert_eq!(dims, (32, 24));
        assert_eq!(
            ok(desktop.run_automation(&ctx, "rotate_image 45")),
            "rotate=45"
        );
    }

    #[test]
    fn wave3_automation_macro_and_extension_execution() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "new_image mac gray8 12 12 0"));
        let mac = ok(desktop.run_automation(&ctx, "run_macro run(\"Invert\");"));
        assert!(mac.contains("Executed "));
        let ext = ok(desktop.run_automation(
            &ctx,
            &format!(
                "run_extension {}",
                super::super::macro_engine::EXAMPLES[0].1
            ),
        ));
        assert!(!ext.is_empty());
    }

    #[test]
    fn wave3_automation_save_jpeg_bmp_gif_exports() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "new_image exp gray8 10 10 80"));
        let tmp = std::env::temp_dir();
        for (verb, ext) in [
            ("save_jpeg", "jpg"),
            ("save_bmp", "bmp"),
            ("save_gif", "gif"),
        ] {
            let p = tmp.join(format!("imagejrs_auto_export.{ext}"));
            let _ = std::fs::remove_file(&p);
            ok(desktop.run_automation(&ctx, &format!("{verb} {}", p.display())));
            assert!(p.exists(), "{ext} export missing");
            let _ = std::fs::remove_file(&p);
        }
    }

    #[test]
    fn wave3_automation_cascade_tile_show_info_and_repeat_command() {
        use super::{AutomationOutcome, Desktop};
        use eframe::egui::Context;

        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let ok = |out: Result<AutomationOutcome, String>| match out.unwrap() {
            AutomationOutcome::Immediate(msg) => msg,
            _ => panic!("expected immediate outcome"),
        };
        ok(desktop.run_automation(&ctx, "sample blobs"));
        ok(desktop.run_automation(&ctx, "sample ramp"));
        ok(desktop.run_automation(&ctx, "cascade"));
        ok(desktop.run_automation(&ctx, "tile"));
        ok(desktop.run_automation(&ctx, "show_info"));
        assert!(desktop.info_window.open);
        ok(desktop.run_automation(&ctx, "invert"));
        ok(desktop.run_automation(&ctx, "repeat_command"));
    }
}
