//! Extended parameter dialogs (`ExtendedDialog`) and floating tool window UIs.

use eframe::egui::{self, Button, Color32, Stroke, StrokeKind, pos2, vec2};
use imagejrs_core::{
    Anchor, BinMethod, CalcOp, CalibrationFunction, ColorThresholdSpace, FdMathOp,
    FindMaximaOptions, HyperstackOrder, IntensityCalibration, Interpolation, LutId, PasteMode,
    PixelType, Plane, ResliceFrom, Samples, ScaleBarOptions, StripeSuppression, SurfacePlotOptions,
    WandMode, lut_table,
};
use std::path::PathBuf;

use super::macro_engine::{COMMAND_REGISTRY, CommandSpec, EXAMPLES, search_commands};
use super::menus::OptionsKind;
use super::state::{
    CellCounterState, CommandFinderState, DesktopOptions, GridStyle, InfoWindowState,
    LogWindowState, MacroEditorState, MacroRecorderState, MemoryMonitorState, PixelInspectorState,
    PrintSetup, ShortcutsState, SyncWindowsState,
};

// ============================================================================
// Auxiliary Sub-enums for Extended Dialogs
// ============================================================================

/// Options tab rendered inside [`ExtendedDialog::OptionsDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionsTab {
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
    Binary,
    Fft,
}

impl From<OptionsKind> for OptionsTab {
    fn from(kind: OptionsKind) -> Self {
        match kind {
            OptionsKind::LineWidth => Self::LineWidth,
            OptionsKind::Colors => Self::Colors,
            OptionsKind::PointTool => Self::PointTool,
            OptionsKind::WandTool => Self::WandTool,
            OptionsKind::ArrowTool => Self::ArrowTool,
            OptionsKind::Fonts => Self::Fonts,
            OptionsKind::Conversions => Self::Conversions,
            OptionsKind::MemoryThreads => Self::MemoryThreads,
            OptionsKind::Appearance => Self::Appearance,
            OptionsKind::Misc | OptionsKind::Reset => Self::Misc,
            OptionsKind::Binary => Self::Binary,
            OptionsKind::Fft => Self::Fft,
        }
    }
}

/// Output mode for `Process > Find Maxima...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaximaOutput {
    PointSelection,
    SinglePoints,
    MaximaWithinTolerance,
    Count,
    List,
}

/// Neighborhood rank filter selection for [`ExtendedDialog::MeanMinMaxVar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankFilterKind {
    Mean,
    Minimum,
    Maximum,
    Variance,
}

/// Edge-preserving filter selection for [`ExtendedDialog::BilateralClaheDiffusion`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeFilterKind {
    Bilateral,
    Clahe,
    AnisotropicDiffusion,
}

/// Parameterized unary math command for [`ExtendedDialog::MathUnaryValue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathUnaryParamKind {
    And,
    Or,
    Xor,
    Min,
    Max,
    Gamma,
    Set,
    NanBackground,
}

/// Batch processing workflow mode for [`ExtendedDialog::BatchWorkflow`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchMode {
    Convert,
    Measure,
    Macro,
}

/// Output image format for `Process > Batch > Convert...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchOutputFormat {
    Tiff,
    Png,
    Jpeg,
    Bmp,
    Gif,
}

/// Measurement column selector for `Analyze > Distribution...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistributionColumn {
    Area,
    Mean,
    Min,
    Max,
    StdDev,
    Length,
    Perimeter,
    Circularity,
}

// ============================================================================
// ExtendedDialog State & Constructors
// ============================================================================

/// Interactive parameter state for all extended ImageJRS modal/modeless dialogs.
#[derive(Clone, Debug, PartialEq)]
pub enum ExtendedDialog {
    Scale {
        width: u32,
        height: u32,
        orig_width: u32,
        orig_height: u32,
        constrain_aspect: bool,
        average_when_downsizing: bool,
        interpolation: Interpolation,
        process_stack: bool,
    },
    CanvasSize {
        width: u32,
        height: u32,
        anchor: Anchor,
        zero_fill: bool,
        fill: u16,
    },
    RotateArbitrary {
        angle_deg: f64,
        grid_lines: u32,
        interpolation: Interpolation,
        enlarge: bool,
        fill: u16,
        process_stack: bool,
    },
    Translate {
        dx: f64,
        dy: f64,
        interpolation: Interpolation,
        fill: u16,
        process_stack: bool,
    },
    Bin {
        bx: u32,
        by: u32,
        bz: u32,
        method: BinMethod,
    },
    NewHyperstack {
        title: String,
        kind: PixelType,
        width: u32,
        height: u32,
        channels: usize,
        slices: usize,
        frames: usize,
        composite: bool,
        fill_label: bool,
    },
    StackToHyperstack {
        order: HyperstackOrder,
        channels: usize,
        slices: usize,
        frames: usize,
        total_planes: usize,
        display_composite: bool,
    },
    ReorderHyperstack {
        c_source: usize,
        z_source: usize,
        t_source: usize,
    },
    ReduceDim {
        keep_c: bool,
        keep_z: bool,
        keep_t: bool,
        keep_source: bool,
    },
    MakeSubstack {
        spec: String,
        delete_slices: bool,
    },
    SliceRemover {
        first: usize,
        last: usize,
        increment: usize,
    },
    Concatenate {
        idx_a: usize,
        idx_b: usize,
        title: String,
        keep_sources: bool,
    },
    Combine {
        idx_a: usize,
        idx_b: usize,
        horizontal: bool,
    },
    MakeMontage {
        cols: u32,
        rows: u32,
        scale: f64,
        first: usize,
        last: usize,
        increment: usize,
        border_width: u32,
        label: bool,
    },
    Reslice {
        from: ResliceFrom,
        output_spacing: f64,
        avoid_interpolation: bool,
    },
    Project3D {
        axis_y: bool,
        frames: usize,
        start_deg: f64,
        step_deg: f64,
    },
    DepthColorCode {
        lut: LutId,
        start_slice: usize,
        end_slice: usize,
        over_frames: bool,
        create_bar: bool,
    },
    ImportRaw {
        path: Option<PathBuf>,
        pixel_type: PixelType,
        width: u32,
        height: u32,
        offset: usize,
        count: usize,
        gap: usize,
        little_endian: bool,
        signed_16: bool,
    },
    SaveJpeg {
        quality: u8,
    },
    Rename {
        title: String,
    },
    AddSlice {
        after_current: bool,
        fill: u16,
    },
    SetSlice {
        channel: usize,
        slice: usize,
        frame: usize,
    },
    SpecifyRoi {
        width: u32,
        height: u32,
        x: u32,
        y: u32,
        oval: bool,
        centered: bool,
    },
    EnlargeRoi {
        pixels: i32,
    },
    MakeBand {
        thickness: u32,
    },
    RotateRoi {
        angle_deg: f64,
    },
    ScaleRoi {
        sx: f64,
        sy: f64,
        centered: bool,
    },
    OverlayAddSelection {
        stroke: [u8; 3],
        width: u32,
        fill_enabled: bool,
        fill_rgba: [u8; 4],
        label: String,
    },
    OverlayLabels {
        show_labels: bool,
        color: [u8; 3],
        font_scale: u32,
    },
    PasteControl {
        mode: PasteMode,
    },
    PageSetup {
        setup: PrintSetup,
    },
    PrintDialog {
        setup: PrintSetup,
        title: String,
        copy_summary: bool,
    },
    OptionsDialog {
        tab: OptionsTab,
        options: DesktopOptions,
        fft_display_spectrum: bool,
        fft_display_raw_power: bool,
    },
    ColorThreshold {
        space: ColorThresholdSpace,
        c1_min: f64,
        c1_max: f64,
        c2_min: f64,
        c2_max: f64,
        c3_min: f64,
        c3_max: f64,
    },
    WindowLevel {
        window: f64,
        level: f64,
        max_limit: u16,
    },
    ColorBalance {
        channel: usize,
        min: u16,
        max: u16,
        max_limit: u16,
    },
    EditLut {
        name: String,
        table: Box<[[u8; 3]; 256]>,
        selected_idx: usize,
        invert: bool,
    },
    FindMaxima {
        prominence: f64,
        strict: bool,
        exclude_edges: bool,
        light_background: bool,
        output: MaximaOutput,
    },
    EnhanceContrast {
        saturated_pct: f64,
        normalize: bool,
        equalize: bool,
        process_stack: bool,
    },
    Convolve {
        kernel_text: String,
        normalize: bool,
        process_stack: bool,
        error: Option<String>,
    },
    UnsharpMask {
        sigma: f64,
        weight: f64,
        process_stack: bool,
    },
    TopHat {
        radius: f64,
        light_bg: bool,
        process_stack: bool,
    },
    Kuwahara {
        radius: usize,
        process_stack: bool,
    },
    MeanMinMaxVar {
        kind: RankFilterKind,
        radius: f64,
        process_stack: bool,
    },
    LogDogFilter {
        is_dog: bool,
        sigma1: f64,
        sigma2: f64,
        process_stack: bool,
    },
    BilateralClaheDiffusion {
        kind: EdgeFilterKind,
        param_a: f64,
        param_b: f64,
        param_c: f64,
        process_stack: bool,
    },
    SpecifiedNoise {
        sigma: f64,
        seed: u64,
        process_stack: bool,
    },
    RemoveOutliers {
        nan_only: bool,
        radius: f64,
        threshold: f64,
        bright: bool,
        process_stack: bool,
    },
    SubtractBackground {
        radius: f64,
        light_bg: bool,
        create_bg: bool,
        sliding_paraboloid: bool,
        process_stack: bool,
    },
    MathUnaryValue {
        kind: MathUnaryParamKind,
        value: f64,
        upper: f64,
        process_stack: bool,
    },
    MathMacro {
        expr: String,
        process_stack: bool,
    },
    FftBandpass {
        filter_large: f64,
        filter_small: f64,
        suppress: StripeSuppression,
        autoscale: bool,
        process_stack: bool,
    },
    FdMath {
        idx_a: usize,
        idx_b: usize,
        op: FdMathOp,
    },
    ImageCalculator {
        idx_a: usize,
        idx_b: usize,
        op: CalcOp,
        create_new_window: bool,
        float_result: bool,
    },
    BatchWorkflow {
        mode: BatchMode,
        input_dir: String,
        output_dir: String,
        output_format: BatchOutputFormat,
        macro_code: String,
    },
    Calibrate {
        function: CalibrationFunction,
        unit: String,
        table_text: String,
        error: Option<String>,
    },
    Distribution {
        column: DistributionColumn,
        bins: usize,
        use_range: bool,
        min: f64,
        max: f64,
    },
    SurfacePlot {
        opts: SurfacePlotOptions,
    },
    ScaleBar {
        opts: ScaleBarOptions,
        overlay: bool,
    },
    CalibrationBar {
        location: Anchor,
        min: f64,
        max: f64,
        overlay: bool,
    },
    Grid {
        style: GridStyle,
        area_per_point: f64,
        color: [u8; 3],
        random_offset: bool,
    },
    Colocalization {
        idx_a: usize,
        idx_b: usize,
        use_selection: bool,
    },
    AnimationOptions {
        fps: f64,
        oscillate: bool,
        start_immediately: bool,
    },
    CustomSlotAssign {
        slot: usize,
        name: String,
        code: String,
    },
    ShortcutAdd {
        remove_mode: bool,
        command_id: String,
        shortcut: String,
    },
}

impl Default for ExtendedDialog {
    fn default() -> Self {
        Self::new_scale(512, 512)
    }
}

impl ExtendedDialog {
    pub fn new_scale(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self::Scale {
            width: w,
            height: h,
            orig_width: w,
            orig_height: h,
            constrain_aspect: true,
            average_when_downsizing: true,
            interpolation: Interpolation::Bilinear,
            process_stack: true,
        }
    }

    pub fn new_canvas_size(width: u32, height: u32) -> Self {
        Self::CanvasSize {
            width: width.max(1),
            height: height.max(1),
            anchor: Anchor::Center,
            zero_fill: true,
            fill: 0,
        }
    }

    pub fn new_rotate_arbitrary() -> Self {
        Self::RotateArbitrary {
            angle_deg: 15.0,
            grid_lines: 0,
            interpolation: Interpolation::Bilinear,
            enlarge: false,
            fill: 0,
            process_stack: false,
        }
    }

    pub fn new_translate() -> Self {
        Self::Translate {
            dx: 10.0,
            dy: 10.0,
            interpolation: Interpolation::Bilinear,
            fill: 0,
            process_stack: false,
        }
    }

    pub fn new_bin() -> Self {
        Self::Bin {
            bx: 2,
            by: 2,
            bz: 1,
            method: BinMethod::Average,
        }
    }

    pub fn new_hyperstack() -> Self {
        Self::NewHyperstack {
            title: "Hyperstack".into(),
            kind: PixelType::Gray8,
            width: 256,
            height: 256,
            channels: 2,
            slices: 5,
            frames: 3,
            composite: true,
            fill_label: false,
        }
    }

    pub fn new_stack_to_hyperstack(total_planes: usize) -> Self {
        let total = total_planes.max(1);
        Self::StackToHyperstack {
            order: HyperstackOrder::Xyczt,
            channels: 1,
            slices: total,
            frames: 1,
            total_planes: total,
            display_composite: true,
        }
    }

    pub fn new_reorder_hyperstack() -> Self {
        Self::ReorderHyperstack {
            c_source: 0,
            z_source: 1,
            t_source: 2,
        }
    }

    pub fn new_reduce_dim() -> Self {
        Self::ReduceDim {
            keep_c: true,
            keep_z: true,
            keep_t: false,
            keep_source: true,
        }
    }

    pub fn new_make_substack(slices: usize) -> Self {
        let s = slices.max(1);
        Self::MakeSubstack {
            spec: format!("1-{s}"),
            delete_slices: false,
        }
    }

    pub fn new_slice_remover(slices: usize) -> Self {
        Self::SliceRemover {
            first: 1,
            last: slices.max(1),
            increment: 2,
        }
    }

    pub fn new_concatenate() -> Self {
        Self::Concatenate {
            idx_a: 0,
            idx_b: 1,
            title: "Concatenated Stacks".into(),
            keep_sources: true,
        }
    }

    pub fn new_combine() -> Self {
        Self::Combine {
            idx_a: 0,
            idx_b: 1,
            horizontal: true,
        }
    }

    pub fn new_make_montage(total_planes: usize) -> Self {
        let total = total_planes.max(1);
        let cols = (total as f64).sqrt().ceil().max(1.0) as u32;
        let rows = (total as u32).div_ceil(cols).max(1);
        Self::MakeMontage {
            cols,
            rows,
            scale: 1.0,
            first: 1,
            last: total,
            increment: 1,
            border_width: 0,
            label: false,
        }
    }

    pub fn new_reslice() -> Self {
        Self::Reslice {
            from: ResliceFrom::Top,
            output_spacing: 1.0,
            avoid_interpolation: false,
        }
    }

    pub fn new_project_3d() -> Self {
        Self::Project3D {
            axis_y: true,
            frames: 18,
            start_deg: 0.0,
            step_deg: 20.0,
        }
    }

    pub fn new_depth_color_code(slices: usize, over_frames: bool) -> Self {
        Self::DepthColorCode {
            lut: LutId::Physics,
            start_slice: 1,
            end_slice: slices.max(1),
            over_frames,
            create_bar: true,
        }
    }

    pub fn new_import_raw(path: Option<PathBuf>) -> Self {
        Self::ImportRaw {
            path,
            pixel_type: PixelType::Gray8,
            width: 512,
            height: 512,
            offset: 0,
            count: 1,
            gap: 0,
            little_endian: false,
            signed_16: false,
        }
    }

    pub fn new_save_jpeg() -> Self {
        Self::SaveJpeg { quality: 85 }
    }

    pub fn new_rename(current_title: impl Into<String>) -> Self {
        Self::Rename {
            title: current_title.into(),
        }
    }

    pub fn new_add_slice() -> Self {
        Self::AddSlice {
            after_current: true,
            fill: 0,
        }
    }

    pub fn new_set_slice(channel: usize, slice: usize, frame: usize) -> Self {
        Self::SetSlice {
            channel: channel.max(1),
            slice: slice.max(1),
            frame: frame.max(1),
        }
    }

    pub fn new_specify_roi(w: u32, h: u32) -> Self {
        Self::SpecifyRoi {
            width: (w / 2).max(1),
            height: (h / 2).max(1),
            x: w / 4,
            y: h / 4,
            oval: false,
            centered: false,
        }
    }

    pub fn new_enlarge_roi() -> Self {
        Self::EnlargeRoi { pixels: 5 }
    }

    pub fn new_make_band() -> Self {
        Self::MakeBand { thickness: 5 }
    }

    pub fn new_rotate_roi() -> Self {
        Self::RotateRoi { angle_deg: 45.0 }
    }

    pub fn new_scale_roi() -> Self {
        Self::ScaleRoi {
            sx: 1.5,
            sy: 1.5,
            centered: true,
        }
    }

    pub fn new_overlay_add_selection(stroke: [u8; 3], width: u32) -> Self {
        Self::OverlayAddSelection {
            stroke,
            width: width.max(1),
            fill_enabled: false,
            fill_rgba: [255, 255, 0, 64],
            label: String::new(),
        }
    }

    pub fn new_overlay_labels(show_labels: bool, color: [u8; 3]) -> Self {
        Self::OverlayLabels {
            show_labels,
            color,
            font_scale: 2,
        }
    }

    pub fn new_paste_control(mode: PasteMode) -> Self {
        Self::PasteControl { mode }
    }

    pub fn new_page_setup(setup: PrintSetup) -> Self {
        Self::PageSetup { setup }
    }

    pub fn new_print_dialog(setup: PrintSetup, title: impl Into<String>) -> Self {
        Self::PrintDialog {
            setup,
            title: title.into(),
            copy_summary: false,
        }
    }

    pub fn new_options_dialog(tab: OptionsTab, options: DesktopOptions) -> Self {
        Self::OptionsDialog {
            tab,
            options,
            fft_display_spectrum: true,
            fft_display_raw_power: false,
        }
    }

    pub fn new_color_threshold() -> Self {
        Self::ColorThreshold {
            space: ColorThresholdSpace::Hsb,
            c1_min: 0.0,
            c1_max: 255.0,
            c2_min: 0.0,
            c2_max: 255.0,
            c3_min: 0.0,
            c3_max: 255.0,
        }
    }

