//! Extended desktop viewer state, toolbar metadata, options, overlays, and auxiliary window models.

use crate::canvas::Lut;
use crate::selection::Shape;
use imagejrs_core::{
    Anchor, CalibrationFunction, GelPeak, IntensityCalibration, Interpolation, LutId, PasteMode,
    Plane, RectRoi, ScaleBarOptions, Selection, WandMode, lut_table,
};
use std::fs;
use std::path::{Path, PathBuf};

/// Total number of classic ImageJ toolbar slots (0-based indices 0..20).
pub const TOOLBAR_SLOT_COUNT: usize = 20;

/// Active interactive tool on the ImageJRS toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActiveTool {
    #[default]
    Rectangle,
    RoundedRect,
    Oval,
    SelectionBrush,
    Polygon,
    Freehand,
    Line,
    Polyline,
    Freeline,
    Angle,
    Point,
    MultiPoint,
    Wand,
    Text,
    Zoom,
    Pan,
    ColorPicker,
    Paintbrush,
    FloodFill,
    Arrow,
    CustomMacroTool(usize),
}

/// Logical toolbar slot group across all 20 classic ImageJ toolbar positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarGroup {
    Rect,
    Oval,
    Polygon,
    Freehand,
    Line,
    Angle,
    Point,
    Wand,
    Text,
    Zoom,
    Pan,
    ColorPicker,
    Dev,
    Paintbrush,
    FloodFill,
    Arrow,
    CustomMacroTool(usize),
    MoreTools,
}

impl ToolbarGroup {
    /// All 20 classic ImageJ toolbar slots in left-to-right order.
    pub const ALL_SLOTS: [ToolbarGroup; TOOLBAR_SLOT_COUNT] = [
        Self::Rect,
        Self::Oval,
        Self::Polygon,
        Self::Freehand,
        Self::Line,
        Self::Angle,
        Self::Point,
        Self::Wand,
        Self::Text,
        Self::Zoom,
        Self::Pan,
        Self::ColorPicker,
        Self::Dev,
        Self::Paintbrush,
        Self::FloodFill,
        Self::Arrow,
        Self::CustomMacroTool(0),
        Self::CustomMacroTool(1),
        Self::CustomMacroTool(2),
        Self::MoreTools,
    ];

    /// Zero-based slot index in `0..20`.
    pub fn slot_index(self) -> usize {
        match self {
            Self::Rect => 0,
            Self::Oval => 1,
            Self::Polygon => 2,
            Self::Freehand => 3,
            Self::Line => 4,
            Self::Angle => 5,
            Self::Point => 6,
            Self::Wand => 7,
            Self::Text => 8,
            Self::Zoom => 9,
            Self::Pan => 10,
            Self::ColorPicker => 11,
            Self::Dev => 12,
            Self::Paintbrush => 13,
            Self::FloodFill => 14,
            Self::Arrow => 15,
            Self::CustomMacroTool(idx) => 16 + idx.min(2),
            Self::MoreTools => 19,
        }
    }

    /// Sub-tools housed inside this slot (`&[]` for action/menu-only slots).
    pub fn sub_tools(self) -> &'static [ActiveTool] {
        match self {
            Self::Rect => &[ActiveTool::Rectangle, ActiveTool::RoundedRect],
            Self::Oval => &[ActiveTool::Oval, ActiveTool::SelectionBrush],
            Self::Polygon => &[ActiveTool::Polygon],
            Self::Freehand => &[ActiveTool::Freehand],
            Self::Line => &[ActiveTool::Line, ActiveTool::Polyline, ActiveTool::Freeline],
            Self::Angle => &[ActiveTool::Angle],
            Self::Point => &[ActiveTool::Point, ActiveTool::MultiPoint],
            Self::Wand => &[ActiveTool::Wand],
            Self::Text => &[ActiveTool::Text],
            Self::Zoom => &[ActiveTool::Zoom],
            Self::Pan => &[ActiveTool::Pan],
            Self::ColorPicker => &[ActiveTool::ColorPicker],
            Self::Dev | Self::MoreTools => &[],
            Self::Paintbrush => &[ActiveTool::Paintbrush],
            Self::FloodFill => &[ActiveTool::FloodFill],
            Self::Arrow => &[ActiveTool::Arrow],
            Self::CustomMacroTool(0) => &[ActiveTool::CustomMacroTool(0)],
            Self::CustomMacroTool(1) => &[ActiveTool::CustomMacroTool(1)],
            Self::CustomMacroTool(_) => &[ActiveTool::CustomMacroTool(2)],
        }
    }

    /// Primary tool activated when clicking this slot, if it represents a tool.
    pub fn default_tool(self) -> Option<ActiveTool> {
        self.sub_tools().first().copied()
    }

    /// Whether alt-click or long-click opens a sub-tool or context menu for this slot.
    pub fn has_submenu(self) -> bool {
        matches!(
            self,
            Self::Rect
                | Self::Oval
                | Self::Line
                | Self::Point
                | Self::Zoom
                | Self::ColorPicker
                | Self::Dev
                | Self::MoreTools
        )
    }

    /// Short human-readable label for accessibility and menus.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rect => "Rectangle",
            Self::Oval => "Oval",
            Self::Polygon => "Polygon",
            Self::Freehand => "Freehand",
            Self::Line => "Straight Line",
            Self::Angle => "Angle",
            Self::Point => "Point",
            Self::Wand => "Wand",
            Self::Text => "Text",
            Self::Zoom => "Magnifying Glass",
            Self::Pan => "Scrolling Tool",
            Self::ColorPicker => "Color Picker",
            Self::Dev => "Dev",
            Self::Paintbrush => "Paintbrush",
            Self::FloodFill => "Flood Fill",
            Self::Arrow => "Arrow",
            Self::CustomMacroTool(0) => "Macro Tool 1",
            Self::CustomMacroTool(1) => "Macro Tool 2",
            Self::CustomMacroTool(_) => "Macro Tool 3",
            Self::MoreTools => "More Tools (>>)",
        }
    }

    /// Status bar hover tooltip for this toolbar slot.
    pub fn status_hint(
        self,
        selected_tool: ActiveTool,
        fg: [u8; 3],
        bg: [u8; 3],
        custom_tools: &[Option<(String, String)>; 3],
    ) -> String {
        match self {
            Self::Dev => "Developer menu (macro & extension utilities)".to_owned(),
            Self::MoreTools => ">> More Tools (alt or click for menu)".to_owned(),
            Self::CustomMacroTool(idx) => {
                let slot = idx.min(2);
                match &custom_tools[slot] {
                    Some((name, _)) if !name.trim().is_empty() => format!("{name} (Macro Tool)"),
                    _ => format!("Empty Macro Tool Slot {}", slot + 1),
                }
            }
            _ => {
                let tool = if self.sub_tools().contains(&selected_tool) {
                    selected_tool
                } else {
                    self.default_tool().unwrap_or(ActiveTool::Rectangle)
                };
                tool.status_hint(fg, bg)
            }
        }
    }
}

