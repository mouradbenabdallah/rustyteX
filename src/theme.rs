// Colors, fonts and small shared widgets.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Sense, Stroke,
    TextStyle, Vec2,
};

pub struct Palette {
    /// Bars and side panel.
    pub chrome: Color32,
    pub editor: Color32,
    /// Behind the PDF pages.
    pub canvas: Color32,
    /// Menus and dialogs.
    pub raised: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub line: Color32,
    pub error: Color32,
    pub command: Color32,
    pub argument: Color32,
    pub math: Color32,
    pub comment: Color32,
}

/// Rust, used only for the main action and the active item.
pub const ACCENT: Color32 = Color32::from_rgb(0xB8, 0x4A, 0x24);
const ACCENT_HOVER: Color32 = Color32::from_rgb(0xA6, 0x40, 0x1D);

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static DARK: Palette = Palette {
    chrome: rgb(0x202020),
    editor: rgb(0x191919),
    canvas: rgb(0x2B2B2B),
    raised: rgb(0x272727),
    border: rgb(0x363636),
    text: rgb(0xDADADA),
    muted: rgb(0x9A9A9A),
    faint: rgb(0x6A6A6A),
    hover: rgb(0x2D2D2D),
    selected: rgb(0x383838),
    line: rgb(0x212121),
    error: rgb(0xE5786D),
    command: rgb(0x7FB2D9),
    argument: rgb(0xD3AE74),
    math: rgb(0x9DBD84),
    comment: rgb(0x767676),
};

static LIGHT: Palette = Palette {
    chrome: rgb(0xF6F6F6),
    editor: rgb(0xFFFFFF),
    canvas: rgb(0xE4E4E4),
    raised: rgb(0xFFFFFF),
    border: rgb(0xD9D9D9),
    text: rgb(0x222222),
    muted: rgb(0x666666),
    faint: rgb(0x9C9C9C),
    hover: rgb(0xEAEAEA),
    selected: rgb(0xDEDEDE),
    line: rgb(0xF6F6F6),
    error: rgb(0xB3261E),
    command: rgb(0x1F5C99),
    argument: rgb(0x8A5300),
    math: rgb(0x3B6E22),
    comment: rgb(0x808080),
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// The palette at a point between light (0) and dark (1), for the theme change animation.
pub fn blend(darkness: f32) -> Palette {
    let mix = |light: Color32, dark: Color32| light.lerp_to_gamma(dark, darkness);
    Palette {
        chrome: mix(LIGHT.chrome, DARK.chrome),
        editor: mix(LIGHT.editor, DARK.editor),
        canvas: mix(LIGHT.canvas, DARK.canvas),
        raised: mix(LIGHT.raised, DARK.raised),
        border: mix(LIGHT.border, DARK.border),
        text: mix(LIGHT.text, DARK.text),
        muted: mix(LIGHT.muted, DARK.muted),
        faint: mix(LIGHT.faint, DARK.faint),
        hover: mix(LIGHT.hover, DARK.hover),
        selected: mix(LIGHT.selected, DARK.selected),
        line: mix(LIGHT.line, DARK.line),
        error: mix(LIGHT.error, DARK.error),
        command: mix(LIGHT.command, DARK.command),
        argument: mix(LIGHT.argument, DARK.argument),
        math: mix(LIGHT.math, DARK.math),
        comment: mix(LIGHT.comment, DARK.comment),
    }
}

/// Glyphs in assets/fonts/Icons.ttf, a subset of Phosphor.
pub mod icon {
    pub const DOWN: &str = "\u{e136}";
    pub const RIGHT: &str = "\u{e13a}";
    pub const UP: &str = "\u{e13c}";
    pub const TEXT_FILE: &str = "\u{e23a}";
    pub const FILE: &str = "\u{e230}";
    pub const FOLDER: &str = "\u{e24a}";
    pub const FOLDER_OPEN: &str = "\u{e256}";
    pub const IMAGE: &str = "\u{e2ca}";
    pub const MINUS: &str = "\u{e32a}";
    pub const PLUS: &str = "\u{e3d4}";
    pub const CLOSE: &str = "\u{e4f6}";
    pub const SUN: &str = "\u{e472}";
    pub const MOON: &str = "\u{e330}";
    pub const ZIP: &str = "\u{e958}";
    pub const NEW_FILE: &str = "\u{e236}";
    pub const LIST: &str = "\u{e2f2}";
    pub const PRESENT: &str = "\u{e654}";
    pub const SIDEBAR: &str = "\u{ec24}";
    pub const ERROR: &str = "\u{e4e2}";
    pub const BOLD: &str = "\u{e5be}";
    pub const ITALIC: &str = "\u{e5c0}";
    pub const NUMBERS: &str = "\u{e2f6}";
    pub const LINK: &str = "\u{e2e2}";
    pub const QUOTE: &str = "\u{e660}";
    pub const TAG: &str = "\u{e478}";
    pub const TABLE: &str = "\u{e476}";
    pub const SIGMA: &str = "\u{eab8}";
    pub const FUNCTION: &str = "\u{ebe4}";
    pub const RADICAL: &str = "\u{e3ea}";
    pub const EYE: &str = "\u{e220}";
    pub const CODE: &str = "\u{e1bc}";
    pub const BRANCH: &str = "\u{e278}";
    pub const PEOPLE: &str = "\u{e68e}";
    pub const ARROW_UP: &str = "\u{e08e}";
    pub const ARROW_DOWN: &str = "\u{e03e}";
    pub const SYNC: &str = "\u{e094}";
    pub const TRASH: &str = "\u{e4a6}";
    pub const ALIGN_LEFT: &str = "\u{e484}";
    pub const ALIGN_CENTER: &str = "\u{e480}";
    pub const ALIGN_RIGHT: &str = "\u{e486}";
    pub const CHECK: &str = "\u{e182}";
    pub const COPY: &str = "\u{e1ca}";
    pub const DRAW: &str = "\u{e806}";
    pub const SEARCH: &str = "\u{e30c}";
    pub const LAYOUT: &str = "\u{e6d6}";
}

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn symbol_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("symbols".into()))
}

