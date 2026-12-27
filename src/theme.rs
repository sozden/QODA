//! The designs of the QODA windows: colours, typefaces and how sections and controls are drawn.
//! They differ only in looks; every control is in the same place in all of them.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, SystemTheme, TextStyle, ViewportCommand, Visuals, vec2,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Design {
    /// Neutral dark grey without boxes, amber traces.
    #[default]
    Graphite,
    /// Solid blocks on charcoal, orange accent.
    Studio,
    /// White cards on pale grey, blue accent.
    Light,
}

impl Design {
    pub const ALL: [Design; 3] = [Design::Graphite, Design::Studio, Design::Light];

    /// Code used in the settings files.
    pub fn code(self) -> &'static str {
        match self {
            Design::Graphite => "graphite",
            Design::Studio => "studio",
            Design::Light => "light",
        }
    }

    pub fn from_code(code: &str) -> Option<Design> {
        Design::ALL.into_iter().find(|d| d.code() == code)
    }

    pub fn theme(self) -> &'static Theme {
        &THEMES[self as usize]
    }
}

/// How the sections of a panel are set apart.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sections {
    /// A thin line between them.
    Rules,
    /// Each on a box of its own.
    Boxes,
}

pub struct Theme {
    pub dark: bool,
    pub sections: Sections,
    /// Behind the video and the spectrum.
    pub bg: Color32,
    /// Side panels.
    pub side: Color32,
    /// Header, status bar, media bar and signal strip.
    pub bar: Color32,
    /// Boxes around sections and their outline.
    pub card: Color32,
    pub card_line: Color32,
    /// Lines between panels and sections.
    pub line: Color32,
    /// Menus and tooltips.
    pub popup: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Things that can be typed into or chosen from a list.
    pub field: Color32,
    pub field_line: Color32,
    pub button: Color32,
    pub button_hover: Color32,
    /// The empty part of sliders and meters.
    pub track: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// The main button and the selected signal.
    pub primary: Color32,
    pub on_primary: Color32,
    pub on_primary_muted: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    /// Text on good, warn and bad.
    pub on_state: Color32,
    /// Name of the station being watched.
    pub station: Color32,
    pub brand: Color32,
    /// Background, grid and line of the spectrum and the other plots.
    pub plot: Color32,
    pub grid: Color32,
    pub trace: Color32,
    /// Selected band while nothing is locked.
    pub band: Color32,
    /// Corner radius of boxes and of controls.
    pub radius: u8,
    pub control_radius: u8,
    /// Text sizes (points).
    pub body: f32,
    pub small: f32,
    /// Waterfall colours from the weakest to the strongest level.
    pub waterfall: &'static [[u8; 3]],
    fonts: [Font; 3],
}

/// Name and file of a typeface.
type Font = (&'static str, &'static [u8]);

