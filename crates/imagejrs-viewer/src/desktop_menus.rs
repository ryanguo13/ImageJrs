//! Full 8-menu desktop menu bar, `Action` command enum, and `MenuViewState`.

use eframe::egui::{self, Button};
use imagejrs_core::{LutId, SampleKind, ShadowDirection};
use std::path::PathBuf;

use super::macro_engine::{EXAMPLES, InstalledPlugin};

/// Folder target for `File > Show Folder > ...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderKind {
    Image,
    ImageJrs,
    Plugins,
    Macros,
    Luts,
    Temp,
}

/// Bit-depth and color representation target for `Image > Type > ...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageTypeTarget {
    Gray8,
    Gray16,
    Gray32,
    Color8,
    RgbColor,
    RgbStack,
    HsbStack,
}

/// Options dialog tab for `Edit > Options > ...`, `Binary > Options...`, and `FFT > FFT Options...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionsKind {
    LineWidth,
    Colors,
    PointTool,
    WandTool,
    ArrowTool,
    Fonts,
    Conversions,
    MemoryThreads,
    Appearance,
    Misc,
    Reset,
    Binary,
    Fft,
}

/// Every command triggerable from the 8 top-level ImageJRS menus.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    // --- File ---
    NewImage,
    NewHyperstack,
    NewTextWindow,
    NewFromClipboard,
    Open,
    OpenNext,
    OpenSample(SampleKind),
    OpenRecent(PathBuf),
    ClearRecent,
    ImportSequence,
    ImportRaw,
    ImportTextImage,
    ImportResults,
    ImportLut,
    ImportSession,
    ShowFolder(FolderKind),
    Close,
    CloseAll,
    Save,
    SaveTiff,
    SavePlaneTiff,
    SaveStackTiff,
    SavePng,
    SaveJpeg,
    SaveBmp,
    SaveGif,
    SaveAnimatedGif,
    SaveTextImage,
    SaveRawData,
    SaveImageSequence,
    SaveSelection,
    SaveMeasurements,
    SaveLut,
    SaveSession,
    SaveRoiCsv,
    Revert,
    PageSetup,
    Print,
    Quit,

    // --- Edit ---
    Undo,
    Redo,
    Cut,
    Copy,
    CopyToSystem,
    Paste,
    PasteControl,
    Clear,
    ClearOutside,
    Fill,
    Draw,
    Invert,
    SelectAll,
    SelectNone,
    RestoreSelection,
    FitSpline,
    FitCircle,
    FitEllipse,
    ConvexHull,
    MakeInverse,
    CreateMask,
    CreateSelection,
    MakeBand,
    EnlargeSelection,
    RotateSelection,
    ScaleSelection,
    SpecifySelection,
    AddToManager,
    SelectionProperties,
    Options(OptionsKind),

    // --- Image ---
    ConvertType(ImageTypeTarget),
    BrightnessContrast,
    WindowLevel,
    ColorBalance,
    Threshold,
    ColorThreshold,
    ImageSize,
    CanvasSize,
    ShowInfo,
    ImageProperties,
    ToggleComposite,
    ChannelsTool,
    SplitChannels,
    MergeChannels,
    MakeComposite,
    StackToRgb,
    ArrangeChannels,
    ShowLut,
    EditLut,
    AddSlice,
    DeleteSlice,
    NextSlice,
    PreviousSlice,
    SetSlice,
    ImagesToStack,
    StackToImages,
    MakeMontage,
    Reslice,
    OrthogonalViews,
    ZProject,
    PlotZProfile,
    MakeSubstack,
    SliceRemover,
    Concatenate,
    CombineStacks,
    ReverseStack,
    LabelStack,
    StackStatistics,
    StartAnimation,
    StopAnimation,
    AnimationOptions,
    StackToHyperstack,
    HyperstackToStack,
    ReduceDimensionality,
    HyperstackChannels,
    ReorderHyperstack,
    Crop,
    Duplicate,
    Rename,
    Scale,
    FlipHorizontally,
    FlipVertically,
    FlipZ,
    Rotate90Right,
    Rotate90Left,
    RotateArbitrary,
    Translate,
    Bin,
    ZoomIn,
    ZoomOut,
    ZoomOriginal,
    Zoom100,
    ZoomToSelection,
    ZoomFit,
    ZoomSet,
    ZoomMaximize,
    OverlayAddSelection,
    OverlayAddImage,
    OverlayToggleVisible,
    OverlayFromRoiManager,
    OverlayToRoiManager,
    OverlayRemove,
    OverlayFlatten,
    OverlayLabels,
    OverlayOptions,
    SetLut(LutId),
    LoadLut,

    // --- Process ---
    Smooth,
    Sharpen,
    FindEdges,
    FindMaxima,
    EnhanceContrast,
    AddNoise,
    AddSpecifiedNoise,
    SaltAndPepper,
    Despeckle,
    RemoveOutliers,
    RemoveNans,
    Shadow(ShadowDirection),
    ShadowsDemo,
    MakeBinary,
    ConvertToMask,
    Erode,
    Dilate,
    BinaryOpen,
    BinaryClose,
    FillHoles,
    Outline,
    Skeletonize,
    DistanceMap,
    UltimatePoints,
    Watershed,
    Voronoi,
    MathAdd,
    MathSubtract,
    MathMultiply,
    MathDivide,
    MathAnd,
    MathOr,
    MathXor,
    MathMin,
    MathMax,
    MathGamma,
    MathSet,
    MathLog,
    MathExp,
    MathSquare,
    MathSqrt,
    MathReciprocal,
    MathNanBackground,
    MathAbs,
    MathMacro,
    FftForward,
    FftInverse,
    FftBandpass,
    FftCustomFilter,
    FftFdMath,
    FftSwapQuadrants,
    Convolve,
    GaussianBlur,
    MedianFilter,
    MeanFilter,
    MinFilter,
    MaxFilter,
    VarianceFilter,
    UnsharpMask,
    TopHat,
    KuwaharaFilter,
    BatchConvert,
    BatchMeasure,
    BatchMacro,
    ImageCalculator,
    SubtractBackground,
    RepeatCommand,

    // --- Analyze ---
    Measure,
    AnalyzeParticles,
    Summarize,
    Distribution,
    LabelMeasurement,
    ClearResults,
    SetMeasurements,
    SetScale,
    Calibrate,
    Histogram,
    PlotProfile,
    SurfacePlot,
    GelSelectFirstLane,
    GelSelectNextLane,
    GelPlotLanes,
    GelReplotLanes,
    GelLabelPeaks,
    GelResetLanes,
    RoiManager,
    ScaleBar,
    CalibrationBar,
    SynchronizeWindows,
    Grid,

    // --- Plugins ---
    MacroRun,
    MacroEdit,
    MacroRecord,
    MacroStartup,
    MacroInstall,
    ListShortcuts,
    AddShortcut,
    RemoveShortcut,
    FindCommands,
    ImageJrsProperties,
    MonitorMemory,
    ClearUndoHistory,
    Benchmark,
    ResetAll,
    NewMacro,
    NewExtensionManifest,
    NewTable,
    CompileAndRun,
    InstallPlugin,
    Project3D,
    RunRoiExtension,
    CellCounter,
    Colocalization,
    RunExample(usize),
    LogFilter,
    DogFilter,
    BilateralFilter,
    ClaheFilter,
    AnisotropicDiffusion,
    InspectTiffTags,
    OpenScriptEditor,
    RunAutomationScript,
    OpenLogWindow,
    ZCodeStack,
    TemporalColorCode,
    PixelInspector,
    RgbHistogram,
    RunInstalledPlugin(InstalledPlugin),

    // --- Window ---
    WindowShowAll,
    WindowMainWindow,
    WindowPutBehind,
    WindowCascade,
    WindowTile,
    WindowResults,
    WindowLog,
    WindowRoiManager,
    WindowMacroRecorder,
    ActivateWindow(usize),

    // --- Help ---
    About,
    KeyboardShortcuts,
}

