//! Left panel: receiver, frequency, broadcast settings, recordings and the monitor output.

use std::path::Path;

use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::{self, RichText, vec2};

use super::{QodaApp, RECORDINGS_DIR, ROLLOFFS, WIDEBAND_MIN_RATE};
use crate::i18n::{Strings, fill};
use crate::sdr::{Command, DeviceKind};
use qoda::sigmf::SAMPLE_BYTES;
use qoda::ui::{Icon, caption, checkbox, digits, dot, folding_card, freq_tuner, icon_button, list, slider, theme};

/// QO-100 wideband transponder: downlink = uplink + this (MHz); 2401.5 MHz → 10491 MHz.
const UPLINK_OFFSET_MHZ: f64 = 8089.5;
/// Common LNB local oscillators (MHz, note); 0 means the receiver is fed the RF directly.
const LO_PRESETS: &[(f64, &str)] = &[
    (0.0, ""),
    (9750.0, "Universal low band / QO-100"),
    (10600.0, "Universal high band"),
    (10750.0, "Single LO"),
    (11300.0, "Single LO"),
    (5150.0, "C band"),
];
/// Symbol rates used on QO-100 (kS/s).
const SYMBOL_RATES: [f32; 8] = [33.0, 66.0, 125.0, 250.0, 333.0, 500.0, 1000.0, 1500.0];
/// Recordings listed for playback.
const LISTED_RECORDINGS: usize = 8;

fn label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).color(theme().muted))
}

fn grid(id: &str) -> egui::Grid {
    egui::Grid::new(id).num_columns(2).min_col_width(84.0).spacing([10.0, 5.0])
}

