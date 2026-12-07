//! Classic 20-slot ImageJ desktop toolbar with custom vector icons and alt/long-click menus.

use super::state::{
    ActiveTool, DesktopOptions, TOOLBAR_SLOT_COUNT, ToolbarGroup, ToolbarSlotsState,
};
use eframe::egui::{
    self, Align2, Area, Color32, CornerRadius, FontId, Frame, Id, Key, Order, Pos2, Rect, Sense,
    Shape, Stroke, StrokeKind, Vec2, WidgetInfo, accesskit::Role, pos2, vec2,
};

const BUTTON_SIZE: Vec2 = vec2(26.0, 24.0);
const LONG_PRESS_SECS: f64 = 0.35;

/// Non-tool commands triggered from toolbar popups, right-click option triggers, or macro slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolbarCommand {
    OpenSpecifyDialog,
    ZoomIn,
    ZoomOut,
    ZoomOriginalScale,
    Zoom100,
    ZoomFit,
    ZoomToSelection,
    OpenColorsOptions,
    OpenLineWidthOptions,
    OpenPointOptions,
    OpenWandOptions,
    OpenArrowOptions,
    OpenFontOptions,
    DevNewMacro,
    DevNewExtension,
    DevOpenRecorder,
    DevOpenLog,
    DevOpenMemoryMonitor,
    DevRunBenchmark,
    DevInspectState,
    RunCustomSlot(usize),
    ConfigureCustomSlot(usize),
    OpenPixelInspector,
    OpenCellCounter,
    OpenGridOptions,
    RestoreStartupTools,
    SwapFgBgColors,
}

/// Result returned from rendering the 20-slot toolbar for one frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolbarOutcome {
    pub selected_tool: Option<ActiveTool>,
    pub command: Option<ToolbarCommand>,
    pub hover_status: Option<String>,
    pub popup_open: bool,
}

#[derive(Clone, Default)]
struct ToolbarMemory {
    open_slot: Option<usize>,
    press_started: Option<(usize, f64)>,
}

fn toolbar_memory_id() -> Id {
    Id::NULL.with("imagejrs_desktop_toolbar_memory")
}

