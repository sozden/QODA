//! Top bar: the selected broadcast and the two main buttons.

use eframe::egui::{self, Color32, RichText, vec2};

use super::QodaApp;
use crate::i18n::Lang;
use qoda::ui::{Design, apply_design, caption, digits, freq_tuner, list, strong, theme};

impl QodaApp {
    pub(super) fn header(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.logo_tex).fit_to_exact_size(vec2(42.0, 42.0)));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("QODA").font(strong(22.0)).color(theme().text));
                caption(ui, t.app_subtitle);
            });
            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                caption(ui, t.card_broadcast).on_hover_text(t.tuner_tooltip);
                if freq_tuner(ui, &mut self.selected_mhz, 25.0) {
                    self.selection_changed();
                }
            });
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                caption(ui, t.symbol_rate);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(RichText::new(format!("{:.0}", self.symbol_rate_ks)).font(digits(25.0)).color(theme().text));
                    ui.label(RichText::new(" kS/s").size(theme().body).color(theme().muted));
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.main_buttons(ui);
                ui.add_space(8.0);
                theme().use_fields(ui);
                let before = (self.lang, self.design);
                list("language")
                    .width(84.0)
                    .selected_text(self.lang.native_name())
                    .show_ui(ui, |ui| {
                        for l in Lang::ALL {
                            ui.selectable_value(&mut self.lang, l, l.native_name());
                        }
                    })
                    .response
                    .on_hover_text(t.language);
                list("design")
                    .width(96.0)
                    .selected_text(self.design_name(self.design))
                    .show_ui(ui, |ui| {
                        for d in Design::ALL {
                            let name = self.design_name(d);
                            ui.selectable_value(&mut self.design, d, name);
                        }
                    })
                    .response
                    .on_hover_text(t.design);
                if self.design != before.1 {
                    apply_design(ui.ctx(), self.design);
                    self.recolor_waterfall();
                }
                if (self.lang, self.design) != before {
                    self.save_settings();
                }
            });
        });
    }

    fn main_buttons(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let running = self.handle.is_some();
        let watching = self.decoder.is_some() || self.mosaic.on;
        let button = |label: &str, text: Color32, fill: Color32| {
            egui::Button::new(RichText::new(label).font(strong(14.0)).color(text)).fill(fill).min_size(vec2(136.0, 36.0))
        };
        // One coloured button at a time: the one needed next.
        let main = |label| button(label, theme().on_primary, theme().primary);
        let other = |label| button(label, theme().text, theme().button);
        let watch = if watching { t.stop_watching } else { t.watch };
        let watch = if running { main(watch) } else { other(watch) };
        if ui.add_enabled(running, watch).on_hover_text(t.watch_tooltip).clicked() {
            if watching {
                self.end_watch();
            } else {
                self.watch(ui.ctx());
            }
        }
        let power = if running { other(t.stop_receiver) } else { main(t.start_receiver) };
        if ui.add_enabled(running || !self.devices.is_empty(), power).clicked() {
            if running {
                self.stop();
            } else {
                self.start(ui.ctx());
            }
        }
    }
}
