use crate::canvas::{Canvas, Contrast, Lut, render_composite_plane_rgb8};
use crate::selection::{Shape, ShapeInput};
use eframe::egui::{
    self, Button, Color32, Context, Key, KeyboardShortcut, Modifiers, RichText, Sense, Stroke,
    StrokeKind, Ui, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};
use imagejrs_core::{
    Axes, PixelType, Plane, RectRoi, Samples, Selection, Stack, arrange_channels,
    measure_selection, merge_channels, merge_to_rgb, open_image, rgb_to_composite, split_channels,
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
    channels_tool_open: bool,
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
    capture: Option<(ViewportId, mpsc::Sender<egui::ColorImage>)>,
}

struct Opened {
    source: PathBuf,
    title: Option<String>,
    stack: Stack,
    roi: Option<RectRoi>,
    contrast: Contrast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorMode {
    Composite,
    Color,
    Grayscale,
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
    channel_luts: Vec<Lut>,
    channel_enabled: Vec<bool>,
    color_mode: ColorMode,
    canvas: Canvas,
    position: [f32; 2],
    undo: Option<processing::Undo>,
    dirty: bool,
    threshold: Option<(f64, f64)>,
    lut: Lut,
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

    fn is_composite(&self) -> bool {
        self.color_mode == ColorMode::Composite && self.stack.axes.channels > 1
    }

    fn sync_channel_metadata(&mut self) {
        let channels = self.stack.axes.channels.max(1);
        self.channel = self.channel.min(channels - 1);
        self.channel_contrasts.resize(channels, self.contrast);
        self.original_channel_contrasts
            .resize(channels, self.original_contrast);
        if self.channel_luts.len() < channels {
            for channel in self.channel_luts.len()..channels {
                self.channel_luts.push(if channels == 1 {
                    Lut::Gray
                } else {
                    Lut::default_composite(channel)
                });
            }
        } else {
            self.channel_luts.truncate(channels);
        }
        self.channel_enabled.resize(channels, true);
        self.lut = match self.color_mode {
            ColorMode::Grayscale => Lut::Gray,
            ColorMode::Color | ColorMode::Composite => self
                .channel_luts
                .get(self.channel)
                .copied()
                .unwrap_or(Lut::Gray),
        };
    }

    fn sync_channel_switch(&mut self, previous_channel: usize) {
        if let Some(slot) = self.channel_contrasts.get_mut(previous_channel) {
            *slot = self.contrast;
        }
        self.sync_channel_metadata();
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
        self.sync_channel_metadata();
    }

    fn update_display(&mut self, ctx: &Context) {
        self.sync_channel_metadata();
        if let Some(slot) = self.channel_contrasts.get_mut(self.channel) {
            *slot = self.contrast;
        }
        match self.color_mode {
            ColorMode::Composite if self.stack.axes.channels > 1 => {
                let channels: Vec<_> = (0..self.stack.axes.channels)
                    .filter(|&channel| self.channel_enabled.get(channel).copied().unwrap_or(true))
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
                            .unwrap_or_else(|| Lut::default_composite(channel));
                        (plane, contrast, lut)
                    })
                    .collect();
                if channels.is_empty() {
                    let plane = self.plane();
                    self.canvas.update_black_display(
                        ctx,
                        plane.width() as usize,
                        plane.height() as usize,
                    );
                } else {
                    self.canvas.update_composite_display(ctx, &channels);
                }
            }
            ColorMode::Composite | ColorMode::Color => {
                let lut = self
                    .channel_luts
                    .get(self.channel)
                    .copied()
                    .unwrap_or(Lut::Gray);
                self.lut = lut;
                let plane = self
                    .stack
                    .plane(self.channel, self.slice, self.frame)
                    .expect("valid C/Z/T index");
                self.canvas
                    .update_display_with(ctx, plane, self.contrast, lut, self.threshold);
            }
            ColorMode::Grayscale => {
                self.lut = Lut::Gray;
                let plane = self
                    .stack
                    .plane(self.channel, self.slice, self.frame)
                    .expect("valid C/Z/T index");
                self.canvas.update_display_with(
                    ctx,
                    plane,
                    self.contrast,
                    Lut::Gray,
                    self.threshold,
                );
            }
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
    SetLut(Lut),
    ToggleComposite,
    ChannelsTool,
    SplitChannels,
    OpenMergeChannels,
    MakeComposite,
    StackToRgb,
    OpenArrangeChannels,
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
            channels_tool_open: false,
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
            capture: None,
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
            vec![Lut::Gray]
        } else {
            (0..channels).map(Lut::default_composite).collect()
        };
        let color_mode = if channels > 1 {
            ColorMode::Grayscale
        } else {
            ColorMode::Color
        };
        self.images.push(ImageWindow {
            id,
            source: opened.source,
            title: opened.title,
            original_contrast: opened.contrast,
            channel_contrasts,
            original_channel_contrasts,
            channel_luts,
            channel_enabled: vec![true; channels],
            color_mode,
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
            lut: Lut::Gray,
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
                    image.sync_channel_metadata();
                    if let Some(slot) = image.channel_luts.get_mut(image.channel) {
                        *slot = lut;
                    }
                    if image.color_mode == ColorMode::Grayscale {
                        image.color_mode = ColorMode::Color;
                    }
                    image.lut = lut;
                    update_texture(ctx, image);
                }
            }
            Action::ToggleComposite => {
                if let Some(image) = self.active_image()
                    && image.stack.axes.channels > 1
                {
                    image.color_mode = if image.color_mode == ColorMode::Composite {
                        ColorMode::Color
                    } else {
                        ColorMode::Composite
                    };
                    update_texture(ctx, image);
                }
            }
            Action::ChannelsTool => self.channels_tool_open = true,
            Action::SplitChannels => {
                let _ = self.split_channels(ctx);
            }
            Action::OpenMergeChannels => self.open_merge_channels(),
            Action::MakeComposite => {
                let _ = self.make_composite(ctx);
            }
            Action::StackToRgb => {
                let _ = self.stack_to_rgb(ctx);
            }
            Action::OpenArrangeChannels => self.open_arrange_channels(),
            Action::About => self.about_open = true,
        }
    }

    pub(super) fn split_channels(&mut self, ctx: &Context) -> Result<Vec<String>, String> {
        let Some(source_idx) = self
            .images
            .iter()
            .position(|image| Some(image.id) == self.active)
        else {
            return Err("No active image window".into());
        };
        let orig_title = self.images[source_idx].title();
        let orig_source = self.images[source_idx].source.clone();
        let is_multichannel = self.images[source_idx].stack.axes.channels > 1;
        let orig_luts = self.images[source_idx].channel_luts.clone();
        let orig_contrasts = self.images[source_idx].channel_contrasts.clone();
        let orig_originals = self.images[source_idx].original_channel_contrasts.clone();
        let split = match split_channels(&self.images[source_idx].stack) {
            Ok(split) => split,
            Err(error) => {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                return Err(msg);
            }
        };
        let mut titles = Vec::with_capacity(split.len());
        for (channel_idx, (label, sub_stack)) in split.into_iter().enumerate() {
            let title = if is_multichannel {
                format!("{label}-{orig_title}")
            } else {
                format!("{orig_title} ({label})")
            };
            let contrast = if is_multichannel {
                orig_contrasts
                    .get(channel_idx)
                    .copied()
                    .unwrap_or_else(|| Contrast::for_stack(&sub_stack))
            } else {
                Contrast::for_stack(&sub_stack)
            };
            let original_contrast = if is_multichannel {
                orig_originals.get(channel_idx).copied().unwrap_or(contrast)
            } else {
                contrast
            };
            let lut = if is_multichannel {
                orig_luts.get(channel_idx).copied().unwrap_or(Lut::Gray)
            } else {
                Lut::Gray
            };
            titles.push(title.clone());
            self.add_image(
                ctx,
                Opened {
                    source: orig_source.clone(),
                    title: Some(title),
                    stack: sub_stack,
                    roi: None,
                    contrast,
                },
            );
            if let Some(window) = self.images.last_mut() {
                window.original_contrast = original_contrast;
                window.channel_contrasts = vec![contrast];
                window.original_channel_contrasts = vec![original_contrast];
                window.channel_luts = vec![lut];
                window.color_mode = ColorMode::Color;
                window.lut = lut;
                update_texture(ctx, window);
            }
        }
        self.report(Ok(format!("Split into {} channels", titles.len())));
        Ok(titles)
    }

    pub(super) fn open_merge_channels(&mut self) {
        let mut slots = [None; 7];
        for image in &self.images {
            if image.stack.axes.channels != 1 {
                continue;
            }
            let title = image.title();
            let target_slot = if title.ends_with(" (red)") || title.starts_with("C1-") {
                Some(0)
            } else if title.ends_with(" (green)") || title.starts_with("C2-") {
                Some(1)
            } else if title.ends_with(" (blue)") || title.starts_with("C3-") {
                Some(2)
            } else if title.ends_with(" (alpha)") || title.starts_with("C4-") {
                Some(3)
            } else if title.starts_with("C5-") {
                Some(4)
            } else if title.starts_with("C6-") {
                Some(5)
            } else if title.starts_with("C7-") {
                Some(6)
            } else {
                None
            };
            if let Some(slot) = target_slot
                && slots[slot].is_none()
            {
                slots[slot] = Some(image.id);
            }
        }
        self.command_image = None;
        self.command_panel = Some(CommandPanel::MergeChannels {
            slots,
            create_composite: true,
            keep_sources: false,
        });
    }

    pub(super) fn apply_merge_channels(
        &mut self,
        ctx: &Context,
        slots: [Option<ViewportId>; 7],
        create_composite: bool,
        keep_sources: bool,
    ) -> Result<String, String> {
        const SLOT_LUTS: [Lut; 7] = [
            Lut::Red,
            Lut::Green,
            Lut::Blue,
            Lut::Gray,
            Lut::Cyan,
            Lut::Magenta,
            Lut::Yellow,
        ];
        let mut used_ids = Vec::new();
        for id in slots.into_iter().flatten() {
            if !used_ids.contains(&id) {
                used_ids.push(id);
            }
        }
        if create_composite {
            let mut selected = Vec::new();
            for (slot_idx, maybe_id) in slots.iter().enumerate() {
                if let Some(id) = maybe_id {
                    let window = self
                        .images
                        .iter()
                        .find(|image| image.id == *id)
                        .ok_or_else(|| "Selected merge source window is closed".to_owned())?;
                    selected.push((
                        slot_idx,
                        &window.stack,
                        window.contrast,
                        window.original_contrast,
                    ));
                }
            }
            let stack_refs: Vec<&Stack> = selected.iter().map(|(_, s, _, _)| *s).collect();
            let luts: Vec<Lut> = selected
                .iter()
                .map(|(slot_idx, _, _, _)| SLOT_LUTS[*slot_idx])
                .collect();
            let contrasts: Vec<Contrast> = selected.iter().map(|(_, _, c, _)| *c).collect();
            let orig_contrasts: Vec<Contrast> = selected.iter().map(|(_, _, _, o)| *o).collect();
            let merged = match merge_channels(&stack_refs) {
                Ok(merged) => merged,
                Err(error) => {
                    let msg = error.to_string();
                    self.report(Err(msg.clone()));
                    return Err(msg);
                }
            };
            let title = String::from("Composite");
            self.add_image(
                ctx,
                Opened {
                    source: PathBuf::new(),
                    title: Some(title.clone()),
                    stack: merged,
                    roi: None,
                    contrast: contrasts[0],
                },
            );
            if let Some(window) = self.images.last_mut() {
                let n = window.stack.axes.channels;
                window.color_mode = ColorMode::Composite;
                window.channel_luts = luts;
                window.channel_contrasts = contrasts;
                window.original_channel_contrasts = orig_contrasts;
                window.original_contrast = window.original_channel_contrasts[0];
                window.channel_enabled = vec![true; n];
                window.dirty = true;
                update_texture(ctx, window);
            }
            if !keep_sources {
                for id in used_ids {
                    self.close_image(id);
                    ctx.send_viewport_cmd_to(id, ViewportCommand::Close);
                }
            }
            self.report(Ok(format!("Merged {title}")));
            Ok(title)
        } else {
            if slots[3..].iter().any(Option::is_some) {
                let msg =
                    String::from("RGB merge only supports C1 (red), C2 (green), and C3 (blue)");
                self.report(Err(msg.clone()));
                return Err(msg);
            }
            let stack_for = |slot_idx: usize| -> Result<Option<&Stack>, String> {
                match slots[slot_idx] {
                    None => Ok(None),
                    Some(id) => self
                        .images
                        .iter()
                        .find(|image| image.id == id)
                        .map(|image| Some(&image.stack))
                        .ok_or_else(|| "Selected merge source window is closed".to_owned()),
                }
            };
            let r = stack_for(0)?;
            let g = stack_for(1)?;
            let b = stack_for(2)?;
            let merged = merge_to_rgb(r, g, b).map_err(|error| {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                msg
            })?;
            let contrast = Contrast::for_stack(&merged);
            let title = String::from("RGB");
            self.add_image(
                ctx,
                Opened {
                    source: PathBuf::new(),
                    title: Some(title.clone()),
                    stack: merged,
                    roi: None,
                    contrast,
                },
            );
            if let Some(window) = self.images.last_mut() {
                window.dirty = true;
                update_texture(ctx, window);
            }
            if !keep_sources {
                for id in used_ids {
                    self.close_image(id);
                    ctx.send_viewport_cmd_to(id, ViewportCommand::Close);
                }
            }
            self.report(Ok(format!("Merged {title}")));
            Ok(title)
        }
    }

    pub(super) fn make_composite(&mut self, ctx: &Context) -> Result<String, String> {
        let Some(image) = self.active_image() else {
            return Err("No active image window".into());
        };
        if image.stack.axes.channels > 1 {
            image.color_mode = ColorMode::Composite;
            image.sync_channel_metadata();
            update_texture(ctx, image);
            let title = image.title();
            self.report(Ok(format!("Composite mode enabled for {title}")));
            return Ok(title);
        }
        let converted = rgb_to_composite(&image.stack).map_err(|error| error.to_string());
        match converted {
            Ok(stack) => {
                let n = stack.axes.channels;
                image.stack = stack;
                image.channel = 0;
                image.color_mode = ColorMode::Composite;
                image.channel_luts = (0..n).map(Lut::default_composite).collect();
                image.channel_enabled = vec![true; n];
                image.contrast = contrast_for_channel(&image.stack, 0)
                    .unwrap_or_else(|| Contrast::for_stack(&image.stack));
                image.original_contrast = image.contrast;
                image.refresh_channel_contrasts();
                image.undo = None;
                image.dirty = true;
                update_texture(ctx, image);
                let title = image.title();
                self.report(Ok(format!("Converted {title} to composite")));
                Ok(title)
            }
            Err(msg) => {
                self.report(Err(msg.clone()));
                Err(msg)
            }
        }
    }

    pub(super) fn stack_to_rgb(&mut self, ctx: &Context) -> Result<String, String> {
        let Some(image) = self
            .images
            .iter()
            .find(|image| Some(image.id) == self.active)
        else {
            return Err("No active image window".into());
        };
        let axes = image.stack.axes;
        let first = image.plane();
        let (width, height) = (first.width(), first.height());
        let mut planes = Vec::with_capacity(axes.slices * axes.frames);
        for frame in 0..axes.frames {
            for slice in 0..axes.slices {
                let channels: Vec<(&Plane, Contrast, Lut)> = if image.is_composite() {
                    (0..axes.channels)
                        .filter(|&c| image.channel_enabled.get(c).copied().unwrap_or(true))
                        .map(|c| {
                            let plane = image
                                .stack
                                .plane(c, slice, frame)
                                .expect("valid C/Z/T index");
                            let contrast = image
                                .channel_contrasts
                                .get(c)
                                .copied()
                                .unwrap_or(image.contrast);
                            let lut = image
                                .channel_luts
                                .get(c)
                                .copied()
                                .unwrap_or_else(|| Lut::default_composite(c));
                            (plane, contrast, lut)
                        })
                        .collect()
                } else {
                    let plane = image
                        .stack
                        .plane(image.channel, slice, frame)
                        .expect("valid C/Z/T index");
                    let lut = match image.color_mode {
                        ColorMode::Grayscale => Lut::Gray,
                        ColorMode::Color | ColorMode::Composite => image
                            .channel_luts
                            .get(image.channel)
                            .copied()
                            .unwrap_or(Lut::Gray),
                    };
                    vec![(plane, image.contrast, lut)]
                };
                planes.push(render_composite_plane_rgb8(width, height, &channels));
            }
        }
        let mut rgb_stack = Stack::from_planes(
            planes,
            Axes {
                channels: 1,
                slices: axes.slices,
                frames: axes.frames,
            },
        )
        .map_err(|error| error.to_string())?;
        rgb_stack.spacing = image.stack.spacing;
        rgb_stack.unit = image.stack.unit.clone();
        rgb_stack.calibration = image.stack.calibration.clone();
        let title = format!("{} (RGB)", image.title());
        let source = image.source.clone();
        let contrast = Contrast::for_stack(&rgb_stack);
        self.add_image(
            ctx,
            Opened {
                source,
                title: Some(title.clone()),
                stack: rgb_stack,
                roi: None,
                contrast,
            },
        );
        if let Some(window) = self.images.last_mut() {
            window.dirty = true;
        }
        self.report(Ok(format!("Created {title}")));
        Ok(title)
    }

    pub(super) fn open_arrange_channels(&mut self) {
        let Some(image) = self.active_image() else {
            return;
        };
        let target = image.id;
        let order = (1..=image.stack.axes.channels)
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(",");
        self.command_image = Some(target);
        self.command_panel = Some(CommandPanel::ArrangeChannels { order });
    }

    pub(super) fn apply_arrange_channels(
        &mut self,
        ctx: &Context,
        order_str: &str,
    ) -> Result<usize, String> {
        let mut indices = Vec::new();
        for token in order_str
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            let one_based: usize = token.parse().map_err(|_| {
                let msg = format!("Invalid 1-based channel index '{token}'");
                self.report(Err(msg.clone()));
                msg
            })?;
            if one_based == 0 {
                let msg = String::from("Channel indices must be >= 1");
                self.report(Err(msg.clone()));
                return Err(msg);
            }
            indices.push(one_based - 1);
        }
        let Some(image) = self.active_image() else {
            return Err("No active image window".into());
        };
        image.sync_channel_metadata();
        let arranged = match arrange_channels(&image.stack, &indices) {
            Ok(stack) => stack,
            Err(error) => {
                let msg = error.to_string();
                self.report(Err(msg.clone()));
                return Err(msg);
            }
        };
        let new_luts: Vec<Lut> = indices
            .iter()
            .map(|&c| {
                image
                    .channel_luts
                    .get(c)
                    .copied()
                    .unwrap_or_else(|| Lut::default_composite(c))
            })
            .collect();
        let new_contrasts: Vec<Contrast> = indices
            .iter()
            .map(|&c| {
                image
                    .channel_contrasts
                    .get(c)
                    .copied()
                    .unwrap_or(image.contrast)
            })
            .collect();
        let new_originals: Vec<Contrast> = indices
            .iter()
            .map(|&c| {
                image
                    .original_channel_contrasts
                    .get(c)
                    .copied()
                    .unwrap_or(image.original_contrast)
            })
            .collect();
        let new_enabled: Vec<bool> = indices
            .iter()
            .map(|&c| image.channel_enabled.get(c).copied().unwrap_or(true))
            .collect();
        let new_channels = arranged.axes.channels;
        image.stack = arranged;
        image.channel = 0;
        image.channel_luts = new_luts;
        image.channel_contrasts = new_contrasts;
        image.original_channel_contrasts = new_originals;
        image.channel_enabled = new_enabled;
        image.contrast = image.channel_contrasts[0];
        image.original_contrast = image.original_channel_contrasts[0];
        if new_channels == 1 && image.color_mode == ColorMode::Composite {
            image.color_mode = ColorMode::Color;
        }
        image.undo = None;
        image.dirty = true;
        image.sync_channel_metadata();
        update_texture(ctx, image);
        self.report(Ok(format!("Arranged {new_channels} channels")));
        Ok(new_channels)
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
        let can_split_or_make_composite = self.active_image().is_some_and(|image| {
            image.stack.axes.channels > 1
                || matches!(
                    image.plane().pixel_type(),
                    PixelType::Rgb8 | PixelType::Rgb16 | PixelType::Rgba8 | PixelType::Rgba16
                )
        });
        let is_composite = self
            .active_image()
            .as_deref()
            .is_some_and(ImageWindow::is_composite);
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
                    menu_item(
                        ui,
                        &mut action,
                        Action::ChannelsTool,
                        "Channels Tool…",
                        "Ctrl+Shift+Z",
                        true,
                    );
                    ui.separator();
                    menu_item(
                        ui,
                        &mut action,
                        Action::SplitChannels,
                        "Split Channels",
                        "",
                        can_split_or_make_composite,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::OpenMergeChannels,
                        "Merge Channels…",
                        "",
                        !self.images.is_empty(),
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::MakeComposite,
                        "Make Composite",
                        "",
                        can_split_or_make_composite,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::StackToRgb,
                        "Stack to RGB",
                        "",
                        has_image,
                    );
                    menu_item(
                        ui,
                        &mut action,
                        Action::OpenArrangeChannels,
                        "Arrange Channels…",
                        "",
                        has_channels,
                    );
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
        let mut capture = self.capture.take();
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
                            && (!image.is_composite()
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
                    let output =
                        interact_image_canvas(self.tool, image, ui, canvas_rect, axes.slices == 1);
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
                    let probe = if focus {
                        output
                            .probe
                            .map(|(x, y, value)| format!("x={x}, y={y}, value={value}"))
                    } else {
                        None
                    };
                    automation::attach_capture(&mut capture, ui, image.id);
                    (focus, close, activated, requested, probe)
                });
            if focused {
                self.active = Some(image.id);
                if let Some(probe) = probe
                    && (self.status != probe || self.error)
                {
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
        self.capture = capture;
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
        let mut capture = self.capture.take();
        let mut active = self.active_image();
        let builder = ViewportBuilder::default()
            .with_title("B&C")
            .with_position([650.0, 150.0])
            .with_inner_size([330.0, 146.0]);
        let contrast_id = ViewportId::from_hash_of("contrast");
        let close = ctx.show_viewport_immediate(contrast_id, builder, |ui, _| {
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
            automation::attach_capture(&mut capture, ui, contrast_id);
            ui.input(|input| input.viewport().close_requested())
        });
        self.capture = capture;
        self.contrast_open = !close;
    }

    fn channels_tool(&mut self, ctx: &Context) {
        if !self.channels_tool_open {
            return;
        }
        let mut capture = self.capture.take();
        let mut active = self.active_image();
        let builder = ViewportBuilder::default()
            .with_title("Channels")
            .with_position([650.0, 310.0])
            .with_inner_size([290.0, 290.0]);
        let channels_id = ViewportId::from_hash_of("channels");
        let close = ctx.show_viewport_immediate(channels_id, builder, |ui, _| {
            panel_background(ui);
            if let Some(image) = active.as_deref_mut() {
                image.sync_channel_metadata();
                ui.label(image.title());
                let channels = image.stack.axes.channels.max(1);
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.label("Mode:");
                    ui.add_enabled_ui(channels > 1, |ui| {
                        if ui
                            .selectable_label(image.color_mode == ColorMode::Composite, "Composite")
                            .clicked()
                        {
                            image.color_mode = ColorMode::Composite;
                            changed = true;
                        }
                    });
                    if ui
                        .selectable_label(image.color_mode == ColorMode::Color, "Color")
                        .clicked()
                    {
                        image.color_mode = ColorMode::Color;
                        changed = true;
                    }
                    if ui
                        .selectable_label(image.color_mode == ColorMode::Grayscale, "Grayscale")
                        .clicked()
                    {
                        image.color_mode = ColorMode::Grayscale;
                        changed = true;
                    }
                });
                if image.color_mode == ColorMode::Composite && channels > 1 {
                    ui.separator();
                    ui.label("Visible channels:");
                    for c in 0..channels {
                        ui.horizontal(|ui| {
                            if ui
                                .checkbox(
                                    &mut image.channel_enabled[c],
                                    format!("Channel {}", c + 1),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            let lut_name = lut_label(image.channel_luts[c]);
                            if ui.selectable_label(image.channel == c, lut_name).clicked()
                                && image.channel != c
                            {
                                let prev = image.channel;
                                image.channel = c;
                                image.sync_channel_switch(prev);
                                changed = true;
                            }
                        });
                    }
                } else if channels > 1 {
                    ui.horizontal(|ui| {
                        ui.label("Channel:");
                        for c in 0..channels {
                            if ui
                                .selectable_label(image.channel == c, format!("C{}", c + 1))
                                .clicked()
                                && image.channel != c
                            {
                                let prev = image.channel;
                                image.channel = c;
                                image.sync_channel_switch(prev);
                                changed = true;
                            }
                        }
                    });
                }
                ui.separator();
                ui.label(format!("Active channel (C{}) LUT:", image.channel + 1));
                let active_lut = image
                    .channel_luts
                    .get(image.channel)
                    .copied()
                    .unwrap_or(Lut::Gray);
                ui.horizontal_wrapped(|ui| {
                    for lut in [
                        Lut::Gray,
                        Lut::Inverted,
                        Lut::Fire,
                        Lut::Red,
                        Lut::Green,
                        Lut::Blue,
                        Lut::Cyan,
                        Lut::Magenta,
                        Lut::Yellow,
                    ] {
                        if ui
                            .selectable_label(active_lut == lut, lut_label(lut))
                            .clicked()
                        {
                            image.channel_luts[image.channel] = lut;
                            if image.color_mode == ColorMode::Grayscale {
                                image.color_mode = ColorMode::Color;
                            }
                            image.lut = lut;
                            changed = true;
                        }
                    }
                });
                if changed {
                    update_texture(ui.ctx(), image);
                }
            } else {
                ui.label("Open an image to adjust channels.");
            }
            automation::attach_capture(&mut capture, ui, channels_id);
            ui.input(|input| input.viewport().close_requested())
        });
        self.capture = capture;
        self.channels_tool_open = !close;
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
                            PixelType::Rgb16,
                            PixelType::Rgba8,
                            PixelType::Rgba16,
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
        let mut capture = self.capture.take();
        let roi_id = ViewportId::from_hash_of("roi manager");
        let (closed, action) = ctx.show_viewport_immediate(roi_id, builder, |ui, _| {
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
            automation::attach_capture(&mut capture, ui, roi_id);
            (ui.input(|input| input.viewport().close_requested()), action)
        });
        self.capture = capture;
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
        let mut capture = self.capture.take();
        let results_id = ViewportId::from_hash_of("results");
        let (close, save) = ctx.show_viewport_immediate(results_id, builder, |ui, _| {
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
            automation::attach_capture(&mut capture, ui, results_id);
            (ui.input(|input| input.viewport().close_requested()), save)
        });
        self.capture = capture;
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
        self.channels_tool(&ctx);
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
        automation::attach_capture(&mut self.capture, ui, ViewportId::ROOT);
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
    Contrast::for_channel(stack, channel)
}