/// Render all 20 classic ImageJ toolbar slots in a single crisp row with custom vector icons.
pub fn show_toolbar(
    ui: &mut egui::Ui,
    active: ActiveTool,
    options: &DesktopOptions,
    slots: &ToolbarSlotsState,
    fg_bg_swap_hint: bool,
) -> ToolbarOutcome {
    let mut outcome = ToolbarOutcome::default();
    let mem_id = toolbar_memory_id();
    let mut mem = ui
        .ctx()
        .data_mut(|data| data.get_temp::<ToolbarMemory>(mem_id))
        .unwrap_or_default();

    let (now, alt_down, pointer_down) = ui.input(|input| {
        let event_alt = input.events.iter().any(|ev| {
            matches!(
                ev,
                egui::Event::PointerButton { modifiers, .. } if modifiers.alt
            )
        });
        (
            input.time,
            input.modifiers.alt || event_alt,
            input.pointer.primary_down(),
        )
    });
    if !pointer_down {
        mem.press_started = None;
    }

    let mut slot_rects = [Rect::NOTHING; TOOLBAR_SLOT_COUNT];
    let mut opened_this_frame = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for (slot_idx, &group) in ToolbarGroup::ALL_SLOTS.iter().enumerate() {
            if slot_idx == 12 {
                let (sep_rect, _) =
                    ui.allocate_exact_size(vec2(5.0, BUTTON_SIZE.y), Sense::hover());
                let x = sep_rect.center().x;
                ui.painter().line_segment(
                    [pos2(x, sep_rect.min.y + 3.0), pos2(x, sep_rect.max.y - 3.0)],
                    Stroke::new(1.0, Color32::from_gray(180)),
                );
            }

            let display_tool = slot_display_tool(group, active, slots);
            let is_active = group_is_active(group, active);
            let hint = group.status_hint(
                display_tool.unwrap_or(active),
                options.fg_color,
                options.bg_color,
                &slots.custom_tools,
            );

            let (rect, mut response) = ui.allocate_exact_size(BUTTON_SIZE, Sense::click());
            slot_rects[slot_idx] = rect;
            response
                .widget_info(|| WidgetInfo::selected(Role::Button, true, is_active, group.label()));
            response = response.on_hover_text(&hint);

            if response.hovered() {
                outcome.hover_status = Some(hint.clone());
            }

            paint_slot_background(ui, rect, is_active, response.hovered(), group);
            paint_slot_icon(
                ui.painter(),
                rect,
                group,
                display_tool,
                options,
                slots,
                is_active,
                fg_bg_swap_hint,
            );

            if response.is_pointer_button_down_on() && pointer_down {
                match mem.press_started {
                    Some((idx, start_time)) if idx == slot_idx => {
                        if slot_has_popup(group) && now - start_time >= LONG_PRESS_SECS {
                            mem.open_slot = Some(slot_idx);
                            mem.press_started = None;
                            opened_this_frame = true;
                        } else if slot_has_popup(group) {
                            ui.ctx().request_repaint();
                        }
                    }
                    _ => {
                        mem.press_started = Some((slot_idx, now));
                        if slot_has_popup(group) {
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }

            if response.double_clicked()
                && let Some(cmd) = direct_options_command(group)
            {
                outcome.command = Some(cmd);
                mem.open_slot = None;
            } else if response.secondary_clicked() {
                if slot_has_popup(group) {
                    mem.open_slot = Some(slot_idx);
                    opened_this_frame = true;
                } else if let Some(cmd) = right_click_command(group) {
                    outcome.command = Some(cmd);
                    mem.open_slot = None;
                }
            } else if response.clicked() {
                mem.press_started = None;
                if alt_down && handle_alt_click(group, slots, &mut outcome) {
                    mem.open_slot = None;
                } else if alt_down && slot_has_popup(group) {
                    mem.open_slot = Some(slot_idx);
                    opened_this_frame = true;
                } else {
                    handle_primary_click(
                        group,
                        slot_idx,
                        slots,
                        &mut mem,
                        &mut outcome,
                        &mut opened_this_frame,
                    );
                }
            }
        }
    });

    if let Some(open_idx) = mem.open_slot {
        let group = ToolbarGroup::ALL_SLOTS
            .get(open_idx)
            .copied()
            .unwrap_or(ToolbarGroup::MoreTools);
        let anchor_rect = slot_rects.get(open_idx).copied().unwrap_or(Rect::NOTHING);
        if anchor_rect.is_positive() {
            let popup_pos = pos2(anchor_rect.min.x, anchor_rect.max.y + 2.0);
            let popup_id = Id::NULL.with(("imagejrs_toolbar_popup", open_idx));
            let area_resp = Area::new(popup_id)
                .order(Order::Foreground)
                .fixed_pos(popup_pos)
                .show(ui.ctx(), |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(148.0);
                        let close_popup = render_slot_popup(ui, group, active, slots, &mut outcome);
                        if close_popup {
                            mem.open_slot = None;
                        }
                    });
                });

            if mem.open_slot.is_some() && !opened_this_frame {
                let escape_pressed = ui.input(|input| input.key_pressed(Key::Escape));
                let outside_click = ui.input(|input| {
                    input.pointer.any_pressed()
                        && input.pointer.interact_pos().is_some_and(|pos| {
                            !area_resp.response.rect.contains(pos) && !anchor_rect.contains(pos)
                        })
                });
                if escape_pressed || outside_click {
                    mem.open_slot = None;
                }
            }
        } else {
            mem.open_slot = None;
        }
    }

    outcome.popup_open = mem.open_slot.is_some();
    ui.ctx().data_mut(|data| data.insert_temp(mem_id, mem));
    outcome
}

fn slot_display_tool(
    group: ToolbarGroup,
    active: ActiveTool,
    slots: &ToolbarSlotsState,
) -> Option<ActiveTool> {
    if group.sub_tools().contains(&active) {
        Some(active)
    } else {
        slots.active_for_group(group)
    }
}

fn group_is_active(group: ToolbarGroup, active: ActiveTool) -> bool {
    match group {
        ToolbarGroup::Dev | ToolbarGroup::MoreTools => false,
        _ => active.group() == group,
    }
}

fn slot_has_popup(group: ToolbarGroup) -> bool {
    group.has_submenu()
}

fn direct_options_command(group: ToolbarGroup) -> Option<ToolbarCommand> {
    match group {
        ToolbarGroup::Line => Some(ToolbarCommand::OpenLineWidthOptions),
        ToolbarGroup::Point => Some(ToolbarCommand::OpenPointOptions),
        ToolbarGroup::Wand | ToolbarGroup::FloodFill => Some(ToolbarCommand::OpenWandOptions),
        ToolbarGroup::Text => Some(ToolbarCommand::OpenFontOptions),
        ToolbarGroup::ColorPicker => Some(ToolbarCommand::OpenColorsOptions),
        ToolbarGroup::Paintbrush => Some(ToolbarCommand::OpenLineWidthOptions),
        ToolbarGroup::Arrow => Some(ToolbarCommand::OpenArrowOptions),
        ToolbarGroup::CustomMacroTool(idx) => Some(ToolbarCommand::ConfigureCustomSlot(idx.min(2))),
        _ => None,
    }
}

