use eframe::egui::{
    self, Align2, Color32, ColorImage, Event, FontId, ImageData, PointerButton, Pos2, Rect, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, WidgetInfo, accesskit::Role, pos2,
    vec2,
};
use imagejrs_core::{
    Anchor, LutId, Pixel, Plane, Point, RectRoi, Samples, ScaleBarOptions, Selection, Stack,
    lut_table,
};
use std::sync::Arc;

const FULL: u16 = u16::MAX;
const UV: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
const THRESHOLD_COLOR: Color32 = Color32::from_rgb(240, 50, 52);
// 256-entry palette exported by ImageJ1 LutLoader.getLut("fire").
const FIRE_PALETTE: &[u8; 768] = include_bytes!("../assets/fire.rgb");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lut {
    Gray,
    Inverted,
    Fire,
    Red,
    Green,
    Blue,
    Cyan,
    Magenta,
    Yellow,
}

impl Lut {
    pub fn default_composite(channel: usize) -> Self {
        match channel % 7 {
            0 => Self::Red,
            1 => Self::Green,
            2 => Self::Blue,
            3 => Self::Gray,
            4 => Self::Cyan,
            5 => Self::Magenta,
            _ => Self::Yellow,
        }
    }

    pub fn to_lut_id(self) -> LutId {
        match self {
            Self::Gray => LutId::Grays,
            Self::Inverted => LutId::Invert,
            Self::Fire => LutId::Fire,
            Self::Red => LutId::Red,
            Self::Green => LutId::Green,
            Self::Blue => LutId::Blue,
            Self::Cyan => LutId::Cyan,
            Self::Magenta => LutId::Magenta,
            Self::Yellow => LutId::Yellow,
        }
    }

    #[allow(dead_code)]
    pub fn try_from_lut_id(id: LutId) -> Option<Self> {
        match id {
            LutId::Grays => Some(Self::Gray),
            LutId::Invert => Some(Self::Inverted),
            LutId::Fire => Some(Self::Fire),
            LutId::Red => Some(Self::Red),
            LutId::Green => Some(Self::Green),
            LutId::Blue => Some(Self::Blue),
            LutId::Cyan => Some(Self::Cyan),
            LutId::Magenta => Some(Self::Magenta),
            LutId::Yellow => Some(Self::Yellow),
            _ => None,
        }
    }

    #[allow(dead_code, clippy::wrong_self_convention)]
    pub fn to_table(&self) -> [[u8; 3]; 256] {
        std::array::from_fn(|value| {
            let c = self.color(value as u8);
            [c.r(), c.g(), c.b()]
        })
    }

    fn color(self, value: u8) -> Color32 {
        match self {
            Self::Gray => Color32::from_gray(value),
            Self::Inverted => Color32::from_gray(255 - value),
            Self::Fire => {
                let index = usize::from(value) * 3;
                Color32::from_rgb(
                    FIRE_PALETTE[index],
                    FIRE_PALETTE[index + 1],
                    FIRE_PALETTE[index + 2],
                )
            }
            Self::Red => Color32::from_rgb(value, 0, 0),
            Self::Green => Color32::from_rgb(0, value, 0),
            Self::Blue => Color32::from_rgb(0, 0, value),
            Self::Cyan => Color32::from_rgb(0, value, value),
            Self::Magenta => Color32::from_rgb(value, 0, value),
            Self::Yellow => Color32::from_rgb(value, value, 0),
        }
    }
}

/// Return the 256-entry RGB lookup table for any built-in `LutId`.
#[allow(dead_code)]
pub fn table_from_lut_id(id: LutId) -> [[u8; 3]; 256] {
    lut_table(id)
}

/// General LUT specification supporting all 26 `LutId`s and arbitrary imported `.lut` tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(clippy::large_enum_variant, dead_code)]
pub enum CanvasLut {
    Builtin(LutId),
    Custom([[u8; 3]; 256]),
}

impl Default for CanvasLut {
    fn default() -> Self {
        Self::Builtin(LutId::Grays)
    }
}

#[allow(dead_code)]
impl CanvasLut {
    pub fn from_lut_id(id: LutId) -> Self {
        Self::Builtin(id)
    }

    pub fn from_lut(lut: Lut) -> Self {
        Self::Builtin(lut.to_lut_id())
    }

    pub fn custom(table: [[u8; 3]; 256]) -> Self {
        Self::Custom(table)
    }

    #[allow(clippy::wrong_self_convention)]
    pub fn to_table(&self) -> [[u8; 3]; 256] {
        match self {
            Self::Builtin(id) => lut_table(*id),
            Self::Custom(table) => *table,
        }
    }

    pub fn color(&self, value: u8) -> Color32 {
        let [r, g, b] = match self {
            Self::Builtin(id) => lut_table(*id)[usize::from(value)],
            Self::Custom(table) => table[usize::from(value)],
        };
        Color32::from_rgb(r, g, b)
    }
}

impl From<Lut> for CanvasLut {
    fn from(lut: Lut) -> Self {
        Self::from_lut(lut)
    }
}

impl From<LutId> for CanvasLut {
    fn from(id: LutId) -> Self {
        Self::from_lut_id(id)
    }
}

impl From<[[u8; 3]; 256]> for CanvasLut {
    fn from(table: [[u8; 3]; 256]) -> Self {
        Self::Custom(table)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Contrast {
    black: u16,
    white: u16,
}

impl Default for Contrast {
    fn default() -> Self {
        Self {
            black: 0,
            white: FULL,
        }
    }
}

impl Contrast {
    pub fn from_levels(black: u16, white: u16) -> Self {
        debug_assert!(black < white);
        Self { black, white }
    }

    pub fn levels(self) -> (u16, u16) {
        (self.black, self.white)
    }

    pub fn for_plane(plane: &Plane) -> Self {
        if matches!(
            plane.samples(),
            Samples::Gray8(_) | Samples::Rgb8(_) | Samples::Rgba8(_)
        ) {
            return Self::from_levels(0, 255);
        }
        let (mut black, mut white) = (FULL, 0);
        if !u16_bounds(plane, &mut black, &mut white) {
            return Self::default();
        }
        finalize_u16_bounds(black, white)
    }

    pub fn for_stack(stack: &Stack) -> Self {
        Self::for_channel(stack, 0).unwrap_or_else(|| {
            if let Some((low, high)) = stack.display_range {
                Self::from_levels(low, high)
            } else {
                Self::default()
            }
        })
    }

    pub fn for_channel(stack: &Stack, channel: usize) -> Option<Self> {
        if let Some((low, high)) = stack.display_range {
            return Some(Self::from_levels(low, high));
        }
        let first = stack.plane(channel, 0, 0)?;
        if stack.axes.slices * stack.axes.frames > 1
            && matches!(
                first.samples(),
                Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_)
            )
        {
            let (mut black, mut white) = (FULL, 0);
            for frame in 0..stack.axes.frames {
                for slice in 0..stack.axes.slices {
                    if let Some(plane) = stack.plane(channel, slice, frame) {
                        u16_bounds(plane, &mut black, &mut white);
                    }
                }
            }
            Some(finalize_u16_bounds(black, white))
        } else {
            Some(Self::for_plane(first))
        }
    }

    fn display_gray_u8(self, value: u16) -> u8 {
        if self.white <= self.black {
            return if value >= self.white { 255 } else { 0 };
        }
        let span = u32::from(self.white - self.black);
        let offset = u32::from(value.clamp(self.black, self.white) - self.black);
        ((offset * 255 + span / 2) / span) as u8
    }

    #[cfg(test)]
    fn display_gray(self, value: u16) -> Color32 {
        Color32::from_gray(self.display_gray_u8(value))
    }

    pub fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        ui.horizontal(|ui| {
            let black = ui.add(
                egui::Slider::new(&mut self.black, 0..=self.white.saturating_sub(1)).text("Black"),
            );
            let white = ui.add(
                egui::Slider::new(&mut self.white, self.black.saturating_add(1)..=FULL)
                    .text("White"),
            );
            let reset = ui.button("Reset contrast").clicked();
            if reset {
                *self = Self::default();
            }
            black.changed() || white.changed() || reset
        })
        .inner
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DisplayKey {
    contrast: Contrast,
    lut: CanvasLut,
    threshold: Option<(u64, u64)>,
}

impl DisplayKey {
    fn new(contrast: Contrast, lut: CanvasLut, threshold: Option<(f64, f64)>) -> Self {
        Self {
            contrast,
            lut,
            threshold: threshold.map(|(low, high)| (low.to_bits(), high.to_bits())),
        }
    }
}

struct SmallDisplayCache {
    key: DisplayKey,
    lut_palette: [Color32; 256],
    u8_table: [Color32; 256],
    rgb_u8: [u8; 256],
}

impl SmallDisplayCache {
    fn build(
        key: DisplayKey,
        contrast: Contrast,
        lut: CanvasLut,
        threshold: Option<(f64, f64)>,
    ) -> Self {
        let table = lut.to_table();
        let lut_palette = std::array::from_fn(|value| {
            let [r, g, b] = table[value];
            Color32::from_rgb(r, g, b)
        });
        let rgb_u8 = std::array::from_fn(|value| contrast.display_gray_u8(value as u16));
        let mut u8_table = std::array::from_fn(|value| lut_palette[usize::from(rgb_u8[value])]);
        if let Some((low, high)) = threshold {
            for (value, entry) in u8_table.iter_mut().enumerate() {
                if (low..=high).contains(&(value as f64)) {
                    *entry = THRESHOLD_COLOR;
                }
            }
        }
        Self {
            key,
            lut_palette,
            u8_table,
            rgb_u8,
        }
    }
}

struct U16DisplayCache {
    key: DisplayKey,
    table: Box<[Color32; 65536]>,
    rgb_u8: Box<[u8; 65536]>,
}

impl U16DisplayCache {
    fn new(
        key: DisplayKey,
        lut_palette: &[Color32; 256],
        contrast: Contrast,
        threshold: Option<(f64, f64)>,
    ) -> Self {
        let table: Box<[Color32; 65536]> = vec![Color32::BLACK; 65536]
            .into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| unreachable!());
        let rgb_u8: Box<[u8; 65536]> = vec![0u8; 65536]
            .into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| unreachable!());
        let mut cache = Self { key, table, rgb_u8 };
        cache.populate(key, lut_palette, contrast, threshold);
        cache
    }

    fn populate(
        &mut self,
        key: DisplayKey,
        lut_palette: &[Color32; 256],
        contrast: Contrast,
        threshold: Option<(f64, f64)>,
    ) {
        self.key = key;
        let (black, white) = contrast.levels();
        if white <= black {
            let split = usize::from(black);
            self.table[..split].fill(lut_palette[0]);
            self.rgb_u8[..split].fill(0);
            self.table[split..].fill(lut_palette[255]);
            self.rgb_u8[split..].fill(255);
        } else {
            let span = u32::from(white - black);
            let half_span = span / 2;
            let black_usize = usize::from(black);
            let white_usize = usize::from(white);
            self.table[..black_usize].fill(lut_palette[0]);
            self.rgb_u8[..black_usize].fill(0);
            for value in black..=white {
                let offset = u32::from(value - black);
                let gray = ((offset * 255 + half_span) / span) as u8;
                self.rgb_u8[usize::from(value)] = gray;
                self.table[usize::from(value)] = lut_palette[usize::from(gray)];
            }
            if white_usize < usize::from(FULL) {
                self.table[white_usize + 1..].fill(lut_palette[255]);
                self.rgb_u8[white_usize + 1..].fill(255);
            }
        }
        if let Some((low, high)) = threshold
            && !low.is_nan()
            && !high.is_nan()
            && low <= high
            && high >= 0.0
            && low <= f64::from(FULL)
        {
            let start = (low.ceil().max(0.0) as u32) as usize;
            let end = (high.floor().min(f64::from(FULL)) as u32) as usize;
            if start <= end {
                self.table[start..=end].fill(THRESHOLD_COLOR);
            }
        }
    }
}

