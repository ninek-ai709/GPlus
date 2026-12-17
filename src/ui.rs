//! Design system: palette, spacing, fonts, easing and hand-painted widgets.

use eframe::egui::{
    self, emath::easing, load::SizedTexture, text::LayoutJob, text::TextWrapping, Align2, Color32, Context,
    CornerRadius, CursorIcon, FontFamily, FontId, Id, Margin, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, Vec2,
};
use std::sync::{atomic::{AtomicU32, AtomicU8, Ordering}, Arc, Mutex};

// ---------------------------------------------------------------- palette

// Base palette, tuned for the Violet theme. Every other theme is the same palette with its
// hue rotated to match that theme's accent, so the whole interface (backgrounds, cards,
// borders, text tint, gradients) follows the chosen colour, not just the highlights.
const BASE: [Color32; 10] = [
    Color32::from_rgb(12, 10, 18),    // bg
    Color32::from_rgb(16, 13, 24),    // sidebar
    Color32::from_rgb(24, 20, 35),    // surface
    Color32::from_rgb(36, 30, 53),    // surface_hi
    Color32::from_rgb(14, 11, 21),    // field
    Color32::from_rgb(46, 38, 66),    // border
    Color32::from_rgb(76, 62, 106),   // border_hi
    Color32::from_rgb(244, 241, 255), // text
    Color32::from_rgb(160, 151, 186), // muted
    Color32::from_rgb(108, 100, 132), // faint
];
const N_PAL: usize = 12; // BASE + accent + accent_deep

