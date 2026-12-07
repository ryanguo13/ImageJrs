use crate::canvas::{
    Canvas, CanvasGridStyle, CanvasLut, CanvasOverlayItem, Contrast, Lut, draw_canvas_overlays,
    render_composite_plane_rgb8_luts,
};
use crate::selection::{SelectionTool, Shape, ShapeInput};
use eframe::egui::{
    self, Button, Color32, Context, Key, KeyboardShortcut, Modifiers, RichText, Sense, Stroke,
    StrokeKind, Ui, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};
use imagejrs_core::{
    Axes, Calibration, FftSpectrum, IntensityCalibration, LutId, Operation, Pixel, PixelType,
    Plane, RectRoi, SampleKind, Samples, Selection, SelectionCombineOp, ShadowDirection, Stack,
    add_gaussian_noise, arrange_channels, combine_selections, convex_hull,
    create_mask_from_selection, create_selection_from_mask, delete_slice, despeckle,
    distance_map_edt, draw_arrow, draw_bitmap_text, fft_custom_filter, fft_forward, fft_inverse,
    find_edges_sobel, fit_circle, fit_ellipse_roi, fit_spline, flood_fill, gel_lane_profile,
    generate_sample, histogram_with, hyperstack_to_stack, integrate_gel_peaks, make_inverse,
    merge_channels, merge_to_rgb, open_image, orthogonal_xz_yz, paint_brush_stroke,
    read_image_sequence, read_lut, read_text_image, remove_nans, reverse_stack, rgb_to_composite,
    salt_and_pepper, shadow_filter, sharpen_3x3, skeletonize, smooth_3x3, split_channels,
    stack_statistics, swap_quadrants, ultimate_points, voronoi, wand_trace, watershed,
};
use imagejrs_document::{
    ImagejRoi, ResultsRow, export_results_csv, export_roi_csv, import_results_csv, load_session,
    overwrite_plane_tiff, overwrite_stack_tiff, read_rois, save_image_sequence, save_lut,
    save_plane_bmp, save_plane_gif, save_plane_jpeg, save_plane_png, save_plane_tiff, save_raw,
    save_session, save_stack_gif, save_stack_tiff, save_text_image, write_rois,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

#[path = "desktop_processing.rs"]
mod processing;
use processing::{
    CommandPanel, EditCommand, Plot, ProcessingCommand, ResultColumns, format_results_tsv,
};

#[path = "desktop_automation.rs"]
#[allow(dead_code)]
pub(crate) mod automation;

#[path = "desktop_state.rs"]
#[allow(dead_code)]
pub(crate) mod state;

#[path = "desktop_macro.rs"]
#[allow(dead_code)]
pub(crate) mod macro_engine;

#[path = "desktop_toolbar.rs"]
#[allow(dead_code)]
pub(crate) mod toolbar;

#[path = "desktop_menus.rs"]
#[allow(dead_code)]
pub(crate) mod menus;

#[path = "desktop_dialogs.rs"]
#[allow(dead_code)]
pub(crate) mod dialogs;

use menus::{Action, FolderKind, ImageTypeTarget, MenuViewState, OptionsKind};
use state::{
    ActiveTool, CellCounterState, CommandFinderState, DesktopOptions, ExtendedSettingsState,
    GelState, InfoWindowState, LastCommand, LogWindowState, LutChoice, MacroEditorState,
    MacroRecorderState, MemoryMonitorState, OverlayItem, OverlayState, PixelInspectorState,
    PrintSetup, RecentFiles, ShortcutsState, StackAnimationState, SyncWindowsState,
    ToolbarSlotsState,
};

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const MEASURE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::M);
const CONTRAST: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::C);
const NONE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::A);
const ADD_ROI: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::T);

type PendingGeometryEntry = (ViewportId, Option<[f32; 2]>, Option<[f32; 2]>);

pub struct Desktop {
    images: Vec<ImageWindow>,
    active: Option<ViewportId>,
    next_id: u64,
    active_tool: ActiveTool,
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
    options: DesktopOptions,
    toolbar_slots: ToolbarSlotsState,
    toolbar_popup_open: bool,
    recent_files: RecentFiles,
    print_setup: PrintSetup,
    gel_state: GelState,
    macro_recorder: MacroRecorderState,
    macro_editor: MacroEditorState,
    log_window: LogWindowState,
    sync_windows: SyncWindowsState,
    command_finder: CommandFinderState,
    pixel_inspector: PixelInspectorState,
    info_window: InfoWindowState,
    memory_monitor: MemoryMonitorState,
    shortcuts: ShortcutsState,
    cell_counter: CellCounterState,
    stack_animation: StackAnimationState,
    last_command: Option<LastCommand>,
    installed_plugins: Vec<macro_engine::InstalledPlugin>,
    last_selection: Option<Selection>,
    extended_dialog: Option<dialogs::ExtendedDialog>,
    extended_dialog_image: Option<ViewportId>,
    bc_set_range: dialogs::BcSetRangeState,
    roi_show_all: bool,
    roi_show_labels: bool,
    ortho_views: Option<(ViewportId, ViewportId, ViewportId)>,
    text_tool_pending: Option<(ViewportId, [f64; 2], String)>,
    ext_settings: ExtendedSettingsState,
    paint_last_point: Option<(ViewportId, [f64; 2])>,
    paint_undo_pushed: bool,
    arrow_drag_start: Option<(ViewportId, [f64; 2])>,
    brush_sel_active: bool,
    fg_bg_swap_hint: bool,
    pending_window_geometry: Vec<PendingGeometryEntry>,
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
    channel_luts: Vec<LutChoice>,
    channel_enabled: Vec<bool>,
    color_mode: ColorMode,
    canvas: Canvas,
    position: [f32; 2],
    undo_stack: Vec<processing::Undo>,
    redo_stack: Vec<processing::Undo>,
    dirty: bool,
    threshold: Option<(f64, f64)>,
    lut: LutChoice,
    fft_spectrum: Option<FftSpectrum>,
    overlay: OverlayState,
    intensity_calibration: Option<IntensityCalibration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NewImageFill {
    Black,
    White,
    Ramp,
    Random,
    Custom,
}

impl NewImageFill {
    fn label(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::White => "White",
            Self::Ramp => "Ramp",
            Self::Random => "Random",
            Self::Custom => "Custom Value",
        }
    }
}

struct NewImage {
    title: String,
    kind: PixelType,
    width: u32,
    height: u32,
    slices: usize,
    fill_preset: NewImageFill,
    fill: u16,
}

impl Default for NewImage {
    fn default() -> Self {
        Self {
            title: "Untitled".into(),
            kind: PixelType::Gray8,
            width: 512,
            height: 512,
            slices: 1,
            fill_preset: NewImageFill::Black,
            fill: 0,
        }
    }
}

fn default_composite_lut(channel: usize) -> LutChoice {
    LutChoice::from_canvas_lut(Lut::default_composite(channel))
}