impl ActiveTool {
    /// Zero-based toolbar slot index in `0..20`.
    pub fn slot_index(&self) -> usize {
        self.group().slot_index()
    }

    /// Owning toolbar slot group for this tool.
    pub fn group(&self) -> ToolbarGroup {
        match self {
            Self::Rectangle | Self::RoundedRect => ToolbarGroup::Rect,
            Self::Oval | Self::SelectionBrush => ToolbarGroup::Oval,
            Self::Polygon => ToolbarGroup::Polygon,
            Self::Freehand => ToolbarGroup::Freehand,
            Self::Line | Self::Polyline | Self::Freeline => ToolbarGroup::Line,
            Self::Angle => ToolbarGroup::Angle,
            Self::Point | Self::MultiPoint => ToolbarGroup::Point,
            Self::Wand => ToolbarGroup::Wand,
            Self::Text => ToolbarGroup::Text,
            Self::Zoom => ToolbarGroup::Zoom,
            Self::Pan => ToolbarGroup::Pan,
            Self::ColorPicker => ToolbarGroup::ColorPicker,
            Self::Paintbrush => ToolbarGroup::Paintbrush,
            Self::FloodFill => ToolbarGroup::FloodFill,
            Self::Arrow => ToolbarGroup::Arrow,
            Self::CustomMacroTool(idx) => ToolbarGroup::CustomMacroTool((*idx).min(2)),
        }
    }