#[derive(Clone, Copy)]
pub struct AccentTheme { pub name: &'static str, pub color: Color32, pub deep: Color32 }
pub const ACCENT_THEMES: [AccentTheme; 5] = [
    AccentTheme { name: "Violet", color: Color32::from_rgb(172, 116, 255), deep: Color32::from_rgb(112, 60, 214) },
    AccentTheme { name: "Blue", color: Color32::from_rgb(91, 190, 255), deep: Color32::from_rgb(35, 112, 207) },
    AccentTheme { name: "Mint", color: Color32::from_rgb(87, 224, 177), deep: Color32::from_rgb(27, 151, 113) },
    AccentTheme { name: "Rose", color: Color32::from_rgb(255, 118, 177), deep: Color32::from_rgb(203, 58, 121) },
    AccentTheme { name: "Amber", color: Color32::from_rgb(255, 190, 91), deep: Color32::from_rgb(203, 126, 34) },
];
static ACCENT_THEME: AtomicU8 = AtomicU8::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const PAL_INIT: AtomicU32 = AtomicU32::new(0);
static PALETTE: [AtomicU32; N_PAL] = [PAL_INIT; N_PAL];
static TRANSITION: Mutex<Option<(PaletteArr, PaletteArr, f64)>> = Mutex::new(None);
type PaletteArr = [Color32; N_PAL];
const THEME_FADE_SECS: f32 = 0.35;

fn rgb_to_hsl(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) * 0.5;
    if max - min < 1e-6 { return (0.0, 0.0, l); }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r { (g - b) / d + if g < b { 6.0 } else { 0.0 } } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32, a: u8) -> Color32 {
    let h = h.rem_euclid(360.0) / 360.0;
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let ch = |mut t: f32| {
        if t < 0.0 { t += 1.0; } else if t > 1.0 { t -= 1.0; }
        let v = if t < 1.0 / 6.0 { p + (q - p) * 6.0 * t } else if t < 0.5 { q } else if t < 2.0 / 3.0 { p + (q - p) * (2.0 / 3.0 - t) * 6.0 } else { p };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    Color32::from_rgba_unmultiplied(ch(h + 1.0 / 3.0), ch(h), ch(h - 1.0 / 3.0), a)
}

/// Rotates a colour's hue by `degrees`, keeping its saturation and lightness.
pub fn hue_shift(c: Color32, degrees: f32) -> Color32 {
    if degrees == 0.0 { return c; }
    let (h, s, l) = rgb_to_hsl(c);
    hsl_to_rgb(h + degrees, s, l, c.a())
}

/// How far the current theme's hue sits from the Violet palette the colours were designed in.
pub fn theme_hue_shift() -> f32 { theme_shift(ACCENT_THEME.load(Ordering::Relaxed) as usize) }
fn theme_shift(index: usize) -> f32 {
    let (violet, _, _) = rgb_to_hsl(ACCENT_THEMES[0].color);
    let (h, _, _) = rgb_to_hsl(ACCENT_THEMES[index.min(ACCENT_THEMES.len() - 1)].color);
    h - violet
}

fn palette_for(index: usize) -> PaletteArr {
    let theme = ACCENT_THEMES[index.min(ACCENT_THEMES.len() - 1)];
    let shift = theme_shift(index);
    let mut out = [Color32::BLACK; N_PAL];
    for (o, b) in out.iter_mut().zip(BASE.iter()) { *o = hue_shift(*b, shift); }
    out[10] = theme.color;
    out[11] = theme.deep;
    out
}

fn store_palette(p: &PaletteArr) {
    for (slot, c) in PALETTE.iter().zip(p.iter()) {
        slot.store(u32::from_le_bytes(c.to_array()), Ordering::Relaxed);
    }
}
fn current_palette() -> PaletteArr { std::array::from_fn(pal) }

#[inline]
fn pal(i: usize) -> Color32 {
    let [r, g, b, a] = PALETTE[i].load(Ordering::Relaxed).to_le_bytes();
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// Selects a theme instantly (used at start-up).
pub fn set_accent_theme(index: u8) {
    let index = index.min((ACCENT_THEMES.len() - 1) as u8);
    ACCENT_THEME.store(index, Ordering::Relaxed);
    store_palette(&palette_for(index as usize));
    if let Ok(mut t) = TRANSITION.lock() { *t = None; }
}

/// Selects a theme with a short cross-fade of the whole palette.
pub fn fade_to_accent_theme(ctx: &Context, index: u8) {
    let index = index.min((ACCENT_THEMES.len() - 1) as u8);
    ACCENT_THEME.store(index, Ordering::Relaxed);
    let now = ctx.input(|i| i.time);
    if let Ok(mut t) = TRANSITION.lock() { *t = Some((current_palette(), palette_for(index as usize), now)); }
    ctx.request_repaint();
}

/// Advances a running theme cross-fade. Returns true when the palette changed this frame,
/// so the caller can refresh egui's visuals and the gradient textures.
pub fn theme_tick(ctx: &Context) -> bool {
    let Ok(mut guard) = TRANSITION.lock() else { return false };
    let Some((from, to, start)) = *guard else { return false };
    let t = (((ctx.input(|i| i.time) - start) as f32) / THEME_FADE_SECS).clamp(0.0, 1.0);
    let e = easing::cubic_out(t);
    let mixed: PaletteArr = std::array::from_fn(|i| mix(from[i], to[i], e));
    store_palette(&mixed);
    if t >= 1.0 { *guard = None; } else { ctx.request_repaint(); }
    true
}

pub fn bg() -> Color32 { pal(0) }
pub fn sidebar_bg() -> Color32 { pal(1) }
pub fn surface() -> Color32 { pal(2) }
pub fn surface_hi() -> Color32 { pal(3) }
pub fn field() -> Color32 { pal(4) }
pub fn border() -> Color32 { pal(5) }
pub fn border_hi() -> Color32 { pal(6) }
pub fn text_color() -> Color32 { pal(7) }
pub fn muted() -> Color32 { pal(8) }
pub fn faint() -> Color32 { pal(9) }
pub fn accent_color() -> Color32 { pal(10) }
pub fn accent_deep_color() -> Color32 { pal(11) }
pub const OK: Color32 = Color32::from_rgb(98, 214, 164);
pub const WARN: Color32 = Color32::from_rgb(255, 188, 96);
pub const DANGER: Color32 = Color32::from_rgb(196, 43, 28);

// ---------------------------------------------------------------- spacing (4-pt grid)

pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 20.0;
pub const S6: f32 = 24.0;
pub const S7: f32 = 28.0;
pub const CONTROL_H: f32 = 38.0;
pub const RADIUS: u8 = 14;
pub const RADIUS_SM: u8 = 9;

// ---------------------------------------------------------------- fonts

pub fn regular(size: f32) -> FontId { FontId::new(size, FontFamily::Proportional) }
pub fn semi(size: f32) -> FontId { FontId::new(size, FontFamily::Name("semi".into())) }

/// Uses Windows' own Segoe UI (regular + semibold) when present; falls back to egui's built-in font.
pub fn install_fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fonts_dir = std::env::var("WINDIR").map(|w| format!("{w}\\Fonts")).unwrap_or_else(|_| "C:\\Windows\\Fonts".into());
    let read = |env: &str, file: &str| -> Option<Vec<u8>> {
        std::env::var(env).ok().and_then(|p| std::fs::read(p).ok())
            .or_else(|| std::fs::read(format!("{fonts_dir}\\{file}")).ok())
    };
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let regular = read("GB_FONT_REGULAR", "segoeui.ttf");
    let semibold = read("GB_FONT_SEMIBOLD", "seguisb.ttf");
    let mut semi_family = Vec::new();
    if let Some(bytes) = regular {
        fonts.font_data.insert("ui".into(), Arc::new(egui::FontData::from_owned(bytes)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) { list.insert(0, "ui".into()); }
    }
    if let Some(bytes) = semibold {
        fonts.font_data.insert("ui-semi".into(), Arc::new(egui::FontData::from_owned(bytes)));
        semi_family.push("ui-semi".to_string());
    } else if fonts.font_data.contains_key("ui") {
        semi_family.push("ui".to_string());
    }
    semi_family.extend(fallback);
    fonts.families.insert(FontFamily::Name("semi".into()), semi_family);
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &Context) {
    let accent = accent_color();
    let accent_deep = accent_deep_color();
    let mut v = egui::Visuals::dark();
    v.panel_fill = bg();
    v.window_fill = surface();
    v.window_stroke = Stroke::new(1.0_f32, border());
    v.extreme_bg_color = field();
    v.faint_bg_color = surface();
    v.selection.bg_fill = accent_deep.gamma_multiply(0.75);
    v.selection.stroke = Stroke::new(1.5_f32, accent);
    v.text_cursor.stroke = Stroke::new(2.0_f32, accent);
    v.popup_shadow = egui::Shadow::NONE;
    v.window_shadow = egui::Shadow::NONE;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(RADIUS_SM);
        w.fg_stroke.color = text_color();
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border());
    v.widgets.noninteractive.bg_fill = surface();
    v.widgets.inactive.bg_fill = field();
    v.widgets.inactive.weak_bg_fill = surface_hi();
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, border());
    v.widgets.hovered.bg_fill = surface_hi();
    v.widgets.hovered.weak_bg_fill = surface_hi();
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, border_hi());
    v.widgets.active.bg_fill = surface_hi();
    v.widgets.active.weak_bg_fill = surface_hi();
    v.widgets.active.bg_stroke = Stroke::new(1.5_f32, accent);
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(S2, S2);
        s.spacing.button_padding = Vec2::new(S3, S2);
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.spacing.scroll.bar_width = 6.0;
        s.interaction.selectable_labels = false;
        s.animation_time = 0.16;
        s.text_styles.insert(egui::TextStyle::Body, regular(13.0));
        s.text_styles.insert(egui::TextStyle::Button, semi(13.0));
        s.text_styles.insert(egui::TextStyle::Small, regular(11.5));
        s.text_styles.insert(egui::TextStyle::Heading, semi(26.0));
    });
}