pub(super) fn lut_choice_to_canvas(choice: &LutChoice) -> CanvasLut {
    match choice {
        LutChoice::Builtin(id) => CanvasLut::from_lut_id(*id),
        LutChoice::Custom { table, .. } => CanvasLut::custom(*table),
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
                    LutChoice::default()
                } else {
                    default_composite_lut(channel)
                });
            }
        } else {
            self.channel_luts.truncate(channels);
        }
        self.channel_enabled.resize(channels, true);
        self.lut = match self.color_mode {
            ColorMode::Grayscale => LutChoice::default(),
            ColorMode::Color | ColorMode::Composite => self
                .channel_luts
                .get(self.channel)
                .cloned()
                .unwrap_or_default(),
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
                            .map(lut_choice_to_canvas)
                            .unwrap_or_else(|| {
                                lut_choice_to_canvas(&default_composite_lut(channel))
                            });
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
                    self.canvas.update_composite_display_luts(ctx, &channels);
                }
            }
            ColorMode::Composite | ColorMode::Color => {
                let lut = self
                    .channel_luts
                    .get(self.channel)
                    .cloned()
                    .unwrap_or_default();
                let canvas_lut = lut_choice_to_canvas(&lut);
                self.lut = lut;
                let plane = self
                    .stack
                    .plane(self.channel, self.slice, self.frame)
                    .expect("valid C/Z/T index");
                self.canvas.update_display_with(
                    ctx,
                    plane,
                    self.contrast,
                    canvas_lut,
                    self.threshold,
                );
            }
            ColorMode::Grayscale => {
                self.lut = LutChoice::default();
                let plane = self
                    .stack
                    .plane(self.channel, self.slice, self.frame)
                    .expect("valid C/Z/T index");
                self.canvas.update_display_with(
                    ctx,
                    plane,
                    self.contrast,
                    CanvasLut::from_lut_id(LutId::Grays),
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

impl Desktop {
    fn app_sub_dir(name: &str) -> PathBuf {
        let base = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(std::env::temp_dir);
        base.join(name)
    }

    pub fn new(ctx: &Context, initial: Option<PathBuf>) -> Self {
        ctx.set_visuals(egui::Visuals::light());
        let plugins_dir = Self::app_sub_dir("plugins");
        let installed_plugins = macro_engine::scan_plugins_dir(&plugins_dir);
        let mut desktop = Self {
            images: Vec::new(),
            active: None,
            next_id: 0,
            active_tool: ActiveTool::Rectangle,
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
            options: DesktopOptions::default(),
            toolbar_slots: ToolbarSlotsState::default(),
            toolbar_popup_open: false,
            recent_files: RecentFiles::load_default(),
            print_setup: PrintSetup::default(),
            gel_state: GelState::default(),
            macro_recorder: MacroRecorderState::default(),
            macro_editor: MacroEditorState::default(),
            log_window: LogWindowState::default(),
            sync_windows: SyncWindowsState::default(),
            command_finder: CommandFinderState::default(),
            pixel_inspector: PixelInspectorState::default(),
            info_window: InfoWindowState::default(),
            memory_monitor: MemoryMonitorState::default(),
            shortcuts: ShortcutsState::default(),
            cell_counter: CellCounterState::default(),
            stack_animation: StackAnimationState::default(),
            last_command: None,
            installed_plugins,
            last_selection: None,
            extended_dialog: None,
            extended_dialog_image: None,
            bc_set_range: dialogs::BcSetRangeState::default(),
            roi_show_all: false,
            roi_show_labels: true,
            ortho_views: None,
            text_tool_pending: None,
            ext_settings: ExtendedSettingsState::default(),
            paint_last_point: None,
            paint_undo_pushed: false,
            arrow_drag_start: None,
            brush_sel_active: false,
            fg_bg_swap_hint: false,
            pending_window_geometry: Vec::new(),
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
        if !opened.source.as_os_str().is_empty() {
            self.recent_files.record(opened.source.clone());
            self.recent_files.save_default();
        }
        self.add_image(ctx, opened);
    }

    fn add_image(&mut self, ctx: &Context, opened: Opened) {
        let id = ViewportId::from_hash_of(("image", self.next_id));
        let stagger = (self.next_id % 8) as f32;
        self.next_id += 1;
        let mut canvas = Canvas::default();
        let first = opened.stack.plane(0, 0, 0).expect("nonempty stack");
        canvas.update_display(ctx, first, opened.contrast);
        if self.options.open_at_100 {
            let cw = first.width().clamp(285, 760) as f32;
            let ch = first.height().clamp(285, 680) as f32;
            canvas.prepare_scale(first, vec2(cw, ch));
            if canvas.scale() > 0.0 {
                canvas.zoom(1.0 / canvas.scale());
            }
        }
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
            vec![LutChoice::default()]
        } else {
            (0..channels).map(default_composite_lut).collect()
        };
        let color_mode = if channels > 1 {
            ColorMode::Grayscale
        } else {
            ColorMode::Color
        };
        let mut shape_input = ShapeInput::default();
        shape_input.set_show_point_labels(self.options.point_show_labels);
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
            shape_input,
            contrast: opened.contrast,
            canvas,
            position: [36.0 + stagger * 205.0, 148.0 + stagger * 37.0],
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
            threshold: None,
            lut: LutChoice::default(),
            fft_spectrum: None,
            overlay: OverlayState::default(),
            intensity_calibration: None,
        });
    }

    fn active_image(&mut self) -> Option<&mut ImageWindow> {
        self.images
            .iter_mut()
            .find(|image| Some(image.id) == self.active)
    }

    fn close_image(&mut self, id: ViewportId) {
        if let Some((xy, xz, yz)) = self.ortho_views
            && (xy == id || xz == id || yz == id)
        {
            self.ortho_views = None;
        }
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

    fn menu_view_state(&self) -> MenuViewState {
        let active = self.images.iter().find(|i| Some(i.id) == self.active);
        let can_save_overwrite = active.is_some_and(|w| {
            !w.source.as_os_str().is_empty()
                && w.source
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| {
                        e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff")
                    })
        });
        MenuViewState {
            has_active: active.is_some(),
            loading: self.loading.is_some(),
            is_dirty: active.is_some_and(|w| w.dirty),
            can_save_overwrite,
            can_save_session: active.is_some_and(|w| w.can_store_session()),
            can_save_png: active.is_some(),
            is_gray32: active.is_some_and(|w| matches!(w.plane().pixel_type(), PixelType::Gray32)),
            has_selection: active.is_some_and(|w| w.selection().is_some()),
            has_rect_roi: active.is_some_and(|w| w.roi.is_some()),
            has_line_or_rect_roi: active.is_some_and(|w| {
                w.roi.is_some()
                    || matches!(
                        w.selection,
                        Some(
                            Selection::Rectangle(_)
                                | Selection::Line(_)
                                | Selection::Polyline(_)
                                | Selection::Freeline(_)
                        )
                    )
            }),
            has_restorable_selection: self.last_selection.is_some(),
            can_undo: active.is_some_and(|w| !w.undo_stack.is_empty()),
            can_redo: active.is_some_and(|w| !w.redo_stack.is_empty()),
            has_clipboard: self.clipboard.is_some(),
            has_fft_spectrum: active.is_some_and(|w| w.fft_spectrum.is_some()),
            channels: active.map_or(0, |w| w.stack.axes.channels),
            slices: active.map_or(0, |w| w.stack.axes.slices),
            frames: active.map_or(0, |w| w.stack.axes.frames),
            is_rgb_or_rgba: active.is_some_and(|w| {
                matches!(
                    w.plane().pixel_type(),
                    PixelType::Rgb8 | PixelType::Rgba8 | PixelType::Rgb16 | PixelType::Rgba16
                )
            }),
            is_composite: active.is_some_and(ImageWindow::is_composite),
            overlay_visible: active.is_some_and(|w| w.overlay.visible),
            overlay_count: active.map_or(0, |w| w.overlay.items.len()),
            animating: self.stack_animation.running,
            sync_open: self.sync_windows.open,
            has_results: !self.results.is_empty(),
            has_last_command: self.last_command.is_some(),
            last_command_label: self
                .last_command
                .as_ref()
                .map_or_else(String::new, |c| c.label.clone()),
            roi_manager_count: self.roi_entries.len(),
            gel_lane_count: self.gel_state.lanes.len(),
            gel_has_profiles: !self.gel_state.last_profiles.is_empty(),
            open_image_titles: self
                .images
                .iter()
                .enumerate()
                .map(|(idx, img)| (idx, img.title(), Some(img.id) == self.active))
                .collect(),
            recent_files: self.recent_files.paths.clone(),
            installed_plugins: self.installed_plugins.clone(),
            recent_is_empty: self.recent_files.paths.is_empty(),
        }
    }

    fn record_last_command(&mut self, id: &str, label: &str) {
        self.last_command = Some(LastCommand {
            id: id.to_owned(),
            label: label.to_owned(),
        });
    }

    fn record_action_if_needed(&mut self, action: &Action) {
        if !self.macro_recorder.recording {
            return;
        }
        let line: Option<String> = match action {
            Action::Smooth => Some("run(\"Smooth\");".into()),
            Action::Sharpen => Some("run(\"Sharpen\");".into()),
            Action::FindEdges => Some("run(\"Find Edges\");".into()),
            Action::Invert => Some("run(\"Invert\");".into()),
            Action::Fill => Some("run(\"Fill\");".into()),
            Action::Clear => Some("run(\"Clear\");".into()),
            Action::ClearOutside => Some("run(\"Clear Outside\");".into()),
            Action::Measure => Some("run(\"Measure\");".into()),
            Action::Histogram => Some("run(\"Histogram\");".into()),
            Action::PlotProfile => Some("run(\"Plot Profile\");".into()),
            Action::Crop => Some("run(\"Crop\");".into()),
            Action::FlipHorizontally => Some("run(\"Flip Horizontally\");".into()),
            Action::FlipVertically => Some("run(\"Flip Vertically\");".into()),
            Action::Rotate90Right => Some("run(\"Rotate 90 Degrees Right\");".into()),
            Action::Rotate90Left => Some("run(\"Rotate 90 Degrees Left\");".into()),
            Action::Skeletonize => Some("run(\"Skeletonize\");".into()),
            Action::DistanceMap => Some("run(\"Distance Map\");".into()),
            Action::UltimatePoints => Some("run(\"Ultimate Points\");".into()),
            Action::Watershed => Some("run(\"Watershed\");".into()),
            Action::Voronoi => Some("run(\"Voronoi\");".into()),
            Action::MakeBinary => Some("run(\"Make Binary\");".into()),
            Action::Despeckle => Some("run(\"Despeckle\");".into()),
            Action::AddNoise => Some("run(\"Add Noise\");".into()),
            Action::SaltAndPepper => Some("run(\"Salt and Pepper\");".into()),
            Action::SelectAll => Some("run(\"Select All\");".into()),
            Action::SelectNone => Some("run(\"Select None\");".into()),
            Action::RestoreSelection => Some("run(\"Restore Selection\");".into()),
            Action::FftForward => Some("run(\"FFT\");".into()),
            Action::FftInverse => Some("run(\"Inverse FFT\");".into()),
            Action::FftSwapQuadrants => Some("run(\"Swap Quadrants\");".into()),
            Action::SetLut(id) => Some(format!("run(\"{}\");", id.label())),
            Action::ZoomIn => Some("run(\"In\");".into()),
            Action::ZoomOut => Some("run(\"Out\");".into()),
            Action::ZoomFit => Some("run(\"Fit to Window\");".into()),
            Action::Close => Some("close();".into()),
            Action::OpenSample(kind) => Some(format!("run(\"{}\");", kind.label())),
            Action::OverlayFlatten => Some("run(\"Flatten\");".into()),
            _ => None,
        };
        if let Some(stmt) = line {
            self.macro_recorder.record(stmt);
        }
    }

    fn perform_with_recording(&mut self, ctx: &Context, action: Action) {
        self.record_action_if_needed(&action);
        self.perform(ctx, action);
    }

    fn handle_toolbar_command(&mut self, ctx: &Context, cmd: toolbar::ToolbarCommand) {
        use toolbar::ToolbarCommand as Cmd;
        match cmd {
            Cmd::OpenSpecifyDialog => self.perform(ctx, Action::SpecifySelection),
            Cmd::ZoomIn => self.perform(ctx, Action::ZoomIn),
            Cmd::ZoomOut => self.perform(ctx, Action::ZoomOut),
            Cmd::ZoomOriginalScale => self.perform(ctx, Action::ZoomOriginal),
            Cmd::Zoom100 => self.perform(ctx, Action::Zoom100),
            Cmd::ZoomFit => self.perform(ctx, Action::ZoomFit),
            Cmd::ZoomToSelection => self.perform(ctx, Action::ZoomToSelection),
            Cmd::OpenColorsOptions => self.perform(ctx, Action::Options(OptionsKind::Colors)),
            Cmd::OpenLineWidthOptions => self.perform(ctx, Action::Options(OptionsKind::LineWidth)),
            Cmd::OpenPointOptions => self.perform(ctx, Action::Options(OptionsKind::PointTool)),
            Cmd::OpenWandOptions => self.perform(ctx, Action::Options(OptionsKind::WandTool)),
            Cmd::OpenArrowOptions => self.perform(ctx, Action::Options(OptionsKind::ArrowTool)),
            Cmd::OpenFontOptions => self.perform(ctx, Action::Options(OptionsKind::Fonts)),
            Cmd::DevNewMacro => self.perform(ctx, Action::NewMacro),
            Cmd::DevNewExtension => self.perform(ctx, Action::NewExtensionManifest),
            Cmd::DevOpenRecorder => self.perform(ctx, Action::MacroRecord),
            Cmd::DevOpenLog => self.perform(ctx, Action::OpenLogWindow),
            Cmd::DevOpenMemoryMonitor => self.perform(ctx, Action::MonitorMemory),
            Cmd::DevRunBenchmark => self.perform(ctx, Action::Benchmark),
            Cmd::DevInspectState => self.perform(ctx, Action::ShowInfo),
            Cmd::RunCustomSlot(slot) => self.run_custom_slot(ctx, slot),
            Cmd::ConfigureCustomSlot(slot) => {
                let current = self
                    .toolbar_slots
                    .custom_tools
                    .get(slot)
                    .and_then(|x| x.as_ref());
                self.extended_dialog_image = self.active;
                self.extended_dialog = Some(dialogs::ExtendedDialog::new_custom_slot_assign(
                    slot, current,
                ));
            }
            Cmd::OpenPixelInspector => self.perform(ctx, Action::PixelInspector),
            Cmd::OpenCellCounter => self.perform(ctx, Action::CellCounter),
            Cmd::OpenGridOptions => self.perform(ctx, Action::Grid),
            Cmd::RestoreStartupTools => {
                self.toolbar_slots = ToolbarSlotsState::default();
                self.active_tool = ActiveTool::Rectangle;
                self.report(Ok("Restored startup toolbar tools".into()));
            }
            Cmd::SwapFgBgColors => {
                std::mem::swap(&mut self.options.fg_color, &mut self.options.bg_color);
                self.fg_bg_swap_hint = !self.fg_bg_swap_hint;
                self.report(Ok(format!(
                    "FG={:?} BG={:?}",
                    self.options.fg_color, self.options.bg_color
                )));
            }
        }
    }

    fn run_custom_slot(&mut self, ctx: &Context, slot: usize) {
        let idx = slot.min(2);
        if let Some((name, code)) = self.toolbar_slots.custom_tools[idx].clone() {
            if code.trim().is_empty() {
                self.report(Ok(format!("Custom tool '{name}' has no macro code")));
                return;
            }
            match self.execute_macro_source(ctx, &code) {
                Ok(msg) => self.report(Ok(format!("{name}: {msg}"))),
                Err(e) => self.report(Err(format!("{name}: {e}"))),
            }
        } else {
            self.extended_dialog_image = self.active;
            self.extended_dialog = Some(dialogs::ExtendedDialog::new_custom_slot_assign(idx, None));
        }
    }

    fn open_extended_for_active(&mut self, dialog: dialogs::ExtendedDialog) {
        self.extended_dialog_image = self.active;
        self.extended_dialog = Some(dialog);
    }

    fn perform(&mut self, ctx: &Context, action: Action) {
        match action {
            // --- File ---
            Action::NewImage => self.new_image = Some(NewImage::default()),
            Action::NewHyperstack => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_hyperstack())
            }
            Action::NewTextWindow | Action::NewMacro | Action::OpenScriptEditor => {
                self.macro_editor.open = true;
                self.macro_editor.is_extension = false;
                if self.macro_editor.title.trim().is_empty() {
                    self.macro_editor.title = "Macro.ijm".into();
                }
            }
            Action::NewExtensionManifest => {
                self.macro_editor.open = true;
                self.macro_editor.is_extension = true;
                self.macro_editor.title = "extension.json".into();
                if self.macro_editor.code.trim().is_empty() {
                    self.macro_editor.code = macro_engine::EXAMPLES
                        .first()
                        .map_or_else(String::new, |(_, body)| (*body).to_owned());
                }
            }
            Action::NewTable => {
                self.results_open = true;
            }
            Action::NewFromClipboard => match paste_plane_from_system_clipboard() {
                Ok(plane) => {
                    let contrast = Contrast::for_plane(&plane);
                    self.add_image(
                        ctx,
                        Opened {
                            source: PathBuf::new(),
                            title: Some("Clipboard".into()),
                            stack: Stack::from_plane(plane),
                            roi: None,
                            contrast,
                        },
                    );
                }
                Err(err) => {
                    if let Some(plane) = self.clipboard.clone() {
                        let contrast = Contrast::for_plane(&plane);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("Clipboard".into()),
                                stack: Stack::from_plane(plane),
                                roi: None,
                                contrast,
                            },
                        );
                    } else {
                        self.report(Err(err));
                    }
                }
            },
            Action::Open | Action::ImportSession => {
                if self.loading.is_some() {
                    return;
                }
                let session = matches!(action, Action::ImportSession);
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
            Action::OpenNext => {
                self.open_next_image(ctx);
            }
            Action::OpenSample(kind) => {
                let (sample_title, stack) = generate_sample(kind);
                let contrast = Contrast::for_stack(&stack);
                self.add_image(
                    ctx,
                    Opened {
                        source: PathBuf::new(),
                        title: Some(sample_title),
                        stack,
                        roi: None,
                        contrast,
                    },
                );
            }
            Action::OpenRecent(path) => {
                let is_session = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                self.load(ctx, path, is_session);
            }
            Action::ClearRecent => {
                self.recent_files.clear();
                self.recent_files.save_default();
                self.report(Ok("Cleared recent files".into()));
            }
            Action::ImportSequence => {
                let mut picker = rfd::FileDialog::new().set_title("Open Image Sequence Folder");
                if let Some(dir) = &self.directory {
                    picker = picker.set_directory(dir);
                }
                if let Some(dir) = picker.pick_folder() {
                    match std::fs::read_dir(&dir) {
                        Ok(entries) => {
                            let mut paths: Vec<PathBuf> = entries
                                .flatten()
                                .map(|e| e.path())
                                .filter(|p| {
                                    p.is_file()
                                        && p.extension().and_then(|s| s.to_str()).is_some_and(
                                            |ext| {
                                                matches!(
                                                    ext.to_ascii_lowercase().as_str(),
                                                    "tif"
                                                        | "tiff"
                                                        | "png"
                                                        | "jpg"
                                                        | "jpeg"
                                                        | "bmp"
                                                        | "gif"
                                                )
                                            },
                                        )
                                })
                                .collect();
                            paths.sort();
                            match read_image_sequence(&paths) {
                                Ok(stack) => {
                                    let contrast = Contrast::for_stack(&stack);
                                    let name = filename(&dir);
                                    self.directory = Some(dir);
                                    self.add_image(
                                        ctx,
                                        Opened {
                                            source: PathBuf::new(),
                                            title: Some(name),
                                            stack,
                                            roi: None,
                                            contrast,
                                        },
                                    );
                                }
                                Err(e) => self.report(Err(e.to_string())),
                            }
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Action::ImportRaw => {
                let path = self.chooser("Import Raw").pick_file();
                self.open_extended_for_active(dialogs::ExtendedDialog::new_import_raw(path));
            }
            Action::ImportTextImage => {
                if let Some(path) = self
                    .chooser("Import Text Image")
                    .add_filter("Text image", &["txt", "tsv", "csv"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|s| read_text_image(&s).map_err(|e| e.to_string()))
                    {
                        Ok(plane) => {
                            let contrast = Contrast::for_plane(&plane);
                            self.recent_files.record(path.clone());
                            self.recent_files.save_default();
                            self.add_image(
                                ctx,
                                Opened {
                                    source: path,
                                    title: None,
                                    stack: Stack::from_plane(plane),
                                    roi: None,
                                    contrast,
                                },
                            );
                        }
                        Err(e) => self.report(Err(e)),
                    }
                }
            }
            Action::ImportResults => {
                if let Some(path) = self
                    .chooser("Import Results CSV")
                    .add_filter("CSV", &["csv"])
                    .pick_file()
                {
                    match import_results_csv(&path) {
                        Ok(rows) => {
                            let n = rows.len();
                            self.results = rows;
                            self.results_open = true;
                            self.report(Ok(format!("Imported {n} results")));
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Action::ImportLut | Action::LoadLut => {
                if let Some(path) = self
                    .chooser("Open LUT")
                    .add_filter("LUT", &["lut"])
                    .pick_file()
                {
                    match std::fs::read(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| read_lut(&bytes).map_err(|e| e.to_string()))
                    {
                        Ok(table) => {
                            let name = filename(&path);
                            if let Some(image) = self.active_image() {
                                let choice = LutChoice::Custom {
                                    name: name.clone(),
                                    table,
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
                                self.report(Ok(format!("Loaded LUT {name}")));
                            }
                        }
                        Err(e) => self.report(Err(e)),
                    }
                }
            }
            Action::ShowFolder(kind) => {
                let target = match kind {
                    FolderKind::Image => self
                        .images
                        .iter()
                        .find(|i| Some(i.id) == self.active)
                        .and_then(|i| i.source.parent().map(Path::to_path_buf))
                        .or_else(|| self.directory.clone())
                        .unwrap_or_else(std::env::temp_dir),
                    FolderKind::ImageJrs => Self::app_sub_dir(""),
                    FolderKind::Plugins => Self::app_sub_dir("plugins"),
                    FolderKind::Macros => Self::app_sub_dir("macros"),
                    FolderKind::Luts => Self::app_sub_dir("luts"),
                    FolderKind::Temp => std::env::temp_dir(),
                };
                let _ = std::fs::create_dir_all(&target);
                self.report(open_folder_in_os(&target));
            }
            Action::Close => {
                if let Some(id) = self.active {
                    self.request_close(ctx, id);
                }
            }
            Action::CloseAll => {
                let ids: Vec<ViewportId> = self.images.iter().map(|i| i.id).collect();
                for id in ids {
                    self.request_close(ctx, id);
                }
            }
            Action::Save => {
                self.save_active_overwrite_or_prompt();
            }
            Action::SaveTiff => {
                let is_stack = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .is_some_and(|i| i.stack.planes().len() > 1);
                if is_stack {
                    self.perform(ctx, Action::SaveStackTiff);
                } else {
                    self.perform(ctx, Action::SavePlaneTiff);
                }
            }
            Action::SavePlaneTiff
            | Action::SaveStackTiff
            | Action::SavePng
            | Action::SaveBmp
            | Action::SaveGif
            | Action::SaveAnimatedGif
            | Action::SaveTextImage
            | Action::SaveRawData
            | Action::SaveLut
            | Action::SaveMeasurements
            | Action::SaveSelection
            | Action::SaveSession
            | Action::SaveRoiCsv => {
                self.save_as_action(action);
            }
            Action::SaveImageSequence => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Save Image Sequence Folder")
                    .pick_folder()
                {
                    let prefix = format!("{}_", win.title().replace([' ', '.'], "_"));
                    match save_image_sequence(&dir, &prefix, "tif", &win.stack) {
                        Ok(paths) => self.report(Ok(format!("Saved {} files", paths.len()))),
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Action::SaveJpeg => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_save_jpeg())
            }
            Action::Revert => {
                let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active) else {
                    return;
                };
                let src = self.images[idx].source.clone();
                if src.as_os_str().is_empty() || !src.is_file() {
                    self.report(Err(
                        "Active image has no source file on disk to revert".into()
                    ));
                    return;
                }
                match open_image(&src) {
                    Ok(stack) => {
                        self.replace_active_stack(
                            ctx,
                            stack,
                            &format!("Reverted {}", filename(&src)),
                        );
                        if let Some(w) = self.active_image() {
                            w.dirty = false;
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::PageSetup => {
                let setup = self.print_setup.clone();
                self.open_extended_for_active(dialogs::ExtendedDialog::new_page_setup(setup));
            }
            Action::Print => {
                let title = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or_else(|| "ImageJRS".into(), ImageWindow::title);
                let setup = self.print_setup.clone();
                self.open_extended_for_active(dialogs::ExtendedDialog::new_print_dialog(
                    setup, title,
                ));
            }
            Action::Quit => self.request_close(ctx, ViewportId::ROOT),

            // --- Edit ---
            Action::Undo => self.edit(ctx, EditCommand::Undo),
            Action::Redo => self.edit(ctx, EditCommand::Redo),
            Action::Cut => self.edit(ctx, EditCommand::Cut),
            Action::Copy => self.edit(ctx, EditCommand::Copy),
            Action::CopyToSystem => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                let plane = win
                    .selection()
                    .and_then(|s| s.bounds())
                    .and_then(|roi| win.plane().process(Operation::Crop(roi), None).ok())
                    .unwrap_or_else(|| win.plane().clone());
                let res = copy_plane_to_system_clipboard(&plane, win.contrast, &win.lut);
                self.report(res.map(|()| "Copied image to system clipboard".into()));
            }
            Action::Paste => self.edit(ctx, EditCommand::Paste),
            Action::PasteControl => {
                let mode = self.options.paste_mode;
                self.open_extended_for_active(dialogs::ExtendedDialog::new_paste_control(mode));
            }
            Action::Clear => self.edit(ctx, EditCommand::Clear),
            Action::ClearOutside => self.edit(ctx, EditCommand::ClearOutside),
            Action::Fill => self.edit(ctx, EditCommand::Fill),
            Action::Draw => self.edit(ctx, EditCommand::Draw),
            Action::Invert => {
                self.record_last_command("edit.invert", "Invert");
                self.edit(ctx, EditCommand::Invert);
            }
            Action::SelectAll => {
                if let Some(image) = self.active_image() {
                    let (w, h) = (image.plane().width(), image.plane().height());
                    if w > 0 && h > 0 {
                        image.set_selection(Selection::Rectangle(RectRoi {
                            x0: 0,
                            y0: 0,
                            x1: w,
                            y1: h,
                        }));
                    }
                }
            }
            Action::SelectNone => {
                let prev = self.active_image().and_then(|image| {
                    let prev = image.selection();
                    image.roi = None;
                    image.selection = None;
                    prev
                });
                if let Some(prev) = prev {
                    self.last_selection = Some(prev);
                }
            }
            Action::RestoreSelection => {
                let Some(prev) = self.last_selection.clone() else {
                    self.report(Err("No previous selection to restore".into()));
                    return;
                };
                if let Some(image) = self.active_image() {
                    image.set_selection(prev);
                }
            }
            Action::FitSpline => self.transform_selection(|s, _, _| fit_spline(s)),
            Action::FitCircle => self.transform_selection(fit_circle),
            Action::FitEllipse => self.transform_selection(fit_ellipse_roi),
            Action::ConvexHull => self.transform_selection(|s, _, _| convex_hull(s)),
            Action::MakeInverse => self.transform_selection(make_inverse),
            Action::CreateMask => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                let (w, h) = (win.plane().width(), win.plane().height());
                let Some(sel) = win.selection() else {
                    self.report(Err("Selection required for Create Mask".into()));
                    return;
                };
                match create_mask_from_selection(&sel, w, h) {
                    Ok(mask) => {
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("Mask".into()),
                                stack: Stack::from_plane(mask),
                                roi: None,
                                contrast: Contrast::from_levels(0, 255),
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::CreateSelection => {
                let Some(image) = self.active_image() else {
                    return;
                };
                let (lo, hi) = image.threshold.unwrap_or((128.0, f64::MAX));
                if let Some(sel) = create_selection_from_mask(image.plane(), lo, hi) {
                    image.set_selection(sel);
                } else {
                    self.report(Err("No pixels within mask/threshold range".into()));
                }
            }
            Action::MakeBand => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_make_band())
            }
            Action::EnlargeSelection => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_enlarge_roi())
            }
            Action::RotateSelection => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_rotate_roi())
            }
            Action::ScaleSelection => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_scale_roi())
            }
            Action::SpecifySelection => {
                let (w, h) = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or((512, 512), |i| (i.plane().width(), i.plane().height()));
                self.open_extended_for_active(dialogs::ExtendedDialog::new_specify_roi(w, h));
            }
            Action::AddToManager => self.add_roi(),
            Action::SelectionProperties => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                if let Some(sel) = win.selection() {
                    self.info_window.title = format!("Selection: {}", win.title());
                    self.info_window.text = format!(
                        "Selection: {sel:?}\nBounds: {:?}\nLength: {:?}\nAngle: {:?}",
                        sel.bounds(),
                        processing::line_length(&sel, win.stack.calibration.as_ref()),
                        selection_angle_degrees(&sel),
                    );
                    self.info_window.open = true;
                } else {
                    self.report(Err("No active selection".into()));
                }
            }
            Action::Options(kind) => {
                if kind == OptionsKind::Reset {
                    self.options = DesktopOptions::default();
                    self.report(Ok("Reset desktop options to defaults".into()));
                } else {
                    let opts = self.options.clone();
                    self.open_extended_for_active(dialogs::ExtendedDialog::new_options_dialog(
                        dialogs::OptionsTab::from(kind),
                        opts,
                    ));
                }
            }

            // --- Image ---
            Action::ConvertType(target) => {
                self.convert_image_type(ctx, target);
            }
            Action::BrightnessContrast => self.contrast_open = self.active.is_some(),
            Action::WindowLevel => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) {
                    let (lo, hi) = win.contrast.levels();
                    let cap = contrast_max_limit(win.plane());
                    self.open_extended_for_active(dialogs::ExtendedDialog::new_window_level(
                        lo, hi, cap,
                    ));
                }
            }
            Action::ColorBalance => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) {
                    let (lo, hi) = win.contrast.levels();
                    let cap = contrast_max_limit(win.plane());
                    self.open_extended_for_active(dialogs::ExtendedDialog::new_color_balance(
                        lo, hi, cap,
                    ));
                }
            }
            Action::Threshold => self.processing(ctx, ProcessingCommand::Threshold),
            Action::ColorThreshold => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_color_threshold())
            }
            Action::ImageSize | Action::Scale => {
                let (w, h) = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or((512, 512), |i| (i.plane().width(), i.plane().height()));
                self.open_extended_for_active(dialogs::ExtendedDialog::new_scale(w, h));
            }
            Action::CanvasSize => {
                let (w, h) = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or((512, 512), |i| (i.plane().width(), i.plane().height()));
                self.open_extended_for_active(dialogs::ExtendedDialog::new_canvas_size(w, h));
            }
            Action::ShowInfo | Action::ImageJrsProperties | Action::InspectTiffTags => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) {
                    self.info_window.title = format!("Info: {}", win.title());
                    self.info_window.text = format_image_info(win);
                    self.info_window.open = true;
                } else if matches!(action, Action::ImageJrsProperties) {
                    self.info_window.title = "ImageJRS Properties".into();
                    self.info_window.text = format!(
                        "ImageJRS {}\nOpen images: {}\nUndo cap: {} steps / {} MiB\nPaste mode: {:?}\nLUT count: {}",
                        env!("CARGO_PKG_VERSION"),
                        self.images.len(),
                        self.options.undo_max_steps,
                        self.options.undo_max_mib,
                        self.options.paste_mode,
                        LutId::ALL.len(),
                    );
                    self.info_window.open = true;
                }
            }
            Action::ImageProperties => self.open_scale(),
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
            Action::ChannelsTool | Action::HyperstackChannels => self.channels_tool_open = true,
            Action::SplitChannels => {
                let _ = self.split_channels(ctx);
            }
            Action::MergeChannels => self.open_merge_channels(),
            Action::MakeComposite => {
                let _ = self.make_composite(ctx);
            }
            Action::StackToRgb => {
                let _ = self.stack_to_rgb(ctx);
            }
            Action::ArrangeChannels => self.open_arrange_channels(),
            Action::ShowLut => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) {
                    let table = win.lut.table();
                    let values: Vec<f64> = table
                        .iter()
                        .map(|[r, g, b]| (f64::from(*r) + f64::from(*g) + f64::from(*b)) / 3.0)
                        .collect();
                    self.plot = Some(Plot::simple(
                        "LUT Intensity",
                        values,
                        0.0,
                        1.0,
                        format!("Index ({})", win.lut.label()),
                        "Mean RGB",
                    ));
                }
            }
            Action::EditLut => {
                let id = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .and_then(|i| match i.lut {
                        LutChoice::Builtin(id) => Some(id),
                        LutChoice::Custom { .. } => None,
                    })
                    .unwrap_or(LutId::Grays);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_edit_lut(id));
            }
            Action::AddSlice => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_add_slice())
            }
            Action::DeleteSlice => {
                let Some(image) = self.active_image() else {
                    return;
                };
                if image.stack.axes.slices <= 1 {
                    self.report(Err("Cannot delete the only slice".into()));
                    return;
                }
                match delete_slice(&image.stack, image.slice) {
                    Ok(out) => self.replace_active_stack(ctx, out, "Deleted slice"),
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::NextSlice | Action::PreviousSlice => {
                let forward = matches!(action, Action::NextSlice);
                if let Some(image) = self.active_image()
                    && image.step_slice(forward)
                {
                    update_texture(ctx, image);
                }
                self.sync_other_windows_from_active(ctx);
            }
            Action::SetSlice => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) {
                    self.open_extended_for_active(dialogs::ExtendedDialog::new_set_slice(
                        win.channel + 1,
                        win.slice + 1,
                        win.frame + 1,
                    ));
                }
            }
            Action::ImagesToStack => {
                let compatibles: Vec<(ViewportId, Stack)> = if let Some(first) = self.images.first()
                {
                    let w = first.plane().width();
                    let h = first.plane().height();
                    let pt = first.plane().pixel_type();
                    self.images
                        .iter()
                        .filter(|i| {
                            i.plane().width() == w
                                && i.plane().height() == h
                                && i.plane().pixel_type() == pt
                        })
                        .map(|i| (i.id, processing::clone_stack(&i.stack)))
                        .collect()
                } else {
                    Vec::new()
                };
                if compatibles.len() < 2 {
                    self.report(Err(
                        "Need at least two open images with matching size and type".into(),
                    ));
                    return;
                }
                let refs: Vec<&Stack> = compatibles.iter().map(|(_, s)| s).collect();
                match imagejrs_core::concatenate_stacks(&refs) {
                    Ok(stack) => {
                        let contrast = Contrast::for_stack(&stack);
                        for (id, _) in compatibles {
                            self.close_image(id);
                            ctx.send_viewport_cmd_to(id, ViewportCommand::Close);
                        }
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("Stack".into()),
                                stack,
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::StackToImages => {
                let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active) else {
                    return;
                };
                if self.images[idx].stack.planes().len() <= 1 {
                    self.report(Err("Stack to Images requires more than one plane".into()));
                    return;
                }
                let win_id = self.images[idx].id;
                let base_title = self.images[idx].title();
                let cal = self.images[idx].stack.calibration.clone();
                let planes = self.images[idx].stack.planes().to_vec();
                self.close_image(win_id);
                ctx.send_viewport_cmd_to(win_id, ViewportCommand::Close);
                for (i, plane) in planes.into_iter().enumerate() {
                    let mut st = Stack::from_plane(plane);
                    st.calibration = cal.clone();
                    let contrast = Contrast::for_stack(&st);
                    self.add_image(
                        ctx,
                        Opened {
                            source: PathBuf::new(),
                            title: Some(format!("{base_title}-{:04}", i + 1)),
                            stack: st,
                            roi: None,
                            contrast,
                        },
                    );
                }
            }
            Action::MakeMontage => {
                let total = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or(1, |i| i.stack.planes().len());
                self.open_extended_for_active(dialogs::ExtendedDialog::new_make_montage(total));
            }
            Action::Reslice => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_reslice())
            }
            Action::OrthogonalViews => self.toggle_orthogonal_views(ctx),
            Action::ZProject => self.open_z_project(),
            Action::PlotZProfile => self.show_z_axis_profile_plot(),
            Action::MakeSubstack => {
                let slices = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or(1, |i| i.stack.axes.slices);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_make_substack(slices));
            }
            Action::SliceRemover => {
                let slices = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or(1, |i| i.stack.axes.slices);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_slice_remover(slices));
            }
            Action::Concatenate => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_concatenate())
            }
            Action::CombineStacks => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_combine())
            }
            Action::ReverseStack | Action::FlipZ => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match reverse_stack(&image.stack) {
                    Ok(out) => self.replace_active_stack(ctx, out, "Reversed stack"),
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::LabelStack => {
                let max_steps = self.options.undo_max_steps.max(1);
                let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
                let fg = self.options.fg_color;
                let scale = self.options.font_scale.max(1);
                let Some(image) = self.active_image() else {
                    return;
                };
                let mut changes = Vec::new();
                let planes = image.stack.planes();
                for (i, p) in planes.iter().enumerate() {
                    let mut copy = p.clone();
                    draw_bitmap_text(&mut copy, 6, 6, &format!("{}", i + 1), scale, fg);
                    changes.push((i, copy));
                }
                image.replace_planes_capped(changes, false, max_steps, max_bytes);
                update_texture(ctx, image);
                self.report(Ok("Labeled stack slices".into()));
            }
            Action::StackStatistics => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) {
                    match stack_statistics(&win.stack) {
                        Ok(m) => {
                            let text = format!(
                                "Stack Statistics ({}):\nVoxels: {}\nMean: {:.4}\nStdDev: {:.4}\nMin: {:.4}\nMax: {:.4}",
                                win.title(),
                                m.count,
                                m.mean,
                                m.std_dev,
                                m.min,
                                m.max
                            );
                            self.info_window.title = format!("Stack Stats: {}", win.title());
                            self.info_window.text = text.clone();
                            self.info_window.open = true;
                            self.log_window.push(text);
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Action::StartAnimation => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active)
                    && win.stack.axes.slices.max(win.stack.axes.frames) > 1
                {
                    self.stack_animation.running = true;
                    self.stack_animation.last_tick_secs = ctx.input(|i| i.time);
                    ctx.request_repaint();
                }
            }
            Action::StopAnimation => {
                self.stack_animation.running = false;
            }
            Action::AnimationOptions => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_animation_options(
                    self.stack_animation.fps,
                    self.stack_animation.oscillate,
                ));
            }
            Action::StackToHyperstack => {
                let total = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or(1, |i| i.stack.planes().len());
                self.open_extended_for_active(dialogs::ExtendedDialog::new_stack_to_hyperstack(
                    total,
                ));
            }
            Action::HyperstackToStack => {
                let Some(image) = self.active_image() else {
                    return;
                };
                match hyperstack_to_stack(&image.stack) {
                    Ok(out) => self.replace_active_stack(ctx, out, "Converted Hyperstack to Stack"),
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::ReduceDimensionality => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_reduce_dim())
            }
            Action::ReorderHyperstack => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_reorder_hyperstack())
            }
            Action::Crop => self.edit(ctx, EditCommand::Crop),
            Action::Duplicate => self.edit(ctx, EditCommand::Duplicate),
            Action::Rename => {
                let title = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or_else(|| "Untitled".into(), ImageWindow::title);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_rename(title));
            }
            Action::FlipHorizontally => self.edit(ctx, EditCommand::FlipHorizontal),
            Action::FlipVertically => self.edit(ctx, EditCommand::FlipVertical),
            Action::Rotate90Right => self.edit(ctx, EditCommand::RotateRight),
            Action::Rotate90Left => self.edit(ctx, EditCommand::RotateLeft),
            Action::RotateArbitrary => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_rotate_arbitrary())
            }
            Action::Translate => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_translate())
            }
            Action::Bin => self.open_extended_for_active(dialogs::ExtendedDialog::new_bin()),
            Action::ZoomIn
            | Action::ZoomOut
            | Action::ZoomFit
            | Action::Zoom100
            | Action::ZoomOriginal => {
                if let Some(image) = self.active_image() {
                    match action {
                        Action::ZoomFit => image.canvas.fit(),
                        Action::ZoomIn => image.canvas.zoom(1.5),
                        Action::ZoomOut => image.canvas.zoom(1.0 / 1.5),
                        Action::Zoom100 | Action::ZoomOriginal => {
                            let s = image.canvas.scale();
                            if s > 0.0 {
                                image.canvas.zoom(1.0 / s);
                            }
                        }
                        _ => {}
                    }
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::ZoomToSelection => {
                if let Some(image) = self.active_image()
                    && let Some(b) = image.selection().and_then(|s| s.bounds())
                {
                    let rw = b.width().max(1) as f32;
                    let rh = b.height().max(1) as f32;
                    let factor = ((image.plane().width() as f32 / rw)
                        .min(image.plane().height() as f32 / rh))
                    .clamp(0.5, 32.0);
                    image.canvas.fit();
                    image.canvas.zoom(factor);
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::ZoomSet => {
                if let Some(image) = self.active_image() {
                    let s = image.canvas.scale();
                    if s > 0.0 {
                        image.canvas.zoom(2.0 / s.max(0.01));
                    } else {
                        image.canvas.zoom(2.0);
                    }
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::ZoomMaximize => {
                if let Some(image) = self.active_image() {
                    ctx.send_viewport_cmd_to(image.id, ViewportCommand::Maximized(true));
                    image.canvas.fit();
                }
            }
            Action::OverlayAddSelection => {
                let stroke = self.options.selection_color;
                let width = self.options.line_width.max(1);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_overlay_add_selection(
                    stroke, width,
                ));
            }
            Action::OverlayAddImage => {
                if let Some(src_plane) = self
                    .clipboard
                    .clone()
                    .or_else(|| self.images.get(1).map(|w| w.plane().clone()))
                {
                    if let Some(image) = self.active_image() {
                        image.overlay.push(OverlayItem::ImageOverlay {
                            plane: src_plane,
                            origin: [0, 0],
                            opacity: 0.65,
                        });
                        image.overlay.visible = true;
                        ctx.request_repaint_of(image.id);
                        self.report(Ok("Added image to Overlay".into()));
                    }
                } else {
                    self.report(Err(
                        "Copy an image or open a second window for Image Overlay".into(),
                    ));
                }
            }
            Action::OverlayToggleVisible => {
                if let Some(image) = self.active_image() {
                    image.overlay.visible = !image.overlay.visible;
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::OverlayFromRoiManager => {
                let entries = self.roi_entries.clone();
                let color = self.options.selection_color;
                let lw = self.options.line_width.max(1);
                if let Some(image) = self.active_image() {
                    for entry in entries {
                        image.overlay.push(OverlayItem::Roi {
                            selection: entry.selection,
                            stroke: color,
                            width: lw,
                            fill: None,
                            label: Some(entry.name),
                        });
                    }
                    image.overlay.visible = true;
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::OverlayToRoiManager => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                for item in &win.overlay.items {
                    if let OverlayItem::Roi {
                        selection, label, ..
                    } = item
                    {
                        let n = self.roi_entries.len() + 1;
                        self.roi_entries.push(ImagejRoi {
                            name: label.clone().unwrap_or_else(|| format!("Overlay {n}")),
                            selection: selection.clone(),
                            position: [
                                (win.channel + 1) as u32,
                                (win.slice + 1) as u32,
                                (win.frame + 1) as u32,
                            ],
                        });
                    }
                }
                self.roi_manager_open = true;
            }
            Action::OverlayRemove => {
                if let Some(image) = self.active_image() {
                    image.overlay.clear();
                    ctx.request_repaint_of(image.id);
                }
            }
            Action::OverlayFlatten => {
                self.record_last_command("image.overlay.flatten", "Flatten");
                self.flatten_active_overlay(ctx);
            }
            Action::OverlayLabels | Action::OverlayOptions => {
                let (show, color) = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or((false, self.options.selection_color), |i| {
                        (i.overlay.show_labels, self.options.selection_color)
                    });
                self.open_extended_for_active(dialogs::ExtendedDialog::new_overlay_labels(
                    show, color,
                ));
            }
            Action::SetLut(id) => {
                if let Some(image) = self.active_image() {
                    let choice = LutChoice::Builtin(id);
                    image.sync_channel_metadata();
                    if let Some(slot) = image.channel_luts.get_mut(image.channel) {
                        *slot = choice.clone();
                    }
                    if image.color_mode == ColorMode::Grayscale {
                        image.color_mode = ColorMode::Color;
                    }
                    image.lut = choice;
                    update_texture(ctx, image);
                }
            }

            // --- Process ---
            Action::Smooth => {
                self.record_last_command("process.smooth", "Smooth");
                let _ = self.apply_plane_filter(ctx, false, false, false, smooth_3x3);
            }
            Action::Sharpen => {
                self.record_last_command("process.sharpen", "Sharpen");
                let _ = self.apply_plane_filter(ctx, false, false, false, sharpen_3x3);
            }
            Action::FindEdges => {
                self.record_last_command("process.find_edges", "Find Edges");
                let _ = self.apply_plane_filter(ctx, false, false, false, find_edges_sobel);
            }
            Action::FindMaxima => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_find_maxima())
            }
            Action::EnhanceContrast => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_enhance_contrast())
            }
            Action::AddNoise => {
                self.record_last_command("process.noise.add", "Add Noise");
                let _ = self.apply_plane_filter(ctx, false, false, false, |p, sel| {
                    add_gaussian_noise(p, 25.0, 42, sel)
                });
            }
            Action::AddSpecifiedNoise => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_specified_noise())
            }
            Action::SaltAndPepper => {
                self.record_last_command("process.noise.salt_pepper", "Salt and Pepper");
                let _ = self.apply_plane_filter(ctx, false, false, false, |p, sel| {
                    salt_and_pepper(p, 0.05, 42, sel)
                });
            }
            Action::Despeckle => {
                self.record_last_command("process.noise.despeckle", "Despeckle");
                let _ = self.apply_plane_filter(ctx, false, false, false, despeckle);
            }
            Action::RemoveOutliers => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_remove_outliers(false));
            }
            Action::RemoveNans => {
                self.record_last_command("process.noise.remove_nans", "Remove NaNs");
                let _ =
                    self.apply_plane_filter(ctx, false, false, false, |p, _| remove_nans(p, 2.0));
            }
            Action::Shadow(dir) => {
                self.record_last_command("process.shadows", "Shadow");
                let _ = self.apply_plane_filter(ctx, false, false, false, |p, sel| {
                    shadow_filter(p, dir, sel)
                });
            }
            Action::ShadowsDemo => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                let dirs = [
                    ShadowDirection::North,
                    ShadowDirection::Northeast,
                    ShadowDirection::East,
                    ShadowDirection::Southeast,
                    ShadowDirection::South,
                    ShadowDirection::Southwest,
                    ShadowDirection::West,
                    ShadowDirection::Northwest,
                ];
                let mut planes = Vec::with_capacity(dirs.len());
                for d in dirs {
                    match shadow_filter(win.plane(), d, None) {
                        Ok(p) => planes.push(p),
                        Err(e) => {
                            self.report(Err(e.to_string()));
                            return;
                        }
                    }
                }
                if let Ok(stack) = Stack::from_planes(
                    planes,
                    Axes {
                        channels: 1,
                        slices: dirs.len(),
                        frames: 1,
                    },
                ) {
                    let contrast = Contrast::for_stack(&stack);
                    self.add_image(
                        ctx,
                        Opened {
                            source: PathBuf::new(),
                            title: Some(format!("{} Shadows Demo", win.title())),
                            stack,
                            roi: None,
                            contrast,
                        },
                    );
                }
            }
            Action::MakeBinary => {
                self.record_last_command("process.binary.make_binary", "Make Binary");
                if let Ok((low, high)) =
                    self.compute_auto_threshold(ctx, imagejrs_core::AutoThresholdMethod::Otsu)
                {
                    let _ = self.apply_operation(
                        ctx,
                        Operation::Mask { low, high },
                        false,
                        true,
                        false,
                        false,
                    );
                }
            }
            Action::ConvertToMask => self.processing(ctx, ProcessingCommand::Mask),
            Action::Erode => {
                self.record_last_command("process.binary.erode", "Erode");
                self.apply_binary_repeated(ctx, Operation::Erode);
            }
            Action::Dilate => {
                self.record_last_command("process.binary.dilate", "Dilate");
                self.apply_binary_repeated(ctx, Operation::Dilate);
            }
            Action::BinaryOpen => {
                self.record_last_command("process.binary.open", "Open");
                self.processing(ctx, ProcessingCommand::Open);
            }
            Action::BinaryClose => {
                self.record_last_command("process.binary.close", "Close");
                self.processing(ctx, ProcessingCommand::Close);
            }
            Action::FillHoles => {
                self.record_last_command("process.binary.fill_holes", "Fill Holes");
                self.processing(ctx, ProcessingCommand::FillHoles);
            }
            Action::Outline => {
                self.record_last_command("process.binary.outline", "Outline");
                self.processing(ctx, ProcessingCommand::Outline);
            }
            Action::Skeletonize => {
                self.record_last_command("process.binary.skeletonize", "Skeletonize");
                let _ = self.apply_plane_filter(ctx, false, true, true, |p, _| skeletonize(p));
            }
            Action::DistanceMap => {
                self.record_last_command("process.binary.distance_map", "Distance Map");
                let _ = self.apply_plane_filter(ctx, false, true, true, |p, _| distance_map_edt(p));
            }
            Action::UltimatePoints => {
                self.record_last_command("process.binary.ultimate_points", "Ultimate Points");
                let _ = self.apply_plane_filter(ctx, false, true, true, |p, _| ultimate_points(p));
            }
            Action::Watershed => {
                self.record_last_command("process.binary.watershed", "Watershed");
                let _ = self.apply_plane_filter(ctx, false, true, true, |p, _| watershed(p));
            }
            Action::Voronoi => {
                self.record_last_command("process.binary.voronoi", "Voronoi");
                let _ = self.apply_plane_filter(ctx, false, true, true, |p, _| voronoi(p));
            }
            Action::MathAdd => self.processing(ctx, ProcessingCommand::Add),
            Action::MathSubtract => self.processing(ctx, ProcessingCommand::Subtract),
            Action::MathMultiply => self.processing(ctx, ProcessingCommand::Multiply),
            Action::MathDivide => self.processing(ctx, ProcessingCommand::Divide),
            Action::MathAnd => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::And),
            ),
            Action::MathOr => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::Or),
            ),
            Action::MathXor => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::Xor),
            ),
            Action::MathMin => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::Min),
            ),
            Action::MathMax => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::Max),
            ),
            Action::MathGamma => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::Gamma),
            ),
            Action::MathSet => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_math_unary_value(dialogs::MathUnaryParamKind::Set),
            ),
            Action::MathNanBackground => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_math_unary_value(
                    dialogs::MathUnaryParamKind::NanBackground,
                ))
            }
            Action::MathLog => {
                self.record_last_command("process.math.log", "Log");
                let _ = self.apply_plane_filter(ctx, false, false, false, |p, sel| {
                    imagejrs_core::apply_math_unary(p, imagejrs_core::MathUnary::Log, sel)
                });
            }
            Action::MathExp => {
                self.record_last_command("process.math.exp", "Exp");
                let _ = self.apply_plane_filter(ctx, false, true, false, |p, sel| {
                    imagejrs_core::apply_math_unary(p, imagejrs_core::MathUnary::Exp, sel)
                });
            }
            Action::MathSquare => {
                self.record_last_command("process.math.square", "Square");
                let _ = self.apply_plane_filter(ctx, false, true, false, |p, sel| {
                    imagejrs_core::apply_math_unary(p, imagejrs_core::MathUnary::Square, sel)
                });
            }
            Action::MathSqrt => {
                self.record_last_command("process.math.sqrt", "Square Root");
                let _ = self.apply_plane_filter(ctx, false, true, false, |p, sel| {
                    imagejrs_core::apply_math_unary(p, imagejrs_core::MathUnary::Sqrt, sel)
                });
            }
            Action::MathReciprocal => {
                self.record_last_command("process.math.reciprocal", "Reciprocal");
                let _ = self.apply_plane_filter(ctx, false, true, false, |p, sel| {
                    imagejrs_core::apply_math_unary(p, imagejrs_core::MathUnary::Reciprocal, sel)
                });
            }
            Action::MathAbs => {
                self.record_last_command("process.math.abs", "Abs");
                let _ = self.apply_plane_filter(ctx, false, true, false, |p, sel| {
                    imagejrs_core::apply_math_unary(p, imagejrs_core::MathUnary::Abs, sel)
                });
            }
            Action::MathMacro => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_math_macro())
            }
            Action::FftForward => {
                self.record_last_command("process.fft.fft", "FFT");
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                match fft_forward(win.plane()) {
                    Ok((power, spec)) => {
                        let title = format!("FFT of {}", win.title());
                        let contrast = Contrast::for_plane(&power);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(title),
                                stack: Stack::from_plane(power),
                                roi: None,
                                contrast,
                            },
                        );
                        if let Some(fft_win) = self.images.last_mut() {
                            fft_win.fft_spectrum = Some(spec);
                        }
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::FftInverse => {
                self.record_last_command("process.fft.inverse", "Inverse FFT");
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                let Some(spec) = win.fft_spectrum.as_ref() else {
                    self.report(Err("Active window is not an FFT spectrum".into()));
                    return;
                };
                let mask = win.selection().and_then(|sel| {
                    create_mask_from_selection(&sel, win.plane().width(), win.plane().height()).ok()
                });
                match fft_inverse(spec, mask.as_ref()) {
                    Ok(inv) => {
                        let contrast = Contrast::for_plane(&inv);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(format!("Inverse {}", win.title())),
                                stack: Stack::from_plane(inv),
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::FftBandpass => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_fft_bandpass())
            }
            Action::FftCustomFilter => {
                if self.images.len() < 2 {
                    self.report(Err(
                        "Custom Filter requires an image and a second filter image window".into(),
                    ));
                    return;
                }
                let active_idx = self
                    .images
                    .iter()
                    .position(|i| Some(i.id) == self.active)
                    .unwrap_or(0);
                let filter_idx = if active_idx == 0 { 1 } else { 0 };
                match fft_custom_filter(
                    self.images[active_idx].plane(),
                    self.images[filter_idx].plane(),
                ) {
                    Ok(plane) => {
                        let contrast = Contrast::for_plane(&plane);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("Custom Filtered".into()),
                                stack: Stack::from_plane(plane),
                                roi: None,
                                contrast,
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::FftFdMath => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_fd_math())
            }
            Action::FftSwapQuadrants => {
                self.record_last_command("process.fft.swap_quadrants", "Swap Quadrants");
                let _ = self.apply_plane_filter(ctx, false, false, true, |p, _| swap_quadrants(p));
            }
            Action::Convolve => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_convolve())
            }
            Action::GaussianBlur => self.processing(ctx, ProcessingCommand::Gaussian),
            Action::MedianFilter => self.processing(ctx, ProcessingCommand::Median),
            Action::MeanFilter => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_mean_min_max_var(dialogs::RankFilterKind::Mean),
            ),
            Action::MinFilter => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_mean_min_max_var(dialogs::RankFilterKind::Minimum),
            ),
            Action::MaxFilter => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_mean_min_max_var(dialogs::RankFilterKind::Maximum),
            ),
            Action::VarianceFilter => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_mean_min_max_var(dialogs::RankFilterKind::Variance),
            ),
            Action::UnsharpMask => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_unsharp_mask())
            }
            Action::TopHat => self.open_extended_for_active(dialogs::ExtendedDialog::new_top_hat()),
            Action::KuwaharaFilter => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_kuwahara())
            }
            Action::BatchConvert => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_batch_workflow(dialogs::BatchMode::Convert),
            ),
            Action::BatchMeasure => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_batch_workflow(dialogs::BatchMode::Measure),
            ),
            Action::BatchMacro => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_batch_workflow(dialogs::BatchMode::Macro),
            ),
            Action::ImageCalculator => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_image_calculator())
            }
            Action::SubtractBackground => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_subtract_background())
            }
            Action::RepeatCommand => {
                if let Some(last) = self.last_command.clone()
                    && let Some(cmd_action) = command_id_to_action(&last.id)
                {
                    self.perform(ctx, cmd_action);
                }
            }

            // --- Analyze ---
            Action::Measure => {
                self.record_last_command("analyze.measure", "Measure");
                self.measure();
            }
            Action::AnalyzeParticles => self.processing(ctx, ProcessingCommand::Particles),
            Action::Summarize => self.summarize_results(),
            Action::Distribution => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_distribution())
            }
            Action::LabelMeasurement => {
                let max_steps = self.options.undo_max_steps.max(1);
                let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
                let fg = self.options.fg_color;
                let scale = self.options.font_scale.max(1);
                let row_idx = self.results.len();
                let Some(image) = self.active_image() else {
                    return;
                };
                if let Some(b) = image.selection().and_then(|s| s.bounds()) {
                    let label = format!("{}", row_idx + 1);
                    let mut p = image.plane().clone();
                    let cx = (b.x0 + b.x1) / 2;
                    let cy = (b.y0 + b.y1) / 2;
                    draw_bitmap_text(&mut p, cx, cy, &label, scale, fg);
                    image.replace_planes_capped(
                        vec![(image.current(), p)],
                        false,
                        max_steps,
                        max_bytes,
                    );
                    update_texture(ctx, image);
                }
            }
            Action::ClearResults => {
                self.results.clear();
                self.selected = None;
                self.report(Ok("Cleared Results table".into()));
            }
            Action::SetMeasurements => {
                self.command_image = None;
                self.command_panel = Some(CommandPanel::Measurements);
            }
            Action::SetScale => self.open_scale(),
            Action::Calibrate => {
                let cal = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .and_then(|i| i.intensity_calibration.clone())
                    .unwrap_or_else(|| self.ext_settings.calibration.clone());
                self.open_extended_for_active(dialogs::ExtendedDialog::new_calibrate(&cal));
            }
            Action::Histogram => self.plot(false),
            Action::PlotProfile => self.plot(true),
            Action::SurfacePlot => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_surface_plot())
            }
            Action::GelSelectFirstLane => {
                self.gel_state.lanes.clear();
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active)
                    && let Some(b) = win.selection().and_then(|s| s.bounds())
                {
                    self.gel_state.lanes.push(b);
                    self.report(Ok("Selected Gel Lane 1".into()));
                } else {
                    self.report(Err("Draw a rectangle around Lane 1 first".into()));
                }
            }
            Action::GelSelectNextLane => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active)
                    && let Some(b) = win.selection().and_then(|s| s.bounds())
                {
                    self.gel_state.lanes.push(b);
                    self.report(Ok(format!(
                        "Selected Gel Lane {}",
                        self.gel_state.lanes.len()
                    )));
                }
            }
            Action::GelPlotLanes | Action::GelReplotLanes => {
                let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                    return;
                };
                if self.gel_state.lanes.is_empty() {
                    self.report(Err("Select at least one gel lane first".into()));
                    return;
                }
                let profs: Vec<Vec<f64>> = self
                    .gel_state
                    .lanes
                    .iter()
                    .map(|&r| gel_lane_profile(win.plane(), r))
                    .collect();
                match imagejrs_core::render_gel_lanes_plot(&profs) {
                    Ok(plot_plane) => {
                        self.gel_state.last_profiles = profs;
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some("Gel Lanes Plot".into()),
                                stack: Stack::from_plane(plot_plane),
                                roi: None,
                                contrast: Contrast::from_levels(0, 255),
                            },
                        );
                    }
                    Err(e) => self.report(Err(e.to_string())),
                }
            }
            Action::GelLabelPeaks => {
                if self.gel_state.last_profiles.is_empty() {
                    self.report(Err("Plot gel lanes before labeling peaks".into()));
                    return;
                }
                let peaks = integrate_gel_peaks(&self.gel_state.last_profiles);
                self.gel_state.peaks = peaks.clone();
                for p in &peaks {
                    self.log_window.push(format!(
                        "Gel Peak Lane {}: Area={:.2}, Percent={:.2}%",
                        p.lane + 1,
                        p.area,
                        p.percent
                    ));
                }
                self.log_window.open = true;
                self.report(Ok(format!("Integrated {} gel peaks", peaks.len())));
            }
            Action::GelResetLanes => {
                self.gel_state = GelState::default();
                self.report(Ok("Reset gel lanes".into()));
            }
            Action::RoiManager | Action::WindowRoiManager => self.roi_manager_open = true,
            Action::ScaleBar => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_scale_bar())
            }
            Action::CalibrationBar => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_calibration_bar())
            }
            Action::SynchronizeWindows => self.sync_windows.open = true,
            Action::Grid => self.open_extended_for_active(dialogs::ExtendedDialog::new_grid()),

            // --- Plugins ---
            Action::MacroRun => {
                if let Some(path) = self
                    .chooser("Run Macro")
                    .add_filter("Macro", &["ijm", "txt"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(src) => {
                            let res = self.execute_macro_source(ctx, &src);
                            self.report(res);
                        }
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Action::MacroEdit => {
                if let Some(path) = self
                    .chooser("Edit Macro / Extension")
                    .add_filter("Scripts", &["ijm", "txt", "json"])
                    .pick_file()
                    && let Ok(src) = std::fs::read_to_string(&path)
                {
                    self.macro_editor.title = filename(&path);
                    self.macro_editor.code = src;
                    self.macro_editor.is_extension = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                    self.macro_editor.open = true;
                } else {
                    self.macro_editor.open = true;
                }
            }
            Action::MacroRecord | Action::WindowMacroRecorder => {
                self.macro_recorder.open = true;
                if matches!(action, Action::MacroRecord) {
                    self.macro_recorder.recording = true;
                }
            }
            Action::MacroStartup => {
                let startup = Self::app_sub_dir("macros").join("StartupMacros.ijm");
                if startup.is_file()
                    && let Ok(src) = std::fs::read_to_string(&startup)
                {
                    let res = self.execute_macro_source(ctx, &src);
                    self.report(res);
                } else {
                    self.macro_editor.title = "StartupMacros.ijm".into();
                    self.macro_editor.open = true;
                }
            }
            Action::MacroInstall | Action::InstallPlugin => {
                if let Some(path) = self
                    .chooser("Install Macro / Extension")
                    .add_filter("Plugins / Macros", &["ijm", "txt", "json"])
                    .pick_file()
                {
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Plugin")
                        .to_owned();
                    let is_extension = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                    self.installed_plugins.push(macro_engine::InstalledPlugin {
                        name: name.clone(),
                        path,
                        is_extension,
                    });
                    self.report(Ok(format!("Installed plugin '{name}'")));
                }
            }
            Action::ListShortcuts | Action::KeyboardShortcuts => self.shortcuts.open = true,
            Action::AddShortcut => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_shortcut_add(false));
            }
            Action::RemoveShortcut => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_shortcut_add(true));
            }
            Action::FindCommands => self.command_finder.open = true,
            Action::MonitorMemory => {
                self.memory_monitor.open = true;
                self.memory_monitor.push_sample(self.total_memory_mib());
            }
            Action::ClearUndoHistory => {
                for img in &mut self.images {
                    img.clear_history();
                }
                self.report(Ok("Cleared undo history".into()));
            }
            Action::Benchmark => {
                let start = std::time::Instant::now();
                let mut plane = Plane::blank(512, 512, PixelType::Gray8, 128).unwrap();
                if let Ok(p) = smooth_3x3(&plane, None) {
                    plane = p;
                }
                let _ = histogram_with(&plane, None, 256, None);
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                let msg = format!("ImageJRS Benchmark (512x512 Smooth+Hist): {ms:.2} ms");
                self.log_window.push(msg.clone());
                self.log_window.open = true;
                self.report(Ok(msg));
            }
            Action::ResetAll => {
                self.options = DesktopOptions::default();
                self.toolbar_slots = ToolbarSlotsState::default();
                self.active_tool = ActiveTool::Rectangle;
                self.shortcuts.custom_bindings.clear();
                self.report(Ok("Reset all settings to defaults".into()));
            }
            Action::CompileAndRun => {
                if !self.macro_editor.code.trim().is_empty() {
                    let code = self.macro_editor.code.clone();
                    let res = self.execute_macro_source(ctx, &code);
                    self.report(res);
                } else {
                    self.macro_editor.open = true;
                }
            }
            Action::Project3D => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_project_3d())
            }
            Action::RunRoiExtension => {
                if self.macro_editor.is_extension && !self.macro_editor.code.trim().is_empty() {
                    let json = self.macro_editor.code.clone();
                    self.run_extension_json(ctx, &json);
                } else if let Some(path) = self
                    .chooser("Run Extension Manifest")
                    .add_filter("Extension JSON", &["json"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(json) => self.run_extension_json(ctx, &json),
                        Err(e) => self.report(Err(e.to_string())),
                    }
                }
            }
            Action::CellCounter => self.cell_counter.open = true,
            Action::Colocalization => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_colocalization())
            }
            Action::RunExample(idx) => {
                if let Some(&(name, body)) = macro_engine::EXAMPLES.get(idx) {
                    self.macro_editor.title = name.to_owned();
                    self.macro_editor.code = (*body).to_owned();
                    self.macro_editor.is_extension = body.trim_start().starts_with('{');
                    self.macro_editor.open = true;
                }
            }
            Action::LogFilter => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_log_dog_filter(false))
            }
            Action::DogFilter => {
                self.open_extended_for_active(dialogs::ExtendedDialog::new_log_dog_filter(true))
            }
            Action::BilateralFilter => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_bilateral_clahe_diffusion(
                    dialogs::EdgeFilterKind::Bilateral,
                ),
            ),
            Action::ClaheFilter => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_bilateral_clahe_diffusion(
                    dialogs::EdgeFilterKind::Clahe,
                ),
            ),
            Action::AnisotropicDiffusion => self.open_extended_for_active(
                dialogs::ExtendedDialog::new_bilateral_clahe_diffusion(
                    dialogs::EdgeFilterKind::AnisotropicDiffusion,
                ),
            ),
            Action::RunAutomationScript => {
                if let Some(path) = self
                    .chooser("Run Automation Script")
                    .add_filter("Automation script", &["txt"])
                    .pick_file()
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    let mut count = 0usize;
                    for line in text
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    {
                        match self.run_automation(ctx, line) {
                            Ok(_) => count += 1,
                            Err(e) => {
                                self.report(Err(format!("Line '{line}': {e}")));
                                return;
                            }
                        }
                    }
                    self.report(Ok(format!("Executed {count} automation commands")));
                }
            }
            Action::OpenLogWindow | Action::WindowLog => self.log_window.open = true,
            Action::ZCodeStack => {
                let slices = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or(1, |i| i.stack.axes.slices);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_depth_color_code(
                    slices, false,
                ));
            }
            Action::TemporalColorCode => {
                let frames = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map_or(1, |i| i.stack.axes.frames);
                self.open_extended_for_active(dialogs::ExtendedDialog::new_depth_color_code(
                    frames, true,
                ));
            }
            Action::PixelInspector => self.pixel_inspector.open = true,
            Action::RgbHistogram => {
                if let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active)
                    && let Ok(hist) =
                        histogram_with(win.plane(), win.selection().as_ref(), 256, None)
                {
                    self.plot = Some(Plot::simple(
                        "RGB / Intensity Histogram",
                        hist.counts.into_iter().map(|c| c as f64).collect(),
                        hist.min,
                        hist.bin_size,
                        "Intensity".into(),
                        "Count",
                    ));
                }
            }
            Action::RunInstalledPlugin(plugin) => match std::fs::read_to_string(&plugin.path) {
                Ok(content) => {
                    if plugin.is_extension {
                        self.run_extension_json(ctx, &content);
                    } else {
                        let res = self.execute_macro_source(ctx, &content);
                        self.report(res);
                    }
                }
                Err(e) => self.report(Err(e.to_string())),
            },

            // --- Window ---
            Action::WindowShowAll => {
                for img in &self.images {
                    ctx.send_viewport_cmd_to(img.id, ViewportCommand::Focus);
                }
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            }
            Action::WindowMainWindow => {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            }
            Action::WindowPutBehind => {
                if self.images.len() > 1
                    && let Some(idx) = self.images.iter().position(|i| Some(i.id) == self.active)
                {
                    let next_idx = (idx + 1) % self.images.len();
                    let next_id = self.images[next_idx].id;
                    self.active = Some(next_id);
                    ctx.send_viewport_cmd_to(next_id, ViewportCommand::Focus);
                }
            }
            Action::WindowCascade => {
                let positions = macro_engine::cascade_window_positions(
                    self.images.len(),
                    [36.0, 148.0],
                    [960.0, 720.0],
                );
                for (img, pos) in self.images.iter_mut().zip(positions) {
                    img.position = pos;
                    self.pending_window_geometry.push((img.id, Some(pos), None));
                }
            }
            Action::WindowTile => {
                let rects = macro_engine::tile_window_rects(
                    self.images.len(),
                    [24.0, 148.0],
                    [960.0, 720.0],
                );
                for (img, (pos, size)) in self.images.iter_mut().zip(rects) {
                    img.position = pos;
                    self.pending_window_geometry
                        .push((img.id, Some(pos), Some(size)));
                }
            }
            Action::WindowResults => self.results_open = true,
            Action::ActivateWindow(idx) => {
                if let Some(img) = self.images.get(idx) {
                    let id = img.id;
                    self.active = Some(id);
                    ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
                }
            }

            // --- Help ---
            Action::About => self.about_open = true,
        }
    }

    fn open_next_image(&mut self, ctx: &Context) {
        let cur = self
            .images
            .iter()
            .find(|i| Some(i.id) == self.active)
            .map(|i| i.source.clone())
            .filter(|p| !p.as_os_str().is_empty());
        let Some(dir) = cur
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| self.directory.clone())
        else {
            self.report(Err("No source folder for Open Next".into()));
            return;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension().and_then(|s| s.to_str()).is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "tif" | "tiff" | "png" | "jpg" | "jpeg" | "bmp" | "gif"
                        )
                    })
            })
            .collect();
        files.sort();
        if files.is_empty() {
            return;
        }
        let next = cur
            .and_then(|c| files.iter().position(|f| f == &c))
            .map(|idx| (idx + 1) % files.len())
            .unwrap_or(0);
        self.load(ctx, files[next].clone(), false);
    }

    fn save_active_overwrite_or_prompt(&mut self) {
        let can_overwrite = self
            .images
            .iter()
            .find(|i| Some(i.id) == self.active)
            .is_some_and(|w| {
                !w.source.as_os_str().is_empty()
                    && w.source
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff")
                        })
            });
        if can_overwrite {
            let Some(win) = self.active_image() else {
                return;
            };
            let res = if win.stack.planes().len() > 1 {
                overwrite_stack_tiff(&win.source, &win.stack)
            } else {
                overwrite_plane_tiff(&win.source, win.plane(), win.stack.calibration.as_ref())
            };
            let msg = format!("Saved {}", filename(&win.source));
            if res.is_ok() {
                win.dirty = false;
            }
            self.report(res.map(|()| msg).map_err(|e| e.to_string()));
        } else {
            self.save_as_action(Action::SavePlaneTiff);
        }
    }

    fn save_as_action(&mut self, action: Action) {
        let chooser = match action {
            Action::SaveSession => self
                .chooser("Save Session")
                .add_filter("ImageJRS session", &["json"])
                .set_file_name("session.json"),
            Action::SavePlaneTiff => self
                .chooser("Save as TIFF")
                .add_filter("TIFF", &["tif"])
                .set_file_name("Image.tif"),
            Action::SaveStackTiff => self
                .chooser("Save Stack as TIFF")
                .add_filter("TIFF", &["tif", "tiff"])
                .set_file_name("Stack.tif"),
            Action::SavePng => self
                .chooser("Save as PNG")
                .add_filter("PNG", &["png"])
                .set_file_name("Image.png"),
            Action::SaveBmp => self
                .chooser("Save as BMP")
                .add_filter("BMP", &["bmp"])
                .set_file_name("Image.bmp"),
            Action::SaveGif => self
                .chooser("Save as GIF")
                .add_filter("GIF", &["gif"])
                .set_file_name("Image.gif"),
            Action::SaveAnimatedGif => self
                .chooser("Save Stack as Animated GIF")
                .add_filter("GIF", &["gif"])
                .set_file_name("Animation.gif"),
            Action::SaveTextImage => self
                .chooser("Save as Text Image")
                .add_filter("Text image", &["txt"])
                .set_file_name("Image.txt"),
            Action::SaveRawData => self
                .chooser("Save as Raw Data")
                .add_filter("Raw data", &["raw", "bin"])
                .set_file_name("Image.raw"),
            Action::SaveLut => self
                .chooser("Save LUT")
                .add_filter("LUT", &["lut"])
                .set_file_name("Custom.lut"),
            Action::SaveMeasurements => self
                .chooser("Save Measurements CSV")
                .add_filter("CSV", &["csv"])
                .set_file_name("Results.csv"),
            Action::SaveSelection => self
                .chooser("Save Selection")
                .add_filter("ROI Archive", &["zip"])
                .add_filter("Single ROI", &["roi"])
                .set_file_name("Selection.roi"),
            _ => self
                .chooser("Export ROI CSV")
                .add_filter("CSV", &["csv"])
                .set_file_name("measurement.csv"),
        };

        if matches!(action, Action::SaveMeasurements) {
            let Some(path) = chooser.save_file() else {
                return;
            };
            self.report(
                export_results_csv(&path, &self.results)
                    .map(|()| format!("Saved {}", filename(&path)))
                    .map_err(|e| e.to_string()),
            );
            return;
        }
        if matches!(action, Action::SaveSelection) {
            let active_sel = self
                .images
                .iter()
                .find(|i| Some(i.id) == self.active)
                .and_then(|i| {
                    i.selection().map(|selection| ImagejRoi {
                        name: format!("{} ROI", i.title()),
                        selection,
                        position: [
                            (i.channel + 1) as u32,
                            (i.slice + 1) as u32,
                            (i.frame + 1) as u32,
                        ],
                    })
                });
            let entries: Vec<ImagejRoi> = if !self.roi_entries.is_empty() {
                self.roi_entries.clone()
            } else if let Some(roi) = active_sel {
                vec![roi]
            } else {
                self.report(Err("No selection to save".into()));
                return;
            };
            let Some(path) = chooser.save_file() else {
                return;
            };
            self.report(
                write_rois(&path, &entries)
                    .map(|()| format!("Saved {}", filename(&path)))
                    .map_err(|e| e.to_string()),
            );
            return;
        }

        let anim_fps = self.stack_animation.fps.round().clamp(1.0, 60.0) as u16;
        let Some(image) = self.active_image() else {
            return;
        };
        if matches!(action, Action::SaveRoiCsv) && image.roi.is_none() {
            return;
        }
        if matches!(action, Action::SaveSession | Action::SaveRoiCsv) && !image.can_store_session()
        {
            return;
        }
        let Some(path) = chooser.save_file() else {
            return;
        };
        let protected = if image.source.as_os_str().is_empty() {
            Vec::new()
        } else {
            vec![image.source.clone()]
        };
        let src_opt = (!image.source.as_os_str().is_empty()).then_some(image.source.as_path());
        let result = match action {
            Action::SaveSession => {
                let (black, white) = image.contrast.levels();
                save_session(&path, &image.source, image.plane(), image.roi, black, white)
            }
            Action::SavePlaneTiff => save_plane_tiff(
                &path,
                src_opt,
                image.plane(),
                image.stack.calibration.as_ref(),
            ),
            Action::SaveStackTiff => save_stack_tiff(&path, &image.stack, &protected),
            Action::SavePng => save_plane_png(&path, src_opt, image.plane()),
            Action::SaveBmp => save_plane_bmp(&path, src_opt, image.plane()),
            Action::SaveGif => save_plane_gif(&path, src_opt, image.plane()),
            Action::SaveAnimatedGif => save_stack_gif(&path, &image.stack, anim_fps, &protected),
            Action::SaveTextImage => save_text_image(&path, src_opt, image.plane()),
            Action::SaveRawData => save_raw(&path, &image.stack, &protected),
            Action::SaveLut => save_lut(&path, &image.lut.table()),
            Action::SaveRoiCsv => {
                export_roi_csv(&path, &image.source, image.plane(), image.roi.unwrap())
            }
            _ => return,
        };
        if result.is_ok()
            && matches!(
                action,
                Action::SaveStackTiff
                    | Action::SavePlaneTiff
                    | Action::SavePng
                    | Action::SaveBmp
                    | Action::SaveGif
            )
            && (matches!(action, Action::SaveStackTiff) || image.stack.planes().len() == 1)
        {
            image.dirty = false;
        }
        self.report(
            result
                .map(|()| format!("Saved {}", filename(&path)))
                .map_err(|error| error.to_string()),
        );
    }

    fn transform_selection(&mut self, f: impl Fn(&Selection, u32, u32) -> Option<Selection>) {
        let Some(image) = self.active_image() else {
            return;
        };
        let Some(sel) = image.selection() else {
            self.report(Err("Active selection required".into()));
            return;
        };
        let (w, h) = (image.plane().width(), image.plane().height());
        if let Some(next) = f(&sel, w, h) {
            image.set_selection(next);
        } else {
            self.report(Err("Could not transform selection".into()));
        }
    }

    fn toggle_orthogonal_views(&mut self, ctx: &Context) {
        if let Some((xy_id, xz_id, yz_id)) = self.ortho_views.take() {
            self.close_image(xz_id);
            self.close_image(yz_id);
            ctx.send_viewport_cmd_to(xz_id, ViewportCommand::Close);
            ctx.send_viewport_cmd_to(yz_id, ViewportCommand::Close);
            self.active = Some(xy_id);
            return;
        }
        let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
            return;
        };
        if win.stack.axes.slices <= 1 {
            self.report(Err(
                "Orthogonal Views requires a stack with multiple slices".into(),
            ));
            return;
        }
        let xy_id = win.id;
        let x = win.plane().width() / 2;
        let y = win.plane().height() / 2;
        match orthogonal_xz_yz(&win.stack, x, y) {
            Ok((xz, yz)) => {
                let title = win.title();
                let c1 = Contrast::for_plane(&xz);
                let c2 = Contrast::for_plane(&yz);
                self.add_image(
                    ctx,
                    Opened {
                        source: PathBuf::new(),
                        title: Some(format!("XZ ({title})")),
                        stack: Stack::from_plane(xz),
                        roi: None,
                        contrast: c1,
                    },
                );
                let xz_id = self.images.last().unwrap().id;
                self.add_image(
                    ctx,
                    Opened {
                        source: PathBuf::new(),
                        title: Some(format!("YZ ({title})")),
                        stack: Stack::from_plane(yz),
                        roi: None,
                        contrast: c2,
                    },
                );
                let yz_id = self.images.last().unwrap().id;
                self.active = Some(xy_id);
                self.ortho_views = Some((xy_id, xz_id, yz_id));
            }
            Err(e) => self.report(Err(e.to_string())),
        }
    }

    fn refresh_orthogonal_views_at(&mut self, ctx: &Context, x: u32, y: u32) {
        let Some((xy_id, xz_id, yz_id)) = self.ortho_views else {
            return;
        };
        let Some(xy) = self.images.iter().find(|i| i.id == xy_id) else {
            self.ortho_views = None;
            return;
        };
        let Ok((xz, yz)) = orthogonal_xz_yz(&xy.stack, x, y) else {
            return;
        };
        if let Some(xz_win) = self.images.iter_mut().find(|i| i.id == xz_id) {
            xz_win.stack = Stack::from_plane(xz);
            update_texture(ctx, xz_win);
        }
        if let Some(yz_win) = self.images.iter_mut().find(|i| i.id == yz_id) {
            yz_win.stack = Stack::from_plane(yz);
            update_texture(ctx, yz_win);
        }
    }

    fn sync_other_windows_from_active(&mut self, ctx: &Context) {
        if !self.sync_windows.open {
            return;
        }
        let Some(src) = self.images.iter().find(|i| Some(i.id) == self.active) else {
            return;
        };
        let src_title = src.title();
        if !self
            .sync_windows
            .synced_titles
            .iter()
            .any(|t| t == &src_title)
        {
            return;
        }
        let (c, z, t) = (src.channel, src.slice, src.frame);
        let src_id = src.id;
        for win in &mut self.images {
            if win.id == src_id {
                continue;
            }
            let title = win.title();
            if !self
                .sync_windows
                .synced_titles
                .iter()
                .any(|st| st == &title)
            {
                continue;
            }
            if self.sync_windows.sync_slice {
                win.channel = c.min(win.stack.axes.channels.saturating_sub(1));
                win.slice = z.min(win.stack.axes.slices.saturating_sub(1));
                win.frame = t.min(win.stack.axes.frames.saturating_sub(1));
                update_texture(ctx, win);
            }
        }
    }

    fn tick_stack_animation(&mut self, ctx: &Context) {
        if !self.stack_animation.running {
            return;
        }
        let now = ctx.input(|i| i.time);
        let interval = 1.0 / self.stack_animation.fps.clamp(0.1, 120.0);
        if now - self.stack_animation.last_tick_secs >= interval {
            self.stack_animation.last_tick_secs = now;
            let osc = self.stack_animation.oscillate;
            let mut forward = self.stack_animation.forward;
            if let Some(win) = self.active_image() {
                if win.stack.axes.slices > 1 {
                    let max_idx = win.stack.axes.slices - 1;
                    if forward {
                        if win.slice >= max_idx {
                            if osc {
                                forward = false;
                                win.slice = win.slice.saturating_sub(1);
                            } else {
                                win.slice = 0;
                            }
                        } else {
                            win.slice += 1;
                        }
                    } else if win.slice == 0 {
                        forward = true;
                        win.slice = 1.min(max_idx);
                    } else {
                        win.slice -= 1;
                    }
                    update_texture(ctx, win);
                } else if win.stack.axes.frames > 1 {
                    win.frame = (win.frame + 1) % win.stack.axes.frames;
                    update_texture(ctx, win);
                } else {
                    self.stack_animation.running = false;
                }
            } else {
                self.stack_animation.running = false;
            }
            self.stack_animation.forward = forward;
        }
        if self.stack_animation.running {
            ctx.request_repaint_after(Duration::from_millis(
                (interval * 1000.0).clamp(15.0, 500.0) as u64,
            ));
        }
    }

    fn total_memory_mib(&self) -> f64 {
        let mut bytes = 0usize;
        for img in &self.images {
            for p in img.stack.planes() {
                bytes = bytes.saturating_add(plane_byte_size(p));
            }
        }
        bytes as f64 / (1024.0 * 1024.0)
    }

    fn undo_memory_mib(&self) -> f64 {
        // Approximate undo/redo buffer footprint based on plane count * active frame bytes
        let mut bytes = 0usize;
        for img in &self.images {
            let pbytes = plane_byte_size(img.plane());
            bytes = bytes.saturating_add((img.undo_stack.len() + img.redo_stack.len()) * pbytes);
        }
        bytes as f64 / (1024.0 * 1024.0)
    }

    fn run_extension_json(&mut self, ctx: &Context, json: &str) {
        let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
            self.report(Err("Open an image before running an extension".into()));
            return;
        };
        let sel = win.selection();
        match macro_engine::run_extension_manifest_on_plane(json, win.plane(), sel.as_ref()) {
            Ok(out) => {
                self.macro_editor.last_output = out.clone();
                self.log_window.push(out.clone());
                self.log_window.open = true;
                self.report(Ok(out));
                ctx.request_repaint();
            }
            Err(e) => {
                self.macro_editor.last_output = e.clone();
                self.report(Err(e));
            }
        }
    }

    pub(super) fn execute_macro_source(
        &mut self,
        ctx: &Context,
        src: &str,
    ) -> Result<String, String> {
        let stmts = macro_engine::parse_macro(src)?;
        let mut vars = BTreeMap::new();
        let mut prints = Vec::new();
        let actions = macro_engine::expand_macro_to_actions(&stmts, &mut vars, &mut prints)?;
        for line in &prints {
            self.log_window.push(line.clone());
        }
        if !prints.is_empty() {
            self.log_window.open = true;
        }
        let count = actions.len();
        for stmt in actions {
            match stmt {
                macro_engine::MacroStmt::Open(path) => {
                    let p = PathBuf::from(&path);
                    let stack = open_image(&p).map_err(|e| e.to_string())?;
                    let contrast = Contrast::for_stack(&stack);
                    self.add_image(
                        ctx,
                        Opened {
                            source: p,
                            title: None,
                            stack,
                            roi: None,
                            contrast,
                        },
                    );
                }
                macro_engine::MacroStmt::SaveAs { format, path } => {
                    if path.trim().is_empty() {
                        continue;
                    }
                    let dest = PathBuf::from(path.trim());
                    let fmt = format.trim().to_ascii_lowercase();
                    let Some(win) = self.images.iter().find(|i| Some(i.id) == self.active) else {
                        return Err("No active image for saveAs".into());
                    };
                    let res = match fmt.as_str() {
                        "tiff" | "tif" => save_plane_tiff(
                            &dest,
                            None,
                            win.plane(),
                            win.stack.calibration.as_ref(),
                        ),
                        "stack" => save_stack_tiff(&dest, &win.stack, &[]),
                        "png" => save_plane_png(&dest, None, win.plane()),
                        "jpeg" | "jpg" => save_plane_jpeg(&dest, None, win.plane(), 85),
                        "bmp" => save_plane_bmp(&dest, None, win.plane()),
                        "gif" => save_plane_gif(&dest, None, win.plane()),
                        "text image" | "text" => save_text_image(&dest, None, win.plane()),
                        "raw data" | "raw" => save_raw(&dest, &win.stack, &[]),
                        "results" | "csv" => export_results_csv(&dest, &self.results),
                        _ => save_plane_tiff(
                            &dest,
                            None,
                            win.plane(),
                            win.stack.calibration.as_ref(),
                        ),
                    };
                    res.map_err(|e| e.to_string())?;
                }
                macro_engine::MacroStmt::MakeRect(x, y, w, h) => {
                    if let Some(img) = self.active_image()
                        && w > 0
                        && h > 0
                    {
                        img.set_selection(Selection::Rectangle(RectRoi {
                            x0: x,
                            y0: y,
                            x1: x.saturating_add(w),
                            y1: y.saturating_add(h),
                        }));
                    }
                }
                macro_engine::MacroStmt::MakeOval(x, y, w, h) => {
                    if let Some(img) = self.active_image()
                        && w > 0
                        && h > 0
                    {
                        img.set_selection(Selection::Ellipse(RectRoi {
                            x0: x,
                            y0: y,
                            x1: x.saturating_add(w),
                            y1: y.saturating_add(h),
                        }));
                    }
                }
                macro_engine::MacroStmt::MakeLine(x0, y0, x1, y1) => {
                    if let Some(img) = self.active_image() {
                        img.set_selection(Selection::Line([[x0, y0], [x1, y1]]));
                    }
                }
                macro_engine::MacroStmt::MakePoint(x, y) => {
                    if let Some(img) = self.active_image() {
                        img.set_selection(Selection::Point([x, y]));
                    }
                }
                macro_engine::MacroStmt::SelectWindow(title) => {
                    if let Some(idx) = self
                        .images
                        .iter()
                        .position(|i| i.title() == title || i.title().eq_ignore_ascii_case(&title))
                    {
                        self.active = Some(self.images[idx].id);
                    } else {
                        return Err(format!("No open window matching '{title}'"));
                    }
                }
                macro_engine::MacroStmt::SetThreshold(lo, hi) => {
                    if let Some(img) = self.active_image() {
                        img.threshold = Some((lo.min(hi), lo.max(hi)));
                        update_texture(ctx, img);
                    }
                }
                macro_engine::MacroStmt::SetMinAndMax(lo, hi) => {
                    if let Some(img) = self.active_image() {
                        let lo_u = lo.round().clamp(0.0, 65534.0) as u16;
                        let hi_u = hi.round().clamp(f64::from(lo_u) + 1.0, 65535.0) as u16;
                        img.contrast = Contrast::from_levels(lo_u, hi_u);
                        update_texture(ctx, img);
                    }
                }
                macro_engine::MacroStmt::Print(_) => {}
                macro_engine::MacroStmt::Close => {
                    if let Some(id) = self.active {
                        self.close_image(id);
                    }
                }
                macro_engine::MacroStmt::Run { command, args } => {
                    self.run_macro_command(ctx, &command, &args)?;
                }
                macro_engine::MacroStmt::AutomationLine(line) => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        if let Some(res) = self.try_run_ijm_builtin(ctx, trimmed) {
                            res?;
                        } else {
                            let _ = self.run_automation(ctx, trimmed)?;
                        }
                    }
                }
                macro_engine::MacroStmt::Assign { .. }
                | macro_engine::MacroStmt::ForLoop { .. }
                | macro_engine::MacroStmt::If { .. } => {}
            }
        }
        Ok(format!("Executed {count} macro steps"))
    }

    fn try_run_ijm_builtin(&mut self, ctx: &Context, line: &str) -> Option<Result<(), String>> {
        let open = line.find('(')?;
        if !line.ends_with(')') {
            return None;
        }
        let name = line[..open].trim().to_ascii_lowercase();
        let inner = &line[open + 1..line.len() - 1];
        let args: Vec<String> = inner
            .split(',')
            .map(|part| {
                let t = part.trim();
                if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
                    || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
                {
                    t[1..t.len() - 1].to_owned()
                } else {
                    t.to_owned()
                }
            })
            .filter(|s| !s.is_empty())
            .collect();
        match name.as_str() {
            "newimage" => {
                if args.len() < 4 {
                    return Some(Err(
                        "newImage requires title, type, width, height, [slices]".into(),
                    ));
                }
                let type_lc = args[1].to_ascii_lowercase();
                let kind = if type_lc.contains("16") {
                    PixelType::Gray16
                } else if type_lc.contains("32") {
                    PixelType::Gray32
                } else if type_lc.contains("rgb") {
                    PixelType::Rgb8
                } else {
                    PixelType::Gray8
                };
                let fill_preset = if type_lc.contains("white") {
                    NewImageFill::White
                } else if type_lc.contains("ramp") {
                    NewImageFill::Ramp
                } else if type_lc.contains("random") {
                    NewImageFill::Random
                } else {
                    NewImageFill::Black
                };
                let width: u32 = match args[2].parse() {
                    Ok(v) if v > 0 => v,
                    _ => return Some(Err(format!("Invalid newImage width '{}'", args[2]))),
                };
                let height: u32 = match args[3].parse() {
                    Ok(v) if v > 0 => v,
                    _ => return Some(Err(format!("Invalid newImage height '{}'", args[3]))),
                };
                let slices: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                let settings = NewImage {
                    title: args[0].clone(),
                    kind,
                    width,
                    height,
                    slices,
                    fill_preset,
                    fill: 0,
                };
                match build_new_image_stack(&settings) {
                    Ok(stack) => {
                        let contrast = Contrast::for_stack(&stack);
                        self.add_image(
                            ctx,
                            Opened {
                                source: PathBuf::new(),
                                title: Some(settings.title),
                                stack,
                                roi: None,
                                contrast,
                            },
                        );
                        Some(Ok(()))
                    }
                    Err(e) => Some(Err(e)),
                }
            }
            "wait" => Some(Ok(())),
            "setforegroundcolor" if args.len() == 3 => {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    args[0].parse::<u8>(),
                    args[1].parse::<u8>(),
                    args[2].parse::<u8>(),
                ) {
                    self.options.fg_color = [r, g, b];
                }
                Some(Ok(()))
            }
            "setbackgroundcolor" if args.len() == 3 => {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    args[0].parse::<u8>(),
                    args[1].parse::<u8>(),
                    args[2].parse::<u8>(),
                ) {
                    self.options.bg_color = [r, g, b];
                }
                Some(Ok(()))
            }
            "setslice" if args.len() == 1 => {
                if let Ok(z1) = args[0].parse::<usize>()
                    && let Some(img) = self.active_image()
                {
                    let max_z = img.stack.axes.slices.max(1);
                    img.slice = z1.saturating_sub(1).min(max_z - 1);
                    update_texture(ctx, img);
                }
                Some(Ok(()))
            }
            _ => None,
        }
    }

    fn run_macro_command(
        &mut self,
        ctx: &Context,
        command: &str,
        args: &str,
    ) -> Result<(), String> {
        let lower = command.trim().to_ascii_lowercase();
        let clean = lower.trim_end_matches("...");
        if let Some(spec) = macro_engine::COMMAND_REGISTRY.iter().find(|s| {
            s.id.eq_ignore_ascii_case(&lower)
                || s.name.trim_end_matches("...").eq_ignore_ascii_case(clean)
        }) && let Some(action) = command_id_to_action(spec.id)
        {
            match action {
                Action::GaussianBlur => {
                    let sigma = parse_macro_num_arg(args, "sigma").unwrap_or(2.0);
                    return self.apply_operation(
                        ctx,
                        Operation::Gaussian(sigma),
                        false,
                        false,
                        false,
                        false,
                    );
                }
                Action::MedianFilter => {
                    let r = parse_macro_num_arg(args, "radius").unwrap_or(2.0);
                    return self.apply_operation(
                        ctx,
                        Operation::Median(r),
                        false,
                        false,
                        false,
                        false,
                    );
                }
                Action::MathAdd => {
                    let v = parse_macro_num_arg(args, "value").unwrap_or(25.0);
                    return self.apply_operation(
                        ctx,
                        Operation::Add(v),
                        false,
                        false,
                        false,
                        false,
                    );
                }
                Action::MathSubtract => {
                    let v = parse_macro_num_arg(args, "value").unwrap_or(25.0);
                    return self.apply_operation(
                        ctx,
                        Operation::Add(-v),
                        false,
                        false,
                        false,
                        false,
                    );
                }
                Action::MathMultiply => {
                    let v = parse_macro_num_arg(args, "value").unwrap_or(2.0);
                    return self.apply_operation(
                        ctx,
                        Operation::Multiply(v),
                        false,
                        false,
                        false,
                        false,
                    );
                }
                Action::MathDivide => {
                    let v = parse_macro_num_arg(args, "value").unwrap_or(2.0);
                    return self.apply_operation(
                        ctx,
                        Operation::Divide(v),
                        false,
                        false,
                        false,
                        false,
                    );
                }
                Action::EnhanceContrast => {
                    let sat = parse_macro_num_arg(args, "saturated").unwrap_or(0.35);
                    let norm = args.to_ascii_lowercase().contains("normalize");
                    let eq = args.to_ascii_lowercase().contains("equalize");
                    return self.apply_plane_filter(ctx, false, true, false, |p, sel| {
                        imagejrs_core::enhance_contrast(p, sat, norm, eq, sel)
                    });
                }
                Action::ConvertToMask => {
                    if let Ok((lo, hi)) =
                        self.compute_auto_threshold(ctx, imagejrs_core::AutoThresholdMethod::Otsu)
                    {
                        return self.apply_operation(
                            ctx,
                            Operation::Mask { low: lo, high: hi },
                            false,
                            true,
                            false,
                            false,
                        );
                    }
                }
                Action::AnalyzeParticles => {
                    let opts = imagejrs_core::ParticleOptions {
                        min_area: parse_macro_num_arg(args, "size").unwrap_or(0.0),
                        max_area: 1e12,
                        min_circularity: 0.0,
                        max_circularity: 1.0,
                        exclude_edges: args.to_ascii_lowercase().contains("exclude"),
                        include_holes: args.to_ascii_lowercase().contains("include"),
                    };
                    return self
                        .run_analyze_particles(
                            ctx,
                            opts,
                            imagejrs_core::ParticleOutput::None,
                            args.to_ascii_lowercase().contains("add"),
                            false,
                        )
                        .map(|_| ());
                }
                other => {
                    self.perform(ctx, other);
                    return Ok(());
                }
            }
        }
        for lut in LutId::ALL {
            if lut.label().eq_ignore_ascii_case(clean) {
                self.perform(ctx, Action::SetLut(*lut));
                return Ok(());
            }
        }
        Err(format!("Unknown macro command '{command}'"))
    }
}

