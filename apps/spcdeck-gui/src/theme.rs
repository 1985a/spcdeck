//! Colours and egui style for the dark "sound module" look.

use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const BG: Color32 = Color32::from_rgb(12, 16, 25);
pub const PANEL: Color32 = Color32::from_rgb(18, 24, 36);
pub const CARD: Color32 = Color32::from_rgb(23, 30, 43);
pub const LINE: Color32 = Color32::from_rgb(44, 54, 73);
pub const TEXT: Color32 = Color32::from_rgb(230, 231, 236);
pub const MUTED: Color32 = Color32::from_rgb(154, 159, 176);
pub const ACCENT: Color32 = Color32::from_rgb(96, 165, 250);
pub const ACCENT_BG: Color32 = Color32::from_rgb(31, 55, 85);
pub const YELLOW: Color32 = Color32::from_rgb(255, 210, 61);
pub const RED: Color32 = Color32::from_rgb(255, 93, 93);
#[allow(dead_code)]
pub const GREEN: Color32 = Color32::from_rgb(61, 220, 132);
pub const KEY_WHITE: Color32 = Color32::from_rgb(236, 238, 242);
pub const KEY_BLACK: Color32 = Color32::from_rgb(28, 29, 35);

pub const CHANNELS: [Color32; 8] = [
    Color32::from_rgb(255, 93, 93),
    Color32::from_rgb(255, 165, 61),
    Color32::from_rgb(181, 229, 59),
    Color32::from_rgb(61, 220, 132),
    Color32::from_rgb(51, 209, 240),
    Color32::from_rgb(96, 165, 250),
    Color32::from_rgb(155, 123, 255),
    Color32::from_rgb(255, 106, 213),
];

pub fn dim(c: Color32, f: f32) -> Color32 {
    Color32::from_rgb((c.r() as f32 * f) as u8, (c.g() as f32 * f) as u8, (c.b() as f32 * f) as u8)
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("fa".into(), egui::FontData::from_static(include_bytes!("../assets/fa-solid-900.ttf")).into());
    // ♭ ♮ ♯ (a DejaVu Sans subset): egui's fonts lack them, so note names
    // like "D♯ mayor" showed an empty box.
    fonts.font_data.insert("music".into(), egui::FontData::from_static(include_bytes!("../assets/music-signs.ttf")).into());
    for family in fonts.families.values_mut() {
        family.push("fa".into());
        family.push("music".into());
    }
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(12, 13, 17);
    v.faint_bg_color = CARD;
    v.selection.bg_fill = ACCENT_BG;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = Color32::from_rgb(28, 30, 38);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(28, 30, 38);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(44, 47, 58));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(36, 39, 49);
    v.widgets.hovered.bg_fill = Color32::from_rgb(36, 39, 49);
    v.widgets.active.weak_bg_fill = ACCENT_BG;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(7);
    }
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
    });
}