impl QodaApp {
    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let t = self.t();
            folding_card(ui, "receiver", t.card_receiver, true, |ui| self.receiver_card(ui));
            folding_card(ui, "frequency", t.card_frequency, true, |ui| self.frequency_card(ui));
            folding_card(ui, "broadcast", t.card_broadcast, true, |ui| self.broadcast_card(ui));
            folding_card(ui, "recordings", t.card_recording, true, |ui| self.recording_card(ui));
            folding_card(ui, "monitor", t.card_monitor, false, |ui| self.monitor_card(ui));
        });
    }

    fn receiver_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let running = self.handle.is_some();
        ui.add_enabled_ui(!running, |ui| {
            let current = self.devices.get(self.device_index).map_or(t.no_receiver, |d| d.label.as_str());
            let before = self.device_index;
            ui.scope(|ui| {
                theme().use_fields(ui);
                list("device")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (i, d) in self.devices.iter().enumerate() {
                            ui.selectable_value(&mut self.device_index, i, &d.label);
                        }
                    })
                    .response
                    .on_hover_text(current);
            });
            if self.device_index != before {
                self.fit_to_device();
            }
            ui.horizontal(|ui| {
                let searching = self.finder.is_some();
                let button = ui.add_enabled(!searching, egui::Button::new(t.find_receivers)).on_hover_text(t.find_receivers_tooltip);
                if button.clicked() {
                    self.find_devices(ui.ctx(), true);
                }
                if searching {
                    ui.spinner();
                } else {
                    if address_menu(ui, t, &mut self.network_input) {
                        self.add_network_device();
                    }
                }
            });
        });
        ui.add_space(4.0);
        let kind = self.device_kind();
        if kind == DeviceKind::File {
            label(ui, &fill(t.playing_recording, &[&format!("{:.1}", self.sample_rate_ms)]));
            return;
        }
        grid("receiver").show(ui, |ui| {
            theme().use_fields(ui);
            label(ui, t.sample_rate);
            let before = self.sample_rate_ms;
            list("rate")
                .selected_text(format!("{} MS/s", self.sample_rate_ms))
                .show_ui(ui, |ui| {
                    for &r in kind.sample_rates() {
                        ui.selectable_value(&mut self.sample_rate_ms, r, format!("{r} MS/s"));
                    }
                });
            if self.sample_rate_ms != before {
                let rate = std::mem::replace(&mut self.sample_rate_ms, before);
                self.set_sample_rate(ui.ctx(), rate);
                // A rate picked by hand ends the wideband view.
                self.before_wideband = None;
            }
            ui.end_row();

            label(ui, t.gain);
            let (gain_lo, gain_hi) = kind.gain_range();
            let mut changed = false;
            ui.vertical(|ui| {
                ui.add_enabled_ui(!self.auto_gain, |ui| {
                    ui.horizontal(|ui| {
                        // The slider takes what the number leaves; together they must not widen the panel.
                        let number = vec2(56.0, ui.spacing().interact_size.y);
                        let width = (ui.available_width() - number.x - ui.spacing().item_spacing.x - 1.0).max(60.0);
                        changed |= slider(ui, &mut self.gain_db, gain_lo..=gain_hi, 1.0, width).changed();
                        let value = egui::DragValue::new(&mut self.gain_db).range(gain_lo..=gain_hi).fixed_decimals(0).suffix(" dB");
                        changed |= ui.add_sized(number, value).changed();
                    });
                });
                if kind.supports_auto_gain() {
                    changed |= checkbox(ui, &mut self.auto_gain, t.auto_gain).changed();
                }
            });
            if changed {
                self.send(Command::Gain(self.gain()));
            }
            ui.end_row();
        });
    }

    fn frequency_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let mut retune = false;
        let lo_before = self.lo_mhz;
        grid("frequency").show(ui, |ui| {
            theme().use_fields(ui);
            label(ui, t.lnb_lo);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                retune |= ui.add(egui::DragValue::new(&mut self.lo_mhz).speed(0.01).range(0.0..=30_000.0).suffix(" MHz")).changed();
                list("lo_presets")
                    .width(12.0)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        for &(mhz, note) in LO_PRESETS {
                            let text = if mhz == 0.0 { t.lo_none.to_string() } else { format!("{mhz:.1} MHz · {note}") };
                            if ui.selectable_label(self.lo_mhz == mhz, text).clicked() {
                                self.lo_mhz = mhz;
                                retune = true;
                            }
                        }
                    })
                    .response
                    .on_hover_text(t.lo_presets_tooltip);
                // One button sets the LO to zero and brings the previous value back.
                let (text, hover) = if self.lo_mhz == 0.0 { ("↺", t.lo_restore_tooltip) } else { ("0", t.lo_zero_tooltip) };
                if ui.button(text).on_hover_text(hover).clicked() {
                    self.lo_mhz = if self.lo_mhz == 0.0 { self.saved_lo_mhz } else { 0.0 };
                    retune = true;
                }
            });
            ui.end_row();
            label(ui, t.center_rf);
            ui.add_enabled_ui(self.device_kind() != DeviceKind::File, |ui| {
                retune |= freq_tuner(ui, &mut self.center_mhz, 16.0);
            });
            ui.end_row();
            label(ui, t.intermediate_frequency);
            ui.label(RichText::new(format!("{:.3} MHz", self.if_hz() / 1e6)).font(digits(theme().body + 1.0)));
            ui.end_row();
        });
        // The same button enters the wideband view and returns from it.
        let wide = self.before_wideband.is_some();
        let wide_capable = self.device_kind().sample_rates().last().is_some_and(|&r| r >= WIDEBAND_MIN_RATE);
        let (text, hover) = match (wide, wide_capable) {
            (true, _) => (t.narrowband, t.narrowband_tooltip),
            (false, true) => (t.wideband, t.wideband_tooltip),
            (false, false) => (t.wideband, t.wideband_unavailable),
        };
        let button = egui::Button::new(text);
        let button = if wide { button.stroke(egui::Stroke::new(1.0, theme().accent)) } else { button };
        let size = vec2(ui.available_width(), 28.0);
        let response = ui.add_enabled_ui(wide || wide_capable, |ui| ui.add_sized(size, button)).inner;
        if response.on_hover_text(hover).on_disabled_hover_text(hover).clicked() {
            if wide {
                self.leave_wideband();
            } else {
                self.wideband_view();
            }
        }
        if retune {
            self.retune(self.center_mhz);
        }
        if self.lo_mhz != lo_before {
            if lo_before != 0.0 && self.lo_mhz == 0.0 {
                self.saved_lo_mhz = lo_before;
            }
            self.save_settings();
        }
    }

    fn broadcast_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        grid("broadcast").show(ui, |ui| {
            theme().use_fields(ui);
            label(ui, t.symbol_rate);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add(egui::DragValue::new(&mut self.symbol_rate_ks).speed(1.0).range(25.0..=2400.0).fixed_decimals(0).suffix(" kS/s"));
                list("symbol_rates").width(12.0).selected_text("").show_ui(ui, |ui| {
                    for r in SYMBOL_RATES {
                        ui.selectable_value(&mut self.symbol_rate_ks, r, format!("{r:.0} kS/s"));
                    }
                });
            });
            ui.end_row();
            label(ui, t.rolloff);
            list("rolloff").selected_text(format!("{:.2}", self.rolloff)).show_ui(ui, |ui| {
                for r in ROLLOFFS {
                    ui.selectable_value(&mut self.rolloff, r, format!("{r:.2}"));
                }
            });
            ui.end_row();
            label(ui, t.bandwidth);
            ui.label(RichText::new(format!("{:.0} kHz", self.occupied_khz())).font(digits(theme().body + 1.0)));
            ui.end_row();
            label(ui, t.uplink).on_hover_text(t.uplink_tooltip);
            ui.label(RichText::new(format!("{:.3} MHz", self.selected_mhz - UPLINK_OFFSET_MHZ)).font(digits(theme().body + 1.0)))
                .on_hover_text(t.uplink_tooltip);
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button(t.auto_detect).on_hover_text(t.auto_detect_tooltip).clicked() {
                self.auto_detect(self.selected_mhz);
            }
            if ui.add_enabled(self.device_kind() != DeviceKind::File, egui::Button::new(t.center)).on_hover_text(t.center_tooltip).clicked() {
                self.center_on(self.selected_mhz);
            }
        });
        let hint = match &self.detection {
            None => t.broadcast_hint.to_string(),
            Some(d) => {
                let mut text = fill(t.measured, &[&format!("{:.0}", d.measured_symbol_rate / 1e3)]);
                if let Some(r) = d.common_symbol_rate {
                    text += &format!(" ≈ {:.0}", r / 1e3);
                }
                text += &format!(" · roll-off ~{:.2} · {:.1} dB", d.rolloff, d.snr_db);
                if d.truncated {
                    text += t.near_edge;
                }
                text
            }
        };
        caption(ui, &hint);
    }

    fn recording_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        // Playing a recording and recording it again makes no sense.
        let live = self.handle.is_some() && self.device_kind() != DeviceKind::File;
        ui.horizontal(|ui| {
            let text = if self.recording.is_some() { t.stop_recording } else { t.record };
            if ui.add_enabled(live, egui::Button::new(text).min_size(vec2(ui.available_width() - 40.0, 28.0))).on_hover_text(t.record_tooltip).clicked() {
                self.toggle_recording();
            }
            if icon_button(ui, Icon::Folder, theme().text, t.open_folder).clicked() {
                open_folder(Path::new(RECORDINGS_DIR));
            }
        });
        if let Some((_, samples)) = &self.recording {
            let seconds = *samples as f64 / (self.sample_rate_ms * 1e6);
            let mb = *samples as f64 * SAMPLE_BYTES as f64 / 1e6;
            ui.horizontal(|ui| {
                dot(ui, theme().bad);
                ui.label(RichText::new(format!("{seconds:.1} s · {mb:.0} MB")).color(theme().bad));
            });
        }
        let mut play = None;
        ui.menu_button(t.play_recording, |ui| {
            if self.recordings.is_empty() {
                label(ui, t.no_recordings);
            }
            for path in self.recordings.iter().take(LISTED_RECORDINGS) {
                if ui.button(path.file_stem().unwrap_or_default().to_string_lossy()).clicked() {
                    play = Some(path.clone());
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(t.play_recording_tooltip);
        if let Some(path) = play {
            self.play_recording(ui.ctx(), &path);
        }
    }

    fn monitor_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let tooltip = fill(t.monitor_tooltip, &[&self.monitor_host, &self.monitor_ts_port, &self.monitor_telemetry_port]);
        if checkbox(ui, &mut self.monitor, t.monitor_output).on_hover_text(&tooltip).changed() {
            self.save_settings();
            if self.decoder.is_some() {
                self.start_watch(ui.ctx());
            }
        }
        caption(ui, &tooltip);
    }
}

/// Button with a box to type a receiver's address in; true when the address is to be added.
fn address_menu(ui: &mut egui::Ui, t: &Strings, address: &mut String) -> bool {
    let id = egui::Id::new("network_address");
    // A menu closes on any click unless told otherwise, also on the one into the text box.
    let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let (button, menu) = MenuButton::new(t.add_address).config(config).ui(ui, |ui| {
        ui.set_min_width(230.0);
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, theme().field_line);
        let edit = egui::TextEdit::singleline(address).id(id).hint_text(t.network_hint).desired_width(220.0);
        let response = ui.add(edit).on_hover_text(t.network_tooltip);
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let add = ui.button(t.add).clicked() || enter;
        if add {
            ui.close();
        }
        add
    });
    // Ready to type as soon as it opens.
    if button.clicked() && menu.is_some() {
        ui.memory_mut(|m| m.request_focus(id));
    }
    menu.is_some_and(|m| m.inner)
}