pub fn semibold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(semibold_family())
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        ("inter", include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice()),
        ("inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice()),
        ("jetbrains-mono", include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf").as_slice()),
        ("icons", include_bytes!("../assets/fonts/Icons.ttf").as_slice()),
        ("symbols", include_bytes!("../assets/fonts/Symbols.otf").as_slice()),
    ] {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    // The default fonts stay as fallbacks for characters these do not have.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let with_fallback = |first: &str| std::iter::once(first.to_string()).chain(fallback.clone()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, with_fallback("inter"));
    fonts.families.insert(semibold_family(), with_fallback("inter-semibold"));
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    fonts.families.insert(FontFamily::Name("symbols".into()), vec!["symbols".into()]);
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "jetbrains-mono".into());
    }
    ctx.set_fonts(fonts);
}

/// Styles all widgets for a point between the light (0) and dark (1) theme.
pub fn apply(ctx: &egui::Context, darkness: f32) {
    let dark = darkness > 0.5;
    let p = &blend(darkness);
    ctx.set_theme(if dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let radius = CornerRadius::same(4);
    let none = Stroke::NONE;

    v.panel_fill = p.chrome;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(6);
    v.menu_corner_radius = CornerRadius::same(6);
    let shadow = egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 40 }) };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    v.extreme_bg_color = p.editor;
    v.text_edit_bg_color = Some(p.editor);
    v.faint_bg_color = p.hover;
    v.hyperlink_color = p.command;
    v.error_fg_color = p.error;
    v.weak_text_color = Some(p.muted);
    v.selection.bg_fill = if dark { rgb(0x264B6E) } else { rgb(0xBBD6F2) };
    v.selection.stroke = Stroke::new(1.0, if dark { rgb(0x6A9CCB) } else { rgb(0x3F7DB8) });

    let w = &mut v.widgets;
    for state in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.corner_radius = radius;
        state.expansion = 0.0;
        state.fg_stroke = Stroke::new(1.0, p.text);
        state.bg_stroke = none;
    }
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.bg_fill = p.selected;
    w.inactive.weak_bg_fill = p.hover;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    for state in [&mut w.hovered, &mut w.active, &mut w.open] {
        state.bg_fill = p.selected;
        state.weak_bg_fill = p.selected;
        state.bg_stroke = Stroke::new(1.0, p.border);
    }
    ctx.set_visuals(v);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::new(17.0, semibold_family())),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.scroll.fade.strength = 0.0;
    });
}

/// The one filled button of a view.
pub fn primary_button(ui: &mut egui::Ui, enabled: bool, text: &str) -> egui::Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = ACCENT;
        w.hovered.weak_bg_fill = ACCENT_HOVER;
        w.active.weak_bg_fill = ACCENT_HOVER;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            state.bg_stroke = Stroke::NONE;
        }
        ui.add_enabled(enabled, egui::Button::new(semibold(text).color(Color32::WHITE)))
    })
    .inner
}

/// A centered dialog over a dimmed window.
pub fn dialog(ctx: &egui::Context, name: &str) -> egui::Modal {
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(20));
    egui::Modal::new(egui::Id::unique(("dialog", name))).frame(frame).backdrop_color(Color32::from_black_alpha(90))
}