    /// Display name for accessibility and tooltips.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rectangle => "Rectangle",
            Self::RoundedRect => "Rounded Rectangle",
            Self::Oval => "Oval",
            Self::SelectionBrush => "Selection Brush",
            Self::Polygon => "Polygon",
            Self::Freehand => "Freehand",
            Self::Line => "Straight Line",
            Self::Polyline => "Segmented Line",
            Self::Freeline => "Freehand Line",
            Self::Angle => "Angle",
            Self::Point => "Point",
            Self::MultiPoint => "Multi-point",
            Self::Wand => "Wand (tracing)",
            Self::Text => "Text",
            Self::Zoom => "Magnifying Glass",
            Self::Pan => "Scrolling Tool",
            Self::ColorPicker => "Color Picker",
            Self::Paintbrush => "Paintbrush",
            Self::FloodFill => "Flood Fill",
            Self::Arrow => "Arrow",
            Self::CustomMacroTool(0) => "Macro Tool 1",
            Self::CustomMacroTool(1) => "Macro Tool 2",
            Self::CustomMacroTool(_) => "Macro Tool 3",
        }
    }

    /// Classic ImageJ status bar hover tooltip matching the active tool and current FG/BG colors.
    pub fn status_hint(&self, fg: [u8; 3], bg: [u8; 3]) -> String {
        match self {
            Self::Rectangle => "*Rectangle* (alt or long click to switch)".to_owned(),
            Self::RoundedRect => "*Rounded Rectangle* (alt or long click to switch)".to_owned(),
            Self::Oval => "*Oval* (alt or long click to switch)".to_owned(),
            Self::SelectionBrush => "Selection Brush (alt or long click to switch)".to_owned(),
            Self::Polygon => "Polygon selection".to_owned(),
            Self::Freehand => "Freehand selection".to_owned(),
            Self::Line => "Straight line (alt or long click to switch)".to_owned(),
            Self::Polyline => "Segmented line (alt or long click to switch)".to_owned(),
            Self::Freeline => "Freehand line (alt or long click to switch)".to_owned(),
            Self::Angle => "Angle tool".to_owned(),
            Self::Point => "Point (alt or long click to switch)".to_owned(),
            Self::MultiPoint => "Multi-point tool (alt or long click to switch)".to_owned(),
            Self::Wand => "Wand (tracing) tool".to_owned(),
            Self::Text => "Text tool".to_owned(),
            Self::Zoom => {
                "Magnifying glass (or \"+\" and \"-\" keys; alt or long click for menu)".to_owned()
            }
            Self::Pan => "Scrolling tool (or press space bar and drag)".to_owned(),
            Self::ColorPicker => format!(
                "Color picker ({},{},{} / {},{},{}) (alt or long click for menu)",
                fg[0], fg[1], fg[2], bg[0], bg[1], bg[2]
            ),
            Self::Paintbrush => "Paintbrush Tool".to_owned(),
            Self::FloodFill => "Flood Fill Tool".to_owned(),
            Self::Arrow => "Arrow Tool".to_owned(),
            Self::CustomMacroTool(idx) => format!("Macro Tool {}", (*idx).min(2) + 1),
        }
    }

    /// Map to the existing canvas `Shape` tool where directly backed by `ShapeInput`.
    pub fn to_shape(self) -> Option<Shape> {
        match self {
            Self::Oval => Some(Shape::Ellipse),
            Self::Polygon => Some(Shape::Polygon),
            Self::Freehand => Some(Shape::Freehand),
            Self::Line => Some(Shape::Line),
            Self::Polyline => Some(Shape::Polyline),
            Self::Freeline => Some(Shape::Freeline),
            Self::Point | Self::MultiPoint => Some(Shape::Point),
            _ => None,
        }
    }

    /// Whether this tool creates or edits an ROI selection rather than painting or navigating.
    pub fn is_selection_tool(&self) -> bool {
        matches!(
            self,
            Self::Rectangle
                | Self::RoundedRect
                | Self::Oval
                | Self::SelectionBrush
                | Self::Polygon
                | Self::Freehand
                | Self::Line
                | Self::Polyline
                | Self::Freeline
                | Self::Angle
                | Self::Point
                | Self::MultiPoint
                | Self::Wand
        )
    }
}

/// Definition for a customizable macro tool button in slots 17–19.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CustomMacroTool {
    pub name: String,
    pub code: String,
}

/// Persistent per-slot tool choices and the 3 customizable macro tool slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolbarSlotsState {
    pub rect_choice: ActiveTool,
    pub oval_choice: ActiveTool,
    pub line_choice: ActiveTool,
    pub point_choice: ActiveTool,
    pub custom_tools: [Option<(String, String)>; 3],
}

impl Default for ToolbarSlotsState {
    fn default() -> Self {
        Self {
            rect_choice: ActiveTool::Rectangle,
            oval_choice: ActiveTool::Oval,
            line_choice: ActiveTool::Line,
            point_choice: ActiveTool::Point,
            custom_tools: [None, None, None],
        }
    }
}

impl ToolbarSlotsState {
    /// Currently remembered sub-tool for `group`.
    pub fn active_for_group(&self, group: ToolbarGroup) -> Option<ActiveTool> {
        match group {
            ToolbarGroup::Rect => Some(self.rect_choice),
            ToolbarGroup::Oval => Some(self.oval_choice),
            ToolbarGroup::Line => Some(self.line_choice),
            ToolbarGroup::Point => Some(self.point_choice),
            _ => group.default_tool(),
        }
    }

    /// Remember `tool` as the active sub-tool in its toolbar group.
    pub fn remember(&mut self, tool: ActiveTool) {
        match tool {
            ActiveTool::Rectangle | ActiveTool::RoundedRect => self.rect_choice = tool,
            ActiveTool::Oval | ActiveTool::SelectionBrush => self.oval_choice = tool,
            ActiveTool::Line | ActiveTool::Polyline | ActiveTool::Freeline => {
                self.line_choice = tool;
            }
            ActiveTool::Point | Self::DEFAULT_MULTIPOINT => self.point_choice = tool,
            _ => {}
        }
    }

    const DEFAULT_MULTIPOINT: ActiveTool = ActiveTool::MultiPoint;

    /// Cycle to the next sub-tool in `group` (used on alt-click or long-click).
    pub fn cycle_group(&mut self, group: ToolbarGroup) -> Option<ActiveTool> {
        let sub = group.sub_tools();
        if sub.is_empty() {
            return None;
        }
        let current = self.active_for_group(group).unwrap_or(sub[0]);
        let idx = sub.iter().position(|&t| t == current).unwrap_or(0);
        let next = sub[(idx + 1) % sub.len()];
        self.remember(next);
        Some(next)
    }

