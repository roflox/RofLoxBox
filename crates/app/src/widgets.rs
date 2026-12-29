//! Mixer controls in the style of a DJ mixer: rotary knobs, faders with a
//! cap, segmented level meters.

use crate::gui::{Pop as _, Show as _, Write as _};
use crate::lang::{Text, data, keep, tr};
use std::f32::consts::PI;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::gui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

const BODY: Color32 = Color32::from_rgb(34, 34, 38);
const RIM: Color32 = Color32::from_rgb(70, 70, 76);
const TRACK: Color32 = Color32::from_rgb(55, 55, 60);
/// Knobs turn through 270°, from lower left to lower right.
const SWEEP: f32 = 1.5 * PI;
const START: f32 = 0.75 * PI;

/// How far scrolling over a knob turns it (Settings → Mixer), as
/// `f32` bits; 1.0 turns a knob through its whole range in 200 points of
/// scrolling, about four wheel notches.
static KNOB_SCROLL: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
/// The same for faders (Preferences → Mixer): 0.4 by default.
static FADER_SCROLL: AtomicU32 = AtomicU32::new(0x3ecc_cccd); // 0.4

/// Sets how far scrolling over a knob turns it; 0 turns scrolling off.
pub fn set_knob_scroll(sensitivity: f32) {
    KNOB_SCROLL.store(sensitivity.max(0.0).to_bits(), Ordering::Relaxed);
}

/// Sets how far scrolling over a fader moves it; 0 turns scrolling off.
pub fn set_fader_scroll(sensitivity: f32) {
    FADER_SCROLL.store(sensitivity.max(0.0).to_bits(), Ordering::Relaxed);
}

