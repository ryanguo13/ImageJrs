use crate::canvas::{Contrast, Lut};
use eframe::egui::Context;
use imagejrs_core::{Point, RectRoi, Selection};
use imagejrs_document::{
    export_results_csv, read_rois, save_plane_png, save_plane_tiff, write_rois,
};
use std::path::{Path, PathBuf};

use super::{Action, Desktop, ImageWindow, update_texture};

/// Outcome returned by executing a single desktop automation command.
pub(crate) enum AutomationOutcome {
    Immediate(String),
    WaitForLoad,
    Quit(String),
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
                let enabled = match rest.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    "toggle" | "" => !image.composite,
                    other => {
                        return Err(format!(
                            "composite expects on, off, or toggle; got '{other}'"
                        ));
                    }
                };
                if image.composite != enabled {
                    self.perform(ctx, Action::ToggleComposite);
                }
                let composite = self.require_active_image()?.composite;
                Ok(AutomationOutcome::Immediate(format!(
                    "composite={composite}"
                )))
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
                        "active={};images={images};c={};z={};t={};composite={};lut={:?};scale={:.4};results={results};rois={rois};status={status};error={error}",
                        image.title(),
                        image.channel + 1,
                        image.slice + 1,
                        image.frame + 1,
                        image.composite,
                        image.lut,
                        image.canvas.scale()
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

#[cfg(test)]
mod tests {
    use super::{parse_lut, parse_points};
    use crate::canvas::Lut;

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
}
