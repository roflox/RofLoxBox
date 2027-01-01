//! The Keyboard page of Settings: the shortcut presets as cards, a picture
//! of the keyboard with what each key does, and the list of functions.

use std::collections::BTreeMap;

use super::{Binding, Combo, KeyboardMixer, Mods, effective, effective_edit, no_keys, rows};
use crate::app::linked_views;
use crate::config::{Config, Preferences};
use crate::gui::{
    self as egui, Align2, Color32, FontId, Key, Rect, Response, RichText, Sense, Show as _, Stroke, StrokeKind, Ui,
    Worded as _, Write as _, pos2, vec2,
};
use crate::lang::{Text, data, fill, keep, tr};
use crate::presets::{KeyBase, KeysRef, Link, NAME_CHARS};

/// The keyboard: each row's indent and keys with their widths, in keys.
type Row = (f32, &'static [(Key, f32)]);
const KEYS: [Row; 5] = [
    (
        0.0,
        &[
            (Key::Backtick, 1.0),
            (Key::Num1, 1.0),
            (Key::Num2, 1.0),
            (Key::Num3, 1.0),
            (Key::Num4, 1.0),
            (Key::Num5, 1.0),
            (Key::Num6, 1.0),
            (Key::Num7, 1.0),
            (Key::Num8, 1.0),
            (Key::Num9, 1.0),
            (Key::Num0, 1.0),
            (Key::Minus, 1.0),
            (Key::Equals, 1.0),
        ],
    ),
    (
        0.5,
        &[
            (Key::Q, 1.0),
            (Key::W, 1.0),
            (Key::E, 1.0),
            (Key::R, 1.0),
            (Key::T, 1.0),
            (Key::Y, 1.0),
            (Key::U, 1.0),
            (Key::I, 1.0),
            (Key::O, 1.0),
            (Key::P, 1.0),
            (Key::OpenBracket, 1.0),
            (Key::CloseBracket, 1.0),
        ],
    ),
    (
        0.75,
        &[
            (Key::A, 1.0),
            (Key::S, 1.0),
            (Key::D, 1.0),
            (Key::F, 1.0),
            (Key::G, 1.0),
            (Key::H, 1.0),
            (Key::J, 1.0),
            (Key::K, 1.0),
            (Key::L, 1.0),
            (Key::Semicolon, 1.0),
            (Key::Quote, 1.0),
            (Key::Enter, 1.25),
        ],
    ),
    (
        1.25,
        &[
            (Key::Z, 1.0),
            (Key::X, 1.0),
            (Key::C, 1.0),
            (Key::V, 1.0),
            (Key::B, 1.0),
            (Key::N, 1.0),
            (Key::M, 1.0),
            (Key::Comma, 1.0),
            (Key::Period, 1.0),
            (Key::Slash, 1.0),
        ],
    ),
    (
        3.0,
        &[
            (Key::Space, 5.0),
            (Key::ArrowLeft, 1.0),
            (Key::ArrowUp, 1.0),
            (Key::ArrowDown, 1.0),
            (Key::ArrowRight, 1.0),
        ],
    ),
];
/// The widest row, in keys.
const WIDEST: f32 = 13.0;

/// Where the keys go in `area`, `gap` apart.
fn placed(area: Rect, gap: f32) -> impl Iterator<Item = (Key, Rect)> {
    let unit = vec2(area.width() / WIDEST, area.height() / KEYS.len() as f32);
    KEYS.iter().enumerate().flat_map(move |(line, (indent, keys))| {
        let mut x = area.left() + indent * unit.x;
        keys.iter().map(move |&(key, width)| {
            let at = pos2(x, area.top() + line as f32 * unit.y);
            x += width * unit.x;
            (key, Rect::from_min_size(at, vec2(width * unit.x - gap, unit.y - gap)))
        })
    })
}

/// A binding's color: its deck's, or a gray for what is no deck's.
fn color(binding: &Binding) -> Color32 {
    binding.side.map_or_else(|| crate::skin::gray(120), crate::skin::deck)
}

/// A shortcut preset to choose: its keys, with the name below.
fn card(ui: &mut Ui, name: Text, bindings: &[Binding], chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(122.0, 72.0), Sense::click());
    let painter = ui.painter_at(rect.expand(1.0));
    let face = Rect::from_min_size(rect.min, vec2(rect.width(), 52.0)).shrink(2.0);
    let dark = ui.visuals().dark_mode;
    let edge = match (chosen, response.hovered()) {
        (true, _) => Stroke::new(2.0_f32, crate::skin::accent()),
        (false, true) => Stroke::new(1.0_f32, crate::skin::gray(120)),
        _ => Stroke::new(1.0_f32, crate::skin::gray(if dark { 60 } else { 175 })),
    };
    let back = crate::skin::gray(if dark { 20 } else { 236 });
    painter.rect(face, crate::skin::corner(3.0), back, edge, StrokeKind::Middle);
    for (key, at) in placed(face.shrink(6.0), 1.5) {
        // Plain keys bright, ones with Shift and the like dim.
        let on = |plain: bool| {
            bindings.iter().find(|b| b.combo.is_some_and(|c| c.key == key && (c.mods == Mods::PLAIN) == plain))
        };
        let fill = match (on(true), on(false)) {
            (Some(binding), _) => color(binding),
            (None, Some(binding)) => color(binding).gamma_multiply(0.35),
            (None, None) => crate::skin::gray(if dark { 45 } else { 210 }),
        };
        painter.rect_filled(at, crate::skin::corner(1.0), fill);
    }
    let ink = if chosen { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
    let font = FontId::proportional(12.0);
    let wide = painter.one_line(name.clone(), font.clone(), ink).size().x > rect.width();
    let (x, align) =
        if wide { (rect.left(), Align2::LEFT_BOTTOM) } else { (rect.center().x, Align2::CENTER_BOTTOM) };
    painter.write(pos2(x, rect.bottom()), align, name, font, ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What is said under the presets, and whether deleting was asked for.
#[derive(Default)]
pub(super) struct Page {
    note: Option<Text>,
    deleting: bool,
    /// The name being typed for a preset: of which, and the text.
    naming: Option<(String, String)>,
    /// A preset was just made: its name is next to type.
    name_it: bool,
    /// The modifiers the picture shows, besides ones held.
    mods: Option<Mods>,
}

impl KeyboardMixer {
    /// Draws the page; returns whether anything changed there. New keys
    /// arrive through `read`.
    pub(in crate::app) fn prefs_ui(&mut self, ui: &mut Ui, config: &mut Config) -> bool {
        let mut changed = ui
            .horizontal(|ui| {
                let changed =
                    ui.checkbox(&mut config.prefs.keyboard_mixing, tr("Mix with the keyboard")).changed();
                crate::widgets::help(ui, tr("Click, then press a key. Esc cancels, Delete clears."));
                changed
            })
            .inner;
        ui.add_space(6.0);
        changed |= self.presets(ui, config);
        self.follow(&config.prefs);
        ui.add_space(8.0);
        self.picture(ui);
        ui.add_space(8.0);
        self.list(ui);
        changed
    }

    /// The cards, and what can be done with the chosen one.
    fn presets(&mut self, ui: &mut Ui, config: &mut Config) -> bool {
        let before = config.prefs.keys.clone();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for keys in config.prefs.all_keys() {
                let (base, moved) = config.prefs.keys_of(&keys);
                let card = card(ui, keys.label(), &effective(base, moved), keys == before);
                let about = match &keys {
                    KeysRef::App(base) => base.about(),
                    KeysRef::Own(_) => fill(tr("Your own, made from {}"), &[&base.label()]),
                };
                if card.on_hover_text(about).clicked() {
                    config.prefs.keys = keys;
                }
            }
        });
        ui.add_space(2.0);
        if let KeysRef::Own(name) = config.prefs.keys.clone() {
            changed |= self.own_preset(ui, config, &name);
        }
        ui.horizontal_wrapped(|ui| {
            ui.menu_button(tr("New preset"), |ui| {
                let prefs = &mut config.prefs;
                for base in KeyBase::ALL {
                    let choice = ui.button(fill(tr("With the keys of {}"), &[&base.label()]));
                    if choice.on_hover_text(base.about()).clicked() {
                        prefs.new_keys(base, BTreeMap::new());
                    }
                }
                // (A copy of the app's is one of the two above.)
                if matches!(prefs.keys, KeysRef::Own(_))
                    && prefs.keys == before
                    && ui.button(fill(tr("Copy of {}"), &[&before.label()])).clicked()
                {
                    prefs.copy_keys();
                }
                if ui.button(tr("Without any keys")).clicked() {
                    prefs.new_keys(KeyBase::Performance, no_keys());
                }
                self.page.name_it = prefs.keys != before;
            });
            if ui.button(tr("Import…")).on_hover_text(tr("Adds shortcuts from a file")).clicked()
                && let Some(path) =
                    rfd::FileDialog::new().add_filter(tr("RofLoxBox shortcuts"), &["toml"]).pick_file()
            {
                self.page.note = config
                    .prefs
                    .import_keys(&path)
                    .err()
                    .map(|err| fill(tr("Not imported: {}"), &[&crate::lang::why(&err)]));
            }
            let name = config.prefs.keys.label();
            let hover = tr("Saves the chosen shortcuts as a file to share");
            if ui.button(tr("Export…")).on_hover_text(hover).clicked() {
                let file = crate::own_skins::file_name(&name, |_| false).replacen("Skin", "Shortcuts", 1);
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{file}.toml"))
                    .add_filter(tr("RofLoxBox shortcuts"), &["toml"])
                    .save_file()
                {
                    self.page.note = Some(match config.prefs.export_keys(&path) {
                        Ok(()) => fill(tr("Exported {}"), &[&name]),
                        Err(err) => fill(tr("Not exported: {}"), &[&crate::lang::why(&err)]),
                    });
                }
            }
            changed |= linked_views(ui, config, &Link::Keys(config.prefs.keys.clone()));
        });
        if let Some(note) = &self.page.note {
            ui.label(RichText::new(note.clone()).small());
        }
        if config.prefs.keys != before {
            self.page.deleting = false;
            self.capturing = None;
            changed = true;
        }
        changed
    }

    /// The name of one's own preset, putting its keys back, and deleting it.
    fn own_preset(&mut self, ui: &mut Ui, config: &mut Config, name: &str) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Name"));
            let typed = self.page.naming.take().filter(|(of, _)| of == name);
            let mut text = typed.map_or_else(|| name.to_owned(), |(_, text)| text);
            let field = ui.add(egui::TextEdit::singleline(&mut text).char_limit(NAME_CHARS).desired_width(160.0));
            if std::mem::take(&mut self.page.name_it) {
                field.request_focus();
            }
            if field.has_focus() {
                self.page.naming = Some((name.to_owned(), text));
            } else if field.lost_focus() && text != name {
                changed = config.rename_keys(name, &text);
                self.page.note = (!changed).then(|| tr("That name is taken, or empty."));
            }
            let (preset, _) = config.prefs.keys_to_change();
            let back = egui::Button::new(fill(tr("All keys as in {}"), &[&preset.base.label()]));
            if ui.add_enabled(!preset.keys.is_empty(), back).clicked() {
                preset.keys.clear();
                changed = true;
            }
            if !self.page.deleting {
                self.page.deleting = ui.button(tr("Delete")).clicked();
                return;
            }
            ui.label(fill(tr("Delete {}?"), &[&data(name.to_owned())]));
            if ui.button(tr("Delete it")).clicked() {
                config.delete_keys(name);
                self.page.deleting = false;
                changed = true;
            }
            if ui.button(tr("Cancel")).clicked() {
                self.page.deleting = false;
            }
        });
        changed
    }

    /// The keyboard with what its keys do, alone or with the modifiers held
    /// or clicked. Clicking a key searches the list for it.
    fn picture(&mut self, ui: &mut Ui) {
        let mut mods = self.page.mods.unwrap_or(Mods::PLAIN);
        let held = ui.input(|i| Mods::of(i.modifiers));
        ui.horizontal(|ui| {
            let (command, alt) = if cfg!(target_os = "macos") {
                (keep!("Cmd"), keep!("Option"))
            } else {
                (keep!("Ctrl"), keep!("Alt"))
            };
            let chip = |ui: &mut Ui, on: &mut bool, held: bool, name: Text| {
                if ui.selectable_label(*on || held, name).clicked() {
                    *on = !*on;
                }
            };
            ui.label(RichText::new(tr("With")).weak());
            chip(ui, &mut mods.shift, held.shift, keep!("Shift"));
            chip(ui, &mut mods.command, held.command, command);
            if cfg!(target_os = "macos") {
                chip(ui, &mut mods.control, held.control, keep!("Ctrl"));
            }
            chip(ui, &mut mods.alt, held.alt, alt);
            ui.add_space(12.0);
            for (side, name) in [tr("Left deck"), tr("Right deck")].into_iter().enumerate() {
                let (swatch, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().rect_filled(swatch, crate::skin::corner(2.0), crate::skin::deck(side));
                ui.label(RichText::new(name).small());
            }
        });
        self.page.mods = Some(mods);
        let mods = Mods {
            shift: mods.shift || held.shift,
            command: mods.command || held.command,
            control: mods.control || held.control,
            alt: mods.alt || held.alt,
        };
        let dark = ui.visuals().dark_mode;
        let width = ui.available_width().clamp(480.0, 680.0);
        let (area, _) = ui.allocate_exact_size(vec2(width, 5.0 * 47.0), Sense::hover());
        let searching = !self.search.trim().is_empty();
        let mut clicked = None;
        for (key, rect) in placed(area, 3.0) {
            let binding = self.bindings.iter().find(|b| b.combo == Some(Combo { key, mods }));
            let response = ui.interact(rect, ui.id().with(("key", key)), Sense::click());
            let found = searching && binding.is_some_and(|b| b.found(&self.search));
            let strength = if searching && !found { 0.25 } else if response.hovered() { 0.85 } else { 0.6 };
            let plain = crate::skin::gray(if dark { 38 } else { 215 });
            let fill_color = binding.map_or(plain, |b| blend(plain, color(b), strength));
            let edge = if found {
                Stroke::new(2.0_f32, ui.visuals().strong_text_color())
            } else {
                Stroke::new(1.0_f32, crate::skin::gray(if dark { 62 } else { 180 }))
            };
            let painter = ui.painter_at(rect.expand(1.0));
            painter.rect(rect, crate::skin::corner(4.0), fill_color, edge, StrokeKind::Inside);
            let ink = if crate::own_skins::lightness(fill_color) > 140.0 { Color32::BLACK } else { Color32::WHITE };
            let weak = ink.gamma_multiply(if binding.is_some() { 0.8 } else { 0.45 });
            let label = data(key.symbol_or_name().to_owned());
            painter.write(rect.min + vec2(4.0, 2.0), Align2::LEFT_TOP, label, FontId::proportional(10.0), weak);
            if let Some(binding) = binding {
                let inside = Rect::from_min_max(rect.min + vec2(3.0, 13.0), rect.max - vec2(2.0, 1.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inside));
                child.set_clip_rect(inside.intersect(ui.clip_rect()));
                let text = RichText::new(binding.label()).size(8.5).color(ink);
                child.add(egui::Label::new(text).selectable(false).wrap());
            }
            // Everything the key does, with any modifiers.
            let all: Vec<Text> = self
                .bindings
                .iter()
                .filter_map(|b| Some((b.combo.filter(|c| c.key == key)?, b)))
                .map(|(combo, b)| keep!("{}: {}", combo.label(), b.title()))
                .collect();
            let hover = if all.is_empty() { tr("Nothing on this key") } else { Text::join(all, "\n") };
            if response.on_hover_text(hover).clicked() {
                clicked = Some(key.symbol_or_name());
            }
        }
        if let Some(key) = clicked {
            self.search = if self.search == key { String::new() } else { key.to_owned() };
        }
    }

    /// The functions with their keys, or the ones searched for.
    fn list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(keep!("🔍"));
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .worded(tr("Search functions, or type a key"))
                    .desired_width(260.0),
            );
            if !self.search.is_empty()
                && ui.small_button(keep!("✖")).on_hover_text(tr("Clear the search")).clicked()
            {
                self.search.clear();
            }
        });
        ui.add_space(6.0);
        // One waiting for its key stays, whatever is searched for.
        let capturing = self.capturing.clone();
        let shown = |b: &Binding| b.found(&self.search) || capturing.as_ref() == Some(&b.id());
        let mut found = rows(&self.bindings);
        found.retain(|(left, right)| shown(left) || right.is_some_and(shown));
        let edit: Vec<&Binding> = self.edit.iter().filter(|b| shown(b)).collect();
        if found.is_empty() && edit.is_empty() {
            ui.label(tr("No function or key found."));
            return;
        }
        egui::Grid::new("keyboard keys").num_columns(3).striped(true).spacing([24.0, 3.0]).show_in(ui, |ui| {
            ui.label(RichText::new(tr("Function")).strong());
            ui.label(RichText::new(tr("Left deck")).strong());
            ui.label(RichText::new(tr("Right deck")).strong());
            ui.end_row();
            let mut section = None;
            for (binding, right) in found {
                if section != Some(binding.section) {
                    section = Some(binding.section);
                    ui.end_row();
                    ui.label(RichText::new(binding.section.tr()).strong().size(14.0));
                    ui.end_row();
                }
                ui.label(binding.label());
                key_button(ui, binding, &mut self.capturing);
                if let Some(right) = right {
                    key_button(ui, right, &mut self.capturing);
                }
                ui.end_row();
            }
        });
        if edit.is_empty() {
            return;
        }
        ui.add_space(10.0);
        ui.label(RichText::new(tr("EDIT mode")).strong());
        egui::Grid::new("edit keys").num_columns(2).striped(true).spacing([24.0, 3.0]).show_in(ui, |ui| {
            for binding in edit {
                ui.label(binding.label());
                key_button(ui, binding, &mut self.capturing);
                ui.end_row();
            }
        });
    }

    /// Takes the shortcuts in use, if they aren't the ones it has: a view
    /// preset may have brought others.
    pub(super) fn follow(&mut self, prefs: &Preferences) {
        let (base, keys) = prefs.keys_of(&prefs.keys);
        if (base, keys) != (self.base, &self.changes) {
            self.bindings = effective(base, keys);
            self.edit = effective_edit(keys);
            (self.base, self.changes) = (base, keys.clone());
        }
    }
}

/// `much` of `over` on `under`.
fn blend(under: Color32, over: Color32, much: f32) -> Color32 {
    let part = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * much).round() as u8;
    Color32::from_rgb(part(under.r(), over.r()), part(under.g(), over.g()), part(under.b(), over.b()))
}

/// A key of the list: click to give it a new one.
fn key_button(ui: &mut Ui, binding: &Binding, capturing: &mut Option<String>) {
    let id = binding.id();
    let waiting = capturing.as_ref() == Some(&id);
    let text = match binding.combo {
        _ if waiting => tr("Press a key…"),
        Some(combo) => combo.label(),
        None => data("—".to_owned()),
    };
    if ui.selectable_label(waiting, text).clicked() {
        *capturing = (!waiting).then_some(id);
    }
}