/// Snapshot of desktop state consumed by [`show_menu_bar`] to enable/check items and build dynamic lists.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuViewState {
    pub has_active: bool,
    pub loading: bool,
    pub is_dirty: bool,
    pub can_save_overwrite: bool,
    pub can_save_session: bool,
    pub can_save_png: bool,
    pub is_gray32: bool,
    pub has_selection: bool,
    pub has_rect_roi: bool,
    pub has_line_or_rect_roi: bool,
    pub has_restorable_selection: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_clipboard: bool,
    pub has_fft_spectrum: bool,
    pub channels: usize,
    pub slices: usize,
    pub frames: usize,
    pub is_rgb_or_rgba: bool,
    pub is_composite: bool,
    pub overlay_visible: bool,
    pub overlay_count: usize,
    pub animating: bool,
    pub sync_open: bool,
    pub has_results: bool,
    pub has_last_command: bool,
    pub last_command_label: String,
    pub roi_manager_count: usize,
    pub gel_lane_count: usize,
    pub gel_has_profiles: bool,
    pub open_image_titles: Vec<(usize, String, bool)>,
    pub recent_files: Vec<PathBuf>,
    pub installed_plugins: Vec<InstalledPlugin>,
    pub recent_is_empty: bool,
}

impl Default for MenuViewState {
    fn default() -> Self {
        Self {
            has_active: false,
            loading: false,
            is_dirty: false,
            can_save_overwrite: false,
            can_save_session: false,
            can_save_png: false,
            is_gray32: false,
            has_selection: false,
            has_rect_roi: false,
            has_line_or_rect_roi: false,
            has_restorable_selection: false,
            can_undo: false,
            can_redo: false,
            has_clipboard: false,
            has_fft_spectrum: false,
            channels: 0,
            slices: 0,
            frames: 0,
            is_rgb_or_rgba: false,
            is_composite: false,
            overlay_visible: false,
            overlay_count: 0,
            animating: false,
            sync_open: false,
            has_results: false,
            has_last_command: false,
            last_command_label: String::new(),
            roi_manager_count: 0,
            gel_lane_count: 0,
            gel_has_profiles: false,
            open_image_titles: Vec::new(),
            recent_files: Vec::new(),
            installed_plugins: Vec::new(),
            recent_is_empty: true,
        }
    }
}

/// Canonical top-level menu titles in classic ImageJ left-to-right order.
pub const TOP_LEVEL_MENUS: &[&str] = &[
    "File", "Edit", "Image", "Process", "Analyze", "Plugins", "Window", "Help",
];

fn menu_item(
    ui: &mut egui::Ui,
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

/// Render the full 8-menu ImageJRS menu bar and report any triggered [`Action`] plus popup open state.
pub fn show_menu_bar(ui: &mut egui::Ui, state: &MenuViewState) -> (Option<Action>, bool) {
    let mut action = None;
    let mut any_open = false;

    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| {
            any_open = true;
            show_file_menu(ui, state, &mut action);
        });
        ui.menu_button("Edit", |ui| {
            any_open = true;
            show_edit_menu(ui, state, &mut action);
        });
        ui.menu_button("Image", |ui| {
            any_open = true;
            show_image_menu(ui, state, &mut action);
        });
        ui.menu_button("Process", |ui| {
            any_open = true;
            show_process_menu(ui, state, &mut action);
        });
        ui.menu_button("Analyze", |ui| {
            any_open = true;
            show_analyze_menu(ui, state, &mut action);
        });
        ui.menu_button("Plugins", |ui| {
            any_open = true;
            show_plugins_menu(ui, state, &mut action);
        });
        ui.menu_button("Window", |ui| {
            any_open = true;
            show_window_menu(ui, state, &mut action);
        });
        ui.menu_button("Help", |ui| {
            any_open = true;
            show_help_menu(ui, &mut action);
        });
    });

    (action, any_open)
}