fn lut_label(lut: Lut) -> &'static str {
    match lut {
        Lut::Gray => "Gray",
        Lut::Inverted => "Inverted",
        Lut::Fire => "Fire",
        Lut::Red => "Red",
        Lut::Green => "Green",
        Lut::Blue => "Blue",
        Lut::Cyan => "Cyan",
        Lut::Magenta => "Magenta",
        Lut::Yellow => "Yellow",
    }
}

fn interact_image_canvas(
    tool: Tool,
    image: &mut ImageWindow,
    ui: &mut Ui,
    canvas_rect: egui::Rect,
    wheel_zooms: bool,
) -> crate::canvas::CanvasOutput {
    let plane = image
        .stack
        .plane(image.channel, image.slice, image.frame)
        .expect("valid C/Z/T index");
    let allow_edit_existing = tool != Tool::Pan && tool != Tool::Zoom;
    let suppress_rect = image.selection.is_some() || image.shape_input.is_active();
    image
        .canvas
        .set_tools(tool == Tool::Rectangle, tool == Tool::Pan, wheel_zooms);
    image.canvas.set_rectangle_suppressed(suppress_rect);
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
    let shape_tool = if let Tool::Shape(shape) = tool {
        Some(shape)
    } else {
        None
    };
    let completed_shape = if let Some(shape) = shape_tool {
        image.shape_input.show(
            ui,
            output.viewport,
            output.image,
            [plane.width(), plane.height()],
            Some(shape),
            image.selection.as_ref(),
        )
    } else {
        image.shape_input.show_interactive(
            ui,
            output.viewport,
            output.image,
            [plane.width(), plane.height()],
            None,
            image.selection.as_ref(),
            allow_edit_existing,
        )
    };
    if let Some(selection) = completed_shape {
        image.roi = None;
        image.selection = Some(selection);
    }
    if image.shape_input.is_active() {
        image.canvas.cancel_rectangle_drag();
    } else if suppress_rect
        && tool == Tool::Rectangle
        && let Some(roi) =
            image
                .canvas
                .handle_rectangle_input(ui, output.image, output.viewport, plane, image.roi)
    {
        image.roi = Some(roi);
        image.selection = None;
    }
    output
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
                KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z),
                Action::ChannelsTool,
            ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use imagejrs_core::Pixel;

    fn make_multichannel_stack(channels: usize, slices: usize, frames: usize) -> Stack {
        let mut planes = Vec::with_capacity(channels * slices * frames);
        for f in 0..frames {
            for z in 0..slices {
                for c in 0..channels {
                    let val = ((c + 1) * 50 + z * 10 + f * 5) as u8;
                    planes.push(Plane::blank(4, 4, PixelType::Gray8, u16::from(val)).unwrap());
                }
            }
        }
        Stack::from_planes(
            planes,
            Axes {
                channels,
                slices,
                frames,
            },
        )
        .unwrap()
    }

    #[test]
    fn color_modes_visibility_and_channel_metadata_sync() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let stack = make_multichannel_stack(3, 1, 1);
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("multi.tif"),
                title: None,
                contrast: Contrast::for_stack(&stack),
                stack,
                roi: None,
            },
        );

        let image = desktop.active_image().unwrap();
        assert_eq!(image.color_mode, ColorMode::Grayscale);
        assert_eq!(image.channel_enabled, vec![true, true, true]);
        assert_eq!(image.lut, Lut::Gray);

        // Switching to Color synchronizes image.lut with channel_luts[channel].
        image.color_mode = ColorMode::Color;
        image.channel = 1;
        image.sync_channel_switch(0);
        image.update_display(&ctx);
        assert_eq!(image.lut, Lut::Green);

        // Switching to Grayscale forces Lut::Gray display while preserving channel_luts.
        image.color_mode = ColorMode::Grayscale;
        image.update_display(&ctx);
        assert_eq!(image.lut, Lut::Gray);
        assert_eq!(image.channel_luts[1], Lut::Green);

        // Composite mode + toggling channel_enabled handles subset and all-off cleanly.
        image.color_mode = ColorMode::Composite;
        image.channel_enabled = vec![false, true, false];
        image.update_display(&ctx);
        assert!(image.is_composite());

        image.channel_enabled = vec![false, false, false];
        image.update_display(&ctx);

        // SetLut while in Grayscale switches to Color mode.
        image.color_mode = ColorMode::Grayscale;
        desktop.perform(&ctx, Action::SetLut(Lut::Cyan));
        let image = desktop.active_image().unwrap();
        assert_eq!(image.color_mode, ColorMode::Color);
        assert_eq!(image.channel_luts[1], Lut::Cyan);
        assert_eq!(image.lut, Lut::Cyan);

        // Shortcut Ctrl+Shift+Z opens Channels Tool.
        let mut raw = egui::RawInput {
            focused: true,
            events: vec![egui::Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND.plus(Modifiers::SHIFT),
            }],
            ..Default::default()
        };
        let mut full = ctx.run_ui(raw.take(), |ui| {
            if let Some(action) = shortcuts(ui) {
                desktop.perform(ui.ctx(), action);
            }
        });
        full.textures_delta.clear();
        assert!(desktop.channels_tool_open);
    }

    #[test]
    fn split_merge_make_composite_stack_to_rgb_and_arrange_channels() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let stack = make_multichannel_stack(2, 2, 1);
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("hyper.tif"),
                title: None,
                contrast: Contrast::for_stack(&stack),
                stack,
                roi: None,
            },
        );
        let hyper_id = desktop.active.unwrap();
        desktop
            .active_image()
            .unwrap()
            .channel_luts
            .copy_from_slice(&[Lut::Red, Lut::Cyan]);
        desktop.active_image().unwrap().color_mode = ColorMode::Composite;
        desktop.active_image().unwrap().channel_enabled = vec![true, false];

        // Stack to RGB respects channel_enabled (C2 disabled -> only Red channel rendered across all slices).
        let rgb_title = desktop.stack_to_rgb(&ctx).unwrap();
        assert_eq!(rgb_title, "hyper.tif (RGB)");
        let rgb_win = desktop.active_image().unwrap();
        assert_eq!(rgb_win.stack.axes.slices, 2);
        assert_eq!(rgb_win.stack.axes.channels, 1);
        assert!(matches!(
            rgb_win.stack.plane(0, 0, 0).unwrap().sample(0, 0),
            Some(Pixel::Rgb([50, 0, 0]))
        ));
        assert!(matches!(
            rgb_win.stack.plane(0, 1, 0).unwrap().sample(0, 0),
            Some(Pixel::Rgb([60, 0, 0]))
        ));

        // Arrange Channels reorders stack and preserves LUTs/enabled flags.
        desktop.active = Some(hyper_id);
        assert_eq!(desktop.apply_arrange_channels(&ctx, "2, 1").unwrap(), 2);
        {
            let hyper = desktop.active_image().unwrap();
            assert_eq!(hyper.channel_luts, vec![Lut::Cyan, Lut::Red]);
            assert_eq!(hyper.channel_enabled, vec![false, true]);
            assert!(matches!(
                hyper.stack.plane(0, 0, 0).unwrap().sample(0, 0),
                Some(Pixel::Gray(100))
            ));
            assert!(matches!(
                hyper.stack.plane(1, 0, 0).unwrap().sample(0, 0),
                Some(Pixel::Gray(50))
            ));
        }

        // Split Channels opens C1-hyper.tif and C2-hyper.tif preserving LUTs.
        let split_titles = desktop.split_channels(&ctx).unwrap();
        assert_eq!(split_titles, vec!["C1-hyper.tif", "C2-hyper.tif"]);
        let c2_id = desktop
            .images
            .iter()
            .find(|img| img.title() == "C2-hyper.tif")
            .unwrap()
            .id;
        let c1_id = desktop
            .images
            .iter()
            .find(|img| img.title() == "C1-hyper.tif")
            .unwrap()
            .id;

        // Merge Channels (RGB, keep sources) -> RGB stack.
        let merged_rgb = desktop
            .apply_merge_channels(
                &ctx,
                [Some(c1_id), Some(c2_id), None, None, None, None, None],
                false,
                true,
            )
            .unwrap();
        assert_eq!(merged_rgb, "RGB");
        assert_eq!(
            desktop.active_image().unwrap().plane().pixel_type(),
            PixelType::Rgb8
        );
        // Make Composite converts RGB8 to 3-channel Composite.
        desktop.make_composite(&ctx).unwrap();
        let comp = desktop.active_image().unwrap();
        assert_eq!(comp.stack.axes.channels, 3);
        assert_eq!(comp.color_mode, ColorMode::Composite);
        assert_eq!(comp.channel_luts, vec![Lut::Red, Lut::Green, Lut::Blue]);

        // Merge Channels (Composite, !keep_sources) closes source windows.
        let before_count = desktop.images.len();
        let merged_comp = desktop
            .apply_merge_channels(
                &ctx,
                [Some(c1_id), Some(c2_id), None, None, None, None, None],
                true,
                false,
            )
            .unwrap();
        assert_eq!(merged_comp, "Composite");
        assert_eq!(desktop.images.len(), before_count - 1);
        assert!(
            !desktop
                .images
                .iter()
                .any(|img| img.id == c1_id || img.id == c2_id)
        );
    }

    #[test]
    fn rgb16_rgba8_rgba16_contrast_for_channel_matches_canvas() {
        let rgb16 = Stack::from_plane(
            Plane::from_samples(2, 1, Samples::Rgb16(vec![200, 500, 900, 300, 600, 1200])).unwrap(),
        );
        assert_eq!(
            contrast_for_channel(&rgb16, 0).unwrap().levels(),
            (200, 1200)
        );

        let rgba8 = Stack::from_plane(Plane::blank(2, 2, PixelType::Rgba8, 120).unwrap());
        assert_eq!(contrast_for_channel(&rgba8, 0).unwrap().levels(), (0, 255));

        let rgba16 = Stack::from_plane(
            Plane::from_samples(
                2,
                1,
                Samples::Rgba16(vec![100, 400, 800, 65535, 300, 700, 1500, 32768]),
            )
            .unwrap(),
        );
        assert_eq!(
            contrast_for_channel(&rgba16, 0).unwrap().levels(),
            (100, 1500)
        );
    }

    fn run_canvas_step(
        ctx: &Context,
        time: f64,
        tool: Tool,
        image: &mut ImageWindow,
        events: Vec<egui::Event>,
    ) {
        let canvas_rect = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let raw = egui::RawInput {
            screen_rect: Some(canvas_rect),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut full = ctx.run_ui(raw, |ui| {
            let _ = interact_image_canvas(tool, image, ui, canvas_rect, true);
        });
        full.textures_delta.clear();
    }

    fn drag_step(
        ctx: &Context,
        base_time: f64,
        tool: Tool,
        image: &mut ImageWindow,
        from: egui::Pos2,
        to: egui::Pos2,
    ) {
        run_canvas_step(
            ctx,
            base_time,
            tool,
            image,
            vec![
                egui::Event::PointerMoved(from),
                egui::Event::PointerButton {
                    pos: from,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        run_canvas_step(
            ctx,
            base_time + 0.02,
            tool,
            image,
            vec![egui::Event::PointerMoved(to)],
        );
        run_canvas_step(
            ctx,
            base_time + 0.04,
            tool,
            image,
            vec![
                egui::Event::PointerMoved(to),
                egui::Event::PointerButton {
                    pos: to,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }

    #[test]
    fn non_rect_roi_handles_edit_under_rectangle_tool_without_competing_rect() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(100, 100, PixelType::Gray8, 128).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("roi.tif"),
                title: None,
                stack: Stack::from_plane(plane),
                roi: None,
                contrast: Contrast::from_levels(0, 255),
            },
        );
        let image = desktop.active_image().unwrap();

        // Warm up canvas layout so scale == 1.0 and image rect == 0..100 x 0..100.
        run_canvas_step(&ctx, 0.0, Tool::Rectangle, image, Vec::new());

        // 1. Ellipse handle resize while Tool::Rectangle is active.
        image.set_selection(Selection::Ellipse(RectRoi {
            x0: 20,
            y0: 20,
            x1: 60,
            y1: 60,
        }));
        drag_step(
            &ctx,
            0.1,
            Tool::Rectangle,
            image,
            pos2(60.0, 60.0),
            pos2(75.0, 70.0),
        );
        assert!(image.roi.is_none());
        assert_eq!(
            image.selection,
            Some(Selection::Ellipse(RectRoi {
                x0: 20,
                y0: 20,
                x1: 76,
                y1: 71,
            }))
        );

        // 2. Pan/Zoom tools suppress editing existing non-rect handles.
        drag_step(
            &ctx,
            0.2,
            Tool::Pan,
            image,
            pos2(76.0, 71.0),
            pos2(85.0, 85.0),
        );
        assert_eq!(
            image.selection,
            Some(Selection::Ellipse(RectRoi {
                x0: 20,
                y0: 20,
                x1: 76,
                y1: 71,
            }))
        );
        image.canvas.fit();
        run_canvas_step(&ctx, 0.25, Tool::Rectangle, image, Vec::new());

        // 3. Polygon vertex drag under Tool::Rectangle.
        image.set_selection(Selection::Polygon(vec![[20, 20], [50, 20], [35, 50]]));
        drag_step(
            &ctx,
            0.3,
            Tool::Rectangle,
            image,
            pos2(50.0, 20.0),
            pos2(65.0, 25.0),
        );
        assert!(image.roi.is_none());
        assert_eq!(
            image.selection,
            Some(Selection::Polygon(vec![[20, 20], [65, 25], [35, 50]]))
        );

        // 4. Polyline vertex drag and Line midpoint move under Tool::Rectangle.
        image.set_selection(Selection::Polyline(vec![[10, 10], [40, 10], [40, 40]]));
        drag_step(
            &ctx,
            0.4,
            Tool::Rectangle,
            image,
            pos2(40.5, 10.5),
            pos2(55.5, 15.5),
        );
        assert!(image.roi.is_none());
        assert_eq!(
            image.selection,
            Some(Selection::Polyline(vec![[10, 10], [55, 15], [40, 40]]))
        );

        image.set_selection(Selection::Line([[10, 10], [50, 10]]));
        drag_step(
            &ctx,
            0.5,
            Tool::Rectangle,
            image,
            pos2(30.5, 10.5),
            pos2(30.5, 25.5),
        );
        assert!(image.roi.is_none());
        assert_eq!(image.selection, Some(Selection::Line([[10, 25], [50, 25]])));

        // 5. Clicking and dragging OUTSIDE the non-rect ROI under Tool::Rectangle draws a new RectRoi.
        drag_step(
            &ctx,
            0.6,
            Tool::Rectangle,
            image,
            pos2(5.0, 5.0),
            pos2(15.0, 15.0),
        );
        assert!(image.selection.is_none());
        assert_eq!(
            image.roi,
            Some(RectRoi {
                x0: 5,
                y0: 5,
                x1: 16,
                y1: 16,
            })
        );
    }
}