fn right_click_command(group: ToolbarGroup) -> Option<ToolbarCommand> {
    match group {
        ToolbarGroup::Wand | ToolbarGroup::FloodFill => Some(ToolbarCommand::OpenWandOptions),
        ToolbarGroup::Text => Some(ToolbarCommand::OpenFontOptions),
        ToolbarGroup::Paintbrush => Some(ToolbarCommand::OpenLineWidthOptions),
        ToolbarGroup::Arrow => Some(ToolbarCommand::OpenArrowOptions),
        ToolbarGroup::CustomMacroTool(idx) => Some(ToolbarCommand::ConfigureCustomSlot(idx.min(2))),
        _ => None,
    }
}

fn handle_alt_click(
    group: ToolbarGroup,
    slots: &ToolbarSlotsState,
    outcome: &mut ToolbarOutcome,
) -> bool {
    let sub = group.sub_tools();
    if sub.len() > 1 {
        let current = slots.active_for_group(group).unwrap_or(sub[0]);
        let idx = sub.iter().position(|&t| t == current).unwrap_or(0);
        outcome.selected_tool = Some(sub[(idx + 1) % sub.len()]);
        true
    } else {
        false
    }
}

fn handle_primary_click(
    group: ToolbarGroup,
    slot_idx: usize,
    slots: &ToolbarSlotsState,
    mem: &mut ToolbarMemory,
    outcome: &mut ToolbarOutcome,
    opened_this_frame: &mut bool,
) {
    match group {
        ToolbarGroup::Dev | ToolbarGroup::MoreTools => {
            if mem.open_slot == Some(slot_idx) {
                mem.open_slot = None;
            } else {
                mem.open_slot = Some(slot_idx);
                *opened_this_frame = true;
            }
        }
        ToolbarGroup::CustomMacroTool(idx) => {
            let slot = idx.min(2);
            mem.open_slot = None;
            if let Some((name, code)) = &slots.custom_tools[slot]
                && (!name.trim().is_empty() || !code.trim().is_empty())
            {
                outcome.selected_tool = Some(ActiveTool::CustomMacroTool(slot));
                outcome.command = Some(ToolbarCommand::RunCustomSlot(slot));
            } else {
                outcome.command = Some(ToolbarCommand::ConfigureCustomSlot(slot));
            }
        }
        _ => {
            mem.open_slot = None;
            if let Some(tool) = slots
                .active_for_group(group)
                .or_else(|| group.default_tool())
            {
                outcome.selected_tool = Some(tool);
            }
        }
    }
}