/// Shows a folder in the system's file manager, making it first if needed.
pub(super) fn open_folder(folder: &Path) {
    let _ = std::fs::create_dir_all(folder);
    let folder = std::path::absolute(folder).unwrap_or(folder.to_path_buf());
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(folder).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2};

    /// The address menu alone in a window, driven by mouse and keyboard.
    struct Window {
        ctx: egui::Context,
        address: String,
        added: bool,
        time: f64,
    }

    impl Window {
        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0)));
            let input = egui::RawInput { screen_rect, time: Some(self.time), events, ..Default::default() };
            let ctx = self.ctx.clone();
            let _ = ctx.run_ui(input, |ui| self.added |= address_menu(ui, Lang::En.strings(), &mut self.address));
        }

        fn click(&mut self, pos: Pos2) {
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for event in [Event::PointerMoved(pos), button(true), button(false)] {
                self.frame(vec![event]);
            }
            self.frame(Vec::new());
        }

        /// Where the text box is, if the menu is open.
        fn text_box(&self) -> Option<Rect> {
            egui::Popup::is_any_open(&self.ctx).then(|| self.ctx.read_response(egui::Id::new("network_address")).unwrap().rect)
        }
    }

    #[test]
    fn an_address_can_be_typed_into_its_menu() {
        let mut w = Window { ctx: egui::Context::default(), address: String::new(), added: false, time: 0.0 };
        w.frame(Vec::new());
        assert!(w.text_box().is_none());
        w.click(pos2(20.0, 12.0));
        // Ready to type without another click, and a click into the box leaves the menu open.
        w.frame(vec![Event::Text("192.168".into())]);
        let text_box = w.text_box().expect("the menu opens");
        w.click(text_box.center());
        assert!(w.text_box().is_some(), "a click into the text box closed the menu");
        w.frame(vec![Event::Text(".2.1".into())]);
        assert!(w.address.contains("192.168") && w.address.contains(".2.1") && !w.added);
        // Enter adds the address and closes the menu.
        w.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        w.frame(Vec::new());
        assert!(w.added && w.text_box().is_none());
        // A click elsewhere closes it without adding.
        w.added = false;
        w.click(pos2(20.0, 12.0));
        assert!(w.text_box().is_some());
        w.click(pos2(500.0, 350.0));
        assert!(w.text_box().is_none() && !w.added);
    }
}