    pub fn new_window_level(low: u16, high: u16, max_limit: u16) -> Self {
        let hi = high.max(low.saturating_add(1));
        Self::WindowLevel {
            window: f64::from(hi - low),
            level: (f64::from(low) + f64::from(hi)) * 0.5,
            max_limit: max_limit.max(1),
        }
    }

    pub fn new_color_balance(low: u16, high: u16, max_limit: u16) -> Self {
        Self::ColorBalance {
            channel: 3,
            min: low,
            max: high.max(low.saturating_add(1)),
            max_limit: max_limit.max(1),
        }
    }

    pub fn new_edit_lut(lut: LutId) -> Self {
        Self::EditLut {
            name: lut.label().to_owned(),
            table: Box::new(lut_table(lut)),
            selected_idx: 128,
            invert: false,
        }
    }

    pub fn new_find_maxima() -> Self {
        Self::FindMaxima {
            prominence: 10.0,
            strict: false,
            exclude_edges: false,
            light_background: false,
            output: MaximaOutput::PointSelection,
        }
    }

    pub fn new_enhance_contrast() -> Self {
        Self::EnhanceContrast {
            saturated_pct: 0.35,
            normalize: true,
            equalize: false,
            process_stack: false,
        }
    }

    pub fn new_convolve() -> Self {
        Self::Convolve {
            kernel_text: "-1 -1 -1\n-1 9 -1\n-1 -1 -1".into(),
            normalize: true,
            process_stack: false,
            error: None,
        }
    }

    pub fn new_unsharp_mask() -> Self {
        Self::UnsharpMask {
            sigma: 1.0,
            weight: 0.6,
            process_stack: false,
        }
    }

    pub fn new_top_hat() -> Self {
        Self::TopHat {
            radius: 2.0,
            light_bg: false,
            process_stack: false,
        }
    }

    pub fn new_kuwahara() -> Self {
        Self::Kuwahara {
            radius: 2,
            process_stack: false,
        }
    }

    pub fn new_mean_min_max_var(kind: RankFilterKind) -> Self {
        Self::MeanMinMaxVar {
            kind,
            radius: 2.0,
            process_stack: false,
        }
    }

    pub fn new_log_dog_filter(is_dog: bool) -> Self {
        Self::LogDogFilter {
            is_dog,
            sigma1: 1.5,
            sigma2: 3.0,
            process_stack: false,
        }
    }

    pub fn new_bilateral_clahe_diffusion(kind: EdgeFilterKind) -> Self {
        let (param_a, param_b, param_c) = match kind {
            EdgeFilterKind::Bilateral => (3.0, 25.0, 0.0),
            EdgeFilterKind::Clahe => (127.0, 256.0, 3.0),
            EdgeFilterKind::AnisotropicDiffusion => (10.0, 15.0, 0.2),
        };
        Self::BilateralClaheDiffusion {
            kind,
            param_a,
            param_b,
            param_c,
            process_stack: false,
        }
    }

    pub fn new_specified_noise() -> Self {
        Self::SpecifiedNoise {
            sigma: 25.0,
            seed: 42,
            process_stack: false,
        }
    }

    pub fn new_remove_outliers(nan_only: bool) -> Self {
        Self::RemoveOutliers {
            nan_only,
            radius: 2.0,
            threshold: 50.0,
            bright: true,
            process_stack: false,
        }
    }

    pub fn new_subtract_background() -> Self {
        Self::SubtractBackground {
            radius: 50.0,
            light_bg: false,
            create_bg: false,
            sliding_paraboloid: false,
            process_stack: false,
        }
    }

    pub fn new_math_unary_value(kind: MathUnaryParamKind) -> Self {
        let (value, upper) = match kind {
            MathUnaryParamKind::And => (255.0, 0.0),
            MathUnaryParamKind::Or | MathUnaryParamKind::Xor => (0.0, 0.0),
            MathUnaryParamKind::Min => (0.0, 0.0),
            MathUnaryParamKind::Max => (255.0, 0.0),
            MathUnaryParamKind::Gamma => (0.5, 0.0),
            MathUnaryParamKind::Set => (128.0, 0.0),
            MathUnaryParamKind::NanBackground => (1.0, 255.0),
        };
        Self::MathUnaryValue {
            kind,
            value,
            upper,
            process_stack: false,
        }
    }

    pub fn new_math_macro() -> Self {
        Self::MathMacro {
            expr: "v = v + 50*sin(2*PI*x/w)".into(),
            process_stack: false,
        }
    }

    pub fn new_fft_bandpass() -> Self {
        Self::FftBandpass {
            filter_large: 40.0,
            filter_small: 3.0,
            suppress: StripeSuppression::None,
            autoscale: true,
            process_stack: false,
        }
    }

    pub fn new_fd_math() -> Self {
        Self::FdMath {
            idx_a: 0,
            idx_b: 0,
            op: FdMathOp::Correlate,
        }
    }

    pub fn new_image_calculator() -> Self {
        Self::ImageCalculator {
            idx_a: 0,
            idx_b: 0,
            op: CalcOp::Subtract,
            create_new_window: true,
            float_result: false,
        }
    }

    pub fn new_batch_workflow(mode: BatchMode) -> Self {
        Self::BatchWorkflow {
            mode,
            input_dir: String::new(),
            output_dir: String::new(),
            output_format: BatchOutputFormat::Tiff,
            macro_code: "run(\"Smooth\");".into(),
        }
    }

    pub fn new_calibrate(cal: &IntensityCalibration) -> Self {
        let mut text = String::new();
        for (x, y) in cal.known_x.iter().zip(&cal.known_y) {
            use std::fmt::Write;
            let _ = writeln!(text, "{x} {y}");
        }
        if text.is_empty() {
            text = "0 0\n128 1.0\n255 2.0".into();
        }
        Self::Calibrate {
            function: if cal.function == CalibrationFunction::None {
                CalibrationFunction::StraightLine
            } else {
                cal.function
            },
            unit: if cal.unit.is_empty() {
                "OD".into()
            } else {
                cal.unit.clone()
            },
            table_text: text,
            error: None,
        }
    }

    pub fn new_distribution() -> Self {
        Self::Distribution {
            column: DistributionColumn::Area,
            bins: 32,
            use_range: false,
            min: 0.0,
            max: 100.0,
        }
    }

    pub fn new_surface_plot() -> Self {
        Self::SurfacePlot {
            opts: SurfacePlotOptions::default(),
        }
    }

    pub fn new_scale_bar() -> Self {
        Self::ScaleBar {
            opts: ScaleBarOptions {
                width_units: 50.0,
                height_px: 4,
                font_scale: 2,
                color: [255, 255, 255],
                bg_color: Some([0, 0, 0]),
                location: Anchor::BottomRight,
                hide_text: false,
            },
            overlay: true,
        }
    }

    pub fn new_calibration_bar() -> Self {
        Self::CalibrationBar {
            location: Anchor::TopRight,
            min: 0.0,
            max: 255.0,
            overlay: true,
        }
    }

    pub fn new_grid() -> Self {
        Self::Grid {
            style: GridStyle::Lines,
            area_per_point: 1000.0,
            color: [0, 255, 255],
            random_offset: false,
        }
    }

    pub fn new_colocalization() -> Self {
        Self::Colocalization {
            idx_a: 0,
            idx_b: 1,
            use_selection: true,
        }
    }

    pub fn new_animation_options(fps: f64, oscillate: bool) -> Self {
        Self::AnimationOptions {
            fps: if fps.is_finite() && fps > 0.0 {
                fps
            } else {
                7.0
            },
            oscillate,
            start_immediately: false,
        }
    }

    pub fn new_custom_slot_assign(slot: usize, current: Option<&(String, String)>) -> Self {
        Self::CustomSlotAssign {
            slot: slot.min(2),
            name: current.map_or_else(|| format!("Tool {}", slot.min(2) + 1), |(n, _)| n.clone()),
            code: current.map_or_else(|| "run(\"Invert\");".into(), |(_, c)| c.clone()),
        }
    }

    pub fn new_shortcut_add(remove_mode: bool) -> Self {
        Self::ShortcutAdd {
            remove_mode,
            command_id: COMMAND_REGISTRY
                .first()
                .map_or_else(String::new, |c| c.id.to_owned()),
            shortcut: if remove_mode {
                String::new()
            } else {
                "F5".into()
            },
        }
    }

    /// Window title for displaying this dialog in an immediate viewport or modal window.
    pub fn title(&self) -> &'static str {
        match self {
            Self::Scale { .. } => "Scale",
            Self::CanvasSize { .. } => "Canvas Size",
            Self::RotateArbitrary { .. } => "Rotate",
            Self::Translate { .. } => "Translate",
            Self::Bin { .. } => "Bin",
            Self::NewHyperstack { .. } => "New Hyperstack",
            Self::StackToHyperstack { .. } => "Stack to Hyperstack",
            Self::ReorderHyperstack { .. } => "Re-order Hyperstack",
            Self::ReduceDim { .. } => "Reduce Dimensionality",
            Self::MakeSubstack { .. } => "Substack Maker",
            Self::SliceRemover { .. } => "Slice Remover",
            Self::Concatenate { .. } => "Concatenate",
            Self::Combine { .. } => "Stack Combiner",
            Self::MakeMontage { .. } => "Make Montage",
            Self::Reslice { .. } => "Reslice",
            Self::Project3D { .. } => "3D Project",
            Self::DepthColorCode { over_frames, .. } => {
                if *over_frames {
                    "Temporal-Color Code"
                } else {
                    "Z-Code Stack"
                }
            }
            Self::ImportRaw { .. } => "Import Raw",
            Self::SaveJpeg { .. } => "Save as JPEG",
            Self::Rename { .. } => "Rename",
            Self::AddSlice { .. } => "Add Slice",
            Self::SetSlice { .. } => "Set Slice",
            Self::SpecifyRoi { .. } => "Specify",
            Self::EnlargeRoi { .. } => "Enlarge",
            Self::MakeBand { .. } => "Make Band",
            Self::RotateRoi { .. } => "Rotate Selection",
            Self::ScaleRoi { .. } => "Scale Selection",
            Self::OverlayAddSelection { .. } => "Add Selection",
            Self::OverlayLabels { .. } => "Overlay Labels",
            Self::PasteControl { .. } => "Paste Control",
            Self::PageSetup { .. } => "Page Setup",
            Self::PrintDialog { .. } => "Print",
            Self::OptionsDialog { tab, .. } => match tab {
                OptionsTab::LineWidth => "Line Width",
                OptionsTab::Colors => "Colors",
                OptionsTab::PointTool => "Point Tool",
                OptionsTab::WandTool => "Wand Tool",
                OptionsTab::ArrowTool => "Arrow Tool",
                OptionsTab::Fonts => "Fonts",
                OptionsTab::Conversions => "Conversions",
                OptionsTab::MemoryThreads => "Memory & Threads",
                OptionsTab::Appearance => "Appearance",
                OptionsTab::Misc => "Misc Options",
                OptionsTab::Binary => "Binary Options",
                OptionsTab::Fft => "FFT Options",
            },
            Self::ColorThreshold { .. } => "Threshold Color",
            Self::WindowLevel { .. } => "Window/Level",
            Self::ColorBalance { .. } => "Color Balance",
            Self::EditLut { .. } => "LUT Editor",
            Self::FindMaxima { .. } => "Find Maxima",
            Self::EnhanceContrast { .. } => "Enhance Contrast",
            Self::Convolve { .. } => "Convolver",
            Self::UnsharpMask { .. } => "Unsharp Mask",
            Self::TopHat { .. } => "Top Hat",
            Self::Kuwahara { .. } => "Kuwahara Filter",
            Self::MeanMinMaxVar { kind, .. } => match kind {
                RankFilterKind::Mean => "Mean",
                RankFilterKind::Minimum => "Minimum",
                RankFilterKind::Maximum => "Maximum",
                RankFilterKind::Variance => "Variance",
            },
            Self::LogDogFilter { is_dog, .. } => {
                if *is_dog {
                    "Difference of Gaussians"
                } else {
                    "Laplacian of Gaussian"
                }
            }
            Self::BilateralClaheDiffusion { kind, .. } => match kind {
                EdgeFilterKind::Bilateral => "Bilateral Filter",
                EdgeFilterKind::Clahe => "CLAHE",
                EdgeFilterKind::AnisotropicDiffusion => "Anisotropic Diffusion",
            },
            Self::SpecifiedNoise { .. } => "Add Specified Noise",
            Self::RemoveOutliers { nan_only, .. } => {
                if *nan_only {
                    "Remove NaNs"
                } else {
                    "Remove Outliers"
                }
            }
            Self::SubtractBackground { .. } => "Subtract Background",
            Self::MathUnaryValue { kind, .. } => match kind {
                MathUnaryParamKind::And => "AND",
                MathUnaryParamKind::Or => "OR",
                MathUnaryParamKind::Xor => "XOR",
                MathUnaryParamKind::Min => "Min",
                MathUnaryParamKind::Max => "Max",
                MathUnaryParamKind::Gamma => "Gamma",
                MathUnaryParamKind::Set => "Set",
                MathUnaryParamKind::NanBackground => "NaN Background",
            },
            Self::MathMacro { .. } => "Math Macro",
            Self::FftBandpass { .. } => "Bandpass Filter",
            Self::FdMath { .. } => "FD Math",
            Self::ImageCalculator { .. } => "Image Calculator",
            Self::BatchWorkflow { mode, .. } => match mode {
                BatchMode::Convert => "Batch Convert",
                BatchMode::Measure => "Batch Measure",
                BatchMode::Macro => "Batch Macro",
            },
            Self::Calibrate { .. } => "Calibrate",
            Self::Distribution { .. } => "Distribution",
            Self::SurfacePlot { .. } => "Surface Plotter",
            Self::ScaleBar { .. } => "Scale Bar",
            Self::CalibrationBar { .. } => "Calibration Bar",
            Self::Grid { .. } => "Grid",
            Self::Colocalization { .. } => "Colocalization",
            Self::AnimationOptions { .. } => "Animation Options",
            Self::CustomSlotAssign { .. } => "Assign Macro Tool",
            Self::ShortcutAdd { remove_mode, .. } => {
                if *remove_mode {
                    "Remove Shortcut"
                } else {
                    "Add Shortcut"
                }
            }
        }
    }

    /// Suggested inner viewport `[width, height]` for rendering this dialog.
    pub fn default_size(&self) -> [f32; 2] {
        match self {
            Self::Convolve { .. } | Self::Calibrate { .. } | Self::BatchWorkflow { .. } => {
                [420.0, 320.0]
            }
            Self::EditLut { .. } => [410.0, 290.0],
            Self::OptionsDialog { .. } | Self::ColorThreshold { .. } => [380.0, 270.0],
            _ => [360.0, 250.0],
        }
    }
}

// ============================================================================
// DialogOutcome & ExtendedDialogApply
// ============================================================================

/// Result of one frame of [`show_extended_dialog`].
#[derive(Clone, Debug, PartialEq)]
pub enum DialogOutcome {
    None,
    Close,
    Apply(ExtendedDialogApply),
}