// ---------------------------------------------------------------- shared graphics

/// Small gradient textures; RectShape can round textured rects, which gives cheap rounded gradients.
pub struct Gfx {
    pub accent: TextureHandle,
    pub presets: [TextureHandle; 4],
    preset_colors: [[Color32; 3]; 4],
}

impl Gfx {
    pub fn new(ctx: &Context, preset_colors: [[Color32; 3]; 4]) -> Self {
        let (accent, presets) = Self::images(&preset_colors);
        let mut n = 0;
        let mut tex = |img: egui::ColorImage| { n += 1; ctx.load_texture(format!("g-tex-{n}"), img, egui::TextureOptions::LINEAR) };
        let accent = tex(accent);
        let presets = presets.map(&mut tex);
        Self { accent, presets, preset_colors }
    }

    /// Re-tints the gradients in place for the current theme (no new textures are allocated).
    pub fn refresh(&mut self) {
        let (accent, presets) = Self::images(&self.preset_colors);
        self.accent.set(accent, egui::TextureOptions::LINEAR);
        for (t, img) in self.presets.iter_mut().zip(presets) { t.set(img, egui::TextureOptions::LINEAR); }
    }

    fn images(preset_colors: &[[Color32; 3]; 4]) -> (egui::ColorImage, [egui::ColorImage; 4]) {
        let img = |cols: Vec<Color32>| egui::ColorImage { size: [cols.len(), 1], pixels: cols };
        let shift = current_shift();
        (
            img(vec![accent_deep_color(), accent_color()]),
            std::array::from_fn(|i| img(preset_colors[i].iter().map(|c| hue_shift(*c, shift)).collect())),
        )
    }
}

/// Hue offset that matches the palette currently on screen (follows a cross-fade as it runs).
fn current_shift() -> f32 {
    let (violet, _, _) = rgb_to_hsl(ACCENT_THEMES[0].color);
    let (h, s, _) = rgb_to_hsl(accent_color());
    if s < 0.05 { return theme_hue_shift(); }
    h - violet
}

pub fn gradient(ui: &Ui, tex: &TextureHandle, rect: Rect, radius: impl Into<CornerRadius>, tint: Color32) {
    let n = tex.size()[0] as f32;
    let half = 0.5 / n;
    egui::Image::from_texture(SizedTexture::new(tex.id(), rect.size()))
        .uv(Rect::from_min_max(Pos2::new(half, 0.0), Pos2::new(1.0 - half, 1.0)))
        .corner_radius(radius)
        .tint(tint)
        .paint_at(ui, rect);
}

// ---------------------------------------------------------------- animation helpers

#[derive(Clone, Copy)]
struct Anim { from: f32, to: f32, start: f64 }

/// Eased (cubic-out) value that glides toward `target` over `secs`. Repaints only while moving.
pub fn ease(ctx: &Context, id: Id, target: f32, secs: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let value_at = |a: Anim| {
        let t = (((now - a.start) as f32) / secs).clamp(0.0, 1.0);
        a.from + (a.to - a.from) * easing::cubic_out(t)
    };
    let mut a = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || Anim { from: target, to: target, start: now - 100.0 }));
    if a.to != target {
        a = Anim { from: value_at(a), to: target, start: now };
        ctx.data_mut(|d| d.insert_temp(id, a));
    }
    let v = value_at(a);
    if (now - a.start) < secs as f64 { ctx.request_repaint(); }
    v
}

