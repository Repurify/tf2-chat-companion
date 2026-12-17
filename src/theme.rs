//! Dark, compact theme for the TF2 Chat Translator companion app.
//!
//! Palette: deep charcoal panels, warm TF2 amber accent, steel-blue secondary, colour-coded
//! deltas for language badges. Fonts are the Windows system fonts (Segoe UI, Consolas and the
//! CJK families) loaded at runtime so Cyrillic, Japanese, Korean and Chinese chat render
//! properly without bundling multi-megabyte font files.

#![allow(dead_code)]

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(0x10, 0x12, 0x16);
pub const PANEL: Color32 = Color32::from_rgb(0x18, 0x1A, 0x1F);
pub const PANEL_HI: Color32 = Color32::from_rgb(0x1E, 0x21, 0x27);
pub const CARD: Color32 = Color32::from_rgb(0x1B, 0x1E, 0x24);
pub const BORDER: Color32 = Color32::from_rgb(0x2D, 0x30, 0x38);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x3A, 0x3E, 0x48);
pub const TEXT: Color32 = Color32::from_rgb(0xD8, 0xDC, 0xE2);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8A, 0x90, 0x99);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x5E, 0x64, 0x6E);
pub const ACCENT: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x3D);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xF5, 0xB6, 0x55);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x5A, 0x43, 0x1D);
pub const BLUE: Color32 = Color32::from_rgb(0x5A, 0x9C, 0xD6);
pub const OK: Color32 = Color32::from_rgb(0x4C, 0xC4, 0x7A);
pub const WARN: Color32 = Color32::from_rgb(0xE0, 0xA2, 0x4A);
pub const ERR: Color32 = Color32::from_rgb(0xE3, 0x5B, 0x5B);
pub const MONO: Color32 = Color32::from_rgb(0x9C, 0xC4, 0xD9);
pub const TEAM_RED: Color32 = Color32::from_rgb(0xE0, 0x6C, 0x5A);
pub const TEAM_BLUE: Color32 = Color32::from_rgb(0x6C, 0x9C, 0xE0);
pub const TEAM_GREEN: Color32 = Color32::from_rgb(0x62, 0xC3, 0x7E);

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut style = (*ctx.style()).clone();
    style.visuals = visuals();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.text_styles = [
        (TextStyle::Heading, FontId::new(17.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
    ]
    .into();
    ctx.set_style(style);
}

fn load_font(path: &str, index: u32) -> Option<Arc<FontData>> {
    let bytes = std::fs::read(path).ok()?;
    let mut data = FontData::from_owned(bytes);
    data.index = index;
    Some(Arc::new(data))
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut proportional_extra: Vec<String> = Vec::new();
    let mut mono_extra: Vec<String> = Vec::new();

    let push_font = |fonts: &mut FontDefinitions, name: &str, path: &str, index: u32| -> bool {
        if let Some(data) = load_font(path, index) {
            fonts.font_data.insert(name.to_string(), data);
            true
        } else {
            false
        }
    };

    // UI + Cyrillic / Greek / Arabic / Hebrew coverage
    if push_font(&mut fonts, "SegoeUI", "C:/Windows/Fonts/segoeui.ttf", 0) {
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "SegoeUI".to_string());
    }
    if push_font(&mut fonts, "SegoeUI-Semibold", "C:/Windows/Fonts/seguisb.ttf", 0) {
        proportional_extra.push("SegoeUI-Semibold".to_string());
    }
    // Monospace (Morse page, segments, logs)
    if push_font(&mut fonts, "Consolas", "C:/Windows/Fonts/consola.ttf", 0) {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "Consolas".to_string());
    }
    // CJK fallbacks: Microsoft YaHei (zh), MS Gothic (ja), Malgun Gothic (ko)
    if push_font(&mut fonts, "YaHei", "C:/Windows/Fonts/msyh.ttc", 0) {
        proportional_extra.push("YaHei".to_string());
        mono_extra.push("YaHei".to_string());
    }
    if push_font(&mut fonts, "Gothic", "C:/Windows/Fonts/msgothic.ttc", 0) {
        proportional_extra.push("Gothic".to_string());
        mono_extra.push("Gothic".to_string());
    }
    if push_font(&mut fonts, "Malgun", "C:/Windows/Fonts/malgun.ttf", 0) {
        proportional_extra.push("Malgun".to_string());
        mono_extra.push("Malgun".to_string());
    }

    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    for name in &proportional_extra {
        if !prop.contains(name) {
            prop.push(name.clone());
        }
    }
    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    for name in &mono_extra {
        if !mono.contains(name) {
            mono.push(name.clone());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(0x12, 0x14, 0x18);
    v.faint_bg_color = Color32::from_rgb(0x1B, 0x1E, 0x24);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(4);
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_DIM);
    v.widgets.inactive.bg_fill = Color32::from_rgb(0x22, 0x25, 0x2C);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x22, 0x25, 0x2C);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x2B, 0x2F, 0x38);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2B, 0x2F, 0x38);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_HI);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.active.bg_fill = ACCENT_DIM;
    v.widgets.active.weak_bg_fill = ACCENT_DIM;
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_HOVER);
    v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.open.bg_fill = PANEL_HI;
    v.widgets.open.bg_stroke = Stroke::new(1.0, BORDER);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(4);
    }
    v
}

/// A card container used for dashboard tiles and list entries.
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .corner_radius(CornerRadius::same(6))
}

pub fn card_active() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x1C, 0x22, 0x2B))
        .stroke(Stroke::new(1.0, BORDER_HI))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .corner_radius(CornerRadius::same(6))
}

