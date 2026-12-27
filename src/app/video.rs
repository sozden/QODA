//! The picture, the controls under it, and full screen.

use std::time::Duration;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

use super::{Instant, LockState, QodaApp, lock_state};
use crate::decoder::{VIDEO_HEIGHT, VIDEO_WIDTH};
use qoda::ui::{Icon, checkbox, digits, icon_button, slider, strong, theme};

pub(super) const ASPECT: f32 = VIDEO_WIDTH as f32 / VIDEO_HEIGHT as f32;
const BAR_HEIGHT: f32 = 42.0;
/// Text on the black of the picture, the same in every design.
pub(super) const ON_BLACK: Color32 = Color32::from_rgb(234, 232, 227);
pub(super) const ON_BLACK_MUTED: Color32 = Color32::from_rgb(154, 154, 149);
pub(super) const ON_BLACK_BAD: Color32 = Color32::from_rgb(242, 118, 100);
pub(super) const ON_BLACK_GOOD: Color32 = Color32::from_rgb(124, 214, 110);
/// In full screen the controls and the mouse pointer hide after this long without movement.
const HIDE_AFTER: Duration = Duration::from_millis(2500);

impl QodaApp {
    pub(super) fn central(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        if self.decoder.is_none() && !self.mosaic.on {
            self.spectrum_with_signals(ui, area);
            return;
        }
        // Video on top with its controls, at most 64% of the area; spectrum below.
        let video_h = (area.width() / ASPECT).min(area.height() * 0.64 - BAR_HEIGHT);
        let frame = Rect::from_min_size(area.min, vec2(area.width(), video_h + BAR_HEIGHT));
        let corner = CornerRadius::same(theme().radius);
        ui.painter().rect_filled(frame, corner, theme().bar);
        let picture = frame.with_max_y(frame.top() + video_h);
        self.picture(ui, picture, CornerRadius { sw: 0, se: 0, ..corner });
        ui.painter().rect_stroke(frame, corner, Stroke::new(1.0, theme().card_line), StrokeKind::Inside);
        self.media_bar(ui, frame.with_min_y(picture.bottom()));
        self.spectrum_with_signals(ui, area.with_min_y(frame.bottom() + 8.0));
    }

    pub(super) fn fullscreen_video(&mut self, ui: &mut egui::Ui, rect: Rect) {
        self.picture(ui, rect, CornerRadius::ZERO);
        if ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_down()) {
            self.mouse_moved = Instant::now();
        }
        let bar = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 40.0), vec2(rect.width().min(820.0), BAR_HEIGHT));
        let over_bar = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| bar.contains(p));
        if self.mouse_moved.elapsed() < HIDE_AFTER || over_bar {
            ui.painter().rect_filled(bar, CornerRadius::same(theme().radius.max(4)), theme().bar.gamma_multiply(0.92));
            self.media_bar(ui, bar);
            ui.ctx().request_repaint_after(HIDE_AFTER);
        } else {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
    }

    fn picture(&mut self, ui: &mut egui::Ui, rect: Rect, corner: CornerRadius) {
        if self.mosaic.on {
            self.mosaic_view(ui, rect.shrink(if self.fullscreen { 0.0 } else { 1.0 }));
            return;
        }
        let t = self.t();
        let response = ui.interact(rect, ui.id().with("video"), Sense::click());
        if response.double_clicked() {
            self.set_fullscreen(ui.ctx(), !self.fullscreen);
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, corner, Color32::BLACK);
        // Fit a 16:9 area into the rectangle.
        let size = if rect.width() / rect.height() > ASPECT {
            vec2(rect.height() * ASPECT, rect.height())
        } else {
            vec2(rect.width(), rect.width() / ASPECT)
        };
        let picture = Rect::from_center_size(rect.center(), size);
        if let Some(tex) = &self.video_tex {
            painter.image(tex.id(), picture, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            return;
        }
        let state = self.decoder.as_ref().map(|d| {
            let status = d.status.lock().unwrap();
            (lock_state(&status.stats), status.player.is_some())
        });
        let (text, color) = match state {
            // The player gives up on video it does not know.
            Some((LockState::Decoding, true)) => (t.video_unknown, ON_BLACK),
            Some((LockState::Decoding, false)) => (t.video_waiting, ON_BLACK),
            Some((LockState::TooWeak, _)) => (t.too_weak, ON_BLACK_BAD),
            _ => (t.video_searching, ON_BLACK),
        };
        painter.text(rect.center(), Align2::CENTER_CENTER, text, strong(18.0), color);
        let details = format!("{:.3} MHz · {:.0} kS/s", self.selected_mhz, self.symbol_rate_ks);
        painter.text(rect.center() + vec2(0.0, 24.0), Align2::CENTER_CENTER, details, FontId::proportional(theme().body), ON_BLACK_MUTED);
    }

    /// Station name, sound, snapshot, recording and full screen.
    fn media_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let t = self.t();
        let inner = rect.shrink2(vec2(10.0, 4.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let muted = self.audio_control.muted();
            let (icon, color) = if muted { (Icon::Muted, theme().warn) } else { (Icon::Volume, theme().text) };
            if icon_button(ui, icon, color, t.mute_tooltip).clicked() {
                self.toggle_mute();
            }
            let mut percent = (self.audio_control.volume() * 100.0).round();
            let mut auto = self.audio_control.auto_level();
            let volume = ui.add_enabled_ui(!muted, |ui| slider(ui, &mut percent, 0.0..=400.0, 1.0, 110.0)).inner.on_hover_text(t.volume);
            ui.add_sized([44.0, 20.0], egui::Label::new(RichText::new(format!("{percent:.0} %")).color(theme().muted)));
            let level = checkbox(ui, &mut auto, t.auto_level).on_hover_text(t.auto_level_tooltip);
            if volume.changed() || level.changed() {
                self.audio_control.set_volume(percent / 100.0);
                self.audio_control.set_auto_level(auto);
            }
            // The settings file is written once the slider is let go.
            if volume.drag_stopped() || (volume.changed() && !volume.dragged()) || level.changed() {
                self.save_settings();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let icon = if self.fullscreen { Icon::Shrink } else { Icon::Expand };
                if icon_button(ui, icon, theme().text, t.fullscreen_tooltip).clicked() {
                    self.set_fullscreen(ui.ctx(), !self.fullscreen);
                }
                // The button in the signals strip is out of sight in full screen.
                if self.fullscreen {
                    let color = if self.mosaic.on { theme().accent } else { theme().text };
                    if icon_button(ui, Icon::Grid, color, t.mosaic_tooltip).clicked() {
                        self.toggle_mosaic();
                    }
                }
                let recorded = self.ts_recorder.progress();
                let (icon, tooltip) = if recorded.is_some() { (Icon::Stop, t.stop_ts_tooltip) } else { (Icon::Record, t.record_ts_tooltip) };
                if icon_button(ui, icon, if recorded.is_some() { theme().bad } else { theme().text }, tooltip).clicked() {
                    self.toggle_ts_recording();
                }
                if let Some(bytes) = recorded {
                    ui.label(RichText::new(format!("{:.1} MB", bytes as f64 / 1e6)).font(digits(theme().body + 1.0)).color(theme().bad));
                }
                ui.add_enabled_ui(self.video_tex.is_some(), |ui| {
                    if icon_button(ui, Icon::Camera, theme().text, t.snapshot_tooltip).clicked() {
                        self.save_snapshot();
                    }
                });
                if let Some((name, _)) = self.service_title() {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(name).font(strong(15.0)).color(theme().station)).truncate());
                }
            });
        });
    }
}
