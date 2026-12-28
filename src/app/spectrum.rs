//! Spectrum, waterfall and the strip of signals found.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, TextureOptions, Vec2, pos2, vec2,
};

use super::{LockState, QodaApp, Signal, is_beacon, same_signal};
use crate::i18n::fill;
use qoda::ui::{Icon, caption, digits, draw_icon, strong, theme, wheel_steps};

/// One mouse wheel step on the spectrum (MHz); 10× with Shift.
const WHEEL_STEP_MHZ: f64 = 0.010;
/// A signal this much above the beacon is shown as too strong (dB); smaller differences are
/// within the accuracy of the measurement.
const TOO_STRONG_DB: f32 = 1.0;
/// Space between the names of neighbouring signals (points).
const LABEL_GAP: f32 = 5.0;

impl QodaApp {
    /// Strip of found signals on top, spectrum below.
    pub(super) fn spectrum_with_signals(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let t = self.t();
        let strip = Rect::from_min_size(rect.min, vec2(rect.width(), 43.0));
        let mut picked = None;
        // Room for the button on the right; the strip scrolls in the rest.
        let label = if self.mosaic.on { t.mosaic_off } else { t.mosaic_on };
        let width = ui.painter().layout_no_wrap(label.to_string(), strong(theme().body), theme().text).size().x + 48.0;
        let button = Rect::from_min_max(pos2(strip.right() - width, strip.top()), pos2(strip.right(), strip.top() + 40.0));
        if self.mosaic_button(ui, button, label).clicked() {
            self.toggle_mosaic();
        }
        let chips = strip.with_max_x(button.left() - 8.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(chips), |ui| {
            egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(40.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if self.signals.is_empty() {
                        caption(ui, if self.handle.is_some() { t.signals_none } else { t.signals_off });
                    }
                    let beacon = self.beacon_level();
                    for s in &self.signals {
                        if self.signal_chip(ui, s, beacon).clicked() {
                            picked = Some(s.clone());
                        }
                    }
                });
            });
        });
        if let Some(s) = picked {
            self.select_signal(s.mhz, s.symbol_rate_ks, s.rolloff);
        }
        self.spectrum(ui, rect.with_min_y(strip.bottom() + 3.0));
    }

    /// Switches between the watched broadcast alone and all of them side by side.
    fn mosaic_button(&self, ui: &mut egui::Ui, rect: Rect, label: &str) -> egui::Response {
        let running = self.handle.is_some();
        let sense = if running { Sense::click() } else { Sense::hover() };
        let response = ui.interact(rect, ui.id().with("mosaic"), sense);
        let fill = if running && response.hovered() { theme().button_hover } else { theme().button };
        ui.painter().rect_filled(rect, CornerRadius::same(theme().control_radius), fill);
        let color = if running { theme().text } else { theme().muted.gamma_multiply(0.6) };
        draw_icon(ui.painter(), pos2(rect.left() + 20.0, rect.center().y), Icon::Grid, color);
        ui.painter().text(pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, label, strong(theme().body), color);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, running, label));
        response.on_hover_text(self.t().mosaic_tooltip)
    }

    /// A found signal: its name or frequency, and below its symbol rate and level.
    fn signal_chip(&self, ui: &mut egui::Ui, s: &Signal, beacon: Option<f32>) -> egui::Response {
        let t = self.t();
        let relative = beacon.filter(|_| !is_beacon(s) && s.level_known).map(|b| s.level_db - b);
        let too_strong = relative.is_some_and(|r| r > TOO_STRONG_DB);
        let level = match relative {
            Some(r) => format!(" · {r:+.1} dBb"),
            None if s.level_known => format!(" · {:.1} dB", s.level_db),
            None => String::new(),
        };
        let title = self.station_at(s.mhz).map_or(format!("{:.3}", s.mhz), str::to_string);
        let painter = ui.painter();
        let selected = same_signal(s.mhz, s.symbol_rate_ks, self.selected_mhz);
        let (title_color, details_color) = match (selected, too_strong) {
            (true, _) => (theme().on_primary, theme().on_primary_muted),
            (false, true) => (theme().text, theme().warn),
            (false, false) => (theme().text, theme().muted),
        };
        let title = painter.layout_no_wrap(title, strong(theme().body), title_color);
        let details = format!("{:.0} kS/s{level}{}", s.symbol_rate_ks, if too_strong { " !" } else { "" });
        let details = painter.layout_no_wrap(details, FontId::proportional(theme().small), details_color);
        let width = title.size().x.max(details.size().x) + 20.0;
        let (rect, response) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
        let (fill_color, line) = match (selected, response.hovered()) {
            (true, _) => (theme().primary, theme().primary),
            (false, true) => (theme().button_hover, theme().button_hover),
            (false, false) => (theme().bar, theme().line),
        };
        ui.painter().rect(rect, CornerRadius::same(theme().control_radius), fill_color, Stroke::new(1.0, line), egui::StrokeKind::Inside);
        ui.painter().galley(rect.min + vec2(10.0, 3.0), title, theme().text);
        ui.painter().galley(pos2(rect.left() + 10.0, rect.bottom() - 4.0 - details.size().y), details, theme().muted);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{:.3} MHz", s.mhz)));
        let tooltip = match relative {
            Some(_) if too_strong => fill(t.signal_too_strong, &[&format!("{:.3}", s.mhz)]),
            Some(_) => fill(t.signal_tooltip_beacon, &[&format!("{:.3}", s.mhz)]),
            None => fill(t.signal_tooltip, &[&format!("{:.3}", s.mhz)]),
        };
        response.on_hover_text(tooltip)
    }

    /// Draws the spectrum and waterfall; a click selects a signal, a double click centres the receiver.
    fn spectrum(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let tex = self
            .waterfall_tex
            .get_or_insert_with(|| ui.ctx().load_texture("waterfall", self.waterfall.clone(), TextureOptions::LINEAR))
            .clone();
        let response = ui.interact(rect, ui.id().with("spectrum"), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(theme().radius), theme().plot);

        let full = rect.shrink(1.0);
        let spec_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), full.height() * 0.48));
        let axis_h = 20.0;
        let wf_rect = Rect::from_min_max(pos2(full.left(), spec_rect.bottom() + axis_h), full.max);
        painter.image(tex.id(), wf_rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);

        // The drawn spectrum is positioned relative to the centre the frame was tuned to.
        let (frame_center, span_mhz) = self.frame_span();
        let x_of = |mhz: f64| full.left() + ((mhz - frame_center) / span_mhz + 0.5) as f32 * full.width();
        let mhz_of = |x: f32| frame_center + ((x - full.left()) / full.width() - 0.5) as f64 * span_mhz;

        // dB grid.
        let (lo, hi) = self.range;
        let y_of = |db: f32| spec_rect.bottom() - (db - lo) / (hi - lo) * spec_rect.height();
        let grid = theme().grid;
        let mut db = (lo / 10.0).ceil() * 10.0;
        while db < hi {
            let y = y_of(db);
            painter.line_segment([pos2(spec_rect.left(), y), pos2(spec_rect.right(), y)], Stroke::new(1.0, grid));
            // Near the upper edge the number would be cut off.
            if y - spec_rect.top() > 13.0 {
                painter.text(pos2(spec_rect.right() - 6.0, y - 1.0), Align2::RIGHT_BOTTOM, format!("{db:.0} dB"), FontId::proportional(theme().small - 0.5), theme().muted);
            }
            db += 10.0;
        }

        // Frequency axis: pick a step that leaves at least ~90 pixels between ticks.
        let min_step = span_mhz * 90.0 / full.width().max(1.0) as f64;
        let step = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0].into_iter().find(|&s| s >= min_step).unwrap_or(10.0);
        let mut f = ((frame_center - span_mhz / 2.0) / step).ceil() * step;
        let axis = Rect::from_min_max(pos2(full.left(), spec_rect.bottom()), pos2(full.right(), wf_rect.top()));
        painter.rect_filled(axis, CornerRadius::ZERO, theme().bg);
        while f <= frame_center + span_mhz / 2.0 {
            let x = x_of(f);
            painter.line_segment([pos2(x, spec_rect.top()), pos2(x, spec_rect.bottom())], Stroke::new(1.0, grid));
            painter.text(pos2(x, axis.center().y), Align2::CENTER_CENTER, format!("{f:.2}"), digits(theme().small), theme().muted);
            f += step;
        }

        // Band occupied by the selected signal; with a label once the decoder has found its frames:
        // green while they decode, red while they are too weak to decode.
        let state = self.lock_on_selection();
        let tag = match state {
            LockState::Decoding => Some((self.t().locked, theme().good)),
            LockState::TooWeak => Some((self.t().too_weak, theme().bad)),
            LockState::Searching => None,
        };
        let locked = tag.is_some();
        let color = tag.map_or(theme().band, |(_, c)| c);
        let half = self.occupied_khz() as f64 / 2000.0;
        let band = Rect::from_x_y_ranges(x_of(self.selected_mhz - half)..=x_of(self.selected_mhz + half), spec_rect.y_range());
        painter.rect_filled(band, CornerRadius::ZERO, color.gamma_multiply(if locked { 0.18 } else { 0.10 }));
        let edge = if locked { Stroke::new(2.0, color) } else { Stroke::new(1.0, color.gamma_multiply(0.5)) };
        for x in [band.left(), band.right()] {
            painter.line_segment([pos2(x, spec_rect.top()), pos2(x, spec_rect.bottom())], edge);
        }
        let sx = x_of(self.selected_mhz);
        painter.line_segment([pos2(sx, spec_rect.top()), pos2(sx, wf_rect.bottom())], Stroke::new(1.0, color.gamma_multiply(0.8)));

        // Spectrum: gradient fill below, line on top.
        if !self.smoothed.is_empty() {
            // Averaged down to about one point per pixel.
            let group = (self.smoothed.len() as f32 / spec_rect.width()).floor().max(1.0) as usize;
            let values: Vec<f32> = self.smoothed.chunks(group).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
            let n = values.len();
            let points: Vec<Pos2> = values
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let x = spec_rect.left() + (i as f32 + 0.5) / n as f32 * spec_rect.width();
                    pos2(x, y_of(v).clamp(spec_rect.top(), spec_rect.bottom()))
                })
                .collect();
            let mut mesh = Mesh::default();
            for p in &points {
                let t = 1.0 - (p.y - spec_rect.top()) / spec_rect.height();
                mesh.colored_vertex(*p, theme().trace.gamma_multiply(0.06 + 0.14 * t));
                mesh.colored_vertex(pos2(p.x, spec_rect.bottom()), theme().trace.gamma_multiply(0.04));
            }
            for i in 0..n as u32 - 1 {
                let a = 2 * i;
                mesh.add_triangle(a, a + 1, a + 2);
                mesh.add_triangle(a + 1, a + 3, a + 2);
            }
            painter.add(Shape::mesh(mesh));
            painter.add(Shape::line(points, Stroke::new(1.4, theme().trace)));
        }

        // Places of the labels above the signals, so that none covers another. The selected signal
        // has a tag with the station's name, if known, above the state.
        let mut taken: Vec<Rect> = Vec::new();
        if let Some((state, tag_color)) = tag {
            let lines: Vec<_> = self
                .station_at(self.selected_mhz)
                .into_iter()
                .chain([state])
                .map(|text| painter.layout_no_wrap(text.to_string(), strong(theme().small), theme().on_state))
                .collect();
            let width = lines.iter().map(|l| l.size().x).fold(0.0, f32::max);
            let height: f32 = lines.iter().map(|l| l.size().y).sum();
            let size = vec2(width + 12.0, height + 4.0);
            let x = (sx - size.x / 2.0).min(spec_rect.right() - size.x).max(spec_rect.left());
            let tag = Rect::from_min_size(pos2(x, spec_rect.top() + 2.0), size);
            painter.rect_filled(tag, CornerRadius::same(theme().control_radius.min(4)), tag_color);
            let mut y = tag.top() + 2.0;
            for line in lines {
                let next = y + line.size().y;
                painter.galley(pos2(tag.center().x - line.size().x / 2.0, y), line, theme().on_state);
                y = next;
            }
            taken.push(tag);
        }

        // Name or symbol rate above each other signal found.
        // A label that would cover another one moves aside, as long as it stays above its own signal;
        // one without room there, or on the dB scale on the right, is left out.
        for s in &self.signals {
            let x = x_of(s.mhz);
            let selected = same_signal(s.mhz, s.symbol_rate_ks, self.selected_mhz);
            if !spec_rect.x_range().contains(x) || (locked && selected) {
                continue;
            }
            let half = s.symbol_rate_ks as f64 / 2000.0;
            let n = self.smoothed.len() as f32;
            let bin = |mhz: f64| (((x_of(mhz) - spec_rect.left()) / spec_rect.width() * n).max(0.0) as usize).min(self.smoothed.len().saturating_sub(1));
            let top = self.smoothed[bin(s.mhz - half)..=bin(s.mhz + half)].iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let (text, color) = match self.station_at(s.mhz) {
                Some(name) => (name.to_string(), theme().text),
                None => (format!("{:.0}k", s.symbol_rate_ks), theme().muted),
            };
            let y = (y_of(top) - 5.0).max(spec_rect.top() + 16.0);
            let galley = painter.layout_no_wrap(text, strong(theme().small), color);
            let area = Align2::CENTER_BOTTOM.anchor_size(pos2(x, y), galley.size());
            let room = spec_rect.with_max_x(spec_rect.right() - 48.0);
            if let Some(area) = free_place(area, room, &taken) {
                painter.galley(area.min, galley, color);
                taken.push(area);
            }
        }

        // Frequency under the mouse cursor.
        if let Some(pos) = response.hover_pos() {
            painter.line_segment([pos2(pos.x, spec_rect.top()), pos2(pos.x, wf_rect.bottom())], Stroke::new(1.0, theme().text.gamma_multiply(0.3)));
            let label = format!("{:.3} MHz", mhz_of(pos.x));
            let galley = painter.layout_no_wrap(label, digits(13.0), theme().text);
            let at = pos2((pos.x + 8.0).min(spec_rect.right() - galley.size().x - 12.0), spec_rect.top() + 8.0);
            let bg = Rect::from_min_size(at - vec2(6.0, 3.0), galley.size() + vec2(12.0, 6.0));
            painter.rect_filled(bg, CornerRadius::same(theme().control_radius.min(4)), theme().popup.gamma_multiply(0.92));
            painter.galley(at, galley, theme().text);
        }
        // Dragging shifts the receiver; the selected signal stays put in RF.
        if response.dragged() && response.drag_delta().x != 0.0 {
            let shift = -(response.drag_delta().x / full.width()) as f64 * span_mhz;
            let center = ((self.center_mhz + shift) * 1000.0).round() / 1000.0;
            self.retune(center);
        }
        // The wheel moves the selected signal step by step.
        if response.hovered() {
            let (steps, shift) = wheel_steps(ui);
            if steps != 0 {
                let step = if shift { WHEEL_STEP_MHZ * 10.0 } else { WHEEL_STEP_MHZ };
                self.selected_mhz = ((self.selected_mhz + steps as f64 * step) * 1000.0).round() / 1000.0;
                self.selection_changed();
            }
        }
        if let Some(pos) = response.interact_pointer_pos() {
            if response.double_clicked() {
                self.selected_mhz = mhz_of(pos.x);
                self.auto_detect(self.selected_mhz);
                self.center_on(self.selected_mhz);
            } else if response.clicked() {
                let before = self.selected_mhz;
                self.selected_mhz = mhz_of(pos.x);
                self.auto_detect(self.selected_mhz);
                // A click beside the signals does not take the selection off the broadcast being watched.
                if self.decoder.is_some() && self.detection.is_none() {
                    self.selected_mhz = before;
                }
            }
        }
    }
}

