use eframe::egui::{
    self, Color32, ColorImage, Event, ImageData, PointerButton, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2, WidgetInfo, accesskit::Role, pos2, vec2,
};
use imagejrs_core::{Pixel, Plane, RectRoi, Samples, Stack};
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
            let black =
                ui.add(egui::Slider::new(&mut self.black, 0..=self.white - 1).text("Black"));
            let white =
                ui.add(egui::Slider::new(&mut self.white, self.black + 1..=FULL).text("White"));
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
    lut: Lut,
    threshold: Option<(u64, u64)>,
}

impl DisplayKey {
    fn new(contrast: Contrast, lut: Lut, threshold: Option<(f64, f64)>) -> Self {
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
    fn build(key: DisplayKey, contrast: Contrast, lut: Lut, threshold: Option<(f64, f64)>) -> Self {
        let lut_palette = std::array::from_fn(|value| lut.color(value as u8));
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
        lut: Lut,
        threshold: Option<(f64, f64)>,
        needs_u16: bool,
    ) -> (&SmallDisplayCache, Option<&U16DisplayCache>) {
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
        lut: Lut,
        threshold: Option<(f64, f64)>,
    ) {
        let size = [plane.width() as usize, plane.height() as usize];
        let max_side = ctx.input(|input| input.max_texture_side);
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

    pub fn update_composite_display(
        &mut self,
        ctx: &egui::Context,
        channels: &[(&Plane, Contrast, Lut)],
    ) {
        let Some(&(first, _, _)) = channels.first() else {
            return;
        };
        if let &[(plane, contrast, lut)] = channels {
            self.update_display_with(ctx, plane, contrast, lut, None);
            return;
        }
        let size = [first.width() as usize, first.height() as usize];
        let max_side = ctx.input(|input| input.max_texture_side);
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
        let size = [width, height];
        let max_side = ctx.input(|input| input.max_texture_side);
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
        let fit_scale = (viewport.width() / size.x).min(viewport.height() / size.y);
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
            let offset = pointer - viewport.center();
            self.pan = offset + (self.pan - offset) * (self.zoom * fit_scale / old_scale);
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
                            && (low..=high).contains(&f64::from(value))
                        {
                            THRESHOLD_COLOR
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
    (0..height).step_by(max_side).flat_map(move |y| {
        (0..width).step_by(max_side).map(move |x| {
            (
                [x, y],
                [(width - x).min(max_side), (height - y).min(max_side)],
            )
        })
    })
}

fn source_coordinate(image: Rect, size: Vec2, point: Pos2) -> Option<Position> {
    if point.x < image.min.x
        || point.x >= image.max.x
        || point.y < image.min.y
        || point.y >= image.max.y
    {
        return None;
    }
    Some(edge_pixel(image, size, point))
}

fn edge_pixel(image: Rect, size: Vec2, point: Pos2) -> Position {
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

pub fn render_composite_plane_rgb8(
    width: u32,
    height: u32,
    channels: &[(&Plane, Contrast, Lut)],
) -> Plane {
    let w = width as usize;
    let h = height as usize;
    let mut pixels = vec![Color32::BLACK; w * h];
    let mut cache = DisplayCache::default();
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
    let mut rgb = Vec::with_capacity(w * h * 3);
    for color in pixels {
        rgb.push(color.r());
        rgb.push(color.g());
        rgb.push(color.b());
    }
    Plane::from_samples(width, height, Samples::Rgb8(rgb)).expect("valid Rgb8 plane")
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
}
