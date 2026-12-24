//! The few pieces every screen is made of. One type scale, a 4-point grid, two
//! radii (8 for controls, 6 for keys), hairlines instead of boxes, and the
//! accent only for what is on and for the one main action.
use std::sync::{Arc, OnceLock};

use windows::core::HSTRING;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

use crate::glass::{self, lucide};
use eframe::egui::{self, vec2, Align, Color32, CornerRadius, FontFamily, FontId, Layout, RichText, Sense, Stroke, Ui};

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32, // text fields, disabled buttons
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub chip: Color32, // secondary buttons, the selected row
    pub accent: Color32,
    pub on: Color32, // on top of the accent
    pub bad: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const LIGHT: Palette = Palette {
    bg: hex(0xffffff),
    panel: hex(0xffffff),
    card: hex(0xf5f5f7),
    ink: hex(0x1d1d1f),
    muted: hex(0x63636a),
    line: hex(0xe6e6e9),
    chip: hex(0xe9e9ec),
    accent: hex(0x1d5fd6),
    on: hex(0xffffff),
    bad: hex(0xb91c1c),
};
const DARK: Palette = Palette {
    bg: hex(0x1c1c1e),
    panel: hex(0x1c1c1e),
    card: hex(0x252527),
    ink: hex(0xf2f2f4),
    muted: hex(0xa1a1a8),
    line: hex(0x323235),
    chip: hex(0x39393c),
    accent: hex(0x2f6bd8),
    on: hex(0xffffff),
    bad: hex(0xff7a72),
};

/// A Windows contrast theme replaces both, in the person's own colours.
fn contrast() -> Option<&'static Palette> {
    static HIGH: OnceLock<Option<Palette>> = OnceLock::new();
    HIGH.get_or_init(|| {
        glass::high_contrast().map(|c| {
            let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
            let (back, ink, mark) = (rgb(c.back), rgb(c.text), rgb(c.highlight));
            Palette {
                bg: back,
                panel: back,
                card: back,
                ink,
                muted: ink,
                line: ink,
                chip: back.lerp_to_gamma(mark, 0.35),
                accent: mark,
                on: rgb(c.highlight_text),
                bad: ink,
            }
        })
    })
    .as_ref()
}

pub fn palette(ui: &Ui) -> &'static Palette {
    contrast().unwrap_or(if ui.visuals().dark_mode { &DARK } else { &LIGHT })
}

/// Give the title bar the page's colour, so the window reads as one surface.
pub fn caption(title: &str, p: &Palette) {
    let colour = COLORREF(u32::from_le_bytes([p.panel.r(), p.panel.g(), p.panel.b(), 0]));
    let ink = COLORREF(u32::from_le_bytes([p.ink.r(), p.ink.g(), p.ink.b(), 0]));
    unsafe {
        let Ok(window) = FindWindowW(None, &HSTRING::from(title)) else { return };
        for (what, value) in [(DWMWA_CAPTION_COLOR, colour), (DWMWA_TEXT_COLOR, ink)] {
            let _ = DwmSetWindowAttribute(window, what, (&value as *const COLORREF).cast(), 4);
        }
    }
}

// The spacing every screen is built from, in steps of 4.
const COLUMN: f32 = 600.0;
/// Least room left and right of the column.
const GUTTER: f32 = 40.0;
/// Room above a page and above the sidebar.
const TOP: i8 = 24;
const ROW: f32 = 48.0;
const RADIUS: u8 = 8;

// The type scale, and the tracking that goes with each size.
const TITLE: f32 = 20.0;
const BODY: f32 = 14.0;
const SMALL: f32 = 12.0;

/// Large text is set tighter, small text looser.
fn tracking(size: f32) -> f32 {
    if size >= 18.0 {
        -0.015 * size
    } else if size <= 12.5 {
        0.012 * size
    } else {
        0.0
    }
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}

fn rich(text: &str, font: FontId, colour: Color32) -> RichText {
    let spacing = tracking(font.size);
    RichText::new(text).font(font).color(colour).extra_letter_spacing(spacing)
}

fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// The bundled Inter and Lucide; Windows' own fonts behind them for other scripts.
pub fn style(ctx: &egui::Context) {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut fonts = egui::FontDefinitions::empty();
    for (name, data) in [("text", glass::FONT_TEXT), ("semi", glass::FONT_SEMIBOLD), ("icons", glass::FONT_ICONS)] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(data)));
    }
    let mut behind = Vec::new();
    for (name, file) in [("windows", "segoeui.ttf"), ("symbols", "seguisym.ttf")] {
        if let Ok(data) = std::fs::read(format!(r"{windows}\Fonts\{file}")) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(data)));
            behind.push(name.to_string());
        }
    }
    let family = |first: &str| std::iter::once(first.to_string()).chain(behind.clone()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, family("text"));
    fonts.families.insert(FontFamily::Monospace, family("text"));
    fonts.families.insert(FontFamily::Name("semi".into()), family("semi"));
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    ctx.set_fonts(fonts);

    let motion = glass::motion_allowed();
    for (theme, p) in [(egui::Theme::Dark, &DARK), (egui::Theme::Light, &LIGHT)] {
        let p = contrast().unwrap_or(p);
        ctx.style_mut_of(theme, |s| {
            use egui::TextStyle::*;
            for (style, size) in [(Body, BODY), (Button, BODY), (Small, SMALL), (Heading, TITLE), (Monospace, SMALL)] {
                let id = if style == Monospace { FontId::monospace(size) } else { FontId::proportional(size) };
                s.text_styles.insert(style, id);
            }
            s.spacing.button_padding = vec2(14.0, 6.0);
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.interact_size.y = 32.0;
            s.interaction.selectable_labels = false;
            if !motion {
                s.animation_time = 0.0;
            }
            let v = &mut s.visuals;
            v.override_text_color = None;
            v.panel_fill = p.bg;
            v.window_fill = p.card;
            v.extreme_bg_color = p.card;
            v.selection.bg_fill = p.accent.gamma_multiply(0.35);
            v.selection.stroke = Stroke::new(1.0, p.accent);
            v.hyperlink_color = p.accent;
            let w = &mut v.widgets;
            w.noninteractive.fg_stroke.color = p.ink;
            w.noninteractive.bg_stroke.color = p.line;
            for (state, fill, line) in [
                (&mut w.inactive, p.chip, p.line),
                (&mut w.hovered, p.line, p.line),
                (&mut w.active, p.line, p.line),
                (&mut w.open, p.chip, p.line),
            ] {
                state.weak_bg_fill = fill;
                state.bg_fill = fill;
                state.bg_stroke = Stroke::new(1.0, line);
                state.fg_stroke.color = p.ink;
                state.corner_radius = CornerRadius::same(RADIUS);
            }
            w.active.expansion = -1.0; // gives way under the pointer
        });
    }
}

/// The top of every page: what it is, then room.
pub fn header(ui: &mut Ui, title: &str) {
    let p = palette(ui);
    ui.label(rich(title, semibold(TITLE), p.ink));
    ui.add_space(16.0);
}

/// The width of the page column and the room on each side of it.
fn measure(available: f32) -> (f32, f32) {
    let width = (available - 2.0 * GUTTER).min(COLUMN);
    (width, ((available - width) / 2.0).floor())
}

/// A scrolling page: one column, centred, never wider than is comfortable to read.
pub fn column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let (width, side) = measure(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.add_space(f32::from(TOP));
                add(ui);
                ui.add_space(f32::from(TOP));
            });
        });
    });
}

/// A bar under the page whose contents line up with the column.
pub fn footer_bar(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Panel::bottom("actions").frame(egui::Frame::new()).show_separator_line(false).show(ui, |ui| {
        let (width, side) = measure(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.x = 8.0;
                add(ui);
                ui.add_space(f32::from(TOP));
            });
        });
    });
}

pub fn para(ui: &mut Ui, text: &str) {
    let p = palette(ui);
    ui.add(egui::Label::new(rich(text, regular(BODY), p.muted)).wrap());
}