    /// Assign or clear one of the 3 customizable macro tool slots (`0..3`).
    pub fn set_custom_tool(&mut self, slot: usize, name: String, code: String) {
        let slot = slot.min(2);
        if name.trim().is_empty() && code.trim().is_empty() {
            self.custom_tools[slot] = None;
        } else {
            self.custom_tools[slot] = Some((name, code));
        }
    }
}

/// Global user options covering `Edit > Options > ...`, drawing, wand, binary, and memory limits.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopOptions {
    pub fg_color: [u8; 3],
    pub bg_color: [u8; 3],
    pub selection_color: [u8; 3],
    pub line_width: u32,
    pub wand_mode: WandMode,
    pub wand_tolerance: f64,
    pub brush_radius: f64,
    pub flood_tolerance: f64,
    pub flood_eight_connected: bool,
    pub arrow_width: u32,
    pub arrow_head_size: f64,
    pub arrow_color: [u8; 3],
    pub font_scale: u32,
    pub font_antialiased: bool,
    pub point_auto_measure: bool,
    pub point_show_labels: bool,
    pub binary_iterations: u32,
    pub binary_count: u32,
    pub binary_black_bg: bool,
    pub scale_on_convert: bool,
    pub undo_max_steps: usize,
    pub undo_max_mib: usize,
    pub divide_by_zero_val: f64,
    pub open_at_100: bool,
    pub invert_y: bool,
    pub paste_mode: PasteMode,
    pub interpolation: Interpolation,
}

impl Default for DesktopOptions {
    fn default() -> Self {
        Self {
            fg_color: [255, 255, 255],
            bg_color: [0, 0, 0],
            selection_color: [255, 255, 0],
            line_width: 1,
            wand_mode: WandMode::Legacy,
            wand_tolerance: 0.0,
            brush_radius: 5.0,
            flood_tolerance: 0.0,
            flood_eight_connected: true,
            arrow_width: 2,
            arrow_head_size: 10.0,
            arrow_color: [255, 255, 0],
            font_scale: 2,
            font_antialiased: true,
            point_auto_measure: false,
            point_show_labels: true,
            binary_iterations: 1,
            binary_count: 1,
            binary_black_bg: true,
            scale_on_convert: true,
            undo_max_steps: 10,
            undo_max_mib: 128,
            divide_by_zero_val: f64::NAN,
            open_at_100: false,
            invert_y: false,
            paste_mode: PasteMode::Copy,
            interpolation: Interpolation::Bilinear,
        }
    }
}

/// Visual grid style for non-destructive `Analyze > Tools > Grid...` overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridStyle {
    #[default]
    Lines,
    Crosses,
    Points,
    HorizontalLines,
}

/// Non-destructive overlay primitive attached to an `ImageWindow`.
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayItem {
    Roi {
        selection: Selection,
        stroke: [u8; 3],
        width: u32,
        fill: Option<[u8; 4]>,
        label: Option<String>,
    },
    Text {
        pos: [f64; 2],
        text: String,
        scale: u32,
        color: [u8; 3],
    },
    Arrow {
        start: [f64; 2],
        end: [f64; 2],
        width: u32,
        head_size: f64,
        color: [u8; 3],
    },
    ScaleBar(ScaleBarOptions),
    CalibrationBar {
        min: f64,
        max: f64,
        location: Anchor,
    },
    Grid {
        style: GridStyle,
        area_per_point: f64,
        color: [u8; 3],
    },
    ImageOverlay {
        plane: Plane,
        origin: [u32; 2],
        opacity: f32,
    },
}

/// Per-image non-destructive overlay layer state.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayState {
    pub visible: bool,
    pub show_labels: bool,
    pub items: Vec<OverlayItem>,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            visible: true,
            show_labels: false,
            items: Vec::new(),
        }
    }
}

impl OverlayState {
    pub fn push(&mut self, item: OverlayItem) {
        self.items.push(item);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn remove_last(&mut self) -> Option<OverlayItem> {
        self.items.pop()
    }
}

/// Lookup table selection supporting all 26 core scientific LUTs plus custom `.lut` tables.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum LutChoice {
    Builtin(LutId),
    Custom { name: String, table: [[u8; 3]; 256] },
}

impl Default for LutChoice {
    fn default() -> Self {
        Self::Builtin(LutId::Grays)
    }
}

impl LutChoice {
    /// Human-readable LUT name.
    pub fn label(&self) -> &str {
        match self {
            Self::Builtin(id) => id.label(),
            Self::Custom { name, .. } => name.as_str(),
        }
    }

    /// Full 256-entry RGB lookup table.
    pub fn table(&self) -> [[u8; 3]; 256] {
        match self {
            Self::Builtin(id) => lut_table(*id),
            Self::Custom { table, .. } => *table,
        }
    }