/// A rotary knob. Drag up/down or scroll over it to turn (hold Shift for
/// fine control); double-click returns to `default`. With `bipolar`, the value arc starts
/// at the center (EQ, filter) instead of the minimum.
pub fn knob(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    label: Text,
    bipolar: bool,
    diameter: f32,
) -> Response {
    let size = vec2(diameter + 6.0, diameter + 14.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let (min, max) = (*range.start(), *range.end());
    if response.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let per_pixel = (max - min) / if fine { 600.0 } else { 150.0 };
        let new = (*value - response.drag_delta().y * per_pixel).clamp(min, max);
        if new != *value {
            *value = new;
            response.mark_changed();
        }
    }
    let sensitivity = f32::from_bits(KNOB_SCROLL.load(Ordering::Relaxed));
    if response.hovered() && sensitivity > 0.0 {
        let (delta, fine) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
        // Shift turns a wheel's vertical scroll into horizontal on some systems.
        let delta = if delta.y != 0.0 { delta.y } else { delta.x };
        if delta != 0.0 {
            // The knob takes the scroll, so a list or panel around it stays put.
            ui.input_mut(|i| {
                i.smooth_scroll_delta = Vec2::ZERO;
                i.raw_scroll_delta = Vec2::ZERO;
            });
            let per_point = (max - min) * sensitivity / if fine { 800.0 } else { 200.0 };
            let new = (*value + delta * per_point).clamp(min, max);
            if new != *value {
                *value = new;
                response.mark_changed();
            }
        }
    }
    if response.double_clicked() && *value != default {
        *value = default;
        response.mark_changed();
    }
    let response = response.on_hover_cursor(CursorIcon::ResizeVertical);

    let painter = ui.painter_at(rect.expand(2.0));
    let center = pos2(rect.center().x, rect.top() + diameter / 2.0 + 2.0);
    let radius = diameter / 2.0;
    let angle_of = |v: f32| START + (v - min) / (max - min) * SWEEP;
    let arc = |from: f32, to: f32, r: f32, stroke: Stroke| {
        let steps = ((to - from).abs() / 0.08).ceil().max(2.0) as usize;
        let points: Vec<_> = (0..=steps)
            .map(|i| {
                let a = from + (to - from) * i as f32 / steps as f32;
                center + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        painter.add(Shape::line(points, stroke));
    };

    arc(START, START + SWEEP, radius + 2.5, Stroke::new(2.0_f32, crate::skin::tint(TRACK)));
    let origin = if bipolar { angle_of((min + max) / 2.0) } else { START };
    let current = angle_of(*value);
    if (current - origin).abs() > 0.01 {
        arc(origin.min(current), origin.max(current), radius + 2.5, Stroke::new(2.5_f32, crate::skin::knob()));
    }
    painter.circle(center, radius - 1.0, crate::skin::tint(BODY), Stroke::new(1.5_f32, crate::skin::tint(RIM)));
    let tip = center + vec2(current.cos(), current.sin()) * (radius - 3.0);
    painter.line_segment(
        [center + vec2(current.cos(), current.sin()) * (radius * 0.25), tip],
        Stroke::new(2.5_f32, Color32::WHITE),
    );
    painter.write(
        pos2(rect.center().x, rect.bottom() - 1.0),
        Align2::CENTER_BOTTOM,
        label,
        FontId::proportional(9.5),
        ui.visuals().text_color(),
    );
    response
}

/// macOS "natural" scrolling hands over the wheel the other way round; faders
/// should still go up when you scroll up, like rekordbox's. Asked of the system
/// once (on if the setting was never changed).
fn natural_scrolling() -> bool {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        static NATURAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *NATURAL.get_or_init(|| {
            std::process::Command::new("defaults")
                .args(["read", "-g", "com.apple.swipescrolldirection"])
                .output()
                .map_or(true, |out| String::from_utf8_lossy(&out.stdout).trim() != "0")
        })
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    false
}

/// The mouse wheel over a fader as a share of its whole range (the fader
/// sensitivity in Preferences; Shift for fine). The widget takes the scroll, so a list or
/// panel around it stays put. 0.0 when the pointer is elsewhere.
fn wheel_share(ui: &Ui, response: &Response) -> f32 {
    let sensitivity = f32::from_bits(FADER_SCROLL.load(Ordering::Relaxed));
    if !response.hovered() || sensitivity <= 0.0 {
        return 0.0;
    }
    let (delta, fine) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
    // Shift turns a wheel's vertical scroll into horizontal on some systems.
    let delta = if delta.y != 0.0 { delta.y } else { delta.x };
    if delta == 0.0 {
        return 0.0;
    }
    ui.input_mut(|i| {
        i.smooth_scroll_delta = Vec2::ZERO;
        i.raw_scroll_delta = Vec2::ZERO;
    });
    let share = delta * sensitivity / if fine { 800.0 } else { 200.0 };
    if natural_scrolling() { -share } else { share }
}

/// A vertical fader with a cap, 0.0 (bottom) … 1.0 (top).
pub fn fader(ui: &mut Ui, value: &mut f32, height: f32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(26.0, height), Sense::click_and_drag());
    let cap = vec2(24.0, 12.0);
    let travel = rect.height() - cap.y;
    if let Some(pointer) = response.interact_pointer_pos()
        && (response.dragged() || response.clicked())
    {
        let new = (1.0 - (pointer.y - rect.top() - cap.y / 2.0) / travel).clamp(0.0, 1.0);
        if new != *value {
            *value = new;
            response.mark_changed();
        }
    }
    let new = (*value + wheel_share(ui, &response)).clamp(0.0, 1.0);
    if new != *value {
        *value = new;
        response.mark_changed();
    }
    let painter = ui.painter_at(rect.expand(1.0));
    let slot = Rect::from_center_size(rect.center(), vec2(4.0, travel));
    painter.rect_filled(slot, crate::skin::corner(2.0), crate::skin::gray(12));
    for i in 0..=10 {
        let y = slot.top() + slot.height() * i as f32 / 10.0;
        painter.line_segment(
            [pos2(rect.left(), y), pos2(rect.left() + 5.0, y)],
            Stroke::new(1.0_f32, crate::skin::gray(70)),
        );
    }
    let y = rect.top() + (1.0 - *value) * travel;
    let cap_rect = Rect::from_min_size(pos2(rect.center().x - cap.x / 2.0, y), cap);
    painter.rect_filled(cap_rect, crate::skin::corner(2.0), crate::skin::gray(200));
    painter.rect_stroke(
        cap_rect,
        crate::skin::corner(2.0),
        Stroke::new(1.0_f32, crate::skin::gray(90)),
        StrokeKind::Inside,
    );
    painter.line_segment(
        [
            pos2(cap_rect.left() + 2.0, cap_rect.center().y),
            pos2(cap_rect.right() - 2.0, cap_rect.center().y),
        ],
        Stroke::new(1.5_f32, crate::skin::gray(40)),
    );
    response.on_hover_cursor(CursorIcon::ResizeVertical)
}

/// A horizontal crossfader, −1.0 (left) … 1.0 (right). Double-click centers it.
pub fn crossfader(ui: &mut Ui, value: &mut f32, width: f32) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click_and_drag());
    let cap = vec2(14.0, 24.0);
    let travel = rect.width() - cap.x;
    if let Some(pointer) = response.interact_pointer_pos()
        && response.dragged()
    {
        let new = ((pointer.x - rect.left() - cap.x / 2.0) / travel * 2.0 - 1.0).clamp(-1.0, 1.0);
        if new != *value {
            *value = new;
            response.mark_changed();
        }
    }
    if response.double_clicked() && *value != 0.0 {
        *value = 0.0;
        response.mark_changed();
    }
    let new = (*value + 2.0 * wheel_share(ui, &response)).clamp(-1.0, 1.0);
    if new != *value {
        *value = new;
        response.mark_changed();
    }
    let painter = ui.painter_at(rect.expand(1.0));
    let slot = Rect::from_center_size(rect.center(), vec2(travel, 4.0));
    painter.rect_filled(slot, crate::skin::corner(2.0), crate::skin::gray(12));
    painter.line_segment(
        [pos2(rect.center().x, rect.top()), pos2(rect.center().x, rect.top() + 4.0)],
        Stroke::new(1.0_f32, crate::skin::gray(90)),
    );
    let x = rect.left() + (*value + 1.0) / 2.0 * travel;
    let cap_rect = Rect::from_min_size(pos2(x, rect.center().y - cap.y / 2.0), cap);
    painter.rect_filled(cap_rect, crate::skin::corner(2.0), crate::skin::gray(200));
    painter.line_segment(
        [
            pos2(cap_rect.center().x, cap_rect.top() + 2.0),
            pos2(cap_rect.center().x, cap_rect.bottom() - 2.0),
        ],
        Stroke::new(1.5_f32, crate::skin::gray(40)),
    );
    response.on_hover_cursor(CursorIcon::ResizeHorizontal)
}