/// Validated parameters emitted when the user confirms an [`ExtendedDialog`].
#[derive(Clone, Debug, PartialEq)]
pub enum ExtendedDialogApply {
    Scale {
        width: u32,
        height: u32,
        interpolation: Interpolation,
        process_stack: bool,
    },
    CanvasSize {
        width: u32,
        height: u32,
        anchor: Anchor,
        fill: u16,
    },
    RotateArbitrary {
        angle_deg: f64,
        interpolation: Interpolation,
        enlarge: bool,
        fill: u16,
        process_stack: bool,
    },
    Translate {
        dx: f64,
        dy: f64,
        interpolation: Interpolation,
        fill: u16,
        process_stack: bool,
    },
    Bin {
        bx: u32,
        by: u32,
        bz: u32,
        method: BinMethod,
    },
    NewHyperstack {
        title: String,
        kind: PixelType,
        width: u32,
        height: u32,
        channels: usize,
        slices: usize,
        frames: usize,
        composite: bool,
        fill_label: bool,
    },
    StackToHyperstack {
        order: HyperstackOrder,
        channels: usize,
        slices: usize,
        frames: usize,
        display_composite: bool,
    },
    ReorderHyperstack {
        order: [usize; 3],
    },
    ReduceDim {
        keep_c: bool,
        keep_z: bool,
        keep_t: bool,
        keep_source: bool,
    },
    MakeSubstack {
        spec: String,
        delete_slices: bool,
    },
    SliceRemover {
        first: usize,
        last: usize,
        increment: usize,
    },
    Concatenate {
        idx_a: usize,
        idx_b: usize,
        title: String,
        keep_sources: bool,
    },
    Combine {
        idx_a: usize,
        idx_b: usize,
        horizontal: bool,
    },
    MakeMontage {
        cols: u32,
        rows: u32,
        scale: f64,
        first: usize,
        last: usize,
        increment: usize,
        border_width: u32,
        label: bool,
    },
    Reslice {
        from: ResliceFrom,
        output_spacing: f64,
        avoid_interpolation: bool,
    },
    Project3D {
        axis_y: bool,
        frames: usize,
        start_deg: f64,
        step_deg: f64,
    },
    DepthColorCode {
        lut: LutId,
        start_slice: usize,
        end_slice: usize,
        over_frames: bool,
        create_bar: bool,
    },
    ImportRaw {
        path: Option<PathBuf>,
        pixel_type: PixelType,
        width: u32,
        height: u32,
        offset: usize,
        count: usize,
        gap: usize,
        little_endian: bool,
        signed_16: bool,
    },
    SaveJpeg {
        quality: u8,
    },
    Rename {
        title: String,
    },
    AddSlice {
        after_current: bool,
        fill: u16,
    },
    SetSlice {
        channel: usize,
        slice: usize,
        frame: usize,
    },
    SpecifyRoi {
        width: u32,
        height: u32,
        x: u32,
        y: u32,
        oval: bool,
        centered: bool,
    },
    EnlargeRoi {
        pixels: i32,
    },
    MakeBand {
        thickness: u32,
    },
    RotateRoi {
        angle_deg: f64,
    },
    ScaleRoi {
        sx: f64,
        sy: f64,
        centered: bool,
    },
    OverlayAddSelection {
        stroke: [u8; 3],
        width: u32,
        fill: Option<[u8; 4]>,
        label: Option<String>,
    },
    OverlayLabels {
        show_labels: bool,
        color: [u8; 3],
        font_scale: u32,
    },
    PasteControl {
        mode: PasteMode,
    },
    PageSetup {
        setup: PrintSetup,
    },
    PrintDialog {
        setup: PrintSetup,
        copy_summary: bool,
    },
    OptionsDialog {
        options: DesktopOptions,
        fft_display_spectrum: bool,
        fft_display_raw_power: bool,
    },
    ColorThreshold {
        space: ColorThresholdSpace,
        c1: (f64, f64),
        c2: (f64, f64),
        c3: (f64, f64),
    },
    WindowLevel {
        low: u16,
        high: u16,
    },
    ColorBalance {
        channel: usize,
        min: u16,
        max: u16,
    },
    EditLut {
        name: String,
        table: Box<[[u8; 3]; 256]>,
    },
    FindMaxima {
        options: FindMaximaOptions,
        output: MaximaOutput,
    },
    EnhanceContrast {
        saturated_pct: f64,
        normalize: bool,
        equalize: bool,
        process_stack: bool,
    },
    Convolve {
        kernel: Vec<f64>,
        kw: usize,
        kh: usize,
        normalize: bool,
        process_stack: bool,
    },
    UnsharpMask {
        sigma: f64,
        weight: f64,
        process_stack: bool,
    },
    TopHat {
        radius: f64,
        light_bg: bool,
        process_stack: bool,
    },
    Kuwahara {
        radius: usize,
        process_stack: bool,
    },
    MeanMinMaxVar {
        kind: RankFilterKind,
        radius: f64,
        process_stack: bool,
    },
    LogDogFilter {
        is_dog: bool,
        sigma1: f64,
        sigma2: f64,
        process_stack: bool,
    },
    BilateralClaheDiffusion {
        kind: EdgeFilterKind,
        param_a: f64,
        param_b: f64,
        param_c: f64,
        process_stack: bool,
    },
    SpecifiedNoise {
        sigma: f64,
        seed: u64,
        process_stack: bool,
    },
    RemoveOutliers {
        nan_only: bool,
        radius: f64,
        threshold: f64,
        bright: bool,
        process_stack: bool,
    },
    SubtractBackground {
        radius: f64,
        light_bg: bool,
        create_bg: bool,
        sliding_paraboloid: bool,
        process_stack: bool,
    },
    MathUnaryValue {
        kind: MathUnaryParamKind,
        value: f64,
        upper: f64,
        process_stack: bool,
    },
    MathMacro {
        expr: String,
        process_stack: bool,
    },
    FftBandpass {
        filter_large: f64,
        filter_small: f64,
        suppress: StripeSuppression,
        autoscale: bool,
        process_stack: bool,
    },
    FdMath {
        idx_a: usize,
        idx_b: usize,
        op: FdMathOp,
    },
    ImageCalculator {
        idx_a: usize,
        idx_b: usize,
        op: CalcOp,
        create_new_window: bool,
        float_result: bool,
    },
    BatchWorkflow {
        mode: BatchMode,
        input_dir: String,
        output_dir: String,
        output_format: BatchOutputFormat,
        macro_code: String,
    },
    Calibrate {
        calibration: IntensityCalibration,
    },
    Distribution {
        column: DistributionColumn,
        bins: usize,
        range: Option<(f64, f64)>,
    },
    SurfacePlot {
        opts: SurfacePlotOptions,
    },
    ScaleBar {
        opts: ScaleBarOptions,
        overlay: bool,
    },
    CalibrationBar {
        location: Anchor,
        min: f64,
        max: f64,
        overlay: bool,
    },
    Grid {
        style: GridStyle,
        area_per_point: f64,
        color: [u8; 3],
        random_offset: bool,
    },
    Colocalization {
        idx_a: usize,
        idx_b: usize,
        use_selection: bool,
    },
    AnimationOptions {
        fps: f64,
        oscillate: bool,
        start_immediately: bool,
    },
    CustomSlotAssign {
        slot: usize,
        name: String,
        code: String,
    },
    ShortcutAdd {
        remove_mode: bool,
        command_id: String,
        shortcut: String,
    },
}

// ============================================================================
// Parsing Helpers
// ============================================================================

/// Parse an odd-dimensioned convolution kernel matrix from newline-delimited rows.
pub fn parse_convolve_kernel(text: &str) -> Result<(Vec<f64>, usize, usize), String> {
    let mut rows: Vec<Vec<f64>> = Vec::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut row = Vec::new();
        for tok in trimmed.split(|c: char| c.is_whitespace() || c == ',') {
            if tok.is_empty() {
                continue;
            }
            let val: f64 = tok
                .parse()
                .map_err(|_| format!("Invalid kernel entry '{tok}'"))?;
            if !val.is_finite() {
                return Err("Kernel values must be finite".into());
            }
            row.push(val);
        }
        if !row.is_empty() {
            rows.push(row);
        }
    }
    let kh = rows.len();
    if kh == 0 {
        return Err("Kernel cannot be empty".into());
    }
    let kw = rows[0].len();
    if kw == 0 || rows.iter().any(|r| r.len() != kw) {
        return Err("All kernel rows must have the same number of columns".into());
    }
    if kw.is_multiple_of(2) || kh.is_multiple_of(2) {
        return Err(format!(
            "Kernel size {kw}x{kh} must be odd in both dimensions"
        ));
    }
    let flat = rows.into_iter().flatten().collect();
    Ok((flat, kw, kh))
}

/// Parse calibration `(x, y)` pairs from newline-delimited text.
pub fn parse_calibration_pairs(text: &str) -> Result<(Vec<f64>, Vec<f64>), String> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed
            .split(|c: char| c.is_whitespace() || c == ',' || c == '\t')
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() != 2 {
            return Err(format!(
                "Line {} must contain 2 numbers (raw calibrated)",
                line_no + 1
            ));
        }
        let x: f64 = parts[0]
            .parse()
            .map_err(|_| format!("Invalid X value '{}' on line {}", parts[0], line_no + 1))?;
        let y: f64 = parts[1]
            .parse()
            .map_err(|_| format!("Invalid Y value '{}' on line {}", parts[1], line_no + 1))?;
        if !x.is_finite() || !y.is_finite() {
            return Err("Calibration values must be finite".into());
        }
        xs.push(x);
        ys.push(y);
    }
    Ok((xs, ys))
}

// ============================================================================
// Label & Widget Helpers
// ============================================================================

fn interp_label(interp: Interpolation) -> &'static str {
    match interp {
        Interpolation::Nearest => "None (Nearest)",
        Interpolation::Bilinear => "Bilinear",
        Interpolation::Bicubic => "Bicubic",
    }
}

fn anchor_label(anchor: Anchor) -> &'static str {
    match anchor {
        Anchor::TopLeft => "Top-Left",
        Anchor::TopCenter => "Top-Center",
        Anchor::TopRight => "Top-Right",
        Anchor::CenterLeft => "Center-Left",
        Anchor::Center => "Center",
        Anchor::CenterRight => "Center-Right",
        Anchor::BottomLeft => "Bottom-Left",
        Anchor::BottomCenter => "Bottom-Center",
        Anchor::BottomRight => "Bottom-Right",
    }
}

fn bin_method_label(method: BinMethod) -> &'static str {
    match method {
        BinMethod::Average => "Average",
        BinMethod::Median => "Median",
        BinMethod::Min => "Min",
        BinMethod::Max => "Max",
        BinMethod::Sum => "Sum",
    }
}

fn hyperstack_order_label(order: HyperstackOrder) -> &'static str {
    match order {
        HyperstackOrder::Xyczt => "xyczt(default)",
        HyperstackOrder::Xyctz => "xyctz",
        HyperstackOrder::Xyzct => "xyzct",
        HyperstackOrder::Xyztc => "xyztc",
        HyperstackOrder::Xytcz => "xytcz",
        HyperstackOrder::Xytzc => "xytzc",
    }
}

fn reslice_label(from: ResliceFrom) -> &'static str {
    match from {
        ResliceFrom::Top => "Top",
        ResliceFrom::Left => "Left",
        ResliceFrom::Bottom => "Bottom",
        ResliceFrom::Right => "Right",
    }
}

fn paste_mode_label(mode: PasteMode) -> &'static str {
    match mode {
        PasteMode::Copy => "Copy",
        PasteMode::Blend => "Blend",
        PasteMode::Difference => "Difference",
        PasteMode::TransparentWhite => "Transparent-white",
        PasteMode::TransparentZero => "Transparent-zero",
        PasteMode::And => "AND",
        PasteMode::Or => "OR",
        PasteMode::Xor => "XOR",
        PasteMode::Add => "Add",
        PasteMode::Subtract => "Subtract",
        PasteMode::Multiply => "Multiply",
        PasteMode::Min => "Min",
        PasteMode::Max => "Max",
    }
}

fn calc_op_label(op: CalcOp) -> &'static str {
    match op {
        CalcOp::Add => "Add",
        CalcOp::Subtract => "Subtract",
        CalcOp::Multiply => "Multiply",
        CalcOp::Divide => "Divide",
        CalcOp::And => "AND",
        CalcOp::Or => "OR",
        CalcOp::Xor => "XOR",
        CalcOp::Min => "Min",
        CalcOp::Max => "Max",
        CalcOp::Average => "Average",
        CalcOp::Difference => "Difference",
        CalcOp::Copy => "Copy",
        CalcOp::TransparentZero => "Transparent-zero",
    }
}

fn cal_func_label(func: CalibrationFunction) -> &'static str {
    match func {
        CalibrationFunction::None => "None",
        CalibrationFunction::StraightLine => "Straight Line",
        CalibrationFunction::Poly2 => "2nd Degree Polynomial",
        CalibrationFunction::Poly3 => "3rd Degree Polynomial",
        CalibrationFunction::Rodbard => "Rodbard (NIH Image)",
        CalibrationFunction::Exponential => "Exponential",
        CalibrationFunction::UncalibratedOd => "Uncalibrated OD",
    }
}

fn dist_col_label(col: DistributionColumn) -> &'static str {
    match col {
        DistributionColumn::Area => "Area",
        DistributionColumn::Mean => "Mean",
        DistributionColumn::Min => "Min",
        DistributionColumn::Max => "Max",
        DistributionColumn::StdDev => "StdDev",
        DistributionColumn::Length => "Length",
        DistributionColumn::Perimeter => "Perimeter",
        DistributionColumn::Circularity => "Circularity",
    }
}

fn grid_style_label(style: GridStyle) -> &'static str {
    match style {
        GridStyle::Lines => "Lines",
        GridStyle::Crosses => "Crosses",
        GridStyle::Points => "Points",
        GridStyle::HorizontalLines => "Horizontal Lines",
    }
}

fn combo_interpolation(ui: &mut egui::Ui, label: &str, interp: &mut Interpolation) {
    egui::ComboBox::from_label(label)
        .selected_text(interp_label(*interp))
        .show_ui(ui, |ui| {
            for v in [
                Interpolation::Nearest,
                Interpolation::Bilinear,
                Interpolation::Bicubic,
            ] {
                ui.selectable_value(interp, v, interp_label(v));
            }
        });
}

fn combo_anchor(ui: &mut egui::Ui, label: &str, anchor: &mut Anchor) {
    egui::ComboBox::from_label(label)
        .selected_text(anchor_label(*anchor))
        .show_ui(ui, |ui| {
            for a in [
                Anchor::TopLeft,
                Anchor::TopCenter,
                Anchor::TopRight,
                Anchor::CenterLeft,
                Anchor::Center,
                Anchor::CenterRight,
                Anchor::BottomLeft,
                Anchor::BottomCenter,
                Anchor::BottomRight,
            ] {
                ui.selectable_value(anchor, a, anchor_label(a));
            }
        });
}

fn combo_pixel_type(ui: &mut egui::Ui, label: &str, kind: &mut PixelType) {
    egui::ComboBox::from_label(label)
        .selected_text(kind.label())
        .show_ui(ui, |ui| {
            for k in [
                PixelType::Gray8,
                PixelType::Gray16,
                PixelType::Gray32,
                PixelType::Rgb8,
                PixelType::Rgb16,
                PixelType::Rgba8,
                PixelType::Rgba16,
            ] {
                ui.selectable_value(kind, k, k.label());
            }
        });
}

fn combo_open_image(
    ui: &mut egui::Ui,
    id_salt: &str,
    label: &str,
    idx: &mut usize,
    open_titles: &[String],
) {
    let selected_text = if open_titles.is_empty() {
        "(No open images)"
    } else {
        let safe_idx = (*idx).min(open_titles.len() - 1);
        *idx = safe_idx;
        open_titles[safe_idx].as_str()
    };
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            for (i, title) in open_titles.iter().enumerate() {
                ui.selectable_value(idx, i, title.as_str());
            }
        });
    ui.label(label);
}

fn rgb_picker_row(ui: &mut egui::Ui, label: &str, rgb: &mut [u8; 3]) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.color_edit_button_srgb(rgb);
    });
}

fn dialog_footer(ui: &mut egui::Ui, ok_label: &str, can_apply: bool) -> (bool, bool) {
    ui.separator();
    ui.horizontal(|ui| {
        let apply = ui.add_enabled(can_apply, Button::new(ok_label)).clicked();
        let cancel = ui.button("Cancel").clicked();
        (apply, cancel)
    })
    .inner
}

// ============================================================================
// Extended Dialog Renderer
// ============================================================================

