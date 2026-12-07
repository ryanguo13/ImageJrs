use eframe::egui::{self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Stroke, pos2, vec2};
use imagejrs_core::{Point, RectRoi, Selection};

const HANDLE_HIT_RADIUS: f32 = 6.0;
const SEGMENT_HIT_RADIUS: f32 = 8.0;
const DENSE_HANDLE_MIN_SPACING: f32 = 10.0;
const DEFAULT_ROUNDED_RECT_RADIUS: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Ellipse,
    Polygon,
    Freehand,
    Line,
    Polyline,
    Freeline,
    Point,
}

/// Interactive canvas selection tool covering legacy `Shape` variants plus `Angle`, `MultiPoint`, and `RoundedRect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum SelectionTool {
    Shape(Shape),
    Angle,
    MultiPoint,
    RoundedRect,
}

impl From<Shape> for SelectionTool {
    fn from(shape: Shape) -> Self {
        Self::Shape(shape)
    }
}

pub struct ShapeInput {
    points: Vec<Point>,
    moving: Option<(Point, Selection)>,
    resizing: Option<(Handle, Selection)>,
    cursor: Option<Point>,
    hover_pos: Option<Pos2>,
    consumed_pointer: bool,
    active_tool: Option<SelectionTool>,
    show_point_labels: bool,
    rounded_rect_corner_radius: f64,
}

impl Default for ShapeInput {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            moving: None,
            resizing: None,
            cursor: None,
            hover_pos: None,
            consumed_pointer: false,
            active_tool: None,
            show_point_labels: true,
            rounded_rect_corner_radius: DEFAULT_ROUNDED_RECT_RADIUS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisHandle {
    Min,
    Max,
    Fixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Ellipse { x: AxisHandle, y: AxisHandle },
    Vertex(usize),
    Midpoint,
}

impl ShapeInput {
    #[allow(dead_code)]
    pub fn is_active(&self) -> bool {
        self.consumed_pointer
            || !self.points.is_empty()
            || self.moving.is_some()
            || self.resizing.is_some()
    }

    #[allow(dead_code)]
    pub fn set_show_point_labels(&mut self, show: bool) {
        self.show_point_labels = show;
    }

    #[allow(dead_code)]
    pub fn show_point_labels(&self) -> bool {
        self.show_point_labels
    }

    #[allow(dead_code)]
    pub fn set_rounded_rect_corner_radius(&mut self, radius: f64) {
        if radius.is_finite() && radius >= 0.0 {
            self.rounded_rect_corner_radius = radius;
        }
    }

    #[allow(dead_code)]
    pub fn rounded_rect_corner_radius(&self) -> f64 {
        self.rounded_rect_corner_radius
    }

    /// Build a rounded-rectangle `Selection::Polygon` inside half-open `roi` bounds.
    #[allow(dead_code)]
    pub fn rounded_rect_polygon(roi: RectRoi, corner_radius: f64) -> Selection {
        rounded_rect_polygon(roi, corner_radius)
    }