/// A segmented level meter (green, yellow, red), `level` 0.0–1.0+.
pub fn meter(ui: &mut Ui, level: f32, size: Vec2) {
    const SEGMENTS: usize = 15;
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let gap = 1.5;
    let h = (rect.height() - gap * (SEGMENTS as f32 - 1.0)) / SEGMENTS as f32;
    let lit = (level.clamp(0.0, 1.0) * SEGMENTS as f32).round() as usize;
    for i in 0..SEGMENTS {
        let bottom = rect.bottom() - i as f32 * (h + gap);
        let segment = Rect::from_min_max(pos2(rect.left(), bottom - h), pos2(rect.right(), bottom));
        let color = match i {
            i if i >= SEGMENTS - 2 => Color32::from_rgb(235, 50, 40),
            i if i >= SEGMENTS - 5 => Color32::from_rgb(240, 200, 40),
            _ => Color32::from_rgb(60, 210, 90),
        };
        painter.rect_filled(segment, 1.0, if i < lit { color } else { color.gamma_multiply(0.15) });
    }
}

/// A rekordbox-style button: flat dark body with a thin outline; when `on`,
/// outline and text light up in `accent`.
pub fn lit_button(ui: &mut Ui, label: Text, on: bool, accent: Color32) -> Response {
    lit_button_sized(ui, label, on, accent, 12.0, 10.0)
}

/// [`lit_button`] with a given text size and horizontal padding, for rows of
/// many small buttons.
pub fn lit_button_sized(
    ui: &mut Ui,
    label: Text,
    on: bool,
    accent: Color32,
    text_size: f32,
    padding: f32,
) -> Response {
    let font = FontId::proportional(text_size);
    let width =
        ui.painter().one_line(label.clone(), font.clone(), Color32::WHITE).size().x;
    let height = (text_size + 8.0).max(ui.spacing().interact_size.y);
    let size = vec2((width + padding).max(height), height);
    let (rect, response) = ui.allocate_at_least(size, Sense::click());
    paint_lit_button(ui, rect, &response, label, on, accent, font);
    response
}