    /// Map an 8-bit grayscale value through the LUT.
    pub fn color(&self, value: u8) -> [u8; 3] {
        match self {
            Self::Builtin(id) => lut_table(*id)[usize::from(value)],
            Self::Custom { table, .. } => table[usize::from(value)],
        }
    }

    /// Convert from legacy viewer `canvas::Lut`.
    pub fn from_canvas_lut(lut: Lut) -> Self {
        let id = match lut {
            Lut::Gray => LutId::Grays,
            Lut::Inverted => LutId::Invert,
            Lut::Fire => LutId::Fire,
            Lut::Red => LutId::Red,
            Lut::Green => LutId::Green,
            Lut::Blue => LutId::Blue,
            Lut::Cyan => LutId::Cyan,
            Lut::Magenta => LutId::Magenta,
            Lut::Yellow => LutId::Yellow,
        };
        Self::Builtin(id)
    }

    /// Convert to legacy viewer `canvas::Lut` when directly represented.
    pub fn to_canvas_lut(&self) -> Option<Lut> {
        match self {
            Self::Builtin(LutId::Grays) => Some(Lut::Gray),
            Self::Builtin(LutId::Invert) => Some(Lut::Inverted),
            Self::Builtin(LutId::Fire) => Some(Lut::Fire),
            Self::Builtin(LutId::Red) => Some(Lut::Red),
            Self::Builtin(LutId::Green) => Some(Lut::Green),
            Self::Builtin(LutId::Blue) => Some(Lut::Blue),
            Self::Builtin(LutId::Cyan) => Some(Lut::Cyan),
            Self::Builtin(LutId::Magenta) => Some(Lut::Magenta),
            Self::Builtin(LutId::Yellow) => Some(Lut::Yellow),
            _ => None,
        }
    }
}

/// Page print settings (`File > Page Setup...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrintSetup {
    pub scale_to_fit: bool,
    pub draw_border: bool,
    pub center_on_page: bool,
    pub landscape: bool,
}

impl Default for PrintSetup {
    fn default() -> Self {
        Self {
            scale_to_fit: true,
            draw_border: false,
            center_on_page: true,
            landscape: false,
        }
    }
}

/// Gel electrophoresis lane selection & peak integration state (`Analyze > Gels`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GelState {
    pub lanes: Vec<RectRoi>,
    pub last_profiles: Vec<Vec<f64>>,
    pub peaks: Vec<GelPeak>,
}

/// Macro recorder state (`Plugins > Macros > Record...`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MacroRecorderState {
    pub open: bool,
    pub recording: bool,
    pub lines: Vec<String>,
}

impl MacroRecorderState {
    /// Append one macro statement when recording is active.
    pub fn record(&mut self, line: impl Into<String>) {
        if self.recording {
            self.lines.push(line.into());
        }
    }

    /// Join recorded statements into an executable macro script.
    pub fn script(&self) -> String {
        self.lines.join("\n")
    }
}

/// Macro & extension editor window state (`Plugins > New > Macro`, `Plugins > Macros > Edit...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroEditorState {
    pub open: bool,
    pub title: String,
    pub code: String,
    pub is_extension: bool,
    pub last_output: String,
}

impl Default for MacroEditorState {
    fn default() -> Self {
        Self {
            open: false,
            title: "Macro.ijm".to_owned(),
            code: String::new(),
            is_extension: false,
            last_output: String::new(),
        }
    }
}

const LOG_MAX_ENTRIES: usize = 2000;

/// ImageJ Log window state (`Window > Log` / macro `print(...)`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogWindowState {
    pub open: bool,
    pub entries: Vec<String>,
}

impl LogWindowState {
    /// Append a line to the Log window, capping history at 2000 lines.
    pub fn push(&mut self, msg: impl Into<String>) {
        if self.entries.len() >= LOG_MAX_ENTRIES {
            let overflow = self.entries.len() + 1 - LOG_MAX_ENTRIES;
            self.entries.drain(0..overflow);
        }
        self.entries.push(msg.into());
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Synchronize Windows panel state (`Analyze > Tools > Synchronize Windows`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncWindowsState {
    pub open: bool,
    pub sync_slice: bool,
    pub sync_zoom: bool,
    pub sync_cursor: bool,
    pub synced_titles: Vec<String>,
}

impl Default for SyncWindowsState {
    fn default() -> Self {
        Self {
            open: false,
            sync_slice: true,
            sync_zoom: true,
            sync_cursor: true,
            synced_titles: Vec::new(),
        }
    }
}

/// Find Commands dialog state (`Plugins > Utilities > Find Commands...` / `Ctrl+L`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandFinderState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
}

/// Pixel Inspector window state (5x5 or 7x7 grid preview around cursor).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelInspectorState {
    pub open: bool,
    pub radius: u32,
    pub center: [u32; 2],
}

impl Default for PixelInspectorState {
    fn default() -> Self {
        Self {
            open: false,
            radius: 2,
            center: [0, 0],
        }
    }
}

/// Image Info / Properties text window state (`Image > Show Info...` `Ctrl+I`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InfoWindowState {
    pub open: bool,
    pub title: String,
    pub text: String,
}