/// Puts an eased value at `value` immediately (used while dragging, so release doesn't jump).
pub fn ease_snap(ctx: &Context, id: Id, value: f32) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(id, Anim { from: value, to: value, start: now - 100.0 }));
}

pub fn anim(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, secs, easing::cubic_out)
}

/// 0..1 progress of a one-shot animation that started at `start` (seconds, ctx time).
pub fn one_shot(ctx: &Context, start: f64, secs: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let t = (((now - start) as f32) / secs).clamp(0.0, 1.0);
    if t < 1.0 { ctx.request_repaint(); }
    t
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

pub fn alpha(c: Color32, a: f32) -> Color32 { c.gamma_multiply(a.clamp(0.0, 1.0)) }

// ---------------------------------------------------------------- text

pub fn elided(ui: &Ui, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(max_w.max(8.0));
    ui.fonts(|f| f.layout_job(job))
}

pub fn paint_text(ui: &Ui, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, max_w: f32) -> Rect {
    let g = elided(ui, text, font, color, max_w);
    let rect = anchor.anchor_size(pos, g.size());
    ui.painter().galley(rect.min, g, color);
    rect
}

/// Label that never wraps; elides with "…" if it runs out of room.
pub fn label(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> Response {
    let g = elided(ui, text, font, color, ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(rect.min, g, color);
    resp
}

pub fn caption(ui: &mut Ui, text: &str) { label(ui, text, semi(11.0), faint()); }

/// Turns what someone typed into a slider value: accepts "1.2", "+5", "−20", "75%", "30°",
/// and a comma as decimal mark. Clamped to the range and snapped to the step.
pub fn parse_typed_value(input: &str, spec: &SliderSpec) -> Option<f32> {
    let cleaned: String = input.trim()
        .replace(['\u{2212}', '\u{2013}'], "-")
        .replace(',', ".")
        .chars().filter(|c| !matches!(c, '%' | '\u{b0}' | ' ' | '+')).collect();
    let v: f32 = cleaned.parse().ok().filter(|v: &f32| v.is_finite())?;
    Some(((v / spec.step).round() * spec.step).clamp(spec.min, spec.max))
}

/// A slider's value readout that can be clicked to type an exact number.
/// Enter (or clicking away) applies it; Esc cancels. Returns the typed value when applied.
pub fn value_field(ui: &mut Ui, id_src: &str, shown: &str, raw: &str, color: Color32, spec: &SliderSpec, enabled: bool) -> Option<f32> {
    let id = Id::new(("value-edit", id_src));
    let font = semi(14.0);
    let editing: Option<String> = ui.data(|d| d.get_temp::<String>(id));
    if let Some(mut text) = editing {
        let edit_id = id.with("te");
        let mut out = egui::TextEdit::singleline(&mut text)
            .id(edit_id)
            .font(font)
            .desired_width(74.0)
            .horizontal_align(egui::Align::RIGHT)
            .margin(Margin::symmetric(6, 2))
            .show(ui);
        // When the box first opens, select the old value so typing replaces it.
        let select_id = id.with("select-all");
        if ui.data(|d| d.get_temp::<bool>(select_id)).is_some() {
            let len = text.chars().count();
            out.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0), egui::text::CCursor::new(len))));
            out.state.store(ui.ctx(), edit_id);
            ui.data_mut(|d| d.remove::<bool>(select_id));
        }
        let resp = out.response;
        if !resp.has_focus() && !resp.lost_focus() { resp.request_focus(); }
        let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if escape {
            ui.data_mut(|d| d.remove::<String>(id));
            return None;
        }
        if enter || resp.lost_focus() {
            ui.data_mut(|d| d.remove::<String>(id));
            return parse_typed_value(&text, spec);
        }
        ui.data_mut(|d| d.insert_temp(id, text));
        return None;
    }
    let g = elided(ui, shown, font, color, 160.0);
    let pad = Vec2::new(6.0, 2.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(g.size() + 2.0 * pad, sense);
    let hover = anim(ui.ctx(), id.with("h"), enabled && resp.hovered(), 0.12);
    if hover > 0.0 {
        ui.painter().rect(rect, CornerRadius::same(6), alpha(surface_hi(), hover), Stroke::new(1.0_f32, alpha(border_hi(), hover)), StrokeKind::Inside);
    }
    ui.painter().galley(rect.min + pad, g, color);
    if enabled && resp.clicked() {
        ui.data_mut(|d| { d.insert_temp(id, raw.to_string()); d.insert_temp(id.with("select-all"), true); });
        ui.ctx().request_repaint();
    }
    if enabled { resp.on_hover_cursor(CursorIcon::Text).on_hover_text("Click to type a value"); }
    None
}