#[derive(Default)]
struct DisplayCache {
    small: Option<SmallDisplayCache>,
    u16: Option<U16DisplayCache>,
}

impl DisplayCache {
    fn ensure(
        &mut self,
        contrast: Contrast,
        lut: impl Into<CanvasLut>,
        threshold: Option<(f64, f64)>,
        needs_u16: bool,
    ) -> (&SmallDisplayCache, Option<&U16DisplayCache>) {
        let lut = lut.into();
        let key = DisplayKey::new(contrast, lut, threshold);
        if self.small.as_ref().is_none_or(|cache| cache.key != key) {
            self.small = Some(SmallDisplayCache::build(key, contrast, lut, threshold));
        }
        let small = self.small.as_ref().expect("small LUT cache initialized");
        let u16_cache = if needs_u16 {
            let cache = match &mut self.u16 {
                Some(cache) => {
                    if cache.key != key {
                        cache.populate(key, &small.lut_palette, contrast, threshold);
                    }
                    cache
                }
                slot @ None => slot.insert(U16DisplayCache::new(
                    key,
                    &small.lut_palette,
                    contrast,
                    threshold,
                )),
            };
            Some(&*cache)
        } else {
            None
        };
        (small, u16_cache)
    }
}

#[derive(Default)]
pub struct Canvas {
    tiles: Vec<TextureHandle>,
    tile_buffers: Vec<Arc<ColorImage>>,
    display_cache: DisplayCache,
    composite_caches: Vec<DisplayCache>,
    zoom: f32,
    pan: Vec2,
    scale: f32,
    fit_scale: f32,
    rectangle_tool: bool,
    rectangle_suppressed: bool,
    pan_tool: bool,
    wheel_zooms: bool,
    drag: Option<RectangleDrag>,
    edit_selection: bool,
}

type Position = (u32, u32);

struct RectangleDrag {
    start: Position,
    end: Position,
    moving: Option<RectRoi>,
}

impl RectangleDrag {
    fn roi(&self, size: Vec2) -> RectRoi {
        if let Some(roi) = self.moving {
            let width = roi.x1 - roi.x0;
            let height = roi.y1 - roi.y0;
            let x = (i64::from(roi.x0) + i64::from(self.end.0) - i64::from(self.start.0))
                .clamp(0, i64::from(size.x as u32 - width)) as u32;
            let y = (i64::from(roi.y0) + i64::from(self.end.1) - i64::from(self.start.1))
                .clamp(0, i64::from(size.y as u32 - height)) as u32;
            RectRoi {
                x0: x,
                y0: y,
                x1: x + width,
                y1: y + height,
            }
        } else {
            inclusive_pixels(self.start, self.end)
        }
    }
}

pub struct CanvasOutput {
    pub probe: Option<(u32, u32, Pixel)>,
    pub selection: Option<RectRoi>,
    pub clicked: bool,
    pub image: Rect,
    pub viewport: Rect,
}

impl Canvas {
    pub fn set_tools(&mut self, rectangle: bool, pan: bool, wheel_zooms: bool) {
        self.edit_selection = true;
        self.pan_tool = pan;
        self.wheel_zooms = wheel_zooms;
        if self.rectangle_tool != rectangle {
            self.drag = None;
            self.rectangle_tool = rectangle;
        }
    }

    pub fn set_rectangle_suppressed(&mut self, suppressed: bool) {
        self.rectangle_suppressed = suppressed;
    }

    pub fn cancel_rectangle_drag(&mut self) {
        self.drag = None;
    }

    pub fn zoom(&mut self, factor: f32) {
        if self.zoom == 0.0 {
            self.fit();
        }
        let previous = self.zoom;
        self.zoom = (self.zoom * factor).clamp(0.25, 128.0);
        let applied = self.zoom / previous;
        self.pan *= applied;
        if self.fit_scale > 0.0 {
            self.scale = self.zoom * self.fit_scale;
        } else if self.scale > 0.0 {
            self.scale *= applied;
        }
    }