fn render_slot_popup(
    ui: &mut egui::Ui,
    group: ToolbarGroup,
    active: ActiveTool,
    slots: &ToolbarSlotsState,
    outcome: &mut ToolbarOutcome,
) -> bool {
    let mut close = false;
    match group {
        ToolbarGroup::Rect => {
            for tool in [ActiveTool::Rectangle, ActiveTool::RoundedRect] {
                if ui.selectable_label(active == tool, tool.label()).clicked() {
                    outcome.selected_tool = Some(tool);
                    close = true;
                }
            }
            ui.separator();
            if ui.button("Specify…").clicked() {
                outcome.command = Some(ToolbarCommand::OpenSpecifyDialog);
                close = true;
            }
        }
        ToolbarGroup::Oval => {
            for tool in [ActiveTool::Oval, ActiveTool::SelectionBrush] {
                if ui.selectable_label(active == tool, tool.label()).clicked() {
                    outcome.selected_tool = Some(tool);
                    close = true;
                }
            }
        }
        ToolbarGroup::Line => {
            for tool in [ActiveTool::Line, ActiveTool::Polyline, ActiveTool::Freeline] {
                if ui.selectable_label(active == tool, tool.label()).clicked() {
                    outcome.selected_tool = Some(tool);
                    close = true;
                }
            }
            ui.separator();
            if ui.button("Line Width…").clicked() {
                outcome.command = Some(ToolbarCommand::OpenLineWidthOptions);
                close = true;
            }
        }
        ToolbarGroup::Point => {
            for tool in [ActiveTool::Point, ActiveTool::MultiPoint] {
                if ui.selectable_label(active == tool, tool.label()).clicked() {
                    outcome.selected_tool = Some(tool);
                    close = true;
                }
            }
            ui.separator();
            if ui.button("Point Tool Options…").clicked() {
                outcome.command = Some(ToolbarCommand::OpenPointOptions);
                close = true;
            }
        }
        ToolbarGroup::Zoom => {
            for (label, cmd) in [
                ("In (+)", ToolbarCommand::ZoomIn),
                ("Out (-)", ToolbarCommand::ZoomOut),
                ("Original Scale", ToolbarCommand::ZoomOriginalScale),
                ("View 100%", ToolbarCommand::Zoom100),
                ("Fit to Window", ToolbarCommand::ZoomFit),
                ("To Selection", ToolbarCommand::ZoomToSelection),
            ] {
                if ui.button(label).clicked() {
                    outcome.command = Some(cmd);
                    close = true;
                }
            }
        }
        ToolbarGroup::ColorPicker => {
            if ui.button("Colors…").clicked() {
                outcome.command = Some(ToolbarCommand::OpenColorsOptions);
                close = true;
            }
            if ui.button("Swap FG & BG Colors").clicked() {
                outcome.command = Some(ToolbarCommand::SwapFgBgColors);
                close = true;
            }
        }
        ToolbarGroup::Dev => {
            for (label, cmd) in [
                ("New Macro…", ToolbarCommand::DevNewMacro),
                ("New Extension…", ToolbarCommand::DevNewExtension),
                ("Macro Recorder…", ToolbarCommand::DevOpenRecorder),
                ("Log Window", ToolbarCommand::DevOpenLog),
                ("Monitor Memory…", ToolbarCommand::DevOpenMemoryMonitor),
                ("Benchmark", ToolbarCommand::DevRunBenchmark),
                ("Inspect State", ToolbarCommand::DevInspectState),
            ] {
                if ui.button(label).clicked() {
                    outcome.command = Some(cmd);
                    close = true;
                }
            }
        }
        ToolbarGroup::MoreTools => {
            for (label, cmd) in [
                ("Pixel Inspector…", ToolbarCommand::OpenPixelInspector),
                ("Cell Counter…", ToolbarCommand::OpenCellCounter),
                ("Grid Overlay…", ToolbarCommand::OpenGridOptions),
            ] {
                if ui.button(label).clicked() {
                    outcome.command = Some(cmd);
                    close = true;
                }
            }
            ui.separator();
            ui.menu_button("Tool Options", |ui| {
                for (label, cmd) in [
                    ("Colors…", ToolbarCommand::OpenColorsOptions),
                    ("Line Width…", ToolbarCommand::OpenLineWidthOptions),
                    ("Point Tool…", ToolbarCommand::OpenPointOptions),
                    ("Wand / Flood…", ToolbarCommand::OpenWandOptions),
                    ("Arrow Tool…", ToolbarCommand::OpenArrowOptions),
                    ("Fonts…", ToolbarCommand::OpenFontOptions),
                ] {
                    if ui.button(label).clicked() {
                        outcome.command = Some(cmd);
                        close = true;
                        ui.close();
                    }
                }
            });
            ui.separator();
            if ui.button("Restore Startup Tools").clicked() {
                outcome.command = Some(ToolbarCommand::RestoreStartupTools);
                close = true;
            }
            let _ = (active, slots);
        }
        _ => {
            if let Some(tool) = slots.active_for_group(group) {
                outcome.selected_tool = Some(tool);
            }
            close = true;
        }
    }
    close
}

