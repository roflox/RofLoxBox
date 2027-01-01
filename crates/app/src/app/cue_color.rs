//! Picking a cue's colour: on a track, in a menu over a hot cue's pad, a
//! memory cue's row or their markers on the waveform, and in the cue
//! templates.

use crate::gui::{Pop as _};
use crate::gui::{
    self as egui, Color32, Popup, PopupAnchor, PopupCloseBehavior, Pos2, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, vec2,
};

use super::RofLoxBoxApp;
use crate::lang::{fill, keep, tr};
use crate::rekordbox_db::{HOT_CUE_COLORS, MEMORY_COLORS};
use crate::rekordbox_save::{nearest_hot_cue_color, nearest_memory_color};

/// A cue on a deck.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum CueRef {
    /// By its slot.
    Hot(usize),
    /// A memory cue or loop, by its start.
    Memory(f64),
}

/// The cue whose colour menu is open.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Picking {
    pub deck: usize,
    pub cue: CueRef,
    /// Where it was opened: the menu stays there while the track plays on.
    pub at: Pos2,
}

/// The colours a hot cue can have in rekordbox too, so it looks the same
/// everywhere. `now` is marked, or the one it is saved as there.
fn hot_cue_palette(ui: &mut Ui, now: Color32) -> Option<Color32> {
    palette(ui, &HOT_CUE_COLORS, 7, nearest_hot_cue_color([now.r(), now.g(), now.b()]))
}

/// The eight a memory cue can have; `now` is marked, if it has one.
fn memory_palette(ui: &mut Ui, now: Option<Color32>) -> Option<Color32> {
    let colors: Vec<_> = (1..).zip(MEMORY_COLORS).collect();
    let marked = now.map_or(0, |c| nearest_memory_color([c.r(), c.g(), c.b()]));
    palette(ui, &colors, 4, marked)
}

/// Numbered colours to pick from, `marked` outlined.
fn palette(ui: &mut Ui, colors: &[(i64, [u8; 3])], columns: usize, marked: i64) -> Option<Color32> {
    const SIZE: f32 = 24.0;
    let mut picked = None;
    for row in colors.chunks(columns) {
        ui.horizontal(|ui| {
            for &(number, [r, g, b]) in row {
                let color = Color32::from_rgb(r, g, b);
                let (rect, response) = ui.allocate_exact_size(vec2(SIZE, SIZE), Sense::click());
                ui.painter().rect_filled(rect, crate::skin::corner(4.0), color);
                if number == marked || response.hovered() {
                    let edge = Stroke::new(2.0_f32, ui.visuals().strong_text_color());
                    ui.painter().rect_stroke(rect, crate::skin::corner(4.0), edge, StrokeKind::Outside);
                }
                if response.clicked() {
                    picked = Some(color);
                    ui.close();
                }
            }
        });
    }
    picked
}

/// A button in the colour it sets.
pub(super) fn color_button(ui: &mut Ui, [r, g, b]: &mut [u8; 3]) -> Response {
    let now = Color32::from_rgb(*r, *g, *b);
    let (button, picked) = palette_button(ui, now, |ui| hot_cue_palette(ui, now));
    if let Some(color) = picked {
        [*r, *g, *b] = [color.r(), color.g(), color.b()];
    }
    button
}

/// The same for memory cues, which can also have none.
pub(super) fn memory_color_button(ui: &mut Ui, color: &mut Option<[u8; 3]>) -> Response {
    let now = color.map(|[r, g, b]| Color32::from_rgb(r, g, b));
    let (button, picked) = palette_button(ui, now.unwrap_or(crate::waveform::MEMORY_CUE), |ui| {
        let picked = memory_palette(ui, now).map(|c| Some([c.r(), c.g(), c.b()]));
        if ui.selectable_label(now.is_none(), tr("No color")).clicked() {
            ui.close();
            return Some(None);
        }
        picked
    });
    if let Some(picked) = picked {
        *color = picked;
    }
    button
}

/// A button filled with `now` that opens `palette`; what was picked there.
fn palette_button<T>(
    ui: &mut Ui,
    now: Color32,
    palette: impl FnOnce(&mut Ui) -> Option<T>,
) -> (Response, Option<T>) {
    let button = ui.add(egui::Button::new(keep!("")).fill(now).min_size(vec2(36.0, 18.0)));
    let picked = Popup::from_toggle_button_response(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .pop(palette);
    (button, picked.and_then(|p| p.inner))
}

impl RofLoxBoxApp {
    /// The colour menu of the cue it was opened on; call every frame.
    pub(super) fn cue_color_menu(&mut self, ctx: &egui::Context) {
        let Some(picking) = self.cue_color else { return };
        let deck = &mut self.decks[picking.deck];
        // Gone with its track, or deleted.
        let now = match picking.cue {
            CueRef::Hot(slot) => deck.hot_cue_color(slot),
            CueRef::Memory(start) => deck.memory_color(start),
        };
        let Some(now) = now else {
            self.cue_color = None;
            return;
        };
        let mut open = true;
        // One for each cue, so a click on another cue opens that one's rather
        // than only closing this one.
        let cue = match picking.cue {
            CueRef::Hot(slot) => (true, slot as u64),
            CueRef::Memory(start) => (false, start.to_bits()),
        };
        let id = egui::Id::new(("cue color", picking.deck, cue));
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        let picked = Popup::new(id, ctx.clone(), PopupAnchor::Position(picking.at), layer)
            .open_bool(&mut open)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .pop(|ui| match picking.cue {
                CueRef::Hot(slot) => {
                    let letter = char::from(b'A' + slot as u8);
                    ui.label(RichText::new(fill(tr("Color of hot cue {}"), &[&letter])).strong());
                    hot_cue_palette(ui, now)
                }
                CueRef::Memory(_) => {
                    ui.label(RichText::new(tr("Color of this memory cue")).strong());
                    memory_palette(ui, Some(now))
                }
            });
        if let Some(color) = picked.and_then(|p| p.inner) {
            match picking.cue {
                CueRef::Hot(slot) => deck.set_hot_cue_color(slot, color),
                CueRef::Memory(start) => deck.set_memory_color(start, color),
            }
        }
        if !open {
            self.cue_color = None;
        }
    }
}
