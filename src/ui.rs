//! The look shared by the QODA windows (receiver and transmitter): colours, theme and widgets.

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

pub use crate::theme::{Design, Theme, apply as apply_design, digits, strong, theme};
use crate::theme::Sections;

/// Space around the contents of a section.
const SECTION_MARGIN: egui::Margin = egui::Margin::symmetric(13, 8);

/// Sets a section apart from the one above it, with a line or in a box, as the design has it.
fn section(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let t = theme();
    if t.sections == Sections::Rules && ui.min_rect().height() > 1.0 {
        let y = ui.cursor().top() - 4.0;
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, t.line));
    }
    egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_line))
        .corner_radius(CornerRadius::same(t.radius))
        .inner_margin(SECTION_MARGIN)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(8.0);
}

/// A titled section of a panel.
pub fn card(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    section(ui, |ui| {
        ui.label(RichText::new(title).font(strong(theme().body)).color(theme().text));
        ui.add_space(2.0);
        add(ui);
    });
}

/// Small text above a reading or below a control.
pub fn caption(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).size(theme().small).color(theme().muted))
}

/// A section that folds up when its title is clicked.
pub fn folding_card(ui: &mut egui::Ui, id: &str, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id(id);
    section(ui, |ui| {
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, title));
        if response.clicked() {
            state.toggle(ui);
        }
        ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, title, strong(theme().body), theme().text);
        // Points right when folded, down when open.
        let turn = (state.openness(ui.ctx()) - 1.0) * std::f32::consts::FRAC_PI_2;
        let color = if response.hovered() { theme().text } else { theme().muted };
        chevron(ui.painter(), pos2(rect.right() - 7.0, rect.center().y), 4.5, turn, color);
        state.show_body_unindented(ui, |ui| {
            ui.add_space(1.0);
            add(ui);
        });
    });
}

/// An open arrow head pointing down, turned by `turn` radians.
fn chevron(painter: &egui::Painter, center: Pos2, half_width: f32, turn: f32, color: Color32) {
    let h = half_width / 2.0;
    let points = [vec2(-half_width, -h), vec2(0.0, h), vec2(half_width, -h)];
    let points = points.map(|p| center + egui::emath::Rot2::from_angle(turn) * p).to_vec();
    painter.add(Shape::line(points, Stroke::new(1.5, color)));
}

/// A drop-down list with QODA's arrow.
pub fn list(id: &str) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(id).icon(|ui, rect, _, _| chevron(ui.painter(), rect.center(), 4.0, 0.0, theme().muted))
}

/// A check box filled with the accent colour when ticked.
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, text: &str) -> egui::Response {
    let t = theme();
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            let (fill, line) = if *checked { (t.accent, t.accent) } else { (t.field, t.muted) };
            state.bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, line);
            state.fg_stroke = Stroke::new(1.8, t.on_accent);
            state.corner_radius = CornerRadius::same(3);
        }
        ui.checkbox(checked, RichText::new(text).color(t.text))
    })
    .inner
}

/// A slider with a round handle, `width` points wide.
pub fn slider<N: egui::emath::Numeric>(ui: &mut egui::Ui, value: &mut N, range: std::ops::RangeInclusive<N>, step: f64, width: f32) -> egui::Response {
    let t = theme();
    let (low, high) = (range.start().to_f64(), range.end().to_f64());
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = width;
            ui.spacing_mut().slider_rail_height = 4.0;
            ui.spacing_mut().interact_size.y = 18.0;
            ui.visuals_mut().selection.bg_fill = t.accent;
            ui.visuals_mut().handle_shape = egui::style::HandleShape::Circle;
            for state in [&mut ui.visuals_mut().widgets] {
                for w in [&mut state.inactive, &mut state.hovered, &mut state.active] {
                    w.fg_stroke = Stroke::NONE;
                }
            }
            ui.add(egui::Slider::new(&mut *value, range).show_value(false).step_by(step))
        })
        .inner;
    // The handle: egui would give it the colour of the rail.
    let radius = response.rect.height() / 2.5;
    let share = ((value.to_f64() - low) / (high - low)).clamp(0.0, 1.0) as f32;
    let x = egui::lerp(response.rect.x_range().shrink(radius), share);
    let ring = if response.hovered() || response.has_focus() { t.accent } else { t.button_hover };
    ui.painter().circle(pos2(x, response.rect.center().y), radius + 0.5, if t.dark { t.text } else { t.field }, Stroke::new(1.0, ring));
    if !t.dark {
        ui.painter().circle_stroke(pos2(x, response.rect.center().y), radius - 0.5, Stroke::new(2.0, t.accent));
    }
    response
}

/// Symbols drawn by QODA itself, so they look the same on every system.
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Volume,
    Muted,
    Camera,
    Record,
    Stop,
    Expand,
    Shrink,
    Folder,
    Grid,
}

/// A square button with a symbol; `color` is the symbol's colour while not hovered.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, color: Color32, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 30.0), Sense::click());
    let enabled = ui.is_enabled();
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, CornerRadius::same(theme().control_radius.max(3)), theme().button_hover);
    }
    let color = if enabled { color } else { theme().muted.gamma_multiply(0.4) };
    draw_icon(ui.painter(), rect.center(), icon, color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tooltip));
    response.on_hover_text(tooltip).on_disabled_hover_text(tooltip)
}