const MEMORY_HISTORY_MAX: usize = 256;

/// Memory Monitor window state (`Plugins > Utilities > Monitor Memory...`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryMonitorState {
    pub open: bool,
    pub history_mib: Vec<f64>,
}

impl MemoryMonitorState {
    pub fn push_sample(&mut self, mib: f64) {
        if !mib.is_finite() || mib < 0.0 {
            return;
        }
        if self.history_mib.len() >= MEMORY_HISTORY_MAX {
            let overflow = self.history_mib.len() + 1 - MEMORY_HISTORY_MAX;
            self.history_mib.drain(0..overflow);
        }
        self.history_mib.push(mib);
    }
}

/// Keyboard shortcuts viewer & custom binding table (`Plugins > Shortcuts`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShortcutsState {
    pub open: bool,
    pub custom_bindings: Vec<(String, String)>,
}

/// Cell Counter tool state (`Analyze > Tools > Cell Counter...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellCounterState {
    pub open: bool,
    pub active_type: usize,
    pub counts: Vec<(usize, u32, u32, usize)>,
}

impl Default for CellCounterState {
    fn default() -> Self {
        Self {
            open: false,
            active_type: 1,
            counts: Vec::new(),
        }
    }
}

impl CellCounterState {
    /// Record one cell marker `(type 1..=8, x, y, z_slice)`.
    pub fn add_count(&mut self, x: u32, y: u32, z_slice: usize) {
        let kind = self.active_type.clamp(1, 8);
        self.counts.push((kind, x, y, z_slice));
    }

    pub fn count_for_type(&self, kind: usize) -> usize {
        self.counts
            .iter()
            .filter(|&&(t, _, _, _)| t == kind)
            .count()
    }

    pub fn remove_last(&mut self) -> Option<(usize, u32, u32, usize)> {
        self.counts.pop()
    }

    pub fn reset(&mut self) {
        self.counts.clear();
    }
}

/// Recent Files MRU list persisted safely to a JSON array in the system temp directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentFiles {
    pub paths: Vec<PathBuf>,
    pub max_items: usize,
}

impl Default for RecentFiles {
    fn default() -> Self {
        Self {
            paths: Vec::new(),
            max_items: 15,
        }
    }
}

impl RecentFiles {
    pub fn default_file_path() -> PathBuf {
        std::env::temp_dir().join("imagejrs_recent_files.json")
    }

    /// Record a file path at the front of the MRU list, deduplicating earlier entries.
    pub fn record(&mut self, path: PathBuf) {
        if path.as_os_str().is_empty() {
            return;
        }
        self.paths.retain(|existing| existing != &path);
        self.paths.insert(0, path);
        let limit = self.max_items.max(1);
        if self.paths.len() > limit {
            self.paths.truncate(limit);
        }
    }

    pub fn clear(&mut self) {
        self.paths.clear();
    }

    /// Load recent files from `std::env::temp_dir().join("imagejrs_recent_files.json")`.
    pub fn load_default() -> Self {
        Self::load_from(&Self::default_file_path())
    }

    /// Save recent files to `std::env::temp_dir().join("imagejrs_recent_files.json")` (non-fatal on I/O errors).
    pub fn save_default(&self) {
        self.save_to(&Self::default_file_path());
    }

    /// Load recent files from `path`, returning `Self::default()` on missing or malformed JSON.
    pub fn load_from(path: &Path) -> Self {
        let mut recent = Self::default();
        let Ok(content) = fs::read_to_string(path) else {
            return recent;
        };
        if let Ok(parsed) = parse_json_string_array(&content) {
            for raw in parsed {
                if !raw.is_empty() {
                    let pb = PathBuf::from(raw);
                    if !recent.paths.contains(&pb) {
                        recent.paths.push(pb);
                    }
                    if recent.paths.len() >= recent.max_items.max(1) {
                        break;
                    }
                }
            }
        }
        recent
    }

    /// Serialize recent files as a JSON array to `path` (non-fatal on I/O errors).
    pub fn save_to(&self, path: &Path) {
        let mut out = String::from("[\n");
        let limit = self.max_items.max(1);
        let items: Vec<&PathBuf> = self.paths.iter().take(limit).collect();
        for (idx, item) in items.iter().enumerate() {
            out.push_str("  \"");
            escape_json_string(&item.to_string_lossy(), &mut out);
            out.push('"');
            if idx + 1 < items.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("]\n");
        let _ = fs::write(path, out);
    }
}

fn escape_json_string(input: &str, out: &mut String) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

fn parse_json_string_array(input: &str) -> Result<Vec<String>, ()> {
    let bytes = input.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'[') {
        return Err(());
    }
    i = skip_ws(bytes, i + 1);
    let mut out = Vec::new();
    if bytes.get(i) == Some(&b']') {
        return Ok(out);
    }
    loop {
        if bytes.get(i) != Some(&b'"') {
            return Err(());
        }
        let (s, next) = parse_json_str(input, i + 1)?;
        out.push(s);
        i = skip_ws(bytes, next);
        match bytes.get(i) {
            Some(&b',') => i = skip_ws(bytes, i + 1),
            Some(&b']') => {
                let end = skip_ws(bytes, i + 1);
                return if end == bytes.len() { Ok(out) } else { Err(()) };
            }
            _ => return Err(()),
        }
    }
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while let Some(&b) = bytes.get(i) {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        } else {
            break;
        }
    }
    i
}