// ---------------------------------------------------------------- icons

#[derive(Clone, Copy)]
pub enum Icon { Close, Minimize, Plus, Trash, Folder, List, Monitor, Check }

pub fn icon(ui: &Ui, rect: Rect, which: Icon, color: Color32) {
    let p = ui.painter();
    let c = rect.center();
    let s = rect.width().min(rect.height()) / 2.0;
    let st = Stroke::new(1.4_f32, color);
    match which {
        Icon::Close => {
            let d = s * 0.62;
            p.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], st);
            p.line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], st);
        }
        Icon::Minimize => { p.line_segment([c + Vec2::new(-s * 0.7, 0.0), c + Vec2::new(s * 0.7, 0.0)], st); }
        Icon::Plus => {
            let st = Stroke::new(1.8_f32, color);
            p.line_segment([c + Vec2::new(-s * 0.7, 0.0), c + Vec2::new(s * 0.7, 0.0)], st);
            p.line_segment([c + Vec2::new(0.0, -s * 0.7), c + Vec2::new(0.0, s * 0.7)], st);
        }
        Icon::Trash => {
            let w = s * 0.62;
            p.line_segment([c + Vec2::new(-s * 0.85, -s * 0.5), c + Vec2::new(s * 0.85, -s * 0.5)], st);
            p.line_segment([c + Vec2::new(-s * 0.3, -s * 0.8), c + Vec2::new(s * 0.3, -s * 0.8)], st);
            let body = Rect::from_min_max(c + Vec2::new(-w, -s * 0.5), c + Vec2::new(w, s * 0.85));
            p.rect_stroke(body, CornerRadius::same(2), st, StrokeKind::Middle);
        }
        Icon::Folder => {
            let r = Rect::from_center_size(c + Vec2::new(0.0, s * 0.1), Vec2::new(s * 1.7, s * 1.25));
            p.rect_stroke(r, CornerRadius::same(2), st, StrokeKind::Middle);
            p.line_segment([r.left_top() + Vec2::new(0.0, s * 0.3), r.left_top() + Vec2::new(s * 0.75, s * 0.3)], st);
        }
        Icon::List => {
            for k in [-0.55f32, 0.0, 0.55] {
                p.circle_filled(c + Vec2::new(-s * 0.7, s * k), 1.3, color);
                p.line_segment([c + Vec2::new(-s * 0.35, s * k), c + Vec2::new(s * 0.85, s * k)], st);
            }
        }
        Icon::Monitor => {
            let r = Rect::from_center_size(c - Vec2::new(0.0, s * 0.15), Vec2::new(s * 1.7, s * 1.15));
            p.rect_stroke(r, CornerRadius::same(2), st, StrokeKind::Middle);
            p.line_segment([Pos2::new(c.x, r.bottom()), Pos2::new(c.x, r.bottom() + s * 0.35)], st);
            p.line_segment([Pos2::new(c.x - s * 0.45, r.bottom() + s * 0.4), Pos2::new(c.x + s * 0.45, r.bottom() + s * 0.4)], st);
        }
        Icon::Check => {
            let st = Stroke::new(1.8_f32, color);
            p.line_segment([c + Vec2::new(-s * 0.55, 0.0), c + Vec2::new(-s * 0.15, s * 0.42)], st);
            p.line_segment([c + Vec2::new(-s * 0.15, s * 0.42), c + Vec2::new(s * 0.6, -s * 0.42)], st);
        }
    }
}

// ---------------------------------------------------------------- buttons

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Primary, Ghost, Danger }

/// Hand-painted button: eased hover tint, press dip, focus-free, consistent 38px height.
#[allow(clippy::too_many_arguments)]
pub fn button(ui: &mut Ui, gfx: &Gfx, id_src: &str, text: &str, ic: Option<Icon>, kind: Kind, width: f32, enabled: bool) -> Response {
    let font = semi(13.0);
    let text_w = if text.is_empty() { 0.0 } else { elided(ui, text, font.clone(), text_color(), 1000.0).size().x };
    let content_w = text_w + if ic.is_some() { 16.0 + if text.is_empty() { 0.0 } else { S2 } } else { 0.0 };
    let w = if width > 0.0 { width } else { content_w + 2.0 * S4 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, CONTROL_H), sense);
    let id = Id::new(("btn", id_src));
    let hover = anim(ui.ctx(), id.with("h"), enabled && resp.hovered(), 0.14);
    let press = anim(ui.ctx(), id.with("p"), enabled && resp.is_pointer_button_down_on(), 0.08);
    let en = anim(ui.ctx(), id.with("e"), enabled, 0.2);
    let r = rect.shrink(press * 1.0);
    let cr = CornerRadius::same(RADIUS_SM);
    let opacity = 0.38 + 0.62 * en;
    let (fg, stroke) = match kind {
        Kind::Primary => {
            gradient(ui, &gfx.accent, r, cr, alpha(Color32::WHITE, opacity));
            if hover > 0.0 { ui.painter().rect_filled(r, cr, alpha(Color32::WHITE, 0.10 * hover)); }
            (alpha(Color32::WHITE, opacity), Stroke::new(1.0_f32, alpha(mix(accent_color(), Color32::WHITE, 0.25), 0.55 * opacity)))
        }
        Kind::Ghost => {
            ui.painter().rect_filled(r, cr, alpha(mix(surface(), surface_hi(), hover), opacity));
            (alpha(mix(muted(), text_color(), hover), opacity), Stroke::new(1.0_f32, alpha(mix(border(), border_hi(), hover), opacity)))
        }
        Kind::Danger => {
            ui.painter().rect_filled(r, cr, alpha(mix(DANGER, mix(DANGER, Color32::WHITE, 0.12), hover), opacity));
            (alpha(Color32::WHITE, opacity), Stroke::NONE)
        }
    };
    ui.painter().rect_stroke(r, cr, stroke, StrokeKind::Inside);
    let mut x = r.center().x - content_w / 2.0;
    if let Some(ic) = ic {
        icon(ui, Rect::from_center_size(Pos2::new(x + 8.0, r.center().y), Vec2::splat(16.0)), ic, fg);
        x += 16.0 + if text.is_empty() { 0.0 } else { S2 };
    }
    if !text.is_empty() {
        ui.painter().text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, text, font, fg);
    }
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