pub fn dialog_title(ui: &mut egui::Ui, title: &str, width: f32) {
    ui.set_width(width);
    ui.label(semibold(title).size(16.0));
    ui.add_space(10.0);
}

/// A right-aligned row; the first button added is the rightmost.
pub fn dialog_buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let size = Vec2::new(ui.available_width(), 28.0);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), add);
}

/// A sliding switch between the light and dark theme.
pub fn theme_switch(ui: &mut egui::Ui, dark: bool, darkness: f32) -> egui::Response {
    let p = blend(darkness);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(48.0, 26.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, dark, "Dark theme"));
    let ctx = ui.ctx();
    let near = ctx.animate_bool_with_time(response.id.with("near"), response.hovered() || response.has_focus(), 0.2);
    let held = ctx.animate_bool_with_time(response.id.with("held"), response.is_pointer_button_down_on(), 0.15);
    let track = rect.shrink2(Vec2::new(1.0, 1.0));
    let round = track.height() / 2.0;
    ui.painter().rect_filled(track, round, p.hover.lerp_to_gamma(p.selected, 0.35 + 0.65 * near));

    // The knob stretches a little while it moves or is held, like something soft.
    let moving = 4.0 * darkness * (1.0 - darkness);
    let half = Vec2::new(9.0 + 3.0 * moving.max(held), 9.0 - 0.8 * moving);
    let edge = 3.0 + half.x;
    let x = egui::lerp(track.left() + edge..=track.right() - edge, darkness);
    let knob = egui::Rect::from_center_size(egui::pos2(x, track.center().y), half * 2.0);
    let shadow = egui::Shadow { offset: [0, 1], blur: 6, spread: 0, color: Color32::from_black_alpha(45) };
    ui.painter().add(shadow.as_shape(knob, half.y));
    let light_knob = Color32::WHITE;
    let dark_knob = Color32::from_gray(0x4a);
    ui.painter().rect_filled(knob, half.y, light_knob.lerp_to_gamma(dark_knob, darkness));

    // The sun fades out in the first half, the moon fades in during the second.
    let smooth = |t: f32| t.clamp(0.0, 1.0) * t.clamp(0.0, 1.0) * (3.0 - 2.0 * t.clamp(0.0, 1.0));
    let sun = smooth(1.0 - darkness * 2.0);
    let moon = smooth(darkness * 2.0 - 1.0);
    for (icon, shown, color) in [(icon::SUN, sun, Color32::from_rgb(0xb8, 0x7a, 0x2a)), (icon::MOON, moon, Color32::from_gray(0xe4))] {
        if shown > 0.0 {
            let size = 8.0 + 4.0 * shown;
            ui.painter().text(knob.center(), Align2::CENTER_CENTER, icon, icon_font(size), color.gamma_multiply(shown));
        }
    }
    response.on_hover_text(if dark { "Use light theme" } else { "Use dark theme" })
}

/// A borderless icon button that shows a background only under the pointer.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, label: &str, enabled: bool) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let v = ui.visuals();
    let hover = ui.ctx().animate_bool_responsive(response.id, enabled && (response.hovered() || response.has_focus()));
    ui.painter().rect_filled(rect, CornerRadius::same(4), v.widgets.hovered.weak_bg_fill.gamma_multiply(hover));
    let color = if enabled { v.text_color() } else { v.weak_text_color().gamma_multiply(0.5) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, icon_font(15.0), color);
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast ratio.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (luminance(a), luminance(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        assert!(contrast(Color32::WHITE, ACCENT) >= 4.5);
        for dark in [true, false] {
            let p = palette(dark);
            for bg in [p.chrome, p.editor, p.raised] {
                for text in [p.text, p.muted, p.error] {
                    assert!(contrast(text, bg) >= 4.5, "dark={dark} {text:?} on {bg:?}: {}", contrast(text, bg));
                }
            }
            for text in [p.command, p.argument, p.math] {
                assert!(contrast(text, p.editor) >= 4.5, "dark={dark} {text:?}: {}", contrast(text, p.editor));
            }
            assert!(contrast(p.comment, p.editor) >= 3.0);
        }
    }

    #[test]
    fn bold_text_is_readable_in_both_themes() {
        for dark in [true, false] {
            let ctx = egui::Context::default();
            apply(&ctx, if dark { 1.0 } else { 0.0 });
            let v = ctx.global_style().visuals.clone();
            assert!(contrast(v.strong_text_color(), v.panel_fill) >= 4.5, "dark={dark}");
        }
    }
}