    pub fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.selectable_label(!self.rectangle_tool, "Pan").clicked() {
                self.rectangle_tool = false;
                self.drag = None;
            }
            if ui
                .selectable_label(self.rectangle_tool, "Rectangle ROI")
                .clicked()
            {
                self.rectangle_tool = true;
            }
            if ui.button("Fit").clicked() {
                self.fit();
            }
            ui.label(if self.rectangle_tool {
                "Drag to select · scroll to zoom"
            } else {
                "Drag to pan · scroll to zoom"
            });
        });
    }

    pub fn fit(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.drag = None;
        if self.fit_scale > 0.0 {
            self.scale = self.fit_scale;
        }
    }

    pub fn prepare_scale(&mut self, plane: &Plane, available: Vec2) {
        let size = vec2(plane.width() as f32, plane.height() as f32);
        if size.x <= 0.0 || size.y <= 0.0 || available.x <= 0.0 || available.y <= 0.0 {
            self.fit_scale = 0.0;
            self.scale = 0.0;
            return;
        }
        let fit_scale = (available.x / size.x).min(available.y / size.y).max(0.0);
        self.fit_scale = fit_scale;
        if self.zoom == 0.0 {
            self.fit();
        }
        self.scale = self.zoom * fit_scale;
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn update_display(&mut self, ctx: &egui::Context, plane: &Plane, contrast: Contrast) {
        self.update_display_with(ctx, plane, contrast, Lut::Gray, None);
    }

    pub fn update_display_with(
        &mut self,
        ctx: &egui::Context,
        plane: &Plane,
        contrast: Contrast,
        lut: impl Into<CanvasLut>,
        threshold: Option<(f64, f64)>,
    ) {
        let size = [plane.width() as usize, plane.height() as usize];
        if size[0] == 0 || size[1] == 0 {
            self.tiles.clear();
            self.tile_buffers.clear();
            return;
        }
        let max_side = ctx.input(|input| input.max_texture_side).max(1);
        let float_range = plane_float_range(plane);
        let needs_u16 = matches!(
            plane.samples(),
            Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_)
        );
        let (small, u16_cache) = self
            .display_cache
            .ensure(contrast, lut, threshold, needs_u16);
        let mut tile_count = 0;
        for (index, ([x, y], [width, height])) in tiles(size, max_side).enumerate() {
            tile_count = index + 1;
            let pixels = tile_pixels_mut(&mut self.tile_buffers, index, width, height);
            fill_tile_pixels::<false>(
                pixels,
                plane,
                x,
                y,
                width,
                height,
                size[0],
                contrast,
                threshold,
                float_range,
                small,
                u16_cache,
            );
            upload_tile(&mut self.tiles, &self.tile_buffers, ctx, index);
        }
        self.tiles.truncate(tile_count);
        self.tile_buffers.truncate(tile_count);
    }

    #[allow(dead_code)]
    pub fn update_display_with_table(
        &mut self,
        ctx: &egui::Context,
        plane: &Plane,
        contrast: Contrast,
        table: &[[u8; 3]; 256],
        threshold: Option<(f64, f64)>,
    ) {
        self.update_display_with(ctx, plane, contrast, CanvasLut::Custom(*table), threshold);
    }

    #[cfg(test)]
    pub fn update_composite_display(
        &mut self,
        ctx: &egui::Context,
        channels: &[(&Plane, Contrast, Lut)],
    ) {
        let converted: Vec<(&Plane, Contrast, CanvasLut)> = channels
            .iter()
            .map(|&(plane, contrast, lut)| (plane, contrast, CanvasLut::from_lut(lut)))
            .collect();
        self.update_composite_display_luts(ctx, &converted);
    }

    pub fn update_composite_display_luts(
        &mut self,
        ctx: &egui::Context,
        channels: &[(&Plane, Contrast, CanvasLut)],
    ) {
        let Some(&(first, _, _)) = channels.first() else {
            return;
        };
        if let &[(plane, contrast, lut)] = channels {
            self.update_display_with(ctx, plane, contrast, lut, None);
            return;
        }
        let size = [first.width() as usize, first.height() as usize];
        if size[0] == 0 || size[1] == 0 {
            self.tiles.clear();
            self.tile_buffers.clear();
            return;
        }
        let max_side = ctx.input(|input| input.max_texture_side).max(1);
        let float_ranges: Vec<_> = channels
            .iter()
            .map(|&(plane, _, _)| plane_float_range(plane))
            .collect();
        self.composite_caches
            .resize_with(channels.len(), DisplayCache::default);
        let tables: Vec<_> = channels
            .iter()
            .zip(self.composite_caches.iter_mut())
            .map(|(&(plane, contrast, lut), cache)| {
                let needs_u16 = matches!(
                    plane.samples(),
                    Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_)
                );
                cache.ensure(contrast, lut, None, needs_u16)
            })
            .collect();
        let mut tile_count = 0;
        for (index, ([x, y], [width, height])) in tiles(size, max_side).enumerate() {
            tile_count = index + 1;
            let pixels = tile_pixels_mut(&mut self.tile_buffers, index, width, height);
            let (plane0, contrast0, _) = channels[0];
            let (small0, u16_cache0) = tables[0];
            fill_tile_pixels::<false>(
                pixels,
                plane0,
                x,
                y,
                width,
                height,
                size[0],
                contrast0,
                None,
                float_ranges[0],
                small0,
                u16_cache0,
            );
            for ((&(plane, contrast, _), &float_range), &(small, u16_cache)) in channels[1..]
                .iter()
                .zip(&float_ranges[1..])
                .zip(&tables[1..])
            {
                if plane.width() != first.width() || plane.height() != first.height() {
                    continue;
                }
                fill_tile_pixels::<true>(
                    pixels,
                    plane,
                    x,
                    y,
                    width,
                    height,
                    size[0],
                    contrast,
                    None,
                    float_range,
                    small,
                    u16_cache,
                );
            }
            upload_tile(&mut self.tiles, &self.tile_buffers, ctx, index);
        }
        self.tiles.truncate(tile_count);
        self.tile_buffers.truncate(tile_count);
    }

    pub fn update_black_display(&mut self, ctx: &egui::Context, width: usize, height: usize) {
        if width == 0 || height == 0 {
            self.tiles.clear();
            self.tile_buffers.clear();
            return;
        }
        let size = [width, height];
        let max_side = ctx.input(|input| input.max_texture_side).max(1);
        let mut tile_count = 0;
        for (index, (_, [tile_w, tile_h])) in tiles(size, max_side).enumerate() {
            tile_count = index + 1;
            let pixels = tile_pixels_mut(&mut self.tile_buffers, index, tile_w, tile_h);
            pixels.fill(Color32::BLACK);
            upload_tile(&mut self.tiles, &self.tile_buffers, ctx, index);
        }
        self.tiles.truncate(tile_count);
        self.tile_buffers.truncate(tile_count);
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        plane: &Plane,
        selection: Option<RectRoi>,
    ) -> CanvasOutput {
        let line = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let available = vec2(
            ui.available_width().max(1.0),
            (ui.available_height() - 3.0 * line - 8.0).max(1.0),
        );
        self.show_in(ui, plane, selection, available)
    }

    pub fn show_in(
        &mut self,
        ui: &mut egui::Ui,
        plane: &Plane,
        selection: Option<RectRoi>,
        available: Vec2,
    ) -> CanvasOutput {
        let size = vec2(plane.width() as f32, plane.height() as f32);
        let (viewport, mut response) = ui.allocate_exact_size(available, Sense::click_and_drag());
        if self.rectangle_tool {
            response = response.on_hover_cursor(egui::CursorIcon::Crosshair);
        }
        let fit_scale = if size.x > 0.0 && size.y > 0.0 {
            (viewport.width() / size.x)
                .min(viewport.height() / size.y)
                .max(0.0)
        } else {
            0.0
        };
        self.fit_scale = fit_scale;
        if self.zoom == 0.0 {
            self.fit();
        }
        let old_scale = self.zoom * fit_scale;
        let pointer = ui
            .input(|input| input.pointer.hover_pos())
            .filter(|&point| viewport.contains(point));
        if let Some(pointer) = pointer {
            let (wheel, pinch) = ui.input(|input| {
                let scroll = input
                    .events
                    .iter()
                    .filter_map(|event| {
                        if let egui::Event::MouseWheel {
                            delta,
                            unit,
                            modifiers,
                            ..
                        } = event
                        {
                            if modifiers.ctrl
                                || (self.edit_selection && !self.wheel_zooms && !modifiers.shift)
                            {
                                return None;
                            }
                            Some(
                                delta.y
                                    * match unit {
                                        egui::MouseWheelUnit::Point => 0.012,
                                        egui::MouseWheelUnit::Line => 0.18,
                                        egui::MouseWheelUnit::Page => 0.5,
                                    },
                            )
                        } else {
                            None
                        }
                    })
                    .sum::<f32>();
                (scroll, input.zoom_delta())
            });
            self.zoom = (self.zoom * wheel.clamp(-4.0, 4.0).exp() * pinch).clamp(0.25, 128.0);
            if old_scale > 0.0 {
                let offset = pointer - viewport.center();
                self.pan = offset + (self.pan - offset) * (self.zoom * fit_scale / old_scale);
            }
        }
        if !self.rectangle_tool && (!self.edit_selection || self.pan_tool) {
            self.pan += response.drag_delta();
        }
        self.scale = self.zoom * fit_scale;
        if (self.scale - old_scale).abs() > f32::EPSILON {
            ui.ctx().request_repaint();
        }
        let image = Rect::from_center_size(viewport.center() + self.pan, size * self.scale);
        let completed = if self.rectangle_tool && !self.rectangle_suppressed {
            self.rectangle_input(ui, image, viewport, size, selection)
        } else {
            None
        };
        let painter = ui.painter_at(viewport);
        painter.rect_filled(viewport, 0.0, Color32::from_gray(26));
        if matches!(plane.samples(), Samples::Rgba8(_) | Samples::Rgba16(_)) {
            let visible_image = image.intersect(viewport);
            if visible_image.is_positive() {
                paint_alpha_checkerboard(&ui.painter_at(visible_image), visible_image);
            }
        }
        let max_side = ui.input(|input| input.max_texture_side);
        let dims = [plane.width() as usize, plane.height() as usize];
        for (texture, ([x, y], [width, height])) in self.tiles.iter().zip(tiles(dims, max_side)) {
            let origin = image.min + vec2(x as f32, y as f32) * self.scale;
            let rect = Rect::from_min_size(origin, vec2(width as f32, height as f32) * self.scale);
            if rect.intersects(viewport) {
                painter.image(texture.id(), rect, UV, Color32::WHITE);
            }
        }
        if image.intersects(viewport) {
            ui.interact(
                image.intersect(viewport),
                response.id.with("source image"),
                Sense::hover(),
            )
            .widget_info(|| WidgetInfo::labeled(Role::Image, true, "TIFF image"));
        }
        let visible_roi = if self.rectangle_suppressed {
            selection
        } else {
            self.drag
                .as_ref()
                .map(|drag| drag.roi(size))
                .or(completed)
                .or(selection)
        };
        if let Some(roi) = visible_roi {
            self.paint_rectangle_roi(ui, &painter, image, viewport, response.id, roi);
        }
        let probe = pointer
            .and_then(|point| source_coordinate(image, size, point))
            .and_then(|(x, y)| plane.sample(x, y).map(|value| (x, y, value)));
        CanvasOutput {
            probe,
            selection: completed,
            clicked: response.clicked(),
            image,
            viewport,
        }
    }

    pub fn handle_rectangle_input(
        &mut self,
        ui: &egui::Ui,
        image: Rect,
        viewport: Rect,
        plane: &Plane,
        selection: Option<RectRoi>,
    ) -> Option<RectRoi> {
        if !self.rectangle_tool {
            return None;
        }
        let size = vec2(plane.width() as f32, plane.height() as f32);
        let completed = self.rectangle_input(ui, image, viewport, size, selection);
        let visible_roi = self.drag.as_ref().map(|drag| drag.roi(size)).or(completed);
        if let Some(roi) = visible_roi {
            let painter = ui.painter_at(viewport);
            self.paint_rectangle_roi(
                ui,
                &painter,
                image,
                viewport,
                ui.scope_id().with("deferred rectangle selection"),
                roi,
            );
        }
        completed
    }

    fn paint_rectangle_roi(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        image: Rect,
        viewport: Rect,
        widget_id: egui::Id,
        roi: RectRoi,
    ) {
        let outline = Rect::from_min_max(
            image.min + vec2(roi.x0 as f32, roi.y0 as f32) * self.scale,
            image.min + vec2(roi.x1 as f32, roi.y1 as f32) * self.scale,
        );
        let visible = outline.intersect(viewport);
        if visible.is_positive() {
            painter.rect_stroke(
                outline,
                0.0,
                Stroke::new(3.0, Color32::BLACK),
                StrokeKind::Middle,
            );
            if self.edit_selection && self.rectangle_tool {
                for corner in [
                    outline.left_top(),
                    outline.right_top(),
                    outline.left_bottom(),
                    outline.right_bottom(),
                ] {
                    let handle = Rect::from_center_size(corner, Vec2::splat(5.0));
                    painter.rect_filled(handle, 0.0, Color32::YELLOW);
                    painter.rect_stroke(
                        handle,
                        0.0,
                        Stroke::new(1.0, Color32::BLACK),
                        StrokeKind::Inside,
                    );
                }
            }
            painter.rect_stroke(
                outline,
                0.0,
                Stroke::new(1.5, Color32::YELLOW),
                StrokeKind::Middle,
            );
            ui.interact(
                visible,
                widget_id.with("rectangle selection"),
                Sense::hover(),
            )
            .widget_info(|| WidgetInfo::labeled(Role::Image, true, "Rectangle selection"));
        }
    }

    fn rectangle_input(
        &mut self,
        ui: &egui::Ui,
        image: Rect,
        viewport: Rect,
        size: Vec2,
        selection: Option<RectRoi>,
    ) -> Option<RectRoi> {
        let mut completed = None;
        ui.input(|input| {
            for event in &input.events {
                match event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: true,
                        ..
                    } => {
                        self.drag = viewport
                            .contains(*pos)
                            .then(|| source_coordinate(image, size, *pos))
                            .flatten()
                            .map(|start| {
                                if self.edit_selection
                                    && let Some(roi) = selection
                                {
                                    let scale = image.width() / size.x;
                                    for (x, opposite_x) in [(roi.x0, roi.x1 - 1), (roi.x1, roi.x0)]
                                    {
                                        for (y, opposite_y) in
                                            [(roi.y0, roi.y1 - 1), (roi.y1, roi.y0)]
                                        {
                                            let handle =
                                                image.min + vec2(x as f32, y as f32) * scale;
                                            if handle.distance(*pos) <= 6.0 {
                                                let end_x = if x == roi.x1 { x - 1 } else { x };
                                                let end_y = if y == roi.y1 { y - 1 } else { y };
                                                return RectangleDrag {
                                                    start: (opposite_x, opposite_y),
                                                    end: (end_x, end_y),
                                                    moving: None,
                                                };
                                            }
                                        }
                                    }
                                    if (roi.x0..roi.x1).contains(&start.0)
                                        && (roi.y0..roi.y1).contains(&start.1)
                                    {
                                        return RectangleDrag {
                                            start,
                                            end: start,
                                            moving: Some(roi),
                                        };
                                    }
                                }
                                RectangleDrag {
                                    start,
                                    end: start,
                                    moving: None,
                                }
                            });
                    }
                    Event::PointerMoved(pos) => {
                        if let Some(drag) = &mut self.drag {
                            drag.end =
                                edge_pixel(image, size, pos.clamp(viewport.min, viewport.max));
                        }
                    }
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: false,
                        ..
                    } => {
                        if let Some(mut drag) = self.drag.take() {
                            drag.end =
                                edge_pixel(image, size, pos.clamp(viewport.min, viewport.max));
                            completed = Some(drag.roi(size));
                        }
                    }
                    Event::WindowFocused(false)
                    | Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    } => {
                        self.drag = None;
                    }
                    _ => {}
                }
            }
        });
        completed
    }
}

fn u16_bounds(plane: &Plane, black: &mut u16, white: &mut u16) -> bool {
    match plane.samples() {
        Samples::Gray16(pixels) | Samples::Rgb16(pixels) => {
            for &sample in pixels {
                *black = (*black).min(sample);
                *white = (*white).max(sample);
            }
            true
        }
        Samples::Rgba16(pixels) => {
            for px in pixels.as_chunks::<4>().0 {
                for &sample in &px[..3] {
                    *black = (*black).min(sample);
                    *white = (*white).max(sample);
                }
            }
            true
        }
        _ => false,
    }
}

fn finalize_u16_bounds(black: u16, white: u16) -> Contrast {
    if black < white {
        Contrast { black, white }
    } else if white != 0 && black == white {
        Contrast { black: 0, white }
    } else {
        Contrast::default()
    }
}

fn paint_alpha_checkerboard(painter: &egui::Painter, rect: Rect) {
    const DARK: Color32 = Color32::from_gray(52);
    const LIGHT: Color32 = Color32::from_gray(78);
    let cell = (rect.width().max(rect.height()) / 256.0).max(12.0);
    painter.rect_filled(rect, 0.0, DARK);
    let cols = (rect.width() / cell).ceil() as usize;
    let rows = (rect.height() / cell).ceil() as usize;
    let mut mesh = egui::Mesh::default();
    for row in 0..rows {
        let y0 = rect.min.y + row as f32 * cell;
        let y1 = (y0 + cell).min(rect.max.y);
        for col in (row % 2..cols).step_by(2) {
            let x0 = rect.min.x + col as f32 * cell;
            let x1 = (x0 + cell).min(rect.max.x);
            mesh.add_colored_rect(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), LIGHT);
        }
    }
    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
}

fn plane_float_range(plane: &Plane) -> (f64, f64) {
    match plane.samples() {
        Samples::Gray32(values) => {
            let (min, max) = values
                .iter()
                .copied()
                .filter(|value| value.is_finite())
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), value| {
                    (min.min(value), max.max(value))
                });
            if min < max {
                (f64::from(min), f64::from(max))
            } else {
                (0.0, 1.0)
            }
        }
        _ => (0.0, 1.0),
    }
}

fn tile_pixels_mut(
    tile_buffers: &mut Vec<Arc<ColorImage>>,
    index: usize,
    width: usize,
    height: usize,
) -> &mut [Color32] {
    if index >= tile_buffers.len() {
        tile_buffers.push(Arc::new(ColorImage::new(
            [width, height],
            vec![Color32::TRANSPARENT; width * height],
        )));
    } else if Arc::get_mut(&mut tile_buffers[index]).is_none() {
        tile_buffers[index] = Arc::new(ColorImage::new(
            [width, height],
            vec![Color32::TRANSPARENT; width * height],
        ));
    }
    let existing = Arc::get_mut(&mut tile_buffers[index]).expect("unique tile buffer");
    if existing.size != [width, height] {
        existing.size = [width, height];
        existing.source_size = vec2(width as f32, height as f32);
    }
    if existing.pixels.len() != width * height {
        existing.pixels.resize(width * height, Color32::TRANSPARENT);
    }
    &mut existing.pixels
}