// ---------------------------------------------------------------- toggle switch

pub fn switch(ui: &mut Ui, gfx: &Gfx, id_src: &str, on: &mut bool, text: &str) -> bool {
    let font = semi(12.5);
    let text_w = elided(ui, text, font.clone(), text_color(), 400.0).size().x;
    let size = Vec2::new(S3 + 34.0 + S2 + text_w + S3 + 2.0, CONTROL_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let id = Id::new(("switch", id_src));
    let hover = anim(ui.ctx(), id.with("h"), resp.hovered(), 0.14);
    let t = anim(ui.ctx(), id.with("on"), *on, 0.22);
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(19), mix(surface(), surface_hi(), hover), Stroke::new(1.0_f32, mix(border(), border_hi(), hover)), StrokeKind::Inside);
    let track = Rect::from_min_size(Pos2::new(rect.left() + S3, rect.center().y - 10.0), Vec2::new(34.0, 20.0));
    paint_toggle(ui, gfx, track, t, hover, 1.0);
    ui.painter().text(Pos2::new(track.right() + S2, rect.center().y), Align2::LEFT_CENTER, text, font, mix(muted(), text_color(), t.max(hover)));
    let clicked = resp.clicked();
    resp.on_hover_cursor(CursorIcon::PointingHand);
    if clicked { *on = !*on; }
    clicked
}

/// The 34x20 track + knob used by every toggle. `t` = on-ness 0..1.
pub fn paint_toggle(ui: &Ui, gfx: &Gfx, track: Rect, t: f32, hover: f32, opacity: f32) {
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(10), alpha(field(), opacity));
    p.rect_stroke(track, CornerRadius::same(10), Stroke::new(1.0_f32, alpha(border_hi(), opacity)), StrokeKind::Inside);
    if t > 0.0 { gradient(ui, &gfx.accent, track, CornerRadius::same(10), alpha(Color32::WHITE, t * opacity)); }
    let knob_x = egui::lerp(track.left() + 10.0..=track.right() - 10.0, t);
    ui.painter().circle_filled(Pos2::new(knob_x, track.center().y), 7.0 + hover * 0.6, alpha(mix(muted(), Color32::WHITE, t), opacity));
}

/// Full-width settings row: title + description on the left, toggle on the right.
/// The whole row is clickable. Returns true when toggled.
#[allow(clippy::too_many_arguments)]
pub fn switch_row(ui: &mut Ui, gfx: &Gfx, id_src: &str, on: &mut bool, title: &str, desc: &str, enabled: bool) -> bool {
    let w = ui.available_width();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 58.0), sense);
    let id = Id::new(("switch-row", id_src));
    let hover = anim(ui.ctx(), id.with("h"), enabled && resp.hovered(), 0.14);
    let t = anim(ui.ctx(), id.with("on"), *on, 0.22);
    let en = anim(ui.ctx(), id.with("e"), enabled, 0.2);
    let op = 0.4 + 0.6 * en;
    if hover > 0.0 { ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_SM), alpha(surface_hi(), 0.6 * hover)); }
    let track = Rect::from_min_size(Pos2::new(rect.right() - S3 - 34.0, rect.center().y - 10.0), Vec2::new(34.0, 20.0));
    let text_w = track.left() - rect.left() - S3 - S4;
    paint_text(ui, Pos2::new(rect.left() + S3, rect.center().y - 9.0), Align2::LEFT_CENTER, title, semi(13.5), alpha(text_color(), op), text_w);
    paint_text(ui, Pos2::new(rect.left() + S3, rect.center().y + 10.0), Align2::LEFT_CENTER, desc, regular(12.0), alpha(muted(), op), text_w);
    paint_toggle(ui, gfx, track, t, hover, op);
    let clicked = enabled && resp.clicked();
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand); }
    if clicked { *on = !*on; }
    clicked
}