/// A lit button filling the place it is given, its text as large as fits.
pub fn lit_button_filling(ui: &mut Ui, label: Text, on: bool, accent: Color32) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(ui.available_size(), Sense::click());
    let usual = (rect.height() * 0.6).clamp(8.0, 12.0);
    let font = FontId::proportional(usual);
    let width = ui.painter().one_line(label.clone(), font, Color32::WHITE).size().x;
    let fit = ((rect.width() - 4.0) / width.max(1.0)).min(1.0);
    let font = FontId::proportional((usual * fit).max(6.0));
    paint_lit_button(ui, rect, &response, label, on, accent, font);
    response
}

fn paint_lit_button(
    ui: &Ui,
    rect: Rect,
    response: &Response,
    label: Text,
    on: bool,
    accent: Color32,
    font: FontId,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let enabled = ui.is_enabled();
    let hovered = response.hovered() && enabled;
    let pressed = response.is_pointer_button_down_on() && enabled;
    let visuals = ui.visuals();
    let state = match (pressed, hovered) {
        (true, _) => &visuals.widgets.active,
        (false, true) => &visuals.widgets.hovered,
        _ => &visuals.widgets.inactive,
    };
    let fill = if on { accent.gamma_multiply(0.25) } else { state.bg_fill };
    let outline = if on { accent } else { state.bg_stroke.color };
    let text = if !enabled {
        visuals.weak_text_color()
    } else if on {
        accent.lerp_to_gamma(visuals.strong_text_color(), 0.35)
    } else {
        visuals.text_color()
    };
    let painter = ui.painter();
    let outline = Stroke::new(1.0_f32, outline);
    painter.rect(rect, crate::skin::corner(3.0), fill, outline, StrokeKind::Inside);
    painter.write(rect.center(), Align2::CENTER_CENTER, label, font, text);
}

/// What a round transport button shows.
pub enum RoundIcon {
    Text(Text),
    Play,
    Pause,
}

/// The round CUE / PLAY buttons of a CDJ (square with square corners): a
/// coloured ring that fills when lit.
/// Senses drags too: egui stops treating a press held longer than 0.8 s as a
/// click, and a held CUE must keep counting as held.
pub fn round_button(
    ui: &mut Ui,
    icon: RoundIcon,
    accent: Color32,
    lit: bool,
    diameter: f32,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(diameter, diameter), Sense::click_and_drag());
    if ui.is_rect_visible(rect) {
        let enabled = ui.is_enabled();
        let hovered = response.hovered() && enabled;
        let center = rect.center();
        let radius = diameter / 2.0 - 1.5;
        let fill = if lit {
            accent.gamma_multiply(0.55)
        } else if hovered {
            ui.visuals().widgets.hovered.bg_fill
        } else {
            ui.visuals().widgets.inactive.bg_fill
        };
        let ring = if !enabled {
            crate::skin::gray(70)
        } else if hovered && !lit {
            accent.lerp_to_gamma(Color32::WHITE, 0.25)
        } else {
            accent
        };
        let mark = if !enabled {
            crate::skin::gray(90)
        } else if lit {
            ui.visuals().strong_text_color()
        } else {
            accent
        };
        let painter = ui.painter();
        let ring = Stroke::new(2.5_f32, ring);
        if crate::skin::square() {
            let area = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
            painter.rect(area, 0.0, fill, ring, StrokeKind::Middle);
        } else {
            painter.circle(center, radius, fill, ring);
        }
        let s = radius * 0.42;
        match icon {
            RoundIcon::Text(text) => {
                painter.write(
                    center,
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(radius * 0.55),
                    mark,
                );
            }
            RoundIcon::Play => {
                let points = vec![
                    pos2(center.x - s * 0.7, center.y - s),
                    pos2(center.x - s * 0.7, center.y + s),
                    pos2(center.x + s, center.y),
                ];
                painter.add(Shape::convex_polygon(points, mark, Stroke::NONE));
            }
            RoundIcon::Pause => {
                let bar = vec2(s * 0.45, s * 1.9);
                for dx in [-s * 0.45, s * 0.45] {
                    painter.rect_filled(
                        Rect::from_center_size(pos2(center.x + dx, center.y), bar),
                        1.0,
                        mark,
                    );
                }
            }
        }
    }
    response
}

