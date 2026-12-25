//! Colors and fonts.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    Vec2, Visuals,
};

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub background: Color32,
    pub panel: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub faint_line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub warning: Color32,
}

const LIGHT: Palette = Palette {
    dark: false,
    background: Color32::from_rgb(0xff, 0xff, 0xff),
    panel: Color32::from_rgb(0xf6, 0xf6, 0xf8),
    hover: Color32::from_rgb(0xec, 0xed, 0xf0),
    line: Color32::from_rgb(0xe4, 0xe5, 0xe9),
    faint_line: Color32::from_rgb(0xf0, 0xf1, 0xf3),
    text: Color32::from_rgb(0x1b, 0x1d, 0x22),
    muted: Color32::from_rgb(0x63, 0x68, 0x70),
    faint: Color32::from_rgb(0x9a, 0x9f, 0xa8),
    accent: Color32::from_rgb(0xd9, 0x3b, 0x2b),
    on_accent: Color32::WHITE,
    warning: Color32::from_rgb(0xa8, 0x5a, 0x00),
};

const DARK: Palette = Palette {
    dark: true,
    background: Color32::from_rgb(0x17, 0x18, 0x1c),
    panel: Color32::from_rgb(0x1f, 0x21, 0x26),
    hover: Color32::from_rgb(0x2a, 0x2d, 0x33),
    line: Color32::from_rgb(0x2e, 0x31, 0x38),
    faint_line: Color32::from_rgb(0x23, 0x25, 0x2b),
    text: Color32::from_rgb(0xec, 0xed, 0xf0),
    muted: Color32::from_rgb(0x9d, 0xa2, 0xac),
    faint: Color32::from_rgb(0x6b, 0x70, 0x7b),
    accent: Color32::from_rgb(0xff, 0x7a, 0x6e),
    on_accent: Color32::from_rgb(0x1b, 0x1d, 0x22),
    warning: Color32::from_rgb(0xf0, 0xb1, 0x5a),
};

/// One per calendar. The sixth belongs to the calendar on this computer.
const CALENDARS: [Color32; 8] = [
    Color32::from_rgb(0x3b, 0x7d, 0xed),
    Color32::from_rgb(0x2b, 0xa3, 0x6b),
    Color32::from_rgb(0x8a, 0x63, 0xe8),
    Color32::from_rgb(0xd9, 0x8a, 0x1c),
    Color32::from_rgb(0xd9, 0x50, 0x8f),
    Color32::from_rgb(0x64, 0x74, 0x8b),
    Color32::from_rgb(0x1c, 0x9c, 0xa8),
    Color32::from_rgb(0xb4, 0x57, 0x3a),
];

pub const CALENDAR_COLORS: usize = CALENDARS.len();

/// The calendar color closest to one from Google. Theirs are paler, so what counts is
/// the hue.
pub fn closest(rgb: [u8; 3]) -> usize {
    let hue = |rgb: [u8; 3]| {
        let (low, high) = (rgb[0].min(rgb[1]).min(rgb[2]), rgb[0].max(rgb[1]).max(rgb[2]));
        let range = f32::from(high - low).max(1.0);
        (rgb.map(|part| f32::from(part - low) / range), high - low < 24)
    };
    let (wanted, gray) = hue(rgb);
    if gray {
        return crate::store::LOCAL_COLOR;
    }
    let distance = |color: Color32| -> f32 {
        let (known, _) = hue([color.r(), color.g(), color.b()]);
        wanted.iter().zip(known).map(|(a, b)| (a - b).powi(2)).sum()
    };
    (0..CALENDARS.len())
        .filter(|i| *i != crate::store::LOCAL_COLOR)
        .min_by(|a, b| distance(CALENDARS[*a]).total_cmp(&distance(CALENDARS[*b])))
        .unwrap_or(0)
}

impl Palette {
    pub fn of(ctx: &egui::Context) -> Palette {
        match ctx.theme() {
            egui::Theme::Dark => DARK,
            egui::Theme::Light => LIGHT,
        }
    }