/// Thin divider between rows inside a card.
pub fn divider(ui: &mut Ui) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(1.0_f32, alpha(border(), 0.8)));
}

// ---------------------------------------------------------------- tabs

/// Text tabs with an eased sliding underline. Returns the newly picked tab.
pub fn tabs(ui: &mut Ui, id_src: &str, labels: &[&str], selected: usize) -> Option<usize> {
    let id = Id::new(("tabs", id_src));
    let font = semi(14.0);
    let pad = S4;
    let widths: Vec<f32> = labels.iter().map(|l| elided(ui, l, font.clone(), text_color(), 400.0).size().x + 2.0 * pad).collect();
    let total: f32 = widths.iter().sum::<f32>() + S1 * (labels.len().saturating_sub(1)) as f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, 40.0), Sense::hover());
    let mut x = rect.left();
    let mut lefts = Vec::with_capacity(labels.len());
    let mut picked = None;
    for (i, label) in labels.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(widths[i], rect.height()));
        lefts.push(x);
        let resp = ui.interact(r, id.with(i), Sense::click());
        let hover = anim(ui.ctx(), id.with(("h", i)), resp.hovered(), 0.12);
        let on = anim(ui.ctx(), id.with(("on", i)), i == selected, 0.2);
        if hover > 0.0 { ui.painter().rect_filled(r.shrink2(Vec2::new(2.0, 4.0)), CornerRadius::same(8), alpha(surface(), hover)); }
        let col = mix(mix(muted(), text_color(), hover * 0.5), text_color(), on);
        ui.painter().text(r.center() - Vec2::new(0.0, 1.0), Align2::CENTER_CENTER, label, font.clone(), col);
        if resp.clicked() && i != selected { picked = Some(i); }
        resp.on_hover_cursor(CursorIcon::PointingHand);
        x += widths[i] + S1;
    }
    let sel = selected.min(labels.len().saturating_sub(1));
    let ux = ease(ui.ctx(), id.with("ux"), lefts.get(sel).copied().unwrap_or(rect.left()) - rect.left(), 0.26);
    let uw = ease(ui.ctx(), id.with("uw"), widths.get(sel).copied().unwrap_or(0.0), 0.26);
    let line = Rect::from_min_size(Pos2::new(rect.left() + ux + pad * 0.75, rect.bottom() - 3.0), Vec2::new((uw - pad * 1.5).max(4.0), 3.0));
    gradient_line(ui, line);
    picked
}

fn gradient_line(ui: &Ui, r: Rect) {
    ui.painter().rect_filled(r, CornerRadius::same(2), accent_color());
}

// ---------------------------------------------------------------- slider

pub struct SliderSpec { pub min: f32, pub max: f32, pub step: f32, pub default: f32 }

/// Custom slider: gradient fill, eased handle that grows on hover, default-value tick,
/// double-click to reset. Returns the new value if the user changed it.
pub fn slider(ui: &mut Ui, gfx: &Gfx, id_src: &str, value: f32, spec: &SliderSpec, enabled: bool) -> Option<f32> {
    let w = ui.available_width();
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), sense);
    let id = Id::new(("slider", id_src));
    let rail = Rect::from_center_size(rect.center(), Vec2::new(w - 20.0, 6.0));
    let span = (spec.max - spec.min).max(f32::EPSILON);
    let mut out = None;
    if enabled {
        if resp.double_clicked() {
            out = Some(spec.default);
        } else if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((pos.x - rail.left()) / rail.width()).clamp(0.0, 1.0);
                let raw = spec.min + t * span;
                let v = ((raw / spec.step).round() * spec.step).clamp(spec.min, spec.max);
                if (v - value).abs() > spec.step * 0.25 { out = Some(v); }
            }
        }
    }
    let target = ((out.unwrap_or(value) - spec.min) / span).clamp(0.0, 1.0);
    let dragging = resp.dragged();
    // While dragging the handle follows the pointer exactly; otherwise it glides.
    let t = if dragging {
        ease_snap(ui.ctx(), id.with("pos"), target);
        target
    } else {
        ease(ui.ctx(), id.with("pos"), target, 0.18)
    };
    let hover = anim(ui.ctx(), id.with("h"), enabled && (resp.hovered() || dragging), 0.14);
    let active = anim(ui.ctx(), id.with("a"), dragging, 0.12);
    let en = anim(ui.ctx(), id.with("e"), enabled, 0.2);
    let op = 0.35 + 0.65 * en;
    let p = ui.painter();
    let cr = CornerRadius::same(3);
    p.rect_filled(rail, cr, field());
    p.rect_stroke(rail, cr, Stroke::new(1.0_f32, alpha(border_hi(), op)), StrokeKind::Outside);
    let dt = ((spec.default - spec.min) / span).clamp(0.0, 1.0);
    let dx = rail.left() + dt * rail.width();
    p.line_segment([Pos2::new(dx, rail.top() - 5.0), Pos2::new(dx, rail.bottom() + 5.0)], Stroke::new(1.5_f32, alpha(faint(), op)));
    let hx = rail.left() + t * rail.width();
    let fill = Rect::from_min_max(rail.min, Pos2::new(hx.max(rail.left() + 6.0), rail.max.y));
    gradient(ui, &gfx.accent, fill, cr, alpha(Color32::WHITE, op));
    let p = ui.painter();
    let c = Pos2::new(hx, rail.center().y);
    if active > 0.0 || hover > 0.0 {
        p.circle_filled(c, 9.0 + 6.0 * active.max(hover * 0.5), alpha(accent_color(), 0.18 * active.max(hover * 0.6) * op));
    }
    p.circle_filled(c, 8.0 + hover * 1.5, alpha(Color32::WHITE, op));
    p.circle_stroke(c, 8.0 + hover * 1.5, Stroke::new(2.0_f32, alpha(accent_color(), op)));
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand); }
    out
}

