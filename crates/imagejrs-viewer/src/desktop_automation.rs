use crate::canvas::{Contrast, Lut};
use eframe::egui::{self, Context, ViewportId};
use imagejrs_core::{PixelType, Plane, Point, RectRoi, Selection, Stack};
use imagejrs_document::{
    export_results_csv, read_rois, save_plane_png, save_plane_tiff, write_rois,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use super::{Action, ColorMode, Desktop, ImageWindow, Opened, update_texture};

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
                self.perform(ctx, Action::Fit);
                let scale = self.require_active_image()?.canvas.scale();
                Ok(AutomationOutcome::Immediate(format!("scale={scale:.4}")))
            }
            "contrast_open" => {
                self.require_active_image()?;
                self.perform(ctx, Action::Contrast);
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
                let lut = parse_lut(rest)?;
                self.require_active_image()?;
                self.perform(ctx, Action::SetLut(lut));
                Ok(AutomationOutcome::Immediate(format!("lut={lut:?}")))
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
                self.perform(ctx, Action::Deselect);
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
                self.perform(ctx, Action::AddRoi);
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
                    Action::Profile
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
                let image = self.require_active_image()?;
                if image.stack.axes.slices <= 1 {
                    return Err("project requires a stack with slices > 1".into());
                }
                self.perform(ctx, Action::Project);
                let title = self.require_active_image()?.title();
                Ok(AutomationOutcome::Immediate(title))
            }
            "save_tiff" | "save_png" => {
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
                    format!(
                        "active={};images={images};c={};z={};t={};composite={};lut={:?};scale={:.4};results={results};rois={rois};status={status};error={error};color_mode={:?}",
                        image.title(),
                        image.channel + 1,
                        image.slice + 1,
                        image.frame + 1,
                        image.is_composite(),
                        image.lut,
                        image.canvas.scale(),
                        image.color_mode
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
}
