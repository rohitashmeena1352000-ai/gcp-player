//! Every theme colour, font size and spacing value lives here.
use eframe::egui::{self, vec2, Color32, FontId, TextStyle as T};

pub const FONT_SMALL: f32 = 13.0;
pub const FONT_BODY: f32 = 16.0;
pub const FONT_HEADING: f32 = 23.0;
pub const RADIUS: f32 = 9.0;
pub const GAP: f32 = 10.0;

/// name, background, accent, light, second accent
pub const THEMES: [(&str, u32, u32, bool, u32); 16] = [
    ("Obsidian Studio", 0x0E0E11, 0x38BDF8, false, 0x818CF8), ("Cinema Crimson", 0x0A0A0C, 0xE11D48, false, 0xFB7185),
    ("Solarized Amber", 0x141312, 0xF59E0B, false, 0xFDE047), ("Monochrome OLED", 0x000000, 0xFFFFFF, false, 0x9CA3AF),
    ("Tokyo Night", 0x1A1B26, 0x7AA2F7, false, 0xBB9AF7), ("Catppuccin Mocha", 0x1E1E2E, 0xCBA6F7, false, 0xF5C2E7),
    ("Dracula Neon", 0x282A36, 0xFF79C6, false, 0x8BE9FD), ("Nord Arctic", 0x2E3440, 0x88C0D0, false, 0x81A1C1),
    ("Gruvbox Warm", 0x1D2021, 0xFE8019, false, 0xFABD2F), ("Rose Pine Moon", 0x232136, 0xEA9A97, false, 0xC4A7E7),
    ("Neo Tokyo Cyber", 0x090B10, 0x06B6D4, false, 0xEC4899), ("Emerald Matrix", 0x0D1110, 0x10B981, false, 0xA3E635),
    ("Sunset Synthwave", 0x13091F, 0xF43F5E, false, 0xF59E0B), ("Blueprint Slate", 0x0F172A, 0x38BDF8, false, 0x818CF8),
    ("Frost Studio", 0xF4F4F6, 0x2563EB, true, 0x06B6D4), ("Sakura Daylight", 0xFAF7F8, 0xDB2777, true, 0xF472B6),
];

pub fn color(c: u32) -> Color32 { Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8) }
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| egui::lerp(x as f32..=y as f32, t) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Applies a blend of two themes; `t` runs from 0 (`from`) to 1 (`to`) for the crossfade.
pub fn apply(ctx: &egui::Context, from: usize, to: usize, t: f32) {
    let (a, b) = (THEMES[from], THEMES[to]);
    let (bg, accent, light) = (mix(color(a.1), color(b.1), t), mix(color(a.2), color(b.2), t), b.3);
    let ink = if light { Color32::BLACK } else { Color32::WHITE };
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    // Panels and lines carry the theme's own tint, not plain grey.
    let panel = mix(mix(bg, Color32::WHITE, if light { 0.7 } else { 0.025 }), accent, if light { 0.05 } else { 0.08 });
    (v.panel_fill, v.window_fill, v.extreme_bg_color) = (panel, panel, mix(bg, accent, 0.035));
    v.widgets.noninteractive.bg_stroke.color = mix(panel, accent, 0.35);
    v.faint_bg_color = mix(panel, ink, 0.05);
    v.hyperlink_color = accent;
    v.selection.bg_fill = mix(panel, accent, 0.45);
    v.selection.stroke.color = ink;
    let fills = [(&mut v.widgets.inactive, mix(mix(panel, ink, 0.06), accent, 0.12)), (&mut v.widgets.hovered, mix(panel, accent, 0.3)),
        (&mut v.widgets.active, mix(panel, accent, 0.55)), (&mut v.widgets.open, mix(panel, accent, 0.3))];
    for (w, fill) in fills {
        (w.bg_fill, w.weak_bg_fill, w.corner_radius) = (fill, fill, RADIUS.into());
        w.bg_stroke.color = accent;
    }
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.text_styles = [(T::Small, FONT_SMALL), (T::Body, FONT_BODY), (T::Button, FONT_BODY), (T::Heading, FONT_HEADING)]
            .map(|(k, n)| (k, FontId::proportional(n))).into();
        s.text_styles.insert(T::Monospace, FontId::monospace(FONT_SMALL));
        s.spacing.item_spacing = vec2(GAP, GAP - 1.0);
        s.spacing.button_padding = vec2(GAP, 6.0);
    });
}