pub fn note(ui: &mut Ui, text: &str) {
    let p = palette(ui);
    ui.add(egui::Label::new(rich(text, regular(SMALL), p.muted)).wrap());
}

/// Small text that says something went wrong.
pub fn error(ui: &mut Ui, text: &str) {
    let p = palette(ui);
    ui.add(egui::Label::new(rich(text, regular(SMALL), p.bad)).wrap());
}

/// Rows that belong together: a hairline above and below, and no box.
pub fn group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        divider(ui);
        let out = add(ui);
        divider(ui);
        out
    })
    .inner
}

/// A hairline between two rows.
pub fn divider(ui: &mut Ui) {
    let p = palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, p.line));
}

fn wrapped(ui: &Ui, text: &str, font: FontId, colour: Color32, width: f32) -> Arc<egui::Galley> {
    let format =
        egui::TextFormat { extra_letter_spacing: tracking(font.size), ..egui::TextFormat::simple(font, colour) };
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), format);
    job.wrap.max_width = width;
    ui.painter().layout_job(job)
}

/// Title, and a second line only if it adds something, on the left; the control
/// (laid out right to left) on the right.
pub fn row(ui: &mut Ui, title: &str, sub: &str, right: impl FnOnce(&mut Ui)) {
    let p = palette(ui);
    let width = ui.available_width();
    let height = if sub.is_empty() { ROW } else { ROW + 8.0 };
    ui.allocate_ui_with_layout(vec2(width, height), Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(height);
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        right(ui);
        ui.add_space(8.0);
        // The text takes what the control left, and is centred on its true height.
        let space = ui.available_width();
        let name = wrapped(ui, title, regular(BODY), p.ink, space);
        let more = (!sub.is_empty()).then(|| wrapped(ui, sub, regular(SMALL), p.muted, space));
        let tall = name.size().y + more.as_ref().map_or(0.0, |m| m.size().y + 2.0);
        let (rect, _) = ui.allocate_exact_size(vec2(space, tall), Sense::hover());
        let (size, below) = (name.size(), name.size().y + 2.0);
        ui.put(egui::Rect::from_min_size(rect.min, size), egui::Label::new(name));
        if let Some(more) = more {
            let area = egui::Rect::from_min_size(rect.min + vec2(0.0, below), more.size());
            ui.put(area, egui::Label::new(more));
        }
    });
}

/// An on/off switch. Off is an outline with a small knob, on is filled with a
/// larger one, so the two differ in shape and not only in colour.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let p = palette(ui);
    let (rect, mut response) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, label));
    let time = if glass::motion_allowed() { 0.16 } else { 0.0 };
    let t = ui.ctx().animate_bool_with_time_and_easing(response.id, *on, time, egui::emath::easing::cubic_out);
    let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered(), time.min(0.1));
    let held = response.is_pointer_button_down_on();
    let painter = ui.painter();
    let mix = |a: Color32, b: Color32, f: f32| a.lerp_to_gamma(b, f);
    let fill = mix(p.chip, mix(p.accent, p.ink, 0.12 * hover), t);
    let line = mix(mix(p.muted, p.ink, hover), fill, t);
    painter.rect(rect, 12, fill, Stroke::new(1.5, line), egui::StrokeKind::Inside);
    // the knob grows as it travels, and stretches while held
    let radius = egui::lerp(6.0..=9.0, t) + 0.75 * hover;
    let stretch = if held { 4.0 } else { 0.0 };
    let x = egui::lerp(rect.left() + 12.0 + stretch / 2.0..=rect.right() - 12.0 - stretch / 2.0, t);
    let knob = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(2.0 * radius + stretch, 2.0 * radius));
    if *on {
        painter.rect_filled(knob.translate(vec2(0.0, 1.0)), 99, Color32::from_black_alpha(40));
    }
    painter.rect_filled(knob, 99, mix(p.muted, p.on, t));
    if response.has_focus() {
        painter.rect_stroke(rect.expand(3.0), 15, Stroke::new(2.0, p.ink), egui::StrokeKind::Outside);
    }
    response
}