/// Render any [`ExtendedDialog`] inside `ui` and return [`DialogOutcome`].
pub fn show_extended_dialog(
    ui: &mut egui::Ui,
    dialog: &mut ExtendedDialog,
    open_titles: &[String],
    active_dims: Option<(u32, u32, usize, usize, usize)>,
) -> DialogOutcome {
    let (img_w, img_h, channels, slices, frames) = active_dims.unwrap_or((512, 512, 1, 1, 1));
    let total_planes = (channels.max(1) * slices.max(1) * frames.max(1)).max(1);
    let has_stack = total_planes > 1;
    let mut can_apply = true;
    let mut ok_label = "OK";

    match dialog {
        ExtendedDialog::Scale {
            width,
            height,
            orig_width,
            orig_height,
            constrain_aspect,
            average_when_downsizing,
            interpolation,
            process_stack,
        } => {
            let prev_w = *width;
            let prev_h = *height;
            ui.add(
                egui::DragValue::new(width)
                    .range(1..=32_768)
                    .prefix("Width (pixels) "),
            );
            ui.add(
                egui::DragValue::new(height)
                    .range(1..=32_768)
                    .prefix("Height (pixels) "),
            );
            ui.checkbox(constrain_aspect, "Constrain aspect ratio");
            if *constrain_aspect && *orig_width > 0 && *orig_height > 0 {
                if *width != prev_w {
                    let ratio = f64::from(*orig_height) / f64::from(*orig_width);
                    *height = ((f64::from(*width) * ratio).round() as u32).clamp(1, 32_768);
                } else if *height != prev_h {
                    let ratio = f64::from(*orig_width) / f64::from(*orig_height);
                    *width = ((f64::from(*height) * ratio).round() as u32).clamp(1, 32_768);
                }
            }
            ui.checkbox(average_when_downsizing, "Average when downsizing");
            combo_interpolation(ui, "Interpolation", interpolation);
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::CanvasSize {
            width,
            height,
            anchor,
            zero_fill,
            fill,
        } => {
            ui.add(
                egui::DragValue::new(width)
                    .range(1..=32_768)
                    .prefix("Width (pixels) "),
            );
            ui.add(
                egui::DragValue::new(height)
                    .range(1..=32_768)
                    .prefix("Height (pixels) "),
            );
            combo_anchor(ui, "Position", anchor);
            ui.checkbox(zero_fill, "Zero fill");
            if *zero_fill {
                *fill = 0;
            } else {
                ui.add(egui::DragValue::new(fill).prefix("Fill value "));
            }
        }
        ExtendedDialog::RotateArbitrary {
            angle_deg,
            grid_lines,
            interpolation,
            enlarge,
            fill,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(angle_deg)
                    .range(-360.0..=360.0)
                    .speed(0.5)
                    .prefix("Angle (degrees) "),
            );
            ui.add(
                egui::DragValue::new(grid_lines)
                    .range(0..=64)
                    .prefix("Grid lines "),
            );
            combo_interpolation(ui, "Interpolation", interpolation);
            ui.checkbox(enlarge, "Enlarge image");
            ui.add(egui::DragValue::new(fill).prefix("Fill with "));
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::Translate {
            dx,
            dy,
            interpolation,
            fill,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(dx)
                    .speed(0.5)
                    .prefix("X offset (pixels) "),
            );
            ui.add(
                egui::DragValue::new(dy)
                    .speed(0.5)
                    .prefix("Y offset (pixels) "),
            );
            combo_interpolation(ui, "Interpolation", interpolation);
            ui.add(egui::DragValue::new(fill).prefix("Fill with "));
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::Bin { bx, by, bz, method } => {
            ui.add(egui::DragValue::new(bx).range(1..=64).prefix("X shrink "));
            ui.add(egui::DragValue::new(by).range(1..=64).prefix("Y shrink "));
            ui.add(
                egui::DragValue::new(bz)
                    .range(1..=slices.max(1) as u32)
                    .prefix("Z shrink "),
            );
            egui::ComboBox::from_label("Method")
                .selected_text(bin_method_label(*method))
                .show_ui(ui, |ui| {
                    for m in [
                        BinMethod::Average,
                        BinMethod::Median,
                        BinMethod::Min,
                        BinMethod::Max,
                        BinMethod::Sum,
                    ] {
                        ui.selectable_value(method, m, bin_method_label(m));
                    }
                });
        }
        ExtendedDialog::NewHyperstack {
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
            ui.horizontal(|ui| {
                ui.label("Title");
                ui.text_edit_singleline(title);
            });
            combo_pixel_type(ui, "Type", kind);
            ui.add(
                egui::DragValue::new(width)
                    .range(1..=16_384)
                    .prefix("Width "),
            );
            ui.add(
                egui::DragValue::new(height)
                    .range(1..=16_384)
                    .prefix("Height "),
            );
            ui.add(
                egui::DragValue::new(channels)
                    .range(1..=16)
                    .prefix("Channels (c) "),
            );
            ui.add(
                egui::DragValue::new(slices)
                    .range(1..=2048)
                    .prefix("Slices (z) "),
            );
            ui.add(
                egui::DragValue::new(frames)
                    .range(1..=2048)
                    .prefix("Frames (t) "),
            );
            ui.checkbox(composite, "Display composite");
            ui.checkbox(fill_label, "Label planes");
        }
        ExtendedDialog::StackToHyperstack {
            order,
            channels,
            slices,
            frames,
            total_planes: expected,
            display_composite,
        } => {
            let total = total_planes.max(*expected);
            egui::ComboBox::from_label("Order")
                .selected_text(hyperstack_order_label(*order))
                .show_ui(ui, |ui| {
                    for ord in [
                        HyperstackOrder::Xyczt,
                        HyperstackOrder::Xyctz,
                        HyperstackOrder::Xyzct,
                        HyperstackOrder::Xyztc,
                        HyperstackOrder::Xytcz,
                        HyperstackOrder::Xytzc,
                    ] {
                        ui.selectable_value(order, ord, hyperstack_order_label(ord));
                    }
                });
            ui.add(
                egui::DragValue::new(channels)
                    .range(1..=total)
                    .prefix("Channels (c) "),
            );
            ui.add(
                egui::DragValue::new(slices)
                    .range(1..=total)
                    .prefix("Slices (z) "),
            );
            ui.add(
                egui::DragValue::new(frames)
                    .range(1..=total)
                    .prefix("Frames (t) "),
            );
            ui.checkbox(display_composite, "Display composite");
            let product = channels.saturating_mul(*slices).saturating_mul(*frames);
            if product != total {
                can_apply = false;
                ui.colored_label(
                    Color32::DARK_RED,
                    format!("c * z * t ({product}) must equal stack planes ({total})"),
                );
            }
        }
        ExtendedDialog::ReorderHyperstack {
            c_source,
            z_source,
            t_source,
        } => {
            let axis_name = |ax: usize| match ax {
                0 => "Channels (C)",
                1 => "Slices (Z)",
                _ => "Frames (T)",
            };
            for (label, target) in [
                ("New Channels (C):", &mut *c_source),
                ("New Slices (Z):", &mut *z_source),
                ("New Frames (T):", &mut *t_source),
            ] {
                egui::ComboBox::from_label(label)
                    .selected_text(axis_name(*target))
                    .show_ui(ui, |ui| {
                        for ax in 0..3 {
                            ui.selectable_value(target, ax, axis_name(ax));
                        }
                    });
            }
            let valid = *c_source != *z_source && *c_source != *t_source && *z_source != *t_source;
            if !valid {
                can_apply = false;
                ui.colored_label(
                    Color32::DARK_RED,
                    "Each output axis must map to a distinct input axis.",
                );
            }
        }
        ExtendedDialog::ReduceDim {
            keep_c,
            keep_z,
            keep_t,
            keep_source,
        } => {
            ui.checkbox(keep_c, format!("Channels ({channels})"));
            ui.checkbox(keep_z, format!("Slices ({slices})"));
            ui.checkbox(keep_t, format!("Frames ({frames})"));
            ui.checkbox(keep_source, "Keep source");
        }
        ExtendedDialog::MakeSubstack {
            spec,
            delete_slices,
        } => {
            ui.horizontal(|ui| {
                ui.label("Slices");
                ui.text_edit_singleline(spec);
            });
            ui.label("Examples: 1-5, 8, 10-20-2");
            ui.checkbox(delete_slices, "Delete slices from original stack");
            if spec.trim().is_empty() {
                can_apply = false;
            }
        }
        ExtendedDialog::SliceRemover {
            first,
            last,
            increment,
        } => {
            let max_s = slices.max(frames).max(1);
            ui.add(
                egui::DragValue::new(first)
                    .range(1..=max_s)
                    .prefix("First "),
            );
            ui.add(egui::DragValue::new(last).range(1..=max_s).prefix("Last "));
            ui.add(
                egui::DragValue::new(increment)
                    .range(1..=max_s)
                    .prefix("Increment "),
            );
            if *first > *last {
                can_apply = false;
            }
        }
        ExtendedDialog::Concatenate {
            idx_a,
            idx_b,
            title,
            keep_sources,
        } => {
            can_apply = !open_titles.is_empty();
            ui.horizontal(|ui| {
                combo_open_image(ui, "concat_a", "Image 1", idx_a, open_titles);
            });
            ui.horizontal(|ui| {
                combo_open_image(ui, "concat_b", "Image 2", idx_b, open_titles);
            });
            ui.horizontal(|ui| {
                ui.label("Title");
                ui.text_edit_singleline(title);
            });
            ui.checkbox(keep_sources, "Keep source windows");
        }
        ExtendedDialog::Combine {
            idx_a,
            idx_b,
            horizontal,
        } => {
            can_apply = !open_titles.is_empty();
            ui.horizontal(|ui| {
                combo_open_image(ui, "comb_a", "Stack 1", idx_a, open_titles);
            });
            ui.horizontal(|ui| {
                combo_open_image(ui, "comb_b", "Stack 2", idx_b, open_titles);
            });
            ui.checkbox(horizontal, "Combine horizontally (unchecked = vertically)");
        }
        ExtendedDialog::MakeMontage {
            cols,
            rows,
            scale,
            first,
            last,
            increment,
            border_width,
            label,
        } => {
            ui.add(egui::DragValue::new(cols).range(1..=128).prefix("Columns "));
            ui.add(egui::DragValue::new(rows).range(1..=128).prefix("Rows "));
            ui.add(
                egui::DragValue::new(scale)
                    .range(0.05..=8.0)
                    .speed(0.05)
                    .prefix("Scale factor "),
            );
            ui.add(
                egui::DragValue::new(first)
                    .range(1..=total_planes)
                    .prefix("First slice "),
            );
            ui.add(
                egui::DragValue::new(last)
                    .range(1..=total_planes)
                    .prefix("Last slice "),
            );
            ui.add(
                egui::DragValue::new(increment)
                    .range(1..=total_planes)
                    .prefix("Increment "),
            );
            ui.add(
                egui::DragValue::new(border_width)
                    .range(0..=64)
                    .prefix("Border width "),
            );
            ui.checkbox(label, "Label slices");
            if *first > *last {
                can_apply = false;
            }
        }
        ExtendedDialog::Reslice {
            from,
            output_spacing,
            avoid_interpolation,
        } => {
            egui::ComboBox::from_label("Start at")
                .selected_text(reslice_label(*from))
                .show_ui(ui, |ui| {
                    for dir in [
                        ResliceFrom::Top,
                        ResliceFrom::Left,
                        ResliceFrom::Bottom,
                        ResliceFrom::Right,
                    ] {
                        ui.selectable_value(from, dir, reslice_label(dir));
                    }
                });
            ui.add(
                egui::DragValue::new(output_spacing)
                    .range(0.01..=1000.0)
                    .speed(0.1)
                    .prefix("Output spacing "),
            );
            ui.checkbox(avoid_interpolation, "Avoid interpolation (use 1px)");
        }
        ExtendedDialog::Project3D {
            axis_y,
            frames: n_frames,
            start_deg,
            step_deg,
        } => {
            ui.horizontal(|ui| {
                ui.label("Rotation axis:");
                ui.radio_value(axis_y, true, "Y-axis");
                ui.radio_value(axis_y, false, "X-axis");
            });
            ui.add(
                egui::DragValue::new(n_frames)
                    .range(1..=360)
                    .prefix("Frames "),
            );
            ui.add(
                egui::DragValue::new(start_deg)
                    .speed(1.0)
                    .prefix("Initial angle "),
            );
            ui.add(
                egui::DragValue::new(step_deg)
                    .speed(1.0)
                    .prefix("Rotation angle increment "),
            );
        }
        ExtendedDialog::DepthColorCode {
            lut,
            start_slice,
            end_slice,
            over_frames,
            create_bar,
        } => {
            let max_n = if *over_frames {
                frames.max(slices).max(1)
            } else {
                slices.max(1)
            };
            egui::ComboBox::from_label("LUT")
                .selected_text(lut.label())
                .show_ui(ui, |ui| {
                    for &item in LutId::ALL {
                        ui.selectable_value(lut, item, item.label());
                    }
                });
            ui.add(
                egui::DragValue::new(start_slice)
                    .range(1..=max_n)
                    .prefix("Start "),
            );
            ui.add(
                egui::DragValue::new(end_slice)
                    .range(1..=max_n)
                    .prefix("End "),
            );
            ui.checkbox(over_frames, "Color-code time frames (T)");
            ui.checkbox(create_bar, "Create color scale bar");
            if *start_slice > *end_slice {
                can_apply = false;
            }
        }
        ExtendedDialog::ImportRaw {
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
            if let Some(p) = path {
                ui.label(format!("File: {}", p.display()));
            }
            combo_pixel_type(ui, "Image type", pixel_type);
            ui.add(
                egui::DragValue::new(width)
                    .range(1..=32_768)
                    .prefix("Width "),
            );
            ui.add(
                egui::DragValue::new(height)
                    .range(1..=32_768)
                    .prefix("Height "),
            );
            ui.add(
                egui::DragValue::new(offset)
                    .range(0..=1_000_000_000)
                    .prefix("Offset to first image (bytes) "),
            );
            ui.add(
                egui::DragValue::new(count)
                    .range(1..=16_384)
                    .prefix("Number of images "),
            );
            ui.add(
                egui::DragValue::new(gap)
                    .range(0..=100_000_000)
                    .prefix("Gap between images "),
            );
            ui.checkbox(little_endian, "Little-endian byte order");
            ui.checkbox(signed_16, "Signed 16-bit (XOR 0x8000)");
        }
        ExtendedDialog::SaveJpeg { quality } => {
            ui.add(egui::Slider::new(quality, 1..=100).text("JPEG quality"));
            ok_label = "Save...";
        }
        ExtendedDialog::Rename { title } => {
            ui.horizontal(|ui| {
                ui.label("Title:");
                ui.text_edit_singleline(title);
            });
            if title.trim().is_empty() {
                can_apply = false;
            }
        }
        ExtendedDialog::AddSlice {
            after_current,
            fill,
        } => {
            ui.checkbox(after_current, "Insert after current slice");
            ui.add(egui::DragValue::new(fill).prefix("Fill value "));
        }
        ExtendedDialog::SetSlice {
            channel,
            slice,
            frame,
        } => {
            ui.add(
                egui::DragValue::new(channel)
                    .range(1..=channels.max(1))
                    .prefix("Channel "),
            );
            ui.add(
                egui::DragValue::new(slice)
                    .range(1..=slices.max(1))
                    .prefix("Slice "),
            );
            ui.add(
                egui::DragValue::new(frame)
                    .range(1..=frames.max(1))
                    .prefix("Frame "),
            );
        }
        ExtendedDialog::SpecifyRoi {
            width,
            height,
            x,
            y,
            oval,
            centered,
        } => {
            ui.add(
                egui::DragValue::new(width)
                    .range(1..=img_w.max(1))
                    .prefix("Width "),
            );
            ui.add(
                egui::DragValue::new(height)
                    .range(1..=img_h.max(1))
                    .prefix("Height "),
            );
            ui.add(
                egui::DragValue::new(x)
                    .range(0..=img_w.saturating_sub(1))
                    .prefix("X coordinate "),
            );
            ui.add(
                egui::DragValue::new(y)
                    .range(0..=img_h.saturating_sub(1))
                    .prefix("Y coordinate "),
            );
            ui.checkbox(oval, "Oval");
            ui.checkbox(centered, "Centered");
        }
        ExtendedDialog::EnlargeRoi { pixels } => {
            ui.add(
                egui::DragValue::new(pixels)
                    .range(-1000..=1000)
                    .prefix("Enlarge by (pixels, negative shrinks) "),
            );
        }
        ExtendedDialog::MakeBand { thickness } => {
            ui.add(
                egui::DragValue::new(thickness)
                    .range(1..=1000)
                    .prefix("Band size (pixels) "),
            );
        }
        ExtendedDialog::RotateRoi { angle_deg } => {
            ui.add(
                egui::DragValue::new(angle_deg)
                    .range(-360.0..=360.0)
                    .speed(0.5)
                    .prefix("Angle (degrees) "),
            );
        }
        ExtendedDialog::ScaleRoi { sx, sy, centered } => {
            ui.add(
                egui::DragValue::new(sx)
                    .range(0.05..=20.0)
                    .speed(0.05)
                    .prefix("X scale factor "),
            );
            ui.add(
                egui::DragValue::new(sy)
                    .range(0.05..=20.0)
                    .speed(0.05)
                    .prefix("Y scale factor "),
            );
            ui.checkbox(centered, "Centered");
        }
        ExtendedDialog::OverlayAddSelection {
            stroke,
            width,
            fill_enabled,
            fill_rgba,
            label,
        } => {
            rgb_picker_row(ui, "Stroke color:", stroke);
            ui.add(
                egui::DragValue::new(width)
                    .range(1..=32)
                    .prefix("Line width "),
            );
            ui.checkbox(fill_enabled, "Fill selection");
            if *fill_enabled {
                let mut fill_rgb = [fill_rgba[0], fill_rgba[1], fill_rgba[2]];
                rgb_picker_row(ui, "Fill color:", &mut fill_rgb);
                fill_rgba[0] = fill_rgb[0];
                fill_rgba[1] = fill_rgb[1];
                fill_rgba[2] = fill_rgb[2];
                ui.add(egui::Slider::new(&mut fill_rgba[3], 0..=255).text("Fill alpha"));
            }
            ui.horizontal(|ui| {
                ui.label("Label:");
                ui.text_edit_singleline(label);
            });
        }
        ExtendedDialog::OverlayLabels {
            show_labels,
            color,
            font_scale,
        } => {
            ui.checkbox(show_labels, "Show labels");
            rgb_picker_row(ui, "Label color:", color);
            ui.add(
                egui::DragValue::new(font_scale)
                    .range(1..=8)
                    .prefix("Font scale "),
            );
        }
        ExtendedDialog::PasteControl { mode } => {
            egui::ComboBox::from_label("Transfer mode")
                .selected_text(paste_mode_label(*mode))
                .show_ui(ui, |ui| {
                    for m in [
                        PasteMode::Copy,
                        PasteMode::Blend,
                        PasteMode::Difference,
                        PasteMode::TransparentWhite,
                        PasteMode::TransparentZero,
                        PasteMode::And,
                        PasteMode::Or,
                        PasteMode::Xor,
                        PasteMode::Add,
                        PasteMode::Subtract,
                        PasteMode::Multiply,
                        PasteMode::Min,
                        PasteMode::Max,
                    ] {
                        ui.selectable_value(mode, m, paste_mode_label(m));
                    }
                });
        }
        ExtendedDialog::PageSetup { setup } => {
            ui.checkbox(&mut setup.scale_to_fit, "Scale to fit page");
            ui.checkbox(&mut setup.draw_border, "Draw border");
            ui.checkbox(&mut setup.center_on_page, "Center on page");
            ui.checkbox(&mut setup.landscape, "Landscape orientation");
        }
        ExtendedDialog::PrintDialog {
            setup,
            title,
            copy_summary,
        } => {
            ui.label(format!("Document: {title}"));
            ui.checkbox(&mut setup.scale_to_fit, "Scale to fit page");
            ui.checkbox(&mut setup.draw_border, "Draw border");
            ui.checkbox(&mut setup.center_on_page, "Center on page");
            ui.checkbox(&mut setup.landscape, "Landscape orientation");
            ui.checkbox(copy_summary, "Copy print summary to clipboard");
            ok_label = "Print";
        }
        ExtendedDialog::OptionsDialog {
            tab,
            options,
            fft_display_spectrum,
            fft_display_raw_power,
        } => {
            show_options_tab(
                ui,
                *tab,
                options,
                fft_display_spectrum,
                fft_display_raw_power,
            );
        }
        ExtendedDialog::ColorThreshold {
            space,
            c1_min,
            c1_max,
            c2_min,
            c2_max,
            c3_min,
            c3_max,
        } => {
            ui.horizontal(|ui| {
                ui.label("Color space:");
                ui.radio_value(space, ColorThresholdSpace::Hsb, "HSB");
                ui.radio_value(space, ColorThresholdSpace::Rgb, "RGB");
            });
            let (l1, l2, l3) = match space {
                ColorThresholdSpace::Hsb => ("Hue", "Saturation", "Brightness"),
                ColorThresholdSpace::Rgb => ("Red", "Green", "Blue"),
            };
            ui.label(l1);
            ui.horizontal(|ui| {
                ui.add(egui::Slider::new(c1_min, 0.0..=255.0).text("Min"));
                ui.add(egui::Slider::new(c1_max, 0.0..=255.0).text("Max"));
            });
            ui.label(l2);
            ui.horizontal(|ui| {
                ui.add(egui::Slider::new(c2_min, 0.0..=255.0).text("Min"));
                ui.add(egui::Slider::new(c2_max, 0.0..=255.0).text("Max"));
            });
            ui.label(l3);
            ui.horizontal(|ui| {
                ui.add(egui::Slider::new(c3_min, 0.0..=255.0).text("Min"));
                ui.add(egui::Slider::new(c3_max, 0.0..=255.0).text("Max"));
            });
            ok_label = "Select";
        }
        ExtendedDialog::WindowLevel {
            window,
            level,
            max_limit,
        } => {
            let max_f = f64::from((*max_limit).max(1));
            ui.add(egui::Slider::new(level, 0.0..=max_f).text("Level"));
            ui.add(egui::Slider::new(window, 1.0..=max_f).text("Window"));
        }
        ExtendedDialog::ColorBalance {
            channel,
            min,
            max,
            max_limit,
        } => {
            ui.horizontal(|ui| {
                ui.label("Channel:");
                for (idx, name) in [(0, "Red"), (1, "Green"), (2, "Blue"), (3, "All")] {
                    ui.selectable_value(channel, idx, name);
                }
            });
            let cap = (*max_limit).max(1);
            ui.add(egui::Slider::new(min, 0..=cap.saturating_sub(1)).text("Minimum"));
            ui.add(egui::Slider::new(max, (*min).saturating_add(1)..=cap).text("Maximum"));
        }
        ExtendedDialog::EditLut {
            name,
            table,
            selected_idx,
            invert,
        } => {
            ui.horizontal(|ui| {
                ui.label("LUT name:");
                ui.text_edit_singleline(name);
            });
            let (bar_rect, bar_resp) = ui.allocate_exact_size(
                vec2(ui.available_width(), 24.0),
                egui::Sense::click_and_drag(),
            );
            let painter = ui.painter();
            for i in 0..256usize {
                let x0 = bar_rect.left() + bar_rect.width() * (i as f32 / 256.0);
                let x1 = bar_rect.left() + bar_rect.width() * ((i + 1) as f32 / 256.0);
                let [r, g, b] = table[i];
                painter.rect_filled(
                    egui::Rect::from_min_max(pos2(x0, bar_rect.top()), pos2(x1, bar_rect.bottom())),
                    0.0,
                    Color32::from_rgb(r, g, b),
                );
            }
            let sel_x = bar_rect.left() + bar_rect.width() * (*selected_idx as f32 / 255.0);
            painter.line_segment(
                [pos2(sel_x, bar_rect.top()), pos2(sel_x, bar_rect.bottom())],
                Stroke::new(2.0, Color32::WHITE),
            );
            if let Some(pos) = bar_resp.interact_pointer_pos()
                && (bar_resp.clicked() || bar_resp.dragged())
            {
                let t = ((pos.x - bar_rect.left()) / bar_rect.width().max(1.0)).clamp(0.0, 1.0);
                *selected_idx = (t * 255.0).round() as usize;
            }
            ui.add(egui::Slider::new(selected_idx, 0..=255).text("Entry index"));
            let entry = &mut table[*selected_idx];
            ui.add(egui::Slider::new(&mut entry[0], 0..=255).text("Red"));
            ui.add(egui::Slider::new(&mut entry[1], 0..=255).text("Green"));
            ui.add(egui::Slider::new(&mut entry[2], 0..=255).text("Blue"));
            if ui.checkbox(invert, "Invert table").changed() {
                table.reverse();
            }
        }
        ExtendedDialog::FindMaxima {
            prominence,
            strict,
            exclude_edges,
            light_background,
            output,
        } => {
            ui.add(
                egui::DragValue::new(prominence)
                    .range(0.0..=1e9)
                    .speed(0.5)
                    .prefix("Prominence > "),
            );
            ui.checkbox(strict, "Strict");
            ui.checkbox(exclude_edges, "Exclude edge maxima");
            ui.checkbox(light_background, "Light background");
            let out_label = |o: MaximaOutput| match o {
                MaximaOutput::PointSelection => "Point Selection",
                MaximaOutput::SinglePoints => "Single Points",
                MaximaOutput::MaximaWithinTolerance => "Maxima Within Tolerance",
                MaximaOutput::Count => "Count",
                MaximaOutput::List => "List",
            };
            egui::ComboBox::from_label("Output type")
                .selected_text(out_label(*output))
                .show_ui(ui, |ui| {
                    for o in [
                        MaximaOutput::PointSelection,
                        MaximaOutput::SinglePoints,
                        MaximaOutput::MaximaWithinTolerance,
                        MaximaOutput::Count,
                        MaximaOutput::List,
                    ] {
                        ui.selectable_value(output, o, out_label(o));
                    }
                });
        }
        ExtendedDialog::EnhanceContrast {
            saturated_pct,
            normalize,
            equalize,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(saturated_pct)
                    .range(0.0..=99.9)
                    .speed(0.05)
                    .prefix("Saturated pixels (%) "),
            );
            ui.checkbox(normalize, "Normalize");
            ui.checkbox(equalize, "Equalize histogram");
            if has_stack {
                ui.checkbox(process_stack, "Process all slices");
            }
        }
        ExtendedDialog::Convolve {
            kernel_text,
            normalize,
            process_stack,
            error,
        } => {
            ui.horizontal(|ui| {
                ui.label("Presets:");
                if ui.button("Sharpen").clicked() {
                    *kernel_text = "-1 -1 -1\n-1 9 -1\n-1 -1 -1".into();
                }
                if ui.button("Laplacian").clicked() {
                    *kernel_text = "0 1 0\n1 -4 1\n0 1 0".into();
                }
                if ui.button("Emboss").clicked() {
                    *kernel_text = "-2 -1 0\n-1 1 1\n0 1 2".into();
                }
            });
            ui.add(
                egui::TextEdit::multiline(kernel_text)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(normalize, "Normalize kernel");
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
            match parse_convolve_kernel(kernel_text) {
                Ok((_, kw, kh)) => {
                    *error = None;
                    ui.label(format!("Valid {kw}×{kh} kernel"));
                }
                Err(msg) => {
                    *error = Some(msg.clone());
                    can_apply = false;
                    ui.colored_label(Color32::DARK_RED, msg);
                }
            }
        }
        ExtendedDialog::UnsharpMask {
            sigma,
            weight,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(sigma)
                    .range(0.1..=50.0)
                    .speed(0.1)
                    .prefix("Radius (Sigma) "),
            );
            ui.add(
                egui::DragValue::new(weight)
                    .range(0.1..=0.9)
                    .speed(0.05)
                    .prefix("Mask weight (0.1-0.9) "),
            );
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::TopHat {
            radius,
            light_bg,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(radius)
                    .range(0.5..=100.0)
                    .speed(0.5)
                    .prefix("Radius "),
            );
            ui.checkbox(light_bg, "Light background");
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::Kuwahara {
            radius,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(radius)
                    .range(1..=32)
                    .prefix("Sampling window radius "),
            );
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::MeanMinMaxVar {
            radius,
            process_stack,
            ..
        } => {
            ui.add(
                egui::DragValue::new(radius)
                    .range(0.5..=100.0)
                    .speed(0.5)
                    .prefix("Radius (pixels) "),
            );
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::LogDogFilter {
            is_dog,
            sigma1,
            sigma2,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(sigma1)
                    .range(0.1..=50.0)
                    .speed(0.1)
                    .prefix(if *is_dog { "Sigma 1 " } else { "Sigma " }),
            );
            if *is_dog {
                ui.add(
                    egui::DragValue::new(sigma2)
                        .range(0.1..=50.0)
                        .speed(0.1)
                        .prefix("Sigma 2 "),
                );
            }
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::BilateralClaheDiffusion {
            kind,
            param_a,
            param_b,
            param_c,
            process_stack,
        } => {
            match kind {
                EdgeFilterKind::Bilateral => {
                    ui.add(
                        egui::DragValue::new(param_a)
                            .range(0.1..=32.0)
                            .speed(0.1)
                            .prefix("Spatial radius (sigma) "),
                    );
                    ui.add(
                        egui::DragValue::new(param_b)
                            .range(0.1..=10000.0)
                            .speed(0.5)
                            .prefix("Range sigma "),
                    );
                }
                EdgeFilterKind::Clahe => {
                    ui.add(
                        egui::DragValue::new(param_a)
                            .range(8.0..=1024.0)
                            .speed(1.0)
                            .prefix("Block size "),
                    );
                    ui.add(
                        egui::DragValue::new(param_b)
                            .range(8.0..=4096.0)
                            .speed(4.0)
                            .prefix("Histogram bins "),
                    );
                    ui.add(
                        egui::DragValue::new(param_c)
                            .range(1.0..=20.0)
                            .speed(0.1)
                            .prefix("Maximum slope "),
                    );
                }
                EdgeFilterKind::AnisotropicDiffusion => {
                    ui.add(
                        egui::DragValue::new(param_a)
                            .range(1.0..=200.0)
                            .speed(1.0)
                            .prefix("Iterations "),
                    );
                    ui.add(
                        egui::DragValue::new(param_b)
                            .range(0.1..=1000.0)
                            .speed(0.5)
                            .prefix("Kappa "),
                    );
                    ui.add(
                        egui::DragValue::new(param_c)
                            .range(0.01..=0.25)
                            .speed(0.01)
                            .prefix("Lambda (<= 0.25) "),
                    );
                }
            }
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::SpecifiedNoise {
            sigma,
            seed,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(sigma)
                    .range(0.0..=1000.0)
                    .speed(0.5)
                    .prefix("Standard deviation "),
            );
            ui.add(egui::DragValue::new(seed).prefix("Seed "));
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::RemoveOutliers {
            nan_only,
            radius,
            threshold,
            bright,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(radius)
                    .range(0.5..=64.0)
                    .speed(0.5)
                    .prefix("Radius "),
            );
            if !*nan_only {
                ui.add(
                    egui::DragValue::new(threshold)
                        .range(0.0..=65535.0)
                        .speed(1.0)
                        .prefix("Threshold "),
                );
                ui.horizontal(|ui| {
                    ui.label("Which outliers:");
                    ui.radio_value(bright, true, "Bright");
                    ui.radio_value(bright, false, "Dark");
                });
            }
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::SubtractBackground {
            radius,
            light_bg,
            create_bg,
            sliding_paraboloid,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(radius)
                    .range(0.5..=500.0)
                    .speed(1.0)
                    .prefix("Rolling ball radius "),
            );
            ui.checkbox(light_bg, "Light background");
            ui.checkbox(create_bg, "Create background (don't subtract)");
            ui.checkbox(sliding_paraboloid, "Sliding paraboloid");
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::MathUnaryValue {
            kind,
            value,
            upper,
            process_stack,
        } => {
            match kind {
                MathUnaryParamKind::Gamma => {
                    ui.add(
                        egui::DragValue::new(value)
                            .range(0.05..=5.0)
                            .speed(0.05)
                            .prefix("Gamma "),
                    );
                }
                MathUnaryParamKind::NanBackground => {
                    ui.add(egui::DragValue::new(value).prefix("Min threshold "));
                    ui.add(egui::DragValue::new(upper).prefix("Max threshold "));
                    if *value > *upper {
                        can_apply = false;
                    }
                }
                _ => {
                    ui.add(egui::DragValue::new(value).speed(1.0).prefix("Value "));
                }
            }
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::MathMacro {
            expr,
            process_stack,
        } => {
            ui.label("Expression (variables: v, x, y, w, h, z, d, a):");
            ui.text_edit_singleline(expr);
            if expr.trim().is_empty() {
                can_apply = false;
            }
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::FftBandpass {
            filter_large,
            filter_small,
            suppress,
            autoscale,
            process_stack,
        } => {
            ui.add(
                egui::DragValue::new(filter_large)
                    .range(0.0..=10_000.0)
                    .speed(1.0)
                    .prefix("Filter large structures down to (px) "),
            );
            ui.add(
                egui::DragValue::new(filter_small)
                    .range(0.0..=10_000.0)
                    .speed(0.5)
                    .prefix("Filter small structures up to (px) "),
            );
            let sup_label = |s: StripeSuppression| match s {
                StripeSuppression::None => "None",
                StripeSuppression::Horizontal => "Horizontal",
                StripeSuppression::Vertical => "Vertical",
            };
            egui::ComboBox::from_label("Suppress stripes")
                .selected_text(sup_label(*suppress))
                .show_ui(ui, |ui| {
                    for s in [
                        StripeSuppression::None,
                        StripeSuppression::Horizontal,
                        StripeSuppression::Vertical,
                    ] {
                        ui.selectable_value(suppress, s, sup_label(s));
                    }
                });
            ui.checkbox(autoscale, "Autoscale after filtering");
            if has_stack {
                ui.checkbox(process_stack, "Process entire stack");
            }
        }
        ExtendedDialog::FdMath { idx_a, idx_b, op } => {
            can_apply = !open_titles.is_empty();
            ui.horizontal(|ui| {
                combo_open_image(ui, "fd_a", "Image 1", idx_a, open_titles);
            });
            ui.horizontal(|ui| {
                combo_open_image(ui, "fd_b", "Image 2", idx_b, open_titles);
            });
            let op_label = |o: FdMathOp| match o {
                FdMathOp::Correlate => "Correlate",
                FdMathOp::Convolve => "Convolve",
                FdMathOp::Deconvolve => "Deconvolve",
            };
            egui::ComboBox::from_label("Operation")
                .selected_text(op_label(*op))
                .show_ui(ui, |ui| {
                    for item in [
                        FdMathOp::Correlate,
                        FdMathOp::Convolve,
                        FdMathOp::Deconvolve,
                    ] {
                        ui.selectable_value(op, item, op_label(item));
                    }
                });
        }
        ExtendedDialog::ImageCalculator {
            idx_a,
            idx_b,
            op,
            create_new_window,
            float_result,
        } => {
            can_apply = !open_titles.is_empty();
            ui.horizontal(|ui| {
                combo_open_image(ui, "calc_a", "Image 1", idx_a, open_titles);
            });
            egui::ComboBox::from_label("Operation")
                .selected_text(calc_op_label(*op))
                .show_ui(ui, |ui| {
                    for item in [
                        CalcOp::Add,
                        CalcOp::Subtract,
                        CalcOp::Multiply,
                        CalcOp::Divide,
                        CalcOp::And,
                        CalcOp::Or,
                        CalcOp::Xor,
                        CalcOp::Min,
                        CalcOp::Max,
                        CalcOp::Average,
                        CalcOp::Difference,
                        CalcOp::Copy,
                        CalcOp::TransparentZero,
                    ] {
                        ui.selectable_value(op, item, calc_op_label(item));
                    }
                });
            ui.horizontal(|ui| {
                combo_open_image(ui, "calc_b", "Image 2", idx_b, open_titles);
            });
            ui.checkbox(create_new_window, "Create new window");
            ui.checkbox(float_result, "32-bit (float) result");
        }
        ExtendedDialog::BatchWorkflow {
            mode,
            input_dir,
            output_dir,
            output_format,
            macro_code,
        } => {
            ui.horizontal(|ui| {
                ui.label("Input folder:");
                ui.text_edit_singleline(input_dir);
            });
            if *mode != BatchMode::Measure {
                ui.horizontal(|ui| {
                    ui.label("Output folder:");
                    ui.text_edit_singleline(output_dir);
                });
            }
            if *mode == BatchMode::Convert {
                let fmt_label = |f: BatchOutputFormat| match f {
                    BatchOutputFormat::Tiff => "TIFF",
                    BatchOutputFormat::Png => "PNG",
                    BatchOutputFormat::Jpeg => "JPEG",
                    BatchOutputFormat::Bmp => "BMP",
                    BatchOutputFormat::Gif => "GIF",
                };
                egui::ComboBox::from_label("Output format")
                    .selected_text(fmt_label(*output_format))
                    .show_ui(ui, |ui| {
                        for f in [
                            BatchOutputFormat::Tiff,
                            BatchOutputFormat::Png,
                            BatchOutputFormat::Jpeg,
                            BatchOutputFormat::Bmp,
                            BatchOutputFormat::Gif,
                        ] {
                            ui.selectable_value(output_format, f, fmt_label(f));
                        }
                    });
            }
            if *mode == BatchMode::Macro {
                ui.label("Macro code:");
                ui.add(
                    egui::TextEdit::multiline(macro_code)
                        .code_editor()
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
            }
            if input_dir.trim().is_empty() {
                can_apply = false;
            }
        }
        ExtendedDialog::Calibrate {
            function,
            unit,
            table_text,
            error,
        } => {
            egui::ComboBox::from_label("Function")
                .selected_text(cal_func_label(*function))
                .show_ui(ui, |ui| {
                    for f in [
                        CalibrationFunction::None,
                        CalibrationFunction::StraightLine,
                        CalibrationFunction::Poly2,
                        CalibrationFunction::Poly3,
                        CalibrationFunction::Rodbard,
                        CalibrationFunction::Exponential,
                        CalibrationFunction::UncalibratedOd,
                    ] {
                        ui.selectable_value(function, f, cal_func_label(f));
                    }
                });
            ui.horizontal(|ui| {
                ui.label("Unit:");
                ui.text_edit_singleline(unit);
            });
            ui.label("Pairs (raw calibrated, one per line):");
            ui.add(
                egui::TextEdit::multiline(table_text)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if !matches!(
                function,
                CalibrationFunction::None | CalibrationFunction::UncalibratedOd
            ) {
                match parse_calibration_pairs(table_text) {
                    Ok((xs, ys)) => {
                        let mut cal = IntensityCalibration {
                            function: *function,
                            unit: unit.clone(),
                            coeffs: Vec::new(),
                            known_x: xs,
                            known_y: ys,
                        };
                        match cal.fit() {
                            Ok(()) => {
                                *error = None;
                                ui.label(format!("Fitted {} coefficients", cal.coeffs.len()));
                            }
                            Err(_) => {
                                let msg =
                                    "Insufficient or ill-conditioned calibration pairs".to_owned();
                                *error = Some(msg.clone());
                                can_apply = false;
                                ui.colored_label(Color32::DARK_RED, msg);
                            }
                        }
                    }
                    Err(msg) => {
                        *error = Some(msg.clone());
                        can_apply = false;
                        ui.colored_label(Color32::DARK_RED, msg);
                    }
                }
            } else {
                *error = None;
            }
        }
        ExtendedDialog::Distribution {
            column,
            bins,
            use_range,
            min,
            max,
        } => {
            egui::ComboBox::from_label("Parameter")
                .selected_text(dist_col_label(*column))
                .show_ui(ui, |ui| {
                    for c in [
                        DistributionColumn::Area,
                        DistributionColumn::Mean,
                        DistributionColumn::Min,
                        DistributionColumn::Max,
                        DistributionColumn::StdDev,
                        DistributionColumn::Length,
                        DistributionColumn::Perimeter,
                        DistributionColumn::Circularity,
                    ] {
                        ui.selectable_value(column, c, dist_col_label(c));
                    }
                });
            ui.add(
                egui::DragValue::new(bins)
                    .range(2..=2048)
                    .prefix("Number of bins "),
            );
            ui.checkbox(use_range, "Specify range");
            if *use_range {
                ui.add(egui::DragValue::new(min).prefix("Range min "));
                ui.add(egui::DragValue::new(max).prefix("Range max "));
                if *min >= *max {
                    can_apply = false;
                }
            }
        }
        ExtendedDialog::SurfacePlot { opts } => {
            ui.add(
                egui::DragValue::new(&mut opts.polygon_multiplier)
                    .range(0.25..=3.0)
                    .speed(0.05)
                    .prefix("Polygon multiplier "),
            );
            ui.checkbox(&mut opts.wireframe, "Draw wireframe");
            ui.checkbox(&mut opts.shade, "Shade");
            ui.checkbox(&mut opts.draw_axis, "Draw axis");
            ui.checkbox(&mut opts.invert_z, "Invert Z");
            ui.checkbox(&mut opts.black_bg, "Black background");
            ui.checkbox(&mut opts.smooth, "Smooth");
        }
        ExtendedDialog::ScaleBar { opts, overlay } => {
            ui.add(
                egui::DragValue::new(&mut opts.width_units)
                    .range(0.01..=1e6)
                    .speed(1.0)
                    .prefix("Width (units) "),
            );
            ui.add(
                egui::DragValue::new(&mut opts.height_px)
                    .range(1..=64)
                    .prefix("Height (pixels) "),
            );
            ui.add(
                egui::DragValue::new(&mut opts.font_scale)
                    .range(1..=8)
                    .prefix("Font scale "),
            );
            rgb_picker_row(ui, "Bar color:", &mut opts.color);
            let mut has_bg = opts.bg_color.is_some();
            if ui.checkbox(&mut has_bg, "Draw background box").changed() {
                opts.bg_color = has_bg.then_some([0, 0, 0]);
            }
            if let Some(bg) = &mut opts.bg_color {
                rgb_picker_row(ui, "Background color:", bg);
            }
            combo_anchor(ui, "Location", &mut opts.location);
            ui.checkbox(&mut opts.hide_text, "Hide text");
            ui.checkbox(overlay, "Overlay (non-destructive)");
        }
        ExtendedDialog::CalibrationBar {
            location,
            min,
            max,
            overlay,
        } => {
            combo_anchor(ui, "Location", location);
            ui.add(egui::DragValue::new(min).prefix("Min label "));
            ui.add(egui::DragValue::new(max).prefix("Max label "));
            ui.checkbox(overlay, "Overlay (non-destructive)");
        }
        ExtendedDialog::Grid {
            style,
            area_per_point,
            color,
            random_offset,
        } => {
            egui::ComboBox::from_label("Grid type")
                .selected_text(grid_style_label(*style))
                .show_ui(ui, |ui| {
                    for s in [
                        GridStyle::Lines,
                        GridStyle::Crosses,
                        GridStyle::Points,
                        GridStyle::HorizontalLines,
                    ] {
                        ui.selectable_value(style, s, grid_style_label(s));
                    }
                });
            ui.add(
                egui::DragValue::new(area_per_point)
                    .range(16.0..=1e7)
                    .speed(10.0)
                    .prefix("Area per point "),
            );
            rgb_picker_row(ui, "Color:", color);
            ui.checkbox(random_offset, "Random offset");
        }
        ExtendedDialog::Colocalization {
            idx_a,
            idx_b,
            use_selection,
        } => {
            can_apply = !open_titles.is_empty();
            ui.horizontal(|ui| {
                combo_open_image(ui, "coloc_a", "Channel 1", idx_a, open_titles);
            });
            ui.horizontal(|ui| {
                combo_open_image(ui, "coloc_b", "Channel 2", idx_b, open_titles);
            });
            ui.checkbox(use_selection, "Restrict to active ROI selection");
        }
        ExtendedDialog::AnimationOptions {
            fps,
            oscillate,
            start_immediately,
        } => {
            ui.add(
                egui::DragValue::new(fps)
                    .range(0.1..=120.0)
                    .speed(0.5)
                    .prefix("Speed (0.1-120 fps) "),
            );
            ui.checkbox(oscillate, "Oscillate (loop back & forth)");
            ui.checkbox(start_immediately, "Start animation");
        }
        ExtendedDialog::CustomSlotAssign { slot, name, code } => {
            ui.label(format!("Toolbar Slot {}", *slot + 1));
            ui.horizontal(|ui| {
                ui.label("Tool label:");
                ui.text_edit_singleline(name);
            });
            ui.label("Macro code:");
            ui.add(
                egui::TextEdit::multiline(code)
                    .code_editor()
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
        }
        ExtendedDialog::ShortcutAdd {
            remove_mode,
            command_id,
            shortcut,
        } => {
            let selected_name = COMMAND_REGISTRY
                .iter()
                .find(|c| c.id == command_id.as_str())
                .map_or(command_id.as_str(), |c| c.name);
            egui::ComboBox::from_label("Command")
                .selected_text(selected_name)
                .show_ui(ui, |ui| {
                    for spec in COMMAND_REGISTRY {
                        ui.selectable_value(command_id, spec.id.to_owned(), spec.name);
                    }
                });
            if !*remove_mode {
                ui.horizontal(|ui| {
                    ui.label("Shortcut:");
                    ui.text_edit_singleline(shortcut);
                });
                if shortcut.trim().is_empty() {
                    can_apply = false;
                }
            }
        }
    }

    let (apply, cancel) = dialog_footer(ui, ok_label, can_apply);
    if cancel {
        return DialogOutcome::Close;
    }
    if apply
        && can_apply
        && let Some(applied) = build_apply_payload(dialog)
    {
        return DialogOutcome::Apply(applied);
    }
    DialogOutcome::None
}

fn show_options_tab(
    ui: &mut egui::Ui,
    tab: OptionsTab,
    options: &mut DesktopOptions,
    fft_display_spectrum: &mut bool,
    fft_display_raw_power: &mut bool,
) {
    match tab {
        OptionsTab::LineWidth => {
            ui.add(egui::Slider::new(&mut options.line_width, 1..=32).text("Line width (pixels)"));
        }
        OptionsTab::Colors => {
            rgb_picker_row(ui, "Foreground:", &mut options.fg_color);
            rgb_picker_row(ui, "Background:", &mut options.bg_color);
            rgb_picker_row(ui, "Selection:", &mut options.selection_color);
        }
        OptionsTab::PointTool => {
            ui.checkbox(&mut options.point_auto_measure, "Auto-measure on click");
            ui.checkbox(&mut options.point_show_labels, "Label points");
        }
        OptionsTab::WandTool => {
            let mode_label = |m: WandMode| match m {
                WandMode::Legacy => "Legacy",
                WandMode::FourConnected => "4-connected",
                WandMode::EightConnected => "8-connected",
            };
            egui::ComboBox::from_label("Mode")
                .selected_text(mode_label(options.wand_mode))
                .show_ui(ui, |ui| {
                    for m in [
                        WandMode::Legacy,
                        WandMode::FourConnected,
                        WandMode::EightConnected,
                    ] {
                        ui.selectable_value(&mut options.wand_mode, m, mode_label(m));
                    }
                });
            ui.add(
                egui::DragValue::new(&mut options.wand_tolerance)
                    .range(0.0..=65535.0)
                    .speed(0.5)
                    .prefix("Tolerance "),
            );
        }
        OptionsTab::ArrowTool => {
            ui.add(
                egui::DragValue::new(&mut options.arrow_width)
                    .range(1..=32)
                    .prefix("Width "),
            );
            ui.add(
                egui::DragValue::new(&mut options.arrow_head_size)
                    .range(1.0..=64.0)
                    .speed(0.5)
                    .prefix("Head size "),
            );
            rgb_picker_row(ui, "Color:", &mut options.arrow_color);
        }
        OptionsTab::Fonts => {
            ui.add(egui::Slider::new(&mut options.font_scale, 1..=8).text("Font scale"));
            ui.checkbox(&mut options.font_antialiased, "Antialiased text");
        }
        OptionsTab::Conversions => {
            ui.checkbox(&mut options.scale_on_convert, "Scale when converting");
        }
        OptionsTab::MemoryThreads => {
            ui.add(
                egui::DragValue::new(&mut options.undo_max_steps)
                    .range(1..=64)
                    .prefix("Max undo steps "),
            );
            ui.add(
                egui::DragValue::new(&mut options.undo_max_mib)
                    .range(8..=4096)
                    .prefix("Max undo memory (MiB) "),
            );
        }
        OptionsTab::Appearance => {
            ui.checkbox(&mut options.open_at_100, "Open images at 100%");
            ui.checkbox(&mut options.invert_y, "Invert Y coordinates");
        }
        OptionsTab::Misc => {
            let mut zero_val = if options.divide_by_zero_val.is_nan() {
                "NaN".to_owned()
            } else {
                options.divide_by_zero_val.to_string()
            };
            ui.horizontal(|ui| {
                ui.label("Divide by zero value:");
                if ui.text_edit_singleline(&mut zero_val).changed() {
                    if zero_val.trim().eq_ignore_ascii_case("nan") {
                        options.divide_by_zero_val = f64::NAN;
                    } else if let Ok(v) = zero_val.trim().parse::<f64>() {
                        options.divide_by_zero_val = v;
                    }
                }
            });
            ui.add(
                egui::DragValue::new(&mut options.brush_radius)
                    .range(0.5..=64.0)
                    .speed(0.5)
                    .prefix("Paintbrush radius "),
            );
            ui.add(
                egui::DragValue::new(&mut options.flood_tolerance)
                    .range(0.0..=65535.0)
                    .speed(0.5)
                    .prefix("Flood fill tolerance "),
            );
            ui.checkbox(&mut options.flood_eight_connected, "8-connected flood fill");
        }
        OptionsTab::Binary => {
            ui.add(
                egui::DragValue::new(&mut options.binary_iterations)
                    .range(1..=100)
                    .prefix("Iterations "),
            );
            ui.add(
                egui::DragValue::new(&mut options.binary_count)
                    .range(1..=8)
                    .prefix("Count "),
            );
            ui.checkbox(&mut options.binary_black_bg, "Black background");
        }
        OptionsTab::Fft => {
            ui.checkbox(fft_display_spectrum, "Display FFT power spectrum");
            ui.checkbox(fft_display_raw_power, "Display 32-bit raw power");
        }
    }
}

fn build_apply_payload(dialog: &ExtendedDialog) -> Option<ExtendedDialogApply> {
    Some(match dialog {
        ExtendedDialog::Scale {
            width,
            height,
            interpolation,
            process_stack,
            ..
        } => ExtendedDialogApply::Scale {
            width: (*width).max(1),
            height: (*height).max(1),
            interpolation: *interpolation,
            process_stack: *process_stack,
        },
        ExtendedDialog::CanvasSize {
            width,
            height,
            anchor,
            fill,
            ..
        } => ExtendedDialogApply::CanvasSize {
            width: (*width).max(1),
            height: (*height).max(1),
            anchor: *anchor,
            fill: *fill,
        },
        ExtendedDialog::RotateArbitrary {
            angle_deg,
            interpolation,
            enlarge,
            fill,
            process_stack,
            ..
        } => ExtendedDialogApply::RotateArbitrary {
            angle_deg: *angle_deg,
            interpolation: *interpolation,
            enlarge: *enlarge,
            fill: *fill,
            process_stack: *process_stack,
        },
        ExtendedDialog::Translate {
            dx,
            dy,
            interpolation,
            fill,
            process_stack,
        } => ExtendedDialogApply::Translate {
            dx: *dx,
            dy: *dy,
            interpolation: *interpolation,
            fill: *fill,
            process_stack: *process_stack,
        },
        ExtendedDialog::Bin { bx, by, bz, method } => ExtendedDialogApply::Bin {
            bx: (*bx).max(1),
            by: (*by).max(1),
            bz: (*bz).max(1),
            method: *method,
        },
        ExtendedDialog::NewHyperstack {
            title,
            kind,
            width,
            height,
            channels,
            slices,
            frames,
            composite,
            fill_label,
        } => ExtendedDialogApply::NewHyperstack {
            title: if title.trim().is_empty() {
                "Hyperstack".into()
            } else {
                title.trim().to_owned()
            },
            kind: *kind,
            width: (*width).max(1),
            height: (*height).max(1),
            channels: (*channels).max(1),
            slices: (*slices).max(1),
            frames: (*frames).max(1),
            composite: *composite,
            fill_label: *fill_label,
        },
        ExtendedDialog::StackToHyperstack {
            order,
            channels,
            slices,
            frames,
            display_composite,
            ..
        } => ExtendedDialogApply::StackToHyperstack {
            order: *order,
            channels: (*channels).max(1),
            slices: (*slices).max(1),
            frames: (*frames).max(1),
            display_composite: *display_composite,
        },
        ExtendedDialog::ReorderHyperstack {
            c_source,
            z_source,
            t_source,
        } => {
            if *c_source == *z_source || *c_source == *t_source || *z_source == *t_source {
                return None;
            }
            ExtendedDialogApply::ReorderHyperstack {
                order: [*c_source, *z_source, *t_source],
            }
        }
        ExtendedDialog::ReduceDim {
            keep_c,
            keep_z,
            keep_t,
            keep_source,
        } => ExtendedDialogApply::ReduceDim {
            keep_c: *keep_c,
            keep_z: *keep_z,
            keep_t: *keep_t,
            keep_source: *keep_source,
        },
        ExtendedDialog::MakeSubstack {
            spec,
            delete_slices,
        } => ExtendedDialogApply::MakeSubstack {
            spec: spec.trim().to_owned(),
            delete_slices: *delete_slices,
        },
        ExtendedDialog::SliceRemover {
            first,
            last,
            increment,
        } => ExtendedDialogApply::SliceRemover {
            first: *first,
            last: *last,
            increment: (*increment).max(1),
        },
        ExtendedDialog::Concatenate {
            idx_a,
            idx_b,
            title,
            keep_sources,
        } => ExtendedDialogApply::Concatenate {
            idx_a: *idx_a,
            idx_b: *idx_b,
            title: title.trim().to_owned(),
            keep_sources: *keep_sources,
        },
        ExtendedDialog::Combine {
            idx_a,
            idx_b,
            horizontal,
        } => ExtendedDialogApply::Combine {
            idx_a: *idx_a,
            idx_b: *idx_b,
            horizontal: *horizontal,
        },
        ExtendedDialog::MakeMontage {
            cols,
            rows,
            scale,
            first,
            last,
            increment,
            border_width,
            label,
        } => ExtendedDialogApply::MakeMontage {
            cols: (*cols).max(1),
            rows: (*rows).max(1),
            scale: *scale,
            first: *first,
            last: *last,
            increment: (*increment).max(1),
            border_width: *border_width,
            label: *label,
        },
        ExtendedDialog::Reslice {
            from,
            output_spacing,
            avoid_interpolation,
        } => ExtendedDialogApply::Reslice {
            from: *from,
            output_spacing: *output_spacing,
            avoid_interpolation: *avoid_interpolation,
        },
        ExtendedDialog::Project3D {
            axis_y,
            frames,
            start_deg,
            step_deg,
        } => ExtendedDialogApply::Project3D {
            axis_y: *axis_y,
            frames: (*frames).max(1),
            start_deg: *start_deg,
            step_deg: *step_deg,
        },
        ExtendedDialog::DepthColorCode {
            lut,
            start_slice,
            end_slice,
            over_frames,
            create_bar,
        } => ExtendedDialogApply::DepthColorCode {
            lut: *lut,
            start_slice: *start_slice,
            end_slice: *end_slice,
            over_frames: *over_frames,
            create_bar: *create_bar,
        },
        ExtendedDialog::ImportRaw {
            path,
            pixel_type,
            width,
            height,
            offset,
            count,
            gap,
            little_endian,
            signed_16,
        } => ExtendedDialogApply::ImportRaw {
            path: path.clone(),
            pixel_type: *pixel_type,
            width: (*width).max(1),
            height: (*height).max(1),
            offset: *offset,
            count: (*count).max(1),
            gap: *gap,
            little_endian: *little_endian,
            signed_16: *signed_16,
        },
        ExtendedDialog::SaveJpeg { quality } => ExtendedDialogApply::SaveJpeg {
            quality: (*quality).clamp(1, 100),
        },
        ExtendedDialog::Rename { title } => ExtendedDialogApply::Rename {
            title: title.trim().to_owned(),
        },
        ExtendedDialog::AddSlice {
            after_current,
            fill,
        } => ExtendedDialogApply::AddSlice {
            after_current: *after_current,
            fill: *fill,
        },
        ExtendedDialog::SetSlice {
            channel,
            slice,
            frame,
        } => ExtendedDialogApply::SetSlice {
            channel: *channel,
            slice: *slice,
            frame: *frame,
        },
        ExtendedDialog::SpecifyRoi {
            width,
            height,
            x,
            y,
            oval,
            centered,
        } => ExtendedDialogApply::SpecifyRoi {
            width: (*width).max(1),
            height: (*height).max(1),
            x: *x,
            y: *y,
            oval: *oval,
            centered: *centered,
        },
        ExtendedDialog::EnlargeRoi { pixels } => {
            ExtendedDialogApply::EnlargeRoi { pixels: *pixels }
        }
        ExtendedDialog::MakeBand { thickness } => ExtendedDialogApply::MakeBand {
            thickness: (*thickness).max(1),
        },
        ExtendedDialog::RotateRoi { angle_deg } => ExtendedDialogApply::RotateRoi {
            angle_deg: *angle_deg,
        },
        ExtendedDialog::ScaleRoi { sx, sy, centered } => ExtendedDialogApply::ScaleRoi {
            sx: *sx,
            sy: *sy,
            centered: *centered,
        },
        ExtendedDialog::OverlayAddSelection {
            stroke,
            width,
            fill_enabled,
            fill_rgba,
            label,
        } => ExtendedDialogApply::OverlayAddSelection {
            stroke: *stroke,
            width: (*width).max(1),
            fill: fill_enabled.then_some(*fill_rgba),
            label: (!label.trim().is_empty()).then(|| label.trim().to_owned()),
        },
        ExtendedDialog::OverlayLabels {
            show_labels,
            color,
            font_scale,
        } => ExtendedDialogApply::OverlayLabels {
            show_labels: *show_labels,
            color: *color,
            font_scale: (*font_scale).max(1),
        },
        ExtendedDialog::PasteControl { mode } => ExtendedDialogApply::PasteControl { mode: *mode },
        ExtendedDialog::PageSetup { setup } => ExtendedDialogApply::PageSetup {
            setup: setup.clone(),
        },
        ExtendedDialog::PrintDialog {
            setup,
            copy_summary,
            ..
        } => ExtendedDialogApply::PrintDialog {
            setup: setup.clone(),
            copy_summary: *copy_summary,
        },
        ExtendedDialog::OptionsDialog {
            options,
            fft_display_spectrum,
            fft_display_raw_power,
            ..
        } => ExtendedDialogApply::OptionsDialog {
            options: options.clone(),
            fft_display_spectrum: *fft_display_spectrum,
            fft_display_raw_power: *fft_display_raw_power,
        },
        ExtendedDialog::ColorThreshold {
            space,
            c1_min,
            c1_max,
            c2_min,
            c2_max,
            c3_min,
            c3_max,
        } => ExtendedDialogApply::ColorThreshold {
            space: *space,
            c1: (*c1_min, *c1_max),
            c2: (c2_min.min(*c2_max), c2_min.max(*c2_max)),
            c3: (c3_min.min(*c3_max), c3_min.max(*c3_max)),
        },
        ExtendedDialog::WindowLevel {
            window,
            level,
            max_limit,
        } => {
            let cap = f64::from((*max_limit).max(1));
            let half = (window.max(1.0)) * 0.5;
            let lo = (level - half).round().clamp(0.0, cap - 1.0) as u16;
            let hi = (level + half).round().clamp(f64::from(lo) + 1.0, cap) as u16;
            ExtendedDialogApply::WindowLevel { low: lo, high: hi }
        }
        ExtendedDialog::ColorBalance {
            channel, min, max, ..
        } => ExtendedDialogApply::ColorBalance {
            channel: *channel,
            min: *min,
            max: (*max).max((*min).saturating_add(1)),
        },
        ExtendedDialog::EditLut { name, table, .. } => ExtendedDialogApply::EditLut {
            name: if name.trim().is_empty() {
                "Custom".into()
            } else {
                name.trim().to_owned()
            },
            table: table.clone(),
        },
        ExtendedDialog::FindMaxima {
            prominence,
            strict,
            exclude_edges,
            light_background,
            output,
        } => ExtendedDialogApply::FindMaxima {
            options: FindMaximaOptions {
                prominence: prominence.max(0.0),
                strict: *strict,
                exclude_edges: *exclude_edges,
                light_background: *light_background,
            },
            output: *output,
        },
        ExtendedDialog::EnhanceContrast {
            saturated_pct,
            normalize,
            equalize,
            process_stack,
        } => ExtendedDialogApply::EnhanceContrast {
            saturated_pct: *saturated_pct,
            normalize: *normalize,
            equalize: *equalize,
            process_stack: *process_stack,
        },
        ExtendedDialog::Convolve {
            kernel_text,
            normalize,
            process_stack,
            ..
        } => {
            let (kernel, kw, kh) = parse_convolve_kernel(kernel_text).ok()?;
            ExtendedDialogApply::Convolve {
                kernel,
                kw,
                kh,
                normalize: *normalize,
                process_stack: *process_stack,
            }
        }
        ExtendedDialog::UnsharpMask {
            sigma,
            weight,
            process_stack,
        } => ExtendedDialogApply::UnsharpMask {
            sigma: *sigma,
            weight: *weight,
            process_stack: *process_stack,
        },
        ExtendedDialog::TopHat {
            radius,
            light_bg,
            process_stack,
        } => ExtendedDialogApply::TopHat {
            radius: *radius,
            light_bg: *light_bg,
            process_stack: *process_stack,
        },
        ExtendedDialog::Kuwahara {
            radius,
            process_stack,
        } => ExtendedDialogApply::Kuwahara {
            radius: (*radius).max(1),
            process_stack: *process_stack,
        },
        ExtendedDialog::MeanMinMaxVar {
            kind,
            radius,
            process_stack,
        } => ExtendedDialogApply::MeanMinMaxVar {
            kind: *kind,
            radius: *radius,
            process_stack: *process_stack,
        },
        ExtendedDialog::LogDogFilter {
            is_dog,
            sigma1,
            sigma2,
            process_stack,
        } => ExtendedDialogApply::LogDogFilter {
            is_dog: *is_dog,
            sigma1: *sigma1,
            sigma2: *sigma2,
            process_stack: *process_stack,
        },
        ExtendedDialog::BilateralClaheDiffusion {
            kind,
            param_a,
            param_b,
            param_c,
            process_stack,
        } => ExtendedDialogApply::BilateralClaheDiffusion {
            kind: *kind,
            param_a: *param_a,
            param_b: *param_b,
            param_c: *param_c,
            process_stack: *process_stack,
        },
        ExtendedDialog::SpecifiedNoise {
            sigma,
            seed,
            process_stack,
        } => ExtendedDialogApply::SpecifiedNoise {
            sigma: *sigma,
            seed: *seed,
            process_stack: *process_stack,
        },
        ExtendedDialog::RemoveOutliers {
            nan_only,
            radius,
            threshold,
            bright,
            process_stack,
        } => ExtendedDialogApply::RemoveOutliers {
            nan_only: *nan_only,
            radius: *radius,
            threshold: *threshold,
            bright: *bright,
            process_stack: *process_stack,
        },
        ExtendedDialog::SubtractBackground {
            radius,
            light_bg,
            create_bg,
            sliding_paraboloid,
            process_stack,
        } => ExtendedDialogApply::SubtractBackground {
            radius: *radius,
            light_bg: *light_bg,
            create_bg: *create_bg,
            sliding_paraboloid: *sliding_paraboloid,
            process_stack: *process_stack,
        },
        ExtendedDialog::MathUnaryValue {
            kind,
            value,
            upper,
            process_stack,
        } => ExtendedDialogApply::MathUnaryValue {
            kind: *kind,
            value: *value,
            upper: *upper,
            process_stack: *process_stack,
        },
        ExtendedDialog::MathMacro {
            expr,
            process_stack,
        } => ExtendedDialogApply::MathMacro {
            expr: expr.trim().to_owned(),
            process_stack: *process_stack,
        },
        ExtendedDialog::FftBandpass {
            filter_large,
            filter_small,
            suppress,
            autoscale,
            process_stack,
        } => ExtendedDialogApply::FftBandpass {
            filter_large: *filter_large,
            filter_small: *filter_small,
            suppress: *suppress,
            autoscale: *autoscale,
            process_stack: *process_stack,
        },
        ExtendedDialog::FdMath { idx_a, idx_b, op } => ExtendedDialogApply::FdMath {
            idx_a: *idx_a,
            idx_b: *idx_b,
            op: *op,
        },
        ExtendedDialog::ImageCalculator {
            idx_a,
            idx_b,
            op,
            create_new_window,
            float_result,
        } => ExtendedDialogApply::ImageCalculator {
            idx_a: *idx_a,
            idx_b: *idx_b,
            op: *op,
            create_new_window: *create_new_window,
            float_result: *float_result,
        },
        ExtendedDialog::BatchWorkflow {
            mode,
            input_dir,
            output_dir,
            output_format,
            macro_code,
        } => ExtendedDialogApply::BatchWorkflow {
            mode: *mode,
            input_dir: input_dir.trim().to_owned(),
            output_dir: output_dir.trim().to_owned(),
            output_format: *output_format,
            macro_code: macro_code.clone(),
        },
        ExtendedDialog::Calibrate {
            function,
            unit,
            table_text,
            ..
        } => {
            let (xs, ys) = if matches!(
                function,
                CalibrationFunction::None | CalibrationFunction::UncalibratedOd
            ) {
                (Vec::new(), Vec::new())
            } else {
                parse_calibration_pairs(table_text).ok()?
            };
            let mut calibration = IntensityCalibration {
                function: *function,
                unit: unit.trim().to_owned(),
                coeffs: Vec::new(),
                known_x: xs,
                known_y: ys,
            };
            calibration.fit().ok()?;
            ExtendedDialogApply::Calibrate { calibration }
        }
        ExtendedDialog::Distribution {
            column,
            bins,
            use_range,
            min,
            max,
        } => ExtendedDialogApply::Distribution {
            column: *column,
            bins: (*bins).max(2),
            range: use_range.then_some((*min, *max)),
        },
        ExtendedDialog::SurfacePlot { opts } => {
            ExtendedDialogApply::SurfacePlot { opts: opts.clone() }
        }
        ExtendedDialog::ScaleBar { opts, overlay } => ExtendedDialogApply::ScaleBar {
            opts: opts.clone(),
            overlay: *overlay,
        },
        ExtendedDialog::CalibrationBar {
            location,
            min,
            max,
            overlay,
        } => ExtendedDialogApply::CalibrationBar {
            location: *location,
            min: *min,
            max: *max,
            overlay: *overlay,
        },
        ExtendedDialog::Grid {
            style,
            area_per_point,
            color,
            random_offset,
        } => ExtendedDialogApply::Grid {
            style: *style,
            area_per_point: *area_per_point,
            color: *color,
            random_offset: *random_offset,
        },
        ExtendedDialog::Colocalization {
            idx_a,
            idx_b,
            use_selection,
        } => ExtendedDialogApply::Colocalization {
            idx_a: *idx_a,
            idx_b: *idx_b,
            use_selection: *use_selection,
        },
        ExtendedDialog::AnimationOptions {
            fps,
            oscillate,
            start_immediately,
        } => ExtendedDialogApply::AnimationOptions {
            fps: *fps,
            oscillate: *oscillate,
            start_immediately: *start_immediately,
        },
        ExtendedDialog::CustomSlotAssign { slot, name, code } => {
            ExtendedDialogApply::CustomSlotAssign {
                slot: *slot,
                name: name.clone(),
                code: code.clone(),
            }
        }
        ExtendedDialog::ShortcutAdd {
            remove_mode,
            command_id,
            shortcut,
        } => ExtendedDialogApply::ShortcutAdd {
            remove_mode: *remove_mode,
            command_id: command_id.clone(),
            shortcut: shortcut.trim().to_owned(),
        },
    })
}

// ============================================================================
// Floating Tool Window UIs
// ============================================================================

/// Inline `Set...` display range state for [`show_bc_panel`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BcSetRangeState {
    pub open: bool,
    pub min: f64,
    pub max: f64,
}

impl Default for BcSetRangeState {
    fn default() -> Self {
        Self {
            open: false,
            min: 0.0,
            max: 255.0,
        }
    }
}

/// Event produced by [`show_bc_panel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BcPanelAction {
    None,
    Changed { low: u16, high: u16 },
    Auto,
    Reset,
    Apply,
}

/// Upgraded Brightness & Contrast floating tool panel with mini-histogram, ramp overlay,
/// Minimum/Maximum/Brightness/Contrast sliders, `Auto`, `Reset`, `Set...`, and `Apply`.
pub fn show_bc_panel(
    ui: &mut egui::Ui,
    title: Option<&str>,
    histogram_bins: &[u64],
    low: &mut u16,
    high: &mut u16,
    max_limit: u16,
    set_range: &mut BcSetRangeState,
) -> BcPanelAction {
    let Some(img_title) = title else {
        ui.label("Open an image to adjust its display range.");
        return BcPanelAction::None;
    };
    ui.label(img_title);
    let cap = max_limit.max(1);
    *low = (*low).min(cap - 1);
    *high = (*high).max(*low + 1).min(cap);

    // Mini histogram + display transfer ramp
    let (plot_rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width().max(120.0), 64.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect(
        plot_rect,
        2.0,
        Color32::from_gray(245),
        Stroke::new(1.0, Color32::from_gray(180)),
        StrokeKind::Inside,
    );
    if !histogram_bins.is_empty() {
        let max_cnt = histogram_bins.iter().copied().max().unwrap_or(0);
        if max_cnt > 0 {
            let n = histogram_bins.len() as f32;
            let bar_w = (plot_rect.width() / n).max(1.0);
            for (idx, &cnt) in histogram_bins.iter().enumerate() {
                if cnt == 0 {
                    continue;
                }
                let h_frac = (cnt as f64 / max_cnt as f64).clamp(0.0, 1.0) as f32;
                let x = plot_rect.left() + plot_rect.width() * (idx as f32 / n);
                let top = plot_rect.bottom() - plot_rect.height() * h_frac;
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        pos2(x, top),
                        pos2((x + bar_w).min(plot_rect.right()), plot_rect.bottom()),
                    ),
                    0.0,
                    Color32::from_gray(150),
                );
            }
        }
    }
    let cap_f = f64::from(cap);
    let x_lo = plot_rect.left() + plot_rect.width() * (f64::from(*low) / cap_f) as f32;
    let x_hi = plot_rect.left() + plot_rect.width() * (f64::from(*high) / cap_f) as f32;
    painter.line_segment(
        [pos2(x_lo, plot_rect.bottom()), pos2(x_hi, plot_rect.top())],
        Stroke::new(1.5, Color32::from_rgb(20, 80, 180)),
    );

    let mut changed = ui
        .add(egui::Slider::new(low, 0..=(*high).saturating_sub(1)).text("Minimum"))
        .changed();
    changed |= ui
        .add(egui::Slider::new(high, (*low).saturating_add(1)..=cap).text("Maximum"))
        .changed();

    // Synchronized Brightness (center) & Contrast (inverse log-width) sliders
    let width_f = f64::from((*high).saturating_sub(*low).max(1));
    let center_f = (f64::from(*low) + f64::from(*high)) * 0.5;
    let mut brightness = (1.0 - center_f / cap_f).clamp(0.0, 1.0);
    let max_ln = cap_f.max(2.0).ln();
    let mut contrast = ((max_ln - width_f.ln()) / max_ln).clamp(0.0, 1.0);
    let mut bc_changed = ui
        .add(egui::Slider::new(&mut brightness, 0.0..=1.0).text("Brightness"))
        .changed();
    bc_changed |= ui
        .add(egui::Slider::new(&mut contrast, 0.0..=1.0).text("Contrast"))
        .changed();
    if bc_changed {
        let new_width = (max_ln - contrast * max_ln).exp().clamp(1.0, cap_f);
        let new_center = (1.0 - brightness) * cap_f;
        let new_lo = (new_center - 0.5 * new_width)
            .round()
            .clamp(0.0, cap_f - 1.0) as u16;
        let new_hi = (f64::from(new_lo) + new_width)
            .round()
            .clamp(f64::from(new_lo) + 1.0, cap_f) as u16;
        *low = new_lo;
        *high = new_hi;
        changed = true;
    }

    let mut outcome = if changed {
        BcPanelAction::Changed {
            low: *low,
            high: *high,
        }
    } else {
        BcPanelAction::None
    };

    ui.horizontal(|ui| {
        if ui.button("Auto").clicked() {
            outcome = BcPanelAction::Auto;
        }
        if ui.button("Reset").clicked() {
            outcome = BcPanelAction::Reset;
        }
        if ui.button("Set...").clicked() {
            set_range.open = !set_range.open;
            if set_range.open {
                set_range.min = f64::from(*low);
                set_range.max = f64::from(*high);
            }
        }
        if ui.button("Apply").clicked() {
            outcome = BcPanelAction::Apply;
        }
    });

    if set_range.open {
        ui.separator();
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut set_range.min)
                    .range(0.0..=cap_f - 1.0)
                    .prefix("Min "),
            );
            ui.add(
                egui::DragValue::new(&mut set_range.max)
                    .range(1.0..=cap_f)
                    .prefix("Max "),
            );
            if ui.button("OK").clicked() {
                let lo = set_range.min.round().clamp(0.0, cap_f - 1.0) as u16;
                let hi = set_range.max.round().clamp(f64::from(lo) + 1.0, cap_f) as u16;
                *low = lo;
                *high = hi;
                set_range.open = false;
                outcome = BcPanelAction::Changed { low: lo, high: hi };
            }
        });
    }

    outcome
}

/// Action returned by [`show_info_window`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfoWindowAction {
    None,
    CopyText,
    Close,
}