pub fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(TEXT_DIM)
}

pub fn faint(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(TEXT_FAINT)
}

pub fn label(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(TEXT)
}

pub fn mono(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).monospace().color(MONO)
}

pub fn title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(19.0).color(TEXT).strong()
}

pub fn section_title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(11.5).color(TEXT_DIM).strong()
}

/// Status dot drawn with the painter (fonts may lack U+25CF).
pub fn dot(ui: &mut egui::Ui, color: Color32, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(radius * 2.0 + 2.0, radius * 2.0 + 2.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
}

/// Small rounded badge with text, used for language tags and statuses.
pub fn badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::new(11.0, FontFamily::Proportional), fg);
    let size = galley.size() + egui::vec2(12.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
    ui.painter().galley(rect.min + egui::vec2(6.0, 2.0), galley, fg);
    resp
}

/// Deterministic badge colour per language code.
pub fn lang_color(code: &str) -> Color32 {
    const COLORS: &[Color32] = &[
        Color32::from_rgb(0xE8, 0xA3, 0x3D),
        Color32::from_rgb(0x5A, 0x9C, 0xD6),
        Color32::from_rgb(0x9B, 0x7B, 0xE8),
        Color32::from_rgb(0x4C, 0xC4, 0x7A),
        Color32::from_rgb(0xE3, 0x6C, 0x8F),
        Color32::from_rgb(0x4F, 0xC1, 0xC9),
        Color32::from_rgb(0xD6, 0x8B, 0x54),
    ];
    let sum: usize = code.bytes().map(|b| b as usize).sum();
    COLORS[sum % COLORS.len()]
}

pub fn lang_badge(ui: &mut egui::Ui, code: &str) -> egui::Response {
    let tag = code.to_uppercase();
    let c = lang_color(code);
    badge(ui, &tag, Color32::from_rgb(0x10, 0x13, 0x18), c)
}

pub fn status_color(status: &str) -> Color32 {
    match status {
        "sent" => OK,
        "failed" | "expired" => ERR,
        "queued" | "sending" | "translating" => WARN,
        "translated" | "decoded" => BLUE,
        "english" => TEXT_FAINT,
        _ => TEXT_DIM,
    }
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "translating" => "Translating",
        "translated" => "Translated",
        "english" => "English - not translated",
        "queued" => "Queued",
        "sending" => "Sending",
        "sent" => "Sent (unconfirmed)",
        "failed" => "Failed",
        "expired" => "Expired",
        "decoded" => "Morse decoded",
        "skipped" => "Skipped",
        "ignored" => "Ignored",
        _ => "Unknown",
    }
}

pub fn channel_color(channel: &str) -> Color32 {
    match channel {
        "team" => TEAM_RED,
        "party" => TEAM_GREEN,
        _ => TEAM_BLUE,
    }
}

/// Section heading with a thin rule beneath it.
pub fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(section_title(title.to_uppercase()));
    ui.add_space(-2.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, BORDER);
    ui.add_space(2.0);
}

/// Primary accent button.
pub fn accent_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(text).color(Color32::from_rgb(0x14, 0x11, 0x08)).strong())
        .fill(ACCENT);
    ui.add(btn)
}

pub fn ghost_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).fill(Color32::TRANSPARENT))
}

pub fn pill(ui: &mut egui::Ui, text: &str, on: bool) {
    if on {
        badge(ui, text, Color32::from_rgb(0x0D, 0x14, 0x10), OK.gamma_multiply(0.35));
    } else {
        badge(ui, text, TEXT_DIM, Color32::from_rgb(0x22, 0x27, 0x2F));
    }
}

/// Generates a simple 32x32 window icon (amber speech bubble on charcoal).
pub fn app_icon() -> egui::IconData {
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for y in 0..32u32 {
        for x in 0..32u32 {
            let i = ((y * 32 + x) * 4) as usize;
            let mut r = 0x0F;
            let mut g = 0x11;
            let mut b = 0x15;
            let a = 255;
            // rounded square body
            let in_round = |x: u32, y: u32, x0: u32, y0: u32, x1: u32, y1: u32, rad: u32| -> bool {
                if x < x0 || y < y0 || x > x1 || y > y1 {
                    return false;
                }
                let cx = if x < x0 + rad { x0 + rad } else if x > x1 - rad { x1 - rad } else { x };
                let cy = if y < y0 + rad { y0 + rad } else if y > y1 - rad { y1 - rad } else { y };
                let dx = x as i32 - cx as i32;
                let dy = y as i32 - cy as i32;
                dx * dx + dy * dy <= (rad * rad) as i32
            };
            if in_round(x, y, 3, 5, 28, 22, 4) {
                r = 0xE8;
                g = 0xA3;
                b = 0x3D;
            }
            if in_round(x, y, 6, 8, 25, 19, 2) {
                r = 0x15;
                g = 0x19;
                b = 0x1F;
            }
            // speech tail
            if (10..=16).contains(&x) && (22..=26).contains(&y) && (x as i32 - 10) <= (26 - y as i32) {
                r = 0xE8;
                g = 0xA3;
                b = 0x3D;
            }
            // two dots inside
            if (10..=12).contains(&x) && (12..=14).contains(&y) || (15..=17).contains(&x) && (12..=14).contains(&y) || (20..=22).contains(&x) && (12..=14).contains(&y) {
                r = 0x5A;
                g = 0x9C;
                b = 0xD6;
            }
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = a;
        }
    }
    egui::IconData { rgba, width: 32, height: 32 }
}