fn paint_slot_background(
    ui: &mut egui::Ui,
    rect: Rect,
    is_active: bool,
    hovered: bool,
    group: ToolbarGroup,
) {
    let is_empty_custom = matches!(group, ToolbarGroup::CustomMacroTool(_));
    let (fill, border) = if is_active {
        (
            Color32::from_rgb(196, 214, 238),
            Color32::from_rgb(84, 118, 168),
        )
    } else if hovered {
        (
            Color32::from_rgb(225, 234, 246),
            Color32::from_rgb(148, 168, 198),
        )
    } else if is_empty_custom {
        (Color32::from_gray(232), Color32::from_gray(196))
    } else {
        (Color32::from_gray(240), Color32::from_gray(202))
    };
    ui.painter().rect(
        rect,
        2.0,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_slot_icon(
    painter: &egui::Painter,
    rect: Rect,
    group: ToolbarGroup,
    display_tool: Option<ActiveTool>,
    options: &DesktopOptions,
    slots: &ToolbarSlotsState,
    is_active: bool,
    fg_bg_swap_hint: bool,
) {
    let c = rect.center();
    let ink = Color32::from_gray(28);
    let blue_tool = Color32::from_rgb(32, 92, 196);
    let stroke = Stroke::new(1.4, ink);
    let blue_stroke = Stroke::new(1.5, blue_tool);

    match group {
        ToolbarGroup::Rect => {
            let r = Rect::from_center_size(c, vec2(14.0, 10.0));
            let corner = if display_tool == Some(ActiveTool::RoundedRect) {
                CornerRadius::same(3)
            } else {
                CornerRadius::ZERO
            };
            painter.rect_stroke(r, corner, stroke, StrokeKind::Middle);
        }
        ToolbarGroup::Oval => {
            if display_tool == Some(ActiveTool::SelectionBrush) {
                painter.circle_stroke(c - vec2(1.5, -1.0), 4.2, stroke);
                painter.line_segment([c + vec2(1.5, -2.0), c + vec2(6.5, -6.5)], stroke);
            } else {
                painter.add(Shape::ellipse_stroke(c, vec2(7.0, 5.0), stroke));
            }
        }
        ToolbarGroup::Polygon => {
            painter.add(Shape::closed_line(
                vec![
                    c + vec2(-6.0, 4.0),
                    c + vec2(-7.0, -3.0),
                    c + vec2(0.0, -6.0),
                    c + vec2(7.0, -2.0),
                    c + vec2(4.0, 5.0),
                ],
                stroke,
            ));
        }
        ToolbarGroup::Freehand => {
            painter.add(Shape::closed_line(
                vec![
                    c + vec2(-7.0, 1.0),
                    c + vec2(-5.0, -5.0),
                    c + vec2(0.0, -6.0),
                    c + vec2(6.0, -3.0),
                    c + vec2(7.0, 2.0),
                    c + vec2(3.0, 6.0),
                    c + vec2(-3.0, 5.0),
                ],
                stroke,
            ));
        }
        ToolbarGroup::Line => match display_tool {
            Some(ActiveTool::Polyline) => {
                let pts = vec![
                    c + vec2(-7.0, 4.5),
                    c + vec2(-2.0, -4.5),
                    c + vec2(2.5, 3.0),
                    c + vec2(7.0, -4.5),
                ];
                painter.add(Shape::line(pts.clone(), stroke));
                for p in pts {
                    painter.rect_filled(Rect::from_center_size(p, vec2(2.6, 2.6)), 0.0, ink);
                }
            }
            Some(ActiveTool::Freeline) => {
                painter.add(Shape::line(
                    vec![
                        c + vec2(-7.0, 4.0),
                        c + vec2(-3.5, -4.0),
                        c + vec2(0.0, 1.5),
                        c + vec2(3.5, -3.5),
                        c + vec2(7.0, 3.0),
                    ],
                    stroke,
                ));
            }
            _ => {
                let a = c + vec2(-6.5, 4.5);
                let b = c + vec2(6.5, -4.5);
                painter.line_segment([a, b], stroke);
                painter.rect_filled(Rect::from_center_size(a, vec2(2.8, 2.8)), 0.0, ink);
                painter.rect_filled(Rect::from_center_size(b, vec2(2.8, 2.8)), 0.0, ink);
            }
        },
        ToolbarGroup::Angle => {
            let v = c + vec2(-6.0, 5.0);
            let p0 = c + vec2(7.0, 5.0);
            let p2 = c + vec2(4.0, -5.5);
            painter.line_segment([v, p0], stroke);
            painter.line_segment([v, p2], stroke);
            let arc_pts: Vec<Pos2> = (0..=8)
                .map(|step| {
                    let t = step as f32 / 8.0;
                    let ang = -0.82 * t;
                    v + vec2(ang.cos(), ang.sin()) * 6.5
                })
                .collect();
            painter.add(Shape::line(
                arc_pts,
                Stroke::new(1.1, Color32::from_rgb(175, 45, 45)),
            ));
        }
        ToolbarGroup::Point => {
            if display_tool == Some(ActiveTool::MultiPoint) {
                for offset in [
                    vec2(-4.5, -3.0),
                    vec2(3.0, -4.0),
                    vec2(-2.5, 3.5),
                    vec2(4.5, 2.5),
                ] {
                    paint_crosshair(painter, c + offset, 2.3, stroke);
                }
            } else {
                paint_crosshair(painter, c, 5.0, stroke);
                painter.circle_filled(c, 1.5, Color32::from_rgb(200, 45, 45));
            }
        }
        ToolbarGroup::Wand => {
            painter.line_segment(
                [c + vec2(-6.0, 5.5), c + vec2(2.0, -2.5)],
                Stroke::new(2.0, ink),
            );
            let star = c + vec2(3.0, -3.5);
            let star_color = Color32::from_rgb(245, 195, 25);
            let outline = Stroke::new(1.3, Color32::from_rgb(155, 105, 0));
            for (dx, dy) in [(4.2, 0.0), (0.0, 4.2), (3.0, 3.0), (3.0, -3.0)] {
                painter.line_segment([star - vec2(dx, dy), star + vec2(dx, dy)], outline);
            }
            painter.circle_filled(star, 2.3, star_color);
        }
        ToolbarGroup::Text => {
            let apex = c + vec2(0.0, -6.0);
            let left = c + vec2(-5.2, 6.0);
            let right = c + vec2(5.2, 6.0);
            let thick = Stroke::new(1.7, ink);
            painter.line_segment([apex, left], thick);
            painter.line_segment([apex, right], thick);
            painter.line_segment(
                [c + vec2(-3.0, 1.5), c + vec2(3.0, 1.5)],
                Stroke::new(1.4, ink),
            );
            painter.line_segment([left - vec2(1.8, 0.0), left + vec2(1.8, 0.0)], stroke);
            painter.line_segment([right - vec2(1.8, 0.0), right + vec2(1.8, 0.0)], stroke);
        }
        ToolbarGroup::Zoom => {
            let lens = c - vec2(1.5, 1.5);
            painter.circle_filled(
                lens,
                4.4,
                Color32::from_rgba_unmultiplied(180, 215, 250, 140),
            );
            painter.circle_stroke(lens, 4.6, stroke);
            painter.line_segment(
                [lens + vec2(3.2, 3.2), c + vec2(6.5, 6.5)],
                Stroke::new(2.0, ink),
            );
        }
        ToolbarGroup::Pan => {
            let palm = vec![
                c + vec2(-3.5, 5.5),
                c + vec2(-5.5, 1.0),
                c + vec2(-4.5, -1.5),
                c + vec2(-2.8, 1.0),
                c + vec2(-2.8, -5.0),
                c + vec2(-1.2, -5.5),
                c + vec2(-0.5, -1.0),
                c + vec2(0.0, -6.2),
                c + vec2(1.5, -6.0),
                c + vec2(1.5, -1.0),
                c + vec2(2.8, -5.0),
                c + vec2(4.2, -4.5),
                c + vec2(3.5, 0.0),
                c + vec2(5.2, -2.5),
                c + vec2(6.2, -1.5),
                c + vec2(4.0, 5.5),
            ];
            painter.add(Shape::closed_line(palm, Stroke::new(1.2, ink)));
        }
        ToolbarGroup::ColorPicker => {
            let bg = Color32::from_rgb(
                options.bg_color[0],
                options.bg_color[1],
                options.bg_color[2],
            );
            let fg = Color32::from_rgb(
                options.fg_color[0],
                options.fg_color[1],
                options.fg_color[2],
            );
            let bg_rect = Rect::from_min_size(c + vec2(0.5, -0.5), vec2(7.0, 7.0));
            let fg_rect = Rect::from_min_size(c - vec2(7.0, 6.5), vec2(7.0, 7.0));
            painter.rect(bg_rect, 0.0, bg, Stroke::new(1.0, ink), StrokeKind::Inside);
            painter.rect(fg_rect, 0.0, fg, Stroke::new(1.0, ink), StrokeKind::Inside);
            // Small eyedropper diagonally across upper right
            painter.line_segment(
                [c + vec2(-1.5, 2.5), c + vec2(5.5, -5.5)],
                Stroke::new(1.5, ink),
            );
            painter.circle_filled(c + vec2(5.5, -5.5), 1.8, blue_tool);
            if fg_bg_swap_hint {
                let swap_color = Color32::from_rgb(200, 45, 45);
                painter.line_segment(
                    [c + vec2(-6.0, 4.0), c + vec2(-1.5, 4.0)],
                    Stroke::new(1.2, swap_color),
                );
                painter.line_segment(
                    [c + vec2(-6.0, 4.0), c + vec2(-4.5, 2.5)],
                    Stroke::new(1.2, swap_color),
                );
            }
        }
        ToolbarGroup::Dev => {
            painter.text(
                c - vec2(1.0, 0.5),
                Align2::CENTER_CENTER,
                "Dev",
                FontId::proportional(10.5),
                blue_tool,
            );
        }
        ToolbarGroup::Paintbrush => {
            painter.line_segment(
                [c + vec2(-6.0, 5.5), c + vec2(1.5, -2.0)],
                Stroke::new(2.1, blue_tool),
            );
            painter.line_segment(
                [c + vec2(1.5, -2.0), c + vec2(4.0, -4.5)],
                Stroke::new(2.8, Color32::from_gray(110)),
            );
            painter.circle_filled(c + vec2(5.2, -5.2), 2.1, blue_tool);
        }
        ToolbarGroup::FloodFill => {
            let bucket = vec![
                c + vec2(-5.5, 0.0),
                c + vec2(0.0, -5.5),
                c + vec2(5.0, -0.5),
                c + vec2(-0.5, 5.0),
            ];
            painter.add(Shape::closed_line(bucket, blue_stroke));
            painter.line_segment(
                [c + vec2(-4.5, -3.5), c + vec2(0.5, -3.5)],
                Stroke::new(1.2, ink),
            );
            painter.circle_filled(c + vec2(5.5, 3.5), 2.0, blue_tool);
        }
        ToolbarGroup::Arrow => {
            let tail = c + vec2(-6.0, 5.5);
            let tip = c + vec2(5.5, -5.5);
            painter.line_segment([tail, tip], Stroke::new(1.8, blue_tool));
            let head = vec![tip, tip + vec2(-5.5, 0.8), tip + vec2(-0.8, 5.5)];
            painter.add(Shape::convex_polygon(head, blue_tool, Stroke::NONE));
        }
        ToolbarGroup::CustomMacroTool(idx) => {
            let slot = idx.min(2);
            if let Some((name, _)) = &slots.custom_tools[slot]
                && !name.trim().is_empty()
            {
                let badge: String = name
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .take(2)
                    .collect::<String>()
                    .to_ascii_uppercase();
                painter.text(
                    c,
                    Align2::CENTER_CENTER,
                    badge,
                    FontId::proportional(10.0),
                    blue_tool,
                );
                if is_active {
                    painter.circle_filled(
                        rect.max - vec2(4.0, 4.0),
                        1.8,
                        Color32::from_rgb(200, 35, 35),
                    );
                }
            } else {
                let inner = rect.shrink(5.0);
                painter.rect(
                    inner,
                    1.0,
                    Color32::from_gray(222),
                    Stroke::new(1.0, Color32::from_gray(186)),
                    StrokeKind::Inside,
                );
            }
        }
        ToolbarGroup::MoreTools => {
            let red = Stroke::new(1.7, Color32::from_rgb(198, 36, 36));
            for dx in [-3.5, 2.0] {
                let base = c + vec2(dx, 0.0);
                painter.line_segment([base + vec2(-2.5, -4.0), base + vec2(1.5, 0.0)], red);
                painter.line_segment([base + vec2(1.5, 0.0), base + vec2(-2.5, 4.0)], red);
            }
        }
    }

    if slot_has_popup(group) && group != ToolbarGroup::MoreTools {
        paint_submenu_triangle(painter, rect);
    }
}

fn paint_crosshair(painter: &egui::Painter, center: Pos2, arm: f32, stroke: Stroke) {
    painter.line_segment(
        [
            pos2(center.x - arm, center.y),
            pos2(center.x + arm, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x, center.y - arm),
            pos2(center.x, center.y + arm),
        ],
        stroke,
    );
}

fn paint_submenu_triangle(painter: &egui::Painter, rect: Rect) {
    let br = rect.max - vec2(2.0, 2.0);
    let tri = vec![br, br - vec2(4.5, 0.0), br - vec2(0.0, 4.5)];
    painter.add(Shape::convex_polygon(
        tri,
        Color32::from_rgb(198, 34, 34),
        Stroke::NONE,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_toolbar_frame(
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
        active: ActiveTool,
        options: &DesktopOptions,
        slots: &ToolbarSlotsState,
    ) -> (ToolbarOutcome, Vec<Rect>) {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(720.0, 320.0));
        let mut raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut outcome = ToolbarOutcome::default();
        let mut rects = Vec::new();
        let mut full = ctx.run_ui(raw.take(), |ui| {
            let start_x = ui.cursor().min.x;
            outcome = show_toolbar(ui, active, options, slots, false);
            for slot in 0..TOOLBAR_SLOT_COUNT {
                let sep = if slot >= 12 { 6.0 } else { 0.0 };
                let x = start_x + slot as f32 * (BUTTON_SIZE.x + 1.0) + sep;
                rects.push(Rect::from_min_size(
                    pos2(x, ui.min_rect().min.y),
                    BUTTON_SIZE,
                ));
            }
        });
        full.textures_delta.clear();
        (outcome, rects)
    }

    #[test]
    fn toolbar_renders_20_slots_and_reports_hover_status_hints() {
        let ctx = egui::Context::default();
        let options = DesktopOptions {
            fg_color: [10, 20, 30],
            bg_color: [200, 210, 220],
            ..Default::default()
        };
        let mut slots = ToolbarSlotsState::default();
        slots.set_custom_tool(0, "Edge".into(), "run(\"Find Edges\");".into());

        let (idle, rects) = run_toolbar_frame(
            &ctx,
            0.0,
            Vec::new(),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert_eq!(rects.len(), 20);
        assert!(!idle.popup_open);
        assert_eq!(idle.selected_tool, None);
        assert_eq!(idle.command, None);
        assert_eq!(idle.hover_status, None);

        // Hover Color Picker (slot 11) checks live FG/BG colors in hint
        let (hover_picker, _) = run_toolbar_frame(
            &ctx,
            0.1,
            vec![egui::Event::PointerMoved(rects[11].center())],
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        let picker_hint = hover_picker.hover_status.expect("color picker hint");
        assert!(picker_hint.contains("10,20,30"));
        assert!(picker_hint.contains("200,210,220"));

        // Hover custom slot 16 checks custom tool badge tooltip
        let (hover_custom, _) = run_toolbar_frame(
            &ctx,
            0.2,
            vec![egui::Event::PointerMoved(rects[16].center())],
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert_eq!(
            hover_custom.hover_status.as_deref(),
            Some("Edge (Macro Tool)")
        );
    }

    #[test]
    fn toolbar_clicks_alt_cycles_right_click_popups_and_commands() {
        let ctx = egui::Context::default();
        let options = DesktopOptions::default();
        let mut slots = ToolbarSlotsState::default();
        slots.set_custom_tool(0, "Edge".into(), "run(\"Find Edges\");".into());

        let (_, rects) = run_toolbar_frame(
            &ctx,
            0.0,
            Vec::new(),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );

        let click = |pos: Pos2, button: egui::PointerButton, mods: egui::Modifiers| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: mods,
                },
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers: mods,
                },
            ]
        };

        // Left-click Angle (slot 5) selects ActiveTool::Angle
        let (angle_out, _) = run_toolbar_frame(
            &ctx,
            1.0,
            click(
                rects[5].center(),
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert_eq!(angle_out.selected_tool, Some(ActiveTool::Angle));

        // Alt+click Rect (slot 0) cycles to RoundedRect
        let (alt_rect, _) = run_toolbar_frame(
            &ctx,
            2.0,
            click(
                rects[0].center(),
                egui::PointerButton::Primary,
                egui::Modifiers::ALT,
            ),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert_eq!(alt_rect.selected_tool, Some(ActiveTool::RoundedRect));

        // Right-click Paintbrush (slot 13) triggers OpenLineWidthOptions
        let (brush_opts, _) = run_toolbar_frame(
            &ctx,
            3.0,
            click(
                rects[13].center(),
                egui::PointerButton::Secondary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::Paintbrush,
            &options,
            &slots,
        );
        assert_eq!(
            brush_opts.command,
            Some(ToolbarCommand::OpenLineWidthOptions)
        );

        // Right-click Flood Fill (slot 14) triggers OpenWandOptions
        let (flood_opts, _) = run_toolbar_frame(
            &ctx,
            4.0,
            click(
                rects[14].center(),
                egui::PointerButton::Secondary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::FloodFill,
            &options,
            &slots,
        );
        assert_eq!(flood_opts.command, Some(ToolbarCommand::OpenWandOptions));

        // Right-click Arrow (slot 15) triggers OpenArrowOptions
        let (arrow_opts, _) = run_toolbar_frame(
            &ctx,
            5.0,
            click(
                rects[15].center(),
                egui::PointerButton::Secondary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::Arrow,
            &options,
            &slots,
        );
        assert_eq!(arrow_opts.command, Some(ToolbarCommand::OpenArrowOptions));

        // Populated custom slot 16 left-click -> RunCustomSlot(0), empty slot 17 -> ConfigureCustomSlot(1)
        let (run_custom, _) = run_toolbar_frame(
            &ctx,
            6.0,
            click(
                rects[16].center(),
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert_eq!(run_custom.command, Some(ToolbarCommand::RunCustomSlot(0)));
        assert_eq!(
            run_custom.selected_tool,
            Some(ActiveTool::CustomMacroTool(0))
        );

        let (cfg_empty, _) = run_toolbar_frame(
            &ctx,
            7.0,
            click(
                rects[17].center(),
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert_eq!(
            cfg_empty.command,
            Some(ToolbarCommand::ConfigureCustomSlot(1))
        );

        // Clicking Dev (slot 12) opens popup_open == true; Escape closes it
        let (dev_open, _) = run_toolbar_frame(
            &ctx,
            8.0,
            click(
                rects[12].center(),
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
            ),
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert!(dev_open.popup_open);

        let (esc_closed, _) = run_toolbar_frame(
            &ctx,
            9.0,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ActiveTool::Rectangle,
            &options,
            &slots,
        );
        assert!(!esc_closed.popup_open);
    }
}