/// Render the `Image > Show Info...` / `Inspect TIFF Tags...` floating text viewer.
pub fn show_info_window(ui: &mut egui::Ui, info: &mut InfoWindowState) -> InfoWindowAction {
    let mut action = InfoWindowAction::None;
    ui.horizontal(|ui| {
        ui.strong(&info.title);
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(info.text.clone());
            action = InfoWindowAction::CopyText;
        }
        if ui.button("Close").clicked() {
            info.open = false;
            action = InfoWindowAction::Close;
        }
    });
    ui.separator();
    egui::ScrollArea::both().show(ui, |ui| {
        let mut text = info.text.as_str();
        ui.add(
            egui::TextEdit::multiline(&mut text)
                .code_editor()
                .desired_width(f32::INFINITY),
        );
    });
    action
}

/// Action returned by [`show_log_window`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogWindowAction {
    None,
    CopyAll,
    SaveToFile,
}

/// Render the `Window > Log` / macro `print(...)` floating log window.
pub fn show_log_window(ui: &mut egui::Ui, log: &mut LogWindowState) -> LogWindowAction {
    let mut action = LogWindowAction::None;
    ui.horizontal(|ui| {
        if ui.button("Clear").clicked() {
            log.clear();
        }
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(log.entries.join("\n"));
            action = LogWindowAction::CopyAll;
        }
        if ui.button("Save...").clicked() {
            action = LogWindowAction::SaveToFile;
        }
        ui.label(format!("{} lines", log.entries.len()));
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &log.entries {
                ui.monospace(line);
            }
        });
    action
}

