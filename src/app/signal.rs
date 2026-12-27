//! Right panel: quality of the watched signal, or the log of the stations received.

use std::sync::atomic::Ordering;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Shape, Stroke, pos2, vec2};

use super::{Status, HISTORY_POINTS, LockState, PanelTab, QodaApp, lock_state, sidebar::open_folder};
use crate::decoder::{DecoderStatus, PlayerIssue};
use crate::i18n::{Strings, fill};
use qoda::dvbs2::plheader::Pls;
use qoda::tsinfo::{ServiceInfo, StreamKind};
use qoda::theme::Sections;
use qoda::ui::{caption, card, digits, dot, metric, strong, theme};

/// Range of the SNR scale (dB).
const SNR_RANGE: std::ops::RangeInclusive<f32> = 0.0..=20.0;
/// Continuity errors before the broadcast itself is said to be damaged.
const MIN_SOURCE_ERRORS: u64 = 50;

impl QodaApp {
    pub(super) fn signal_panel(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        ui.horizontal(|ui| {
            for (tab, text) in [(PanelTab::Signal, t.tab_signal), (PanelTab::Stations, t.tab_stations)] {
                let selected = self.tab == tab;
                let galley = ui.painter().layout_no_wrap(text.to_string(), strong(theme().body), if selected { theme().text } else { theme().muted });
                let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(16.0, 12.0), Sense::click());
                response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, text));
                ui.painter().galley(rect.min + vec2(8.0, 5.0), galley, theme().text);
                if selected {
                    let line = [rect.left_bottom() + vec2(8.0, 0.0), rect.right_bottom() - vec2(8.0, 0.0)];
                    ui.painter().line_segment(line, Stroke::new(2.0, theme().accent));
                }
                if response.clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.tab {
            PanelTab::Signal => self.signal_tab(ui),
            PanelTab::Stations => self.stations_tab(ui),
        });
    }

    fn signal_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let Some(d) = &self.decoder else {
            card(ui, t.card_watch, |ui| {
                // What the receiver is doing until it runs; the status bar is easily missed.
                if matches!(self.status, Status::Connecting(_) | Status::Searching | Status::Error(_) | Status::NoAnswer(_)) {
                    ui.label(RichText::new(self.status_text()).color(theme().warn));
                    ui.add_space(4.0);
                }
                ui.label(RichText::new(if self.handle.is_some() { t.how_to_watch } else { t.how_to_start }).color(theme().muted));
            });
            return;
        };
        let status = d.status.lock().unwrap().clone();
        let dropped = d.dropped.load(Ordering::Relaxed);
        let s = &status.stats;
        let state = lock_state(s);
        let (lock_text, lock_color) = match state {
            LockState::Decoding => (t.locked, theme().good),
            LockState::TooWeak => (t.too_weak, theme().bad),
            LockState::Searching => (t.searching, theme().warn),
        };
        card(ui, t.card_service, |ui| {
            let name = s.service.name.as_deref().unwrap_or("—");
            ui.horizontal(|ui| {
                ui.label(RichText::new(name).font(strong(22.0)).color(if s.service.name.is_some() { theme().station } else { theme().muted }));
                if let Some(p) = &s.service.provider {
                    ui.add(egui::Label::new(RichText::new(p).color(theme().muted)).truncate());
                }
            });
            ui.horizontal(|ui| {
                dot(ui, lock_color);
                let label = ui.label(RichText::new(lock_text).font(strong(theme().body)).color(lock_color));
                if state == LockState::TooWeak {
                    label.on_hover_text(t.too_weak_tooltip);
                }
            });
            if let Some(p) = s.pls {
                ui.label(RichText::new(describe_pls(&p, t)).size(theme().body).color(theme().text));
            }
            let streams = describe_streams(&s.service, t);
            if !streams.is_empty() {
                ui.label(RichText::new(streams).size(theme().body).color(theme().muted));
            }
        });
        let warnings = self.warnings(&status, dropped);
        if !warnings.is_empty() {
            card(ui, t.card_warnings, |ui| {
                for w in warnings {
                    ui.label(RichText::new(w).size(theme().body).color(theme().warn));
                }
                if !self.mosaic.on && self.narrower_rate().is_some() && self.link().is_some_and(|l| !l.is_good()) && ui.button(t.narrow_now).clicked() {
                    self.narrow_to_selection();
                }
                if let Some(rate) = self.lower_wideband_rate().filter(|_| self.mosaic.on)
                    && ui.button(fill(t.lower_rate, &[&format!("{rate:.0}")])).clicked()
                {
                    self.send_sample_rate(rate);
                    self.retune(self.center_mhz);
                }
            });
        }
        let locked = state != LockState::Searching;
        let required = s.pls.and_then(|p| p.required_snr_db()).filter(|_| locked);
        card(ui, t.card_snr, |ui| self.snr_view(ui, locked.then_some(s.snr_db), required));
        card(ui, t.card_constellation, |ui| self.constellation_view(ui));
        card(ui, t.card_details, |ui| {
            egui::Grid::new("metrics").num_columns(2).spacing([8.0, 10.0]).show(ui, |ui| {
                metric(ui, t.metric_frames_ok, &s.frames_ok.to_string(), theme().text);
                metric(ui, t.metric_frames_failed, &s.frames_failed.to_string(), if s.frames_failed > 0 { theme().bad } else { theme().text });
                ui.end_row();
                metric(ui, t.metric_carrier, &format!("{:+.1} kHz", s.carrier_offset_hz / 1e3), theme().text);
                metric(ui, t.metric_ldpc, &s.ldpc_iterations.to_string(), theme().text);
                ui.end_row();
                metric(ui, t.metric_ts_packets, &s.ts_packets.to_string(), theme().text);
                metric(ui, t.metric_cc, &s.ts_cc_errors.to_string(), if s.ts_cc_errors > 0 { theme().warn } else { theme().text });
                ui.end_row();
            });
        });
    }

    fn warnings(&self, status: &DecoderStatus, dropped: u64) -> Vec<String> {
        let t = self.t();
        let s = &status.stats;
        let mut warnings = Vec::new();
        if self.link().is_some_and(|l| !l.is_good()) {
            warnings.push(t.warn_link.to_string());
        }
        // Packets missing although nearly every frame decoded were missing when the station sent them.
        if s.ts_cc_errors > MIN_SOURCE_ERRORS && s.ts_cc_errors > 5 * s.frames_failed {
            warnings.push(fill(t.warn_source, &[&s.ts_cc_errors]));
        }
        if s.frames_unsupported > 0 {
            warnings.push(fill(t.warn_unsupported, &[&s.frames_unsupported]));
        }
        if dropped > 0 {
            warnings.push(fill(t.warn_iq_dropped, &[&dropped]));
        }
        if status.ts_dropped > 0 {
            warnings.push(fill(t.warn_ts_dropped, &[&status.ts_dropped]));
        }
        if let Some(issue) = &status.player {
            warnings.push(match issue {
                PlayerIssue::FfmpegMissing => t.ffmpeg_missing.to_string(),
                PlayerIssue::FfplayMissing => t.ffplay_missing.to_string(),
                PlayerIssue::StartFailed { program, error } => fill(t.player_start_failed, &[program, error]),
                PlayerIssue::Closed => t.player_closed.to_string(),
            });
        }
        warnings
    }

    /// The SNR as a number, on a scale with the MODCOD's threshold, and over the last two minutes.
    fn snr_view(&self, ui: &mut egui::Ui, snr: Option<f32>, required: Option<f32>) {
        let t = self.t();
        let margin = snr.zip(required).map(|(s, r)| s - r);
        let color = snr.map_or(theme().muted, |_| margin_color(margin));
        ui.horizontal(|ui| {
            let text = snr.map_or("—".to_string(), |v| format!("{v:.1}"));
            ui.label(RichText::new(text).font(digits(32.0)).color(color));
            ui.label(RichText::new("dB").size(14.0).color(theme().muted));
            if let Some(m) = margin {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new(format!("{m:+.1} dB")).font(digits(16.0)).color(color));
                            ui.label(RichText::new(t.margin).size(theme().small).color(theme().muted));
                        });
                    });
                })
                .response
                .on_hover_text(fill(t.margin_tooltip, &[&format!("{:.1}", required.unwrap_or(0.0))]));
            }
        });
        let share = |db: f32| ((db - SNR_RANGE.start()) / (SNR_RANGE.end() - SNR_RANGE.start())).clamp(0.0, 1.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(bar, 3.0, theme().track);
        if let Some(v) = snr {
            painter.rect_filled(bar.with_max_x(bar.left() + bar.width() * share(v)), 3.0, color);
        }
        if let Some(r) = required {
            let x = bar.left() + bar.width() * share(r);
            painter.line_segment([pos2(x, bar.top() - 3.0), pos2(x, bar.bottom() + 3.0)], Stroke::new(2.0, theme().text));
        }
        ui.add_space(6.0);

        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(theme().control_radius), inset());
        // The scale fits the history, with a little room.
        let values = || self.snr_history.iter().flatten().copied().chain(required);
        let low = values().fold(f32::INFINITY, f32::min) - 1.0;
        let high = (values().fold(f32::NEG_INFINITY, f32::max) + 1.0).max(low + 4.0);
        // The caption has a line of its own above the curve.
        let caption = painter.text(rect.left_top() + vec2(6.0, 3.0), Align2::LEFT_TOP, t.last_two_minutes, FontId::proportional(theme().small - 1.0), theme().muted);
        let plot = rect.with_min_y(caption.bottom() + 2.0).with_max_y(rect.bottom() - 4.0);
        let y_of = |db: f32| plot.bottom() - (db - low) / (high - low) * plot.height();
        if let Some(r) = required {
            let y = y_of(r);
            painter.add(Shape::dashed_line(&[pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, theme().muted), 4.0, 4.0));
        }
        let first = HISTORY_POINTS - self.snr_history.len();
        let x_of = |i: usize| rect.left() + (first + i) as f32 / (HISTORY_POINTS - 1) as f32 * rect.width();
        let mut run = Vec::new();
        for (i, v) in self.snr_history.iter().enumerate() {
            match v {
                Some(v) => run.push(pos2(x_of(i), y_of(*v))),
                // A gap in the line where the lock was lost.
                None => painter_line(&painter, std::mem::take(&mut run)),
            }
        }
        painter_line(&painter, run);
    }

    fn constellation_view(&self, ui: &mut egui::Ui) {
        let side = ui.available_width().min(156.0);
        let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::hover());
        let rect = egui::Rect::from_center_size(outer.center(), vec2(side, side));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(theme().control_radius), inset());
        let c = rect.center();
        // 1.0 on the unit constellation, leaving room for noise around it.
        let unit = side / 3.2;
        let grid = Stroke::new(1.0, theme().grid);
        painter.line_segment([pos2(rect.left(), c.y), pos2(rect.right(), c.y)], grid);
        painter.line_segment([pos2(c.x, rect.top()), pos2(c.x, rect.bottom())], grid);
        painter.circle_stroke(c, unit, grid);
        let newest = self.constellation.len().saturating_sub(1);
        for (age, symbols) in self.constellation.iter().enumerate() {
            let color = theme().trace.gamma_multiply(if age == newest { 0.9 } else { 0.35 });
            for z in symbols {
                painter.circle_filled(c + vec2(z.re, -z.im) * unit, 1.5, color);
            }
        }
    }

    fn stations_tab(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        if self.stations.stations.is_empty() {
            card(ui, t.tab_stations, |ui| {
                ui.label(RichText::new(t.no_stations).color(theme().muted));
            });
            return;
        }
        let (mut select, mut remove) = (None, None);
        for s in &self.stations.stations {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
            let fill_color = if response.hovered() { theme().button } else { theme().card };
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, CornerRadius::same(theme().radius), fill_color);
            if theme().sections == Sections::Rules {
                painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme().line));
            }
            let left = rect.left() + 12.0;
            let right = rect.right() - 12.0;
            painter.text(pos2(left, rect.top() + 9.0), Align2::LEFT_TOP, &s.call, strong(15.0), theme().station);
            painter.text(pos2(right, rect.top() + 10.0), Align2::RIGHT_TOP, format!("{:.1} dB", s.best_snr_db), digits(theme().body + 1.0), theme().text);
            let line = format!("{:.3} · {:.0}k · {}", s.frequency_mhz, s.symbol_rate_ks, s.mode);
            painter.text(pos2(left, rect.bottom() - 9.0), Align2::LEFT_BOTTOM, line, FontId::proportional(theme().small), theme().muted);
            // Month, day and time; the year is in the tooltip.
            let seen = s.last_seen.get(5..).unwrap_or(&s.last_seen);
            painter.text(pos2(right, rect.bottom() - 9.0), Align2::RIGHT_BOTTOM, seen, FontId::proportional(theme().small), theme().muted);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &s.call));
            if response.clicked() {
                select = Some((s.frequency_mhz, s.symbol_rate_ks));
            }
            response.context_menu(|ui| {
                if ui.button(t.remove_station).clicked() {
                    remove = Some(s.call.clone());
                    ui.close();
                }
            });
            response.on_hover_text(fill(t.station_tooltip, &[&s.provider, &s.first_seen, &s.last_seen]));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            caption(ui, t.stations_note);
        });
        if ui.button(t.open_log).clicked() {
            if let Some(folder) = self.stations.path().and_then(|p| p.parent()) {
                open_folder(folder);
            }
        }
        if let Some((mhz, rs)) = select {
            self.select_signal(mhz, rs, self.rolloff);
        }
        if let Some(call) = remove {
            self.stations.remove(&call);
        }
    }
}