fn show_file_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_img = state.has_active;
    let can_load = !state.loading;
    let recent_empty = state.recent_is_empty || state.recent_files.is_empty();

    ui.menu_button("New", |ui| {
        menu_item(ui, action, Action::NewImage, "Image...", "Ctrl+N", true);
        menu_item(ui, action, Action::NewHyperstack, "Hyperstack...", "", true);
        menu_item(ui, action, Action::NewTextWindow, "Text Window", "", true);
        menu_item(
            ui,
            action,
            Action::NewFromClipboard,
            "System Clipboard",
            "",
            true,
        );
    });
    menu_item(ui, action, Action::Open, "Open...", "Ctrl+O", can_load);
    menu_item(
        ui,
        action,
        Action::OpenNext,
        "Open Next",
        "Ctrl+Shift+O",
        can_load && has_img,
    );
    ui.menu_button("Open Samples", |ui| {
        for &sample in SampleKind::ALL {
            menu_item(
                ui,
                action,
                Action::OpenSample(sample),
                sample.label(),
                "",
                can_load,
            );
        }
    });
    ui.menu_button("Open Recent", |ui| {
        if recent_empty {
            ui.add_enabled(false, Button::new("(None)"));
        } else {
            for path in &state.recent_files {
                let label = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let resp = ui.add_enabled(can_load, Button::new(label));
                let full = path.display().to_string();
                if resp.on_hover_text(full).clicked() {
                    *action = Some(Action::OpenRecent(path.clone()));
                    ui.close();
                }
            }
        }
        ui.separator();
        menu_item(
            ui,
            action,
            Action::ClearRecent,
            "Clear Recent",
            "",
            !recent_empty,
        );
    });
    ui.menu_button("Import", |ui| {
        menu_item(
            ui,
            action,
            Action::ImportSequence,
            "Image Sequence...",
            "",
            can_load,
        );
        menu_item(ui, action, Action::ImportRaw, "Raw...", "", can_load);
        menu_item(
            ui,
            action,
            Action::ImportTextImage,
            "Text Image...",
            "",
            can_load,
        );
        menu_item(ui, action, Action::ImportResults, "Results...", "", true);
        menu_item(ui, action, Action::ImportLut, "LUT...", "", true);
        menu_item(
            ui,
            action,
            Action::ImportSession,
            "Session...",
            "",
            can_load,
        );
    });
    ui.menu_button("Show Folder", |ui| {
        menu_item(
            ui,
            action,
            Action::ShowFolder(FolderKind::Image),
            "Image",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::ShowFolder(FolderKind::ImageJrs),
            "ImageJRS",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ShowFolder(FolderKind::Plugins),
            "Plugins",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ShowFolder(FolderKind::Macros),
            "Macros",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ShowFolder(FolderKind::Luts),
            "LUTs",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ShowFolder(FolderKind::Temp),
            "Temp",
            "",
            true,
        );
    });
    ui.separator();
    menu_item(ui, action, Action::Close, "Close", "Ctrl+W", has_img);
    menu_item(
        ui,
        action,
        Action::CloseAll,
        "Close All",
        "Ctrl+Shift+W",
        has_img || !state.open_image_titles.is_empty(),
    );
    menu_item(ui, action, Action::Save, "Save", "Ctrl+S", has_img);
    ui.menu_button("Save As", |ui| {
        menu_item(ui, action, Action::SaveTiff, "Tiff...", "", has_img);
        menu_item(
            ui,
            action,
            Action::SavePlaneTiff,
            "TIFF (current plane)...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SaveStackTiff,
            "TIFF (stack)...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SavePng,
            "PNG...",
            "",
            has_img && state.can_save_png,
        );
        menu_item(ui, action, Action::SaveJpeg, "JPEG...", "", has_img);
        menu_item(ui, action, Action::SaveBmp, "BMP...", "", has_img);
        menu_item(ui, action, Action::SaveGif, "GIF...", "", has_img);
        menu_item(
            ui,
            action,
            Action::SaveAnimatedGif,
            "Animated GIF...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SaveTextImage,
            "Text Image...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::SaveRawData, "Raw Data...", "", has_img);
        menu_item(
            ui,
            action,
            Action::SaveImageSequence,
            "Image Sequence...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SaveSelection,
            "Selection...",
            "",
            has_img && state.has_selection,
        );
        menu_item(
            ui,
            action,
            Action::SaveMeasurements,
            "Measurements...",
            "",
            state.has_results,
        );
        menu_item(ui, action, Action::SaveLut, "LUT...", "", has_img);
        menu_item(
            ui,
            action,
            Action::SaveSession,
            "Session...",
            "",
            state.can_save_session,
        );
        menu_item(
            ui,
            action,
            Action::SaveRoiCsv,
            "ROI CSV...",
            "",
            state.can_save_session && state.has_rect_roi,
        );
    });
    menu_item(
        ui,
        action,
        Action::Revert,
        "Revert",
        "Ctrl+Shift+R",
        has_img && state.can_save_overwrite,
    );
    ui.separator();
    menu_item(ui, action, Action::PageSetup, "Page Setup...", "", true);
    menu_item(ui, action, Action::Print, "Print...", "Ctrl+P", has_img);
    ui.separator();
    menu_item(ui, action, Action::Quit, "Quit", "", true);
}

fn show_edit_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_img = state.has_active;
    let has_sel = has_img && state.has_selection;

    menu_item(
        ui,
        action,
        Action::Undo,
        "Undo",
        "Ctrl+Z",
        has_img && state.can_undo,
    );
    menu_item(
        ui,
        action,
        Action::Redo,
        "Redo",
        "Ctrl+Y",
        has_img && state.can_redo,
    );
    ui.separator();
    menu_item(ui, action, Action::Cut, "Cut", "Ctrl+X", has_img);
    menu_item(ui, action, Action::Copy, "Copy", "Ctrl+C", has_img);
    menu_item(
        ui,
        action,
        Action::CopyToSystem,
        "Copy to System",
        "",
        has_img,
    );
    menu_item(
        ui,
        action,
        Action::Paste,
        "Paste",
        "Ctrl+V",
        has_img && state.has_clipboard,
    );
    menu_item(
        ui,
        action,
        Action::PasteControl,
        "Paste Control...",
        "",
        true,
    );
    ui.separator();
    menu_item(ui, action, Action::Clear, "Clear", "", has_img);
    menu_item(
        ui,
        action,
        Action::ClearOutside,
        "Clear Outside",
        "",
        has_sel,
    );
    menu_item(ui, action, Action::Fill, "Fill", "Ctrl+F", has_img);
    menu_item(ui, action, Action::Draw, "Draw", "Ctrl+D", has_sel);
    menu_item(
        ui,
        action,
        Action::Invert,
        "Invert",
        "Ctrl+Shift+I",
        has_img,
    );
    ui.separator();
    ui.menu_button("Selection", |ui| {
        menu_item(
            ui,
            action,
            Action::SelectAll,
            "Select All",
            "Ctrl+A",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SelectNone,
            "Select None",
            "Ctrl+Shift+A",
            has_sel,
        );
        menu_item(
            ui,
            action,
            Action::RestoreSelection,
            "Restore Selection",
            "Ctrl+Shift+E",
            has_img && state.has_restorable_selection,
        );
        ui.separator();
        menu_item(ui, action, Action::FitSpline, "Fit Spline", "", has_sel);
        menu_item(ui, action, Action::FitCircle, "Fit Circle", "", has_sel);
        menu_item(ui, action, Action::FitEllipse, "Fit Ellipse", "", has_sel);
        menu_item(ui, action, Action::ConvexHull, "Convex Hull", "", has_sel);
        menu_item(ui, action, Action::MakeInverse, "Make Inverse", "", has_sel);
        menu_item(ui, action, Action::CreateMask, "Create Mask", "", has_sel);
        menu_item(
            ui,
            action,
            Action::CreateSelection,
            "Create Selection",
            "",
            has_img,
        );
        ui.separator();
        menu_item(ui, action, Action::MakeBand, "Make Band...", "", has_sel);
        menu_item(
            ui,
            action,
            Action::EnlargeSelection,
            "Enlarge...",
            "",
            has_sel,
        );
        menu_item(
            ui,
            action,
            Action::RotateSelection,
            "Rotate...",
            "",
            has_sel,
        );
        menu_item(ui, action, Action::ScaleSelection, "Scale...", "", has_sel);
        menu_item(
            ui,
            action,
            Action::SpecifySelection,
            "Specify...",
            "",
            has_img,
        );
        ui.separator();
        menu_item(
            ui,
            action,
            Action::AddToManager,
            "Add to Manager",
            "T",
            has_sel,
        );
        menu_item(
            ui,
            action,
            Action::SelectionProperties,
            "Properties...",
            "",
            has_sel,
        );
    });
    ui.menu_button("Options", |ui| {
        for (label, opt) in [
            ("Line Width...", OptionsKind::LineWidth),
            ("Colors...", OptionsKind::Colors),
            ("Point Tool...", OptionsKind::PointTool),
            ("Wand Tool...", OptionsKind::WandTool),
            ("Arrow Tool...", OptionsKind::ArrowTool),
            ("Fonts...", OptionsKind::Fonts),
            ("Conversions...", OptionsKind::Conversions),
            ("Memory & Threads...", OptionsKind::MemoryThreads),
            ("Appearance...", OptionsKind::Appearance),
            ("Misc...", OptionsKind::Misc),
            ("Reset...", OptionsKind::Reset),
        ] {
            menu_item(ui, action, Action::Options(opt), label, "", true);
        }
    });
}