// ---------------------------------------------------------------- segmented control

pub fn segmented(ui: &mut Ui, id_src: &str, options: &[&str], selected: usize) -> Option<usize> {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::hover());
    let id = Id::new(("seg", id_src));
    let n = options.len().max(1) as f32;
    let inner = rect.shrink(4.0);
    let seg_w = inner.width() / n;
    let x = ease(ui.ctx(), id.with("x"), selected as f32, 0.24);
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(11), field(), Stroke::new(1.0_f32, border()), StrokeKind::Inside);
    let pill = Rect::from_min_size(Pos2::new(inner.left() + x * seg_w, inner.top()), Vec2::new(seg_w, inner.height()));
    p.rect(pill, CornerRadius::same(8), surface_hi(), Stroke::new(1.0_f32, alpha(accent_color(), 0.7)), StrokeKind::Inside);
    let mut picked = None;
    for (i, opt) in options.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(inner.left() + i as f32 * seg_w, inner.top()), Vec2::new(seg_w, inner.height()));
        let resp = ui.interact(r, id.with(i), Sense::click());
        let hover = anim(ui.ctx(), id.with(("h", i)), resp.hovered(), 0.12);
        let near = (1.0 - (x - i as f32).abs()).clamp(0.0, 1.0);
        let col = mix(mix(muted(), text_color(), hover * 0.6), text_color(), near);
        paint_text(ui, r.center(), Align2::CENTER_CENTER, opt, semi(12.5), col, seg_w - S2);
        if resp.clicked() && i != selected { picked = Some(i); }
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    picked
}

// ---------------------------------------------------------------- layout helpers

pub fn card<R>(ui: &mut Ui, pad: i8, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    egui::Frame::new()
        .fill(surface())
        .stroke(Stroke::new(1.0_f32, border()))
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::same(pad))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
}

pub fn section(ui: &mut Ui, title: &str, desc: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = S3;
        label(ui, title, semi(15.0), text_color());
        ui.add_space(0.0);
        label(ui, desc, regular(12.5), muted());
    });
    ui.add_space(S3);
}

/// Lays out `n` equal-width columns with a fixed gutter; every column gets an exact width.
pub fn columns(ui: &mut Ui, n: usize, gutter: f32, mut add: impl FnMut(&mut Ui, usize)) {
    let total = ui.available_width();
    let w = ((total - gutter * (n as f32 - 1.0)) / n as f32).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gutter;
        for i in 0..n {
            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(w);
                add(ui, i);
            });
        }
    });
}

pub fn text_field(ui: &mut Ui, id_src: &str, value: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .id(Id::new(("field", id_src)))
            .hint_text(egui::RichText::new(hint).color(faint()))
            .font(regular(13.5))
            .text_color(text_color())
            .margin(Margin::symmetric(12, 10))
            .desired_width(width - 24.0)
            .min_size(Vec2::new(width, CONTROL_H)),
    )
}

pub fn dot(ui: &Ui, center: Pos2, color: Color32, ripple: f32) {
    let p = ui.painter();
    if ripple > 0.0 && ripple < 1.0 {
        p.circle_stroke(center, 4.0 + 10.0 * ripple, Stroke::new(1.5_f32, alpha(color, 1.0 - ripple)));
    }
    p.circle_filled(center, 6.5, alpha(color, 0.18));
    p.circle_filled(center, 3.5, color);
}

pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = semi(11.5);
    let g = elided(ui, text, font, color, 400.0);
    let size = g.size() + Vec2::new(2.0 * S3, 2.0 * 6.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(255), alpha(color, 0.12), Stroke::new(1.0_f32, alpha(color, 0.35)), StrokeKind::Inside);
    p.galley(rect.center() - g.size() / 2.0, g, color);
    resp
}