    pub fn calendar(&self, index: usize) -> Color32 {
        CALENDARS[index % CALENDARS.len()]
    }

    /// Background and text of an event.
    pub fn event(&self, index: usize) -> (Color32, Color32) {
        let color = self.calendar(index);
        if self.dark {
            (mix(self.background, color, 0.30), mix(color, Color32::WHITE, 0.68))
        } else {
            (mix(self.background, color, 0.14), mix(color, Color32::BLACK, 0.48))
        }
    }
}

pub fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let part = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Color32::from_rgb(part(from.r(), to.r()), part(from.g(), to.g()), part(from.b(), to.b()))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let files: [(&str, FontFamily, &'static [u8]); 3] = [
        ("inter", FontFamily::Proportional, include_bytes!("../../assets/Inter-Regular.ttf")),
        (
            "inter-medium",
            FontFamily::Name("medium".into()),
            include_bytes!("../../assets/Inter-Medium.ttf"),
        ),
        (
            "inter-semibold",
            FontFamily::Name("semibold".into()),
            include_bytes!("../../assets/Inter-SemiBold.ttf"),
        ),
    ];
    for (name, family, bytes) in files {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let mut list = vec![name.to_string()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);

    for (theme, palette) in [(egui::Theme::Light, LIGHT), (egui::Theme::Dark, DARK)] {
        ctx.style_mut_of(theme, |style| {
            let mut visuals = if palette.dark { Visuals::dark() } else { Visuals::light() };
            visuals.panel_fill = palette.background;
            visuals.window_fill = palette.background;
            visuals.extreme_bg_color = palette.background;
            visuals.window_stroke = Stroke::new(1.0, palette.line);
            visuals.window_corner_radius = CornerRadius::same(12);
            visuals.menu_corner_radius = CornerRadius::same(10);
            visuals.selection.bg_fill = mix(palette.background, palette.accent, 0.3);
            visuals.selection.stroke = Stroke::new(1.0, palette.accent);
            visuals.hyperlink_color = palette.accent;
            visuals.override_text_color = Some(palette.text);
            for (widget, fill) in [
                (&mut visuals.widgets.noninteractive, palette.background),
                (&mut visuals.widgets.inactive, palette.panel),
                (&mut visuals.widgets.hovered, palette.hover),
                (&mut visuals.widgets.active, palette.line),
                (&mut visuals.widgets.open, palette.hover),
            ] {
                widget.bg_fill = fill;
                widget.weak_bg_fill = fill;
                widget.bg_stroke = Stroke::new(1.0, palette.line);
                widget.fg_stroke = Stroke::new(1.0, palette.text);
                widget.corner_radius = CornerRadius::same(7);
                widget.expansion = 0.0;
            }
            style.visuals = visuals;
            style.spacing.item_spacing = Vec2::new(8.0, 8.0);
            style.spacing.button_padding = Vec2::new(11.0, 6.0);
            style.spacing.interact_size.y = 30.0;
            style.spacing.window_margin = Margin::same(14);
            for (kind, font) in [
                (egui::TextStyle::Body, regular(13.5)),
                (egui::TextStyle::Button, medium(13.0)),
                (egui::TextStyle::Small, regular(12.0)),
                (egui::TextStyle::Heading, semibold(18.0)),
            ] {
                style.text_styles.insert(kind, font);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::closest;

    #[test]
    fn google_colors_find_their_match() {
        // Peacock, blueberry, basil, grape, tangerine, flamingo, graphite.
        let colors = [
            ([0x03, 0x9b, 0xe5], 6),
            ([0x3f, 0x51, 0xb5], 0),
            ([0x0b, 0x80, 0x43], 1),
            ([0x9a, 0x9c, 0xff], 2),
            ([0xff, 0xad, 0x46], 3),
            ([0xd8, 0x1b, 0x60], 4),
            ([0x61, 0x61, 0x61], 5),
            ([0x4d, 0xd0, 0xe1], 6),
            ([0xf4, 0x51, 0x1e], 7),
        ];
        for (rgb, index) in colors {
            assert_eq!(closest(rgb), index, "{rgb:x?}");
        }
    }
}