/// Dark, flat look in the spirit of rekordbox's performance screen, or its
/// light version, or whichever the system uses; text at `text_scale`
/// percent.
pub fn apply_theme(ctx: &crate::gui::Context, prefs: &crate::config::Preferences) {
    use crate::config::Theme;
    let (theme, text_scale) = (prefs.theme, prefs.text_scale);
    crate::skin::set(prefs.chosen_skin(), prefs.corners);
    use crate::gui::ThemePreference;
    // Both looks are set; egui picks one, following the system for System.
    ctx.set_visuals_of(crate::gui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(crate::gui::Theme::Light, visuals(false));
    ctx.set_theme(match theme {
        Theme::Dark => ThemePreference::Dark,
        Theme::Light => ThemePreference::Light,
        Theme::System => ThemePreference::System,
    });
    let scale = text_scale.clamp(50, 300) as f32 / 100.0;
    let normal = crate::gui::Style::default().text_styles;
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = vec2(5.0, 2.0);
        // Labels are not text to select; no I-beam cursor over the library.
        style.interaction.selectable_labels = false;
        style.text_styles = normal
            .iter()
            .map(|(name, font)| (name.clone(), FontId::new(font.size * scale, font.family.clone())))
            .collect();
    });
}

fn visuals(dark: bool) -> crate::gui::Visuals {
    use crate::gui::Visuals;
    use crate::skin::gray;
    let corner = CornerRadius::from(crate::skin::corner(3.0));
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    if dark {
        v.panel_fill = gray(20);
        v.window_fill = gray(26);
        v.extreme_bg_color = gray(12);
        v.faint_bg_color = gray(27);
        v.window_stroke = Stroke::new(1.0_f32, gray(55));
    } else {
        v.panel_fill = gray(236);
        v.window_fill = gray(246);
        v.extreme_bg_color = gray(252);
        v.faint_bg_color = gray(226);
        v.window_stroke = Stroke::new(1.0_f32, gray(180));
    }
    if crate::skin::on_black() {
        let panel = gray(if dark { 30 } else { 236 });
        v.panel_fill = panel;
        v.faint_bg_color = panel;
    }
    v.selection.bg_fill = crate::skin::now().selection(dark);
    let on_it = if crate::own_skins::lightness(v.selection.bg_fill) > 140.0 { Color32::BLACK } else { Color32::WHITE };
    v.selection.stroke = Stroke::new(1.0_f32, on_it);
    v.window_corner_radius = CornerRadius::from(crate::skin::corner(6.0));
    v.menu_corner_radius = v.window_corner_radius;
    let shades = if dark {
        [(32, 60), (44, 100), (58, 120), (40, 90)]
    } else {
        [(222, 175), (208, 140), (192, 120), (214, 150)]
    };
    let widgets = [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ];
    for (widget, (fill, outline)) in widgets.into_iter().zip(shades) {
        widget.corner_radius = corner;
        widget.bg_fill = gray(fill);
        widget.weak_bg_fill = gray(fill);
        widget.bg_stroke = Stroke::new(1.0_f32, gray(outline));
        widget.expansion = 0.0;
    }
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, gray(if dark { 195 } else { 40 }));
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, gray(if dark { 45 } else { 200 }));
    v.widgets.noninteractive.corner_radius = corner;
    v
}