fn show_image_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_img = state.has_active;
    let has_sel = has_img && state.has_selection;
    let total_planes = state.channels.max(1) * state.slices.max(1) * state.frames.max(1);
    let has_z_stack = has_img && state.slices > 1;
    let has_multi_plane = has_img && total_planes > 1;
    let has_channels = has_img && state.channels > 1;
    let can_split_or_comp = has_img && (state.channels > 1 || state.is_rgb_or_rgba);

    ui.menu_button("Type", |ui| {
        for (label, target, enabled) in [
            ("8-bit", ImageTypeTarget::Gray8, has_img),
            ("16-bit", ImageTypeTarget::Gray16, has_img),
            ("32-bit", ImageTypeTarget::Gray32, has_img),
            ("8-bit Color", ImageTypeTarget::Color8, has_img),
            ("RGB Color", ImageTypeTarget::RgbColor, has_img),
            (
                "RGB Stack",
                ImageTypeTarget::RgbStack,
                has_img && state.is_rgb_or_rgba,
            ),
            (
                "HSB Stack",
                ImageTypeTarget::HsbStack,
                has_img && state.is_rgb_or_rgba,
            ),
        ] {
            menu_item(ui, action, Action::ConvertType(target), label, "", enabled);
        }
    });
    ui.separator();
    ui.menu_button("Adjust", |ui| {
        menu_item(
            ui,
            action,
            Action::BrightnessContrast,
            "Brightness/Contrast...",
            "Shift+C",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::WindowLevel,
            "Window/Level...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::ColorBalance,
            "Color Balance...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::Threshold,
            "Threshold...",
            "Ctrl+Shift+T",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::ColorThreshold,
            "Color Threshold...",
            "",
            has_img && state.is_rgb_or_rgba,
        );
        menu_item(ui, action, Action::ImageSize, "Size...", "", has_img);
        menu_item(
            ui,
            action,
            Action::CanvasSize,
            "Canvas Size...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::Options(OptionsKind::LineWidth),
            "Line Width...",
            "",
            true,
        );
    });
    menu_item(
        ui,
        action,
        Action::ShowInfo,
        "Show Info...",
        "Ctrl+I",
        has_img,
    );
    menu_item(
        ui,
        action,
        Action::ImageProperties,
        "Properties...",
        "Ctrl+Shift+P",
        has_img,
    );
    ui.menu_button("Color", |ui| {
        let mut composite = state.is_composite;
        if ui
            .add_enabled(
                has_channels,
                egui::Checkbox::new(&mut composite, "Composite"),
            )
            .changed()
        {
            *action = Some(Action::ToggleComposite);
            ui.close();
        }
        menu_item(
            ui,
            action,
            Action::ChannelsTool,
            "Channels Tool...",
            "Ctrl+Shift+Z",
            true,
        );
        ui.separator();
        menu_item(
            ui,
            action,
            Action::SplitChannels,
            "Split Channels",
            "",
            can_split_or_comp,
        );
        menu_item(
            ui,
            action,
            Action::MergeChannels,
            "Merge Channels...",
            "",
            has_img || !state.open_image_titles.is_empty(),
        );
        menu_item(
            ui,
            action,
            Action::MakeComposite,
            "Make Composite",
            "",
            can_split_or_comp,
        );
        menu_item(ui, action, Action::StackToRgb, "Stack to RGB", "", has_img);
        menu_item(
            ui,
            action,
            Action::ArrangeChannels,
            "Arrange Channels...",
            "",
            has_channels,
        );
        ui.separator();
        menu_item(ui, action, Action::ShowLut, "Show LUT", "", has_img);
        menu_item(ui, action, Action::EditLut, "Edit LUT...", "", has_img);
    });
    ui.menu_button("Stacks", |ui| {
        menu_item(ui, action, Action::AddSlice, "Add Slice", "", has_img);
        menu_item(
            ui,
            action,
            Action::DeleteSlice,
            "Delete Slice",
            "",
            has_z_stack,
        );
        menu_item(
            ui,
            action,
            Action::NextSlice,
            "Next Slice",
            "]",
            has_z_stack,
        );
        menu_item(
            ui,
            action,
            Action::PreviousSlice,
            "Previous Slice",
            "[",
            has_z_stack,
        );
        menu_item(
            ui,
            action,
            Action::SetSlice,
            "Set Slice...",
            "",
            has_multi_plane,
        );
        ui.separator();
        menu_item(
            ui,
            action,
            Action::ImagesToStack,
            "Images to Stack...",
            "",
            has_img || !state.open_image_titles.is_empty(),
        );
        menu_item(
            ui,
            action,
            Action::StackToImages,
            "Stack to Images",
            "",
            has_multi_plane,
        );
        menu_item(
            ui,
            action,
            Action::MakeMontage,
            "Make Montage...",
            "",
            has_multi_plane,
        );
        menu_item(ui, action, Action::Reslice, "Reslice...", "", has_z_stack);
        menu_item(
            ui,
            action,
            Action::OrthogonalViews,
            "Orthogonal Views",
            "",
            has_z_stack,
        );
        menu_item(
            ui,
            action,
            Action::ZProject,
            "Z Project...",
            "",
            has_z_stack,
        );
        menu_item(
            ui,
            action,
            Action::PlotZProfile,
            "Plot Z-axis Profile",
            "",
            has_z_stack,
        );
        ui.separator();
        ui.menu_button("Tools", |ui| {
            menu_item(
                ui,
                action,
                Action::MakeSubstack,
                "Make Substack...",
                "",
                has_img && (state.slices > 1 || state.frames > 1),
            );
            menu_item(
                ui,
                action,
                Action::SliceRemover,
                "Slice Remover...",
                "",
                has_img && (state.slices > 1 || state.frames > 1),
            );
            menu_item(
                ui,
                action,
                Action::Concatenate,
                "Concatenate...",
                "",
                has_img || !state.open_image_titles.is_empty(),
            );
            menu_item(
                ui,
                action,
                Action::CombineStacks,
                "Combine...",
                "",
                has_img || !state.open_image_titles.is_empty(),
            );
            menu_item(ui, action, Action::ReverseStack, "Reverse", "", has_z_stack);
            menu_item(
                ui,
                action,
                Action::LabelStack,
                "Label...",
                "",
                has_multi_plane,
            );
            menu_item(
                ui,
                action,
                Action::StackStatistics,
                "Statistics",
                "",
                has_img,
            );
        });
        ui.menu_button("Animation", |ui| {
            menu_item(
                ui,
                action,
                Action::StartAnimation,
                "Start Animation",
                "",
                has_img && !state.animating && (state.slices > 1 || state.frames > 1),
            );
            menu_item(
                ui,
                action,
                Action::StopAnimation,
                "Stop Animation",
                "",
                has_img && state.animating,
            );
            menu_item(
                ui,
                action,
                Action::AnimationOptions,
                "Animation Options...",
                "",
                true,
            );
        });
    });
    ui.menu_button("Hyperstacks", |ui| {
        menu_item(
            ui,
            action,
            Action::NewHyperstack,
            "New Hyperstack...",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::StackToHyperstack,
            "Stack to Hyperstack...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::HyperstackToStack,
            "Hyperstack to Stack",
            "",
            has_multi_plane,
        );
        menu_item(
            ui,
            action,
            Action::ReduceDimensionality,
            "Reduce Dimensionality...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::HyperstackChannels,
            "Channels...",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ReorderHyperstack,
            "Re-order Hyperstack...",
            "",
            has_img,
        );
    });
    ui.separator();
    menu_item(ui, action, Action::Crop, "Crop", "Ctrl+Shift+X", has_sel);
    menu_item(
        ui,
        action,
        Action::Duplicate,
        "Duplicate...",
        "Ctrl+Shift+D",
        has_img,
    );
    menu_item(ui, action, Action::Rename, "Rename...", "", has_img);
    menu_item(ui, action, Action::Scale, "Scale...", "Ctrl+E", has_img);
    ui.menu_button("Transform", |ui| {
        menu_item(
            ui,
            action,
            Action::FlipHorizontally,
            "Flip Horizontally",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::FlipVertically,
            "Flip Vertically",
            "",
            has_img,
        );
        menu_item(ui, action, Action::FlipZ, "Flip Z", "", has_z_stack);
        menu_item(
            ui,
            action,
            Action::Rotate90Right,
            "Rotate 90 Degrees Right",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::Rotate90Left,
            "Rotate 90 Degrees Left",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::RotateArbitrary,
            "Rotate...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Translate, "Translate...", "", has_img);
        menu_item(ui, action, Action::Bin, "Bin...", "", has_img);
    });
    ui.menu_button("Zoom", |ui| {
        menu_item(ui, action, Action::ZoomIn, "In", "+", has_img);
        menu_item(ui, action, Action::ZoomOut, "Out", "-", has_img);
        menu_item(
            ui,
            action,
            Action::ZoomOriginal,
            "Original Scale",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Zoom100, "View 100%", "", has_img);
        menu_item(
            ui,
            action,
            Action::ZoomToSelection,
            "To Selection",
            "",
            has_sel,
        );
        menu_item(ui, action, Action::ZoomFit, "Fit to Window", "", has_img);
        menu_item(ui, action, Action::ZoomSet, "Set...", "", has_img);
        menu_item(ui, action, Action::ZoomMaximize, "Maximize", "", has_img);
    });
    ui.menu_button("Overlay", |ui| {
        menu_item(
            ui,
            action,
            Action::OverlayAddSelection,
            "Add Selection...",
            "Ctrl+B",
            has_sel,
        );
        menu_item(
            ui,
            action,
            Action::OverlayAddImage,
            "Add Image...",
            "",
            has_img && state.open_image_titles.len() > 1,
        );
        let toggle_label = if state.overlay_visible {
            "Hide Overlay"
        } else {
            "Show Overlay"
        };
        menu_item(
            ui,
            action,
            Action::OverlayToggleVisible,
            toggle_label,
            "",
            has_img && state.overlay_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::OverlayFromRoiManager,
            "From ROI Manager",
            "",
            has_img && state.roi_manager_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::OverlayToRoiManager,
            "To ROI Manager",
            "",
            has_img && state.overlay_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::OverlayRemove,
            "Remove Overlay",
            "",
            has_img && state.overlay_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::OverlayFlatten,
            "Flatten",
            "Ctrl+Shift+F",
            has_img,
        );
        menu_item(ui, action, Action::OverlayLabels, "Labels...", "", has_img);
        menu_item(
            ui,
            action,
            Action::OverlayOptions,
            "Overlay Options...",
            "",
            true,
        );
    });
    ui.separator();
    ui.menu_button("Lookup Tables", |ui| {
        for &lut in LutId::ALL {
            menu_item(ui, action, Action::SetLut(lut), lut.label(), "", has_img);
        }
        ui.separator();
        menu_item(ui, action, Action::LoadLut, "Load LUT...", "", has_img);
    });
}