fn upload_tile(
    tiles: &mut Vec<TextureHandle>,
    tile_buffers: &[Arc<ColorImage>],
    ctx: &egui::Context,
    index: usize,
) {
    let data = ImageData::Color(Arc::clone(&tile_buffers[index]));
    if let Some(texture) = tiles.get_mut(index) {
        texture.set(data, TextureOptions::NEAREST);
    } else {
        tiles.push(ctx.load_texture("TIFF display", data, TextureOptions::NEAREST));
    }
}

#[inline]
fn write_or_blend<const BLEND: bool>(dst: &mut Color32, color: Color32) {
    if BLEND {
        *dst = Color32::from_rgb(
            dst.r().saturating_add(color.r()),
            dst.g().saturating_add(color.g()),
            dst.b().saturating_add(color.b()),
        );
    } else {
        *dst = color;
    }
}

#[inline]
fn rgb_in_threshold(r: f64, g: f64, b: f64, threshold: Option<(f64, f64)>) -> bool {
    threshold.is_some_and(|(low, high)| (low..=high).contains(&((r + g + b) / 3.0)))
}

#[allow(clippy::too_many_arguments)]
fn fill_tile_pixels<const BLEND: bool>(
    pixels: &mut [Color32],
    plane: &Plane,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    plane_width: usize,
    contrast: Contrast,
    threshold: Option<(f64, f64)>,
    float_range: (f64, f64),
    small: &SmallDisplayCache,
    u16_cache: Option<&U16DisplayCache>,
) {
    match plane.samples() {
        Samples::Gray8(values) => {
            let table = &small.u8_table;
            fill_tile_rows(
                pixels,
                values,
                1,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &s) in dst.iter_mut().zip(src) {
                        write_or_blend::<BLEND>(d, table[usize::from(s)]);
                    }
                },
            );
        }
        Samples::Gray16(values) => {
            let table = &u16_cache
                .expect("u16 LUT cache initialized for Gray16")
                .table;
            fill_tile_rows(
                pixels,
                values,
                1,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &s) in dst.iter_mut().zip(src) {
                        write_or_blend::<BLEND>(d, table[usize::from(s)]);
                    }
                },
            );
        }
        Samples::Gray32(values) => {
            let (float_min, float_max) = float_range;
            let float_span = float_max - float_min;
            let lut_palette = &small.lut_palette;
            fill_tile_rows(
                pixels,
                values,
                1,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &value) in dst.iter_mut().zip(src) {
                        let color = if let Some((low, high)) = threshold
                            && !low.is_nan()
                            && !high.is_nan()
                            && value.is_finite()
                            && (low..=high).contains(&f64::from(value))
                        {
                            THRESHOLD_COLOR
                        } else if value.is_nan() {
                            lut_palette[0]
                        } else if float_span <= 0.0 || !float_span.is_finite() {
                            lut_palette[usize::from(contrast.display_gray_u8(0))]
                        } else {
                            let scaled = (f64::from(value) - float_min) / float_span;
                            let level = (scaled.clamp(0.0, 1.0) * f64::from(FULL)) as u16;
                            lut_palette[usize::from(contrast.display_gray_u8(level))]
                        };
                        write_or_blend::<BLEND>(d, color);
                    }
                },
            );
        }
        Samples::Rgb8(values) => {
            let rgb_u8 = &small.rgb_u8;
            fill_tile_rows(
                pixels,
                values,
                3,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &[r, g, b]) in dst.iter_mut().zip(src.as_chunks::<3>().0) {
                        let color = if rgb_in_threshold(
                            f64::from(r),
                            f64::from(g),
                            f64::from(b),
                            threshold,
                        ) {
                            THRESHOLD_COLOR
                        } else {
                            Color32::from_rgb(
                                rgb_u8[usize::from(r)],
                                rgb_u8[usize::from(g)],
                                rgb_u8[usize::from(b)],
                            )
                        };
                        write_or_blend::<BLEND>(d, color);
                    }
                },
            );
        }
        Samples::Rgb16(values) => {
            let rgb_u8 = &u16_cache
                .expect("u16 contrast cache initialized for Rgb16")
                .rgb_u8;
            fill_tile_rows(
                pixels,
                values,
                3,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &[r, g, b]) in dst.iter_mut().zip(src.as_chunks::<3>().0) {
                        let color = if rgb_in_threshold(
                            f64::from(r),
                            f64::from(g),
                            f64::from(b),
                            threshold,
                        ) {
                            THRESHOLD_COLOR
                        } else {
                            Color32::from_rgb(
                                rgb_u8[usize::from(r)],
                                rgb_u8[usize::from(g)],
                                rgb_u8[usize::from(b)],
                            )
                        };
                        write_or_blend::<BLEND>(d, color);
                    }
                },
            );
        }
        Samples::Rgba8(values) => {
            let rgb_u8 = &small.rgb_u8;
            fill_tile_rows(
                pixels,
                values,
                4,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &[r, g, b, a]) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                        let color = if rgb_in_threshold(
                            f64::from(r),
                            f64::from(g),
                            f64::from(b),
                            threshold,
                        ) {
                            THRESHOLD_COLOR
                        } else {
                            Color32::from_rgba_unmultiplied(
                                rgb_u8[usize::from(r)],
                                rgb_u8[usize::from(g)],
                                rgb_u8[usize::from(b)],
                                a,
                            )
                        };
                        write_or_blend::<BLEND>(d, color);
                    }
                },
            );
        }
        Samples::Rgba16(values) => {
            let rgb_u8 = &u16_cache
                .expect("u16 contrast cache initialized for Rgba16")
                .rgb_u8;
            fill_tile_rows(
                pixels,
                values,
                4,
                x,
                y,
                width,
                height,
                plane_width,
                |src, dst| {
                    for (d, &[r, g, b, a]) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                        let color = if rgb_in_threshold(
                            f64::from(r),
                            f64::from(g),
                            f64::from(b),
                            threshold,
                        ) {
                            THRESHOLD_COLOR
                        } else {
                            let a8 = ((u32::from(a) * 255 + 32767) / 65535) as u8;
                            Color32::from_rgba_unmultiplied(
                                rgb_u8[usize::from(r)],
                                rgb_u8[usize::from(g)],
                                rgb_u8[usize::from(b)],
                                a8,
                            )
                        };
                        write_or_blend::<BLEND>(d, color);
                    }
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_tile_rows<S>(
    pixels: &mut [Color32],
    values: &[S],
    stride: usize,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    plane_width: usize,
    mut map_row: impl FnMut(&[S], &mut [Color32]),
) {
    for (row_idx, row) in (y..y + height).enumerate() {
        let src_start = (row * plane_width + x) * stride;
        let src = &values[src_start..src_start + width * stride];
        let dst_start = row_idx * width;
        let dst = &mut pixels[dst_start..dst_start + width];
        map_row(src, dst);
    }
}

fn tiles(
    [width, height]: [usize; 2],
    max_side: usize,
) -> impl Iterator<Item = ([usize; 2], [usize; 2])> {
    let side = max_side.max(1);
    (0..height).step_by(side).flat_map(move |y| {
        (0..width)
            .step_by(side)
            .map(move |x| ([x, y], [(width - x).min(side), (height - y).min(side)]))
    })
}

fn source_coordinate(image: Rect, size: Vec2, point: Pos2) -> Option<Position> {
    if size.x <= 0.0
        || size.y <= 0.0
        || !image.is_positive()
        || point.x < image.min.x
        || point.x >= image.max.x
        || point.y < image.min.y
        || point.y >= image.max.y
    {
        return None;
    }
    Some(edge_pixel(image, size, point))
}

fn edge_pixel(image: Rect, size: Vec2, point: Pos2) -> Position {
    if size.x <= 0.0 || size.y <= 0.0 || !image.is_positive() {
        return (0, 0);
    }
    let position =
        ((point - image.min) / image.size() * size).clamp(Vec2::ZERO, size - Vec2::splat(1.0));
    (position.x as u32, position.y as u32)
}

fn inclusive_pixels((start_x, start_y): Position, (end_x, end_y): Position) -> RectRoi {
    RectRoi {
        x0: start_x.min(end_x),
        y0: start_y.min(end_y),
        x1: start_x.max(end_x) + 1,
        y1: start_y.max(end_y) + 1,
    }
}

#[cfg(test)]
pub fn render_composite_plane_rgb8(
    width: u32,
    height: u32,
    channels: &[(&Plane, Contrast, Lut)],
) -> Plane {
    let converted: Vec<(&Plane, Contrast, CanvasLut)> = channels
        .iter()
        .map(|&(plane, contrast, lut)| (plane, contrast, CanvasLut::from_lut(lut)))
        .collect();
    render_composite_plane_rgb8_luts(width, height, &converted)
}

#[allow(dead_code)]
pub fn render_composite_plane_rgb8_luts(
    width: u32,
    height: u32,
    channels: &[(&Plane, Contrast, CanvasLut)],
) -> Plane {
    let safe_w = width.max(1);
    let safe_h = height.max(1);
    let w = safe_w as usize;
    let h = safe_h as usize;
    let mut pixels = vec![Color32::BLACK; w * h];
    let mut cache = DisplayCache::default();
    if width > 0 && height > 0 {
        for (index, &(plane, contrast, lut)) in channels.iter().enumerate() {
            if plane.width() != width || plane.height() != height {
                continue;
            }
            let float_range = plane_float_range(plane);
            let needs_u16 = matches!(
                plane.samples(),
                Samples::Gray16(_) | Samples::Rgb16(_) | Samples::Rgba16(_)
            );
            let (small, u16_cache) = cache.ensure(contrast, lut, None, needs_u16);
            if index == 0 {
                fill_tile_pixels::<false>(
                    &mut pixels,
                    plane,
                    0,
                    0,
                    w,
                    h,
                    w,
                    contrast,
                    None,
                    float_range,
                    small,
                    u16_cache,
                );
            } else {
                fill_tile_pixels::<true>(
                    &mut pixels,
                    plane,
                    0,
                    0,
                    w,
                    h,
                    w,
                    contrast,
                    None,
                    float_range,
                    small,
                    u16_cache,
                );
            }
        }
    }
    let mut rgb = Vec::with_capacity(w * h * 3);
    for color in pixels {
        rgb.push(color.r());
        rgb.push(color.g());
        rgb.push(color.b());
    }
    Plane::from_samples(safe_w, safe_h, Samples::Rgb8(rgb)).expect("valid Rgb8 plane")
}

/// Visual grid style for non-destructive canvas grid overlays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(dead_code)]
pub enum CanvasGridStyle {
    #[default]
    Lines,
    Crosses,
    Points,
    HorizontalLines,
}

/// Non-destructive vector/HUD overlay primitive rendered over a displayed image rectangle.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant, dead_code)]
pub enum CanvasOverlayItem {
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
    ScaleBar {
        options: ScaleBarOptions,
        pixel_width: f64,
        unit: String,
    },
    CalibrationBar {
        min: f64,
        max: f64,
        location: Anchor,
        lut: CanvasLut,
    },
    Grid {
        style: CanvasGridStyle,
        area_per_point: f64,
        color: [u8; 3],
    },
}

/// Render non-destructive overlays scaled cleanly from image coordinates `(0..img_w, 0..img_h)` to `rect`.
#[allow(dead_code)]
pub fn draw_canvas_overlays(
    painter: &egui::Painter,
    rect: Rect,
    img_w: u32,
    img_h: u32,
    items: &[CanvasOverlayItem],
    show_labels: bool,
) {
    if img_w == 0 || img_h == 0 || !rect.is_positive() || items.is_empty() {
        return;
    }
    let sx = rect.width() / img_w as f32;
    let sy = rect.height() / img_h as f32;
    let uniform_scale = sx.min(sy);
    let edge = |x: f64, y: f64| -> Pos2 { rect.min + vec2(x as f32 * sx, y as f32 * sy) };
    let center = |[x, y]: Point| -> Pos2 { edge(f64::from(x) + 0.5, f64::from(y) + 0.5) };

    for item in items {
        match item {
            CanvasOverlayItem::Roi {
                selection,
                stroke,
                width,
                fill,
                label,
            } => {
                let stroke_color = Color32::from_rgb(stroke[0], stroke[1], stroke[2]);
                let stroke_w = ((*width).max(1) as f32 * uniform_scale.clamp(0.75, 2.5)).max(1.0);
                let line_stroke = Stroke::new(stroke_w, stroke_color);
                let fill_color = fill
                    .filter(|rgba| rgba[3] > 0)
                    .map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a));

                draw_overlay_selection(
                    painter,
                    rect,
                    selection,
                    line_stroke,
                    fill_color,
                    show_labels,
                    &edge,
                    &center,
                );

                if show_labels
                    && let Some(text) = label.as_deref()
                    && !text.is_empty()
                    && let Some(bounds) = selection.bounds()
                {
                    let anchor_pt = edge(f64::from(bounds.x0), f64::from(bounds.y0));
                    draw_overlay_label_pill(painter, rect, anchor_pt, text, stroke_color);
                }
            }
            CanvasOverlayItem::Text {
                pos,
                text,
                scale,
                color,
            } => {
                if !pos[0].is_finite() || !pos[1].is_finite() || text.is_empty() {
                    continue;
                }
                let p = edge(pos[0], pos[1]);
                let font_px =
                    ((*scale).max(1) as f32 * 7.0 * uniform_scale.clamp(0.5, 4.0)).clamp(8.0, 96.0);
                painter.text(
                    p,
                    Align2::LEFT_TOP,
                    text,
                    FontId::proportional(font_px),
                    Color32::from_rgb(color[0], color[1], color[2]),
                );
            }
            CanvasOverlayItem::Arrow {
                start,
                end,
                width,
                head_size,
                color,
            } => {
                if !start[0].is_finite()
                    || !start[1].is_finite()
                    || !end[0].is_finite()
                    || !end[1].is_finite()
                {
                    continue;
                }
                let p0 = edge(start[0], start[1]);
                let p1 = edge(end[0], end[1]);
                let col = Color32::from_rgb(color[0], color[1], color[2]);
                let stroke_w = ((*width).max(1) as f32 * uniform_scale.clamp(0.5, 4.0)).max(1.0);
                let delta = p1 - p0;
                let len = delta.length();
                if len < 1e-3 {
                    painter.circle_filled(p0, (stroke_w * 0.6).max(1.5), col);
                    continue;
                }
                if head_size.is_finite() && *head_size > 0.0 {
                    let h_len = (*head_size as f32 * uniform_scale.max(0.25)).clamp(4.0, len);
                    let dir = delta / len;
                    let perp = vec2(-dir.y, dir.x);
                    let base = p1 - dir * h_len;
                    let h_half = (h_len * 0.45).max(stroke_w * 0.8);
                    painter.line_segment([p0, base], Stroke::new(stroke_w, col));
                    painter.add(egui::Shape::convex_polygon(
                        vec![p1, base + perp * h_half, base - perp * h_half],
                        col,
                        Stroke::NONE,
                    ));
                } else {
                    painter.line_segment([p0, p1], Stroke::new(stroke_w, col));
                }
            }
            CanvasOverlayItem::ScaleBar {
                options,
                pixel_width,
                unit,
            } => {
                draw_overlay_scale_bar(painter, rect, img_w, sx, sy, options, *pixel_width, unit);
            }
            CanvasOverlayItem::CalibrationBar {
                min,
                max,
                location,
                lut,
            } => {
                draw_overlay_calibration_bar(painter, rect, *min, *max, *location, *lut);
            }
            CanvasOverlayItem::Grid {
                style,
                area_per_point,
                color,
            } => {
                draw_overlay_grid(painter, rect, img_w, img_h, *style, *area_per_point, *color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_overlay_selection(
    painter: &egui::Painter,
    rect: Rect,
    selection: &Selection,
    stroke: Stroke,
    fill: Option<Color32>,
    show_labels: bool,
    edge: &dyn Fn(f64, f64) -> Pos2,
    center: &dyn Fn(Point) -> Pos2,
) {
    match selection {
        Selection::Rectangle(roi) => {
            let r = Rect::from_min_max(
                edge(f64::from(roi.x0), f64::from(roi.y0)),
                edge(f64::from(roi.x1), f64::from(roi.y1)),
            );
            if let Some(fill_col) = fill {
                painter.rect_filled(r, 0.0, fill_col);
            }
            painter.rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
        }
        Selection::Ellipse(roi) => {
            let bounds = Rect::from_min_max(
                edge(f64::from(roi.x0), f64::from(roi.y0)),
                edge(f64::from(roi.x1), f64::from(roi.y1)),
            );
            let pts: Vec<Pos2> = (0..64)
                .map(|step| {
                    let angle = step as f32 * std::f32::consts::TAU / 64.0;
                    bounds.center() + vec2(angle.cos(), angle.sin()) * bounds.size() * 0.5
                })
                .collect();
            if let Some(fill_col) = fill {
                painter.add(egui::Shape::convex_polygon(
                    pts.clone(),
                    fill_col,
                    Stroke::NONE,
                ));
            }
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        Selection::Polygon(points) | Selection::Freehand(points) => {
            let pts: Vec<Pos2> = points
                .iter()
                .map(|&[x, y]| edge(f64::from(x), f64::from(y)))
                .collect();
            if pts.len() >= 3 {
                if let Some(fill_col) = fill {
                    fill_screen_polygon(painter, rect, &pts, fill_col);
                }
                painter.add(egui::Shape::closed_line(pts, stroke));
            } else if pts.len() == 2 {
                painter.line_segment([pts[0], pts[1]], stroke);
            }
        }
        Selection::Line([a, b]) => {
            painter.line_segment([center(*a), center(*b)], stroke);
        }
        Selection::Polyline(points) | Selection::Freeline(points) => {
            if points.len() >= 2 {
                painter.add(egui::Shape::line(
                    points.iter().copied().map(center).collect(),
                    stroke,
                ));
            }
        }
        Selection::Point(pt) => {
            let p = center(*pt);
            painter.line_segment([pos2(p.x - 5.0, p.y), pos2(p.x + 5.0, p.y)], stroke);
            painter.line_segment([pos2(p.x, p.y - 5.0), pos2(p.x, p.y + 5.0)], stroke);
        }
        Selection::Angle(points) => {
            let c0 = center(points[0]);
            let c1 = center(points[1]);
            let c2 = center(points[2]);
            painter.line_segment([c1, c0], stroke);
            painter.line_segment([c1, c2], stroke);
            draw_angle_arc(painter, c0, c1, c2, stroke.color);
            if show_labels {
                let deg = Selection::angle_degrees(*points);
                draw_overlay_label_pill(
                    painter,
                    rect,
                    c1 + vec2(8.0, -18.0),
                    &format!("angle={deg:.1}°"),
                    stroke.color,
                );
            }
        }
        Selection::MultiPoint(points) => {
            for (idx, &pt) in points.iter().enumerate() {
                let p = center(pt);
                painter.line_segment([pos2(p.x - 5.0, p.y), pos2(p.x + 5.0, p.y)], stroke);
                painter.line_segment([pos2(p.x, p.y - 5.0), pos2(p.x, p.y + 5.0)], stroke);
                if show_labels {
                    painter.text(
                        p + vec2(6.0, -8.0),
                        Align2::LEFT_CENTER,
                        format!("{}", idx + 1),
                        FontId::proportional(11.0),
                        stroke.color,
                    );
                }
            }
        }
        Selection::Mask { bounds, mask } => {
            let w = bounds.width() as usize;
            let h = bounds.height() as usize;
            if w == 0 || h == 0 || w.checked_mul(h) != Some(mask.len()) {
                return;
            }
            if let Some(fill_col) = fill {
                for ly in 0..h {
                    let y = bounds.y0 + ly as u32;
                    let mut lx = 0usize;
                    while lx < w {
                        if !mask[ly * w + lx] {
                            lx += 1;
                            continue;
                        }
                        let start = lx;
                        while lx < w && mask[ly * w + lx] {
                            lx += 1;
                        }
                        let r = Rect::from_min_max(
                            edge(f64::from(bounds.x0 + start as u32), f64::from(y)),
                            edge(f64::from(bounds.x0 + lx as u32), f64::from(y + 1)),
                        );
                        painter.rect_filled(r, 0.0, fill_col);
                    }
                }
            }
            for ly in 0..h {
                let y = bounds.y0 + ly as u32;
                for lx in 0..w {
                    if !mask[ly * w + lx] {
                        continue;
                    }
                    let x = bounds.x0 + lx as u32;
                    if ly == 0 || !mask[(ly - 1) * w + lx] {
                        painter.line_segment(
                            [
                                edge(f64::from(x), f64::from(y)),
                                edge(f64::from(x + 1), f64::from(y)),
                            ],
                            stroke,
                        );
                    }
                    if ly + 1 == h || !mask[(ly + 1) * w + lx] {
                        painter.line_segment(
                            [
                                edge(f64::from(x), f64::from(y + 1)),
                                edge(f64::from(x + 1), f64::from(y + 1)),
                            ],
                            stroke,
                        );
                    }
                    if lx == 0 || !mask[ly * w + (lx - 1)] {
                        painter.line_segment(
                            [
                                edge(f64::from(x), f64::from(y)),
                                edge(f64::from(x), f64::from(y + 1)),
                            ],
                            stroke,
                        );
                    }
                    if lx + 1 == w || !mask[ly * w + (lx + 1)] {
                        painter.line_segment(
                            [
                                edge(f64::from(x + 1), f64::from(y)),
                                edge(f64::from(x + 1), f64::from(y + 1)),
                            ],
                            stroke,
                        );
                    }
                }
            }
        }
    }
}

fn fill_screen_polygon(painter: &egui::Painter, clip: Rect, pts: &[Pos2], fill: Color32) {
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in pts {
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let y_start = min_y.max(clip.min.y).floor() as i32;
    let y_end = max_y.min(clip.max.y).ceil() as i32;
    if y_end < y_start {
        return;
    }
    let span = (y_end - y_start + 1).max(1);
    let step = ((span as f32) / 1024.0).ceil().max(1.0) as i32;
    let mut intersections = Vec::new();
    let mut y_i = y_start;
    while y_i <= y_end {
        let y = y_i as f32 + 0.5;
        intersections.clear();
        for i in 0..pts.len() {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            if (a.y > y) != (b.y > y) {
                let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
                intersections.push(x);
            }
        }
        intersections.sort_by(f32::total_cmp);
        for pair in intersections.as_chunks::<2>().0 {
            let x0 = pair[0].max(clip.min.x);
            let x1 = pair[1].min(clip.max.x);
            if x1 > x0 {
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(x0, (y - 0.5 * step as f32).max(clip.min.y)),
                        pos2(x1, (y + 0.5 * step as f32).min(clip.max.y)),
                    ),
                    0.0,
                    fill,
                );
            }
        }
        y_i += step;
    }
}

fn draw_angle_arc(painter: &egui::Painter, c0: Pos2, c1: Pos2, c2: Pos2, color: Color32) {
    let v0 = c0 - c1;
    let v2 = c2 - c1;
    let len0 = v0.length();
    let len2 = v2.length();
    if len0 <= 2.0 || len2 <= 2.0 {
        return;
    }
    let a0 = v0.y.atan2(v0.x);
    let a2 = v2.y.atan2(v2.x);
    let mut diff = (a2 - a0).rem_euclid(std::f32::consts::TAU);
    if diff > std::f32::consts::PI {
        diff -= std::f32::consts::TAU;
    }
    let radius = 18.0_f32.min(len0 * 0.45).min(len2 * 0.45);
    if radius < 3.0 || diff.abs() < 1e-3 {
        return;
    }
    let arc_pts: Vec<Pos2> = (0..=20)
        .map(|step| {
            let ang = a0 + diff * (step as f32 / 20.0);
            c1 + vec2(ang.cos(), ang.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(arc_pts, Stroke::new(1.2, color)));
}

fn draw_overlay_label_pill(
    painter: &egui::Painter,
    bounds: Rect,
    pos: Pos2,
    text: &str,
    color: Color32,
) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.5), color);
    let pad = vec2(4.0, 2.0);
    let pill_size = galley.size() + pad * 2.0;
    let min_x = pos
        .x
        .clamp(bounds.min.x, (bounds.max.x - pill_size.x).max(bounds.min.x));
    let min_y = pos
        .y
        .clamp(bounds.min.y, (bounds.max.y - pill_size.y).max(bounds.min.y));
    let pill = Rect::from_min_size(pos2(min_x, min_y), pill_size);
    painter.rect_filled(pill, 2.0, Color32::from_black_alpha(170));
    painter.galley(pill.min + pad, galley, color);
}

fn format_overlay_float(val: f64) -> String {
    if (val - val.round()).abs() < 1e-9 && val.abs() < 1e12 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn anchor_screen_box(bounds: Rect, box_size: Vec2, anchor: Anchor) -> Rect {
    let margin_x = 8.0_f32.min((bounds.width() - box_size.x).max(0.0) * 0.5);
    let margin_y = 8.0_f32.min((bounds.height() - box_size.y).max(0.0) * 0.5);
    let x = match anchor {
        Anchor::TopLeft | Anchor::CenterLeft | Anchor::BottomLeft => bounds.min.x + margin_x,
        Anchor::TopCenter | Anchor::Center | Anchor::BottomCenter => {
            bounds.center().x - box_size.x * 0.5
        }
        Anchor::TopRight | Anchor::CenterRight | Anchor::BottomRight => {
            (bounds.max.x - box_size.x - margin_x).max(bounds.min.x)
        }
    };
    let y = match anchor {
        Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => bounds.min.y + margin_y,
        Anchor::CenterLeft | Anchor::Center | Anchor::CenterRight => {
            bounds.center().y - box_size.y * 0.5
        }
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => {
            (bounds.max.y - box_size.y - margin_y).max(bounds.min.y)
        }
    };
    Rect::from_min_size(pos2(x, y), box_size)
}

#[allow(clippy::too_many_arguments)]
fn draw_overlay_scale_bar(
    painter: &egui::Painter,
    rect: Rect,
    img_w: u32,
    sx: f32,
    sy: f32,
    opts: &ScaleBarOptions,
    pixel_width: f64,
    unit: &str,
) {
    if !opts.width_units.is_finite()
        || opts.width_units <= 0.0
        || opts.height_px == 0
        || !pixel_width.is_finite()
        || pixel_width <= 0.0
    {
        return;
    }
    let bar_img_px = (opts.width_units / pixel_width).clamp(1.0, f64::from(img_w)) as f32;
    let bar_w = (bar_img_px * sx).clamp(4.0, (rect.width() - 8.0).max(4.0));
    let bar_h = ((opts.height_px as f32) * sy).clamp(2.0, (rect.height() - 8.0).max(2.0));
    let fg = Color32::from_rgb(opts.color[0], opts.color[1], opts.color[2]);

    let show_text = !opts.hide_text && opts.font_scale > 0;
    let label = if show_text {
        let num = format_overlay_float(opts.width_units);
        if unit.trim().is_empty() {
            num
        } else {
            format!("{num} {}", unit.trim())
        }
    } else {
        String::new()
    };
    let font_px =
        ((opts.font_scale.max(1) as f32) * 8.0 * sx.min(sy).clamp(0.6, 2.5)).clamp(9.0, 36.0);
    let galley =
        show_text.then(|| painter.layout_no_wrap(label, FontId::proportional(font_px), fg));
    let text_size = galley.as_ref().map_or(Vec2::ZERO, |g| g.size());
    let gap = if show_text { 3.0 } else { 0.0 };
    let pad = if opts.bg_color.is_some() { 5.0 } else { 0.0 };
    let content_w = bar_w.max(text_size.x);
    let content_h = bar_h + if show_text { gap + text_size.y } else { 0.0 };
    let box_rect = anchor_screen_box(
        rect,
        vec2(content_w + pad * 2.0, content_h + pad * 2.0),
        opts.location,
    );

    if let Some([r, g, b]) = opts.bg_color {
        painter.rect_filled(box_rect, 2.0, Color32::from_rgb(r, g, b));
    }
    let bar_x = box_rect.center().x - bar_w * 0.5;
    let bar_y = box_rect.min.y + pad;
    painter.rect_filled(
        Rect::from_min_size(pos2(bar_x, bar_y), vec2(bar_w, bar_h)),
        0.0,
        fg,
    );
    if let Some(galley) = galley {
        let text_x = box_rect.center().x - text_size.x * 0.5;
        let text_y = bar_y + bar_h + gap;
        painter.galley(pos2(text_x, text_y), galley, fg);
    }
}

fn draw_overlay_calibration_bar(
    painter: &egui::Painter,
    rect: Rect,
    min: f64,
    max: f64,
    location: Anchor,
    lut: CanvasLut,
) {
    if !min.is_finite() || !max.is_finite() || rect.width() < 20.0 || rect.height() < 24.0 {
        return;
    }
    let bar_h = (rect.height() * 0.55)
        .clamp(24.0, 200.0)
        .min(rect.height() - 12.0);
    let bar_w = (rect.width() * 0.05).clamp(10.0, 20.0);
    let font = FontId::proportional(10.5);
    let max_galley =
        painter.layout_no_wrap(format_overlay_float(max), font.clone(), Color32::WHITE);
    let min_galley = painter.layout_no_wrap(format_overlay_float(min), font, Color32::WHITE);
    let label_w = max_galley.size().x.max(min_galley.size().x);
    let pad = 4.0;
    let box_w = bar_w + 5.0 + label_w + pad * 2.0;
    let box_h = bar_h + pad * 2.0;
    let box_rect = anchor_screen_box(rect, vec2(box_w, box_h), location);

    painter.rect_filled(box_rect, 2.0, Color32::from_black_alpha(200));
    let bar_x = box_rect.min.x + pad;
    let bar_y = box_rect.min.y + pad;
    let table = lut.to_table();
    let bands = 64usize;
    let band_h = bar_h / bands as f32;
    for band in 0..bands {
        let lut_idx = ((bands - 1 - band) * 255) / (bands - 1);
        let [r, g, b] = table[lut_idx];
        let y0 = bar_y + band as f32 * band_h;
        let y1 = (y0 + band_h + 0.5).min(bar_y + bar_h);
        painter.rect_filled(
            Rect::from_min_max(pos2(bar_x, y0), pos2(bar_x + bar_w, y1)),
            0.0,
            Color32::from_rgb(r, g, b),
        );
    }
    painter.rect_stroke(
        Rect::from_min_size(pos2(bar_x, bar_y), vec2(bar_w, bar_h)),
        0.0,
        Stroke::new(1.0, Color32::from_gray(200)),
        StrokeKind::Inside,
    );
    let label_x = bar_x + bar_w + 5.0;
    let min_y = (bar_y + bar_h - min_galley.size().y).max(bar_y);
    painter.galley(pos2(label_x, bar_y), max_galley, Color32::WHITE);
    painter.galley(pos2(label_x, min_y), min_galley, Color32::WHITE);
}

fn draw_overlay_grid(
    painter: &egui::Painter,
    rect: Rect,
    img_w: u32,
    img_h: u32,
    style: CanvasGridStyle,
    area_per_point: f64,
    color: [u8; 3],
) {
    if !area_per_point.is_finite() || area_per_point <= 0.0 {
        return;
    }
    let sx = rect.width() / img_w as f32;
    let sy = rect.height() / img_h as f32;
    let min_step_for_cap = (img_w as f32 / 160.0).max(img_h as f32 / 160.0).max(2.0);
    let step_img = (area_per_point.sqrt() as f32).max(min_step_for_cap);
    let col = Color32::from_rgb(color[0], color[1], color[2]);
    let stroke = Stroke::new(1.0, col);

    let mut ys = Vec::new();
    let mut y = step_img * 0.5;
    while y < img_h as f32 {
        ys.push(rect.min.y + y * sy);
        y += step_img;
    }
    let mut xs = Vec::new();
    let mut x = step_img * 0.5;
    while x < img_w as f32 {
        xs.push(rect.min.x + x * sx);
        x += step_img;
    }

    match style {
        CanvasGridStyle::Lines => {
            for &sx_pos in &xs {
                painter.line_segment([pos2(sx_pos, rect.min.y), pos2(sx_pos, rect.max.y)], stroke);
            }
            for &sy_pos in &ys {
                painter.line_segment([pos2(rect.min.x, sy_pos), pos2(rect.max.x, sy_pos)], stroke);
            }
        }
        CanvasGridStyle::HorizontalLines => {
            for &sy_pos in &ys {
                painter.line_segment([pos2(rect.min.x, sy_pos), pos2(rect.max.x, sy_pos)], stroke);
            }
        }
        CanvasGridStyle::Crosses => {
            let arm = 4.0;
            for &sy_pos in &ys {
                for &sx_pos in &xs {
                    painter.line_segment(
                        [pos2(sx_pos - arm, sy_pos), pos2(sx_pos + arm, sy_pos)],
                        stroke,
                    );
                    painter.line_segment(
                        [pos2(sx_pos, sy_pos - arm), pos2(sx_pos, sy_pos + arm)],
                        stroke,
                    );
                }
            }
        }
        CanvasGridStyle::Points => {
            for &sy_pos in &ys {
                for &sx_pos in &xs {
                    painter.circle_filled(pos2(sx_pos, sy_pos), 2.0, col);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_uses_half_open_image_bounds_and_source_indices() {
        let image = Rect::from_min_size(pos2(21.0, -16.0), vec2(30.0, 24.0));
        let size = vec2(5.0, 4.0);
        assert_eq!(source_coordinate(image, size, image.min), Some((0, 0)));
        assert_eq!(
            source_coordinate(image, size, pos2(48.0, -13.0)),
            Some((4, 0))
        );
        assert_eq!(
            source_coordinate(image, size, pos2(36.0, -1.0)),
            Some((2, 2))
        );
        assert_eq!(source_coordinate(image, size, pos2(51.0, -10.0)), None);
        assert_eq!(source_coordinate(image, size, pos2(30.0, 8.0)), None);
        assert_eq!(source_coordinate(image, size, pos2(20.0, -11.0)), None);
    }

    #[test]
    fn rectangle_includes_both_endpoint_pixels_after_reverse_drag() {
        let image = Rect::from_min_size(pos2(-20.0, 37.0), vec2(100.0, 80.0));
        let size = vec2(5.0, 4.0);
        let start = source_coordinate(image, size, pos2(50.0, 87.0)).unwrap();
        let end = source_coordinate(image, size, pos2(10.0, 67.0)).unwrap();
        assert_eq!(
            inclusive_pixels(start, end),
            RectRoi {
                x0: 1,
                y0: 1,
                x1: 4,
                y1: 3
            }
        );
    }

    #[test]
    fn rectangle_can_select_a_single_pixel_and_clamps_to_image_edges() {
        let image = Rect::from_min_size(pos2(10.0, 20.0), vec2(50.0, 40.0));
        let size = vec2(5.0, 4.0);
        let end = edge_pixel(image, size, pos2(90.0, 100.0));
        assert_eq!(
            inclusive_pixels(end, end),
            RectRoi {
                x0: 4,
                y0: 3,
                x1: 5,
                y1: 4
            }
        );
        let start = edge_pixel(image, size, pos2(-10.0, -10.0));
        assert_eq!(
            inclusive_pixels(end, start),
            RectRoi {
                x0: 0,
                y0: 0,
                x1: 5,
                y1: 4
            }
        );
    }

    #[test]
    fn wide_plane_spans_textures_and_partial_tiles_preserve_coverage() {
        let wide: Vec<_> = tiles([32768, 1], 4096).collect();
        assert_eq!(wide.len(), 8);
        assert_eq!(wide[7], ([28672, 0], [4096, 1]));
        assert_eq!(
            tiles([4097, 8193], 4096).last(),
            Some(([4096, 8192], [1, 1]))
        );
    }

    #[test]
    fn display_levels_clamp_at_black_and_white() {
        let full = Contrast::default();
        let adjusted = Contrast {
            black: 1024,
            white: 32768,
        };
        assert_eq!(full.display_gray(16384).r(), 64);
        assert_eq!(adjusted.display_gray(16384).r(), 123);
        assert_eq!(adjusted.display_gray(0), Color32::BLACK);
        assert_eq!(adjusted.display_gray(FULL), Color32::WHITE);
    }

    #[test]
    fn display_lut_cache_matches_scalar_mapping_for_u8_and_u16() {
        let mut cache = DisplayCache::default();
        let contrasts = [
            Contrast::default(),
            Contrast::from_levels(0, 255),
            Contrast::from_levels(1024, 32768),
            Contrast::from_levels(65534, FULL),
        ];
        let luts = [
            Lut::Gray,
            Lut::Inverted,
            Lut::Fire,
            Lut::Red,
            Lut::Green,
            Lut::Blue,
            Lut::Cyan,
            Lut::Magenta,
            Lut::Yellow,
        ];
        let thresholds = [
            None,
            Some((200.0, 220.0)),
            Some((100.2, 100.8)),
            Some((100.5, 200.5)),
            Some((-10.0, 5.0)),
            Some((-10.0, -1.0)),
            Some((65530.0, 70000.0)),
            Some((f64::NEG_INFINITY, -1.0)),
            Some((f64::NAN, 10.0)),
        ];
        for contrast in contrasts {
            for lut in luts {
                for threshold in thresholds {
                    let (small, u16_cache) = cache.ensure(contrast, lut, threshold, true);
                    let u16_cache = u16_cache.unwrap();
                    let u16_table = &u16_cache.table;
                    for value in 0..=u8::MAX {
                        let expected = if let Some((low, high)) = threshold
                            && (low..=high).contains(&f64::from(value))
                        {
                            THRESHOLD_COLOR
                        } else {
                            lut.color(contrast.display_gray(u16::from(value)).r())
                        };
                        assert_eq!(small.u8_table[usize::from(value)], expected);
                        assert_eq!(
                            small.rgb_u8[usize::from(value)],
                            contrast.display_gray(u16::from(value)).r()
                        );
                    }
                    for value in 0..=FULL {
                        let expected_rgb = contrast.display_gray(value).r();
                        assert_eq!(u16_cache.rgb_u8[usize::from(value)], expected_rgb);
                        let expected = if let Some((low, high)) = threshold
                            && (low..=high).contains(&f64::from(value))
                        {
                            THRESHOLD_COLOR
                        } else {
                            lut.color(expected_rgb)
                        };
                        assert_eq!(
                            u16_table[usize::from(value)],
                            expected,
                            "mismatch at value={value}, contrast={:?}, threshold={threshold:?}",
                            contrast.levels()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn update_display_with_reuses_tile_buffer_and_keeps_u8_to_u16_cache_sound() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();
        let plane_u8 = Plane::blank(16, 16, imagejrs_core::PixelType::Gray8, 42).unwrap();
        let plane_u16_a = Plane::blank(16, 16, imagejrs_core::PixelType::Gray16, 1200).unwrap();
        let plane_u16_b = Plane::blank(16, 16, imagejrs_core::PixelType::Gray16, 2400).unwrap();
        let contrast = Contrast::from_levels(1000, 3000);

        canvas.update_display_with(&ctx, &plane_u8, contrast, Lut::Fire, None);
        assert!(canvas.display_cache.u16.is_none());
        ctx.tex_manager().write().take_delta().clear();

        canvas.update_display_with(&ctx, &plane_u16_a, contrast, Lut::Fire, None);
        assert!(canvas.display_cache.u16.is_some());
        let ptr_before = canvas.tile_buffers[0].pixels.as_ptr();
        let first_color = canvas.tile_buffers[0].pixels[0];
        ctx.tex_manager().write().take_delta().clear();

        canvas.update_display_with(&ctx, &plane_u16_b, contrast, Lut::Fire, None);
        let ptr_after = canvas.tile_buffers[0].pixels.as_ptr();
        let second_color = canvas.tile_buffers[0].pixels[0];
        assert_eq!(ptr_before, ptr_after);
        assert_ne!(first_color, second_color);
        assert_eq!(plane_u16_b.pixel(0, 0), Some(2400));

        drop(canvas);
        ctx.tex_manager().write().take_delta().clear();
    }

    #[test]
    fn new_lut_colors_and_default_composite_cycle_match_fiji() {
        assert_eq!(Lut::Red.color(0), Color32::from_rgb(0, 0, 0));
        assert_eq!(Lut::Red.color(173), Color32::from_rgb(173, 0, 0));
        assert_eq!(Lut::Green.color(173), Color32::from_rgb(0, 173, 0));
        assert_eq!(Lut::Blue.color(173), Color32::from_rgb(0, 0, 173));
        assert_eq!(Lut::Cyan.color(173), Color32::from_rgb(0, 173, 173));
        assert_eq!(Lut::Magenta.color(173), Color32::from_rgb(173, 0, 173));
        assert_eq!(Lut::Yellow.color(173), Color32::from_rgb(173, 173, 0));

        let cycle: Vec<_> = (0..9).map(Lut::default_composite).collect();
        assert_eq!(
            cycle,
            vec![
                Lut::Red,
                Lut::Green,
                Lut::Blue,
                Lut::Gray,
                Lut::Cyan,
                Lut::Magenta,
                Lut::Yellow,
                Lut::Red,
                Lut::Green,
            ]
        );
    }

    #[test]
    fn update_composite_display_blends_channels_with_saturating_additive_rgb() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();
        let c0 = Plane::blank(8, 8, imagejrs_core::PixelType::Gray8, 200).unwrap();
        let c1 = Plane::blank(8, 8, imagejrs_core::PixelType::Gray8, 120).unwrap();
        let c2 = Plane::blank(8, 8, imagejrs_core::PixelType::Gray8, 50).unwrap();
        let u8_contrast = Contrast::from_levels(0, 255);

        canvas.update_composite_display(
            &ctx,
            &[
                (&c0, u8_contrast, Lut::Red),
                (&c1, u8_contrast, Lut::Green),
                (&c2, u8_contrast, Lut::Blue),
            ],
        );
        assert_eq!(
            canvas.tile_buffers[0].pixels[0],
            Color32::from_rgb(200, 120, 50)
        );
        let ptr_before = canvas.tile_buffers[0].pixels.as_ptr();
        ctx.tex_manager().write().take_delta().clear();

        // Test saturating additive RGB across Red + Yellow + Cyan and 16-bit contrast
        let u16_a = Plane::blank(8, 8, imagejrs_core::PixelType::Gray16, 2000).unwrap();
        let u16_b = Plane::blank(8, 8, imagejrs_core::PixelType::Gray16, 1500).unwrap();
        let u16_c = Plane::blank(8, 8, imagejrs_core::PixelType::Gray16, 1800).unwrap();
        let u16_contrast = Contrast::from_levels(0, 2550);
        canvas.update_composite_display(
            &ctx,
            &[
                (&u16_a, u16_contrast, Lut::Red),
                (&u16_b, u16_contrast, Lut::Yellow),
                (&u16_c, u16_contrast, Lut::Cyan),
            ],
        );
        assert_eq!(canvas.tile_buffers[0].pixels.as_ptr(), ptr_before);
        // 2000/2550*255 = 200 (R:200) + 1500/2550*255 = 150 (R:150,G:150) + 1800/2550*255 = 180 (G:180,B:180)
        // => R=255 (sat), G=255 (sat), B=180
        assert_eq!(
            canvas.tile_buffers[0].pixels[0],
            Color32::from_rgb(255, 255, 180)
        );
        assert_eq!(canvas.composite_caches.len(), 3);
        // Source pixel values are untouched
        assert_eq!(u16_a.pixel(0, 0), Some(2000));
        assert_eq!(u16_b.pixel(0, 0), Some(1500));
        assert_eq!(u16_c.pixel(0, 0), Some(1800));

        drop(canvas);
        ctx.tex_manager().write().take_delta().clear();
    }

    #[test]
    fn prepare_scale_and_zoom_update_scale_immediately() {
        let mut canvas = Canvas::default();
        let plane = Plane::blank(100, 50, imagejrs_core::PixelType::Gray8, 0).unwrap();
        canvas.prepare_scale(&plane, vec2(200.0, 200.0));
        assert!((canvas.scale() - 2.0).abs() < 1e-6);

        canvas.zoom(1.5);
        assert!((canvas.scale() - 3.0).abs() < 1e-6);

        canvas.fit();
        assert!((canvas.scale() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn contrast_and_rendering_support_rgb16_rgba8_and_rgba16() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();

        // Rgb16: min=1000, max=5000 across RGB samples
        let rgb16 = Plane::from_samples(
            2,
            1,
            Samples::Rgb16(vec![1000, 3000, 5000, 2000, 4000, 1000]),
        )
        .unwrap();
        let c_rgb16 = Contrast::for_plane(&rgb16);
        assert_eq!(c_rgb16.levels(), (1000, 5000));
        canvas.update_display_with(&ctx, &rgb16, c_rgb16, Lut::Gray, None);
        assert!(canvas.display_cache.u16.is_some());
        assert_eq!(
            canvas.tile_buffers[0].pixels,
            vec![
                Color32::from_rgb(0, 128, 255),
                Color32::from_rgb(64, 191, 0),
            ]
        );
        ctx.tex_manager().write().take_delta().clear();

        // Rgba8: Contrast::for_plane -> (0, 255), renders with unmultiplied alpha
        let rgba8 = Plane::from_samples(
            2,
            1,
            Samples::Rgba8(vec![100, 150, 200, 128, 10, 20, 30, 0]),
        )
        .unwrap();
        let c_rgba8 = Contrast::for_plane(&rgba8);
        assert_eq!(c_rgba8.levels(), (0, 255));
        canvas.update_display_with(&ctx, &rgba8, c_rgba8, Lut::Gray, None);
        assert_eq!(
            canvas.tile_buffers[0].pixels,
            vec![
                Color32::from_rgba_unmultiplied(100, 150, 200, 128),
                Color32::from_rgba_unmultiplied(10, 20, 30, 0),
            ]
        );
        ctx.tex_manager().write().take_delta().clear();

        // Rgba16: Contrast::for_plane ignores alpha=65535 when finding RGB min/max
        let rgba16 = Plane::from_samples(
            2,
            1,
            Samples::Rgba16(vec![1000, 2000, 3000, 65535, 3000, 1000, 2000, 32768]),
        )
        .unwrap();
        let c_rgba16 = Contrast::for_plane(&rgba16);
        assert_eq!(c_rgba16.levels(), (1000, 3000));
        canvas.update_display_with(&ctx, &rgba16, c_rgba16, Lut::Gray, None);
        let expected_a1 = ((32768u32 * 255 + 32767) / 65535) as u8;
        assert_eq!(
            canvas.tile_buffers[0].pixels,
            vec![
                Color32::from_rgba_unmultiplied(0, 128, 255, 255),
                Color32::from_rgba_unmultiplied(255, 0, 128, expected_a1),
            ]
        );

        // Threshold highlighting checks mean RGB intensity
        canvas.update_display_with(&ctx, &rgba16, c_rgba16, Lut::Gray, Some((1999.0, 2001.0)));
        assert_eq!(canvas.tile_buffers[0].pixels[0], THRESHOLD_COLOR);
        assert_eq!(canvas.tile_buffers[0].pixels[1], THRESHOLD_COLOR);

        // Stack auto-contrast across multiple Rgba16 planes
        let rgba16_b = Plane::from_samples(
            2,
            1,
            Samples::Rgba16(vec![500, 500, 500, 0, 4500, 4500, 4500, 65535]),
        )
        .unwrap();
        let zero_rgba16 = Plane::blank(2, 1, imagejrs_core::PixelType::Rgba16, 0).unwrap();
        let stack = Stack::from_planes(
            vec![zero_rgba16, rgba16_b],
            imagejrs_core::Axes {
                channels: 1,
                slices: 2,
                frames: 1,
            },
        )
        .unwrap();
        assert_eq!(Contrast::for_stack(&stack).levels(), (0, 4500));

        // show_in paints checkerboard mesh behind alpha-capable images without panicking
        let mut full_alpha = ctx.run_ui(egui::RawInput::default(), |ui| {
            canvas.update_display(ui.ctx(), &rgba8, c_rgba8);
            canvas.show_in(ui, &rgba8, None, vec2(128.0, 128.0));
        });
        let alpha_shapes = full_alpha.shapes.len();
        full_alpha.textures_delta.clear();

        let rgb8 = Plane::blank(2, 1, imagejrs_core::PixelType::Rgb8, 100).unwrap();
        let mut full_rgb = ctx.run_ui(egui::RawInput::default(), |ui| {
            canvas.update_display(ui.ctx(), &rgb8, Contrast::for_plane(&rgb8));
            canvas.show_in(ui, &rgb8, None, vec2(128.0, 128.0));
        });
        let rgb_shapes = full_rgb.shapes.len();
        full_rgb.textures_delta.clear();
        assert!(alpha_shapes > rgb_shapes);

        drop(canvas);
        ctx.tex_manager().write().take_delta().clear();
    }

    #[test]
    fn render_composite_plane_rgb8_matches_composite_display_and_handles_empty() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();
        let c0 = Plane::blank(4, 3, imagejrs_core::PixelType::Gray16, 2000).unwrap();
        let c1 = Plane::blank(4, 3, imagejrs_core::PixelType::Gray16, 1500).unwrap();
        let contrast = Contrast::from_levels(0, 2550);
        let channels = [(&c0, contrast, Lut::Red), (&c1, contrast, Lut::Cyan)];

        canvas.update_composite_display(&ctx, &channels);
        let flattened = render_composite_plane_rgb8(4, 3, &channels);
        assert_eq!(flattened.pixel_type(), imagejrs_core::PixelType::Rgb8);
        for (idx, color) in canvas.tile_buffers[0].pixels.iter().enumerate() {
            let x = (idx % 4) as u32;
            let y = (idx / 4) as u32;
            assert!(matches!(
                flattened.sample(x, y),
                Some(Pixel::Rgb([r, g, b])) if [r, g, b] == [color.r(), color.g(), color.b()]
            ));
        }

        let black = render_composite_plane_rgb8(4, 3, &[]);
        assert!(matches!(black.sample(0, 0), Some(Pixel::Rgb([0, 0, 0]))));
        ctx.tex_manager().write().take_delta().clear();
    }

    #[test]
    fn custom_26_lut_ids_and_imported_tables_map_in_canvas_and_composite() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();
        let plane = Plane::from_samples(2, 1, Samples::Gray8(vec![0, 255])).unwrap();
        let contrast = Contrast::from_levels(0, 255);

        // All 26 LutIds map cleanly through CanvasLut and table_from_lut_id
        for &id in LutId::ALL {
            let expected = table_from_lut_id(id);
            let lut = CanvasLut::from_lut_id(id);
            assert_eq!(lut.to_table(), expected);
            assert_eq!(
                lut.color(0),
                Color32::from_rgb(expected[0][0], expected[0][1], expected[0][2])
            );
            canvas.update_display_with(&ctx, &plane, contrast, lut, None);
            assert_eq!(
                canvas.tile_buffers[0].pixels[0],
                Color32::from_rgb(expected[0][0], expected[0][1], expected[0][2])
            );
            assert_eq!(
                canvas.tile_buffers[0].pixels[1],
                Color32::from_rgb(expected[255][0], expected[255][1], expected[255][2])
            );
            ctx.tex_manager().write().take_delta().clear();
        }

        // Legacy Fire matches LutId::Fire table
        assert_eq!(Lut::Fire.to_table(), table_from_lut_id(LutId::Fire));
        assert_eq!(Lut::try_from_lut_id(LutId::Viridis), None);
        assert_eq!(Lut::try_from_lut_id(LutId::Cyan), Some(Lut::Cyan));

        // Arbitrary custom .lut table works directly in Canvas and render_composite_plane_rgb8_luts
        let mut custom = [[0u8; 3]; 256];
        custom[100] = [12, 34, 56];
        custom[200] = [200, 150, 100];
        let p_custom = Plane::from_samples(2, 1, Samples::Gray8(vec![100, 200])).unwrap();
        canvas.update_display_with_table(&ctx, &p_custom, contrast, &custom, None);
        assert_eq!(
            canvas.tile_buffers[0].pixels,
            vec![
                Color32::from_rgb(12, 34, 56),
                Color32::from_rgb(200, 150, 100),
            ]
        );
        ctx.tex_manager().write().take_delta().clear();

        let p_viridis = Plane::blank(2, 1, imagejrs_core::PixelType::Gray8, 255).unwrap();
        let viridis_top = table_from_lut_id(LutId::Viridis)[255];
        let mut custom2 = [[0u8; 3]; 256];
        custom2[255] = [1, 2, 3];
        let flattened = render_composite_plane_rgb8_luts(
            2,
            1,
            &[
                (&p_viridis, contrast, CanvasLut::from_lut_id(LutId::Viridis)),
                (&p_viridis, contrast, CanvasLut::custom(custom2)),
            ],
        );
        assert!(matches!(
            flattened.sample(0, 0),
            Some(Pixel::Rgb([r, g, b]))
                if [r, g, b]
                    == [
                        viridis_top[0].saturating_add(1),
                        viridis_top[1].saturating_add(2),
                        viridis_top[2].saturating_add(3),
                    ]
        ));

        // Gray32 with NaN does not panic or taint finite neighbors
        let f32_plane = Plane::from_samples(2, 1, Samples::Gray32(vec![f32::NAN, 10.0])).unwrap();
        canvas.update_display_with(&ctx, &f32_plane, Contrast::default(), LutId::Turbo, None);
        assert_eq!(canvas.tile_buffers[0].pixels.len(), 2);
        drop(canvas);
        ctx.tex_manager().write().take_delta().clear();
    }

    #[test]
    fn draw_canvas_overlays_maps_coordinates_and_handles_all_primitives() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(20.0, 10.0), vec2(200.0, 100.0));
        let items = vec![
            CanvasOverlayItem::Roi {
                selection: Selection::Rectangle(RectRoi {
                    x0: 10,
                    y0: 5,
                    x1: 30,
                    y1: 25,
                }),
                stroke: [255, 255, 0],
                width: 2,
                fill: Some([255, 0, 0, 64]),
                label: Some("cell-1".into()),
            },
            CanvasOverlayItem::Roi {
                selection: Selection::Polygon(vec![[10, 10], [50, 10], [30, 40], [20, 20]]),
                stroke: [0, 255, 0],
                width: 1,
                fill: Some([0, 255, 0, 40]),
                label: None,
            },
            CanvasOverlayItem::Roi {
                selection: Selection::Mask {
                    bounds: RectRoi {
                        x0: 40,
                        y0: 10,
                        x1: 42,
                        y1: 12,
                    },
                    mask: vec![true, false, true, true],
                },
                stroke: [0, 200, 255],
                width: 1,
                fill: Some([0, 200, 255, 80]),
                label: None,
            },
            CanvasOverlayItem::Roi {
                selection: Selection::Angle([[10, 10], [20, 20], [35, 20]]),
                stroke: [255, 180, 0],
                width: 1,
                fill: None,
                label: None,
            },
            CanvasOverlayItem::Roi {
                selection: Selection::MultiPoint(vec![[15, 15], [25, 25]]),
                stroke: [255, 255, 255],
                width: 1,
                fill: None,
                label: None,
            },
            CanvasOverlayItem::Text {
                pos: [12.0, 8.0],
                text: "Nucleus".into(),
                scale: 2,
                color: [255, 255, 255],
            },
            CanvasOverlayItem::Arrow {
                start: [5.0, 5.0],
                end: [50.0, 30.0],
                width: 2,
                head_size: 8.0,
                color: [255, 80, 80],
            },
            CanvasOverlayItem::ScaleBar {
                options: ScaleBarOptions {
                    width_units: 20.0,
                    height_px: 4,
                    font_scale: 1,
                    color: [255, 255, 255],
                    bg_color: Some([0, 0, 0]),
                    location: Anchor::BottomRight,
                    hide_text: false,
                },
                pixel_width: 0.5,
                unit: "um".into(),
            },
            CanvasOverlayItem::CalibrationBar {
                min: 0.0,
                max: 4095.0,
                location: Anchor::TopRight,
                lut: CanvasLut::from_lut_id(LutId::Viridis),
            },
            CanvasOverlayItem::Grid {
                style: CanvasGridStyle::Crosses,
                area_per_point: 400.0,
                color: [0, 255, 255],
            },
            CanvasOverlayItem::Grid {
                style: CanvasGridStyle::Lines,
                area_per_point: 400.0,
                color: [0, 128, 255],
            },
            CanvasOverlayItem::Grid {
                style: CanvasGridStyle::Points,
                area_per_point: 400.0,
                color: [255, 0, 255],
            },
            CanvasOverlayItem::Grid {
                style: CanvasGridStyle::HorizontalLines,
                area_per_point: 400.0,
                color: [128, 255, 0],
            },
        ];

        let mut full = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                let painter = ui.painter_at(rect);
                draw_canvas_overlays(&painter, rect, 100, 50, &items, true);
                // Guard zero dimensions cleanly without painting
                draw_canvas_overlays(&painter, rect, 0, 50, &items, true);
            },
        );
        // Verify scaled rectangle ROI coordinates: (10..30)/100 * 200 + 20 = 40..80, (5..25)/50 * 100 + 10 = 20..60
        let has_scaled_rect = full.shapes.iter().any(|clipped| {
            let b = clipped.shape.visual_bounding_rect();
            (b.min.x - 40.0).abs() < 1.5
                && (b.min.y - 20.0).abs() < 1.5
                && (b.max.x - 80.0).abs() < 1.5
                && (b.max.y - 60.0).abs() < 1.5
        });
        assert!(has_scaled_rect);
        assert!(full.shapes.len() > 20);
        full.textures_delta.clear();
    }
}