fn parse_json_str(input: &str, mut byte_idx: usize) -> Result<(String, usize), ()> {
    let mut out = String::new();
    let rest = input.get(byte_idx..).ok_or(())?;
    let mut chars = rest.char_indices();
    while let Some((rel, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, byte_idx + rel + 1)),
            '\\' => {
                let (_, esc) = chars.next().ok_or(())?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            let (_, h) = chars.next().ok_or(())?;
                            hex.push(h);
                        }
                        let code = u16::from_str_radix(&hex, 16).map_err(|_| ())?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            let (_, bs) = chars.next().ok_or(())?;
                            let (_, u_ch) = chars.next().ok_or(())?;
                            if bs != '\\' || u_ch != 'u' {
                                return Err(());
                            }
                            let mut low_hex = String::with_capacity(4);
                            for _ in 0..4 {
                                let (_, h) = chars.next().ok_or(())?;
                                low_hex.push(h);
                            }
                            let low = u16::from_str_radix(&low_hex, 16).map_err(|_| ())?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(());
                            }
                            let combined = 0x10000
                                + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            out.push(char::from_u32(combined).ok_or(())?);
                        } else {
                            out.push(char::from_u32(u32::from(code)).ok_or(())?);
                        }
                    }
                    _ => return Err(()),
                }
            }
            c if (c as u32) < 0x20 => return Err(()),
            c => out.push(c),
        }
        byte_idx += 0;
    }
    Err(())
}

/// Stack playback animation state (`Image > Stacks > Animation`).
#[derive(Clone, Debug, PartialEq)]
pub struct StackAnimationState {
    pub running: bool,
    pub fps: f64,
    pub oscillate: bool,
    pub forward: bool,
    pub last_tick_secs: f64,
}

impl Default for StackAnimationState {
    fn default() -> Self {
        Self {
            running: false,
            fps: 7.0,
            oscillate: false,
            forward: true,
            last_tick_secs: 0.0,
        }
    }
}

/// Most recently executed command for `Process > Repeat Command` (`Ctrl+R`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastCommand {
    pub id: String,
    pub label: String,
}

/// Additional calibration, thresholding, batching, and dialog parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtendedSettingsState {
    pub calibration: IntensityCalibration,
    pub wand_mode: WandMode,
    pub paste_mode: PasteMode,
    pub interpolation: Interpolation,
    pub color_threshold_min: [f64; 3],
    pub color_threshold_max: [f64; 3],
    pub batch_input_dir: Option<PathBuf>,
    pub batch_output_dir: Option<PathBuf>,
    pub batch_macro: String,
    pub calc_result_32bit: bool,
    pub rolling_ball_radius: f64,
    pub rolling_ball_light_bg: bool,
    pub clahe_block_size: u32,
    pub clahe_bins: u32,
    pub clahe_slope: f64,
}

