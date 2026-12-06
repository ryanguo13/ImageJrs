use crate::canvas::{Canvas, Contrast};
use crate::selection::{Shape, ShapeInput};
use eframe::egui::{
    self, Button, Color32, Context, Key, KeyboardShortcut, Modifiers, RichText, Sense, Stroke,
    StrokeKind, Ui, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};
use imagejrs_core::{
    PixelType, Plane, RectRoi, Samples, Selection, Stack, measure_selection, open_image,
};
use imagejrs_document::{
    ImagejRoi, ResultsRow, export_results_csv, export_roi_csv, load_session, read_rois,
    save_plane_png, save_plane_tiff, save_session, write_rois,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[path = "desktop_processing.rs"]
mod processing;
use processing::{CommandPanel, EditCommand, Plot, ProcessingCommand, ResultColumns};

#[path = "desktop_automation.rs"]
#[allow(dead_code)]
pub(crate) mod automation;

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const MEASURE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::M);
const CONTRAST: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::C);
const NONE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::A);
const ADD_ROI: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::T);

pub struct Desktop {
    images: Vec<ImageWindow>,
    active: Option<ViewportId>,
    next_id: u64,
    tool: Tool,
    contrast_open: bool,
    results_open: bool,
    about_open: bool,
    new_image: Option<NewImage>,
    roi_manager_open: bool,
    roi_entries: Vec<ImagejRoi>,
    roi_selected: Option<usize>,
    command_panel: Option<CommandPanel>,
    command_image: Option<ViewportId>,
    plot: Option<Plot>,
    clipboard: Option<Plane>,
    columns: ResultColumns,
    menu_open: bool,
    results: Vec<ResultsRow>,
    selected: Option<(usize, usize)>,
    close_confirmation: Option<ViewportId>,
    status: String,
    error: bool,
    loading: Option<Receiver<Result<Opened, String>>>,
    directory: Option<PathBuf>,
}

struct Opened {
    source: PathBuf,
    title: Option<String>,
    stack: Stack,
    roi: Option<RectRoi>,
    contrast: Contrast,
}

struct ImageWindow {
    id: ViewportId,
    source: PathBuf,
    title: Option<String>,
    stack: Stack,
    channel: usize,
    slice: usize,
    frame: usize,
    roi: Option<RectRoi>,
    selection: Option<Selection>,
    shape_input: ShapeInput,
    contrast: Contrast,
    original_contrast: Contrast,
    channel_contrasts: Vec<Contrast>,
    original_channel_contrasts: Vec<Contrast>,
    channel_luts: Vec<crate::canvas::Lut>,
    composite: bool,
    canvas: Canvas,
    position: [f32; 2],
    undo: Option<processing::Undo>,
    dirty: bool,
    threshold: Option<(f64, f64)>,
    lut: crate::canvas::Lut,
}

struct NewImage {
    title: String,
    kind: PixelType,
    width: u32,
    height: u32,
    fill: u16,
}

impl Default for NewImage {
    fn default() -> Self {
        Self {
            title: "Untitled".into(),
            kind: PixelType::Gray8,
            width: 512,
            height: 512,
            fill: 0,
        }
    }
}

impl ImageWindow {
    fn plane(&self) -> &Plane {
        self.stack
            .plane(self.channel, self.slice, self.frame)
            .expect("valid active C/Z/T index")
    }

    fn title(&self) -> String {
        self.title.clone().unwrap_or_else(|| filename(&self.source))
    }

    fn can_store_session(&self) -> bool {
        self.title.is_none()
            && !self.dirty
            && self.plane().gray16().is_some()
            && self.stack.axes
                == (imagejrs_core::Axes {
                    channels: 1,
                    slices: 1,
                    frames: 1,
                })
    }

    fn selection(&self) -> Option<Selection> {
        self.roi
            .map(Selection::Rectangle)
            .or_else(|| self.selection.clone())
    }

    fn set_selection(&mut self, selection: Selection) {
        if let Selection::Rectangle(rectangle) = selection {
            self.roi = Some(rectangle);
            self.selection = None;
        } else {
            self.roi = None;
            self.selection = Some(selection);
        }
    }

    fn restore_roi(&mut self, entry: &ImagejRoi) -> bool {
        let plane = self.plane();
        if entry
            .selection
            .bounds()
            .is_none_or(|roi| roi.x1 > plane.width() || roi.y1 > plane.height())
        {
            return false;
        }
        let [c, z, t] = entry
            .position
            .map(|index| index.checked_sub(1).map(|value| value as usize));
        let channel = c.unwrap_or(self.channel);
        let slice = z.unwrap_or(self.slice);
        let frame = t.unwrap_or(self.frame);
        if self.stack.plane(channel, slice, frame).is_none() {
            return false;
        }
        let previous_channel = self.channel;
        (self.channel, self.slice, self.frame) = (channel, slice, frame);
        if self.channel != previous_channel {
            self.sync_channel_switch(previous_channel);
        }
        self.set_selection(entry.selection.clone());
        true
    }

    fn sync_channel_switch(&mut self, previous_channel: usize) {
        if let Some(slot) = self.channel_contrasts.get_mut(previous_channel) {
            *slot = self.contrast;
        }
        if let Some(&contrast) = self.channel_contrasts.get(self.channel) {
            self.contrast = contrast;
        }
        if let Some(&original) = self.original_channel_contrasts.get(self.channel) {
            self.original_contrast = original;
        }
    }

    fn refresh_channel_contrasts(&mut self) {
        let channels = self.stack.axes.channels.max(1);
        self.channel_contrasts.resize(channels, self.contrast);
        self.original_channel_contrasts
            .resize(channels, self.original_contrast);
        for channel in 0..channels {
            if channel == self.channel {
                self.channel_contrasts[channel] = self.contrast;
                self.original_channel_contrasts[channel] = self.contrast;
            } else if let Some(contrast) = contrast_for_channel(&self.stack, channel) {
                self.channel_contrasts[channel] = contrast;
                self.original_channel_contrasts[channel] = contrast;
            }
        }
    }

    fn update_display(&mut self, ctx: &Context) {
        if let Some(slot) = self.channel_contrasts.get_mut(self.channel) {
            *slot = self.contrast;
        }
        if self.composite && self.stack.axes.channels > 1 {
            let channels: Vec<_> = (0..self.stack.axes.channels)
                .map(|channel| {
                    let plane = self
                        .stack
                        .plane(channel, self.slice, self.frame)
                        .expect("valid C/Z/T index");
                    let contrast = self
                        .channel_contrasts
                        .get(channel)
                        .copied()
                        .unwrap_or(self.contrast);
                    let lut = self
                        .channel_luts
                        .get(channel)
                        .copied()
                        .unwrap_or_else(|| crate::canvas::Lut::default_composite(channel));
                    (plane, contrast, lut)
                })
                .collect();
            self.canvas.update_composite_display(ctx, &channels);
        } else {
            let plane = self
                .stack
                .plane(self.channel, self.slice, self.frame)
                .expect("valid C/Z/T index");
            self.canvas
                .update_display_with(ctx, plane, self.contrast, self.lut, self.threshold);
        }
    }