/// `area`, moved aside if needed so that it covers none of `taken` but still stands above the
/// point it was centred on; `None` if there is no such place within `room`.
fn free_place(area: Rect, room: Rect, taken: &[Rect]) -> Option<Rect> {
    let gap = vec2(LABEL_GAP, 0.0);
    let beside = taken.iter().flat_map(|t| [t.right() + LABEL_GAP - area.left(), t.left() - LABEL_GAP - area.right()]);
    let mut shifts: Vec<f32> = std::iter::once(0.0).chain(beside).filter(|d| d.abs() < area.width() / 2.0).collect();
    shifts.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
    shifts.into_iter().map(|d| area.translate(vec2(d, 0.0))).find(|a| {
        // A little less than the gap, for rounding.
        let around = a.expand2(gap * 0.9);
        a.left() > room.left() && a.right() < room.right() && !taken.iter().any(|t| t.intersects(around))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_make_room_for_each_other() {
        let label = |x: f32| Rect::from_center_size(pos2(x, 20.0), vec2(40.0, 12.0));
        let room = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 100.0));
        // Alone it stays; next to another it moves to the nearer side; right behind one it is left out.
        assert_eq!(free_place(label(100.0), room, &[]), Some(label(100.0)));
        assert_eq!(free_place(label(140.0), room, &[label(100.0)]), Some(label(145.0)));
        assert_eq!(free_place(label(60.0), room, &[label(100.0)]), Some(label(55.0)));
        assert_eq!(free_place(label(105.0), room, &[label(100.0)]), None);
        // Between two neighbours without enough space, and at the edge.
        assert_eq!(free_place(label(140.0), room, &[label(100.0), label(180.0)]), None);
        assert_eq!(free_place(label(390.0), room, &[]), None);
        // Another height does not count.
        assert_eq!(free_place(label(100.0), room, &[label(100.0).translate(vec2(0.0, 30.0))]), Some(label(100.0)));
    }
}