fn parse_macro_num_arg(args: &str, key: &str) -> Option<f64> {
    for tok in args.split_whitespace() {
        if let Some((k, v)) = tok.split_once('=')
            && k.eq_ignore_ascii_case(key)
        {
            return v.trim_matches('"').parse().ok();
        }
    }
    args.trim().parse().ok()
}

fn plane_byte_size(plane: &Plane) -> usize {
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

fn contrast_max_limit(plane: &Plane) -> u16 {
    match plane.pixel_type() {
        PixelType::Gray8 | PixelType::Rgb8 | PixelType::Rgba8 => 255,
        _ => u16::MAX,
    }
}

fn format_image_info(win: &ImageWindow) -> String {
    let p = win.plane();
    let cal_text = win.stack.calibration.as_ref().map_or_else(
        || "Uncalibrated (pixels)".to_owned(),
        |c| {
            let (sx, sy) = c.pixel_size();
            format!("{sx:.4} x {sy:.4} {} per pixel", c.unit)
        },
    );
    let ical = win.intensity_calibration.as_ref().map_or_else(
        || "None".to_owned(),
        |ic| format!("{:?} ({})", ic.function, ic.unit),
    );
    format!(
        "Title: {}\nSource: {}\nWidth: {} px\nHeight: {} px\nPixel Type: {}\nChannels: {}\nSlices: {}\nFrames: {}\nActive C/Z/T: {}/{}/{}\nLUT: {}\nColor Mode: {:?}\nSpatial Calibration: {}\nIntensity Calibration: {}\nOverlay items: {}\nHas FFT Spectrum: {}\nSelection: {:?}",
        win.title(),
        if win.source.as_os_str().is_empty() {
            "<unsaved>"
        } else {
            win.source.to_str().unwrap_or("<path>")
        },
        p.width(),
        p.height(),
        p.pixel_type().label(),
        win.stack.axes.channels,
        win.stack.axes.slices,
        win.stack.axes.frames,
        win.channel + 1,
        win.slice + 1,
        win.frame + 1,
        win.lut.label(),
        win.color_mode,
        cal_text,
        ical,
        win.overlay.items.len(),
        win.fft_spectrum.is_some(),
        win.selection(),
    )
}

fn open_folder_in_os(dir: &Path) -> Result<String, String> {
    let prog = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(prog)
        .arg(dir)
        .spawn()
        .map(|_| format!("Opened folder {}", dir.display()))
        .map_err(|e| format!("Could not open folder: {e}"))
}

fn copy_plane_to_system_clipboard(
    plane: &Plane,
    contrast: Contrast,
    lut: &LutChoice,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let rgb = render_composite_plane_rgb8_luts(
            plane.width(),
            plane.height(),
            &[(plane, contrast, lut_choice_to_canvas(lut))],
        );
        let tmp =
            std::env::temp_dir().join(format!("imagejrs_clip_out_{}.png", std::process::id()));
        save_plane_png(&tmp, None, &rgb).map_err(|e| e.to_string())?;
        let escaped = tmp.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $img=[System.Drawing.Image]::FromFile('{escaped}'); try {{ [System.Windows.Forms.Clipboard]::SetImage($img) }} finally {{ $img.Dispose() }}"
        );
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .output();
        let _ = std::fs::remove_file(&tmp);
        let out = out.map_err(|e| format!("Clipboard failed: {e}"))?;
        if !out.status.success() {
            return Err("System clipboard copy failed".into());
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (plane, contrast, lut);
        Err("System image clipboard is only supported on Windows".into())
    }
}