    fn step_slice(&mut self, forward: bool) -> bool {
        let next = if forward {
            (self.slice + 1).min(self.stack.axes.slices - 1)
        } else {
            self.slice.saturating_sub(1)
        };
        if next != self.slice {
            self.slice = next;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Rectangle,
    Shape(Shape),
    Pan,
    Zoom,
}

#[derive(Clone, Copy)]
enum Action {
    New,
    Open,
    OpenSession,
    SaveSession,
    ExportRoi,
    SaveTiff,
    SavePng,
    Project,
    NextSlice,
    PreviousSlice,
    Close,
    Quit,
    Deselect,
    Fit,
    ZoomIn,
    ZoomOut,
    Contrast,
    Measure,
    Results,
    RoiManager,
    AddRoi,
    Edit(EditCommand),
    Processing(ProcessingCommand),
    Histogram,
    Profile,
    SetScale,
    SetMeasurements,
    SetLut(crate::canvas::Lut),
    ToggleComposite,
    About,
    Activate(ViewportId),
}

impl Desktop {
    pub fn new(ctx: &Context, initial: Option<PathBuf>) -> Self {
        ctx.set_visuals(egui::Visuals::light());
        let mut desktop = Self {
            images: Vec::new(),
            active: None,
            next_id: 0,
            tool: Tool::Rectangle,
            contrast_open: false,
            results_open: false,
            about_open: false,
            new_image: None,
            roi_manager_open: false,
            roi_entries: Vec::new(),
            roi_selected: None,
            command_panel: None,
            command_image: None,
            plot: None,
            clipboard: None,
            columns: ResultColumns::default(),
            menu_open: false,
            results: Vec::new(),
            selected: None,
            close_confirmation: None,
            status: "ImageJRS".into(),
            error: false,
            loading: None,
            directory: None,
        };
        if let Some(path) = initial {
            desktop.load(ctx, path, false);
        }
        desktop
    }

    fn load(&mut self, ctx: &Context, path: PathBuf, session: bool) {
        if self.loading.is_some() {
            return;
        }
        self.directory = path.parent().map(Path::to_owned);
        self.status = format!("Opening {}", filename(&path));
        self.error = false;
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = if session {
                load_session(&path)
                    .map(|restored| Opened {
                        source: restored.source,
                        title: None,
                        stack: Stack::from_plane(restored.plane),
                        roi: restored.measurement.map(|value| value.roi),
                        contrast: Contrast::from_levels(restored.black, restored.white),
                    })
                    .map_err(|error| error.to_string())
            } else {
                open_image(&path)
                    .map(|stack| Opened {
                        contrast: Contrast::for_stack(&stack),
                        source: path,
                        title: None,
                        roi: None,
                        stack,
                    })
                    .map_err(|error| error.to_string())
            };
            let _ = send.send(result);
            ctx.request_repaint_of(ViewportId::ROOT);
        });
        self.loading = Some(receive);
    }