/// A skin to choose: its background, buttons, a knob and the decks' colors,
/// with the name below.
pub fn skin_card(ui: &mut Ui, skin: crate::skin::Skin, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(96.0, 74.0), Sense::click());
    let dark = ui.visuals().dark_mode;
    let shade = |on_dark, on_light| skin.tint(Color32::from_gray(if dark { on_dark } else { on_light }));
    let painter = ui.painter();
    let face = Rect::from_min_size(rect.min, vec2(rect.width(), 54.0)).shrink(2.0);
    let edge = match (chosen, response.hovered()) {
        (true, _) => Stroke::new(2.0_f32, skin.accent()),
        (false, true) => Stroke::new(1.0_f32, shade(120, 120)),
        _ => Stroke::new(1.0_f32, shade(60, 175)),
    };
    let radius = crate::skin::corner(3.0);
    let back = if skin.colors().on_black { shade(0, 200) } else { shade(20, 236) };
    painter.rect(face, radius, back, edge, StrokeKind::Middle);
    let inside = face.shrink(8.0);
    for deck in 0..4 {
        let place = inside.min + vec2(deck as f32 * 12.0, 0.0);
        painter.rect_filled(Rect::from_min_size(place, vec2(9.0, 16.0)), radius.min(3.0), skin.deck(deck));
    }
    let button = |x: f32, width: f32, fill: Color32| {
        let place = pos2(inside.left() + x, inside.bottom() - 12.0);
        painter.rect_filled(Rect::from_min_size(place, vec2(width, 12.0)), radius, fill);
    };
    button(0.0, 21.0, skin.accent());
    button(24.0, 21.0, shade(58, 192));
    let knob = pos2(inside.right() - 13.0, inside.center().y);
    painter.circle(knob, 11.0, shade(35, 208), Stroke::new(2.0_f32, skin.knob()));
    painter.line_segment([knob, knob + vec2(6.0, -6.0)], Stroke::new(2.0_f32, shade(230, 40)));
    let color = if chosen { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
    // A long name of someone's own skin ends at the card's edge.
    let name = skin.name();
    let (x, align) = if name.chars().count() > 14 {
        (rect.left(), Align2::LEFT_BOTTOM)
    } else {
        (rect.center().x, Align2::CENTER_BOTTOM)
    };
    ui.painter_at(rect).write(
        pos2(x, rect.bottom()),
        align,
        name,
        FontId::proportional(12.0),
        color,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A small triangle for folders: pointing right when closed, down when
/// open. Returns the click response.
pub fn disclosure(ui: &mut Ui, open: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
    let c = rect.center();
    let s = 4.0;
    let points = if open {
        vec![pos2(c.x - s, c.y - s * 0.6), pos2(c.x + s, c.y - s * 0.6), pos2(c.x, c.y + s * 0.8)]
    } else {
        vec![pos2(c.x - s * 0.6, c.y - s), pos2(c.x - s * 0.6, c.y + s), pos2(c.x + s * 0.8, c.y)]
    };
    let visuals = ui.visuals();
    let color = if response.hovered() { visuals.strong_text_color() } else { visuals.text_color() };
    ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
    response
}

/// A small round "?" that shows `text` when hovered, or (clicked) in a
/// popup that stays until a click elsewhere.
pub fn help(ui: &mut Ui, text: Text) -> Response {
    let size = ui.text_style_height(&crate::gui::TextStyle::Body).max(14.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let visuals = ui.style().interact(&response);
    let color = if response.hovered() { visuals.fg_stroke.color } else { ui.visuals().weak_text_color() };
    let painter = ui.painter();
    painter.circle_stroke(rect.center(), size * 0.45, crate::gui::Stroke::new(1.0_f32, color));
    painter.write(
        rect.center(),
        crate::gui::Align2::CENTER_CENTER,
        keep!("?"),
        crate::gui::FontId::proportional(size * 0.7),
        color,
    );
    let popup = crate::gui::Popup::from_toggle_button_response(&response).pop(|ui| {
        ui.set_max_width(320.0);
        ui.label(&text);
    });
    if popup.is_some() {
        return response;
    }
    response.on_hover_cursor(crate::gui::CursorIcon::PointingHand).on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        ui.label(text);
    })
}

/// A shell command in monospace with a Copy button next to it.
pub fn command(ui: &mut Ui, command: &str) {
    ui.horizontal(|ui| {
        crate::gui::Frame::new()
            .fill(ui.visuals().extreme_bg_color)
            .corner_radius(crate::skin::corner(3.0))
            .inner_margin(crate::gui::Margin::symmetric(6, 2))
            .show_in(ui, |ui| {
                ui.add(crate::gui::Label::new(crate::gui::RichText::new(data(command.to_owned())).monospace()).wrap());
            });
        let id = ui.id().with(("copied", command));
        let now = ui.input(|i| i.time);
        let copied_at: Option<f64> = ui.ctx().data(|d| d.get_temp(id));
        let recent = copied_at.is_some_and(|t| now - t < 1.5);
        let label = if recent { tr("Copied") } else { tr("Copy") };
        if ui.small_button(label).on_hover_text(tr("Copy to the clipboard")).clicked() {
            ui.ctx().copy_text(command.to_owned());
            ui.ctx().data_mut(|d| d.insert_temp(id, now));
        }
        if recent {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
    });
}

/// A name being typed (a playlist's, a folder's): it takes the keyboard
/// the moment it shows, with the whole name selected (typing replaces it,
/// Enter keeps it), and scrolls into view. Done when it `lost_focus()`.
pub fn name_field(
    ui: &mut crate::gui::Ui,
    text: &mut String,
    width: f32,
) -> crate::gui::Response {
    let output = crate::gui::TextEdit::singleline(text).desired_width(width).show(ui);
    let response = crate::gui::Response::from(output.response);
    // Asked for only while it has none: asked for again after Enter, it
    // would never lose it, and the name never be set.
    if !response.has_focus() && !response.lost_focus() {
        response.request_focus();
        let mut state = output.state;
        let all = crate::gui::text::CCursorRange::select_all(&output.galley);
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), response.id);
        response.scroll_to_me(Some(crate::gui::Align::Center));
    }
    response
}

