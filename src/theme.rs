//! Dark, compact theme for the TF2 Chat Companion app.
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
    install_fonts(ctx, extra_bits());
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

// ---------------------------------------------------------------------------------------------
// Fonts. Base UI fonts are always loaded; the big CJK / Hangul / Thai / Indic fallback fonts
// are loaded on demand the first time a character that needs them is shown (Windows ships
// them as 5-20 MB TTC/TTF files, and keeping all of them resident cost ~50 MB for nothing on
// a Latin/Cyrillic-only chat).
// ---------------------------------------------------------------------------------------------

const B_CJK: u8 = 1;
const B_HANGUL: u8 = 2;
const B_THAI: u8 = 4;
const B_INDIC: u8 = 8;

fn needed_bits(text: &str) -> u8 {
    let mut bits = 0u8;
    for c in text.chars() {
        let cp = c as u32;
        if cp < 0x0900 {
            continue;
        }
        if (0x2E80..=0x30FF).contains(&cp)
            || (0x3400..=0x4DBF).contains(&cp)
            || (0x4E00..=0x9FFF).contains(&cp)
            || (0xF900..=0xFAFF).contains(&cp)
            || (0xFF00..=0xFFEF).contains(&cp)
            || (0x20000..=0x2FA1F).contains(&cp)
        {
            bits |= B_CJK;
        } else if (0x1100..=0x11FF).contains(&cp) || (0x3130..=0x318F).contains(&cp) || (0xAC00..=0xD7AF).contains(&cp) {
            bits |= B_HANGUL;
        } else if (0x0E00..=0x0E7F).contains(&cp) {
            bits |= B_THAI;
        } else if (0x0900..=0x0DFF).contains(&cp) || (0x0F00..=0x0FFF).contains(&cp) {
            bits |= B_INDIC;
        }
    }
    bits
}

static EXTRA_FONTS: std::sync::OnceLock<std::sync::Mutex<u8>> = std::sync::OnceLock::new();

fn extra_bits() -> u8 {
    *EXTRA_FONTS.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap_or_else(|p| p.into_inner())
}

/// Loads (once) the big fallback font(s) needed to display `text`. Call it with UI text each
/// frame; for Latin/Cyrillic/Greek text it returns immediately.
pub fn ensure_fonts(ctx: &egui::Context, text: &str) {
    let want = needed_bits(text);
    if want == 0 {
        return;
    }
    let m = EXTRA_FONTS.get_or_init(|| std::sync::Mutex::new(0));
    let mut cur = m.lock().unwrap_or_else(|p| p.into_inner());
    if want & !*cur == 0 {
        return;
    }
    *cur |= want;
    let bits = *cur;
    drop(cur);
    install_fonts(ctx, bits);
}

fn load_font(path: &str, index: u32) -> Option<Arc<FontData>> {
    let bytes = std::fs::read(path).ok()?;
    let mut data = FontData::from_owned(bytes);
    data.index = index;
    Some(Arc::new(data))
}

fn install_fonts(ctx: &egui::Context, bits: u8) {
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
    if bits & B_CJK != 0 {
        // CJK fallbacks: Microsoft YaHei (zh), MS Gothic (ja)
        if push_font(&mut fonts, "YaHei", "C:/Windows/Fonts/msyh.ttc", 0) {
            proportional_extra.push("YaHei".to_string());
            mono_extra.push("YaHei".to_string());
        }
        if push_font(&mut fonts, "Gothic", "C:/Windows/Fonts/msgothic.ttc", 0) {
            proportional_extra.push("Gothic".to_string());
            mono_extra.push("Gothic".to_string());
        }
    }
    if bits & B_HANGUL != 0 {
        // Korean fallback: Malgun Gothic
        if push_font(&mut fonts, "Malgun", "C:/Windows/Fonts/malgun.ttf", 0) {
            proportional_extra.push("Malgun".to_string());
            mono_extra.push("Malgun".to_string());
        }
    }
    if bits & B_THAI != 0 {
        // Thai fallback: Leelawadee UI (Win10+), legacy Leelawadee (Win7/Vista name), or Tahoma
        for (name, path) in [
            ("LeelawadeeUI", "C:/Windows/Fonts/Leelawadee UI.ttf"),
            ("LeelawadeeUI", "C:/Windows/Fonts/LeelawUI.ttf"),
            ("Tahoma", "C:/Windows/Fonts/tahoma.ttf"),
        ] {
            if push_font(&mut fonts, name, path, 0) {
                proportional_extra.push(name.to_string());
                mono_extra.push(name.to_string());
                break;
            }
        }
    }
    if bits & B_INDIC != 0 {
        // Indic fallback: Nirmala UI (Hindi, Bengali, Tamil, Telugu, ...)
        if push_font(&mut fonts, "Nirmala", "C:/Windows/Fonts/Nirmala.ttc", 0) {
            proportional_extra.push("Nirmala".to_string());
            mono_extra.push("Nirmala".to_string());
        }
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
    // Hint/placeholder text is gray_out(TEXT) blended toward this colour: keep it dark so an
    // empty input box never looks already filled in.
    v.widgets.noninteractive.weak_bg_fill = BG;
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

/// Window / taskbar icon: the TF2 Chat Companion logo badge (256x256 PNG embedded in the exe).
pub fn app_icon() -> egui::IconData {
    match decode_png_rgba(include_bytes!("../docs/logo-256.png")) {
        Some((width, height, rgba)) => egui::IconData { rgba, width, height },
        None => egui::IconData { rgba: vec![0u8; 16 * 16 * 4], width: 16, height: 16 },
    }
}

/// Minimal PNG -> RGBA decoder for the embedded icon (png crate; handles RGBA/RGB/grayscale).
fn decode_png_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(data.len() / 3 * 4);
            for px in data.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(data.len() / 2 * 4);
            for px in data.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(data.len() * 4);
            for &g in data {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };
    Some((info.width, info.height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needed_bits_detects_scripts() {
        assert_eq!(needed_bits("hello привет 123"), 0);
        assert_eq!(needed_bits("你好"), B_CJK);
        assert_eq!(needed_bits("ｔｅｓｔ"), B_CJK);
        assert_eq!(needed_bits("こんにちは"), B_CJK);
        assert_eq!(needed_bits("안녕하세요"), B_HANGUL);
        assert_eq!(needed_bits("สวัสดี"), B_THAI);
        assert_eq!(needed_bits("नमस्ते"), B_INDIC);
        assert_eq!(needed_bits("hi 你好 สวัสดี"), B_CJK | B_THAI);
    }
}