    fn finish_loading(&mut self, ctx: &Context) {
        let Some(pending) = &self.loading else { return };
        let outcome = match pending.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The image loader stopped".into()),
        };
        self.loading = None;
        let opened = match outcome {
            Ok(opened) => opened,
            Err(error) => {
                self.report(Err(error));
                return;
            }
        };
        self.add_image(ctx, opened);
    }

    fn add_image(&mut self, ctx: &Context, opened: Opened) {
        let id = ViewportId::from_hash_of(("image", self.next_id));
        let stagger = (self.next_id % 8) as f32;
        self.next_id += 1;
        let mut canvas = Canvas::default();
        let first = opened.stack.plane(0, 0, 0).expect("nonempty stack");
        canvas.update_display(ctx, first, opened.contrast);
        self.active = Some(id);
        self.status = format!("Opened {}", filename(&opened.source));
        if let Some(title) = &opened.title {
            self.status = title.clone();
        }
        let channels = opened.stack.axes.channels.max(1);
        let channel_contrasts = if channels == 1 {
            vec![opened.contrast]
        } else {
            (0..channels)
                .map(|channel| {
                    if channel == 0 {
                        opened.contrast
                    } else {
                        contrast_for_channel(&opened.stack, channel).unwrap_or(opened.contrast)
                    }
                })
                .collect()
        };
        let original_channel_contrasts = channel_contrasts.clone();
        let channel_luts = if channels == 1 {
            vec![crate::canvas::Lut::Gray]
        } else {
            (0..channels)
                .map(crate::canvas::Lut::default_composite)
                .collect()
        };
        self.images.push(ImageWindow {
            id,
            source: opened.source,
            title: opened.title,
            original_contrast: opened.contrast,
            channel_contrasts,
            original_channel_contrasts,
            channel_luts,
            composite: false,
            stack: opened.stack,
            channel: 0,
            slice: 0,
            frame: 0,
            roi: opened.roi,
            selection: None,
            shape_input: ShapeInput::default(),
            contrast: opened.contrast,
            canvas,
            position: [36.0 + stagger * 205.0, 148.0 + stagger * 37.0],
            undo: None,
            dirty: false,
            threshold: None,
            lut: crate::canvas::Lut::Gray,
        });
    }

    fn active_image(&mut self) -> Option<&mut ImageWindow> {
        self.images
            .iter_mut()
            .find(|image| Some(image.id) == self.active)
    }

    fn close_image(&mut self, id: ViewportId) {
        if let Some(index) = self.images.iter().position(|image| image.id == id) {
            self.images.remove(index);
            if self.active == Some(id) {
                self.active = self
                    .images
                    .get(index)
                    .or(self.images.last())
                    .map(|image| image.id);
            }
        }
    }

    fn request_close(&mut self, ctx: &Context, id: ViewportId) {
        let dirty = if id == ViewportId::ROOT {
            self.images.iter().any(|image| image.dirty)
        } else {
            self.images
                .iter()
                .any(|image| image.id == id && image.dirty)
        };
        if dirty {
            self.close_confirmation = Some(id);
        } else {
            self.finish_close(ctx, id);
        }
    }

    fn finish_close(&mut self, ctx: &Context, id: ViewportId) {
        if id != ViewportId::ROOT {
            self.close_image(id);
        }
        ctx.send_viewport_cmd_to(id, ViewportCommand::Close);
    }

    fn confirm_close(&mut self, ctx: &Context) {
        let Some(target) = self.close_confirmation else {
            return;
        };
        let title = if target == ViewportId::ROOT {
            "Quit ImageJRS"
        } else {
            "Close Image"
        };
        let (discard, dismiss) = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("unsaved image"),
            ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([345.0, 110.0]),
            |ui, _| {
                panel_background(ui);
                ui.label("Discard unsaved image changes?");
                ui.horizontal(|ui| {
                    let discard = ui.button("Discard Changes").clicked();
                    let dismiss = ui.button("Cancel").clicked()
                        || ui.input(|input| input.viewport().close_requested());
                    (discard, dismiss)
                })
                .inner
            },
        );
        if discard || dismiss {
            self.close_confirmation = None;
        }
        if discard {
            if target == ViewportId::ROOT {
                for image in &mut self.images {
                    image.dirty = false;
                }
            }
            self.finish_close(ctx, target);
        }
    }

    fn chooser(&self, title: &str) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(directory) = &self.directory {
            dialog = dialog.set_directory(directory);
        }
        dialog
    }

    fn report(&mut self, outcome: Result<String, String>) {
        self.error = outcome.is_err();
        self.status = match outcome {
            Ok(message) | Err(message) => message,
        };
    }

    fn perform(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::New => self.new_image = Some(NewImage::default()),
            Action::Open | Action::OpenSession => {
                if self.loading.is_some() {
                    return;
                }
                let session = matches!(action, Action::OpenSession);
                let dialog = if session {
                    self.chooser("Open Session")
                        .add_filter("ImageJRS session", &["json"])
                } else {
                    self.chooser("Open").add_filter(
                        "Images",
                        &["tif", "tiff", "png", "jpg", "jpeg", "bmp", "gif"],
                    )
                };
                if let Some(path) = dialog.pick_file() {
                    self.load(ctx, path, session);
                }
            }
            Action::SaveSession | Action::ExportRoi | Action::SaveTiff | Action::SavePng => {
                let session = matches!(action, Action::SaveSession);
                let image_output = matches!(action, Action::SaveTiff | Action::SavePng);
                let dialog = if session {
                    self.chooser("Save Session")
                        .add_filter("ImageJRS session", &["json"])
                        .set_file_name("session.json")
                } else if matches!(action, Action::SaveTiff) {
                    self.chooser("Save as TIFF")
                        .add_filter("TIFF", &["tif"])
                        .set_file_name("Image.tif")
                } else if matches!(action, Action::SavePng) {
                    self.chooser("Save as PNG")
                        .add_filter("PNG", &["png"])
                        .set_file_name("Image.png")
                } else {
                    self.chooser("Export ROI CSV")
                        .add_filter("CSV", &["csv"])
                        .set_file_name("measurement.csv")
                };
                let Some(image) = self.active_image() else {
                    return;
                };
                if matches!(action, Action::ExportRoi) && image.roi.is_none() {
                    return;
                }
                if !image_output && !image.can_store_session() {
                    return;
                }
                let Some(path) = dialog.save_file() else {
                    return;
                };
                if !image_output
                    && path.extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff")
                    })
                {
                    self.report(Err("Choose a JSON or CSV destination".into()));
                    return;
                }
                let result = if session {
                    let (black, white) = image.contrast.levels();
                    save_session(&path, &image.source, image.plane(), image.roi, black, white)
                } else if matches!(action, Action::SaveTiff) {
                    save_plane_tiff(
                        &path,
                        (!image.source.as_os_str().is_empty()).then_some(image.source.as_path()),
                        image.plane(),
                        image.stack.calibration.as_ref(),
                    )
                } else if matches!(action, Action::SavePng) {
                    save_plane_png(
                        &path,
                        (!image.source.as_os_str().is_empty()).then_some(image.source.as_path()),
                        image.plane(),
                    )
                } else {
                    export_roi_csv(&path, &image.source, image.plane(), image.roi.unwrap())
                };
                if result.is_ok()
                    && image_output
                    && image.stack.planes().len() == 1
                    && (matches!(action, Action::SaveTiff) || image.stack.calibration.is_none())
                {
                    image.dirty = false;
                }
                self.report(
                    result
                        .map(|()| format!("Saved {}", filename(&path)))
                        .map_err(|error| error.to_string()),
                );
            }
            Action::Close => {
                if let Some(id) = self.active {
                    self.request_close(ctx, id);
                }
            }
            Action::Quit => self.request_close(ctx, ViewportId::ROOT),
            Action::Activate(id) => {
                self.active = Some(id);
                ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
            }
            Action::Deselect => {
                if let Some(image) = self.active_image() {
                    image.roi = None;
                    image.selection = None;
                }
            }
            Action::Fit | Action::ZoomIn | Action::ZoomOut => {
                if let Some(image) = self.active_image() {
                    match action {
                        Action::Fit => image.canvas.fit(),
                        Action::ZoomIn => image.canvas.zoom(1.5),
                        Action::ZoomOut => image.canvas.zoom(1.0 / 1.5),
                        _ => unreachable!(),
                    }
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::Contrast => self.contrast_open = self.active.is_some(),
            Action::NextSlice | Action::PreviousSlice => {
                let forward = matches!(action, Action::NextSlice);
                if let Some(image) = self.active_image()
                    && image.step_slice(forward)
                {
                    update_texture(ctx, image);
                }
            }
            Action::Project => {
                if let Some(image) = self.active_image()
                    && image.stack.axes.slices > 1
                    && let Some(plane) = image.stack.maximum_projection(image.channel, image.frame)
                {
                    let contrast = Contrast::for_plane(&plane);
                    let mut stack = Stack::from_plane(plane);
                    stack.calibration = image.stack.calibration.clone();
                    let opened = Opened {
                        source: image.source.clone(),
                        title: Some(format!("MAX_{}", image.title())),
                        contrast,
                        stack,
                        roi: None,
                    };
                    self.add_image(ctx, opened);
                }
            }
            Action::Measure => self.measure(),
            Action::Results => self.results_open = true,
            Action::RoiManager => self.roi_manager_open = true,
            Action::AddRoi => self.add_roi(),
            Action::Edit(command) => {
                self.edit(ctx, command);
                if matches!(
                    command,
                    EditCommand::To8 | EditCommand::To16 | EditCommand::To32
                ) && let Some(image) = self.active_image()
                    && image.stack.axes.channels > 1
                {
                    image.refresh_channel_contrasts();
                    update_texture(ctx, image);
                }
            }
            Action::Processing(command) => self.processing(ctx, command),
            Action::Histogram => self.plot(false),
            Action::Profile => self.plot(true),
            Action::SetScale => self.open_scale(),
            Action::SetMeasurements => {
                self.command_image = None;
                self.command_panel = Some(CommandPanel::Measurements);
            }
            Action::SetLut(lut) => {
                if let Some(image) = self.active_image() {
                    if !(image.composite && image.stack.axes.channels > 1) {
                        image.lut = lut;
                    }
                    if let Some(slot) = image.channel_luts.get_mut(image.channel) {
                        *slot = lut;
                    }
                    update_texture(ctx, image);
                }
            }
            Action::ToggleComposite => {
                if let Some(image) = self.active_image()
                    && image.stack.axes.channels > 1
                {
                    image.composite = !image.composite;
                    update_texture(ctx, image);
                }
            }
            Action::About => self.about_open = true,
        }
    }

    fn add_roi(&mut self) {
        let Some(image) = self.active_image() else {
            return;
        };
        let Some(selection) = image.selection() else {
            return;
        };
        let position = [
            (image.channel + 1) as u32,
            (image.slice + 1) as u32,
            (image.frame + 1) as u32,
        ];
        let number = self.roi_entries.len() + 1;
        self.roi_entries.push(ImagejRoi {
            name: format!("ROI {number}"),
            selection,
            position,
        });
        self.roi_manager_open = true;
        self.roi_selected = Some(number - 1);
    }

    fn measure(&mut self) {
        let Some(image) = self.active_image() else {
            return;
        };
        let plane = image.plane();
        let selection = image.selection().unwrap_or(Selection::Rectangle(RectRoi {
            x0: 0,
            y0: 0,
            x1: plane.width(),
            y1: plane.height(),
        }));
        match measure_selection(plane, &selection) {
            Ok(measurement) => {
                let row = ResultsRow {
                    source: image.source.clone(),
                    title: image.title(),
                    measurement,
                    channel: image.channel + 1,
                    slice: image.slice + 1,
                    frame: image.frame + 1,
                    length: processing::line_length(&selection, image.stack.calibration.as_ref()),
                    area: measurement.count as f64
                        * image
                            .stack
                            .calibration
                            .as_ref()
                            .map_or(1.0, |c| c.pixel_area()),
                    area_unit: image
                        .stack
                        .calibration
                        .as_ref()
                        .map_or("pixel^2".into(), |c| format!("{}^2", c.unit)),
                };
                self.results.push(row);
                self.results_open = true;
                self.status = format!("Measured row {}", self.results.len());
                self.error = false;
            }
            Err(error) => self.report(Err(error.to_string())),
        }
    }

    fn menu(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        let mut open = false;
        let has_image = self.active.is_some();
        let can_undo = self
            .active_image()
            .is_some_and(|image| image.undo.is_some());
        let can_store_session = self
            .active_image()
            .is_some_and(|image| image.can_store_session());
        let has_roi = self
            .active_image()
            .is_some_and(|image| image.selection().is_some());
        let has_rectangle = self.active_image().is_some_and(|image| image.roi.is_some());
        let has_stack = self
            .active_image()
            .is_some_and(|image| image.stack.axes.slices > 1);
        let has_channels = self
            .active_image()
            .is_some_and(|image| image.stack.axes.channels > 1);
        let is_composite = self
            .active_image()
            .is_some_and(|image| image.composite && image.stack.axes.channels > 1);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                open = true;
                menu_item(
                    ui,
                    &mut action,
                    Action::Open,
                    "Open…",
                    "Ctrl+O",
                    self.loading.is_none(),
                );
                menu_item(ui, &mut action, Action::New, "New…", "Ctrl+N", true);
                menu_item(ui, &mut action, Action::Close, "Close", "Ctrl+W", has_image);
                ui.menu_button("Save As", |ui| {
                    menu_item(
                        ui,
                        &mut action,
                        Action::SaveTiff,
                        "TIFF (current plane)…",
                        "",
                        has_image,
                    );
                    let supports_png = self.active_image().is_some_and(|image| {
                        !matches!(image.plane().samples(), Samples::Gray32(_))
                    });
                    menu_item(ui, &mut action, Action::SavePng, "PNG…", "", supports_png);
                });
                ui.separator();
                menu_item(
                    ui,
                    &mut action,
                    Action::OpenSession,
                    "Open Session…",
                    "",
                    self.loading.is_none(),
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::SaveSession,
                    "Save Session…",
                    "",
                    can_store_session,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::ExportRoi,
                    "Export ROI CSV…",
                    "",
                    can_store_session && has_rectangle,
                );
                ui.separator();
                menu_item(ui, &mut action, Action::Quit, "Quit", "", true);
            });
            ui.menu_button("Edit", |ui| {
                open = true;
                for (label, key, command, enabled) in [
                    ("Undo", "Ctrl+Z", EditCommand::Undo, can_undo),
                    ("Copy", "Ctrl+C", EditCommand::Copy, has_image),
                    (
                        "Paste",
                        "Ctrl+V",
                        EditCommand::Paste,
                        has_image && self.clipboard.is_some(),
                    ),
                ] {
                    menu_item(ui, &mut action, Action::Edit(command), label, key, enabled);
                }
                ui.menu_button("Selection", |ui| {
                    menu_item(
                        ui,
                        &mut action,
                        Action::Deselect,
                        "Select None",
                        "Ctrl+Shift+A",
                        has_roi,
                    );
                });
            });
            ui.menu_button("Image", |ui| {
                open = true;
                menu_item(
                    ui,
                    &mut action,
                    Action::Edit(EditCommand::Duplicate),
                    "Duplicate…",
                    "Ctrl+Shift+D",
                    has_image,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::Edit(EditCommand::Crop),
                    "Crop",
                    "",
                    has_roi,
                );
                ui.menu_button("Type", |ui| {
                    for (label, command) in [
                        ("8-bit", EditCommand::To8),
                        ("16-bit", EditCommand::To16),
                        ("32-bit", EditCommand::To32),
                    ] {
                        menu_item(ui, &mut action, Action::Edit(command), label, "", has_image);
                    }
                });
                ui.menu_button("Transform", |ui| {
                    for (label, command) in [
                        ("Flip Horizontally", EditCommand::FlipHorizontal),
                        ("Flip Vertically", EditCommand::FlipVertical),
                        ("Rotate 90 Degrees Right", EditCommand::RotateRight),
                        ("Rotate 90 Degrees Left", EditCommand::RotateLeft),
                    ] {
                        menu_item(ui, &mut action, Action::Edit(command), label, "", has_image);
                    }
                });
                ui.menu_button("Color", |ui| {
                    let mut composite = is_composite;
                    if ui
                        .add_enabled(
                            has_channels,
                            egui::Checkbox::new(&mut composite, "Composite"),
                        )
                        .changed()
                    {
                        action = Some(Action::ToggleComposite);
                        ui.close();
                    }
                });
                ui.menu_button("Lookup Tables", |ui| {
                    for (label, lut) in [
                        ("Grays", crate::canvas::Lut::Gray),
                        ("Invert LUT", crate::canvas::Lut::Inverted),
                        ("Fire", crate::canvas::Lut::Fire),
                    ] {
                        menu_item(ui, &mut action, Action::SetLut(lut), label, "", has_image);
                    }
                    ui.separator();
                    for (label, lut) in [
                        ("Red", crate::canvas::Lut::Red),
                        ("Green", crate::canvas::Lut::Green),
                        ("Blue", crate::canvas::Lut::Blue),
                        ("Cyan", crate::canvas::Lut::Cyan),
                        ("Magenta", crate::canvas::Lut::Magenta),
                        ("Yellow", crate::canvas::Lut::Yellow),
                    ] {
                        menu_item(ui, &mut action, Action::SetLut(lut), label, "", has_image);
                    }
                });
                ui.menu_button("Stacks", |ui| {
                    menu_item(
                        ui,
                        &mut action,
                        Action::PreviousSlice,
                        "Previous Slice",
                        "[",
                        has_stack,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::NextSlice,
                        "Next Slice",
                        "]",
                        has_stack,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::Project,
                        "Z Project (Maximum Intensity)",
                        "",
                        has_stack,
                    );
                });
                ui.menu_button("Adjust", |ui| {
                    menu_item(
                        ui,
                        &mut action,
                        Action::Contrast,
                        "Brightness/Contrast…",
                        "Shift+C",
                        has_image,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::Processing(ProcessingCommand::Threshold),
                        "Threshold…",
                        "Ctrl+Shift+T",
                        has_image,
                    );
                });
                ui.menu_button("Zoom", |ui| {
                    menu_item(ui, &mut action, Action::ZoomIn, "In", "+", has_image);
                    menu_item(ui, &mut action, Action::ZoomOut, "Out", "-", has_image);
                    menu_item(ui, &mut action, Action::Fit, "Fit to Window", "", has_image);
                });
            });
            ui.menu_button("Process", |ui| {
                open = true;
                for (title, options) in [
                    (
                        "Filters",
                        &[
                            ("Gaussian Blur…", ProcessingCommand::Gaussian),
                            ("Median…", ProcessingCommand::Median),
                        ][..],
                    ),
                    (
                        "Math",
                        &[
                            ("Add…", ProcessingCommand::Add),
                            ("Subtract…", ProcessingCommand::Subtract),
                        ][..],
                    ),
                    (
                        "Binary",
                        &[
                            ("Convert to Mask", ProcessingCommand::Mask),
                            ("Erode", ProcessingCommand::Erode),
                            ("Dilate", ProcessingCommand::Dilate),
                        ][..],
                    ),
                ] {
                    ui.menu_button(title, |ui| {
                        for &(label, command) in options {
                            menu_item(
                                ui,
                                &mut action,
                                Action::Processing(command),
                                label,
                                "",
                                has_image,
                            );
                        }
                    });
                }
            });
            ui.menu_button("Analyze", |ui| {
                open = true;
                menu_item(
                    ui,
                    &mut action,
                    Action::Measure,
                    "Measure",
                    "Ctrl+M",
                    has_image,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::SetMeasurements,
                    "Set Measurements…",
                    "",
                    true,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::SetScale,
                    "Set Scale…",
                    "",
                    has_image,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::Histogram,
                    "Histogram",
                    "Ctrl+H",
                    has_image,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::Profile,
                    "Plot Profile",
                    "Ctrl+K",
                    has_roi,
                );
                menu_item(
                    ui,
                    &mut action,
                    Action::Processing(ProcessingCommand::Particles),
                    "Analyze Particles…",
                    "",
                    has_image,
                );
                ui.menu_button("Tools", |ui| {
                    menu_item(
                        ui,
                        &mut action,
                        Action::RoiManager,
                        "ROI Manager…",
                        "",
                        true,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::AddRoi,
                        "Add to Manager",
                        "T",
                        has_roi,
                    );
                });
            });
            ui.add_enabled(false, Button::new("Plugins").frame(false));
            ui.menu_button("Window", |ui| {
                open = true;
                menu_item(ui, &mut action, Action::Results, "Results", "", true);
                if !self.images.is_empty() {
                    ui.separator();
                }
                for image in &self.images {
                    let name = image.title();
                    if ui
                        .selectable_label(Some(image.id) == self.active, name)
                        .clicked()
                    {
                        action = Some(Action::Activate(image.id));
                        ui.close();
                    }
                }
            });
            ui.menu_button("Help", |ui| {
                open = true;
                menu_item(ui, &mut action, Action::About, "About ImageJRS", "", true);
            });
        });
        if open != self.menu_open {
            self.menu_open = open;
            let current = ui.input(|input| input.viewport().inner_rect.map(|rect| rect.width()));
            ui.ctx().send_viewport_cmd(ViewportCommand::InnerSize(vec2(
                current.unwrap_or(530.0),
                if open { 400.0 } else { 91.0 },
            )));
        }
        action
    }

    fn tools(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (tool, name) in [
                (Tool::Rectangle, "Rectangle"),
                (Tool::Shape(Shape::Ellipse), "Ellipse"),
                (Tool::Shape(Shape::Polygon), "Polygon"),
                (Tool::Shape(Shape::Freehand), "Freehand"),
                (Tool::Shape(Shape::Line), "Straight Line"),
                (Tool::Shape(Shape::Polyline), "Segmented Line"),
                (Tool::Shape(Shape::Freeline), "Freehand Line"),
                (Tool::Shape(Shape::Point), "Point"),
                (Tool::Zoom, "Zoom"),
                (Tool::Pan, "Pan"),
            ] {
                let (rect, response) = ui.allocate_exact_size(vec2(29.0, 26.0), Sense::click());
                let response = response.on_hover_text(name);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, self.tool == tool, name)
                });
                if response.clicked() {
                    self.tool = tool;
                }
                let visuals = ui.style().interact_selectable(&response, self.tool == tool);
                ui.painter().rect(
                    rect,
                    2.0,
                    visuals.weak_bg_fill,
                    visuals.bg_stroke,
                    StrokeKind::Inside,
                );
                let center = rect.center();
                let stroke = Stroke::new(1.4, visuals.text_color());
                match tool {
                    Tool::Rectangle => {
                        ui.painter().rect_stroke(
                            egui::Rect::from_center_size(center, vec2(15.0, 11.0)),
                            0.0,
                            stroke,
                            StrokeKind::Inside,
                        );
                    }
                    Tool::Zoom => {
                        ui.painter()
                            .circle_stroke(center - vec2(2.0, 2.0), 5.0, stroke);
                        ui.painter().line_segment(
                            [center + vec2(2.0, 2.0), center + vec2(7.0, 7.0)],
                            stroke,
                        );
                    }
                    Tool::Pan => {
                        ui.painter().arrow(center, vec2(8.0, 0.0), stroke);
                        ui.painter().arrow(center, vec2(-8.0, 0.0), stroke);
                        ui.painter().arrow(center, vec2(0.0, -8.0), stroke);
                        ui.painter().arrow(center, vec2(0.0, 8.0), stroke);
                    }
                    Tool::Shape(shape) => {
                        let a = center + vec2(-7.0, 5.0);
                        let b = center + vec2(7.0, -5.0);
                        let painter = ui.painter();
                        painter.add(match shape {
                            Shape::Ellipse => {
                                egui::Shape::ellipse_stroke(center, vec2(8.0, 5.0), stroke)
                            }
                            Shape::Polygon => egui::Shape::closed_line(
                                vec![a, b, center + vec2(7.0, 6.0)],
                                stroke,
                            ),
                            Shape::Freehand => egui::Shape::line(
                                vec![a, center + vec2(-3.0, -6.0), center, b],
                                stroke,
                            ),
                            Shape::Line => egui::Shape::line_segment([a, b], stroke),
                            Shape::Polyline => egui::Shape::line(
                                vec![a, center + vec2(-2.0, -5.0), center + vec2(3.0, 4.0), b],
                                stroke,
                            ),
                            Shape::Freeline => egui::Shape::line(
                                vec![
                                    a,
                                    center + vec2(-4.0, -4.0),
                                    center + vec2(0.0, 2.0),
                                    center + vec2(4.0, -4.0),
                                    b,
                                ],
                                stroke,
                            ),
                            Shape::Point => {
                                egui::Shape::circle_filled(center, 2.5, visuals.text_color())
                            }
                        });
                    }
                }
            }
        });
    }

    fn images(&mut self, ctx: &Context) {
        let mut closed = Vec::new();
        let mut action = None;
        for image in &mut self.images {
            let axes = image.stack.axes;
            let axis_count = [axes.channels, axes.slices, axes.frames]
                .into_iter()
                .filter(|&length| length > 1)
                .count();
            let min_width = if axis_count > 1 {
                114.0 * axis_count as f32 + 8.0
            } else {
                170.0
            };
            let mut size = if image.plane().width() < 32 {
                [230.0, 230.0]
            } else {
                [
                    image.plane().width().clamp(285, 760) as f32,
                    image.plane().height().clamp(285, 680) as f32 + 51.0,
                ]
            };
            size[0] = size[0].max(min_width);
            let title = image.title();
            let builder = ViewportBuilder::default()
                .with_title(title)
                .with_position(pos2(image.position[0], image.position[1]))
                .with_inner_size(size)
                .with_min_inner_size([min_width, 130.0]);
            let (focused, close, activated, requested, probe) =
                ctx.show_viewport_immediate(image.id, builder, |ui, _| {
                    panel_background(ui);
                    let focus = ui.input(|input| input.focused);
                    let mut requested = shortcuts(ui);
                    let activated = requested.is_some();
                    let close = ui.input(|input| input.viewport().close_requested());
                    if close && image.dirty {
                        ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
                    }
                    let client = ui.max_rect();
                    let nav_height = if axis_count > 0 { 26.0 } else { 0.0 };
                    let header = egui::Rect::from_min_size(client.min, vec2(client.width(), 24.0));
                    let canvas_rect = egui::Rect::from_min_max(
                        pos2(client.min.x, header.max.y),
                        pos2(client.max.x, client.max.y - 24.0 - nav_height),
                    );
                    let mut plane_changed = false;
                    match requested {
                        Some(slice_action @ (Action::NextSlice | Action::PreviousSlice)) => {
                            plane_changed |=
                                image.step_slice(matches!(slice_action, Action::NextSlice));
                            requested = None;
                        }
                        Some(zoom_action @ (Action::ZoomIn | Action::ZoomOut | Action::Fit)) => {
                            match zoom_action {
                                Action::Fit => image.canvas.fit(),
                                Action::ZoomIn => image.canvas.zoom(1.5),
                                Action::ZoomOut => image.canvas.zoom(1.0 / 1.5),
                                _ => unreachable!(),
                            }
                            requested = None;
                        }
                        _ => {}
                    }
                    if axes.slices > 1 && ui.rect_contains_pointer(canvas_rect) {
                        let scroll = ui.input(|input| {
                            input
                                .events
                                .iter()
                                .filter_map(|event| match event {
                                    egui::Event::MouseWheel {
                                        delta, modifiers, ..
                                    } if modifiers.is_none() => Some(delta.y),
                                    _ => None,
                                })
                                .sum::<f32>()
                        });
                        if scroll < 0.0 {
                            plane_changed |= image.step_slice(true);
                        } else if scroll > 0.0 {
                            plane_changed |= image.step_slice(false);
                        }
                    }
                    if axis_count > 0 {
                        let prev_channel = image.channel;
                        let prev_slice = image.slice;
                        let prev_frame = image.frame;
                        let nav = egui::Rect::from_min_max(
                            pos2(client.min.x, client.max.y - nav_height),
                            client.max,
                        );
                        let nav_changed = ui
                            .scope_builder(
                                egui::UiBuilder::new().id_salt("nav").max_rect(nav),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().slider_width =
                                            (nav.width() / axis_count as f32 - 72.0).max(35.0);
                                        axis_slider(ui, "C", &mut image.channel, axes.channels)
                                            | axis_slider(ui, "Z", &mut image.slice, axes.slices)
                                            | axis_slider(ui, "T", &mut image.frame, axes.frames)
                                    })
                                    .inner
                                },
                            )
                            .inner;
                        if image.channel != prev_channel {
                            image.sync_channel_switch(prev_channel);
                        }
                        if nav_changed
                            && (!image.composite
                                || axes.channels <= 1
                                || image.slice != prev_slice
                                || image.frame != prev_frame)
                        {
                            plane_changed = true;
                        }
                    }
                    let spacing = image
                        .stack
                        .spacing
                        .zip(image.stack.unit.as_deref())
                        .map_or(String::new(), |(z, unit)| format!(" · Z {z} {unit}"));
                    if plane_changed {
                        image.update_display(ui.ctx());
                    }
                    let plane = image
                        .stack
                        .plane(image.channel, image.slice, image.frame)
                        .unwrap();
                    image.canvas.prepare_scale(plane, canvas_rect.size());
                    ui.put(
                        header,
                        egui::Label::new(format!(
                            "{} × {} pixels · {} · {:.0}%{spacing}",
                            plane.width(),
                            plane.height(),
                            plane.samples().label(),
                            image.canvas.scale() * 100.0
                        )),
                    );
                    image.canvas.set_tools(
                        self.tool == Tool::Rectangle,
                        self.tool == Tool::Pan,
                        axes.slices == 1,
                    );
                    let output = ui
                        .scope_builder(
                            egui::UiBuilder::new()
                                .id_salt("canvas")
                                .max_rect(canvas_rect),
                            |ui| {
                                image
                                    .canvas
                                    .show_in(ui, plane, image.roi, canvas_rect.size())
                            },
                        )
                        .inner;
                    if let Some(roi) = output.selection {
                        image.roi = Some(roi);
                        image.selection = None;
                    }
                    let shape_tool = if let Tool::Shape(shape) = self.tool {
                        Some(shape)
                    } else {
                        None
                    };
                    if let Some(selection) = image.shape_input.show(
                        ui,
                        output.viewport,
                        output.image,
                        [plane.width(), plane.height()],
                        shape_tool,
                        image.selection.as_ref(),
                    ) {
                        image.roi = None;
                        image.selection = Some(selection);
                    }
                    if self.tool == Tool::Zoom && output.clicked {
                        image.canvas.zoom(if ui.input(|input| input.modifiers.alt) {
                            1.0 / 1.5
                        } else {
                            1.5
                        });
                        ui.ctx().request_repaint();
                    }
                    if let Some(roi) = image
                        .roi
                        .or_else(|| image.selection.as_ref().and_then(Selection::bounds))
                    {
                        let footer = egui::Rect::from_min_max(
                            pos2(client.min.x, canvas_rect.max.y),
                            pos2(client.max.x, canvas_rect.max.y + 24.0),
                        );
                        ui.put(
                            footer,
                            egui::Label::new(format!(
                                "x={}  y={}  width={}  height={}",
                                roi.x0,
                                roi.y0,
                                roi.x1 - roi.x0,
                                roi.y1 - roi.y0
                            )),
                        );
                    }
                    let probe = output
                        .probe
                        .map(|(x, y, value)| format!("x={x}, y={y}, value={value}"));
                    (focus, close, activated, requested, probe)
                });
            if focused {
                self.active = Some(image.id);
                if let Some(probe) = probe {
                    self.status = probe;
                    self.error = false;
                }
            }
            if activated {
                self.active = Some(image.id);
                if requested.is_some() {
                    action = requested;
                }
            }
            if close {
                closed.push(image.id);
            }
        }
        for id in closed {
            self.request_close(ctx, id);
        }
        if let Some(action) = action {
            self.perform(ctx, action);
        }
    }

    fn contrast(&mut self, ctx: &Context) {
        if !self.contrast_open {
            return;
        }
        let mut active = self.active_image();
        let builder = ViewportBuilder::default()
            .with_title("B&C")
            .with_position([650.0, 150.0])
            .with_inner_size([330.0, 146.0]);
        let close =
            ctx.show_viewport_immediate(ViewportId::from_hash_of("contrast"), builder, |ui, _| {
                panel_background(ui);
                if let Some(image) = active.as_deref_mut() {
                    ui.label(image.title());
                    let (mut low, mut high) = image.contrast.levels();
                    let mut changed = ui
                        .add(egui::Slider::new(&mut low, 0..=high - 1).text("Minimum"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(&mut high, low + 1..=u16::MAX).text("Maximum"))
                        .changed();
                    ui.horizontal(|ui| {
                        if ui.button("Auto").clicked() {
                            (low, high) = Contrast::for_plane(image.plane()).levels();
                            changed = true;
                        }
                        if ui.button("Reset").clicked() {
                            (low, high) = image.original_contrast.levels();
                            changed = true;
                        }
                    });
                    if changed {
                        image.contrast = Contrast::from_levels(low, high);
                        if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                            *slot = image.contrast;
                        }
                        update_texture(ui.ctx(), image);
                    }
                } else {
                    ui.label("Open an image to adjust its display range.");
                }
                ui.input(|input| input.viewport().close_requested())
            });
        self.contrast_open = !close;
    }

    fn create_image(&mut self, ctx: &Context) {
        let settings = self.new_image.as_mut().expect("open New Image form");
        let builder = ViewportBuilder::default()
            .with_title("New Image")
            .with_inner_size([320.0, 210.0])
            .with_position([300.0, 155.0]);
        let (close, create) =
            ctx.show_viewport_immediate(ViewportId::from_hash_of("new image"), builder, |ui, _| {
                panel_background(ui);
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut settings.title);
                });
                egui::ComboBox::from_label("Type")
                    .selected_text(settings.kind.label())
                    .show_ui(ui, |ui| {
                        for kind in [
                            PixelType::Gray8,
                            PixelType::Gray16,
                            PixelType::Gray32,
                            PixelType::Rgb8,
                        ] {
                            ui.selectable_value(&mut settings.kind, kind, kind.label());
                        }
                    });
                ui.add(
                    egui::DragValue::new(&mut settings.width)
                        .range(1..=32_768)
                        .prefix("Width "),
                );
                ui.add(
                    egui::DragValue::new(&mut settings.height)
                        .range(1..=32_768)
                        .prefix("Height "),
                );
                ui.add(egui::DragValue::new(&mut settings.fill).prefix("Fill "));
                (
                    ui.input(|input| input.viewport().close_requested()),
                    ui.button("Create").clicked(),
                )
            });
        if create {
            let settings = self.new_image.take().unwrap();
            match Plane::blank(
                settings.width,
                settings.height,
                settings.kind,
                settings.fill,
            ) {
                Ok(plane) => {
                    let contrast = Contrast::for_plane(&plane);
                    self.add_image(
                        ctx,
                        Opened {
                            source: PathBuf::new(),
                            title: Some(settings.title),
                            stack: Stack::from_plane(plane),
                            roi: None,
                            contrast,
                        },
                    );
                }
                Err(error) => self.report(Err(error.to_string())),
            }
        } else if close {
            self.new_image = None;
        }
    }

    fn roi_manager(&mut self, ctx: &Context) {
        if !self.roi_manager_open {
            return;
        }
        #[derive(PartialEq)]
        enum ManagerAction {
            Add,
            Restore,
            Delete,
            Open,
            Save,
            Measure,
        }
        let builder = ViewportBuilder::default()
            .with_title("ROI Manager")
            .with_position([880.0, 155.0])
            .with_inner_size([330.0, 380.0]);
        let has_image = self.active.is_some();
        let (closed, action) = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("roi manager"),
            builder,
            |ui, _| {
                panel_background(ui);
                let mut action = None;
                ui.horizontal(|ui| {
                    for (label, command, enabled) in [
                        ("Add", ManagerAction::Add, has_image),
                        (
                            "Restore",
                            ManagerAction::Restore,
                            has_image && self.roi_selected.is_some(),
                        ),
                        ("Delete", ManagerAction::Delete, self.roi_selected.is_some()),
                        (
                            "Measure",
                            ManagerAction::Measure,
                            has_image && !self.roi_entries.is_empty(),
                        ),
                    ] {
                        if ui.add_enabled(enabled, Button::new(label)).clicked() {
                            action = Some(command);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Open…").clicked() {
                        action = Some(ManagerAction::Open);
                    }
                    if ui
                        .add_enabled(!self.roi_entries.is_empty(), Button::new("Save…"))
                        .clicked()
                    {
                        action = Some(ManagerAction::Save);
                    }
                });
                ui.separator();
                if let Some(index) = self.roi_selected {
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.text_edit_singleline(&mut self.roi_entries[index].name);
                    });
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (index, roi) in self.roi_entries.iter().enumerate() {
                        if ui
                            .selectable_label(Some(index) == self.roi_selected, &roi.name)
                            .clicked()
                        {
                            self.roi_selected = Some(index);
                            if has_image {
                                action = Some(ManagerAction::Restore);
                            }
                        }
                    }
                });
                (ui.input(|input| input.viewport().close_requested()), action)
            },
        );
        self.roi_manager_open = !closed;
        match action {
            Some(ManagerAction::Add) => self.add_roi(),
            Some(ManagerAction::Delete) => {
                if let Some(index) = self.roi_selected.take() {
                    self.roi_entries.remove(index);
                }
            }
            Some(ManagerAction::Restore | ManagerAction::Measure) => {
                let entries: Vec<_> = if action == Some(ManagerAction::Measure) {
                    self.roi_entries.clone()
                } else {
                    self.roi_selected
                        .map(|index| self.roi_entries[index].clone())
                        .into_iter()
                        .collect()
                };
                for entry in entries {
                    let Some(image) = self.active_image() else {
                        break;
                    };
                    if !image.restore_roi(&entry) {
                        self.report(Err(format!(
                            "ROI {} does not fit this image or slice",
                            entry.name
                        )));
                        break;
                    }
                    update_texture(ctx, image);
                    if action == Some(ManagerAction::Measure) {
                        self.measure();
                    }
                }
            }
            Some(ManagerAction::Open) => {
                if let Some(path) = self
                    .chooser("Open ROI")
                    .add_filter("ImageJ ROI", &["roi", "zip"])
                    .pick_file()
                {
                    match read_rois(&path) {
                        Ok(rois) => self.roi_entries.extend(rois),
                        Err(error) => self.report(Err(error.to_string())),
                    }
                }
            }
            Some(ManagerAction::Save) => {
                if let Some(path) = self
                    .chooser("Save ROI")
                    .add_filter("ROI set", &["zip"])
                    .add_filter("Single ROI", &["roi"])
                    .set_file_name("RoiSet.zip")
                    .save_file()
                {
                    let entries = if path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("roi"))
                    {
                        self.roi_selected
                            .map_or(&[][..], |index| &self.roi_entries[index..=index])
                    } else {
                        &self.roi_entries
                    };
                    if path.extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("roi")
                    }) {
                        self.report(
                            write_rois(&path, entries)
                                .map(|()| format!("Saved {}", filename(&path)))
                                .map_err(|error| error.to_string()),
                        );
                    } else {
                        self.report(Err("Choose a .roi or .zip destination".into()));
                    }
                }
            }
            None => {}
        }
    }

    fn results(&mut self, ctx: &Context) {
        if !self.results_open {
            return;
        }
        let builder = ViewportBuilder::default()
            .with_title("Results")
            .with_position([650.0, 330.0])
            .with_inner_size([535.0, 245.0]);
        let (close, save) =
            ctx.show_viewport_immediate(ViewportId::from_hash_of("results"), builder, |ui, _| {
                panel_background(ui);
                let mut save = false;
                let mut copy = ui.input_mut(|input| {
                    input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::C))
                });
                if ui.input_mut(|input| {
                    input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::A))
                }) && !self.results.is_empty()
                {
                    self.selected = Some((0, self.results.len() - 1));
                }
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        if ui
                            .add_enabled(!self.results.is_empty(), Button::new("Save As…"))
                            .clicked()
                        {
                            save = true;
                            ui.close();
                        }
                    });
                    ui.menu_button("Edit", |ui| {
                        if ui
                            .add_enabled(self.selected.is_some(), Button::new("Copy"))
                            .clicked()
                        {
                            copy = true;
                            ui.close();
                        }
                        if ui
                            .add_enabled(!self.results.is_empty(), Button::new("Select All"))
                            .clicked()
                        {
                            self.selected = Some((0, self.results.len() - 1));
                            ui.close();
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::both().show(ui, |ui| {
                    egui::Grid::new("measurements")
                        .striped(true)
                        .min_col_width(48.0)
                        .show(ui, |ui| {
                            let columns = self.columns;
                            for (name, show) in [
                                (" ", true),
                                ("Area", columns.area),
                                ("Mean", columns.mean),
                                ("Min", columns.min_max),
                                ("Max", columns.min_max),
                                ("StdDev", columns.std_dev),
                                ("Length", columns.length),
                                ("Image", true),
                            ] {
                                if show {
                                    ui.label(RichText::new(name).strong());
                                }
                            }
                            ui.end_row();
                            for (index, row) in self.results.iter().enumerate() {
                                let selected = self
                                    .selected
                                    .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&index));
                                let fields = [
                                    (format!("{}", index + 1), true),
                                    (format!("{:.3}", row.area), columns.area),
                                    (format!("{:.3}", row.measurement.mean), columns.mean),
                                    (row.measurement.min.to_string(), columns.min_max),
                                    (row.measurement.max.to_string(), columns.min_max),
                                    (format!("{:.3}", row.measurement.std_dev), columns.std_dev),
                                    (
                                        row.length
                                            .map(|length| format!("{length:.3}"))
                                            .unwrap_or_default(),
                                        columns.length,
                                    ),
                                    (row.title.clone(), true),
                                ];
                                for (field, show) in fields {
                                    if show && ui.selectable_label(selected, field).clicked() {
                                        let start = if ui.input(|input| input.modifiers.shift) {
                                            self.selected.map_or(index, |(start, _)| start)
                                        } else {
                                            index
                                        };
                                        self.selected = Some((start, index));
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
                if copy && let Some((a, b)) = self.selected {
                    let mut text = String::from("Area\tMean\tMin\tMax\tImage\n");
                    for row in &self.results[a.min(b)..=a.max(b)] {
                        text.push_str(&format!(
                            "{}\t{}\t{}\t{}\t{}\n",
                            row.area,
                            row.measurement.mean,
                            row.measurement.min,
                            row.measurement.max,
                            row.title
                        ));
                    }
                    ui.ctx().copy_text(text);
                }
                (ui.input(|input| input.viewport().close_requested()), save)
            });
        self.results_open = !close;
        if save
            && let Some(destination) = self
                .chooser("Save Results")
                .add_filter("CSV", &["csv"])
                .set_file_name("Results.csv")
                .save_file()
        {
            self.report(
                export_results_csv(&destination, &self.results)
                    .map(|()| format!("Saved {}", filename(&destination)))
                    .map_err(|error| error.to_string()),
            );
        }
    }
}

impl eframe::App for Desktop {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        Color32::from_gray(242).to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ui.input(|input| input.viewport().close_requested())
            && self.images.iter().any(|image| image.dirty)
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.request_close(&ctx, ViewportId::ROOT);
        }
        self.finish_loading(&ctx);
        self.images(&ctx);
        if let Some(action) = self.menu(ui).or_else(|| shortcuts(ui)) {
            self.perform(&ctx, action);
        }
        ui.separator();
        self.tools(ui);
        ui.separator();
        ui.horizontal(|ui| {
            if self.loading.is_some() {
                ui.spinner();
            }
            let text = RichText::new(&self.status);
            ui.add(
                egui::Label::new(if self.error {
                    text.color(Color32::DARK_RED)
                } else {
                    text
                })
                .truncate(),
            );
        });
        self.contrast(&ctx);
        self.results(&ctx);
        self.roi_manager(&ctx);
        self.render_command_panel(&ctx);
        self.render_plot(&ctx);
        self.confirm_close(&ctx);
        if self.new_image.is_some() {
            self.create_image(&ctx);
        }
        if self.about_open {
            egui::Window::new("About ImageJRS")
                .open(&mut self.about_open)
                .show(&ctx, |ui| {
                    ui.label(concat!("ImageJRS ", env!("CARGO_PKG_VERSION")));
                    ui.label("Scientific image analysis");
                });
        }
    }
}

fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn panel_background(ui: &Ui) {
    ui.painter()
        .rect_filled(ui.max_rect(), 0.0, Color32::from_gray(242));
}

fn contrast_for_channel(stack: &Stack, channel: usize) -> Option<Contrast> {
    if let Some((low, high)) = stack.display_range {
        return Some(Contrast::from_levels(low, high));
    }
    let first = stack.plane(channel, 0, 0)?;
    if matches!(first.samples(), Samples::Gray8(_) | Samples::Rgb8(_)) {
        return Some(Contrast::from_levels(0, 255));
    }
    if first.gray16().is_none() {
        return Some(Contrast::default());
    }
    if stack.axes.slices * stack.axes.frames == 1 {
        return Some(Contrast::for_plane(first));
    }
    let (mut black, mut white) = (u16::MAX, 0u16);
    for frame in 0..stack.axes.frames {
        for slice in 0..stack.axes.slices {
            if let Some(pixels) = stack.plane(channel, slice, frame).and_then(Plane::gray16) {
                for &sample in pixels {
                    black = black.min(sample);
                    white = white.max(sample);
                }
            }
        }
    }
    if black < white {
        Some(Contrast::from_levels(black, white))
    } else if white != 0 && black == white {
        Some(Contrast::from_levels(0, white))
    } else {
        Some(Contrast::default())
    }
}

fn update_texture(ctx: &Context, image: &mut ImageWindow) {
    image.update_display(ctx);
    ctx.request_repaint_of(image.id);
}

fn axis_slider(ui: &mut Ui, name: &str, index: &mut usize, length: usize) -> bool {
    if length < 2 {
        return false;
    }
    let mut value = *index + 1;
    let changed = ui
        .add(egui::Slider::new(&mut value, 1..=length).text(name))
        .changed();
    *index = value - 1;
    changed
}

fn menu_item(
    ui: &mut Ui,
    selected: &mut Option<Action>,
    action: Action,
    label: &str,
    shortcut: &str,
    enabled: bool,
) {
    if ui
        .add_enabled(enabled, Button::new(label).shortcut_text(shortcut))
        .clicked()
    {
        *selected = Some(action);
        ui.close();
    }
}

fn shortcuts(ui: &mut Ui) -> Option<Action> {
    ui.input_mut(|input| {
        if !input.focused {
            return None;
        }
        [
            (OPEN, Action::Open),
            (
                KeyboardShortcut::new(Modifiers::COMMAND, Key::N),
                Action::New,
            ),
            (CLOSE, Action::Close),
            (MEASURE, Action::Measure),
            (CONTRAST, Action::Contrast),
            (NONE, Action::Deselect),
            (ADD_ROI, Action::AddRoi),
            (
                KeyboardShortcut::new(Modifiers::COMMAND, Key::Z),
                Action::Edit(EditCommand::Undo),
            ),
            (
                KeyboardShortcut::new(Modifiers::COMMAND, Key::C),
                Action::Edit(EditCommand::Copy),
            ),
            (
                KeyboardShortcut::new(Modifiers::COMMAND, Key::V),
                Action::Edit(EditCommand::Paste),
            ),
            (
                KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::D),
                Action::Edit(EditCommand::Duplicate),
            ),
            (
                KeyboardShortcut::new(Modifiers::COMMAND, Key::H),
                Action::Histogram,
            ),
            (
                KeyboardShortcut::new(Modifiers::COMMAND, Key::K),
                Action::Profile,
            ),
            (
                KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::T),
                Action::Processing(ProcessingCommand::Threshold),
            ),
        ]
        .into_iter()
        .find_map(|(shortcut, action)| input.consume_shortcut(&shortcut).then_some(action))
        .or_else(|| input.key_pressed(Key::Plus).then_some(Action::ZoomIn))
        .or_else(|| input.key_pressed(Key::Minus).then_some(Action::ZoomOut))
        .or_else(|| {
            input
                .key_pressed(Key::OpenBracket)
                .then_some(Action::PreviousSlice)
        })
        .or_else(|| {
            input
                .key_pressed(Key::CloseBracket)
                .then_some(Action::NextSlice)
        })
    })
}