fn show_process_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_img = state.has_active;
    let has_any = has_img || !state.open_image_titles.is_empty();

    menu_item(
        ui,
        action,
        Action::Smooth,
        "Smooth",
        "Ctrl+Shift+S",
        has_img,
    );
    menu_item(ui, action, Action::Sharpen, "Sharpen", "", has_img);
    menu_item(ui, action, Action::FindEdges, "Find Edges", "", has_img);
    menu_item(
        ui,
        action,
        Action::FindMaxima,
        "Find Maxima...",
        "",
        has_img,
    );
    menu_item(
        ui,
        action,
        Action::EnhanceContrast,
        "Enhance Contrast...",
        "",
        has_img,
    );
    ui.menu_button("Noise", |ui| {
        menu_item(ui, action, Action::AddNoise, "Add Noise", "", has_img);
        menu_item(
            ui,
            action,
            Action::AddSpecifiedNoise,
            "Add Specified Noise...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SaltAndPepper,
            "Salt and Pepper",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Despeckle, "Despeckle", "", has_img);
        menu_item(
            ui,
            action,
            Action::RemoveOutliers,
            "Remove Outliers...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::RemoveNans,
            "Remove NaNs...",
            "",
            has_img && state.is_gray32,
        );
    });
    ui.menu_button("Shadows", |ui| {
        for (label, dir) in [
            ("North", ShadowDirection::North),
            ("Northeast", ShadowDirection::Northeast),
            ("East", ShadowDirection::East),
            ("Southeast", ShadowDirection::Southeast),
            ("South", ShadowDirection::South),
            ("Southwest", ShadowDirection::Southwest),
            ("West", ShadowDirection::West),
            ("Northwest", ShadowDirection::Northwest),
        ] {
            menu_item(ui, action, Action::Shadow(dir), label, "", has_img);
        }
        ui.separator();
        menu_item(ui, action, Action::ShadowsDemo, "Shadows Demo", "", has_img);
    });
    ui.menu_button("Binary", |ui| {
        menu_item(ui, action, Action::MakeBinary, "Make Binary", "", has_img);
        menu_item(
            ui,
            action,
            Action::ConvertToMask,
            "Convert to Mask",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Erode, "Erode", "", has_img);
        menu_item(ui, action, Action::Dilate, "Dilate", "", has_img);
        menu_item(ui, action, Action::BinaryOpen, "Open", "", has_img);
        menu_item(ui, action, Action::BinaryClose, "Close", "", has_img);
        menu_item(ui, action, Action::FillHoles, "Fill Holes", "", has_img);
        menu_item(ui, action, Action::Outline, "Outline", "", has_img);
        ui.separator();
        menu_item(ui, action, Action::Skeletonize, "Skeletonize", "", has_img);
        menu_item(ui, action, Action::DistanceMap, "Distance Map", "", has_img);
        menu_item(
            ui,
            action,
            Action::UltimatePoints,
            "Ultimate Points",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Watershed, "Watershed", "", has_img);
        menu_item(ui, action, Action::Voronoi, "Voronoi", "", has_img);
        ui.separator();
        menu_item(
            ui,
            action,
            Action::Options(OptionsKind::Binary),
            "Options...",
            "",
            true,
        );
    });
    ui.menu_button("Math", |ui| {
        menu_item(ui, action, Action::MathAdd, "Add...", "", has_img);
        menu_item(ui, action, Action::MathSubtract, "Subtract...", "", has_img);
        menu_item(ui, action, Action::MathMultiply, "Multiply...", "", has_img);
        menu_item(ui, action, Action::MathDivide, "Divide...", "", has_img);
        ui.separator();
        menu_item(ui, action, Action::MathAnd, "AND...", "", has_img);
        menu_item(ui, action, Action::MathOr, "OR...", "", has_img);
        menu_item(ui, action, Action::MathXor, "XOR...", "", has_img);
        menu_item(ui, action, Action::MathMin, "Min...", "", has_img);
        menu_item(ui, action, Action::MathMax, "Max...", "", has_img);
        menu_item(ui, action, Action::MathGamma, "Gamma...", "", has_img);
        menu_item(ui, action, Action::MathSet, "Set...", "", has_img);
        ui.separator();
        menu_item(ui, action, Action::MathLog, "Log", "", has_img);
        menu_item(ui, action, Action::MathExp, "Exp", "", has_img);
        menu_item(ui, action, Action::MathSquare, "Square", "", has_img);
        menu_item(ui, action, Action::MathSqrt, "Square Root", "", has_img);
        menu_item(
            ui,
            action,
            Action::MathReciprocal,
            "Reciprocal",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::MathNanBackground,
            "NaN Background",
            "",
            has_img && state.is_gray32,
        );
        menu_item(ui, action, Action::MathAbs, "Abs", "", has_img);
        ui.separator();
        menu_item(ui, action, Action::MathMacro, "Macro...", "", has_img);
    });
    ui.menu_button("FFT", |ui| {
        menu_item(ui, action, Action::FftForward, "FFT", "", has_img);
        menu_item(
            ui,
            action,
            Action::FftInverse,
            "Inverse FFT",
            "",
            has_img && state.has_fft_spectrum,
        );
        menu_item(
            ui,
            action,
            Action::FftBandpass,
            "Bandpass Filter...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::FftCustomFilter,
            "Custom Filter...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::FftFdMath, "FD Math...", "", has_any);
        menu_item(
            ui,
            action,
            Action::FftSwapQuadrants,
            "Swap Quadrants",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::Options(OptionsKind::Fft),
            "FFT Options...",
            "",
            true,
        );
    });
    ui.menu_button("Filters", |ui| {
        menu_item(ui, action, Action::Convolve, "Convolve...", "", has_img);
        menu_item(
            ui,
            action,
            Action::GaussianBlur,
            "Gaussian Blur...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::MedianFilter, "Median...", "", has_img);
        menu_item(ui, action, Action::MeanFilter, "Mean...", "", has_img);
        menu_item(ui, action, Action::MinFilter, "Minimum...", "", has_img);
        menu_item(ui, action, Action::MaxFilter, "Maximum...", "", has_img);
        menu_item(
            ui,
            action,
            Action::VarianceFilter,
            "Variance...",
            "",
            has_img,
        );
        ui.separator();
        menu_item(
            ui,
            action,
            Action::UnsharpMask,
            "Unsharp Mask...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::TopHat, "Top Hat...", "", has_img);
        menu_item(
            ui,
            action,
            Action::KuwaharaFilter,
            "Kuwahara Filter...",
            "",
            has_img,
        );
    });
    ui.separator();
    ui.menu_button("Batch", |ui| {
        menu_item(ui, action, Action::BatchConvert, "Convert...", "", true);
        menu_item(ui, action, Action::BatchMeasure, "Measure...", "", true);
        menu_item(ui, action, Action::BatchMacro, "Macro...", "", true);
    });
    menu_item(
        ui,
        action,
        Action::ImageCalculator,
        "Image Calculator...",
        "",
        has_any,
    );
    menu_item(
        ui,
        action,
        Action::SubtractBackground,
        "Subtract Background...",
        "",
        has_img,
    );
    menu_item(
        ui,
        action,
        Action::RepeatCommand,
        "Repeat Command",
        "Ctrl+R",
        state.has_last_command,
    );
}

fn show_analyze_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_img = state.has_active;
    let has_sel = has_img && state.has_selection;

    menu_item(ui, action, Action::Measure, "Measure", "Ctrl+M", has_img);
    menu_item(
        ui,
        action,
        Action::AnalyzeParticles,
        "Analyze Particles...",
        "",
        has_img,
    );
    menu_item(
        ui,
        action,
        Action::Summarize,
        "Summarize",
        "",
        state.has_results,
    );
    menu_item(
        ui,
        action,
        Action::Distribution,
        "Distribution...",
        "",
        state.has_results,
    );
    menu_item(ui, action, Action::LabelMeasurement, "Label", "", has_img);
    menu_item(
        ui,
        action,
        Action::ClearResults,
        "Clear Results",
        "",
        state.has_results,
    );
    menu_item(
        ui,
        action,
        Action::SetMeasurements,
        "Set Measurements...",
        "",
        true,
    );
    ui.separator();
    menu_item(ui, action, Action::SetScale, "Set Scale...", "", has_img);
    menu_item(ui, action, Action::Calibrate, "Calibrate...", "", has_img);
    menu_item(
        ui,
        action,
        Action::Histogram,
        "Histogram",
        "Ctrl+H",
        has_img,
    );
    menu_item(
        ui,
        action,
        Action::PlotProfile,
        "Plot Profile",
        "Ctrl+K",
        has_img && state.has_line_or_rect_roi,
    );
    menu_item(
        ui,
        action,
        Action::SurfacePlot,
        "Surface Plot...",
        "",
        has_img,
    );
    ui.menu_button("Gels", |ui| {
        menu_item(
            ui,
            action,
            Action::GelSelectFirstLane,
            "Select First Lane",
            "",
            has_img && state.has_rect_roi,
        );
        menu_item(
            ui,
            action,
            Action::GelSelectNextLane,
            "Select Next Lane",
            "",
            has_img && state.has_rect_roi && state.gel_lane_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::GelPlotLanes,
            "Plot Lanes",
            "",
            has_img && state.gel_lane_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::GelReplotLanes,
            "Re-plot Lanes",
            "",
            has_img && state.gel_lane_count > 0,
        );
        menu_item(
            ui,
            action,
            Action::GelLabelPeaks,
            "Label Peaks",
            "",
            state.gel_has_profiles,
        );
        menu_item(
            ui,
            action,
            Action::GelResetLanes,
            "Reset Lanes",
            "",
            state.gel_lane_count > 0,
        );
    });
    ui.menu_button("Tools", |ui| {
        menu_item(ui, action, Action::RoiManager, "ROI Manager...", "", true);
        menu_item(
            ui,
            action,
            Action::AddToManager,
            "Add to Manager",
            "T",
            has_sel,
        );
        ui.separator();
        menu_item(ui, action, Action::ScaleBar, "Scale Bar...", "", has_img);
        menu_item(
            ui,
            action,
            Action::CalibrationBar,
            "Calibration Bar...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::SynchronizeWindows,
            "Synchronize Windows",
            "",
            true,
        );
        menu_item(ui, action, Action::Grid, "Grid...", "", has_img);
    });
}

fn show_plugins_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_img = state.has_active;
    let can_load = !state.loading;
    let has_any = has_img || !state.open_image_titles.is_empty();

    ui.menu_button("Macros", |ui| {
        menu_item(ui, action, Action::MacroRun, "Run...", "", true);
        menu_item(ui, action, Action::MacroEdit, "Edit...", "", true);
        menu_item(ui, action, Action::MacroRecord, "Record...", "", true);
        menu_item(ui, action, Action::MacroStartup, "Startup Macros", "", true);
        menu_item(ui, action, Action::MacroInstall, "Install...", "", true);
    });
    ui.menu_button("Shortcuts", |ui| {
        menu_item(
            ui,
            action,
            Action::ListShortcuts,
            "List Shortcuts...",
            "",
            true,
        );
        menu_item(ui, action, Action::AddShortcut, "Add Shortcut...", "", true);
        menu_item(ui, action, Action::RemoveShortcut, "Remove...", "", true);
    });
    ui.menu_button("Utilities", |ui| {
        menu_item(
            ui,
            action,
            Action::FindCommands,
            "Find Commands...",
            "Ctrl+L",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ImageJrsProperties,
            "ImageJRS Properties",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::MonitorMemory,
            "Monitor Memory...",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::ClearUndoHistory,
            "Clear Undo History",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Benchmark, "Benchmark", "", true);
        menu_item(ui, action, Action::ResetAll, "Reset...", "", true);
    });
    ui.menu_button("New", |ui| {
        menu_item(ui, action, Action::NewMacro, "Macro", "", true);
        menu_item(
            ui,
            action,
            Action::NewExtensionManifest,
            "Extension Manifest (JSON)",
            "",
            true,
        );
        menu_item(ui, action, Action::NewTable, "Table...", "", true);
    });
    menu_item(
        ui,
        action,
        Action::CompileAndRun,
        "Compile and Run...",
        "",
        true,
    );
    menu_item(
        ui,
        action,
        Action::InstallPlugin,
        "Install...",
        "Ctrl+Shift+M",
        true,
    );
    ui.separator();
    ui.menu_button("3D", |ui| {
        menu_item(
            ui,
            action,
            Action::Project3D,
            "3D Project...",
            "",
            has_img && state.slices > 1,
        );
        menu_item(
            ui,
            action,
            Action::OrthogonalViews,
            "Orthogonal Views",
            "",
            has_img && state.slices > 1,
        );
        menu_item(
            ui,
            action,
            Action::SurfacePlot,
            "Surface Plot...",
            "",
            has_img,
        );
    });
    ui.menu_button("Analyze", |ui| {
        menu_item(
            ui,
            action,
            Action::RunRoiExtension,
            "Run ROI Extension...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::Grid, "Grid...", "", has_img);
        menu_item(ui, action, Action::CellCounter, "Cell Counter", "", has_img);
        menu_item(
            ui,
            action,
            Action::Colocalization,
            "Colocalization...",
            "",
            has_any,
        );
    });
    ui.menu_button("Examples", |ui| {
        for (idx, &(name, _)) in EXAMPLES.iter().enumerate() {
            menu_item(ui, action, Action::RunExample(idx), name, "", true);
        }
    });
    ui.menu_button("Filters", |ui| {
        menu_item(
            ui,
            action,
            Action::LogFilter,
            "Laplacian of Gaussian...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::DogFilter,
            "Difference of Gaussians...",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::BilateralFilter,
            "Bilateral Filter...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::ClaheFilter, "CLAHE...", "", has_img);
        menu_item(
            ui,
            action,
            Action::AnisotropicDiffusion,
            "Anisotropic Diffusion...",
            "",
            has_img,
        );
    });
    ui.menu_button("Graphics", |ui| {
        menu_item(
            ui,
            action,
            Action::OpenSample(SampleKind::ColorWheel),
            "Color Wheel",
            "",
            can_load,
        );
        menu_item(
            ui,
            action,
            Action::OpenSample(SampleKind::TestChart),
            "Test Chart",
            "",
            can_load,
        );
        menu_item(
            ui,
            action,
            Action::OpenSample(SampleKind::Mandelbrot),
            "Mandelbrot Set",
            "",
            can_load,
        );
    });
    ui.menu_button("Input-Output", |ui| {
        menu_item(
            ui,
            action,
            Action::SaveStackTiff,
            "Export TIFF Stack...",
            "",
            has_img,
        );
        menu_item(ui, action, Action::ImportRaw, "Import Raw...", "", can_load);
        menu_item(
            ui,
            action,
            Action::ImportSequence,
            "Import Image Sequence...",
            "",
            can_load,
        );
        menu_item(
            ui,
            action,
            Action::InspectTiffTags,
            "Inspect TIFF Tags...",
            "",
            has_img,
        );
    });
    ui.menu_button("Scripts", |ui| {
        menu_item(
            ui,
            action,
            Action::OpenScriptEditor,
            "Open Script Editor",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::RunAutomationScript,
            "Run Automation Script...",
            "",
            true,
        );
        menu_item(
            ui,
            action,
            Action::OpenLogWindow,
            "Open Log Window",
            "",
            true,
        );
    });
    ui.menu_button("Stacks", |ui| {
        menu_item(
            ui,
            action,
            Action::StackStatistics,
            "Stack Statistics",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::ZCodeStack,
            "Z-Code Stack",
            "",
            has_img && state.slices > 1,
        );
        menu_item(
            ui,
            action,
            Action::TemporalColorCode,
            "Temporal-Color Code",
            "",
            has_img && (state.frames > 1 || state.slices > 1),
        );
    });
    ui.menu_button("Tools", |ui| {
        menu_item(
            ui,
            action,
            Action::PixelInspector,
            "Pixel Inspector",
            "",
            has_img,
        );
        menu_item(
            ui,
            action,
            Action::RgbHistogram,
            "RGB Histogram",
            "",
            has_img && state.is_rgb_or_rgba,
        );
        menu_item(
            ui,
            action,
            Action::FindCommands,
            "Command Finder...",
            "",
            true,
        );
    });

    if !state.installed_plugins.is_empty() {
        ui.separator();
        for plugin in &state.installed_plugins {
            menu_item(
                ui,
                action,
                Action::RunInstalledPlugin(plugin.clone()),
                &plugin.name,
                "",
                true,
            );
        }
    }
}

fn show_window_menu(ui: &mut egui::Ui, state: &MenuViewState, action: &mut Option<Action>) {
    let has_windows = !state.open_image_titles.is_empty();
    menu_item(
        ui,
        action,
        Action::WindowShowAll,
        "Show All",
        "Ctrl+]",
        true,
    );
    menu_item(
        ui,
        action,
        Action::WindowMainWindow,
        "Main Window [enter]",
        "",
        true,
    );
    menu_item(
        ui,
        action,
        Action::WindowPutBehind,
        "Put Behind [tab]",
        "",
        has_windows,
    );
    menu_item(
        ui,
        action,
        Action::WindowCascade,
        "Cascade",
        "",
        has_windows,
    );
    menu_item(ui, action, Action::WindowTile, "Tile", "", has_windows);
    ui.separator();
    menu_item(ui, action, Action::WindowResults, "Results", "", true);
    menu_item(ui, action, Action::WindowLog, "Log", "", true);
    menu_item(
        ui,
        action,
        Action::WindowRoiManager,
        "ROI Manager",
        "",
        true,
    );
    menu_item(
        ui,
        action,
        Action::WindowMacroRecorder,
        "Macro Recorder",
        "",
        true,
    );
    if has_windows {
        ui.separator();
        for (idx, title, is_active) in &state.open_image_titles {
            if ui.selectable_label(*is_active, title).clicked() {
                *action = Some(Action::ActivateWindow(*idx));
                ui.close();
            }
        }
    }
}

fn show_help_menu(ui: &mut egui::Ui, action: &mut Option<Action>) {
    menu_item(ui, action, Action::About, "About ImageJRS", "", true);
    menu_item(
        ui,
        action,
        Action::FindCommands,
        "Command Finder...",
        "Ctrl+L",
        true,
    );
    menu_item(
        ui,
        action,
        Action::KeyboardShortcuts,
        "Keyboard Shortcuts...",
        "",
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_view_state_defaults_and_top_level_menus() {
        let state = MenuViewState::default();
        assert!(!state.has_active);
        assert!(state.recent_is_empty);
        assert!(state.open_image_titles.is_empty());
        assert_eq!(
            TOP_LEVEL_MENUS,
            &[
                "File", "Edit", "Image", "Process", "Analyze", "Plugins", "Window", "Help"
            ]
        );
    }

    #[test]
    fn show_menu_bar_renders_all_eight_top_level_menus_without_panic() {
        let ctx = egui::Context::default();
        let state = MenuViewState {
            has_active: true,
            can_undo: true,
            can_redo: true,
            channels: 2,
            slices: 4,
            frames: 3,
            open_image_titles: vec![(0, "blobs.tif".into(), true), (1, "hela.tif".into(), false)],
            recent_files: vec![PathBuf::from("blobs.tif")],
            recent_is_empty: false,
            installed_plugins: vec![InstalledPlugin {
                name: "CustomMacro".into(),
                path: PathBuf::from("custom.ijm"),
                is_extension: false,
            }],
            ..Default::default()
        };

        let mut returned = None;
        let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
            returned = Some(show_menu_bar(ui, &state));
        });
        full.textures_delta.clear();
        assert_eq!(returned, Some((None, false)));
    }

    #[test]
    fn action_variants_cover_lut_samples_and_shadows() {
        assert_eq!(LutId::ALL.len(), 26);
        assert_eq!(SampleKind::ALL.len(), 10);
        let a = Action::SetLut(LutId::Viridis);
        let b = Action::OpenSample(SampleKind::Blobs);
        let c = Action::Shadow(ShadowDirection::Northwest);
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_eq!(Action::RepeatCommand, Action::RepeatCommand);
        assert_ne!(
            Action::ShowFolder(FolderKind::Plugins),
            Action::ShowFolder(FolderKind::Macros)
        );
        assert_ne!(
            Action::ConvertType(ImageTypeTarget::Gray8),
            Action::ConvertType(ImageTypeTarget::HsbStack)
        );
        assert_ne!(
            Action::Options(OptionsKind::WandTool),
            Action::Options(OptionsKind::Binary)
        );
    }

    #[test]
    fn submenus_render_with_empty_and_populated_state() {
        let ctx = egui::Context::default();
        let empty = MenuViewState::default();
        let populated = MenuViewState {
            has_active: true,
            is_dirty: false,
            can_save_overwrite: true,
            can_save_session: true,
            can_save_png: true,
            is_gray32: true,
            has_selection: true,
            has_rect_roi: true,
            has_line_or_rect_roi: true,
            has_restorable_selection: true,
            can_undo: true,
            can_redo: true,
            has_clipboard: true,
            has_fft_spectrum: true,
            channels: 3,
            slices: 5,
            frames: 2,
            is_rgb_or_rgba: true,
            is_composite: true,
            overlay_visible: true,
            overlay_count: 2,
            animating: true,
            sync_open: true,
            has_results: true,
            has_last_command: true,
            last_command_label: "Smooth".into(),
            roi_manager_count: 1,
            gel_lane_count: 2,
            gel_has_profiles: true,
            open_image_titles: vec![(0, "a.tif".into(), true), (1, "b.tif".into(), false)],
            recent_files: vec![PathBuf::from("a.tif")],
            installed_plugins: vec![],
            recent_is_empty: false,
            loading: false,
        };
        for st in [&empty, &populated] {
            let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut act = None;
                show_file_menu(ui, st, &mut act);
                show_edit_menu(ui, st, &mut act);
                show_image_menu(ui, st, &mut act);
                show_process_menu(ui, st, &mut act);
                show_analyze_menu(ui, st, &mut act);
                show_plugins_menu(ui, st, &mut act);
                show_window_menu(ui, st, &mut act);
                show_help_menu(ui, &mut act);
                assert!(act.is_none());
            });
            full.textures_delta.clear();
        }
    }
}