pub fn meter(ui: &mut Ui, fraction: f32) {
    let p = palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3, p.chip);
    let mut filled = rect;
    filled.set_width(rect.width() * fraction.clamp(0.0, 1.0));
    ui.painter().rect_filled(filled, 3, p.accent);
}

/// The main action of a screen.
pub fn go(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    let p = palette(ui);
    push(ui, text, p.accent, p.on, semibold(BODY), enabled)
}

/// Every other action.
pub fn button(ui: &mut Ui, text: &str) -> bool {
    let p = palette(ui);
    push(ui, text, p.chip, p.ink, regular(BODY), true)
}

/// An action that cannot be undone.
pub fn destroy(ui: &mut Ui, text: &str) -> bool {
    let p = palette(ui);
    push(ui, text, p.chip, p.bad, semibold(BODY), true)
}

/// The one button shape. It gives way as soon as the pointer goes down.
fn push(ui: &mut Ui, text: &str, fill: Color32, ink: Color32, font: FontId, enabled: bool) -> bool {
    let p = palette(ui);
    let enabled = enabled && ui.is_enabled();
    let ink = if enabled { ink } else { p.muted };
    let galley = wrapped(ui, text, font, ink, f32::INFINITY);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    let held = response.is_pointer_button_down_on();
    let fill = if !enabled {
        p.card
    } else if held {
        fill.lerp_to_gamma(p.ink, 0.16)
    } else if response.hovered() {
        fill.lerp_to_gamma(p.ink, 0.07)
    } else {
        fill
    };
    let face = if held { rect.shrink(1.0) } else { rect };
    ui.painter().rect_filled(face, RADIUS, fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    ring(ui, &response);
    response.clicked()
}

/// A quiet inline link.
pub fn link(ui: &mut Ui, text: &str) -> bool {
    let p = palette(ui);
    let label = rich(text, regular(SMALL), p.ink).underline();
    let response = ui.add(egui::Button::new(label).frame(false));
    ring(ui, &response);
    response.clicked()
}

/// Shows where the keyboard is, on controls that do not show it themselves.
fn ring(ui: &Ui, response: &egui::Response) {
    if response.has_focus() {
        let ink = palette(ui).ink;
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            RADIUS + 2,
            Stroke::new(2.0, ink),
            egui::StrokeKind::Outside,
        );
    }
}

/// The keys of a shortcut from Settings, for `keys`.
pub fn combination(shortcut: &str) -> Vec<&'static str> {
    crate::settings::shortcut_label(shortcut).split('+').collect()
}

pub fn choose<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let shown = options.iter().find(|o| o.0 == *value).map_or("Custom", |o| o.1);
    ui.scope(|ui| {
        flat(ui);
        let shown = RichText::new(shown).font(regular(BODY));
        egui::ComboBox::from_id_salt(id).selected_text(shown).icon(chevron).show_ui(ui, |ui| {
            for (v, label) in options {
                ui.selectable_value(value, *v, *label);
            }
        });
    });
}

/// Controls inside this scope are plain text until pointed at.
pub fn flat(ui: &mut Ui) {
    let w = &mut ui.visuals_mut().widgets;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::NONE;
    w.hovered.bg_stroke = Stroke::NONE;
    w.open.bg_stroke = Stroke::NONE;
}

pub fn chevron(ui: &Ui, rect: egui::Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    let colour = visuals.fg_stroke.color;
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, lucide::CHEVRON_DOWN, icons(14.0), colour);
}

/// A shortcut as keyboard keys: each its own size, never stretched by the row.
pub fn keys(ui: &mut Ui, combination: &[&str]) {
    let p = palette(ui);
    ui.spacing_mut().item_spacing.x = 4.0;
    // the row runs right to left
    for key in combination.iter().rev() {
        let text = ui.painter().layout_no_wrap(key.to_string(), regular(SMALL), p.ink);
        let size = vec2((text.size().x + 16.0).max(24.0), 24.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, *key));
        let painter = ui.painter();
        painter.rect_stroke(rect, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        painter.galley(rect.center() - text.size() / 2.0, text, p.ink);
    }
}