    #[cfg(test)]
    pub fn show(
        &mut self,
        ui: &egui::Ui,
        viewport: Rect,
        image: Rect,
        dimensions: [u32; 2],
        tool: Option<Shape>,
        selected: Option<&Selection>,
    ) -> Option<Selection> {
        self.show_interactive(
            ui,
            viewport,
            image,
            dimensions,
            tool,
            selected,
            tool.is_some(),
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn show_interactive(
        &mut self,
        ui: &egui::Ui,
        viewport: Rect,
        image: Rect,
        dimensions: [u32; 2],
        tool: Option<Shape>,
        selected: Option<&Selection>,
        allow_edit_existing: bool,
    ) -> Option<Selection> {
        self.show_tool(
            ui,
            viewport,
            image,
            dimensions,
            tool.map(SelectionTool::Shape),
            selected,
            allow_edit_existing,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_tool(
        &mut self,
        ui: &egui::Ui,
        viewport: Rect,
        image: Rect,
        dimensions: [u32; 2],
        tool: Option<SelectionTool>,
        selected: Option<&Selection>,
        allow_edit_existing: bool,
    ) -> Option<Selection> {
        self.consumed_pointer = false;
        let [width, height] = dimensions;
        if width == 0 || height == 0 || image.width() <= 0.0 || image.height() <= 0.0 {
            return None;
        }
        if self.active_tool != tool {
            self.points.clear();
            self.moving = None;
            self.resizing = None;
            self.active_tool = tool;
        }
        let coordinate = |position: Pos2| {
            let point = (position - image.min) / image.size();
            [
                (point.x * width as f32).clamp(0.0, (width - 1) as f32) as u32,
                (point.y * height as f32).clamp(0.0, (height - 1) as f32) as u32,
            ]
        };
        let mut completed = None;
        if tool.is_some() || allow_edit_existing {
            ui.input(|input| {
                for event in &input.events {
                    match event {
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed: true,
                            modifiers,
                        } if viewport.contains(*pos) => {
                            self.hover_pos = Some(*pos);
                            let point = coordinate(*pos);
                            self.cursor = Some(point);
                            if allow_edit_existing
                                && self.points.is_empty()
                                && let Some(selection) = selected
                                && !matches!(selection, Selection::Rectangle(_))
                            {
                                // Hit-test handles before `image.contains(*pos)` so handles on
                                // `x == width` or `y == height` remain grabbable.
                                if let Some(handle) = hit_handle(selection, image, dimensions, *pos)
                                {
                                    self.consumed_pointer = true;
                                    if modifiers.alt {
                                        if let Handle::Vertex(index) = handle
                                            && let Some(updated) = delete_vertex(selection, index)
                                        {
                                            completed = Some(updated);
                                        }
                                    } else if handle == Handle::Midpoint {
                                        self.moving = Some((point, selection.clone()));
                                    } else {
                                        self.resizing = Some((handle, selection.clone()));
                                    }
                                    continue;
                                }
                                if image.contains(*pos) {
                                    if modifiers.shift
                                        && let Some((insert_idx, updated)) =
                                            insert_vertex_near_segment(
                                                selection, image, dimensions, *pos, point,
                                            )
                                    {
                                        self.consumed_pointer = true;
                                        self.resizing = Some((Handle::Vertex(insert_idx), updated));
                                        continue;
                                    }
                                    if can_translate_by_click(
                                        selection, image, dimensions, *pos, point,
                                    ) || (modifiers.shift
                                        && tool != Some(SelectionTool::MultiPoint))
                                    {
                                        self.consumed_pointer = true;
                                        self.moving = Some((point, selection.clone()));
                                        continue;
                                    }
                                }
                            }
                            if let Some(tool) = tool
                                && image.contains(*pos)
                            {
                                self.consumed_pointer = true;
                                match tool {
                                    SelectionTool::Shape(Shape::Point) => {
                                        completed = Some(Selection::Point(point));
                                    }
                                    SelectionTool::MultiPoint => {
                                        let mut points = match completed.as_ref().or(selected) {
                                            Some(Selection::MultiPoint(existing)) => {
                                                existing.clone()
                                            }
                                            _ => Vec::new(),
                                        };
                                        points.push(point);
                                        completed = Some(Selection::MultiPoint(points));
                                    }
                                    SelectionTool::Angle => {
                                        self.points.push(point);
                                        if self.points.len() == 3 {
                                            let pts =
                                                [self.points[0], self.points[1], self.points[2]];
                                            self.points.clear();
                                            completed = Some(Selection::Angle(pts));
                                        }
                                    }
                                    SelectionTool::Shape(Shape::Polyline) => {
                                        if input
                                            .pointer
                                            .button_double_clicked(PointerButton::Primary)
                                        {
                                            if self.points.len() >= 2 {
                                                completed = Some(Selection::Polyline(
                                                    std::mem::take(&mut self.points),
                                                ));
                                            }
                                        } else if self.points.last() != Some(&point) {
                                            self.points.push(point);
                                        }
                                    }
                                    SelectionTool::Shape(Shape::Polygon) => {
                                        self.points.push(point);
                                    }
                                    SelectionTool::Shape(
                                        Shape::Ellipse
                                        | Shape::Freehand
                                        | Shape::Line
                                        | Shape::Freeline,
                                    )
                                    | SelectionTool::RoundedRect => {
                                        self.points.clear();
                                        self.points.push(point);
                                    }
                                }
                            }
                        }
                        egui::Event::PointerMoved(position) => {
                            self.hover_pos = Some(*position);
                            let point = coordinate(*position);
                            self.cursor = Some(point);
                            if matches!(
                                tool,
                                Some(SelectionTool::Shape(Shape::Freehand | Shape::Freeline))
                            ) && self.moving.is_none()
                                && self.resizing.is_none()
                                && !self.points.is_empty()
                                && self.points.last() != Some(&point)
                            {
                                self.points.push(point);
                            }
                        }
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed: false,
                            ..
                        } => {
                            self.hover_pos = Some(*pos);
                            let end = coordinate(*pos);
                            if let Some((handle, selection)) = self.resizing.take() {
                                self.consumed_pointer = true;
                                completed = Some(resize(handle, selection, end));
                            } else if let Some((start, mut selection)) = self.moving.take() {
                                self.consumed_pointer = true;
                                selection.translate(
                                    i64::from(end[0]) - i64::from(start[0]),
                                    i64::from(end[1]) - i64::from(start[1]),
                                    width,
                                    height,
                                );
                                completed = Some(selection);
                            } else if let Some(tool) = tool
                                && !matches!(
                                    tool,
                                    SelectionTool::Shape(
                                        Shape::Polygon | Shape::Polyline | Shape::Point
                                    ) | SelectionTool::Angle
                                        | SelectionTool::MultiPoint
                                )
                                && !self.points.is_empty()
                            {
                                self.consumed_pointer = true;
                                if tool == SelectionTool::Shape(Shape::Freeline)
                                    && self.points.last() != Some(&end)
                                {
                                    self.points.push(end);
                                }
                                completed = self.preview_tool(tool, end);
                                self.points.clear();
                            }
                        }
                        egui::Event::PointerButton {
                            button: PointerButton::Secondary,
                            pressed: true,
                            ..
                        }
                        | egui::Event::Key {
                            key: egui::Key::Enter,
                            pressed: true,
                            ..
                        } if matches!(
                            tool,
                            Some(SelectionTool::Shape(Shape::Polygon | Shape::Polyline))
                        ) =>
                        {
                            if tool == Some(SelectionTool::Shape(Shape::Polygon))
                                && self.points.len() >= 3
                            {
                                self.consumed_pointer = true;
                                completed =
                                    Some(Selection::Polygon(std::mem::take(&mut self.points)));
                            } else if tool == Some(SelectionTool::Shape(Shape::Polyline))
                                && self.points.len() >= 2
                            {
                                self.consumed_pointer = true;
                                completed =
                                    Some(Selection::Polyline(std::mem::take(&mut self.points)));
                            }
                        }
                        egui::Event::WindowFocused(false)
                        | egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed: true,
                            ..
                        } => {
                            self.points.clear();
                            self.moving = None;
                            self.resizing = None;
                            self.consumed_pointer = false;
                        }
                        _ => {}
                    }
                }
            });
        }
        let preview = self.cursor.and_then(|cursor| {
            if let Some((handle, selection)) = self.resizing.clone() {
                Some(resize(handle, selection, cursor))
            } else if let Some((start, mut selection)) = self.moving.clone() {
                selection.translate(
                    i64::from(cursor[0]) - i64::from(start[0]),
                    i64::from(cursor[1]) - i64::from(start[1]),
                    width,
                    height,
                );
                Some(selection)
            } else {
                tool.and_then(|tool| self.preview_tool(tool, cursor))
            }
        });
        if let Some(selection) = completed.as_ref().or(preview.as_ref()).or(selected) {
            draw_with_options(
                ui,
                viewport,
                image,
                dimensions,
                selection,
                self.show_point_labels,
            );
            if tool.is_some() || allow_edit_existing {
                let pointer_pos = ui
                    .input(|input| input.pointer.hover_pos())
                    .or(self.hover_pos);
                let active_handle =
                    self.resizing
                        .as_ref()
                        .map(|(handle, _)| *handle)
                        .or_else(|| {
                            self.moving
                                .as_ref()
                                .filter(|(_, sel)| matches!(sel, Selection::Line(_)))
                                .map(|_| Handle::Midpoint)
                        });
                draw_handles(
                    ui,
                    viewport,
                    image,
                    dimensions,
                    selection,
                    pointer_pos,
                    active_handle,
                );
            }
        } else if tool == Some(SelectionTool::Angle)
            && self.points.len() == 1
            && let Some(cursor) = self.cursor
        {
            draw_angle_first_ray(ui, viewport, image, dimensions, self.points[0], cursor);
        }
        completed
    }

    fn preview_tool(&self, tool: SelectionTool, end: Point) -> Option<Selection> {
        let [x, y] = *self.points.first()?;
        let [ex, ey] = end;
        match tool {
            SelectionTool::Shape(Shape::Ellipse) => Some(Selection::Ellipse(RectRoi {
                x0: x.min(ex),
                y0: y.min(ey),
                x1: x.max(ex) + 1,
                y1: y.max(ey) + 1,
            })),
            SelectionTool::RoundedRect => Some(rounded_rect_polygon(
                RectRoi {
                    x0: x.min(ex),
                    y0: y.min(ey),
                    x1: x.max(ex) + 1,
                    y1: y.max(ey) + 1,
                },
                self.rounded_rect_corner_radius,
            )),
            SelectionTool::Shape(Shape::Line) => Some(Selection::Line([[x, y], end])),
            SelectionTool::Shape(Shape::Freehand) if self.points.len() >= 3 => {
                Some(Selection::Freehand(self.points.clone()))
            }
            SelectionTool::Shape(Shape::Freeline) if self.points.len() >= 2 => {
                Some(Selection::Freeline(self.points.clone()))
            }
            SelectionTool::Shape(Shape::Polygon) => {
                let mut points = self.points.clone();
                points.push(end);
                Some(Selection::Polygon(points))
            }
            SelectionTool::Shape(Shape::Polyline) => {
                let mut points = self.points.clone();
                if points.last() != Some(&end) {
                    points.push(end);
                }
                (points.len() >= 2).then_some(Selection::Polyline(points))
            }
            SelectionTool::Angle if self.points.len() == 2 => {
                Some(Selection::Angle([self.points[0], self.points[1], end]))
            }
            _ => None,
        }
    }
}

fn rounded_rect_polygon(roi: RectRoi, corner_radius: f64) -> Selection {
    if roi.is_empty() {
        return Selection::Polygon(Vec::new());
    }
    let min_x = roi.x0;
    let min_y = roi.y0;
    let max_x = roi.x1.saturating_sub(1);
    let max_y = roi.y1.saturating_sub(1);
    let w = f64::from(max_x.saturating_sub(min_x));
    let h = f64::from(max_y.saturating_sub(min_y));
    let r = if corner_radius.is_finite() {
        corner_radius.max(0.0).min(w * 0.5).min(h * 0.5)
    } else {
        0.0
    };
    if r < 1.0 || w < 2.0 || h < 2.0 {
        let mut pts = Vec::new();
        for p in [
            [min_x, min_y],
            [max_x, min_y],
            [max_x, max_y],
            [min_x, max_y],
        ] {
            if pts.last() != Some(&p) {
                pts.push(p);
            }
        }
        return Selection::Polygon(pts);
    }
    let mut pts = Vec::with_capacity(28);
    let arcs = [
        (
            f64::from(min_x) + r,
            f64::from(min_y) + r,
            std::f64::consts::PI,
            1.5 * std::f64::consts::PI,
        ),
        (
            f64::from(max_x) - r,
            f64::from(min_y) + r,
            1.5 * std::f64::consts::PI,
            std::f64::consts::TAU,
        ),
        (
            f64::from(max_x) - r,
            f64::from(max_y) - r,
            0.0,
            0.5 * std::f64::consts::PI,
        ),
        (
            f64::from(min_x) + r,
            f64::from(max_y) - r,
            0.5 * std::f64::consts::PI,
            std::f64::consts::PI,
        ),
    ];
    let steps = 6usize;
    for (cx, cy, a0, a1) in arcs {
        for step in 0..=steps {
            let t = step as f64 / steps as f64;
            let a = a0 + (a1 - a0) * t;
            let px = (cx + r * a.cos())
                .round()
                .clamp(f64::from(min_x), f64::from(max_x)) as u32;
            let py = (cy + r * a.sin())
                .round()
                .clamp(f64::from(min_y), f64::from(max_y)) as u32;
            let pt = [px, py];
            if pts.last() != Some(&pt) {
                pts.push(pt);
            }
        }
    }
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        Selection::Polygon(vec![
            [min_x, min_y],
            [max_x, min_y],
            [max_x, max_y],
            [min_x, max_y],
        ])
    } else {
        Selection::Polygon(pts)
    }
}

fn point_to_segment_distance(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= f32::EPSILON {
        return point.distance(a);
    }
    let t = ((point - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    point.distance(a + ab * t)
}

fn closest_segment(
    selection: &Selection,
    image: Rect,
    [width, height]: [u32; 2],
    pos: Pos2,
) -> Option<(usize, f32)> {
    let scale = image.size() / vec2(width as f32, height as f32);
    let edge = |x: u32, y: u32| image.min + vec2(x as f32, y as f32) * scale;
    let (points, closed, offset) = match selection {
        Selection::Polygon(points) | Selection::Freehand(points) => {
            (points.as_slice(), true, egui::Vec2::ZERO)
        }
        Selection::Polyline(points) | Selection::Freeline(points) => {
            (points.as_slice(), false, scale * 0.5)
        }
        Selection::Angle(points) => (points.as_slice(), false, scale * 0.5),
        _ => return None,
    };
    if points.len() < 2 {
        return None;
    }
    let screen_pt = |&[x, y]: &Point| edge(x, y) + offset;
    let seg_count = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    (0..seg_count)
        .map(|i| {
            let a = screen_pt(&points[i]);
            let b = screen_pt(&points[(i + 1) % points.len()]);
            (i, point_to_segment_distance(pos, a, b))
        })
        .min_by(|(_, d1), (_, d2)| d1.total_cmp(d2))
}

fn can_translate_by_click(
    selection: &Selection,
    image: Rect,
    dimensions: [u32; 2],
    pos: Pos2,
    point: Point,
) -> bool {
    match selection {
        Selection::Ellipse(roi) => {
            roi.x1 > roi.x0 && roi.y1 > roi.y0 && selection.contains(point[0], point[1])
        }
        Selection::Polygon(_) | Selection::Freehand(_) => selection.contains(point[0], point[1]),
        Selection::Polyline(_) | Selection::Freeline(_) | Selection::Angle(_) => {
            closest_segment(selection, image, dimensions, pos)
                .is_some_and(|(_, dist)| dist <= SEGMENT_HIT_RADIUS)
        }
        Selection::Mask { .. } => selection.contains(point[0], point[1]),
        Selection::Line(_)
        | Selection::Point(_)
        | Selection::MultiPoint(_)
        | Selection::Rectangle(_) => false,
    }
}

fn delete_vertex(selection: &Selection, index: usize) -> Option<Selection> {
    let mut updated = selection.clone();
    let min_points = match &updated {
        Selection::Polygon(_) | Selection::Freehand(_) => 3,
        Selection::Polyline(_) | Selection::Freeline(_) => 2,
        Selection::MultiPoint(_) => 0,
        _ => return None,
    };
    match &mut updated {
        Selection::Polygon(points)
        | Selection::Freehand(points)
        | Selection::Polyline(points)
        | Selection::Freeline(points)
        | Selection::MultiPoint(points)
            if points.len() > min_points && index < points.len() =>
        {
            points.remove(index);
            Some(updated)
        }
        _ => None,
    }
}

fn insert_vertex_near_segment(
    selection: &Selection,
    image: Rect,
    dimensions: [u32; 2],
    pos: Pos2,
    point: Point,
) -> Option<(usize, Selection)> {
    let (seg_idx, dist) = closest_segment(selection, image, dimensions, pos)?;
    if dist > SEGMENT_HIT_RADIUS {
        return None;
    }
    let mut updated = selection.clone();
    let insert_idx = seg_idx + 1;
    match &mut updated {
        Selection::Polygon(points)
        | Selection::Freehand(points)
        | Selection::Polyline(points)
        | Selection::Freeline(points)
            if insert_idx <= points.len() =>
        {
            points.insert(insert_idx, point);
            Some((insert_idx, updated))
        }
        _ => None,
    }
}

fn hit_handle(
    selection: &Selection,
    image: Rect,
    dimensions: [u32; 2],
    pos: Pos2,
) -> Option<Handle> {
    handles(selection, image, dimensions)
        .into_iter()
        .filter_map(|(handle, handle_pos)| {
            let dist = handle_pos.distance(pos);
            (dist <= HANDLE_HIT_RADIUS).then_some((handle, dist))
        })
        .min_by(|(_, d1), (_, d2)| d1.total_cmp(d2))
        .map(|(handle, _)| handle)
}

fn rendered_handles(
    selection: &Selection,
    image: Rect,
    dimensions: [u32; 2],
    hover: Option<Handle>,
    active: Option<Handle>,
) -> Vec<(Handle, Pos2)> {
    let all = handles(selection, image, dimensions);
    if !matches!(selection, Selection::Freehand(_) | Selection::Freeline(_)) || all.len() <= 2 {
        return all;
    }
    let mut kept = Vec::with_capacity(all.len());
    let mut last_kept_pos: Option<Pos2> = None;
    let is_open = matches!(selection, Selection::Freeline(_));
    let last_idx = all.len() - 1;
    for (idx, &(handle, pos)) in all.iter().enumerate() {
        let must_keep = idx == 0
            || (is_open && idx == last_idx)
            || Some(handle) == hover
            || Some(handle) == active
            || last_kept_pos.is_none_or(|prev| prev.distance(pos) >= DENSE_HANDLE_MIN_SPACING);
        if must_keep {
            kept.push((handle, pos));
            last_kept_pos = Some(pos);
        }
    }
    kept
}

fn draw_handles(
    ui: &egui::Ui,
    viewport: Rect,
    image: Rect,
    dimensions: [u32; 2],
    selection: &Selection,
    pointer_pos: Option<Pos2>,
    active: Option<Handle>,
) {
    let hover = if active.is_some() {
        None
    } else {
        pointer_pos.and_then(|pos| hit_handle(selection, image, dimensions, pos))
    };
    let painter = ui.painter_at(viewport);
    for (handle, pos) in rendered_handles(selection, image, dimensions, hover, active) {
        let is_active = Some(handle) == active;
        let is_hovered = !is_active && Some(handle) == hover;
        let (size, fill, stroke_width) = if is_active {
            (7.0, Color32::from_rgb(255, 100, 0), 1.5)
        } else if is_hovered {
            (7.0, Color32::WHITE, 1.5)
        } else {
            (5.0, Color32::YELLOW, 1.0)
        };
        if matches!(selection, Selection::Point(_) | Selection::MultiPoint(_))
            && (is_active || is_hovered)
        {
            let arm = 7.0;
            let highlight = Stroke::new(1.5, fill);
            painter.line_segment(
                [pos2(pos.x - arm, pos.y), pos2(pos.x + arm, pos.y)],
                highlight,
            );
            painter.line_segment(
                [pos2(pos.x, pos.y - arm), pos2(pos.x, pos.y + arm)],
                highlight,
            );
        }
        let mark = Rect::from_center_size(pos, vec2(size, size));
        painter.rect_filled(mark, 0.0, fill);
        painter.rect_stroke(
            mark,
            0.0,
            Stroke::new(stroke_width, Color32::BLACK),
            egui::StrokeKind::Inside,
        );
    }
}

fn handles(selection: &Selection, image: Rect, [width, height]: [u32; 2]) -> Vec<(Handle, Pos2)> {
    let scale = image.size() / vec2(width as f32, height as f32);
    let edge = |x: u32, y: u32| image.min + vec2(x as f32, y as f32) * scale;
    let vertex_handles = |points: &[Point], offset: egui::Vec2| {
        points
            .iter()
            .enumerate()
            .map(|(index, &[x, y])| (Handle::Vertex(index), edge(x, y) + offset))
            .collect()
    };
    match selection {
        Selection::Ellipse(roi) => {
            let x_pos = |axis: AxisHandle| match axis {
                AxisHandle::Min => roi.x0 as f32,
                AxisHandle::Max => roi.x1 as f32,
                AxisHandle::Fixed => (roi.x0 as f32 + roi.x1 as f32) * 0.5,
            };
            let y_pos = |axis: AxisHandle| match axis {
                AxisHandle::Min => roi.y0 as f32,
                AxisHandle::Max => roi.y1 as f32,
                AxisHandle::Fixed => (roi.y0 as f32 + roi.y1 as f32) * 0.5,
            };
            [
                (AxisHandle::Min, AxisHandle::Min),
                (AxisHandle::Max, AxisHandle::Min),
                (AxisHandle::Min, AxisHandle::Max),
                (AxisHandle::Max, AxisHandle::Max),
                (AxisHandle::Fixed, AxisHandle::Min),
                (AxisHandle::Fixed, AxisHandle::Max),
                (AxisHandle::Min, AxisHandle::Fixed),
                (AxisHandle::Max, AxisHandle::Fixed),
            ]
            .into_iter()
            .map(|(x, y)| {
                (
                    Handle::Ellipse { x, y },
                    image.min + vec2(x_pos(x), y_pos(y)) * scale,
                )
            })
            .collect()
        }
        Selection::Polygon(points) | Selection::Freehand(points) => {
            vertex_handles(points, egui::Vec2::ZERO)
        }
        Selection::Line([a, b]) => {
            let pa = edge(a[0], a[1]) + scale * 0.5;
            let pb = edge(b[0], b[1]) + scale * 0.5;
            vec![
                (Handle::Vertex(0), pa),
                (Handle::Vertex(1), pb),
                (Handle::Midpoint, pa.lerp(pb, 0.5)),
            ]
        }
        Selection::Polyline(points)
        | Selection::Freeline(points)
        | Selection::MultiPoint(points) => vertex_handles(points, scale * 0.5),
        Selection::Angle(points) => vertex_handles(points, scale * 0.5),
        Selection::Point([x, y]) => vec![(Handle::Vertex(0), edge(*x, *y) + scale * 0.5)],
        Selection::Rectangle(_) | Selection::Mask { .. } => Vec::new(),
    }
}

fn resize(handle: Handle, mut selection: Selection, point: Point) -> Selection {
    match (handle, &mut selection) {
        (Handle::Ellipse { x, y }, Selection::Ellipse(roi)) => {
            let resize_axis = |axis: AxisHandle, min: u32, max: u32, target: u32| -> (u32, u32) {
                match axis {
                    AxisHandle::Fixed => (min, max),
                    AxisHandle::Min => {
                        let fixed = max.saturating_sub(1);
                        (fixed.min(target), fixed.max(target) + 1)
                    }
                    AxisHandle::Max => (min.min(target), min.max(target) + 1),
                }
            };
            let (x0, x1) = resize_axis(x, roi.x0, roi.x1, point[0]);
            let (y0, y1) = resize_axis(y, roi.y0, roi.y1, point[1]);
            *roi = RectRoi { x0, y0, x1, y1 };
        }
        (
            Handle::Vertex(index),
            Selection::Polygon(points)
            | Selection::Freehand(points)
            | Selection::Polyline(points)
            | Selection::Freeline(points)
            | Selection::MultiPoint(points),
        ) => {
            if let Some(slot) = points.get_mut(index) {
                *slot = point;
            }
        }
        (Handle::Vertex(index), Selection::Line(points)) => {
            if let Some(slot) = points.get_mut(index) {
                *slot = point;
            }
        }
        (Handle::Vertex(index), Selection::Angle(points)) => {
            if let Some(slot) = points.get_mut(index) {
                *slot = point;
            }
        }
        (Handle::Vertex(_), Selection::Point(position)) => *position = point,
        _ => {}
    }
    selection
}

fn draw_angle_first_ray(
    ui: &egui::Ui,
    viewport: Rect,
    image: Rect,
    [width, height]: [u32; 2],
    start: Point,
    cursor: Point,
) {
    let painter = ui.painter_at(viewport);
    let scale = image.size() / vec2(width as f32, height as f32);
    let center = |[x, y]: Point| image.min + vec2(x as f32, y as f32) * scale + scale * 0.5;
    let p0 = center(start);
    let p1 = center(cursor);
    let stroke = Stroke::new(1.5, Color32::YELLOW);
    painter.line_segment([p0, p1], stroke);
    let mark = Rect::from_center_size(p0, vec2(5.0, 5.0));
    painter.rect_filled(mark, 0.0, Color32::YELLOW);
    painter.rect_stroke(
        mark,
        0.0,
        Stroke::new(1.0, Color32::BLACK),
        egui::StrokeKind::Inside,
    );
}

fn draw_with_options(
    ui: &egui::Ui,
    viewport: Rect,
    image: Rect,
    [width, height]: [u32; 2],
    selection: &Selection,
    show_point_labels: bool,
) {
    let painter = ui.painter_at(viewport);
    let scale = image.size() / vec2(width as f32, height as f32);
    let edge = |x: u32, y: u32| image.min + vec2(x as f32, y as f32) * scale;
    let center = |[x, y]: Point| edge(x, y) + scale * 0.5;
    let stroke = Stroke::new(1.5, Color32::YELLOW);
    match selection {
        Selection::Rectangle(roi) => {
            painter.rect_stroke(
                Rect::from_min_max(edge(roi.x0, roi.y0), edge(roi.x1, roi.y1)),
                0.0,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Selection::Ellipse(roi) => {
            let bounds = Rect::from_min_max(edge(roi.x0, roi.y0), edge(roi.x1, roi.y1));
            let points = (0..64)
                .map(|step| {
                    let angle = step as f32 * std::f32::consts::TAU / 64.0;
                    bounds.center() + vec2(angle.cos(), angle.sin()) * bounds.size() * 0.5
                })
                .collect();
            painter.add(egui::Shape::closed_line(points, stroke));
        }
        Selection::Polygon(points) | Selection::Freehand(points) => {
            painter.add(egui::Shape::closed_line(
                points.iter().map(|&[x, y]| edge(x, y)).collect(),
                stroke,
            ));
        }
        Selection::Line([start, end]) => {
            painter.line_segment([center(*start), center(*end)], stroke);
        }
        Selection::Polyline(points) | Selection::Freeline(points) => {
            painter.add(egui::Shape::line(
                points.iter().copied().map(center).collect(),
                stroke,
            ));
        }
        Selection::Point(point) => {
            let point = center(*point);
            painter.line_segment(
                [pos2(point.x - 5.0, point.y), pos2(point.x + 5.0, point.y)],
                stroke,
            );
            painter.line_segment(
                [pos2(point.x, point.y - 5.0), pos2(point.x, point.y + 5.0)],
                stroke,
            );
        }
        Selection::Angle(points) => {
            let c0 = center(points[0]);
            let c1 = center(points[1]);
            let c2 = center(points[2]);
            painter.line_segment([c1, c0], stroke);
            painter.line_segment([c1, c2], stroke);
            let v0 = c0 - c1;
            let v2 = c2 - c1;
            let len0 = v0.length();
            let len2 = v2.length();
            if len0 > 2.0 && len2 > 2.0 {
                let a0 = v0.y.atan2(v0.x);
                let a2 = v2.y.atan2(v2.x);
                let mut diff = (a2 - a0).rem_euclid(std::f32::consts::TAU);
                if diff > std::f32::consts::PI {
                    diff -= std::f32::consts::TAU;
                }
                let radius = 18.0_f32.min(len0 * 0.45).min(len2 * 0.45);
                if radius >= 3.0 && diff.abs() > 1e-3 {
                    let arc_pts: Vec<Pos2> = (0..=20)
                        .map(|step| {
                            let ang = a0 + diff * (step as f32 / 20.0);
                            c1 + vec2(ang.cos(), ang.sin()) * radius
                        })
                        .collect();
                    painter.add(egui::Shape::line(
                        arc_pts,
                        Stroke::new(1.2, Color32::YELLOW),
                    ));
                }
            }
            let deg = Selection::angle_degrees(*points);
            let label = format!("angle={deg:.1}°");
            let galley = painter.layout_no_wrap(label, FontId::proportional(11.5), Color32::YELLOW);
            let pad = vec2(4.0, 2.0);
            let pill_size = galley.size() + pad * 2.0;
            let raw_pos = c1 + vec2(10.0, -20.0);
            let px = raw_pos.x.clamp(
                viewport.min.x,
                (viewport.max.x - pill_size.x).max(viewport.min.x),
            );
            let py = raw_pos.y.clamp(
                viewport.min.y,
                (viewport.max.y - pill_size.y).max(viewport.min.y),
            );
            let pill = Rect::from_min_size(pos2(px, py), pill_size);
            painter.rect_filled(pill, 2.0, Color32::from_black_alpha(170));
            painter.galley(pill.min + pad, galley, Color32::YELLOW);
        }
        Selection::MultiPoint(points) => {
            for (index, &point) in points.iter().enumerate() {
                let point = center(point);
                painter.line_segment(
                    [pos2(point.x - 5.0, point.y), pos2(point.x + 5.0, point.y)],
                    stroke,
                );
                painter.line_segment(
                    [pos2(point.x, point.y - 5.0), pos2(point.x, point.y + 5.0)],
                    stroke,
                );
                if show_point_labels {
                    painter.text(
                        point + vec2(6.0, -8.0),
                        Align2::LEFT_CENTER,
                        format!("{}", index + 1),
                        FontId::proportional(11.0),
                        Color32::YELLOW,
                    );
                }
            }
        }
        Selection::Mask { bounds, mask } => {
            let w = bounds.width() as usize;
            let h = bounds.height() as usize;
            if w > 0 && h > 0 && w.checked_mul(h) == Some(mask.len()) {
                for ly in 0..h {
                    let y = bounds.y0 + ly as u32;
                    let mut lx = 0usize;
                    while lx < w {
                        let top = mask[ly * w + lx] && (ly == 0 || !mask[(ly - 1) * w + lx]);
                        if top {
                            let start = lx;
                            while lx < w
                                && mask[ly * w + lx]
                                && (ly == 0 || !mask[(ly - 1) * w + lx])
                            {
                                lx += 1;
                            }
                            painter.line_segment(
                                [
                                    edge(bounds.x0 + start as u32, y),
                                    edge(bounds.x0 + lx as u32, y),
                                ],
                                stroke,
                            );
                        } else {
                            lx += 1;
                        }
                    }
                    lx = 0;
                    while lx < w {
                        let bottom = mask[ly * w + lx] && (ly + 1 == h || !mask[(ly + 1) * w + lx]);
                        if bottom {
                            let start = lx;
                            while lx < w
                                && mask[ly * w + lx]
                                && (ly + 1 == h || !mask[(ly + 1) * w + lx])
                            {
                                lx += 1;
                            }
                            painter.line_segment(
                                [
                                    edge(bounds.x0 + start as u32, y + 1),
                                    edge(bounds.x0 + lx as u32, y + 1),
                                ],
                                stroke,
                            );
                        } else {
                            lx += 1;
                        }
                    }
                }
                for lx in 0..w {
                    let x = bounds.x0 + lx as u32;
                    let mut ly = 0usize;
                    while ly < h {
                        let left = mask[ly * w + lx] && (lx == 0 || !mask[ly * w + (lx - 1)]);
                        if left {
                            let start = ly;
                            while ly < h
                                && mask[ly * w + lx]
                                && (lx == 0 || !mask[ly * w + (lx - 1)])
                            {
                                ly += 1;
                            }
                            painter.line_segment(
                                [
                                    edge(x, bounds.y0 + start as u32),
                                    edge(x, bounds.y0 + ly as u32),
                                ],
                                stroke,
                            );
                        } else {
                            ly += 1;
                        }
                    }
                    ly = 0;
                    while ly < h {
                        let right = mask[ly * w + lx] && (lx + 1 == w || !mask[ly * w + (lx + 1)]);
                        if right {
                            let start = ly;
                            while ly < h
                                && mask[ly * w + lx]
                                && (lx + 1 == w || !mask[ly * w + (lx + 1)])
                            {
                                ly += 1;
                            }
                            painter.line_segment(
                                [
                                    edge(x + 1, bounds.y0 + start as u32),
                                    edge(x + 1, bounds.y0 + ly as u32),
                                ],
                                stroke,
                            );
                        } else {
                            ly += 1;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_frame(
        ctx: &egui::Context,
        time: f64,
        input_state: &mut ShapeInput,
        events: Vec<egui::Event>,
        tool: Option<Shape>,
        selected: Option<&Selection>,
    ) -> Option<Selection> {
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let mut raw = egui::RawInput {
            screen_rect: Some(viewport),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let mut full = ctx.run_ui(raw.take(), |ui| {
            out = input_state.show(ui, viewport, viewport, [10, 10], tool, selected);
        });
        full.textures_delta.clear();
        out
    }

    fn px(x: u32, y: u32) -> Pos2 {
        pos2(x as f32 * 10.0 + 5.0, y as f32 * 10.0 + 5.0)
    }

    fn click_events(pos: Pos2, button: PointerButton) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    #[test]
    fn polyline_click_finish_and_freeline_drag_and_handles() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let mut time = 0.0;

        // Polyline click-to-add vertices and finish with Enter
        for [x, y] in [[1, 1], [4, 3], [6, 2]] {
            time += 1.0;
            assert_eq!(
                run_frame(
                    &ctx,
                    time,
                    &mut input,
                    click_events(px(x, y), PointerButton::Primary),
                    Some(Shape::Polyline),
                    None,
                ),
                None
            );
        }
        time += 0.1;
        let completed_poly = run_frame(
            &ctx,
            time,
            &mut input,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            Some(Shape::Polyline),
            None,
        );
        assert_eq!(
            completed_poly,
            Some(Selection::Polyline(vec![[1, 1], [4, 3], [6, 2]]))
        );

        // Polyline finishes on right-click (secondary button)
        for [x, y] in [[1, 2], [3, 4]] {
            time += 1.0;
            run_frame(
                &ctx,
                time,
                &mut input,
                click_events(px(x, y), PointerButton::Primary),
                Some(Shape::Polyline),
                None,
            );
        }
        time += 0.1;
        let right_click_poly = run_frame(
            &ctx,
            time,
            &mut input,
            click_events(px(3, 4), PointerButton::Secondary),
            Some(Shape::Polyline),
            None,
        );
        assert_eq!(
            right_click_poly,
            Some(Selection::Polyline(vec![[1, 2], [3, 4]]))
        );

        // Polyline also finishes on double-click
        time += 1.0;
        run_frame(
            &ctx,
            time,
            &mut input,
            click_events(px(2, 2), PointerButton::Primary),
            Some(Shape::Polyline),
            None,
        );
        time += 1.0;
        run_frame(
            &ctx,
            time,
            &mut input,
            click_events(px(5, 4), PointerButton::Primary),
            Some(Shape::Polyline),
            None,
        );
        time += 0.1;
        let double_click_poly = run_frame(
            &ctx,
            time,
            &mut input,
            click_events(px(5, 4), PointerButton::Primary),
            Some(Shape::Polyline),
            None,
        );
        assert_eq!(
            double_click_poly,
            Some(Selection::Polyline(vec![[2, 2], [5, 4]]))
        );

        // Freeline drag-to-draw open polyline
        time += 1.0;
        let completed_free = run_frame(
            &ctx,
            time,
            &mut input,
            vec![
                egui::Event::PointerMoved(px(1, 1)),
                egui::Event::PointerButton {
                    pos: px(1, 1),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerMoved(px(3, 2)),
                egui::Event::PointerMoved(px(5, 4)),
                egui::Event::PointerButton {
                    pos: px(5, 4),
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            Some(Shape::Freeline),
            None,
        );
        assert_eq!(
            completed_free,
            Some(Selection::Freeline(vec![[1, 1], [3, 2], [5, 4]]))
        );

        // Vertex handle drag resizes a Polyline/Freeline vertex
        let existing = Selection::Freeline(vec![[1, 1], [3, 2], [5, 4]]);
        time += 1.0;
        let resized = run_frame(
            &ctx,
            time,
            &mut input,
            vec![
                egui::Event::PointerMoved(px(3, 2)),
                egui::Event::PointerButton {
                    pos: px(3, 2),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerMoved(px(3, 6)),
                egui::Event::PointerButton {
                    pos: px(3, 6),
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            Some(Shape::Freeline),
            Some(&existing),
        );
        assert_eq!(
            resized,
            Some(Selection::Freeline(vec![[1, 1], [3, 6], [5, 4]]))
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_interactive_frame(
        ctx: &egui::Context,
        time: f64,
        input_state: &mut ShapeInput,
        events: Vec<egui::Event>,
        viewport: Rect,
        image: Rect,
        dimensions: [u32; 2],
        tool: Option<Shape>,
        selected: Option<&Selection>,
        allow_edit_existing: bool,
    ) -> Option<Selection> {
        let mut raw = egui::RawInput {
            screen_rect: Some(viewport),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let mut full = ctx.run_ui(raw.take(), |ui| {
            out = input_state.show_interactive(
                ui,
                viewport,
                image,
                dimensions,
                tool,
                selected,
                allow_edit_existing,
            );
        });
        full.textures_delta.clear();
        out
    }

    fn drag_events(from: Pos2, to: Pos2, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(from),
            egui::Event::PointerButton {
                pos: from,
                button: PointerButton::Primary,
                pressed: true,
                modifiers,
            },
            egui::Event::PointerMoved(to),
            egui::Event::PointerButton {
                pos: to,
                button: PointerButton::Primary,
                pressed: false,
                modifiers,
            },
        ]
    }

    fn click_with_modifiers(pos: Pos2, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers,
            },
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers,
            },
        ]
    }

    fn edge_pos(x: f32, y: f32) -> Pos2 {
        pos2(x * 10.0, y * 10.0)
    }

    #[test]
    fn ellipse_eight_handles_resize_and_interior_move() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let base = Selection::Ellipse(RectRoi {
            x0: 2,
            y0: 2,
            x1: 6,
            y1: 6,
        });
        assert_eq!(handles(&base, rect, [10, 10]).len(), 8);

        // North midpoint (x=4, y=2) dragged to y=1
        let north = run_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(
                edge_pos(4.0, 2.0),
                edge_pos(4.0, 1.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            north,
            Some(Selection::Ellipse(RectRoi {
                x0: 2,
                y0: 1,
                x1: 6,
                y1: 6,
            }))
        );

        // South midpoint (x=4, y=6) dragged to y=8
        let south = run_frame(
            &ctx,
            2.0,
            &mut input,
            drag_events(
                edge_pos(4.0, 6.0),
                edge_pos(4.0, 8.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            south,
            Some(Selection::Ellipse(RectRoi {
                x0: 2,
                y0: 2,
                x1: 6,
                y1: 9,
            }))
        );

        // West midpoint (x=2, y=4) dragged to x=0
        let west = run_frame(
            &ctx,
            3.0,
            &mut input,
            drag_events(
                edge_pos(2.0, 4.0),
                edge_pos(0.0, 4.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            west,
            Some(Selection::Ellipse(RectRoi {
                x0: 0,
                y0: 2,
                x1: 6,
                y1: 6,
            }))
        );

        // East midpoint (x=6, y=4) dragged to x=8
        let east = run_frame(
            &ctx,
            4.0,
            &mut input,
            drag_events(
                edge_pos(6.0, 4.0),
                edge_pos(8.0, 4.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            east,
            Some(Selection::Ellipse(RectRoi {
                x0: 2,
                y0: 2,
                x1: 9,
                y1: 6,
            }))
        );

        // Corner handles: NW, NE, SW, SE
        let nw = run_frame(
            &ctx,
            5.0,
            &mut input,
            drag_events(
                edge_pos(2.0, 2.0),
                edge_pos(1.0, 1.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            nw,
            Some(Selection::Ellipse(RectRoi {
                x0: 1,
                y0: 1,
                x1: 6,
                y1: 6,
            }))
        );

        let ne = run_frame(
            &ctx,
            6.0,
            &mut input,
            drag_events(
                edge_pos(6.0, 2.0),
                edge_pos(7.0, 1.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            ne,
            Some(Selection::Ellipse(RectRoi {
                x0: 2,
                y0: 1,
                x1: 8,
                y1: 6,
            }))
        );

        let sw = run_frame(
            &ctx,
            7.0,
            &mut input,
            drag_events(
                edge_pos(2.0, 6.0),
                edge_pos(1.0, 7.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            sw,
            Some(Selection::Ellipse(RectRoi {
                x0: 1,
                y0: 2,
                x1: 6,
                y1: 8,
            }))
        );

        let se = run_frame(
            &ctx,
            8.0,
            &mut input,
            drag_events(
                edge_pos(6.0, 6.0),
                edge_pos(7.0, 7.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            se,
            Some(Selection::Ellipse(RectRoi {
                x0: 2,
                y0: 2,
                x1: 8,
                y1: 8,
            }))
        );

        // Interior click-drag translates without Shift
        let moved = run_frame(
            &ctx,
            9.0,
            &mut input,
            drag_events(px(4, 4), px(6, 5), egui::Modifiers::NONE),
            Some(Shape::Ellipse),
            Some(&base),
        );
        assert_eq!(
            moved,
            Some(Selection::Ellipse(RectRoi {
                x0: 4,
                y0: 3,
                x1: 8,
                y1: 7,
            }))
        );
    }

    #[test]
    fn polygon_vertex_drag_insert_delete_and_interior_move() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let poly = Selection::Polygon(vec![[2, 2], [6, 2], [6, 6], [2, 6]]);

        // Drag vertex 1 from [6, 2] to [8, 1]
        let dragged = run_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(
                edge_pos(6.0, 2.0),
                edge_pos(8.0, 1.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Polygon),
            Some(&poly),
        );
        assert_eq!(
            dragged,
            Some(Selection::Polygon(vec![[2, 2], [8, 1], [6, 6], [2, 6]]))
        );

        // Shift+click on top edge inserts a vertex between [2, 2] and [6, 2]
        let inserted = run_frame(
            &ctx,
            2.0,
            &mut input,
            click_with_modifiers(edge_pos(4.0, 2.0), egui::Modifiers::SHIFT),
            Some(Shape::Polygon),
            Some(&poly),
        );
        assert_eq!(
            inserted,
            Some(Selection::Polygon(vec![
                [2, 2],
                [4, 2],
                [6, 2],
                [6, 6],
                [2, 6]
            ]))
        );

        // Alt+click deletes vertex when len > 3
        let deleted = run_frame(
            &ctx,
            3.0,
            &mut input,
            click_with_modifiers(edge_pos(6.0, 2.0), egui::Modifiers::ALT),
            Some(Shape::Polygon),
            Some(&poly),
        );
        let triangle = Selection::Polygon(vec![[2, 2], [6, 6], [2, 6]]);
        assert_eq!(deleted, Some(triangle.clone()));

        // Alt+click refuses to delete when len == 3
        let not_deleted = run_frame(
            &ctx,
            4.0,
            &mut input,
            click_with_modifiers(edge_pos(2.0, 2.0), egui::Modifiers::ALT),
            Some(Shape::Polygon),
            Some(&triangle),
        );
        assert_eq!(not_deleted, None);

        // Interior click-drag translates without Shift
        let moved = run_frame(
            &ctx,
            5.0,
            &mut input,
            drag_events(px(4, 4), px(5, 6), egui::Modifiers::NONE),
            Some(Shape::Polygon),
            Some(&poly),
        );
        assert_eq!(
            moved,
            Some(Selection::Polygon(vec![[3, 4], [7, 4], [7, 8], [3, 8]]))
        );
    }

    #[test]
    fn freehand_drag_insert_delete_move_and_dense_handle_filtering() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let freehand = Selection::Freehand(vec![[2, 2], [6, 2], [6, 6], [2, 6]]);

        // Drag vertex 2
        let dragged = run_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(
                edge_pos(6.0, 6.0),
                edge_pos(7.0, 7.0),
                egui::Modifiers::NONE,
            ),
            Some(Shape::Freehand),
            Some(&freehand),
        );
        assert_eq!(
            dragged,
            Some(Selection::Freehand(vec![[2, 2], [6, 2], [7, 7], [2, 6]]))
        );

        // Interior click-drag translates without Shift
        let moved = run_frame(
            &ctx,
            2.0,
            &mut input,
            drag_events(px(4, 4), px(5, 5), egui::Modifiers::NONE),
            Some(Shape::Freehand),
            Some(&freehand),
        );
        assert_eq!(
            moved,
            Some(Selection::Freehand(vec![[3, 3], [7, 3], [7, 7], [3, 7]]))
        );

        // Shift+click inserts on closing edge (between [2, 6] and [2, 2])
        let inserted = run_frame(
            &ctx,
            3.0,
            &mut input,
            click_with_modifiers(edge_pos(2.0, 4.0), egui::Modifiers::SHIFT),
            Some(Shape::Freehand),
            Some(&freehand),
        );
        assert_eq!(
            inserted,
            Some(Selection::Freehand(vec![
                [2, 2],
                [6, 2],
                [6, 6],
                [2, 6],
                [2, 4]
            ]))
        );

        // Alt+click deletes vertex when len > 3, refuses when len == 3
        let deleted = run_frame(
            &ctx,
            4.0,
            &mut input,
            click_with_modifiers(edge_pos(2.0, 6.0), egui::Modifiers::ALT),
            Some(Shape::Freehand),
            Some(&freehand),
        );
        let tri = Selection::Freehand(vec![[2, 2], [6, 2], [6, 6]]);
        assert_eq!(deleted, Some(tri.clone()));
        assert_eq!(
            run_frame(
                &ctx,
                5.0,
                &mut input,
                click_with_modifiers(edge_pos(2.0, 2.0), egui::Modifiers::ALT),
                Some(Shape::Freehand),
                Some(&tri),
            ),
            None
        );

        // Dense Freehand path: visual handles are thinned, closest vertex hit-test still works,
        // and hovered vertex is preserved in rendered_handles.
        let dense_points: Vec<Point> = (10..50).map(|x| [x, 20]).collect();
        let dense = Selection::Freehand(dense_points);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let displayed = rendered_handles(&dense, rect, [100, 100], None, None);
        assert!(displayed.len() < 40);
        assert!(displayed.len() >= 4);
        assert_eq!(
            hit_handle(&dense, rect, [100, 100], pos2(25.2, 20.0)),
            Some(Handle::Vertex(15))
        );
        let with_hover = rendered_handles(&dense, rect, [100, 100], Some(Handle::Vertex(15)), None);
        assert!(
            with_hover
                .iter()
                .any(|(handle, _)| *handle == Handle::Vertex(15))
        );
    }

    #[test]
    fn line_endpoints_and_midpoint_move() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let line = Selection::Line([[2, 2], [6, 4]]);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        assert_eq!(handles(&line, rect, [10, 10]).len(), 3);

        // Drag endpoint 0 from [2, 2] to [1, 3]
        let end0 = run_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(px(2, 2), px(1, 3), egui::Modifiers::NONE),
            Some(Shape::Line),
            Some(&line),
        );
        assert_eq!(end0, Some(Selection::Line([[1, 3], [6, 4]])));

        // Drag endpoint 1 from [6, 4] to [8, 7]
        let end1 = run_frame(
            &ctx,
            2.0,
            &mut input,
            drag_events(px(6, 4), px(8, 7), egui::Modifiers::NONE),
            Some(Shape::Line),
            Some(&line),
        );
        assert_eq!(end1, Some(Selection::Line([[2, 2], [8, 7]])));

        // Drag center midpoint (x=4, y=3) to [6, 5] translates line without Shift
        let mid = px(2, 2).lerp(px(6, 4), 0.5);
        let moved = run_frame(
            &ctx,
            3.0,
            &mut input,
            drag_events(mid, px(6, 5), egui::Modifiers::NONE),
            Some(Shape::Line),
            Some(&line),
        );
        assert_eq!(moved, Some(Selection::Line([[4, 4], [8, 6]])));
    }

    #[test]
    fn polyline_and_freeline_drag_insert_delete_and_segment_move() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();

        for (shape, make) in [
            (
                Shape::Polyline,
                Selection::Polyline as fn(Vec<Point>) -> Selection,
            ),
            (
                Shape::Freeline,
                Selection::Freeline as fn(Vec<Point>) -> Selection,
            ),
        ] {
            let roi = make(vec![[1, 2], [5, 2], [7, 6]]);

            // Vertex drag
            let dragged = run_frame(
                &ctx,
                1.0,
                &mut input,
                drag_events(px(5, 2), px(5, 4), egui::Modifiers::NONE),
                Some(shape),
                Some(&roi),
            );
            assert_eq!(dragged, Some(make(vec![[1, 2], [5, 4], [7, 6]])));

            // Shift+click near first segment inserts vertex between [1, 2] and [5, 2]
            let inserted = run_frame(
                &ctx,
                2.0,
                &mut input,
                click_with_modifiers(px(3, 2), egui::Modifiers::SHIFT),
                Some(shape),
                Some(&roi),
            );
            assert_eq!(inserted, Some(make(vec![[1, 2], [3, 2], [5, 2], [7, 6]])));

            // Alt+click deletes vertex when len > 2
            let deleted = run_frame(
                &ctx,
                3.0,
                &mut input,
                click_with_modifiers(px(5, 2), egui::Modifiers::ALT),
                Some(shape),
                Some(&roi),
            );
            let two_pts = make(vec![[1, 2], [7, 6]]);
            assert_eq!(deleted, Some(two_pts.clone()));

            // Alt+click refuses to delete when len == 2
            assert_eq!(
                run_frame(
                    &ctx,
                    4.0,
                    &mut input,
                    click_with_modifiers(px(1, 2), egui::Modifiers::ALT),
                    Some(shape),
                    Some(&two_pts),
                ),
                None
            );

            // Near-segment drag-to-translate without Shift
            let moved = run_frame(
                &ctx,
                5.0,
                &mut input,
                drag_events(px(3, 2), px(4, 5), egui::Modifiers::NONE),
                Some(shape),
                Some(&roi),
            );
            assert_eq!(moved, Some(make(vec![[2, 5], [6, 5], [8, 9]])));
        }
    }

    #[test]
    fn point_crosshair_handle_drag_without_shift() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let pt = Selection::Point([3, 4]);

        // Dragging existing crosshair handle moves point without Shift
        let moved = run_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(pos2(38.0, 45.0), px(7, 8), egui::Modifiers::NONE),
            Some(Shape::Point),
            Some(&pt),
        );
        assert_eq!(moved, Some(Selection::Point([7, 8])));

        // Clicking away from existing handle creates a new point
        let created = run_frame(
            &ctx,
            2.0,
            &mut input,
            click_events(px(1, 1), PointerButton::Primary),
            Some(Shape::Point),
            Some(&pt),
        );
        assert_eq!(created, Some(Selection::Point([1, 1])));
    }

    #[test]
    fn boundary_edge_handles_remain_grabbable() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(120.0, 120.0));
        let image = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 100.0));
        let edge_ellipse = Selection::Ellipse(RectRoi {
            x0: 4,
            y0: 4,
            x1: 10,
            y1: 10,
        });

        // East handle sits at x == width (screen x = 110.0); click at 113.0 is outside `image`
        // but inside `viewport` and within 6.0px of the handle.
        let east_outside_click = pos2(113.0, 80.0);
        assert!(!image.contains(east_outside_click));
        assert!(viewport.contains(east_outside_click));
        let resized_east = run_interactive_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(east_outside_click, pos2(85.0, 80.0), egui::Modifiers::NONE),
            viewport,
            image,
            [10, 10],
            Some(Shape::Ellipse),
            Some(&edge_ellipse),
            true,
        );
        assert_eq!(
            resized_east,
            Some(Selection::Ellipse(RectRoi {
                x0: 4,
                y0: 4,
                x1: 8,
                y1: 10,
            }))
        );

        // South handle sits at y == height (screen y = 110.0); click at 113.0 is outside `image`.
        let south_outside_click = pos2(80.0, 113.0);
        assert!(!image.contains(south_outside_click));
        let resized_south = run_interactive_frame(
            &ctx,
            2.0,
            &mut input,
            drag_events(south_outside_click, pos2(80.0, 85.0), egui::Modifiers::NONE),
            viewport,
            image,
            [10, 10],
            Some(Shape::Ellipse),
            Some(&edge_ellipse),
            true,
        );
        assert_eq!(
            resized_south,
            Some(Selection::Ellipse(RectRoi {
                x0: 4,
                y0: 4,
                x1: 10,
                y1: 8,
            }))
        );
    }

    #[test]
    fn allow_edit_existing_works_when_tool_is_none_and_reports_is_active() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let poly = Selection::Polygon(vec![[2, 2], [6, 2], [6, 6], [2, 6]]);

        // Empty background click when tool == None should NOT consume pointer or activate
        let empty = run_interactive_frame(
            &ctx,
            1.0,
            &mut input,
            click_events(px(9, 9), PointerButton::Primary),
            rect,
            rect,
            [10, 10],
            None,
            Some(&poly),
            true,
        );
        assert_eq!(empty, None);
        assert!(!input.is_active());

        // Pressing a handle when tool == None and allow_edit_existing == true activates ShapeInput
        let press_only = run_interactive_frame(
            &ctx,
            2.0,
            &mut input,
            vec![
                egui::Event::PointerMoved(edge_pos(6.0, 2.0)),
                egui::Event::PointerButton {
                    pos: edge_pos(6.0, 2.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            rect,
            rect,
            [10, 10],
            None,
            Some(&poly),
            true,
        );
        assert_eq!(press_only, None);
        assert!(input.is_active());

        // Releasing completes the vertex drag
        let released = run_interactive_frame(
            &ctx,
            3.0,
            &mut input,
            vec![
                egui::Event::PointerMoved(edge_pos(8.0, 1.0)),
                egui::Event::PointerButton {
                    pos: edge_pos(8.0, 1.0),
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            rect,
            rect,
            [10, 10],
            None,
            Some(&poly),
            true,
        );
        assert_eq!(
            released,
            Some(Selection::Polygon(vec![[2, 2], [8, 1], [6, 6], [2, 6]]))
        );
        assert!(input.is_active());

        // Next idle frame clears is_active()
        let idle = run_interactive_frame(
            &ctx,
            4.0,
            &mut input,
            Vec::new(),
            rect,
            rect,
            [10, 10],
            None,
            Some(&poly),
            true,
        );
        assert_eq!(idle, None);
        assert!(!input.is_active());

        // Interior translate, Shift+insert, Alt+delete also work with tool == None
        let moved = run_interactive_frame(
            &ctx,
            5.0,
            &mut input,
            drag_events(px(4, 4), px(5, 5), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            None,
            Some(&poly),
            true,
        );
        assert_eq!(
            moved,
            Some(Selection::Polygon(vec![[3, 3], [7, 3], [7, 7], [3, 7]]))
        );

        // When allow_edit_existing == false and tool == None, editing is disabled
        let ignored = run_interactive_frame(
            &ctx,
            6.0,
            &mut input,
            drag_events(
                edge_pos(6.0, 2.0),
                edge_pos(8.0, 1.0),
                egui::Modifiers::NONE,
            ),
            rect,
            rect,
            [10, 10],
            None,
            Some(&poly),
            false,
        );
        assert_eq!(ignored, None);
        assert!(!input.is_active());
    }

    #[allow(clippy::too_many_arguments)]
    fn run_tool_frame(
        ctx: &egui::Context,
        time: f64,
        input_state: &mut ShapeInput,
        events: Vec<egui::Event>,
        viewport: Rect,
        image: Rect,
        dimensions: [u32; 2],
        tool: Option<SelectionTool>,
        selected: Option<&Selection>,
        allow_edit_existing: bool,
    ) -> Option<Selection> {
        let mut raw = egui::RawInput {
            screen_rect: Some(viewport),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let mut full = ctx.run_ui(raw.take(), |ui| {
            out = input_state.show_tool(
                ui,
                viewport,
                image,
                dimensions,
                tool,
                selected,
                allow_edit_existing,
            );
        });
        full.textures_delta.clear();
        out
    }

    #[test]
    fn angle_three_click_handle_drag_and_segment_translate() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));

        // 1. 3-click placement: [5, 2] -> [2, 2] -> [2, 6]
        assert_eq!(
            run_tool_frame(
                &ctx,
                1.0,
                &mut input,
                click_events(px(5, 2), PointerButton::Primary),
                rect,
                rect,
                [10, 10],
                Some(SelectionTool::Angle),
                None,
                true,
            ),
            None
        );
        assert!(input.is_active());

        assert_eq!(
            run_tool_frame(
                &ctx,
                2.0,
                &mut input,
                click_events(px(2, 2), PointerButton::Primary),
                rect,
                rect,
                [10, 10],
                Some(SelectionTool::Angle),
                None,
                true,
            ),
            None
        );

        let placed = run_tool_frame(
            &ctx,
            3.0,
            &mut input,
            click_events(px(2, 6), PointerButton::Primary),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::Angle),
            None,
            true,
        );
        let angle = Selection::Angle([[5, 2], [2, 2], [2, 6]]);
        assert_eq!(placed, Some(angle.clone()));
        assert_eq!(handles(&angle, rect, [10, 10]).len(), 3);

        // 2. Drag vertex p0 [5, 2] -> [7, 4]
        let edited_p0 = run_tool_frame(
            &ctx,
            4.0,
            &mut input,
            drag_events(px(5, 2), px(7, 4), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::Angle),
            Some(&angle),
            true,
        );
        assert_eq!(edited_p0, Some(Selection::Angle([[7, 4], [2, 2], [2, 6]])));

        // 3. Drag vertex p1 (apex) [2, 2] -> [1, 1]
        let edited_p1 = run_tool_frame(
            &ctx,
            5.0,
            &mut input,
            drag_events(px(2, 2), px(1, 1), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::Angle),
            Some(&angle),
            true,
        );
        assert_eq!(edited_p1, Some(Selection::Angle([[5, 2], [1, 1], [2, 6]])));

        // 4. Drag near segment (between [5,2] and [2,2], e.g. [3,2] away from handles) translates
        let translated = run_tool_frame(
            &ctx,
            6.0,
            &mut input,
            drag_events(px(3, 2), px(4, 3), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::Angle),
            Some(&angle),
            true,
        );
        assert_eq!(translated, Some(Selection::Angle([[6, 3], [3, 3], [3, 7]])));
    }

    #[test]
    fn multipoint_append_move_and_alt_delete() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));

        // 1. First click starts MultiPoint
        let first = run_tool_frame(
            &ctx,
            1.0,
            &mut input,
            click_events(px(2, 2), PointerButton::Primary),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::MultiPoint),
            None,
            true,
        );
        assert_eq!(first, Some(Selection::MultiPoint(vec![[2, 2]])));

        // 2. Second click appends
        let sel1 = first.unwrap();
        let second = run_tool_frame(
            &ctx,
            2.0,
            &mut input,
            click_events(px(6, 4), PointerButton::Primary),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::MultiPoint),
            Some(&sel1),
            true,
        );
        let sel2 = Selection::MultiPoint(vec![[2, 2], [6, 4]]);
        assert_eq!(second, Some(sel2.clone()));

        // 3. Drag first handle from [2, 2] to [3, 7]
        let moved = run_tool_frame(
            &ctx,
            3.0,
            &mut input,
            drag_events(px(2, 2), px(3, 7), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::MultiPoint),
            Some(&sel2),
            true,
        );
        assert_eq!(moved, Some(Selection::MultiPoint(vec![[3, 7], [6, 4]])));

        // 4. Alt+click removes a point when >1, and clears last when ==1
        let deleted_one = run_tool_frame(
            &ctx,
            4.0,
            &mut input,
            click_with_modifiers(px(6, 4), egui::Modifiers::ALT),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::MultiPoint),
            Some(&sel2),
            true,
        );
        let remaining = Selection::MultiPoint(vec![[2, 2]]);
        assert_eq!(deleted_one, Some(remaining.clone()));

        let cleared_last = run_tool_frame(
            &ctx,
            5.0,
            &mut input,
            click_with_modifiers(px(2, 2), egui::Modifiers::ALT),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::MultiPoint),
            Some(&remaining),
            true,
        );
        assert_eq!(cleared_last, Some(Selection::MultiPoint(Vec::new())));
    }

    #[test]
    fn mask_boundary_renders_and_translates_and_rounded_rect_creates_valid_polygon() {
        let ctx = egui::Context::default();
        let mut input = ShapeInput::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));

        // L-shaped mask in 3x2 bounds at (2, 2)..(5, 4)
        let mask = Selection::Mask {
            bounds: RectRoi {
                x0: 2,
                y0: 2,
                x1: 5,
                y1: 4,
            },
            mask: vec![true, true, false, true, false, false],
        };

        // Clicking on a `true` cell (2, 2) and dragging to (4, 5) translates mask by (+2, +3)
        let translated = run_tool_frame(
            &ctx,
            1.0,
            &mut input,
            drag_events(px(2, 2), px(4, 5), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            None,
            Some(&mask),
            true,
        );
        assert_eq!(
            translated,
            Some(Selection::Mask {
                bounds: RectRoi {
                    x0: 4,
                    y0: 5,
                    x1: 7,
                    y1: 7,
                },
                mask: vec![true, true, false, true, false, false],
            })
        );

        // RoundedRect drag produces a valid Polygon inside image bounds
        input.set_rounded_rect_corner_radius(3.0);
        assert_eq!(input.rounded_rect_corner_radius(), 3.0);
        input.set_show_point_labels(false);
        assert!(!input.show_point_labels());
        let rounded = run_tool_frame(
            &ctx,
            2.0,
            &mut input,
            drag_events(px(1, 1), px(8, 8), egui::Modifiers::NONE),
            rect,
            rect,
            [10, 10],
            Some(SelectionTool::RoundedRect),
            None,
            true,
        );
        match rounded {
            Some(Selection::Polygon(pts)) => {
                assert!(pts.len() >= 4);
                let bounds = Selection::Polygon(pts).bounds().unwrap();
                assert!(bounds.x0 >= 1 && bounds.y0 >= 1 && bounds.x1 <= 9 && bounds.y1 <= 9);
            }
            other => panic!("expected Polygon from RoundedRect, got {other:?}"),
        }
        let direct_rr = ShapeInput::rounded_rect_polygon(
            RectRoi {
                x0: 0,
                y0: 0,
                x1: 10,
                y1: 10,
            },
            0.0,
        );
        assert!(matches!(direct_rr, Selection::Polygon(pts) if pts.len() == 4));
    }
}
