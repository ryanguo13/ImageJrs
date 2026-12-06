use eframe::egui::{self, Color32, PointerButton, Pos2, Rect, Stroke, pos2, vec2};
use imagejrs_core::{Point, RectRoi, Selection};

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    Ellipse,
    Polygon,
    Freehand,
    Line,
    Polyline,
    Freeline,
    Point,
}

#[derive(Default)]
pub struct ShapeInput {
    points: Vec<Point>,
    moving: Option<(Point, Selection)>,
    resizing: Option<(Handle, Selection)>,
    cursor: Option<Point>,
    active_tool: Option<Shape>,
}

#[derive(Clone, Copy)]
enum Handle {
    Corner { right: bool, bottom: bool },
    Vertex(usize),
}

impl ShapeInput {
    pub fn show(
        &mut self,
        ui: &egui::Ui,
        viewport: Rect,
        image: Rect,
        dimensions: [u32; 2],
        tool: Option<Shape>,
        selected: Option<&Selection>,
    ) -> Option<Selection> {
        let [width, height] = dimensions;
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
        if let Some(tool) = tool {
            ui.input(|input| {
                for event in &input.events {
                    match event {
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed: true,
                            modifiers,
                        } if viewport.contains(*pos) && image.contains(*pos) => {
                            let point = coordinate(*pos);
                            self.cursor = Some(point);
                            if let Some(selection) = selected
                                && let Some(handle) = handles(selection, image, dimensions)
                                    .into_iter()
                                    .find(|(_, position)| position.distance(*pos) <= 6.0)
                                    .map(|(handle, _)| handle)
                            {
                                self.resizing = Some((handle, selection.clone()));
                            } else if modifiers.shift
                                && let Some(selection) = selected
                            {
                                self.moving = Some((point, selection.clone()));
                            } else if tool == Shape::Point {
                                completed = Some(Selection::Point(point));
                            } else if tool == Shape::Polyline {
                                if input.pointer.button_double_clicked(PointerButton::Primary) {
                                    if self.points.len() >= 2 {
                                        completed = Some(Selection::Polyline(std::mem::take(
                                            &mut self.points,
                                        )));
                                    }
                                } else if self.points.last() != Some(&point) {
                                    self.points.push(point);
                                }
                            } else if tool == Shape::Polygon {
                                self.points.push(point);
                            } else {
                                self.points.clear();
                                self.points.push(point);
                            }
                        }
                        egui::Event::PointerMoved(position) => {
                            let point = coordinate(*position);
                            self.cursor = Some(point);
                            if matches!(tool, Shape::Freehand | Shape::Freeline)
                                && self.moving.is_none()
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
                            let end = coordinate(*pos);
                            if let Some((handle, selection)) = self.resizing.take() {
                                completed = Some(resize(handle, selection, end));
                            } else if let Some((start, mut selection)) = self.moving.take() {
                                selection.translate(
                                    i64::from(end[0]) - i64::from(start[0]),
                                    i64::from(end[1]) - i64::from(start[1]),
                                    width,
                                    height,
                                );
                                completed = Some(selection);
                            } else if !matches!(tool, Shape::Polygon | Shape::Polyline)
                                && !self.points.is_empty()
                            {
                                if tool == Shape::Freeline && self.points.last() != Some(&end) {
                                    self.points.push(end);
                                }
                                completed = self.preview(tool, end);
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
                        } if matches!(tool, Shape::Polygon | Shape::Polyline) => {
                            if tool == Shape::Polygon && self.points.len() >= 3 {
                                completed =
                                    Some(Selection::Polygon(std::mem::take(&mut self.points)));
                            } else if tool == Shape::Polyline && self.points.len() >= 2 {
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
                        }
                        _ => {}
                    }
                }
            });
        }
        let preview = tool.and_then(|tool| {
            self.cursor.and_then(|cursor| {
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
                    self.preview(tool, cursor)
                }
            })
        });
        if let Some(selection) = completed.as_ref().or(preview.as_ref()).or(selected) {
            draw(ui, viewport, image, dimensions, selection);
            if tool.is_some() {
                let painter = ui.painter_at(viewport);
                for (_, pos) in handles(selection, image, dimensions) {
                    let mark = Rect::from_center_size(pos, vec2(5.0, 5.0));
                    painter.rect_filled(mark, 0.0, Color32::YELLOW);
                    painter.rect_stroke(
                        mark,
                        0.0,
                        Stroke::new(1.0, Color32::BLACK),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
        completed
    }

    fn preview(&self, tool: Shape, end: Point) -> Option<Selection> {
        let [x, y] = *self.points.first()?;
        let [ex, ey] = end;
        match tool {
            Shape::Ellipse => Some(Selection::Ellipse(RectRoi {
                x0: x.min(ex),
                y0: y.min(ey),
                x1: x.max(ex) + 1,
                y1: y.max(ey) + 1,
            })),
            Shape::Line => Some(Selection::Line([[x, y], end])),
            Shape::Freehand if self.points.len() >= 3 => {
                Some(Selection::Freehand(self.points.clone()))
            }
            Shape::Freeline if self.points.len() >= 2 => {
                Some(Selection::Freeline(self.points.clone()))
            }
            Shape::Polygon => {
                let mut points = self.points.clone();
                points.push(end);
                Some(Selection::Polygon(points))
            }
            Shape::Polyline => {
                let mut points = self.points.clone();
                if points.last() != Some(&end) {
                    points.push(end);
                }
                (points.len() >= 2).then_some(Selection::Polyline(points))
            }
            _ => None,
        }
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
        Selection::Ellipse(roi) => [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .map(|(right, bottom)| {
                (
                    Handle::Corner { right, bottom },
                    edge(
                        if right { roi.x1 } else { roi.x0 },
                        if bottom { roi.y1 } else { roi.y0 },
                    ),
                )
            })
            .collect(),
        Selection::Polygon(points) | Selection::Freehand(points) => {
            vertex_handles(points, egui::Vec2::ZERO)
        }
        Selection::Line(points) => vertex_handles(points, scale * 0.5),
        Selection::Polyline(points) | Selection::Freeline(points) => {
            vertex_handles(points, scale * 0.5)
        }
        Selection::Point([x, y]) => vec![(Handle::Vertex(0), edge(*x, *y) + scale * 0.5)],
        Selection::Rectangle(_) => Vec::new(),
    }
}

fn resize(handle: Handle, mut selection: Selection, point: Point) -> Selection {
    match (handle, &mut selection) {
        (Handle::Corner { right, bottom }, Selection::Ellipse(roi)) => {
            let fixed_x = if right { roi.x0 } else { roi.x1 - 1 };
            let fixed_y = if bottom { roi.y0 } else { roi.y1 - 1 };
            *roi = RectRoi {
                x0: fixed_x.min(point[0]),
                y0: fixed_y.min(point[1]),
                x1: fixed_x.max(point[0]) + 1,
                y1: fixed_y.max(point[1]) + 1,
            };
        }
        (
            Handle::Vertex(index),
            Selection::Polygon(points)
            | Selection::Freehand(points)
            | Selection::Polyline(points)
            | Selection::Freeline(points),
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
        (Handle::Vertex(_), Selection::Point(position)) => *position = point,
        _ => {}
    }
    selection
}

fn draw(
    ui: &egui::Ui,
    viewport: Rect,
    image: Rect,
    [width, height]: [u32; 2],
    selection: &Selection,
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
}