fn paste_plane_from_system_clipboard() -> Result<Plane, String> {
    #[cfg(target_os = "windows")]
    {
        let tmp = std::env::temp_dir().join(format!("imagejrs_clip_in_{}.png", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let escaped = tmp.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; if (-not [System.Windows.Forms.Clipboard]::ContainsImage()) {{ exit 2 }}; $img=[System.Windows.Forms.Clipboard]::GetImage(); try {{ $img.Save('{escaped}', [System.Drawing.Imaging.ImageFormat]::Png) }} finally {{ $img.Dispose() }}"
        );
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .output()
            .map_err(|e| format!("Clipboard read failed: {e}"))?;
        if !out.status.success() || !tmp.is_file() {
            let _ = std::fs::remove_file(&tmp);
            return Err("No image in system clipboard".into());
        }
        let res = open_image(&tmp).map_err(|e| e.to_string()).and_then(|s| {
            s.planes()
                .first()
                .cloned()
                .ok_or_else(|| "Empty clipboard image".to_owned())
        });
        let _ = std::fs::remove_file(&tmp);
        res
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("System clipboard image paste is only supported on Windows".into())
    }
}

pub(super) fn command_id_to_action(id: &str) -> Option<Action> {
    Some(match id {
        "file.new" => Action::NewImage,
        "file.new_text" => Action::NewTextWindow,
        "file.open" => Action::Open,
        "file.open_next" => Action::OpenNext,
        "file.sample.blobs" => Action::OpenSample(SampleKind::Blobs),
        "file.sample.fluorescent_cells" => Action::OpenSample(SampleKind::FluorescentCells),
        "file.sample.confocal" => Action::OpenSample(SampleKind::ConfocalSeries),
        "file.sample.m51" => Action::OpenSample(SampleKind::M51Galaxy),
        "file.sample.gel" => Action::OpenSample(SampleKind::GelLanes),
        "file.sample.hela" => Action::OpenSample(SampleKind::HeLaHyperstack),
        "file.sample.ramp" => Action::OpenSample(SampleKind::Ramp),
        "file.sample.color_wheel" => Action::OpenSample(SampleKind::ColorWheel),
        "file.sample.test_chart" => Action::OpenSample(SampleKind::TestChart),
        "file.sample.mandelbrot" => Action::OpenSample(SampleKind::Mandelbrot),
        "file.import.sequence" => Action::ImportSequence,
        "file.import.raw" => Action::ImportRaw,
        "file.import.text" => Action::ImportTextImage,
        "file.import.lut" => Action::ImportLut,
        "file.close" => Action::Close,
        "file.close_all" => Action::CloseAll,
        "file.save" => Action::Save,
        "file.save_as.tiff" => Action::SavePlaneTiff,
        "file.save_as.stack_tiff" => Action::SaveStackTiff,
        "file.save_as.png" => Action::SavePng,
        "file.save_as.jpeg" => Action::SaveJpeg,
        "file.save_as.bmp" => Action::SaveBmp,
        "file.save_as.gif" => Action::SaveGif,
        "file.save_as.raw" => Action::SaveRawData,
        "file.save_as.text" => Action::SaveTextImage,
        "file.save_as.lut" => Action::SaveLut,
        "file.save_as.measurements" => Action::SaveMeasurements,
        "file.save_as.selection" => Action::SaveSelection,
        "file.open_session" => Action::ImportSession,
        "file.save_session" => Action::SaveSession,
        "file.export_roi_csv" => Action::SaveRoiCsv,
        "file.revert" => Action::Revert,
        "file.page_setup" => Action::PageSetup,
        "file.print" => Action::Print,
        "file.quit" => Action::Quit,
        "edit.undo" => Action::Undo,
        "edit.redo" => Action::Redo,
        "edit.cut" => Action::Cut,
        "edit.copy" => Action::Copy,
        "edit.copy_to_system" => Action::CopyToSystem,
        "edit.paste" => Action::Paste,
        "edit.paste_control" => Action::PasteControl,
        "edit.clear" => Action::Clear,
        "edit.clear_outside" => Action::ClearOutside,
        "edit.fill" => Action::Fill,
        "edit.draw" => Action::Draw,
        "edit.invert" => Action::Invert,
        "edit.selection.all" => Action::SelectAll,
        "edit.selection.none" => Action::SelectNone,
        "edit.selection.restore" => Action::RestoreSelection,
        "edit.selection.fit_spline" => Action::FitSpline,
        "edit.selection.fit_circle" => Action::FitCircle,
        "edit.selection.fit_ellipse" => Action::FitEllipse,
        "edit.selection.convex_hull" => Action::ConvexHull,
        "edit.selection.enlarge" => Action::EnlargeSelection,
        "edit.selection.make_band" => Action::MakeBand,
        "edit.selection.make_inverse" => Action::MakeInverse,
        "edit.selection.rotate" => Action::RotateSelection,
        "edit.selection.scale" => Action::ScaleSelection,
        "edit.selection.create_mask" => Action::CreateMask,
        "edit.selection.create_selection" => Action::CreateSelection,
        "edit.selection.properties" => Action::SelectionProperties,
        "edit.selection.add_to_manager" => Action::AddToManager,
        "edit.options.line_width" => Action::Options(OptionsKind::LineWidth),
        "edit.options.fonts" => Action::Options(OptionsKind::Fonts),
        "edit.options.point_tool" => Action::Options(OptionsKind::PointTool),
        "edit.options.wand_tool" => Action::Options(OptionsKind::WandTool),
        "edit.options.colors" => Action::Options(OptionsKind::Colors),
        "edit.options.appearance" => Action::Options(OptionsKind::Appearance),
        "edit.options.conversions" => Action::Options(OptionsKind::Conversions),
        "edit.options.memory" => Action::Options(OptionsKind::MemoryThreads),
        "edit.options.misc" => Action::Options(OptionsKind::Misc),
        "image.type.8bit" => Action::ConvertType(ImageTypeTarget::Gray8),
        "image.type.16bit" => Action::ConvertType(ImageTypeTarget::Gray16),
        "image.type.32bit" => Action::ConvertType(ImageTypeTarget::Gray32),
        "image.type.rgb" => Action::ConvertType(ImageTypeTarget::RgbColor),
        "image.type.rgb_stack" => Action::ConvertType(ImageTypeTarget::RgbStack),
        "image.type.hsb_stack" => Action::ConvertType(ImageTypeTarget::HsbStack),
        "image.adjust.bc" => Action::BrightnessContrast,
        "image.adjust.wl" => Action::WindowLevel,
        "image.adjust.color_balance" => Action::ColorBalance,
        "image.adjust.threshold" => Action::Threshold,
        "image.adjust.color_threshold" => Action::ColorThreshold,
        "image.adjust.size" => Action::ImageSize,
        "image.adjust.canvas_size" => Action::CanvasSize,
        "image.show_info" => Action::ShowInfo,
        "image.properties" => Action::ImageProperties,
        "image.color.split_channels" => Action::SplitChannels,
        "image.color.merge_channels" => Action::MergeChannels,
        "image.color.arrange_channels" => Action::ArrangeChannels,
        "image.color.channels_tool" => Action::ChannelsTool,
        "image.color.stack_to_rgb" => Action::StackToRgb,
        "image.color.make_composite" => Action::MakeComposite,
        "image.stacks.add_slice" => Action::AddSlice,
        "image.stacks.delete_slice" => Action::DeleteSlice,
        "image.stacks.next_slice" => Action::NextSlice,
        "image.stacks.prev_slice" => Action::PreviousSlice,
        "image.stacks.set_slice" => Action::SetSlice,
        "image.stacks.images_to_stack" => Action::ImagesToStack,
        "image.stacks.stack_to_images" => Action::StackToImages,
        "image.stacks.make_montage" => Action::MakeMontage,
        "image.stacks.reslice" => Action::Reslice,
        "image.stacks.orthogonal" => Action::OrthogonalViews,
        "image.stacks.z_project" | "image.stacks.z_project_max" => Action::ZProject,
        "image.stacks.3d_project" => Action::Project3D,
        "image.stacks.plot_z_profile" => Action::PlotZProfile,
        "image.stacks.tools.combine" => Action::CombineStacks,
        "image.stacks.tools.concatenate" => Action::Concatenate,
        "image.stacks.tools.slice_remover" => Action::SliceRemover,
        "image.stacks.tools.reverse" => Action::ReverseStack,
        "image.stacks.anim.start" => Action::StartAnimation,
        "image.stacks.anim.stop" => Action::StopAnimation,
        "image.stacks.anim.options" => Action::AnimationOptions,
        "image.hyperstacks.stack_to_hyper" => Action::StackToHyperstack,
        "image.hyperstacks.hyper_to_stack" => Action::HyperstackToStack,
        "image.hyperstacks.reorder" => Action::ReorderHyperstack,
        "image.hyperstacks.reduce" => Action::ReduceDimensionality,
        "image.crop" => Action::Crop,
        "image.duplicate" => Action::Duplicate,
        "image.rename" => Action::Rename,
        "image.scale" => Action::Scale,
        "image.translate" => Action::Translate,
        "image.transform.flip_h" => Action::FlipHorizontally,
        "image.transform.flip_v" => Action::FlipVertically,
        "image.transform.flip_z" => Action::FlipZ,
        "image.transform.rot_90_r" => Action::Rotate90Right,
        "image.transform.rot_90_l" => Action::Rotate90Left,
        "image.transform.rotate" => Action::RotateArbitrary,
        "image.transform.bin" => Action::Bin,
        "image.zoom.in" => Action::ZoomIn,
        "image.zoom.out" => Action::ZoomOut,
        "image.zoom.original" => Action::ZoomOriginal,
        "image.zoom.100" => Action::Zoom100,
        "image.zoom.to_selection" => Action::ZoomToSelection,
        "image.zoom.fit" => Action::ZoomFit,
        "image.zoom.set" => Action::ZoomSet,
        "image.overlay.add_selection" => Action::OverlayAddSelection,
        "image.overlay.add_image" => Action::OverlayAddImage,
        "image.overlay.hide" | "image.overlay.show" => Action::OverlayToggleVisible,
        "image.overlay.from_roi_mgr" => Action::OverlayFromRoiManager,
        "image.overlay.to_roi_mgr" => Action::OverlayToRoiManager,
        "image.overlay.remove" => Action::OverlayRemove,
        "image.overlay.flatten" => Action::OverlayFlatten,
        "image.overlay.labels" => Action::OverlayLabels,
        "image.lut.grays" => Action::SetLut(LutId::Grays),
        "image.lut.invert" => Action::SetLut(LutId::Invert),
        "image.lut.fire" => Action::SetLut(LutId::Fire),
        "image.lut.red" => Action::SetLut(LutId::Red),
        "image.lut.green" => Action::SetLut(LutId::Green),
        "image.lut.blue" => Action::SetLut(LutId::Blue),
        "image.lut.cyan" => Action::SetLut(LutId::Cyan),
        "image.lut.magenta" => Action::SetLut(LutId::Magenta),
        "image.lut.yellow" => Action::SetLut(LutId::Yellow),
        "image.lut.ice" => Action::SetLut(LutId::Ice),
        "image.lut.spectrum" => Action::SetLut(LutId::Spectrum),
        "image.lut.rgb332" => Action::SetLut(LutId::Rgb332),
        "image.lut.redgreen" => Action::SetLut(LutId::RedGreen),
        "image.lut.cyan_hot" => Action::SetLut(LutId::CyanHot),
        "image.lut.magenta_hot" => Action::SetLut(LutId::MagentaHot),
        "image.lut.orange_hot" => Action::SetLut(LutId::OrangeHot),
        "image.lut.yellow_hot" => Action::SetLut(LutId::YellowHot),
        "image.lut.hilo" => Action::SetLut(LutId::HiLo),
        "image.lut.physics" => Action::SetLut(LutId::Physics),
        "image.lut.thermal" => Action::SetLut(LutId::Thermal),
        "image.lut.viridis" => Action::SetLut(LutId::Viridis),
        "image.lut.magma" => Action::SetLut(LutId::Magma),
        "image.lut.inferno" => Action::SetLut(LutId::Inferno),
        "image.lut.plasma" => Action::SetLut(LutId::Plasma),
        "image.lut.turbo" => Action::SetLut(LutId::Turbo),
        "image.lut.glasbey" => Action::SetLut(LutId::Glasbey),
        "image.lut.show_lut" => Action::ShowLut,
        "process.smooth" => Action::Smooth,
        "process.sharpen" => Action::Sharpen,
        "process.find_edges" => Action::FindEdges,
        "process.find_maxima" => Action::FindMaxima,
        "process.enhance_contrast" => Action::EnhanceContrast,
        "process.noise.add" => Action::AddNoise,
        "process.noise.add_specified" => Action::AddSpecifiedNoise,
        "process.noise.salt_pepper" => Action::SaltAndPepper,
        "process.noise.despeckle" => Action::Despeckle,
        "process.noise.remove_outliers" => Action::RemoveOutliers,
        "process.noise.remove_nans" => Action::RemoveNans,
        "process.shadows.north" => Action::Shadow(ShadowDirection::North),
        "process.shadows.northeast" => Action::Shadow(ShadowDirection::Northeast),
        "process.shadows.east" => Action::Shadow(ShadowDirection::East),
        "process.shadows.southeast" => Action::Shadow(ShadowDirection::Southeast),
        "process.shadows.south" => Action::Shadow(ShadowDirection::South),
        "process.shadows.southwest" => Action::Shadow(ShadowDirection::Southwest),
        "process.shadows.west" => Action::Shadow(ShadowDirection::West),
        "process.shadows.northwest" => Action::Shadow(ShadowDirection::Northwest),
        "process.binary.make_binary" => Action::MakeBinary,
        "process.binary.convert_to_mask" => Action::ConvertToMask,
        "process.binary.erode" => Action::Erode,
        "process.binary.dilate" => Action::Dilate,
        "process.binary.open" => Action::BinaryOpen,
        "process.binary.close" => Action::BinaryClose,
        "process.binary.outline" => Action::Outline,
        "process.binary.fill_holes" => Action::FillHoles,
        "process.binary.skeletonize" => Action::Skeletonize,
        "process.binary.distance_map" => Action::DistanceMap,
        "process.binary.ultimate_points" => Action::UltimatePoints,
        "process.binary.watershed" => Action::Watershed,
        "process.binary.voronoi" => Action::Voronoi,
        "process.binary.options" => Action::Options(OptionsKind::Binary),
        "process.math.add" => Action::MathAdd,
        "process.math.subtract" => Action::MathSubtract,
        "process.math.multiply" => Action::MathMultiply,
        "process.math.divide" => Action::MathDivide,
        "process.math.and" => Action::MathAnd,
        "process.math.or" => Action::MathOr,
        "process.math.xor" => Action::MathXor,
        "process.math.min" => Action::MathMin,
        "process.math.max" => Action::MathMax,
        "process.math.gamma" => Action::MathGamma,
        "process.math.set" => Action::MathSet,
        "process.math.log" => Action::MathLog,
        "process.math.exp" => Action::MathExp,
        "process.math.square" => Action::MathSquare,
        "process.math.sqrt" => Action::MathSqrt,
        "process.math.abs" => Action::MathAbs,
        "process.math.reciprocal" => Action::MathReciprocal,
        "process.math.nan_bg" => Action::MathNanBackground,
        "process.math.macro" => Action::MathMacro,
        "process.fft.fft" => Action::FftForward,
        "process.fft.inverse" => Action::FftInverse,
        "process.fft.bandpass" => Action::FftBandpass,
        "process.fft.custom" => Action::FftCustomFilter,
        "process.fft.fd_math" => Action::FftFdMath,
        "process.fft.swap_quadrants" => Action::FftSwapQuadrants,
        "process.filters.convolve" => Action::Convolve,
        "process.filters.gaussian" => Action::GaussianBlur,
        "process.filters.median" => Action::MedianFilter,
        "process.filters.mean" => Action::MeanFilter,
        "process.filters.min" => Action::MinFilter,
        "process.filters.max" => Action::MaxFilter,
        "process.filters.variance" => Action::VarianceFilter,
        "process.filters.unsharp" => Action::UnsharpMask,
        "process.filters.top_hat" => Action::TopHat,
        "process.filters.kuwahara" => Action::KuwaharaFilter,
        "process.filters.log" => Action::LogFilter,
        "process.filters.dog" => Action::DogFilter,
        "process.filters.bilateral" => Action::BilateralFilter,
        "process.filters.clahe" => Action::ClaheFilter,
        "process.filters.anisotropic" => Action::AnisotropicDiffusion,
        "process.batch.macro" => Action::BatchMacro,
        "process.batch.convert" => Action::BatchConvert,
        "process.batch.measure" => Action::BatchMeasure,
        "process.image_calculator" => Action::ImageCalculator,
        "process.subtract_background" => Action::SubtractBackground,
        "process.repeat_command" => Action::RepeatCommand,
        "analyze.measure" => Action::Measure,
        "analyze.particles" => Action::AnalyzeParticles,
        "analyze.summarize" => Action::Summarize,
        "analyze.clear_results" => Action::ClearResults,
        "analyze.distribution" => Action::Distribution,
        "analyze.label" => Action::LabelMeasurement,
        "analyze.set_measurements" => Action::SetMeasurements,
        "analyze.set_scale" => Action::SetScale,
        "analyze.calibrate" => Action::Calibrate,
        "analyze.histogram" => Action::Histogram,
        "analyze.plot_profile" => Action::PlotProfile,
        "analyze.surface_plot" => Action::SurfacePlot,
        "analyze.gels.first_lane" => Action::GelSelectFirstLane,
        "analyze.gels.next_lane" => Action::GelSelectNextLane,
        "analyze.gels.plot_lanes" => Action::GelPlotLanes,
        "analyze.gels.label_peaks" => Action::GelLabelPeaks,
        "analyze.tools.roi_manager" => Action::RoiManager,
        "analyze.tools.add_roi" => Action::AddToManager,
        "analyze.tools.cal_bar" => Action::CalibrationBar,
        "analyze.tools.scale_bar" => Action::ScaleBar,
        "analyze.tools.grid" => Action::Grid,
        "analyze.tools.pixel_inspector" => Action::PixelInspector,
        "analyze.tools.cell_counter" => Action::CellCounter,
        "analyze.tools.sync_windows" => Action::SynchronizeWindows,
        "analyze.tools.colocalization" => Action::Colocalization,
        "plugins.macros.run" => Action::MacroRun,
        "plugins.macros.record" => Action::MacroRecord,
        "plugins.macros.edit" => Action::MacroEdit,
        "plugins.macros.install" => Action::MacroInstall,
        "plugins.macros.startup" => Action::MacroStartup,
        "plugins.utilities.find_commands" => Action::FindCommands,
        "plugins.utilities.list_shortcuts" => Action::ListShortcuts,
        "plugins.utilities.monitor_memory" => Action::MonitorMemory,
        "plugins.utilities.reset" => Action::ResetAll,
        "plugins.utilities.properties" => Action::ImageJrsProperties,
        "plugins.new.macro" => Action::NewMacro,
        "plugins.new.extension" => Action::NewExtensionManifest,
        "plugins.install" => Action::InstallPlugin,
        "plugins.run_extension" => Action::RunRoiExtension,
        "plugins.shortcuts.add" => Action::AddShortcut,
        "plugins.shortcuts.remove" => Action::RemoveShortcut,
        "window.show_all" => Action::WindowShowAll,
        "window.main_window" => Action::WindowMainWindow,
        "window.cascade" => Action::WindowCascade,
        "window.tile" => Action::WindowTile,
        "window.put_behind" => Action::WindowPutBehind,
        "window.results" => Action::WindowResults,
        "window.log" => Action::WindowLog,
        "help.examples.norm_mean" => Action::RunExample(0),
        "help.examples.blobs" => Action::RunExample(1),
        "help.examples.batch_measure" => Action::RunExample(2),
        "help.examples.line_profile" => Action::RunExample(3),
        "help.shortcuts" => Action::KeyboardShortcuts,
        "help.system_info" => Action::ImageJrsProperties,
        "help.about" => Action::About,
        _ => return None,
    })
}

impl Desktop {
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
                orig_luts.get(channel_idx).cloned().unwrap_or_default()
            } else {
                LutChoice::default()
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
                window.channel_luts = vec![lut.clone()];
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
        const SLOT_LUTS: [LutId; 7] = [
            LutId::Red,
            LutId::Green,
            LutId::Blue,
            LutId::Grays,
            LutId::Cyan,
            LutId::Magenta,
            LutId::Yellow,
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
            let luts: Vec<LutChoice> = selected
                .iter()
                .map(|(slot_idx, _, _, _)| LutChoice::Builtin(SLOT_LUTS[*slot_idx]))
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
                image.channel_luts = (0..n).map(default_composite_lut).collect();
                image.channel_enabled = vec![true; n];
                image.contrast = contrast_for_channel(&image.stack, 0)
                    .unwrap_or_else(|| Contrast::for_stack(&image.stack));
                image.original_contrast = image.contrast;
                image.refresh_channel_contrasts();
                image.clear_history();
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
                let channels: Vec<(&Plane, Contrast, CanvasLut)> = if image.is_composite() {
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
                                .map(lut_choice_to_canvas)
                                .unwrap_or_else(|| lut_choice_to_canvas(&default_composite_lut(c)));
                            (plane, contrast, lut)
                        })
                        .collect()
                } else {
                    let plane = image
                        .stack
                        .plane(image.channel, slice, frame)
                        .expect("valid C/Z/T index");
                    let lut = match image.color_mode {
                        ColorMode::Grayscale => CanvasLut::from_lut_id(LutId::Grays),
                        ColorMode::Color | ColorMode::Composite => image
                            .channel_luts
                            .get(image.channel)
                            .map(lut_choice_to_canvas)
                            .unwrap_or_else(|| CanvasLut::from_lut_id(LutId::Grays)),
                    };
                    vec![(plane, image.contrast, lut)]
                };
                planes.push(render_composite_plane_rgb8_luts(width, height, &channels));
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
        let new_luts: Vec<LutChoice> = indices
            .iter()
            .map(|&c| {
                image
                    .channel_luts
                    .get(c)
                    .cloned()
                    .unwrap_or_else(|| default_composite_lut(c))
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
        image.clear_history();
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
        self.measure_extended_row();
    }

    fn images(&mut self, ctx: &Context) {
        let mut closed = Vec::new();
        let mut action = None;
        let mut capture = self.capture.take();
        let space_pan = !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_down(Key::Space));
        let active_tool = if space_pan {
            ActiveTool::Pan
        } else {
            self.active_tool
        };
        let options = self.options.clone();
        let max_undo_steps = options.undo_max_steps.max(1);
        let max_undo_bytes = options.undo_max_mib.saturating_mul(1024 * 1024);
        let custom_shortcuts = self.shortcuts.custom_bindings.clone();
        let roi_overlay_items: Vec<CanvasOverlayItem> = if self.roi_show_all {
            self.roi_entries
                .iter()
                .map(|r| CanvasOverlayItem::Roi {
                    selection: r.selection.clone(),
                    stroke: options.selection_color,
                    width: options.line_width.max(1),
                    fill: None,
                    label: self.roi_show_labels.then(|| r.name.clone()),
                })
                .collect()
        } else {
            Vec::new()
        };
        let cc_open = self.cell_counter.open;
        let cc_markers = if cc_open {
            self.cell_counter.counts.clone()
        } else {
            Vec::new()
        };
        let ortho_xy = self.ortho_views.map(|(xy, _, _)| xy);
        let geom_updates = std::mem::take(&mut self.pending_window_geometry);
        let mut pending_ortho_update: Option<(u32, u32)> = None;
        let mut pending_text: Option<(ViewportId, [f64; 2])> = None;
        let mut pending_fg_bg: Option<([u8; 3], bool)> = None;
        let mut pending_cell_click: Option<[u32; 3]> = None;
        let mut pending_auto_measure = false;
        let mut pending_pixel_probe: Option<[u32; 2]> = None;
        let mut pending_sync_active = false;
        let mut pending_status: Option<String> = None;

        for image in &mut self.images {
            for (gid, gpos, gsize) in &geom_updates {
                if *gid == image.id {
                    if let Some(pos) = gpos {
                        ctx.send_viewport_cmd_to(
                            image.id,
                            ViewportCommand::OuterPosition(pos2(pos[0], pos[1])),
                        );
                    }
                    if let Some(sz) = gsize {
                        ctx.send_viewport_cmd_to(
                            image.id,
                            ViewportCommand::InnerSize(vec2(sz[0], sz[1])),
                        );
                    }
                }
            }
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

            let (focused, close, activated, requested, probe, tool_evt) = ctx
                .show_viewport_immediate(image.id, builder, |ui, _| {
                    panel_background(ui);
                    let focus = ui.input(|input| input.focused);
                    let mut requested = shortcuts_with_custom(ui, &custom_shortcuts);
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
                        Some(
                            zoom_action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomFit),
                        ) => {
                            match zoom_action {
                                Action::ZoomFit => image.canvas.fit(),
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
                    let (pw, ph, sample_label) = {
                        let plane = image
                            .stack
                            .plane(image.channel, image.slice, image.frame)
                            .unwrap();
                        image.canvas.prepare_scale(plane, canvas_rect.size());
                        (plane.width(), plane.height(), plane.samples().label())
                    };
                    ui.put(
                        header,
                        egui::Label::new(format!(
                            "{pw} × {ph} pixels · {sample_label} · {:.0}%{spacing}",
                            image.canvas.scale() * 100.0
                        )),
                    );

                    let prev_sel = image.selection();
                    let output = interact_image_canvas(
                        active_tool,
                        image,
                        ui,
                        canvas_rect,
                        axes.slices == 1,
                    );
                    let mut local_evt = CanvasToolEvent {
                        plane_changed,
                        ..Default::default()
                    };

                    if active_tool == ActiveTool::Zoom && output.clicked {
                        image.canvas.zoom(if ui.input(|input| input.modifiers.alt) {
                            1.0 / 1.5
                        } else {
                            1.5
                        });
                        ui.ctx().request_repaint();
                    }

                    // Check point placement for Cell Counter / Auto-Measure
                    if matches!(active_tool, ActiveTool::Point | ActiveTool::MultiPoint) {
                        let new_sel = image.selection();
                        if new_sel != prev_sel
                            && let Some(sel) = &new_sel
                        {
                            match sel {
                                Selection::Point(p) => {
                                    local_evt.point_placed = Some(*p);
                                }
                                Selection::MultiPoint(pts) if !pts.is_empty() => {
                                    local_evt.point_placed = pts.last().copied();
                                }
                                _ => {}
                            }
                        }
                    }

                    // Handle interactive Wave 3 tools (Wand, Text, ColorPicker, Paintbrush, FloodFill, Arrow, SelectionBrush)
                    handle_pointer_tool_events(
                        active_tool,
                        image,
                        ui,
                        &output,
                        &options,
                        max_undo_steps,
                        max_undo_bytes,
                        &mut self.paint_last_point,
                        &mut self.paint_undo_pushed,
                        &mut self.arrow_drag_start,
                        &mut self.brush_sel_active,
                        &mut local_evt,
                    );

                    // Draw non-destructive canvas overlays + ROI Manager Show All + Cell Counter markers
                    let mut canvas_items: Vec<CanvasOverlayItem> = Vec::new();
                    if image.overlay.visible {
                        for item in &image.overlay.items {
                            if let Some(ci) = to_canvas_overlay_item(
                                item,
                                image.stack.calibration.as_ref(),
                                &image.lut,
                            ) {
                                canvas_items.push(ci);
                            } else if let OverlayItem::ImageOverlay {
                                plane: ov_plane,
                                origin,
                                ..
                            } = item
                            {
                                let sx = output.image.width() / pw.max(1) as f32;
                                let sy = output.image.height() / ph.max(1) as f32;
                                let rect = egui::Rect::from_min_size(
                                    output.image.min
                                        + vec2(origin[0] as f32 * sx, origin[1] as f32 * sy),
                                    vec2(
                                        ov_plane.width() as f32 * sx,
                                        ov_plane.height() as f32 * sy,
                                    ),
                                );
                                ui.painter().rect(
                                    rect,
                                    0.0,
                                    Color32::from_rgba_unmultiplied(120, 180, 255, 60),
                                    Stroke::new(1.2, Color32::LIGHT_BLUE),
                                    StrokeKind::Inside,
                                );
                            }
                        }
                    }
                    if !roi_overlay_items.is_empty() {
                        canvas_items.extend(roi_overlay_items.iter().cloned());
                    }
                    if !canvas_items.is_empty() {
                        draw_canvas_overlays(
                            ui.painter(),
                            output.image,
                            pw,
                            ph,
                            &canvas_items,
                            image.overlay.show_labels || self.roi_show_labels,
                        );
                    }
                    if cc_open && pw > 0 && ph > 0 {
                        let sx = output.image.width() / pw as f32;
                        let sy = output.image.height() / ph as f32;
                        let z_cur = image.slice + 1;
                        for &(kind, mx, my, mz) in &cc_markers {
                            if mz != z_cur {
                                continue;
                            }
                            let c = output.image.min
                                + vec2((mx as f32 + 0.5) * sx, (my as f32 + 0.5) * sy);
                            let col = Color32::from_rgb(0, 220, 180);
                            ui.painter().line_segment(
                                [c - vec2(4.0, 0.0), c + vec2(4.0, 0.0)],
                                Stroke::new(1.5, col),
                            );
                            ui.painter().line_segment(
                                [c - vec2(0.0, 4.0), c + vec2(0.0, 4.0)],
                                Stroke::new(1.5, col),
                            );
                            ui.painter().text(
                                c + vec2(5.0, -5.0),
                                egui::Align2::LEFT_BOTTOM,
                                format!("{kind}"),
                                egui::FontId::proportional(11.0),
                                col,
                            );
                        }
                    }

                    if let Some(sel) = image.selection()
                        && let Some(roi) = sel.bounds()
                    {
                        let footer = egui::Rect::from_min_max(
                            pos2(client.min.x, canvas_rect.max.y),
                            pos2(client.max.x, canvas_rect.max.y + 24.0),
                        );
                        let extra = selection_angle_degrees(&sel)
                            .map_or(String::new(), |a| format!("  angle={a:.1}°"));
                        ui.put(
                            footer,
                            egui::Label::new(format!(
                                "x={}  y={}  width={}  height={}{extra}",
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
                            .map(|(x, y, value)| (x, y, format!("x={x}, y={y}, value={value}")))
                    } else {
                        None
                    };
                    automation::attach_capture(&mut capture, ui, image.id);
                    (focus, close, activated, requested, probe, local_evt)
                });

            if focused {
                self.active = Some(image.id);
                if let Some((px, py, probe_str)) = probe {
                    pending_pixel_probe = Some([px, py]);
                    if self.status != probe_str || self.error {
                        self.status = probe_str;
                        self.error = false;
                    }
                }
            }
            if activated {
                self.active = Some(image.id);
                if requested.is_some() {
                    action = requested;
                }
            }
            if tool_evt.plane_changed && Some(image.id) == ortho_xy {
                pending_ortho_update =
                    Some((image.plane().width() / 2, image.plane().height() / 2));
            }
            if tool_evt.plane_changed {
                pending_sync_active = true;
            }
            if let Some(pt) = tool_evt.ortho_click
                && Some(image.id) == ortho_xy
            {
                pending_ortho_update = Some(pt);
            }
            if let Some(pos) = tool_evt.text_click {
                pending_text = Some((image.id, pos));
            }
            if let Some((rgb, is_bg)) = tool_evt.picked_color {
                pending_fg_bg = Some((rgb, is_bg));
            }
            if let Some(pt) = tool_evt.point_placed {
                if cc_open {
                    pending_cell_click = Some([pt[0], pt[1], (image.slice + 1) as u32]);
                } else if options.point_auto_measure {
                    pending_auto_measure = true;
                }
            }
            if let Some(msg) = tool_evt.status_msg {
                pending_status = Some(msg);
            }
            if close {
                closed.push(image.id);
            }
        }
        self.capture = capture;

        if let Some((px, py)) = pending_ortho_update {
            self.refresh_orthogonal_views_at(ctx, px, py);
        }
        if pending_sync_active {
            self.sync_other_windows_from_active(ctx);
        }
        if let Some((id, pos)) = pending_text {
            self.text_tool_pending = Some((id, pos, String::new()));
        }
        if let Some((rgb, is_bg)) = pending_fg_bg {
            if is_bg {
                self.options.bg_color = rgb;
                self.status = format!("BG color = RGB({}, {}, {})", rgb[0], rgb[1], rgb[2]);
            } else {
                self.options.fg_color = rgb;
                self.status = format!("FG color = RGB({}, {}, {})", rgb[0], rgb[1], rgb[2]);
            }
            self.error = false;
        }
        if let Some([x, y, z]) = pending_cell_click {
            self.cell_counter.add_count(x, y, z as usize);
        }
        if let Some([px, py]) = pending_pixel_probe
            && self.pixel_inspector.open
        {
            self.pixel_inspector.center = [px, py];
        }
        if let Some(msg) = pending_status {
            self.report(Ok(msg));
        }
        if pending_auto_measure {
            self.measure();
        }
        for id in closed {
            self.request_close(ctx, id);
        }
        if let Some(action) = action {
            self.perform_with_recording(ctx, action);
        }
    }

    fn contrast(&mut self, ctx: &Context) {
        if !self.contrast_open {
            return;
        }
        let mut capture = self.capture.take();
        let max_undo_steps = self.options.undo_max_steps.max(1);
        let max_undo_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
        let builder = ViewportBuilder::default()
            .with_title("B&C")
            .with_position([650.0, 150.0])
            .with_inner_size([340.0, 290.0]);
        let contrast_id = ViewportId::from_hash_of("contrast");
        let (close, panel_action) = {
            let mut active = self.images.iter_mut().find(|i| Some(i.id) == self.active);
            let hist_bins: Vec<u64> = if let Some(image) = active.as_deref() {
                histogram_with(image.plane(), None, 64, None)
                    .map(|h| h.counts)
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let bc_set = &mut self.bc_set_range;
            ctx.show_viewport_immediate(contrast_id, builder, |ui, _| {
                panel_background(ui);
                let act = if let Some(image) = active.as_deref_mut() {
                    let title = image.title();
                    let (mut low, mut high) = image.contrast.levels();
                    let max_limit = contrast_max_limit(image.plane());
                    let a = dialogs::show_bc_panel(
                        ui,
                        Some(&title),
                        &hist_bins,
                        &mut low,
                        &mut high,
                        max_limit,
                        bc_set,
                    );
                    match a {
                        dialogs::BcPanelAction::Changed { low, high } => {
                            image.contrast = Contrast::from_levels(low, high);
                            if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                                *slot = image.contrast;
                            }
                            update_texture(ui.ctx(), image);
                        }
                        dialogs::BcPanelAction::Auto => {
                            let (lo, hi) = Contrast::for_plane(image.plane()).levels();
                            image.contrast = Contrast::from_levels(lo, hi);
                            if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                                *slot = image.contrast;
                            }
                            update_texture(ui.ctx(), image);
                        }
                        dialogs::BcPanelAction::Reset => {
                            image.contrast = image.original_contrast;
                            if let Some(slot) = image.channel_contrasts.get_mut(image.channel) {
                                *slot = image.contrast;
                            }
                            update_texture(ui.ctx(), image);
                        }
                        dialogs::BcPanelAction::Apply | dialogs::BcPanelAction::None => {}
                    }
                    a
                } else {
                    let (mut lo, mut hi) = (0u16, 255u16);
                    let _ = dialogs::show_bc_panel(ui, None, &[], &mut lo, &mut hi, 255, bc_set);
                    dialogs::BcPanelAction::None
                };
                automation::attach_capture(&mut capture, ui, contrast_id);
                (ui.input(|input| input.viewport().close_requested()), act)
            })
        };
        if matches!(panel_action, dialogs::BcPanelAction::Apply)
            && let Some(image) = self.active_image()
            && let Ok(applied) = apply_bc_to_plane(image.plane(), image.contrast)
        {
            let full = contrast_max_limit(&applied);
            image.replace_planes_capped(
                vec![(image.current(), applied)],
                false,
                max_undo_steps,
                max_undo_bytes,
            );
            image.contrast = Contrast::from_levels(0, full);
            image.original_contrast = image.contrast;
            update_texture(ctx, image);
        }
        self.capture = capture;
        self.contrast_open = !close;
    }

    fn channels_tool(&mut self, ctx: &Context) {
        if !self.channels_tool_open {
            return;
        }
        let mut capture = self.capture.take();
        let builder = ViewportBuilder::default()
            .with_title("Channels")
            .with_position([650.0, 310.0])
            .with_inner_size([310.0, 340.0]);
        let channels_id = ViewportId::from_hash_of("channels");
        let mut open_edit_lut = None;
        let close = {
            let mut active = self.images.iter_mut().find(|i| Some(i.id) == self.active);
            ctx.show_viewport_immediate(channels_id, builder, |ui, _| {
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
                                .selectable_label(
                                    image.color_mode == ColorMode::Composite,
                                    "Composite",
                                )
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
                                let lut_name = image.channel_luts[c].label().to_owned();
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
                        .cloned()
                        .unwrap_or_default();
                    ui.horizontal_wrapped(|ui| {
                        for id in [
                            LutId::Grays,
                            LutId::Invert,
                            LutId::Fire,
                            LutId::Red,
                            LutId::Green,
                            LutId::Blue,
                            LutId::Cyan,
                            LutId::Magenta,
                            LutId::Yellow,
                        ] {
                            let choice = LutChoice::Builtin(id);
                            if ui
                                .selectable_label(active_lut == choice, id.label())
                                .clicked()
                            {
                                image.channel_luts[image.channel] = choice.clone();
                                if image.color_mode == ColorMode::Grayscale {
                                    image.color_mode = ColorMode::Color;
                                }
                                image.lut = choice;
                                changed = true;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("channels_all_luts")
                            .selected_text(active_lut.label())
                            .show_ui(ui, |ui| {
                                for id in LutId::ALL {
                                    let choice = LutChoice::Builtin(*id);
                                    if ui
                                        .selectable_label(active_lut == choice, id.label())
                                        .clicked()
                                    {
                                        image.channel_luts[image.channel] = choice.clone();
                                        if image.color_mode == ColorMode::Grayscale {
                                            image.color_mode = ColorMode::Color;
                                        }
                                        image.lut = choice;
                                        changed = true;
                                    }
                                }
                            });
                        if ui.button("Edit LUT…").clicked() {
                            open_edit_lut = Some(match active_lut {
                                LutChoice::Builtin(id) => id,
                                LutChoice::Custom { .. } => LutId::Grays,
                            });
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
            })
        };
        if let Some(id) = open_edit_lut {
            self.open_extended_for_active(dialogs::ExtendedDialog::new_edit_lut(id));
        }
        self.capture = capture;
        self.channels_tool_open = !close;
    }

    fn create_image(&mut self, ctx: &Context) {
        let settings = self.new_image.as_mut().expect("open New Image form");
        let builder = ViewportBuilder::default()
            .with_title("New Image")
            .with_inner_size([340.0, 265.0])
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
                egui::ComboBox::from_label("Fill With")
                    .selected_text(settings.fill_preset.label())
                    .show_ui(ui, |ui| {
                        for preset in [
                            NewImageFill::Black,
                            NewImageFill::White,
                            NewImageFill::Ramp,
                            NewImageFill::Random,
                            NewImageFill::Custom,
                        ] {
                            ui.selectable_value(&mut settings.fill_preset, preset, preset.label());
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
                ui.add(
                    egui::DragValue::new(&mut settings.slices)
                        .range(1..=4096)
                        .prefix("Slices "),
                );
                if settings.fill_preset == NewImageFill::Custom {
                    ui.add(egui::DragValue::new(&mut settings.fill).prefix("Fill "));
                }
                (
                    ui.input(|input| input.viewport().close_requested()),
                    ui.button("Create").clicked(),
                )
            });
        if create {
            let settings = self.new_image.take().unwrap();
            match build_new_image_stack(&settings) {
                Ok(stack) => {
                    let contrast = Contrast::for_stack(&stack);
                    self.add_image(
                        ctx,
                        Opened {
                            source: PathBuf::new(),
                            title: Some(settings.title),
                            stack,
                            roi: None,
                            contrast,
                        },
                    );
                }
                Err(error) => self.report(Err(error)),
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
            Update,
            Restore,
            Delete,
            Measure,
            MultiMeasure,
            Deselect,
            Sort,
            Combine(SelectionCombineOp),
            Open,
            Save,
            Flatten,
        }
        let builder = ViewportBuilder::default()
            .with_title("ROI Manager")
            .with_position([880.0, 155.0])
            .with_inner_size([360.0, 420.0]);
        let has_image = self.active.is_some();
        let has_multi = self.roi_entries.len() >= 2;
        let mut capture = self.capture.take();
        let roi_id = ViewportId::from_hash_of("roi manager");
        let (closed, action) = ctx.show_viewport_immediate(roi_id, builder, |ui, _| {
            panel_background(ui);
            let mut action = None;
            ui.horizontal(|ui| {
                for (label, command, enabled) in [
                    ("Add", ManagerAction::Add, has_image),
                    (
                        "Update",
                        ManagerAction::Update,
                        has_image && self.roi_selected.is_some(),
                    ),
                    (
                        "Restore",
                        ManagerAction::Restore,
                        has_image && self.roi_selected.is_some(),
                    ),
                    ("Delete", ManagerAction::Delete, self.roi_selected.is_some()),
                ] {
                    if ui.add_enabled(enabled, Button::new(label)).clicked() {
                        action = Some(command);
                    }
                }
            });
            ui.horizontal(|ui| {
                for (label, command, enabled) in [
                    (
                        "Measure",
                        ManagerAction::Measure,
                        has_image && !self.roi_entries.is_empty(),
                    ),
                    (
                        "Multi Measure",
                        ManagerAction::MultiMeasure,
                        has_image && !self.roi_entries.is_empty(),
                    ),
                    (
                        "Deselect",
                        ManagerAction::Deselect,
                        self.roi_selected.is_some(),
                    ),
                    ("Sort", ManagerAction::Sort, self.roi_entries.len() >= 2),
                ] {
                    if ui.add_enabled(enabled, Button::new(label)).clicked() {
                        action = Some(command);
                    }
                }
            });
            ui.horizontal(|ui| {
                for (label, op) in [
                    ("OR", SelectionCombineOp::Or),
                    ("AND", SelectionCombineOp::And),
                    ("XOR", SelectionCombineOp::Xor),
                ] {
                    if ui
                        .add_enabled(has_multi && has_image, Button::new(label))
                        .clicked()
                    {
                        action = Some(ManagerAction::Combine(op));
                    }
                }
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
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.roi_show_all, "Show All");
                ui.checkbox(&mut self.roi_show_labels, "Labels");
                if ui.add_enabled(has_image, Button::new("Flatten")).clicked() {
                    action = Some(ManagerAction::Flatten);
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
            Some(ManagerAction::Update) => {
                if let Some(idx) = self.roi_selected
                    && let Some(img) = self.images.iter().find(|i| Some(i.id) == self.active)
                    && let Some(sel) = img.selection()
                {
                    let pos = [
                        (img.channel + 1) as u32,
                        (img.slice + 1) as u32,
                        (img.frame + 1) as u32,
                    ];
                    self.roi_entries[idx].selection = sel;
                    self.roi_entries[idx].position = pos;
                }
            }
            Some(ManagerAction::Deselect) => {
                self.roi_selected = None;
                if let Some(img) = self.active_image() {
                    img.roi = None;
                    img.selection = None;
                }
            }
            Some(ManagerAction::Sort) => {
                self.roi_entries.sort_by(|a, b| a.name.cmp(&b.name));
                self.roi_selected = (!self.roi_entries.is_empty()).then_some(0);
            }
            Some(ManagerAction::Combine(op)) => {
                if let Some((w, h)) = self
                    .images
                    .iter()
                    .find(|i| Some(i.id) == self.active)
                    .map(|img| (img.plane().width(), img.plane().height()))
                {
                    let mut combined: Option<Selection> = None;
                    for entry in &self.roi_entries {
                        combined = match combined {
                            None => Some(entry.selection.clone()),
                            Some(ref acc) => combine_selections(acc, &entry.selection, op, w, h),
                        };
                        if combined.is_none() {
                            break;
                        }
                    }
                    if let Some(sel) = combined {
                        if let Some(img) = self.active_image() {
                            img.set_selection(sel);
                        }
                    } else {
                        self.report(Err("ROI combination produced an empty selection".into()));
                    }
                }
            }
            Some(ManagerAction::Delete) => {
                if let Some(index) = self.roi_selected.take() {
                    self.roi_entries.remove(index);
                    if !self.roi_entries.is_empty() {
                        self.roi_selected = Some(index.min(self.roi_entries.len() - 1));
                    }
                }
            }
            Some(ManagerAction::Restore | ManagerAction::Measure | ManagerAction::MultiMeasure) => {
                let is_measure = matches!(
                    action,
                    Some(ManagerAction::Measure | ManagerAction::MultiMeasure)
                );
                let entries: Vec<_> = if matches!(action, Some(ManagerAction::MultiMeasure)) {
                    let slices = self
                        .images
                        .iter()
                        .find(|i| Some(i.id) == self.active)
                        .map_or(1, |i| i.stack.axes.slices.max(1));
                    let mut expanded = Vec::new();
                    for z in 1..=slices {
                        for entry in &self.roi_entries {
                            let mut e = entry.clone();
                            e.position[1] = z as u32;
                            expanded.push(e);
                        }
                    }
                    expanded
                } else if is_measure {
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
                    if is_measure {
                        self.measure();
                    }
                }
            }
            Some(ManagerAction::Flatten) => {
                let entries = self.roi_entries.clone();
                let col = self.options.selection_color;
                let lw = self.options.line_width.max(1);
                if let Some(img) = self.active_image() {
                    for entry in entries {
                        img.overlay.push(OverlayItem::Roi {
                            selection: entry.selection,
                            stroke: col,
                            width: lw,
                            fill: None,
                            label: Some(entry.name),
                        });
                    }
                }
                self.flatten_active_overlay(ctx);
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
            .with_inner_size([620.0, 265.0]);
        let mut capture = self.capture.take();
        let results_id = ViewportId::from_hash_of("results");
        let (close, save, summarize, clear, dist) =
            ctx.show_viewport_immediate(results_id, builder, |ui, _| {
                panel_background(ui);
                let mut save = false;
                let mut summarize = false;
                let mut clear = false;
                let mut dist = false;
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
                        if ui
                            .add_enabled(!self.results.is_empty(), Button::new("Clear"))
                            .clicked()
                        {
                            clear = true;
                            ui.close();
                        }
                    });
                    ui.menu_button("Results", |ui| {
                        if ui
                            .add_enabled(!self.results.is_empty(), Button::new("Summarize"))
                            .clicked()
                        {
                            summarize = true;
                            ui.close();
                        }
                        if ui
                            .add_enabled(!self.results.is_empty(), Button::new("Distribution…"))
                            .clicked()
                        {
                            dist = true;
                            ui.close();
                        }
                        if ui
                            .add_enabled(!self.results.is_empty(), Button::new("Clear Results"))
                            .clicked()
                        {
                            clear = true;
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
                                ("Median", columns.median),
                                ("Mode", columns.mode),
                                ("%Area", columns.area_fraction),
                                ("IntDen", columns.int_den),
                                ("Length", columns.length),
                                ("Perimeter", columns.perimeter),
                                ("Circularity", columns.circularity),
                                ("Feret", columns.feret),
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
                                        row.median.map(|v| format!("{v:.3}")).unwrap_or_default(),
                                        columns.median,
                                    ),
                                    (
                                        row.mode.map(|v| format!("{v:.3}")).unwrap_or_default(),
                                        columns.mode,
                                    ),
                                    (
                                        row.area_fraction
                                            .map(|v| format!("{v:.2}"))
                                            .unwrap_or_default(),
                                        columns.area_fraction,
                                    ),
                                    (
                                        row.int_den.map(|v| format!("{v:.3}")).unwrap_or_default(),
                                        columns.int_den,
                                    ),
                                    (
                                        row.length
                                            .map(|length| format!("{length:.3}"))
                                            .unwrap_or_default(),
                                        columns.length,
                                    ),
                                    (
                                        row.perimeter
                                            .map(|perimeter| format!("{perimeter:.3}"))
                                            .unwrap_or_default(),
                                        columns.perimeter,
                                    ),
                                    (
                                        row.circularity
                                            .map(|circularity| format!("{circularity:.3}"))
                                            .unwrap_or_default(),
                                        columns.circularity,
                                    ),
                                    (
                                        row.feret.map(|v| format!("{v:.3}")).unwrap_or_default(),
                                        columns.feret,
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
                    let text = format_results_tsv(&self.results[a.min(b)..=a.max(b)], self.columns);
                    ui.ctx().copy_text(text);
                }
                automation::attach_capture(&mut capture, ui, results_id);
                (
                    ui.input(|input| input.viewport().close_requested()),
                    save,
                    summarize,
                    clear,
                    dist,
                )
            });
        self.capture = capture;
        self.results_open = !close;
        if summarize {
            self.summarize_results();
        }
        if clear {
            self.results.clear();
            self.selected = None;
        }
        if dist {
            self.open_extended_for_active(dialogs::ExtendedDialog::new_distribution());
        }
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

    fn render_extended_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.extended_dialog.take() else {
            return;
        };
        let open_titles: Vec<String> = self.images.iter().map(ImageWindow::title).collect();
        let active_dims = self
            .extended_dialog_image
            .and_then(|id| self.images.iter().find(|i| i.id == id))
            .or_else(|| self.images.iter().find(|i| Some(i.id) == self.active))
            .map(|i| {
                (
                    i.plane().width(),
                    i.plane().height(),
                    i.stack.axes.channels,
                    i.stack.axes.slices,
                    i.stack.axes.frames,
                )
            });
        let title = dialog.title();
        let size = dialog.default_size();
        let dlg_id = ViewportId::from_hash_of("extended dialog");
        let outcome = ctx.show_viewport_immediate(
            dlg_id,
            ViewportBuilder::default()
                .with_title(title)
                .with_inner_size(size)
                .with_position([580.0, 145.0]),
            |ui, _| {
                panel_background(ui);
                let out = dialogs::show_extended_dialog(ui, &mut dialog, &open_titles, active_dims);
                if ui.input(|i| i.viewport().close_requested()) {
                    dialogs::DialogOutcome::Close
                } else {
                    out
                }
            },
        );
        match outcome {
            dialogs::DialogOutcome::None => {
                self.extended_dialog = Some(dialog);
            }
            dialogs::DialogOutcome::Close => {
                self.extended_dialog_image = None;
            }
            dialogs::DialogOutcome::Apply(apply) => {
                self.extended_dialog_image = None;
                self.apply_extended_dialog(ctx, apply);
            }
        }
    }

    fn render_tool_windows(&mut self, ctx: &Context) {
        if self.info_window.open {
            let mut open = true;
            let title = if self.info_window.title.is_empty() {
                "Image Info".to_owned()
            } else {
                self.info_window.title.clone()
            };
            let id = ViewportId::from_hash_of("info window");
            let mut info = std::mem::take(&mut self.info_window);
            let close = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([420.0, 340.0])
                    .with_position([660.0, 160.0]),
                |ui, _| {
                    panel_background(ui);
                    let _ = dialogs::show_info_window(ui, &mut info);
                    ui.input(|i| i.viewport().close_requested()) || !info.open
                },
            );
            open &= !close;
            info.open = open;
            self.info_window = info;
        }

        if self.log_window.open {
            let id = ViewportId::from_hash_of("log window");
            let mut log = std::mem::take(&mut self.log_window);
            let (close, act) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Log")
                    .with_inner_size([460.0, 280.0])
                    .with_position([640.0, 420.0]),
                |ui, _| {
                    panel_background(ui);
                    let a = dialogs::show_log_window(ui, &mut log);
                    (ui.input(|i| i.viewport().close_requested()), a)
                },
            );
            log.open = !close;
            let save_body =
                matches!(act, dialogs::LogWindowAction::SaveToFile).then(|| log.entries.join("\n"));
            self.log_window = log;
            if let Some(body) = save_body
                && let Some(path) = self
                    .chooser("Save Log")
                    .add_filter("Log", &["txt", "log"])
                    .set_file_name("Log.txt")
                    .save_file()
            {
                let _ = std::fs::write(&path, body);
            }
        }

        if self.macro_editor.open {
            let id = ViewportId::from_hash_of("macro editor");
            let mut ed = std::mem::take(&mut self.macro_editor);
            let title = format!("Editor: {}", ed.title);
            let (close, act) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([520.0, 390.0])
                    .with_position([520.0, 180.0]),
                |ui, _| {
                    panel_background(ui);
                    let a = dialogs::show_macro_editor(ui, &mut ed);
                    (ui.input(|i| i.viewport().close_requested()), a)
                },
            );
            ed.open = !close;
            self.macro_editor = ed;
            match act {
                dialogs::MacroEditorAction::Run => {
                    let code = self.macro_editor.code.clone();
                    if self.macro_editor.is_extension {
                        self.run_extension_json(ctx, &code);
                    } else {
                        let res = self.execute_macro_source(ctx, &code);
                        let (Ok(msg) | Err(msg)) = &res;
                        self.macro_editor.last_output = msg.clone();
                        self.report(res);
                    }
                }
                dialogs::MacroEditorAction::OpenFile => {
                    if let Some(path) = self
                        .chooser("Open Script")
                        .add_filter("Macro / JSON", &["ijm", "txt", "json"])
                        .pick_file()
                        && let Ok(text) = std::fs::read_to_string(&path)
                    {
                        self.macro_editor.title = filename(&path);
                        self.macro_editor.code = text;
                        self.macro_editor.is_extension = path
                            .extension()
                            .and_then(|s| s.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
                    }
                }
                dialogs::MacroEditorAction::SaveFile => {
                    if let Some(path) = self
                        .chooser("Save Script")
                        .add_filter("Macro / JSON", &["ijm", "txt", "json"])
                        .set_file_name(&self.macro_editor.title)
                        .save_file()
                    {
                        let _ = std::fs::write(&path, &self.macro_editor.code);
                    }
                }
                dialogs::MacroEditorAction::LoadExample(idx) => {
                    if let Some(&(name, body)) = macro_engine::EXAMPLES.get(idx) {
                        self.macro_editor.title = name.to_owned();
                        self.macro_editor.code = (*body).to_owned();
                        self.macro_editor.is_extension = body.trim_start().starts_with('{');
                    }
                }
                dialogs::MacroEditorAction::None => {}
            }
        }

        if self.macro_recorder.open {
            let id = ViewportId::from_hash_of("macro recorder");
            let mut rec = std::mem::take(&mut self.macro_recorder);
            let (close, act) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Recorder")
                    .with_inner_size([460.0, 260.0])
                    .with_position([520.0, 440.0]),
                |ui, _| {
                    panel_background(ui);
                    let a = dialogs::show_macro_recorder(ui, &mut rec);
                    (ui.input(|i| i.viewport().close_requested()), a)
                },
            );
            rec.open = !close;
            self.macro_recorder = rec;
            match act {
                dialogs::MacroRecorderAction::CreateMacro => {
                    self.macro_editor.title = "Recorded.ijm".into();
                    self.macro_editor.code = self.macro_recorder.script();
                    self.macro_editor.is_extension = false;
                    self.macro_editor.open = true;
                }
                dialogs::MacroRecorderAction::RunRecorded => {
                    let script = self.macro_recorder.script();
                    let res = self.execute_macro_source(ctx, &script);
                    self.report(res);
                }
                dialogs::MacroRecorderAction::None => {}
            }
        }

        if self.command_finder.open {
            let id = ViewportId::from_hash_of("command finder");
            let mut finder = std::mem::take(&mut self.command_finder);
            let (close, chosen) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Command Finder")
                    .with_inner_size([560.0, 390.0])
                    .with_position([420.0, 140.0]),
                |ui, _| {
                    panel_background(ui);
                    let c = dialogs::show_command_finder(ui, &mut finder);
                    let cl = ui.input(|i| i.viewport().close_requested()) || !finder.open;
                    (cl, c)
                },
            );
            finder.open = !close;
            self.command_finder = finder;
            if let Some(cmd_id) = chosen {
                self.command_finder.open = false;
                if let Some(act) = command_id_to_action(cmd_id) {
                    self.perform_with_recording(ctx, act);
                }
            }
        }

        if self.memory_monitor.open {
            let id = ViewportId::from_hash_of("memory monitor");
            let cur_mib = self.total_memory_mib();
            let undo_mib = self.undo_memory_mib();
            let max_mib = self.options.undo_max_mib;
            let mut mem = std::mem::take(&mut self.memory_monitor);
            let (close, act) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Memory Monitor")
                    .with_inner_size([380.0, 210.0])
                    .with_position([720.0, 140.0]),
                |ui, _| {
                    panel_background(ui);
                    let a = dialogs::show_memory_monitor(ui, &mut mem, cur_mib, undo_mib, max_mib);
                    (ui.input(|i| i.viewport().close_requested()), a)
                },
            );
            mem.open = !close;
            self.memory_monitor = mem;
            match act {
                dialogs::MemoryMonitorAction::ClearUndoHistory => {
                    for img in &mut self.images {
                        img.clear_history();
                    }
                    self.memory_monitor.push_sample(self.total_memory_mib());
                }
                dialogs::MemoryMonitorAction::SampleNow => {
                    self.memory_monitor.push_sample(self.total_memory_mib());
                }
                dialogs::MemoryMonitorAction::None => {}
            }
        }

        if self.pixel_inspector.open {
            let id = ViewportId::from_hash_of("pixel inspector");
            let active_plane = self
                .images
                .iter()
                .find(|i| Some(i.id) == self.active)
                .map(|i| i.plane().clone());
            let mut insp = self.pixel_inspector.clone();
            let close = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Pixel Inspector")
                    .with_inner_size([380.0, 280.0])
                    .with_position([760.0, 220.0]),
                |ui, _| {
                    panel_background(ui);
                    dialogs::show_pixel_inspector(ui, &mut insp, active_plane.as_ref());
                    ui.input(|i| i.viewport().close_requested())
                },
            );
            insp.open = !close;
            self.pixel_inspector = insp;
        }

        if self.sync_windows.open {
            let id = ViewportId::from_hash_of("sync windows");
            let titles: Vec<String> = self.images.iter().map(ImageWindow::title).collect();
            let mut sync = std::mem::take(&mut self.sync_windows);
            let close = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Synchronize Windows")
                    .with_inner_size([320.0, 290.0])
                    .with_position([780.0, 240.0]),
                |ui, _| {
                    panel_background(ui);
                    dialogs::show_sync_windows(ui, &mut sync, &titles);
                    ui.input(|i| i.viewport().close_requested())
                },
            );
            sync.open = !close;
            self.sync_windows = sync;
        }

        if self.cell_counter.open {
            let id = ViewportId::from_hash_of("cell counter");
            let mut cc = std::mem::take(&mut self.cell_counter);
            let (close, act) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Cell Counter")
                    .with_inner_size([320.0, 320.0])
                    .with_position([760.0, 300.0]),
                |ui, _| {
                    panel_background(ui);
                    let a = dialogs::show_cell_counter(ui, &mut cc);
                    (ui.input(|i| i.viewport().close_requested()), a)
                },
            );
            cc.open = !close;
            self.cell_counter = cc;
            match act {
                dialogs::CellCounterAction::Measure => {
                    let counts = self.cell_counter.counts.clone();
                    let title = self
                        .images
                        .iter()
                        .find(|i| Some(i.id) == self.active)
                        .map_or_else(|| "CellCounter".into(), ImageWindow::title);
                    for kind in 1..=8usize {
                        let cnt = counts.iter().filter(|&&(t, _, _, _)| t == kind).count() as u64;
                        if cnt > 0 {
                            self.results.push(ResultsRow {
                                source: PathBuf::new(),
                                title: format!("{title} Type {kind}"),
                                measurement: imagejrs_core::IntensityMeasurement {
                                    roi: RectRoi {
                                        x0: 0,
                                        y0: 0,
                                        x1: 0,
                                        y1: 0,
                                    },
                                    count: cnt,
                                    sum: cnt as f64,
                                    mean: kind as f64,
                                    min: kind as f64,
                                    max: kind as f64,
                                    std_dev: 0.0,
                                },
                                area: cnt as f64,
                                area_unit: "markers".into(),
                                ..Default::default()
                            });
                        }
                    }
                    self.results_open = true;
                }
                dialogs::CellCounterAction::ExportCsv => {
                    if let Some(path) = self
                        .chooser("Export Cell Counter CSV")
                        .add_filter("CSV", &["csv"])
                        .set_file_name("cell_counts.csv")
                        .save_file()
                    {
                        use std::fmt::Write;
                        let mut csv = String::from("type,x,y,slice\n");
                        for &(t, x, y, z) in &self.cell_counter.counts {
                            let _ = writeln!(csv, "{t},{x},{y},{z}");
                        }
                        let _ = std::fs::write(&path, csv);
                    }
                }
                _ => {}
            }
        }

        if self.shortcuts.open {
            let id = ViewportId::from_hash_of("shortcuts window");
            let mut sc = std::mem::take(&mut self.shortcuts);
            let (close, act) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Keyboard Shortcuts")
                    .with_inner_size([520.0, 380.0])
                    .with_position([460.0, 160.0]),
                |ui, _| {
                    panel_background(ui);
                    let a = dialogs::show_shortcuts_window(ui, &mut sc);
                    let cl = ui.input(|i| i.viewport().close_requested()) || !sc.open;
                    (cl, a)
                },
            );
            sc.open = !close;
            self.shortcuts = sc;
            match act {
                dialogs::ShortcutsWindowAction::AddShortcut => {
                    self.open_extended_for_active(dialogs::ExtendedDialog::new_shortcut_add(false));
                }
                dialogs::ShortcutsWindowAction::RemoveCustom(idx) => {
                    if idx < self.shortcuts.custom_bindings.len() {
                        self.shortcuts.custom_bindings.remove(idx);
                    }
                }
                dialogs::ShortcutsWindowAction::None => {}
            }
        }

        if let Some((img_id, pos, mut text)) = self.text_tool_pending.take() {
            let id = ViewportId::from_hash_of("text tool prompt");
            let (close, add_overlay, draw_flat) = ctx.show_viewport_immediate(
                id,
                ViewportBuilder::default()
                    .with_title("Text Tool")
                    .with_inner_size([320.0, 130.0])
                    .with_position([480.0, 220.0]),
                |ui, _| {
                    panel_background(ui);
                    ui.label(format!("Insert text at ({:.0}, {:.0}):", pos[0], pos[1]));
                    ui.text_edit_singleline(&mut text);
                    let (mut ao, mut df, mut cancel) = (false, false, false);
                    ui.horizontal(|ui| {
                        ao = ui.button("Add to Overlay").clicked();
                        df = ui.button("Draw onto Image").clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                    (
                        ui.input(|i| i.viewport().close_requested()) || cancel,
                        ao,
                        df,
                    )
                },
            );
            if add_overlay && !text.is_empty() {
                let scale = self.options.font_scale.max(1);
                let color = self.options.fg_color;
                if let Some(img) = self.images.iter_mut().find(|i| i.id == img_id) {
                    img.overlay.push(OverlayItem::Text {
                        pos,
                        text,
                        scale,
                        color,
                    });
                    img.overlay.visible = true;
                    ctx.request_repaint_of(img.id);
                }
            } else if draw_flat && !text.is_empty() {
                let scale = self.options.font_scale.max(1);
                let color = self.options.fg_color;
                let max_steps = self.options.undo_max_steps.max(1);
                let max_bytes = self.options.undo_max_mib.saturating_mul(1024 * 1024);
                if let Some(img) = self.images.iter_mut().find(|i| i.id == img_id) {
                    let mut plane = img.plane().clone();
                    draw_bitmap_text(
                        &mut plane,
                        pos[0].round().max(0.0) as u32,
                        pos[1].round().max(0.0) as u32,
                        &text,
                        scale,
                        color,
                    );
                    img.replace_planes_capped(
                        vec![(img.current(), plane)],
                        false,
                        max_steps,
                        max_bytes,
                    );
                    update_texture(ctx, img);
                }
            } else if !close {
                self.text_tool_pending = Some((img_id, pos, text));
            }
        }
    }
}

#[derive(Default)]
struct CanvasToolEvent {
    plane_changed: bool,
    ortho_click: Option<(u32, u32)>,
    text_click: Option<[f64; 2]>,
    picked_color: Option<([u8; 3], bool)>,
    point_placed: Option<[u32; 2]>,
    status_msg: Option<String>,
}

fn to_canvas_overlay_item(
    item: &OverlayItem,
    cal: Option<&Calibration>,
    lut: &LutChoice,
) -> Option<CanvasOverlayItem> {
    match item {
        OverlayItem::Roi {
            selection,
            stroke,
            width,
            fill,
            label,
        } => Some(CanvasOverlayItem::Roi {
            selection: selection.clone(),
            stroke: *stroke,
            width: *width,
            fill: *fill,
            label: label.clone(),
        }),
        OverlayItem::Text {
            pos,
            text,
            scale,
            color,
        } => Some(CanvasOverlayItem::Text {
            pos: *pos,
            text: text.clone(),
            scale: *scale,
            color: *color,
        }),
        OverlayItem::Arrow {
            start,
            end,
            width,
            head_size,
            color,
        } => Some(CanvasOverlayItem::Arrow {
            start: *start,
            end: *end,
            width: *width,
            head_size: *head_size,
            color: *color,
        }),
        OverlayItem::ScaleBar(options) => {
            let (pixel_width, unit) = cal.map_or((1.0, "px".to_owned()), |c| {
                (
                    c.pixel_size().0,
                    if c.unit.is_empty() {
                        "px".to_owned()
                    } else {
                        c.unit.clone()
                    },
                )
            });
            Some(CanvasOverlayItem::ScaleBar {
                options: options.clone(),
                pixel_width,
                unit,
            })
        }
        OverlayItem::CalibrationBar { min, max, location } => {
            Some(CanvasOverlayItem::CalibrationBar {
                min: *min,
                max: *max,
                location: *location,
                lut: lut_choice_to_canvas(lut),
            })
        }
        OverlayItem::Grid {
            style,
            area_per_point,
            color,
        } => {
            let style = match style {
                state::GridStyle::Lines => CanvasGridStyle::Lines,
                state::GridStyle::Crosses => CanvasGridStyle::Crosses,
                state::GridStyle::Points => CanvasGridStyle::Points,
                state::GridStyle::HorizontalLines => CanvasGridStyle::HorizontalLines,
            };
            Some(CanvasOverlayItem::Grid {
                style,
                area_per_point: *area_per_point,
                color: *color,
            })
        }
        OverlayItem::ImageOverlay { .. } => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_pointer_tool_events(
    active_tool: ActiveTool,
    image: &mut ImageWindow,
    ui: &Ui,
    output: &crate::canvas::CanvasOutput,
    options: &DesktopOptions,
    max_undo_steps: usize,
    max_undo_bytes: usize,
    paint_last_point: &mut Option<(ViewportId, [f64; 2])>,
    paint_undo_pushed: &mut bool,
    arrow_drag_start: &mut Option<(ViewportId, [f64; 2])>,
    brush_sel_active: &mut bool,
    evt: &mut CanvasToolEvent,
) {
    let plane = image.plane();
    let pw = plane.width();
    let ph = plane.height();
    if pw == 0 || ph == 0 || output.image.width() <= 0.0 || output.image.height() <= 0.0 {
        return;
    }
    let to_img_f = |pos: egui::Pos2| -> [f64; 2] {
        let rel = (pos - output.image.min) / output.image.size();
        [
            (f64::from(rel.x) * f64::from(pw)).clamp(0.0, f64::from(pw.saturating_sub(1))),
            (f64::from(rel.y) * f64::from(ph)).clamp(0.0, f64::from(ph.saturating_sub(1))),
        ]
    };
    let to_img_u = |pos: egui::Pos2| -> [u32; 2] {
        let p = to_img_f(pos);
        [p[0].floor() as u32, p[1].floor() as u32]
    };

    let (click_pos, alt_held, primary_down, drag_pos, released) = ui.input(|i| {
        let click = i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } if output.image.contains(*pos) => Some(*pos),
            _ => None,
        });
        let rel = i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                }
            )
        });
        (
            click,
            i.modifiers.alt,
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            rel,
        )
    });

    if let Some(pos) = click_pos {
        let [px, py] = to_img_u(pos);
        evt.ortho_click = Some((px, py));
    }

    match active_tool {
        ActiveTool::Wand => {
            if let Some(pos) = click_pos {
                let seed = to_img_u(pos);
                if let Some(sel) =
                    wand_trace(plane, seed, options.wand_tolerance, options.wand_mode)
                {
                    image.set_selection(sel);
                } else {
                    evt.status_msg = Some("Wand found no matching region".into());
                }
            }
        }
        ActiveTool::Text => {
            if let Some(pos) = click_pos {
                evt.text_click = Some(to_img_f(pos));
            }
        }
        ActiveTool::ColorPicker => {
            if let Some(pos) = click_pos {
                let [px, py] = to_img_u(pos);
                if let Some(sample) = plane.sample(px, py) {
                    let rgb = pixel_to_rgb8(plane, sample);
                    evt.picked_color = Some((rgb, alt_held));
                }
            }
        }
        ActiveTool::FloodFill => {
            if let Some(pos) = click_pos {
                let seed = to_img_u(pos);
                let mut filled = plane.clone();
                flood_fill(
                    &mut filled,
                    seed,
                    options.flood_tolerance,
                    options.flood_eight_connected,
                    options.fg_color,
                );
                image.replace_planes_capped(
                    vec![(image.current(), filled)],
                    false,
                    max_undo_steps,
                    max_undo_bytes,
                );
                update_texture(ui.ctx(), image);
            }
        }
        ActiveTool::Paintbrush => {
            if let Some(pos) = click_pos {
                let p = to_img_f(pos);
                let mut painted = plane.clone();
                if !*paint_undo_pushed {
                    image.replace_planes_capped(
                        vec![(image.current(), painted.clone())],
                        false,
                        max_undo_steps,
                        max_undo_bytes,
                    );
                    *paint_undo_pushed = true;
                }
                paint_brush_stroke(&mut painted, p, p, options.brush_radius, options.fg_color);
                let idx = image.current();
                let _ = image.stack.replace_plane(idx, painted);
                *paint_last_point = Some((image.id, p));
                update_texture(ui.ctx(), image);
            } else if primary_down
                && let Some((pid, prev)) = *paint_last_point
                && pid == image.id
                && let Some(cur_pos) = drag_pos
            {
                let cur = to_img_f(cur_pos);
                let mut painted = plane.clone();
                paint_brush_stroke(
                    &mut painted,
                    prev,
                    cur,
                    options.brush_radius,
                    options.fg_color,
                );
                let idx = image.current();
                let _ = image.stack.replace_plane(idx, painted);
                *paint_last_point = Some((image.id, cur));
                update_texture(ui.ctx(), image);
            }
            if released {
                *paint_last_point = None;
                *paint_undo_pushed = false;
            }
        }
        ActiveTool::Arrow => {
            if let Some(pos) = click_pos {
                *arrow_drag_start = Some((image.id, to_img_f(pos)));
            } else if let Some((aid, start)) = *arrow_drag_start
                && aid == image.id
            {
                if released {
                    let end = drag_pos.map(to_img_f).unwrap_or(start);
                    image.overlay.push(OverlayItem::Arrow {
                        start,
                        end,
                        width: options.arrow_width.max(1),
                        head_size: options.arrow_head_size,
                        color: options.arrow_color,
                    });
                    image.overlay.visible = true;
                    *arrow_drag_start = None;
                    ui.ctx().request_repaint_of(image.id);
                } else if let Some(cur_pos) = drag_pos {
                    let end = to_img_f(cur_pos);
                    let sx = output.image.width() / pw as f32;
                    let sy = output.image.height() / ph as f32;
                    let a = output.image.min + vec2(start[0] as f32 * sx, start[1] as f32 * sy);
                    let b = output.image.min + vec2(end[0] as f32 * sx, end[1] as f32 * sy);
                    ui.painter().arrow(
                        a,
                        b - a,
                        Stroke::new(
                            options.arrow_width.max(1) as f32,
                            Color32::from_rgb(
                                options.arrow_color[0],
                                options.arrow_color[1],
                                options.arrow_color[2],
                            ),
                        ),
                    );
                }
            }
        }
        ActiveTool::SelectionBrush => {
            if click_pos.is_some() {
                *brush_sel_active = true;
            }
            if *brush_sel_active
                && primary_down
                && let Some(cur_pos) = drag_pos
                && output.viewport.contains(cur_pos)
            {
                let [cx, cy] = to_img_f(cur_pos);
                let r = options.brush_radius.max(1.0);
                let disk = make_disk_mask_selection(pw, ph, cx, cy, r);
                if let Some(d_sel) = disk {
                    let merged = match image.selection() {
                        Some(existing) => {
                            combine_selections(&existing, &d_sel, SelectionCombineOp::Or, pw, ph)
                                .unwrap_or(d_sel)
                        }
                        None => d_sel,
                    };
                    image.set_selection(merged);
                }
            }
            if released {
                *brush_sel_active = false;
            }
        }
        _ => {
            if released {
                *paint_last_point = None;
                *paint_undo_pushed = false;
                *arrow_drag_start = None;
                *brush_sel_active = false;
            }
        }
    }
}

fn make_disk_mask_selection(w: u32, h: u32, cx: f64, cy: f64, r: f64) -> Option<Selection> {
    if w == 0 || h == 0 {
        return None;
    }
    let x0 = (cx - r).floor().max(0.0) as u32;
    let y0 = (cy - r).floor().max(0.0) as u32;
    let x1 = ((cx + r).ceil() as u32 + 1).min(w);
    let y1 = ((cy + r).ceil() as u32 + 1).min(h);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let bw = (x1 - x0) as usize;
    let bh = (y1 - y0) as usize;
    let mut mask = Vec::with_capacity(bw * bh);
    let r2 = r * r;
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = f64::from(x) - cx;
            let dy = f64::from(y) - cy;
            mask.push(dx * dx + dy * dy <= r2);
        }
    }
    Some(Selection::Mask {
        bounds: RectRoi { x0, y0, x1, y1 },
        mask,
    })
}

fn selection_angle_degrees(sel: &Selection) -> Option<f64> {
    match sel {
        Selection::Angle(pts) => Some(Selection::angle_degrees(*pts)),
        _ => None,
    }
}

fn pixel_to_rgb8(plane: &Plane, px: Pixel) -> [u8; 3] {
    match px {
        Pixel::Gray(v) => {
            let b = if plane.pixel_type() == PixelType::Gray16 {
                (v >> 8) as u8
            } else {
                v.min(255) as u8
            };
            [b, b, b]
        }
        Pixel::Float(v) => {
            let b = if v.is_finite() {
                v.clamp(0.0, 255.0).round() as u8
            } else {
                0
            };
            [b, b, b]
        }
        Pixel::Rgb(rgb) | Pixel::Rgba8([rgb @ .., _]) => rgb,
        Pixel::Rgb16([r, g, b]) | Pixel::Rgba16([r, g, b, _]) => {
            [(r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8]
        }
    }
}

fn build_new_image_stack(settings: &NewImage) -> Result<Stack, String> {
    let slices = settings.slices.max(1);
    let w = settings.width;
    let h = settings.height;
    let max_val: u16 = match settings.kind {
        PixelType::Gray8 | PixelType::Rgb8 | PixelType::Rgba8 => 255,
        PixelType::Gray16 | PixelType::Rgb16 | PixelType::Rgba16 => 65535,
        PixelType::Gray32 => 255,
    };
    let mut planes = Vec::with_capacity(slices);
    for z in 0..slices {
        let plane = match settings.fill_preset {
            NewImageFill::Black => Plane::blank(w, h, settings.kind, 0),
            NewImageFill::White => Plane::blank(w, h, settings.kind, max_val),
            NewImageFill::Custom => Plane::blank(w, h, settings.kind, settings.fill),
            NewImageFill::Ramp => {
                let denom = w.saturating_sub(1).max(1) as f64;
                let count = w as usize * h as usize;
                let samples = match settings.kind {
                    PixelType::Gray8 => Samples::Gray8(
                        (0..count)
                            .map(|i| (((i % w as usize) as f64 / denom) * 255.0).round() as u8)
                            .collect(),
                    ),
                    PixelType::Gray16 => Samples::Gray16(
                        (0..count)
                            .map(|i| (((i % w as usize) as f64 / denom) * 65535.0).round() as u16)
                            .collect(),
                    ),
                    PixelType::Gray32 => Samples::Gray32(
                        (0..count)
                            .map(|i| (((i % w as usize) as f64 / denom) * 255.0) as f32)
                            .collect(),
                    ),
                    PixelType::Rgb8 => {
                        let mut v = Vec::with_capacity(count * 3);
                        for i in 0..count {
                            let c = (((i % w as usize) as f64 / denom) * 255.0).round() as u8;
                            v.extend_from_slice(&[c, c, c]);
                        }
                        Samples::Rgb8(v)
                    }
                    PixelType::Rgb16 => {
                        let mut v = Vec::with_capacity(count * 3);
                        for i in 0..count {
                            let c = (((i % w as usize) as f64 / denom) * 65535.0).round() as u16;
                            v.extend_from_slice(&[c, c, c]);
                        }
                        Samples::Rgb16(v)
                    }
                    PixelType::Rgba8 => {
                        let mut v = Vec::with_capacity(count * 4);
                        for i in 0..count {
                            let c = (((i % w as usize) as f64 / denom) * 255.0).round() as u8;
                            v.extend_from_slice(&[c, c, c, 255]);
                        }
                        Samples::Rgba8(v)
                    }
                    PixelType::Rgba16 => {
                        let mut v = Vec::with_capacity(count * 4);
                        for i in 0..count {
                            let c = (((i % w as usize) as f64 / denom) * 65535.0).round() as u16;
                            v.extend_from_slice(&[c, c, c, 65535]);
                        }
                        Samples::Rgba16(v)
                    }
                };
                Plane::from_samples(w, h, samples)
            }
            NewImageFill::Random => {
                let mut seed = 0x517c_c1b7_2722_0a95_u64 ^ (z as u64 + 1);
                let mut next_u16 = || {
                    seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let mut x = seed;
                    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    ((x ^ (x >> 31)) >> 16) as u16
                };
                let count = w as usize * h as usize;
                let samples = match settings.kind {
                    PixelType::Gray8 => {
                        Samples::Gray8((0..count).map(|_| (next_u16() >> 8) as u8).collect())
                    }
                    PixelType::Gray16 => Samples::Gray16((0..count).map(|_| next_u16()).collect()),
                    PixelType::Gray32 => {
                        Samples::Gray32((0..count).map(|_| f32::from(next_u16() >> 8)).collect())
                    }
                    PixelType::Rgb8 => {
                        Samples::Rgb8((0..count * 3).map(|_| (next_u16() >> 8) as u8).collect())
                    }
                    PixelType::Rgb16 => {
                        Samples::Rgb16((0..count * 3).map(|_| next_u16()).collect())
                    }
                    PixelType::Rgba8 => {
                        let mut v = Vec::with_capacity(count * 4);
                        for _ in 0..count {
                            v.extend_from_slice(&[
                                (next_u16() >> 8) as u8,
                                (next_u16() >> 8) as u8,
                                (next_u16() >> 8) as u8,
                                255,
                            ]);
                        }
                        Samples::Rgba8(v)
                    }
                    PixelType::Rgba16 => {
                        let mut v = Vec::with_capacity(count * 4);
                        for _ in 0..count {
                            v.extend_from_slice(&[next_u16(), next_u16(), next_u16(), 65535]);
                        }
                        Samples::Rgba16(v)
                    }
                };
                Plane::from_samples(w, h, samples)
            }
        }
        .map_err(|e| e.to_string())?;
        planes.push(plane);
    }
    Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices,
            frames: 1,
        },
    )
    .map_err(|e| e.to_string())
}