macro_rules! font {
    ($file:literal) => {
        ($file, include_bytes!(concat!("../assets/fonts/", $file)) as &[u8])
    };
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static THEMES: [Theme; 3] = [
    Theme {
        dark: true,
        sections: Sections::Rules,
        bg: rgb(0x131415),
        side: rgb(0x1b1c1e),
        bar: rgb(0x1b1c1e),
        card: Color32::TRANSPARENT,
        card_line: Color32::TRANSPARENT,
        line: rgb(0x2c2e30),
        popup: rgb(0x242628),
        text: rgb(0xeae8e3),
        muted: rgb(0x9a9a95),
        field: rgb(0x121314),
        field_line: rgb(0x3a3c3f),
        button: rgb(0x2c2e31),
        button_hover: rgb(0x3b3e42),
        track: rgb(0x3a3c3f),
        accent: rgb(0xf3c63f),
        on_accent: rgb(0x131415),
        primary: rgb(0xeae8e3),
        on_primary: rgb(0x131415),
        on_primary_muted: rgb(0x4c4d4e),
        good: rgb(0x86d46f),
        warn: rgb(0xf5a04a),
        bad: rgb(0xf27664),
        on_state: rgb(0x131415),
        station: rgb(0xffffff),
        brand: rgb(0xf3c63f),
        plot: rgb(0x0d0e0f),
        grid: rgb(0x2a2c2e),
        trace: rgb(0xf3c63f),
        band: rgb(0xeae8e3),
        radius: 2,
        control_radius: 2,
        body: 13.5,
        small: 12.0,
        waterfall: &[[8, 9, 14], [28, 28, 62], [70, 38, 110], [150, 46, 96], [222, 92, 52], [250, 176, 60], [255, 240, 180]],
        fonts: [font!("IBMPlexSans-Regular.ttf"), font!("IBMPlexSans-SemiBold.ttf"), font!("IBMPlexSans-Medium.ttf")],
    },
    Theme {
        dark: true,
        sections: Sections::Boxes,
        bg: rgb(0x161617),
        side: rgb(0x161617),
        bar: rgb(0x262628),
        card: rgb(0x262628),
        card_line: Color32::TRANSPARENT,
        line: rgb(0x161617),
        popup: rgb(0x303033),
        text: rgb(0xf3f2f0),
        muted: rgb(0xa3a2a0),
        field: rgb(0x18181a),
        field_line: rgb(0x18181a),
        button: rgb(0x3b3b3e),
        button_hover: rgb(0x4b4b4f),
        track: rgb(0x48484b),
        accent: rgb(0xff9d3c),
        on_accent: rgb(0x1a1a1b),
        primary: rgb(0xff9d3c),
        on_primary: rgb(0x1a1a1b),
        on_primary_muted: rgb(0x4a2d10),
        good: rgb(0x8bd67a),
        warn: rgb(0xffd05a),
        bad: rgb(0xf27664),
        on_state: rgb(0x1a1a1b),
        station: rgb(0xff9d3c),
        brand: rgb(0xff9d3c),
        plot: rgb(0x0f0f10),
        grid: rgb(0x2a2a2c),
        trace: rgb(0xe4e2de),
        band: rgb(0xff9d3c),
        radius: 5,
        control_radius: 4,
        body: 14.0,
        small: 12.5,
        waterfall: &[[10, 10, 11], [34, 38, 44], [66, 78, 90], [120, 132, 140], [214, 158, 92], [255, 205, 140]],
        fonts: [font!("Barlow-Regular.ttf"), font!("Barlow-SemiBold.ttf"), font!("BarlowSemiCondensed-Medium.ttf")],
    },
    Theme {
        dark: false,
        sections: Sections::Boxes,
        bg: rgb(0xeceeed),
        side: rgb(0xeceeed),
        bar: rgb(0xffffff),
        card: rgb(0xffffff),
        card_line: rgb(0xd6d9d8),
        line: rgb(0xd6d9d8),
        popup: rgb(0xffffff),
        text: rgb(0x17191c),
        muted: rgb(0x5c6166),
        field: rgb(0xffffff),
        field_line: rgb(0xa9aeb1),
        button: rgb(0xe5e8e8),
        button_hover: rgb(0xd5dada),
        track: rgb(0xcfd4d5),
        accent: rgb(0x0b5fae),
        on_accent: rgb(0xffffff),
        primary: rgb(0x0b5fae),
        on_primary: rgb(0xffffff),
        on_primary_muted: rgb(0xd9e8f6),
        good: rgb(0x1d7a3e),
        warn: rgb(0x9a5b00),
        bad: rgb(0xb8322a),
        on_state: rgb(0xffffff),
        station: rgb(0x0b5fae),
        brand: rgb(0x8a5a00),
        plot: rgb(0xffffff),
        grid: rgb(0xdde1e0),
        trace: rgb(0x0b5fae),
        band: rgb(0x9a5b00),
        radius: 6,
        control_radius: 5,
        body: 14.5,
        small: 13.0,
        waterfall: &[[6, 14, 34], [12, 40, 84], [18, 86, 140], [48, 146, 170], [140, 200, 150], [250, 236, 130]],
        fonts: [font!("SourceSans3-Regular.ttf"), font!("SourceSans3-Semibold.ttf"), font!("SourceSans3-Medium.ttf")],
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The design in use.
pub fn theme() -> &'static Theme {
    &THEMES[CURRENT.load(Ordering::Relaxed)]
}

/// Heavier face for names, titles and buttons.
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

/// Face for frequencies and other readouts.
pub fn digits(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("digits".into()))
}

/// Puts a design into use, from the next frame on.
pub fn apply(ctx: &egui::Context, design: Design) {
    CURRENT.store(design as usize, Ordering::Relaxed);
    let t = theme();
    ctx.set_fonts(t.font_definitions());
    ctx.all_styles_mut(|style| {
        style.visuals = t.visuals();
        style.spacing.item_spacing = vec2(8.0, 5.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.icon_width = 15.0;
        style.spacing.icon_spacing = 7.0;
        for text in [TextStyle::Body, TextStyle::Button] {
            style.text_styles.insert(text, FontId::proportional(t.body));
        }
        style.text_styles.insert(TextStyle::Small, FontId::proportional(t.small));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
    });
    // The title bar of the window follows.
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(if t.dark { SystemTheme::Dark } else { SystemTheme::Light }));
}

impl Theme {
    fn font_definitions(&self) -> FontDefinitions {
        let mut fonts = FontDefinitions::default();
        // egui's own typefaces follow for the characters these lack.
        let fallback = fonts.families[&FontFamily::Proportional].clone();
        let families = [FontFamily::Proportional, FontFamily::Name("strong".into()), FontFamily::Name("digits".into())];
        for (family, (name, data)) in families.into_iter().zip(self.fonts) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
            fonts.families.insert(family, std::iter::once(name.to_string()).chain(fallback.iter().cloned()).collect());
        }
        fonts
    }

    fn visuals(&self) -> Visuals {
        let mut v = if self.dark { Visuals::dark() } else { Visuals::light() };
        v.panel_fill = self.bg;
        v.window_fill = self.popup;
        v.extreme_bg_color = self.field;
        v.faint_bg_color = self.card;
        v.window_corner_radius = CornerRadius::same(self.radius.max(4));
        v.menu_corner_radius = CornerRadius::same(self.radius.max(4));
        v.window_stroke = Stroke::new(1.0, if self.dark { self.field_line.lerp_to_gamma(self.text, 0.15) } else { self.field_line });
        v.selection.bg_fill = self.accent.gamma_multiply(0.28);
        v.selection.stroke = Stroke::new(1.0, self.text);
        v.hyperlink_color = self.accent;
        v.warn_fg_color = self.warn;
        v.error_fg_color = self.bad;
        v.slider_trailing_fill = true;
        let radius = CornerRadius::same(self.control_radius);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.line);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.noninteractive.corner_radius = radius;
        for (w, fill) in [
            (&mut v.widgets.inactive, self.button),
            (&mut v.widgets.hovered, self.button_hover),
            (&mut v.widgets.active, self.button_hover),
            (&mut v.widgets.open, self.button_hover),
        ] {
            w.weak_bg_fill = fill;
            w.bg_fill = self.track;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.0, self.text);
            w.corner_radius = radius;
            w.expansion = 0.0;
        }
        v
    }

    /// Makes the lists and numbers that follow in `ui` look like fields instead of buttons.
    pub fn use_fields(&self, ui: &mut egui::Ui) {
        let w = &mut ui.visuals_mut().widgets;
        for (state, line) in [
            (&mut w.inactive, self.field_line),
            (&mut w.hovered, self.muted),
            (&mut w.active, self.accent),
            (&mut w.open, self.accent),
        ] {
            state.weak_bg_fill = self.field;
            state.bg_stroke = Stroke::new(1.0, line);
        }
    }

    /// The waterfall's colour for each of 256 levels.
    pub fn waterfall_colors(&self) -> [Color32; 256] {
        std::array::from_fn(|i| {
            let at = i as f32 / 255.0 * (self.waterfall.len() - 1) as f32;
            let low = (at as usize).min(self.waterfall.len() - 2);
            let share = at - low as f32;
            let mix = |j: usize| {
                let (a, b) = (self.waterfall[low][j] as f32, self.waterfall[low + 1][j] as f32);
                (a + (b - a) * share).round() as u8
            };
            Color32::from_rgb(mix(0), mix(1), mix(2))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |c: Color32| {
            let part = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn codes_are_read_back() {
        for d in Design::ALL {
            assert_eq!(Design::from_code(d.code()), Some(d));
        }
        assert_eq!(Design::from_code("neon"), None);
    }

    #[test]
    fn text_is_readable_in_every_design() {
        for d in Design::ALL {
            let t = d.theme();
            let behind = if t.card == Color32::TRANSPARENT { t.side } else { t.card };
            let pairs = [
                ("text", t.text, behind),
                ("muted", t.muted, behind),
                ("muted on bg", t.muted, t.bg),
                ("muted on plot", t.muted, t.plot),
                ("good", t.good, behind),
                ("warn", t.warn, behind),
                ("bad", t.bad, behind),
                ("station", t.station, behind),
                ("brand", t.brand, t.bar),
                ("button", t.text, t.button),
                ("field", t.text, t.field),
                ("primary", t.on_primary, t.primary),
                ("primary, small", t.on_primary_muted, t.primary),
                ("accent", t.on_accent, t.accent),
                ("good tag", t.on_state, t.good),
                ("bad tag", t.on_state, t.bad),
            ];
            for (what, a, b) in pairs {
                assert!(contrast(a, b) >= 4.5, "{d:?} {what}: {:.2}", contrast(a, b));
            }
        }
    }

    #[test]
    fn the_typefaces_have_turkish_letters_and_even_digits() {
        for d in Design::ALL {
            let ctx = egui::Context::default();
            apply(&ctx, d);
            let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
            ctx.fonts_mut(|f| {
                for font in [FontId::proportional(14.0), strong(14.0), digits(14.0)] {
                    let texts = include_str!("i18n.rs").chars().chain("ĞğİıŞşÇçÖöÜü·—≈▶■".chars());
                    // For the triangle egui answers no although it draws it: it is in the face of the replacement character.
                    let missing: String = texts.filter(|c| !c.is_ascii() && *c != '▶' && !f.has_glyph(&font, *c)).collect();
                    assert!(missing.is_empty(), "{d:?} {font:?} lacks {missing}");
                }
                // A frequency must not jump about while it is tuned.
                let font = digits(20.0);
                let width = f.glyph_width(&font, '0');
                assert!(('1'..='9').all(|c| (f.glyph_width(&font, c) - width).abs() < 0.01), "{d:?}");
            });
        }
    }

    #[test]
    fn the_waterfall_runs_from_the_first_colour_to_the_last() {
        for d in Design::ALL {
            let (t, colors) = (d.theme(), d.theme().waterfall_colors());
            let of = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
            assert_eq!(colors[0], of(t.waterfall[0]));
            assert_eq!(colors[255], of(*t.waterfall.last().unwrap()));
        }
    }
}