impl Default for ExtendedSettingsState {
    fn default() -> Self {
        Self {
            calibration: IntensityCalibration {
                function: CalibrationFunction::None,
                unit: String::new(),
                coeffs: Vec::new(),
                known_x: Vec::new(),
                known_y: Vec::new(),
            },
            wand_mode: WandMode::Legacy,
            paste_mode: PasteMode::Copy,
            interpolation: Interpolation::Bilinear,
            color_threshold_min: [0.0, 0.0, 0.0],
            color_threshold_max: [255.0, 255.0, 255.0],
            batch_input_dir: None,
            batch_output_dir: None,
            batch_macro: String::new(),
            calc_result_32bit: false,
            rolling_ball_radius: 50.0,
            rolling_ball_light_bg: false,
            clahe_block_size: 127,
            clahe_bins: 256,
            clahe_slope: 3.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_slots_cover_all_20_classic_positions_and_tooltips() {
        assert_eq!(ToolbarGroup::ALL_SLOTS.len(), 20);
        for (expected_idx, group) in ToolbarGroup::ALL_SLOTS.iter().enumerate() {
            assert_eq!(group.slot_index(), expected_idx);
        }

        assert_eq!(
            ActiveTool::Rectangle.status_hint([255, 255, 255], [0, 0, 0]),
            "*Rectangle* (alt or long click to switch)"
        );
        assert_eq!(
            ActiveTool::RoundedRect.status_hint([255, 255, 255], [0, 0, 0]),
            "*Rounded Rectangle* (alt or long click to switch)"
        );
        assert_eq!(
            ActiveTool::SelectionBrush.status_hint([255, 255, 255], [0, 0, 0]),
            "Selection Brush (alt or long click to switch)"
        );
        assert_eq!(
            ActiveTool::Zoom.status_hint([255, 255, 255], [0, 0, 0]),
            "Magnifying glass (or \"+\" and \"-\" keys; alt or long click for menu)"
        );
        assert_eq!(
            ActiveTool::Pan.status_hint([255, 255, 255], [0, 0, 0]),
            "Scrolling tool (or press space bar and drag)"
        );
        let picker_hint = ActiveTool::ColorPicker.status_hint([12, 34, 56], [7, 8, 9]);
        assert!(picker_hint.starts_with("Color picker"));
        assert!(picker_hint.contains("12,34,56"));
        assert!(picker_hint.contains("7,8,9"));
        assert!(picker_hint.ends_with("(alt or long click for menu)"));
    }

    #[test]
    fn toolbar_subtool_cycling_and_custom_macro_slots() {
        let mut slots = ToolbarSlotsState::default();
        assert_eq!(
            slots.cycle_group(ToolbarGroup::Rect),
            Some(ActiveTool::RoundedRect)
        );
        assert_eq!(
            slots.cycle_group(ToolbarGroup::Rect),
            Some(ActiveTool::Rectangle)
        );
        assert_eq!(
            slots.cycle_group(ToolbarGroup::Line),
            Some(ActiveTool::Polyline)
        );
        assert_eq!(
            slots.cycle_group(ToolbarGroup::Line),
            Some(ActiveTool::Freeline)
        );
        assert_eq!(
            slots.cycle_group(ToolbarGroup::Line),
            Some(ActiveTool::Line)
        );
        assert_eq!(slots.cycle_group(ToolbarGroup::Dev), None);
        assert_eq!(slots.cycle_group(ToolbarGroup::MoreTools), None);

        slots.set_custom_tool(1, "Invert ROI".into(), "run(\"Invert\");".into());
        assert_eq!(
            ToolbarGroup::CustomMacroTool(1).status_hint(
                ActiveTool::CustomMacroTool(1),
                [255, 255, 255],
                [0, 0, 0],
                &slots.custom_tools
            ),
            "Invert ROI (Macro Tool)"
        );
    }

    #[test]
    fn desktop_options_and_lut_defaults() {
        let opts = DesktopOptions::default();
        assert_eq!(opts.fg_color, [255, 255, 255]);
        assert_eq!(opts.bg_color, [0, 0, 0]);
        assert_eq!(opts.selection_color, [255, 255, 0]);
        assert_eq!(opts.line_width, 1);
        assert_eq!(opts.brush_radius, 5.0);
        assert!(opts.flood_eight_connected);
        assert_eq!(opts.arrow_width, 2);
        assert_eq!(opts.arrow_head_size, 10.0);
        assert_eq!(opts.font_scale, 2);
        assert!(opts.font_antialiased);
        assert!(!opts.point_auto_measure);
        assert!(opts.point_show_labels);
        assert_eq!(opts.binary_iterations, 1);
        assert_eq!(opts.binary_count, 1);
        assert!(opts.binary_black_bg);
        assert!(opts.scale_on_convert);
        assert_eq!(opts.undo_max_steps, 10);
        assert_eq!(opts.undo_max_mib, 128);
        assert!(opts.divide_by_zero_val.is_nan());

        let viridis = LutChoice::Builtin(LutId::Viridis);
        assert_eq!(viridis.label(), "Viridis");
        let table = viridis.table();
        assert_ne!(table[0], table[255]);
    }

    #[test]
    fn log_window_and_recent_files_round_trip() {
        let mut log = LogWindowState::default();
        for i in 0..2050 {
            log.push(format!("line-{i}"));
        }
        assert_eq!(log.entries.len(), 2000);
        assert_eq!(log.entries.first().map(String::as_str), Some("line-50"));
        assert_eq!(log.entries.last().map(String::as_str), Some("line-2049"));

        let unique = format!(
            "imagejrs_recent_test_{}_{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let path = std::env::temp_dir().join(unique);
        let mut recent = RecentFiles {
            paths: Vec::new(),
            max_items: 3,
        };
        recent.record(PathBuf::from(r"C:\data\image 1.tif"));
        recent.record(PathBuf::from("/tmp/\"quoted\"/slice.png"));
        recent.record(PathBuf::from("C:\\data\\image 1.tif"));
        recent.record(PathBuf::from("third.tif"));
        recent.record(PathBuf::from("fourth.tif"));
        assert_eq!(recent.paths.len(), 3);
        assert_eq!(recent.paths[0], PathBuf::from("fourth.tif"));
        recent.save_to(&path);

        let loaded = RecentFiles::load_from(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(loaded.paths, recent.paths);
    }

    #[test]
    fn auxiliary_states_edge_guards() {
        let mut mem = MemoryMonitorState::default();
        mem.push_sample(f64::NAN);
        mem.push_sample(-1.0);
        mem.push_sample(42.5);
        assert_eq!(mem.history_mib, vec![42.5]);

        let mut cc = CellCounterState {
            active_type: 99,
            ..Default::default()
        };
        cc.add_count(10, 20, 1);
        assert_eq!(cc.count_for_type(8), 1);
    }
}