pub fn draw_icon(painter: &egui::Painter, c: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.6, color);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(points.iter().map(|&(x, y)| c + vec2(x, y)).collect(), stroke));
    };
    match icon {
        Icon::Volume | Icon::Muted => {
            painter.rect_filled(Rect::from_min_max(c + vec2(-8.0, -2.8), c + vec2(-4.5, 2.8)), 1.0, color);
            let cone = [(-5.0, -2.8), (-0.5, -6.5), (-0.5, 6.5), (-5.0, 2.8)];
            painter.add(Shape::convex_polygon(cone.map(|(x, y)| c + vec2(x, y)).to_vec(), color, Stroke::NONE));
            if icon == Icon::Muted {
                line(&[(3.0, -3.0), (8.5, 3.0)]);
                line(&[(3.0, 3.0), (8.5, -3.0)]);
            } else {
                for r in [4.0f32, 7.5] {
                    let arc: Vec<(f32, f32)> =
                        (-5..=5).map(|i| (i as f32 * 0.17).sin_cos()).map(|(s, k)| (r * k + 0.8, r * s)).collect();
                    line(&arc);
                }
            }
        }
        Icon::Camera => {
            painter.rect_stroke(Rect::from_center_size(c + vec2(0.0, 1.0), vec2(17.0, 11.5)), 2.0, stroke, StrokeKind::Middle);
            painter.circle_stroke(c + vec2(0.0, 1.0), 3.0, stroke);
            line(&[(-3.5, -5.0), (-2.2, -7.0), (2.2, -7.0), (3.5, -5.0)]);
        }
        Icon::Record => {
            painter.circle_stroke(c, 7.5, stroke);
            painter.circle_filled(c, 4.0, color);
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_center_size(c, vec2(10.0, 10.0)), 2.0, color);
        }
        Icon::Expand | Icon::Shrink => {
            for (x, y) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                // The corner of the bracket is outside to expand and inside to shrink.
                let (corner, end) = if icon == Icon::Expand { (7.0, 2.5) } else { (2.5, 7.0) };
                line(&[(x * end, y * corner), (x * corner, y * corner), (x * corner, y * end)]);
            }
        }
        Icon::Grid => {
            for (x, y) in [(-4.2, -3.4), (4.2, -3.4), (-4.2, 3.4), (4.2, 3.4)] {
                painter.rect_filled(Rect::from_center_size(c + vec2(x, y), vec2(6.6, 5.0)), 1.0, color);
            }
        }
        Icon::Folder => {
            line(&[(-8.0, 5.5), (-8.0, -5.5), (-2.5, -5.5), (-0.5, -3.0), (8.0, -3.0), (8.0, 5.5), (-8.0, 5.5)]);
        }
    }
}

/// Frequency display tunable digit by digit (MHz, 3 decimals). The mouse
/// wheel over a digit changes it by that digit's place; clicking the upper half
/// of a digit increases it, clicking the lower half decreases it.
pub fn freq_tuner(ui: &mut egui::Ui, mhz: &mut f64, size: f32) -> bool {
    let text = group_mhz(*mhz);
    let int_digits = text.split('.').next().unwrap_or("").chars().filter(char::is_ascii_digit).count();
    let font = digits(size);
    let mut delta = 0.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (mut int_index, mut frac_index, mut after_dot) = (0, 0, false);
        for c in text.chars() {
            let step = if !c.is_ascii_digit() {
                after_dot |= c == '.';
                None
            } else if after_dot {
                frac_index += 1;
                Some(10f64.powi(-frac_index))
            } else {
                int_index += 1;
                Some(10f64.powi((int_digits - int_index) as i32))
            };
            let plain = ui.painter().layout_no_wrap(c.to_string(), font.clone(), theme().text);
            let sense = if step.is_some() { Sense::click() } else { Sense::hover() };
            let (rect, response) = ui.allocate_exact_size(plain.size(), sense);
            let mut galley = plain;
            if let (Some(step), true) = (step, response.hovered()) {
                ui.painter().rect_filled(rect.expand(1.0), CornerRadius::same(3), theme().accent.gamma_multiply(0.22));
                galley = ui.painter().layout_no_wrap(c.to_string(), font.clone(), theme().accent);
                let (steps, _) = wheel_steps(ui);
                delta += steps as f64 * step;
                if let Some(pos) = response.clicked().then(|| response.interact_pointer_pos()).flatten() {
                    delta += if pos.y < rect.center().y { step } else { -step };
                }
            }
            ui.painter().galley(rect.min, galley, theme().text);
        }
        ui.label(RichText::new(" MHz").size((size * 0.55).max(theme().small)).color(theme().muted));
    });
    if delta == 0.0 {
        return false;
    }
    *mhz = ((*mhz + delta) * 1000.0).round() / 1000.0;
    true
}

/// Mouse wheel steps in this frame (up is positive) and whether Shift is held.
/// The scroll used here is consumed so it does not reach surrounding scroll areas.
pub fn wheel_steps(ui: &egui::Ui) -> (i32, bool) {
    let (steps, shift) = ui.input(|i| {
        let steps: i32 = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { delta, .. } => {
                    let d = delta.x + delta.y;
                    (d != 0.0).then_some(d.signum() as i32)
                }
                _ => None,
            })
            .sum();
        (steps, i.modifiers.shift)
    });
    if steps != 0 {
        ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    }
    (steps, shift)
}

/// Small coloured status dot.
pub fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

/// Small labelled measurement tile.
pub fn metric(ui: &mut egui::Ui, label: &str, value: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.set_min_width(116.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(label).size(theme().small).color(theme().muted));
        ui.label(RichText::new(value).font(digits(theme().body + 2.0)).color(color));
    });
}

/// 10491.527 → "10 491.527" (frequency made readable with a thousands separator).
pub fn group_mhz(mhz: f64) -> String {
    let text = format!("{mhz:.3}");
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(' ');
        }
        grouped.push(c);
    }
    format!("{grouped}.{frac}")
}