/// Action returned by [`show_macro_editor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroEditorAction {
    None,
    Run,
    OpenFile,
    SaveFile,
    LoadExample(usize),
}

/// Render the macro and extension JSON script editor window.
pub fn show_macro_editor(ui: &mut egui::Ui, editor: &mut MacroEditorState) -> MacroEditorAction {
    let mut action = MacroEditorAction::None;
    ui.horizontal(|ui| {
        if ui.button("Run").clicked() {
            action = MacroEditorAction::Run;
        }
        if ui.button("Open...").clicked() {
            action = MacroEditorAction::OpenFile;
        }
        if ui.button("Save...").clicked() {
            action = MacroEditorAction::SaveFile;
        }
        egui::ComboBox::from_id_salt("macro_editor_examples")
            .selected_text("Examples")
            .show_ui(ui, |ui| {
                for (idx, &(name, _)) in EXAMPLES.iter().enumerate() {
                    if ui.button(name).clicked() {
                        action = MacroEditorAction::LoadExample(idx);
                        ui.close();
                    }
                }
            });
        ui.checkbox(&mut editor.is_extension, "Extension JSON");
    });
    ui.horizontal(|ui| {
        ui.label("Title:");
        ui.text_edit_singleline(&mut editor.title);
    });
    ui.separator();
    let code_height = (ui.available_height() - 62.0).max(120.0);
    egui::ScrollArea::vertical()
        .max_height(code_height)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut editor.code)
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .desired_rows(12),
            );
        });
    if !editor.last_output.is_empty() {
        ui.separator();
        ui.label(&editor.last_output);
    }
    action
}

