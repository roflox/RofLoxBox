//! Picking a hot cue's colour: on a track, in a menu over its pad or its
//! flag on the waveform, and in the cue templates.

use crate::gui::{Pop as _};
use crate::gui::{
    self as egui, Color32, Popup, PopupAnchor, PopupCloseBehavior, Pos2, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, vec2,
};

use super::RofLoxBoxApp;
use crate::lang::{fill, keep, tr};
use crate::rekordbox_db::HOT_CUE_COLORS;
use crate::rekordbox_save::nearest_hot_cue_color;

/// The hot cue whose colour menu is open.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Picking {
    pub deck: usize,
    pub slot: usize,
    /// Where it was opened: the menu stays there while the track plays on.
    pub at: Pos2,
}

/// The colours a hot cue can have in rekordbox too, so it looks the same
/// everywhere. `now` is marked, or the one it is saved as there.
fn palette(ui: &mut Ui, now: Color32) -> Option<Color32> {
    const COLUMNS: usize = 7;
    const SIZE: f32 = 24.0;
    let marked = nearest_hot_cue_color([now.r(), now.g(), now.b()]);
    let mut picked = None;
    for row in HOT_CUE_COLORS.chunks(COLUMNS) {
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
    let button = ui.add(egui::Button::new(keep!("")).fill(now).min_size(vec2(36.0, 18.0)));
    let picked = Popup::from_toggle_button_response(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .pop(|ui| palette(ui, now));
    if let Some(color) = picked.and_then(|p| p.inner) {
        [*r, *g, *b] = [color.r(), color.g(), color.b()];
    }
    button
}

impl RofLoxBoxApp {
    /// The colour menu of the hot cue it was opened on; call every frame.
    pub(super) fn cue_color_menu(&mut self, ctx: &egui::Context) {
        let Some(picking) = self.cue_color else { return };
        let deck = &mut self.decks[picking.deck];
        // Gone with its track, or deleted.
        let Some(now) = deck.hot_cue_color(picking.slot) else {
            self.cue_color = None;
            return;
        };
        let mut open = true;
        // One for each cue, so a click on another cue opens that one's rather
        // than only closing this one.
        let id = egui::Id::new(("hot cue color", picking.deck, picking.slot));
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        let picked = Popup::new(id, ctx.clone(), PopupAnchor::Position(picking.at), layer)
            .open_bool(&mut open)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .pop(|ui| {
                let letter = char::from(b'A' + picking.slot as u8);
                ui.label(RichText::new(fill(tr("Color of hot cue {}"), &[&letter])).strong());
                palette(ui, now)
            });
        if let Some(color) = picked.and_then(|p| p.inner) {
            deck.set_hot_cue_color(picking.slot, color);
        }
        if !open {
            self.cue_color = None;
        }
    }
}