fn apply_bc_to_plane(plane: &Plane, contrast: Contrast) -> Result<Plane, String> {
    let (low, high) = contrast.levels();
    if high <= low {
        return Err("Display max must exceed min".into());
    }
    let w = plane.width();
    let h = plane.height();
    let lo = f64::from(low);
    let span = f64::from(high - low);
    let mut samples = plane.samples().clone();
    match &mut samples {
        Samples::Gray8(v) => {
            for s in v {
                *s = (((f64::from(*s) - lo) / span).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        Samples::Gray16(v) => {
            for s in v {
                *s = (((f64::from(*s) - lo) / span).clamp(0.0, 1.0) * 65535.0).round() as u16;
            }
        }
        Samples::Gray32(v) => {
            for s in v {
                if s.is_finite() {
                    *s = ((f64::from(*s) - lo) / span).clamp(0.0, 1.0) as f32 * 255.0;
                }
            }
        }
        Samples::Rgb8(v) => {
            for s in v {
                *s = (((f64::from(*s) - lo) / span).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        Samples::Rgb16(v) => {
            for s in v {
                *s = (((f64::from(*s) - lo) / span).clamp(0.0, 1.0) * 65535.0).round() as u16;
            }
        }
        Samples::Rgba8(v) => {
            for px in v.as_chunks_mut::<4>().0 {
                for s in &mut px[..3] {
                    *s = (((f64::from(*s) - lo) / span).clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
        Samples::Rgba16(v) => {
            for px in v.as_chunks_mut::<4>().0 {
                for s in &mut px[..3] {
                    *s = (((f64::from(*s) - lo) / span).clamp(0.0, 1.0) * 65535.0).round() as u16;
                }
            }
        }
    }
    Plane::from_samples(w, h, samples).map_err(|e| e.to_string())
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
        self.tick_stack_animation(&ctx);
        self.images(&ctx);

        let (menu_action, menu_open) = menus::show_menu_bar(ui, &self.menu_view_state());
        let custom_bindings = self.shortcuts.custom_bindings.clone();
        let shortcut_action = shortcuts_with_custom(ui, &custom_bindings);
        if let Some(action) = menu_action.or(shortcut_action) {
            self.perform_with_recording(&ctx, action);
        }
        ui.separator();

        let toolbar_out = toolbar::show_toolbar(
            ui,
            self.active_tool,
            &self.options,
            &self.toolbar_slots,
            self.fg_bg_swap_hint,
        );
        if let Some(tool) = toolbar_out.selected_tool {
            self.active_tool = tool;
            self.report(Ok(format!("Tool: {}", tool.label())));
        }
        if let Some(cmd) = toolbar_out.command {
            self.handle_toolbar_command(&ctx, cmd);
        }
        let toolbar_popup_open = toolbar_out.popup_open;
        let was_expanded = self.menu_open || self.toolbar_popup_open;
        let is_expanded = menu_open || toolbar_popup_open;
        if is_expanded != was_expanded {
            let target_height = if is_expanded { 500.0 } else { 91.0 };
            let current_width = ctx.input(|input| {
                input
                    .viewport()
                    .inner_rect
                    .map_or(630.0, |rect| rect.width().clamp(560.0, 1100.0))
            });
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
                current_width,
                target_height,
            )));
        }
        self.menu_open = menu_open;
        self.toolbar_popup_open = toolbar_popup_open;

        ui.separator();
        ui.horizontal(|ui| {
            if self.loading.is_some() {
                ui.spinner();
            }
            let status_text = toolbar_out.hover_status.as_deref().unwrap_or(&self.status);
            let text = RichText::new(status_text);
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
        self.render_extended_dialog(&ctx);
        self.render_tool_windows(&ctx);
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

fn active_to_selection_tool(tool: ActiveTool) -> Option<SelectionTool> {
    match tool {
        ActiveTool::RoundedRect => Some(SelectionTool::RoundedRect),
        ActiveTool::Oval => Some(SelectionTool::Shape(Shape::Ellipse)),
        ActiveTool::Polygon => Some(SelectionTool::Shape(Shape::Polygon)),
        ActiveTool::Freehand => Some(SelectionTool::Shape(Shape::Freehand)),
        ActiveTool::Line => Some(SelectionTool::Shape(Shape::Line)),
        ActiveTool::Polyline => Some(SelectionTool::Shape(Shape::Polyline)),
        ActiveTool::Freeline => Some(SelectionTool::Shape(Shape::Freeline)),
        ActiveTool::Angle => Some(SelectionTool::Angle),
        ActiveTool::Point => Some(SelectionTool::Shape(Shape::Point)),
        ActiveTool::MultiPoint => Some(SelectionTool::MultiPoint),
        ActiveTool::Rectangle
        | ActiveTool::SelectionBrush
        | ActiveTool::Wand
        | ActiveTool::Text
        | ActiveTool::Zoom
        | ActiveTool::Pan
        | ActiveTool::ColorPicker
        | ActiveTool::Paintbrush
        | ActiveTool::FloodFill
        | ActiveTool::Arrow
        | ActiveTool::CustomMacroTool(_) => None,
    }
}

fn interact_image_canvas(
    tool: ActiveTool,
    image: &mut ImageWindow,
    ui: &mut Ui,
    canvas_rect: egui::Rect,
    wheel_zooms: bool,
) -> crate::canvas::CanvasOutput {
    let plane = image
        .stack
        .plane(image.channel, image.slice, image.frame)
        .expect("valid C/Z/T index");
    let allow_edit_existing = !matches!(
        tool,
        ActiveTool::Pan
            | ActiveTool::Zoom
            | ActiveTool::Wand
            | ActiveTool::Text
            | ActiveTool::ColorPicker
            | ActiveTool::Paintbrush
            | ActiveTool::FloodFill
            | ActiveTool::Arrow
            | ActiveTool::SelectionBrush
            | ActiveTool::CustomMacroTool(_)
    );
    let suppress_rect = image.selection.is_some() || image.shape_input.is_active();
    image.canvas.set_tools(
        tool == ActiveTool::Rectangle,
        tool == ActiveTool::Pan,
        wheel_zooms,
    );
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
    let selection_tool = active_to_selection_tool(tool);
    let completed_shape = image.shape_input.show_tool(
        ui,
        output.viewport,
        output.image,
        [plane.width(), plane.height()],
        selection_tool,
        image.selection.as_ref(),
        allow_edit_existing,
    );
    if let Some(selection) = completed_shape {
        image.roi = None;
        image.selection = Some(selection);
    }
    if image.shape_input.is_active() {
        image.canvas.cancel_rectangle_drag();
    } else if suppress_rect
        && tool == ActiveTool::Rectangle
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

fn parse_shortcut_key(token: &str) -> Option<Key> {
    match token.trim().to_ascii_lowercase().as_str() {
        "a" => Some(Key::A),
        "b" => Some(Key::B),
        "c" => Some(Key::C),
        "d" => Some(Key::D),
        "e" => Some(Key::E),
        "f" => Some(Key::F),
        "g" => Some(Key::G),
        "h" => Some(Key::H),
        "i" => Some(Key::I),
        "j" => Some(Key::J),
        "k" => Some(Key::K),
        "l" => Some(Key::L),
        "m" => Some(Key::M),
        "n" => Some(Key::N),
        "o" => Some(Key::O),
        "p" => Some(Key::P),
        "q" => Some(Key::Q),
        "r" => Some(Key::R),
        "s" => Some(Key::S),
        "t" => Some(Key::T),
        "u" => Some(Key::U),
        "v" => Some(Key::V),
        "w" => Some(Key::W),
        "x" => Some(Key::X),
        "y" => Some(Key::Y),
        "z" => Some(Key::Z),
        "0" => Some(Key::Num0),
        "1" => Some(Key::Num1),
        "2" => Some(Key::Num2),
        "3" => Some(Key::Num3),
        "4" => Some(Key::Num4),
        "5" => Some(Key::Num5),
        "6" => Some(Key::Num6),
        "7" => Some(Key::Num7),
        "8" => Some(Key::Num8),
        "9" => Some(Key::Num9),
        "f1" => Some(Key::F1),
        "f2" => Some(Key::F2),
        "f3" => Some(Key::F3),
        "f4" => Some(Key::F4),
        "f5" => Some(Key::F5),
        "f6" => Some(Key::F6),
        "f7" => Some(Key::F7),
        "f8" => Some(Key::F8),
        "f9" => Some(Key::F9),
        "f10" => Some(Key::F10),
        "f11" => Some(Key::F11),
        "f12" => Some(Key::F12),
        "+" | "plus" => Some(Key::Plus),
        "-" | "minus" => Some(Key::Minus),
        "[" | "openbracket" => Some(Key::OpenBracket),
        "]" | "closebracket" => Some(Key::CloseBracket),
        "/" | "slash" => Some(Key::Slash),
        "\\" | "backslash" => Some(Key::Backslash),
        _ => None,
    }
}

fn parse_shortcut_spec(spec: &str) -> Option<KeyboardShortcut> {
    let parts: Vec<&str> = spec
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let (&key_tok, mod_toks) = parts.split_last()?;
    let key = parse_shortcut_key(key_tok)?;
    let mut modifiers = Modifiers::NONE;
    for tok in mod_toks {
        match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "cmd" | "command" => modifiers = modifiers.plus(Modifiers::COMMAND),
            "shift" => modifiers = modifiers.plus(Modifiers::SHIFT),
            "alt" => modifiers = modifiers.plus(Modifiers::ALT),
            _ => return None,
        }
    }
    Some(KeyboardShortcut::new(modifiers, key))
}

fn resolve_custom_shortcut_action(command_ref: &str) -> Option<Action> {
    if let Some(action) = command_id_to_action(command_ref.trim()) {
        return Some(action);
    }
    macro_engine::search_commands(command_ref)
        .into_iter()
        .find_map(|spec| command_id_to_action(spec.id))
}

fn shortcuts_with_custom(ui: &mut Ui, custom_bindings: &[(String, String)]) -> Option<Action> {
    let wants_text = ui.ctx().egui_wants_keyboard_input();
    ui.input_mut(|input| {
        if !input.focused {
            return None;
        }
        for (shortcut_str, cmd_id) in custom_bindings {
            if let Some(shortcut) = parse_shortcut_spec(shortcut_str)
                && input.consume_shortcut(&shortcut)
                && let Some(action) = resolve_custom_shortcut_action(cmd_id)
            {
                return Some(action);
            }
        }
        let cmd = Modifiers::COMMAND;
        let cmd_shift = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        let default_shortcuts = [
            (OPEN, Action::Open),
            (KeyboardShortcut::new(cmd_shift, Key::O), Action::OpenNext),
            (KeyboardShortcut::new(cmd, Key::N), Action::NewImage),
            (CLOSE, Action::Close),
            (KeyboardShortcut::new(cmd_shift, Key::W), Action::CloseAll),
            (KeyboardShortcut::new(cmd, Key::S), Action::Save),
            (KeyboardShortcut::new(cmd_shift, Key::R), Action::Revert),
            (KeyboardShortcut::new(cmd, Key::P), Action::Print),
            (MEASURE, Action::Measure),
            (CONTRAST, Action::BrightnessContrast),
            (NONE, Action::SelectNone),
            (
                KeyboardShortcut::new(cmd_shift, Key::Z),
                Action::ChannelsTool,
            ),
            (KeyboardShortcut::new(cmd, Key::Z), Action::Undo),
            (KeyboardShortcut::new(cmd, Key::Y), Action::Redo),
            (KeyboardShortcut::new(cmd, Key::X), Action::Cut),
            (KeyboardShortcut::new(cmd, Key::C), Action::Copy),
            (
                KeyboardShortcut::new(cmd_shift, Key::C),
                Action::CopyToSystem,
            ),
            (KeyboardShortcut::new(cmd, Key::V), Action::Paste),
            (KeyboardShortcut::new(cmd, Key::D), Action::Draw),
            (KeyboardShortcut::new(cmd, Key::F), Action::Fill),
            (KeyboardShortcut::new(cmd_shift, Key::I), Action::Invert),
            (KeyboardShortcut::new(cmd, Key::A), Action::SelectAll),
            (
                KeyboardShortcut::new(cmd_shift, Key::E),
                Action::RestoreSelection,
            ),
            (KeyboardShortcut::new(cmd_shift, Key::D), Action::Duplicate),
            (KeyboardShortcut::new(cmd, Key::E), Action::Scale),
            (KeyboardShortcut::new(cmd, Key::I), Action::ShowInfo),
            (
                KeyboardShortcut::new(cmd_shift, Key::P),
                Action::ImageProperties,
            ),
            (
                KeyboardShortcut::new(cmd, Key::B),
                Action::OverlayAddSelection,
            ),
            (
                KeyboardShortcut::new(cmd_shift, Key::F),
                Action::OverlayFlatten,
            ),
            (
                KeyboardShortcut::new(cmd_shift, Key::H),
                Action::OrthogonalViews,
            ),
            (KeyboardShortcut::new(cmd_shift, Key::S), Action::Smooth),
            (KeyboardShortcut::new(cmd, Key::R), Action::RepeatCommand),
            (KeyboardShortcut::new(cmd, Key::H), Action::Histogram),
            (KeyboardShortcut::new(cmd, Key::K), Action::PlotProfile),
            (KeyboardShortcut::new(cmd_shift, Key::T), Action::Threshold),
            (KeyboardShortcut::new(cmd, Key::L), Action::FindCommands),
            (
                KeyboardShortcut::new(cmd_shift, Key::M),
                Action::InstallPlugin,
            ),
            (
                KeyboardShortcut::new(cmd, Key::Num1),
                Action::GelSelectFirstLane,
            ),
            (
                KeyboardShortcut::new(cmd, Key::Num2),
                Action::GelSelectNextLane,
            ),
            (KeyboardShortcut::new(cmd, Key::Num3), Action::GelPlotLanes),
            (KeyboardShortcut::new(cmd, Key::Num4), Action::ZoomOriginal),
            (KeyboardShortcut::new(cmd, Key::Num5), Action::Zoom100),
        ];
        if let Some(action) = default_shortcuts
            .into_iter()
            .find_map(|(shortcut, action)| input.consume_shortcut(&shortcut).then_some(action))
        {
            return Some(action);
        }
        if wants_text {
            return None;
        }
        if input.consume_shortcut(&ADD_ROI) {
            return Some(Action::AddToManager);
        }
        if input.key_pressed(Key::Plus) {
            return Some(Action::ZoomIn);
        }
        if input.key_pressed(Key::Minus) {
            return Some(Action::ZoomOut);
        }
        if input.key_pressed(Key::OpenBracket) {
            return Some(Action::PreviousSlice);
        }
        if input.key_pressed(Key::CloseBracket) {
            return Some(Action::NextSlice);
        }
        if input.key_pressed(Key::Slash) && input.modifiers == Modifiers::NONE {
            return Some(Action::Reslice);
        }
        if input.key_pressed(Key::Backslash) && input.modifiers == Modifiers::NONE {
            return Some(Action::StartAnimation);
        }
        None
    })
}

#[cfg(test)]
fn shortcuts(ui: &mut Ui) -> Option<Action> {
    shortcuts_with_custom(ui, &[])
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
        assert_eq!(image.lut, LutChoice::Builtin(LutId::Grays));

        // Switching to Color synchronizes image.lut with channel_luts[channel].
        image.color_mode = ColorMode::Color;
        image.channel = 1;
        image.sync_channel_switch(0);
        image.update_display(&ctx);
        assert_eq!(image.lut, LutChoice::Builtin(LutId::Green));

        // Switching to Grayscale forces Grays LUT display while preserving channel_luts.
        image.color_mode = ColorMode::Grayscale;
        image.update_display(&ctx);
        assert_eq!(image.lut, LutChoice::Builtin(LutId::Grays));
        assert_eq!(image.channel_luts[1], LutChoice::Builtin(LutId::Green));

        // Composite mode + toggling channel_enabled handles subset and all-off cleanly.
        image.color_mode = ColorMode::Composite;
        image.channel_enabled = vec![false, true, false];
        image.update_display(&ctx);
        assert!(image.is_composite());

        image.channel_enabled = vec![false, false, false];
        image.update_display(&ctx);

        // SetLut while in Grayscale switches to Color mode.
        image.color_mode = ColorMode::Grayscale;
        desktop.perform(&ctx, Action::SetLut(LutId::Cyan));
        let image = desktop.active_image().unwrap();
        assert_eq!(image.color_mode, ColorMode::Color);
        assert_eq!(image.channel_luts[1], LutChoice::Builtin(LutId::Cyan));
        assert_eq!(image.lut, LutChoice::Builtin(LutId::Cyan));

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
        desktop.active_image().unwrap().channel_luts = vec![
            LutChoice::Builtin(LutId::Red),
            LutChoice::Builtin(LutId::Cyan),
        ];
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
            assert_eq!(
                hyper.channel_luts,
                vec![
                    LutChoice::Builtin(LutId::Cyan),
                    LutChoice::Builtin(LutId::Red),
                ]
            );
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
        assert_eq!(
            comp.channel_luts,
            vec![
                LutChoice::Builtin(LutId::Red),
                LutChoice::Builtin(LutId::Green),
                LutChoice::Builtin(LutId::Blue),
            ]
        );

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
        tool: ActiveTool,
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
        tool: ActiveTool,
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
        run_canvas_step(&ctx, 0.0, ActiveTool::Rectangle, image, Vec::new());

        // 1. Ellipse handle resize while ActiveTool::Rectangle is active.
        image.set_selection(Selection::Ellipse(RectRoi {
            x0: 20,
            y0: 20,
            x1: 60,
            y1: 60,
        }));
        drag_step(
            &ctx,
            0.1,
            ActiveTool::Rectangle,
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
            ActiveTool::Pan,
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
        run_canvas_step(&ctx, 0.25, ActiveTool::Rectangle, image, Vec::new());

        // 3. Polygon vertex drag under ActiveTool::Rectangle.
        image.set_selection(Selection::Polygon(vec![[20, 20], [50, 20], [35, 50]]));
        drag_step(
            &ctx,
            0.3,
            ActiveTool::Rectangle,
            image,
            pos2(50.0, 20.0),
            pos2(65.0, 25.0),
        );
        assert!(image.roi.is_none());
        assert_eq!(
            image.selection,
            Some(Selection::Polygon(vec![[20, 20], [65, 25], [35, 50]]))
        );

        // 4. Polyline vertex drag and Line midpoint move under ActiveTool::Rectangle.
        image.set_selection(Selection::Polyline(vec![[10, 10], [40, 10], [40, 40]]));
        drag_step(
            &ctx,
            0.4,
            ActiveTool::Rectangle,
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
            ActiveTool::Rectangle,
            image,
            pos2(30.5, 10.5),
            pos2(30.5, 25.5),
        );
        assert!(image.roi.is_none());
        assert_eq!(image.selection, Some(Selection::Line([[10, 25], [50, 25]])));

        // 5. Clicking and dragging OUTSIDE the non-rect ROI under ActiveTool::Rectangle draws a new RectRoi.
        drag_step(
            &ctx,
            0.6,
            ActiveTool::Rectangle,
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

    #[test]
    fn wave4_shortcuts_undo_redo_and_results_copy_columns() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(6, 6, PixelType::Gray8, 20).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("short.tif"),
                title: None,
                stack: Stack::from_plane(plane),
                roi: Some(RectRoi {
                    x0: 1,
                    y0: 1,
                    x1: 4,
                    y1: 4,
                }),
                contrast: Contrast::from_levels(0, 255),
            },
        );

        let press = |key: Key, modifiers: Modifiers| egui::RawInput {
            focused: true,
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };

        // Ctrl+Shift+I -> Invert inside ROI (20 -> 235)
        let mut full = ctx.run_ui(
            press(Key::I, Modifiers::COMMAND.plus(Modifiers::SHIFT)),
            |ui| {
                if let Some(action) = shortcuts(ui) {
                    desktop.perform(ui.ctx(), action);
                }
            },
        );
        full.textures_delta.clear();
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(2, 2),
            Some(Pixel::Gray(235))
        ));
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(0, 0),
            Some(Pixel::Gray(20))
        ));

        // Ctrl+F -> Fill inside ROI with 255
        let mut full = ctx.run_ui(press(Key::F, Modifiers::COMMAND), |ui| {
            if let Some(action) = shortcuts(ui) {
                desktop.perform(ui.ctx(), action);
            }
        });
        full.textures_delta.clear();
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(2, 2),
            Some(Pixel::Gray(255))
        ));

        // Ctrl+Z -> Undo back to 235; Ctrl+Y -> Redo back to 255
        let mut full = ctx.run_ui(press(Key::Z, Modifiers::COMMAND), |ui| {
            if let Some(action) = shortcuts(ui) {
                desktop.perform(ui.ctx(), action);
            }
        });
        full.textures_delta.clear();
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(2, 2),
            Some(Pixel::Gray(235))
        ));

        let mut full = ctx.run_ui(press(Key::Y, Modifiers::COMMAND), |ui| {
            if let Some(action) = shortcuts(ui) {
                desktop.perform(ui.ctx(), action);
            }
        });
        full.textures_delta.clear();
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(2, 2),
            Some(Pixel::Gray(255))
        ));

        // Measure + Copy respects ResultColumns
        desktop.perform(&ctx, Action::Measure);
        desktop.columns.std_dev = true;
        desktop.columns.min_max = false;
        let tsv = format_results_tsv(&desktop.results, desktop.columns);
        assert!(tsv.starts_with("Area\tMean\tStdDev\tImage\n"));
        assert!(tsv.contains("\tshort.tif\n"));
    }

    #[test]
    fn wave3_all_ten_samples_open_without_error() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        for &sample in SampleKind::ALL {
            desktop.perform(&ctx, Action::OpenSample(sample));
            assert!(
                !desktop.error,
                "sample {sample:?} failed: {}",
                desktop.status
            );
        }
        assert_eq!(desktop.images.len(), 10);
    }

    #[test]
    fn wave3_overlay_add_and_flatten_burns_overlay_into_rgb() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(16, 16, PixelType::Gray8, 0).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("ov.tif"),
                title: None,
                contrast: Contrast::from_levels(0, 255),
                stack: Stack::from_plane(plane),
                roi: Some(RectRoi {
                    x0: 2,
                    y0: 2,
                    x1: 12,
                    y1: 12,
                }),
            },
        );
        desktop.options.fg_color = [255, 0, 0];
        desktop.options.line_width = 1;
        desktop.perform(&ctx, Action::OverlayAddSelection);
        assert!(desktop.extended_dialog.is_some());
        desktop.apply_extended_dialog(
            &ctx,
            dialogs::ExtendedDialogApply::OverlayAddSelection {
                stroke: [255, 0, 0],
                width: 1,
                fill: None,
                label: None,
            },
        );
        assert_eq!(desktop.active_image().unwrap().overlay.items.len(), 1);
        desktop.perform(&ctx, Action::OverlayFlatten);
        assert!(!desktop.error);
        let flat = desktop.active_image().unwrap();
        assert_eq!(flat.plane().pixel_type(), PixelType::Rgb8);
        assert!(matches!(
            flat.plane().sample(2, 2),
            Some(Pixel::Rgb([255, 0, 0]))
        ));
    }

    #[test]
    fn wave3_fft_forward_and_inverse_preserve_dimensions() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        desktop.perform(&ctx, Action::OpenSample(SampleKind::Blobs));
        let orig_dims = {
            let p = desktop.active_image().unwrap().plane();
            (p.width(), p.height())
        };
        desktop.perform(&ctx, Action::FftForward);
        assert!(!desktop.error);
        assert!(desktop.active_image().unwrap().fft_spectrum.is_some());
        desktop.perform(&ctx, Action::FftInverse);
        assert!(!desktop.error);
        let after_dims = {
            let p = desktop.active_image().unwrap().plane();
            (p.width(), p.height())
        };
        assert_eq!(after_dims, orig_dims);
    }

    #[test]
    fn wave3_custom_shortcuts_and_repeat_command_dispatch() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(8, 8, PixelType::Gray8, 10).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("cmd.tif"),
                title: None,
                contrast: Contrast::from_levels(0, 255),
                stack: Stack::from_plane(plane),
                roi: None,
            },
        );
        desktop
            .shortcuts
            .custom_bindings
            .push(("F6".into(), "edit.invert".into()));
        let raw = egui::RawInput {
            focused: true,
            events: vec![egui::Event::Key {
                key: Key::F6,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let bindings = desktop.shortcuts.custom_bindings.clone();
        let mut full = ctx.run_ui(raw, |ui| {
            if let Some(action) = shortcuts_with_custom(ui, &bindings) {
                desktop.perform_with_recording(ui.ctx(), action);
            }
        });
        full.textures_delta.clear();
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(0, 0),
            Some(Pixel::Gray(245))
        ));

        // Repeat Command (Ctrl+R) runs Invert again back to 10.
        desktop.perform(&ctx, Action::RepeatCommand);
        assert!(matches!(
            desktop.active_image().unwrap().plane().sample(0, 0),
            Some(Pixel::Gray(10))
        ));
    }

    #[test]
    fn wave3_macro_editor_executes_for_loop_and_records_actions() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        desktop.perform(&ctx, Action::MacroRecord);
        assert!(desktop.macro_recorder.recording);
        desktop.perform_with_recording(&ctx, Action::OpenSample(SampleKind::Ramp));
        assert!(!desktop.macro_recorder.lines.is_empty());

        let msg = desktop
            .execute_macro_source(
                &ctx,
                "newImage(\"MacroStack\", \"8-bit\", 16, 16, 2);\nfor (i=0; i<1; i++) {\n    run(\"Invert\");\n}\nprint(\"done\");",
            )
            .unwrap();
        assert!(msg.contains("Executed "));
        assert!(desktop.log_window.entries.iter().any(|l| l == "done"));
        let active = desktop.active_image().unwrap();
        assert_eq!(active.title(), "MacroStack");
        assert_eq!(active.stack.axes.slices, 2);
        assert!(matches!(
            active.plane().sample(0, 0),
            Some(Pixel::Gray(255))
        ));
    }

    #[test]
    fn wave3_summarize_and_distribution_plot_from_results() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        desktop.perform(&ctx, Action::OpenSample(SampleKind::Blobs));
        desktop.perform(&ctx, Action::SelectAll);
        desktop.perform(&ctx, Action::Measure);
        desktop.perform(&ctx, Action::Measure);
        assert_eq!(desktop.results.len(), 2);

        desktop.perform(&ctx, Action::Summarize);
        assert_eq!(desktop.results.len(), 6);
        assert_eq!(desktop.results[2].label.as_deref(), Some("Mean"));
        assert_eq!(desktop.results[5].label.as_deref(), Some("Max"));

        desktop.show_distribution_plot(dialogs::DistributionColumn::Mean, 10, None);
        assert!(desktop.plot.is_some());
    }

    #[test]
    fn wave3_new_image_ramp_with_multiple_slices() {
        let settings = NewImage {
            title: "Ramp3".into(),
            kind: PixelType::Gray8,
            width: 32,
            height: 8,
            slices: 3,
            fill_preset: NewImageFill::Ramp,
            fill: 0,
        };
        let stack = build_new_image_stack(&settings).unwrap();
        assert_eq!(stack.axes.slices, 3);
        let p0 = stack.plane(0, 0, 0).unwrap();
        assert!(matches!(p0.sample(0, 0), Some(Pixel::Gray(0))));
        assert!(matches!(p0.sample(31, 0), Some(Pixel::Gray(255))));
    }

    #[test]
    fn wave3_cell_counter_and_toolbar_custom_slot() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        desktop.perform(&ctx, Action::OpenSample(SampleKind::Blobs));
        desktop.perform(&ctx, Action::CellCounter);
        assert!(desktop.cell_counter.open);
        desktop.cell_counter.active_type = 2;
        desktop.cell_counter.counts.push((2, 10, 12, 1));
        assert_eq!(desktop.cell_counter.counts.len(), 1);

        desktop.toolbar_slots.custom_tools[0] =
            Some(("Quick Invert".into(), "run(\"Invert\");".into()));
        let before = match desktop.active_image().unwrap().plane().sample(0, 0) {
            Some(Pixel::Gray(v)) => v,
            _ => panic!("expected gray"),
        };
        desktop.run_custom_slot(&ctx, 0);
        assert!(!desktop.error);
        let after = match desktop.active_image().unwrap().plane().sample(0, 0) {
            Some(Pixel::Gray(v)) => v,
            _ => panic!("expected gray"),
        };
        assert_ne!(before, after);
    }

    #[test]
    fn wave3_binary_skeletonize_watershed_distance_voronoi_and_filters() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let mut samples = vec![0u8; 20 * 20];
        for y in 4..16 {
            for x in 4..16 {
                samples[y * 20 + x] = 255;
            }
        }
        let plane = Plane::from_samples(20, 20, Samples::Gray8(samples)).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("bin.tif"),
                title: None,
                contrast: Contrast::from_levels(0, 255),
                stack: Stack::from_plane(plane),
                roi: None,
            },
        );
        for action in [Action::Smooth, Action::Sharpen, Action::FindEdges] {
            desktop.perform(&ctx, action);
            assert!(!desktop.error, "action failed: {}", desktop.status);
        }
        desktop
            .run_macro_command(&ctx, "Convert to Mask", "")
            .unwrap();
        desktop.perform(&ctx, Action::DistanceMap);
        assert!(!desktop.error, "DistanceMap failed: {}", desktop.status);
        desktop
            .run_macro_command(&ctx, "Convert to Mask", "")
            .unwrap();
        for action in [Action::Watershed, Action::Voronoi, Action::Skeletonize] {
            desktop.perform(&ctx, action);
            assert!(!desktop.error, "action failed: {}", desktop.status);
        }
    }

    #[test]
    fn wave3_26_luts_and_lookup_table_load() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        desktop.perform(&ctx, Action::OpenSample(SampleKind::Ramp));
        for &id in LutId::ALL {
            desktop.perform(&ctx, Action::SetLut(id));
            assert!(!desktop.error);
            assert_eq!(desktop.active_image().unwrap().lut, LutChoice::Builtin(id));
        }
        assert_eq!(LutId::ALL.len(), 26);
    }

    #[test]
    fn wave3_extended_calibrate_and_measurements_apply_function() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let plane = Plane::blank(8, 8, PixelType::Gray8, 100).unwrap();
        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("cal.tif"),
                title: None,
                contrast: Contrast::from_levels(0, 255),
                stack: Stack::from_plane(plane),
                roi: None,
            },
        );
        let mut calibration = IntensityCalibration {
            function: imagejrs_core::CalibrationFunction::StraightLine,
            unit: "OD".into(),
            coeffs: Vec::new(),
            known_x: vec![0.0, 100.0],
            known_y: vec![2.0, 52.0],
        };
        calibration.fit().unwrap();
        desktop.apply_extended_dialog(
            &ctx,
            dialogs::ExtendedDialogApply::Calibrate { calibration },
        );
        assert!(
            desktop
                .active_image()
                .unwrap()
                .intensity_calibration
                .is_some()
        );
        desktop.columns.int_den = true;
        desktop.perform(&ctx, Action::Measure);
        assert_eq!(desktop.results.len(), 1);
        assert!((desktop.results[0].measurement.mean - 52.0).abs() < 1e-6);
    }

    #[test]
    fn wave3_extension_manifest_execution_and_cascade_tile() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        desktop.perform(&ctx, Action::OpenSample(SampleKind::Blobs));
        desktop.perform(&ctx, Action::OpenSample(SampleKind::Ramp));
        desktop.perform(&ctx, Action::WindowCascade);
        assert!(!desktop.error);
        desktop.perform(&ctx, Action::WindowTile);
        assert!(!desktop.error);

        desktop.run_extension_json(&ctx, macro_engine::EXAMPLES[0].1);
        assert!(!desktop.error, "extension failed: {}", desktop.status);
    }

    #[test]
    fn wave3_selection_wand_and_apply_bc() {
        let ctx = Context::default();
        let mut desktop = Desktop::new(&ctx, None);
        let mut data = vec![10u8; 16 * 16];
        for y in 4..10 {
            for x in 4..10 {
                data[y * 16 + x] = 200;
            }
        }
        let plane = Plane::from_samples(16, 16, Samples::Gray8(data)).unwrap();
        let poly =
            wand_trace(&plane, [6, 6], 15.0, imagejrs_core::WandMode::FourConnected).unwrap();
        assert!(poly.bounds().is_some());

        let stretched = apply_bc_to_plane(&plane, Contrast::from_levels(10, 200)).unwrap();
        assert!(matches!(stretched.sample(0, 0), Some(Pixel::Gray(0))));
        assert!(matches!(stretched.sample(6, 6), Some(Pixel::Gray(255))));

        desktop.add_image(
            &ctx,
            Opened {
                source: PathBuf::from("wand.tif"),
                title: None,
                contrast: Contrast::from_levels(0, 255),
                stack: Stack::from_plane(plane),
                roi: None,
            },
        );
        desktop.perform(&ctx, Action::SelectAll);
        assert!(desktop.active_image().unwrap().selection().is_some());
        desktop.perform(&ctx, Action::OverlayAddSelection);
        desktop.apply_extended_dialog(
            &ctx,
            dialogs::ExtendedDialogApply::OverlayAddSelection {
                stroke: [0, 255, 0],
                width: 1,
                fill: None,
                label: Some("wand".into()),
            },
        );
        assert_eq!(desktop.active_image().unwrap().overlay.items.len(), 1);
    }
}