/// While something is dragged (tracks, playlists, files from the file
/// manager), the scrolling list `ui` is in scrolls under it: by the mouse
/// wheel (which egui leaves alone during a drag) and by itself while the
/// pointer is held near its top or bottom edge (or just past it), faster
/// the closer it is.
pub fn scroll_while_dragging(ui: &crate::gui::Ui) {
    use crate::gui::{DragAndDrop, vec2};
    const EDGE: f32 = 36.0;
    const FASTEST: f32 = 1200.0; // points per second, right at the edge
    let ctx = ui.ctx();
    let dragging_widget = ctx.dragged_id().is_some();
    if !dragging_widget && !DragAndDrop::has_any_payload(ctx) {
        return;
    }
    let Some(pointer) = ctx.pointer_hover_pos() else { return };
    let area = ui.clip_rect();
    // Also just past its edges (over a header, or held above it): scrolling
    // at full speed there.
    if !area.expand2(vec2(0.0, EDGE)).contains(pointer) {
        return;
    }
    let (wheel, dt) = ctx.input(|i| (i.smooth_scroll_delta, i.stable_dt.min(0.1)));
    // egui scrolls by the wheel itself unless a widget is being dragged.
    let mut delta = if dragging_widget { wheel } else { crate::gui::Vec2::ZERO };
    let near = |distance: f32| ((EDGE - distance) / EDGE).clamp(0.0, 1.0) * FASTEST * dt;
    delta.y += near(pointer.y - area.top()) - near(area.bottom() - pointer.y);
    if delta != vec2(0.0, 0.0) {
        ui.scroll_with_delta(delta);
        ctx.request_repaint();
    }
}

/// What of type `P` was dropped on `response` this frame. Unlike egui's
/// `dnd_release_payload`, it leaves a drag of another type alone (that one
/// takes whatever is dragged, dropping what isn't a `P`).
pub fn dropped<P: std::any::Any + Send + Sync>(
    response: &crate::gui::Response,
) -> Option<std::sync::Arc<P>> {
    crate::gui::DragAndDrop::has_payload_of_type::<P>(&response.ctx)
        .then(|| response.dnd_release_payload::<P>())
        .flatten()
}

#[cfg(test)]
mod wheel_tests {
    use super::*;
    use crate::gui as egui;
    use crate::gui::ShowOn as _;

    /// Scrolling over a fader and the crossfader moves them; elsewhere nothing moves.
    #[test]
    fn wheel_moves_faders_under_the_pointer() {
        let ctx = egui::Context::default();
        let (mut vol, mut cross) = (0.5_f32, 0.0_f32);
        let run = |ctx: &egui::Context, pointer: egui::Pos2, scroll: f32, vol: &mut f32, cross: &mut f32| {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0)));
            input.events.push(egui::Event::PointerMoved(pointer));
            input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, scroll),
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show_in(ctx, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    fader(ui, vol, 100.0); // at (8, 8)..(34, 108)
                    crossfader(ui, cross, 200.0); // below it
                });
            });
        };
        for _ in 0..5 {
            run(&ctx, pos2(20.0, 50.0), 40.0, &mut vol, &mut cross);
        }
        assert!(vol > 0.5, "fader moved up: {vol}");
        assert_eq!(cross, 0.0);
        let before = vol;
        for _ in 0..5 {
            run(&ctx, pos2(300.0, 300.0), 40.0, &mut vol, &mut cross);
        }
        assert_eq!(vol, before, "pointer elsewhere");
        for _ in 0..5 {
            run(&ctx, pos2(100.0, 120.0), 40.0, &mut vol, &mut cross);
        }
        assert!(cross > 0.0, "crossfader moved: {cross}");
    }
}
