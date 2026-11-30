//! Dark theme palette and small reusable widgets.

use eframe::egui::{self, Color32, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle, Ui, Vec2};
use egui::RichText;

/// App logo rendered from assets/logo.svg by build.rs.
pub const LOGO_PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/logo.png"));

/// Decode the logo into RGBA pixels: ([w, h], rgba).
pub fn logo_rgba() -> Option<([u32; 2], Vec<u8>)> {
    let img = image::load_from_memory(LOGO_PNG).ok()?.to_rgba8();
    Some(([img.width(), img.height()], img.into_raw()))
}

pub const BG: Color32 = Color32::from_rgb(0x10, 0x12, 0x17);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x0b, 0x0d, 0x11);
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x1a, 0x21);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x1f, 0x23, 0x2c);
pub const INPUT: Color32 = Color32::from_rgb(0x0c, 0x0e, 0x12);
pub const BORDER: Color32 = Color32::from_rgb(0x27, 0x2c, 0x37);
pub const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xee);
pub const MUTED: Color32 = Color32::from_rgb(0x8b, 0x92, 0xa5);
pub const ACCENT: Color32 = Color32::from_rgb(0x8b, 0x5c, 0xf6);
pub const ACCENT_HI: Color32 = Color32::from_rgb(0xa7, 0x8b, 0xfa);
pub const SUCCESS: Color32 = Color32::from_rgb(0x34, 0xd3, 0x99);
pub const WARN: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);
pub const DANGER: Color32 = Color32::from_rgb(0xf8, 0x71, 0x71);

pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = INPUT;
    v.faint_bg_color = CARD_HOVER;
    v.code_bg_color = INPUT;
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_rounding = Rounding::same(10.0);
    v.menu_rounding = Rounding::same(8.0);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = ACCENT_HI;

    let r = Rounding::same(7.0);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.noninteractive.rounding = r;

    w.inactive.bg_fill = Color32::from_rgb(0x24, 0x29, 0x35);
    w.inactive.weak_bg_fill = Color32::from_rgb(0x1f, 0x23, 0x2c);
    w.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    w.inactive.rounding = r;

    w.hovered.bg_fill = Color32::from_rgb(0x2d, 0x33, 0x42);
    w.hovered.weak_bg_fill = Color32::from_rgb(0x2a, 0x2f, 0x3c);
    w.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.7));
    w.hovered.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    w.hovered.rounding = r;

    w.active.bg_fill = Color32::from_rgb(0x35, 0x2a, 0x5c);
    w.active.weak_bg_fill = Color32::from_rgb(0x35, 0x2a, 0x5c);
    w.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    w.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    w.active.rounding = r;

    w.open.bg_fill = Color32::from_rgb(0x24, 0x29, 0x35);
    w.open.weak_bg_fill = Color32::from_rgb(0x24, 0x29, 0x35);
    w.open.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    w.open.rounding = r;

    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.text_styles.insert(TextStyle::Heading, FontId::new(24.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

/// Rounded, bordered card that fills the available width.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::none()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(12.0)
        .inner_margin(Margin::same(18.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(26.0).strong().color(Color32::WHITE));
    ui.label(RichText::new(subtitle).color(MUTED));
    ui.add_space(14.0);
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(11.5).strong().color(MUTED));
    ui.add_space(2.0);
}

pub fn pill(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::none()
        .fill(color.gamma_multiply(0.15))
        .rounding(20.0)
        .inner_margin(Margin::symmetric(9.0, 3.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).size(15.0).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .rounding(8.0)
        .min_size(Vec2::new(170.0, 40.0))
}