/// Background of the small plots in this panel: a shade off the box they are in.
fn inset() -> Color32 {
    if theme().dark { theme().plot } else { theme().bg }
}

fn painter_line(painter: &egui::Painter, points: Vec<egui::Pos2>) {
    if points.len() > 1 {
        painter.add(Shape::line(points, Stroke::new(1.6, theme().trace)));
    }
}

/// Green with at least 3 dB to spare, amber above the threshold, red at or below it.
fn margin_color(margin: Option<f32>) -> Color32 {
    match margin {
        Some(m) if m >= 3.0 => theme().good,
        Some(m) if m >= 1.0 => theme().warn,
        Some(_) => theme().bad,
        None => theme().text,
    }
}

/// Frame signalling described in the selected language, e.g. "QPSK 4/5, normal frame, no pilots".
fn describe_pls(p: &Pls, t: &Strings) -> String {
    let size = if p.short_frame { t.frame_short } else { t.frame_normal };
    let pilots = if p.pilots { t.pilots_on } else { t.pilots_off };
    match (p.modcod, p.modulation_and_rate()) {
        (0, _) => t.frame_dummy.to_string(),
        (_, Some((m, (n, d)))) => format!("{} {n}/{d}, {size}, {pilots}", m.name()),
        (mc, None) => fill(t.modcod_reserved, &[&mc]),
    }
}

/// Stream types listed in the selected language, e.g. "H.264 video, MP2 audio".
fn describe_streams(service: &ServiceInfo, t: &Strings) -> String {
    service
        .stream_list()
        .iter()
        .map(|(codec, kind)| {
            let kind = match kind {
                StreamKind::Video => t.stream_video,
                StreamKind::Audio => t.stream_audio,
                StreamKind::Data => t.stream_data,
            };
            format!("{codec} {kind}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