/// Action returned by [`show_macro_recorder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroRecorderAction {
    None,
    CreateMacro,
    RunRecorded,
}

/// Render the `Plugins > Macros > Record...` floating recorder window.
pub fn show_macro_recorder(ui: &mut egui::Ui, rec: &mut MacroRecorderState) -> MacroRecorderAction {
    let mut action = MacroRecorderAction::None;
    ui.horizontal(|ui| {
        ui.checkbox(&mut rec.recording, "Record");
        if ui.button("Create").clicked() {
            action = MacroRecorderAction::CreateMacro;
        }
        if ui
            .add_enabled(!rec.lines.is_empty(), Button::new("Run"))
            .clicked()
        {
            action = MacroRecorderAction::RunRecorded;
        }
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(rec.script());
        }
        if ui.button("Clear").clicked() {
            rec.lines.clear();
        }
    });
    ui.separator();
    let mut script = rec.script();
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut script)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(10),
        );
    });
    action
}

/// Filter `COMMAND_REGISTRY` for [`show_command_finder`] and clamp `state.selected`.
pub fn filter_command_specs(state: &mut CommandFinderState) -> Vec<&'static CommandSpec> {
    let hits = search_commands(&state.query);
    if hits.is_empty() {
        state.selected = 0;
    } else if state.selected >= hits.len() {
        state.selected = hits.len() - 1;
    }
    hits
}

/// Render `Plugins > Utilities > Find Commands...` (`Ctrl+L`) and return the chosen command id.
pub fn show_command_finder(
    ui: &mut egui::Ui,
    finder: &mut CommandFinderState,
) -> Option<&'static str> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.label("Search:");
        let resp = ui.text_edit_singleline(&mut finder.query);
        if resp.changed() {
            finder.selected = 0;
        }
        if ui.button("Clear").clicked() {
            finder.query.clear();
            finder.selected = 0;
        }
    });
    let hits = filter_command_specs(finder);
    if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) && !hits.is_empty() {
        finder.selected = (finder.selected + 1).min(hits.len() - 1);
    }
    if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) && finder.selected > 0 {
        finder.selected -= 1;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Enter))
        && let Some(spec) = hits.get(finder.selected)
    {
        chosen = Some(spec.id);
    }

    ui.label(format!("{} matching commands", hits.len()));
    ui.separator();
    let list_h = (ui.available_height() - 32.0).max(120.0);
    egui::ScrollArea::vertical()
        .max_height(list_h)
        .show(ui, |ui| {
            egui::Grid::new("command_finder_table")
                .striped(true)
                .min_col_width(110.0)
                .show(ui, |ui| {
                    for (idx, spec) in hits.iter().enumerate() {
                        let is_sel = idx == finder.selected;
                        let resp = ui.selectable_label(is_sel, spec.name);
                        if resp.clicked() {
                            finder.selected = idx;
                        }
                        if resp.double_clicked() {
                            chosen = Some(spec.id);
                        }
                        ui.label(spec.menu_path);
                        ui.label(spec.shortcut);
                        ui.end_row();
                    }
                });
        });
    ui.separator();
    ui.horizontal(|ui| {
        let can_run = !hits.is_empty();
        if ui.add_enabled(can_run, Button::new("Run")).clicked()
            && let Some(spec) = hits.get(finder.selected)
        {
            chosen = Some(spec.id);
        }
        if ui.button("Close").clicked() {
            finder.open = false;
        }
    });
    chosen
}

/// Action returned by [`show_memory_monitor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryMonitorAction {
    None,
    ClearUndoHistory,
    SampleNow,
}

/// Render `Plugins > Utilities > Monitor Memory...` with history sparkline.
pub fn show_memory_monitor(
    ui: &mut egui::Ui,
    mem: &mut MemoryMonitorState,
    current_mib: f64,
    undo_mib: f64,
    max_mib: usize,
) -> MemoryMonitorAction {
    let mut action = MemoryMonitorAction::None;
    ui.label(format!(
        "Image + Undo usage: {current_mib:.2} MiB (Undo buffer: {undo_mib:.2} / {max_mib} MiB)"
    ));
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width().max(120.0), 80.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect(
        rect,
        2.0,
        Color32::from_gray(245),
        Stroke::new(1.0, Color32::from_gray(180)),
        StrokeKind::Inside,
    );
    let max_sample = mem
        .history_mib
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(1.0_f64, f64::max)
        .max(current_mib.max(1.0));
    if mem.history_mib.len() >= 2 {
        let n = (mem.history_mib.len() - 1) as f32;
        let pts: Vec<egui::Pos2> = mem
            .history_mib
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                let x = rect.left() + rect.width() * (i as f32 / n);
                let frac = (val / max_sample).clamp(0.0, 1.0) as f32;
                let y = rect.bottom() - rect.height() * frac;
                pos2(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(
            pts,
            Stroke::new(1.5, Color32::from_rgb(24, 108, 168)),
        ));
    }
    ui.horizontal(|ui| {
        if ui.button("Sample").clicked() {
            mem.push_sample(current_mib);
            action = MemoryMonitorAction::SampleNow;
        }
        if ui.button("Clear Undo History").clicked() {
            action = MemoryMonitorAction::ClearUndoHistory;
        }
        if ui.button("Close").clicked() {
            mem.open = false;
        }
    });
    action
}

fn sample_cell_text(plane: &Plane, x: u32, y: u32) -> String {
    let w = plane.width();
    let h = plane.height();
    if x >= w || y >= h {
        return "-".into();
    }
    let idx = y as usize * w as usize + x as usize;
    match plane.samples() {
        Samples::Gray8(v) => v.get(idx).map_or_else(|| "-".into(), ToString::to_string),
        Samples::Gray16(v) => v.get(idx).map_or_else(|| "-".into(), ToString::to_string),
        Samples::Gray32(v) => match v.get(idx) {
            None => "-".into(),
            Some(val) if val.is_nan() => "NaN".into(),
            Some(val) if val.is_infinite() => if val.is_sign_positive() {
                "Inf"
            } else {
                "-Inf"
            }
            .into(),
            Some(val) => format!("{val:.2}"),
        },
        Samples::Rgb8(v) => v
            .get(idx * 3..idx * 3 + 3)
            .map_or_else(|| "-".into(), |p| format!("{},{},{}", p[0], p[1], p[2])),
        Samples::Rgb16(v) => v
            .get(idx * 3..idx * 3 + 3)
            .map_or_else(|| "-".into(), |p| format!("{},{},{}", p[0], p[1], p[2])),
        Samples::Rgba8(v) => v.get(idx * 4..idx * 4 + 4).map_or_else(
            || "-".into(),
            |p| format!("{},{},{},{}", p[0], p[1], p[2], p[3]),
        ),
        Samples::Rgba16(v) => v.get(idx * 4..idx * 4 + 4).map_or_else(
            || "-".into(),
            |p| format!("{},{},{},{}", p[0], p[1], p[2], p[3]),
        ),
    }
}

/// Render `Plugins > Tools > Pixel Inspector` showing a neighborhood grid around `inspector.center`.
pub fn show_pixel_inspector(
    ui: &mut egui::Ui,
    inspector: &mut PixelInspectorState,
    plane: Option<&Plane>,
) {
    let Some(plane) = plane else {
        ui.label("Open an image to inspect pixel values.");
        return;
    };
    let w = plane.width();
    let h = plane.height();
    if w == 0 || h == 0 {
        ui.label("Active plane has zero dimensions.");
        return;
    }
    inspector.radius = inspector.radius.clamp(1, 5);
    inspector.center[0] = inspector.center[0].min(w - 1);
    inspector.center[1] = inspector.center[1].min(h - 1);

    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(&mut inspector.center[0])
                .range(0..=w - 1)
                .prefix("X "),
        );
        ui.add(
            egui::DragValue::new(&mut inspector.center[1])
                .range(0..=h - 1)
                .prefix("Y "),
        );
        ui.add(egui::Slider::new(&mut inspector.radius, 1..=5).text("Radius"));
    });
    ui.separator();

    let r = i64::from(inspector.radius);
    let cx = i64::from(inspector.center[0]);
    let cy = i64::from(inspector.center[1]);
    egui::ScrollArea::both().show(ui, |ui| {
        egui::Grid::new("pixel_inspector_grid")
            .striped(true)
            .min_col_width(44.0)
            .show(ui, |ui| {
                ui.label("y\\x");
                for dx in -r..=r {
                    let gx = cx + dx;
                    ui.strong(if gx >= 0 && gx < i64::from(w) {
                        gx.to_string()
                    } else {
                        "-".into()
                    });
                }
                ui.end_row();
                for dy in -r..=r {
                    let gy = cy + dy;
                    ui.strong(if gy >= 0 && gy < i64::from(h) {
                        gy.to_string()
                    } else {
                        "-".into()
                    });
                    for dx in -r..=r {
                        let gx = cx + dx;
                        let cell = if gx >= 0 && gy >= 0 {
                            sample_cell_text(plane, gx as u32, gy as u32)
                        } else {
                            "-".into()
                        };
                        if dx == 0 && dy == 0 {
                            ui.strong(cell);
                        } else {
                            ui.monospace(cell);
                        }
                    }
                    ui.end_row();
                }
            });
    });
}

/// Render `Analyze > Tools > Synchronize Windows`.
pub fn show_sync_windows(ui: &mut egui::Ui, sync: &mut SyncWindowsState, open_titles: &[String]) {
    ui.checkbox(
        &mut sync.sync_slice,
        "Synchronize slices / channels / frames",
    );
    ui.checkbox(&mut sync.sync_zoom, "Synchronize zoom / pan");
    ui.checkbox(&mut sync.sync_cursor, "Synchronize cursor");
    ui.horizontal(|ui| {
        if ui.button("Synchronize All").clicked() {
            sync.synced_titles = open_titles.to_vec();
        }
        if ui.button("Unsynchronize All").clicked() {
            sync.synced_titles.clear();
        }
    });
    ui.separator();
    if open_titles.is_empty() {
        ui.label("No open image windows.");
        return;
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        for title in open_titles {
            let mut active = sync.synced_titles.iter().any(|t| t == title);
            if ui.checkbox(&mut active, title).changed() {
                if active {
                    if !sync.synced_titles.iter().any(|t| t == title) {
                        sync.synced_titles.push(title.clone());
                    }
                } else {
                    sync.synced_titles.retain(|t| t != title);
                }
            }
        }
    });
}

/// Action returned by [`show_cell_counter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellCounterAction {
    None,
    UndoLast,
    Reset,
    ExportCsv,
    Measure,
}

/// Render `Plugins > Analyze > Cell Counter`.
pub fn show_cell_counter(ui: &mut egui::Ui, cc: &mut CellCounterState) -> CellCounterAction {
    let mut action = CellCounterAction::None;
    cc.active_type = cc.active_type.clamp(1, 8);
    ui.label(format!("Total markers: {}", cc.counts.len()));
    ui.separator();
    egui::Grid::new("cell_counter_types")
        .striped(true)
        .show(ui, |ui| {
            for t in 1..=8usize {
                ui.radio_value(&mut cc.active_type, t, format!("Type {t}"));
                ui.monospace(format!("{}", cc.count_for_type(t)));
                if t % 2 == 0 {
                    ui.end_row();
                }
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!cc.counts.is_empty(), Button::new("Remove Last"))
            .clicked()
        {
            let _ = cc.remove_last();
            action = CellCounterAction::UndoLast;
        }
        if ui
            .add_enabled(!cc.counts.is_empty(), Button::new("Reset"))
            .clicked()
        {
            cc.reset();
            action = CellCounterAction::Reset;
        }
        if ui.button("Results").clicked() {
            action = CellCounterAction::Measure;
        }
        if ui
            .add_enabled(!cc.counts.is_empty(), Button::new("Export CSV"))
            .clicked()
        {
            action = CellCounterAction::ExportCsv;
        }
    });
    action
}

/// Action returned by [`show_shortcuts_window`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutsWindowAction {
    None,
    AddShortcut,
    RemoveCustom(usize),
}

/// Render `Plugins > Shortcuts > List Shortcuts...` / `Help > Keyboard Shortcuts...`.
pub fn show_shortcuts_window(
    ui: &mut egui::Ui,
    shortcuts: &mut ShortcutsState,
) -> ShortcutsWindowAction {
    let mut action = ShortcutsWindowAction::None;
    ui.horizontal(|ui| {
        if ui.button("Add Shortcut...").clicked() {
            action = ShortcutsWindowAction::AddShortcut;
        }
        if ui.button("Close").clicked() {
            shortcuts.open = false;
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().show(ui, |ui| {
        if !shortcuts.custom_bindings.is_empty() {
            ui.strong("Custom Shortcuts");
            let mut remove_idx = None;
            egui::Grid::new("custom_shortcuts_grid")
                .striped(true)
                .show(ui, |ui| {
                    for (idx, (cmd_id, key)) in shortcuts.custom_bindings.iter().enumerate() {
                        ui.label(cmd_id);
                        ui.monospace(key);
                        if ui.button("Remove").clicked() {
                            remove_idx = Some(idx);
                        }
                        ui.end_row();
                    }
                });
            if let Some(idx) = remove_idx {
                action = ShortcutsWindowAction::RemoveCustom(idx);
            }
            ui.separator();
        }
        ui.strong("Built-in Shortcuts");
        egui::Grid::new("builtin_shortcuts_grid")
            .striped(true)
            .show(ui, |ui| {
                for spec in COMMAND_REGISTRY.iter().filter(|s| !s.shortcut.is_empty()) {
                    ui.monospace(spec.shortcut);
                    ui.label(spec.name);
                    ui.label(spec.menu_path);
                    ui.end_row();
                }
            });
    });
    action
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use imagejrs_core::Samples;

    #[test]
    fn extended_dialog_defaults_and_constructors_cover_edge_guards() {
        let def = ExtendedDialog::default();
        assert_eq!(def.title(), "Scale");

        let scale = ExtendedDialog::new_scale(0, 0);
        assert!(matches!(
            scale,
            ExtendedDialog::Scale {
                width: 1,
                height: 1,
                ..
            }
        ));

        let montage = ExtendedDialog::new_make_montage(0);
        assert!(matches!(
            montage,
            ExtendedDialog::MakeMontage {
                cols: 1,
                rows: 1,
                first: 1,
                last: 1,
                ..
            }
        ));

        let anim = ExtendedDialog::new_animation_options(f64::NAN, true);
        assert!(matches!(
            anim,
            ExtendedDialog::AnimationOptions {
                fps,
                oscillate: true,
                ..
            } if (fps - 7.0).abs() < 1e-12
        ));
    }

    #[test]
    fn convolve_and_calibration_parsers_validate_inputs() {
        let (k, kw, kh) = parse_convolve_kernel("1 2 1\n0 0 0\n-1 -2 -1").unwrap();
        assert_eq!((kw, kh), (3, 3));
        assert_eq!(k.len(), 9);

        assert!(parse_convolve_kernel("1 2\n3 4").is_err());
        assert!(parse_convolve_kernel("1 NaN 1").is_err());
        assert!(parse_convolve_kernel("").is_err());

        let (xs, ys) = parse_calibration_pairs("0, 1.0\n100 5.5\n# comment\n200\t10.0").unwrap();
        assert_eq!(xs, vec![0.0, 100.0, 200.0]);
        assert_eq!(ys, vec![1.0, 5.5, 10.0]);
        assert!(parse_calibration_pairs("10 NaN").is_err());
    }

    #[test]
    fn command_finder_filtering_and_selection_clamping() {
        let mut finder = CommandFinderState {
            open: true,
            query: "gaussian".into(),
            selected: 999,
        };
        let hits = filter_command_specs(&mut finder);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].id, "process.filters.gaussian");
        assert!(finder.selected < hits.len());

        finder.query = "zzznonexistentcommand999".into();
        let empty = filter_command_specs(&mut finder);
        assert!(empty.is_empty());
        assert_eq!(finder.selected, 0);
    }

    #[test]
    fn extended_dialogs_and_tool_windows_render_safely_in_headless_egui() {
        let ctx = egui::Context::default();
        let mut dialogs = [
            ExtendedDialog::new_scale(100, 50),
            ExtendedDialog::new_convolve(),
            ExtendedDialog::new_calibrate(&IntensityCalibration {
                function: CalibrationFunction::StraightLine,
                unit: "OD".into(),
                coeffs: vec![],
                known_x: vec![0.0, 100.0],
                known_y: vec![0.0, 1.0],
            }),
            ExtendedDialog::new_color_threshold(),
            ExtendedDialog::new_edit_lut(LutId::Viridis),
            ExtendedDialog::new_image_calculator(),
            ExtendedDialog::new_scale_bar(),
        ];
        let titles = vec!["imgA.tif".to_owned(), "imgB.tif".to_owned()];

        let mut bc_low = 10u16;
        let mut bc_high = 200u16;
        let mut bc_set = BcSetRangeState::default();
        let hist = vec![0u64, 5, 12, 3];
        let mut info = InfoWindowState {
            open: true,
            title: "Info".into(),
            text: "Width: 4".into(),
        };
        let mut log = LogWindowState {
            open: true,
            entries: vec!["ok".into()],
        };
        let mut editor = MacroEditorState::default();
        let mut rec = MacroRecorderState::default();
        let mut finder = CommandFinderState::default();
        let mut mem = MemoryMonitorState {
            open: true,
            history_mib: vec![12.0, 14.5],
        };
        let mut insp = PixelInspectorState::default();
        let nan_plane = Plane::from_samples(
            2,
            2,
            Samples::Gray32(vec![1.0, f32::NAN, f32::INFINITY, -2.5]),
        )
        .unwrap();
        let mut sync = SyncWindowsState::default();
        let mut cc = CellCounterState::default();
        let mut shortcuts = ShortcutsState::default();

        let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
            for d in &mut dialogs {
                let out = show_extended_dialog(ui, d, &titles, Some((100, 50, 1, 3, 1)));
                assert_eq!(out, DialogOutcome::None);
            }
            let _ = show_bc_panel(
                ui,
                Some("imgA.tif"),
                &hist,
                &mut bc_low,
                &mut bc_high,
                255,
                &mut bc_set,
            );
            let _ = show_info_window(ui, &mut info);
            let _ = show_log_window(ui, &mut log);
            let _ = show_macro_editor(ui, &mut editor);
            let _ = show_macro_recorder(ui, &mut rec);
            let _ = show_command_finder(ui, &mut finder);
            let _ = show_memory_monitor(ui, &mut mem, 15.0, 2.0, 128);
            show_pixel_inspector(ui, &mut insp, Some(&nan_plane));
            show_sync_windows(ui, &mut sync, &titles);
            let _ = show_cell_counter(ui, &mut cc);
            let _ = show_shortcuts_window(ui, &mut shortcuts);
        });
        full.textures_delta.clear();
    }

    #[test]
    fn build_apply_payload_validates_reorder_calibrate_and_window_level() {
        let bad_reorder = ExtendedDialog::ReorderHyperstack {
            c_source: 0,
            z_source: 0,
            t_source: 2,
        };
        assert!(build_apply_payload(&bad_reorder).is_none());

        let ok_reorder = ExtendedDialog::ReorderHyperstack {
            c_source: 2,
            z_source: 0,
            t_source: 1,
        };
        assert_eq!(
            build_apply_payload(&ok_reorder),
            Some(ExtendedDialogApply::ReorderHyperstack { order: [2, 0, 1] })
        );

        let wl = ExtendedDialog::new_window_level(50, 150, 255);
        assert_eq!(
            build_apply_payload(&wl),
            Some(ExtendedDialogApply::WindowLevel { low: 50, high: 150 })
        );

        let convolve = ExtendedDialog::new_convolve();
        assert!(matches!(
            build_apply_payload(&convolve),
            Some(ExtendedDialogApply::Convolve { kw: 3, kh: 3, .. })
        ));
    }
}
