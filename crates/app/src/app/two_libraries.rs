//! Two DJs back to back: the library in two halves, each with its own
//! playlist, search and selected tracks.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::{Focus, RofLoxBoxApp, Source};
use crate::browser::Sort;
use crate::config::DeckSplit;
use crate::gui::{self as egui, Ui};

/// Where one DJ is in the library. The app has the first DJ's in its own
/// fields; the second's waits here and changes places with it while it is
/// drawn or used ([`RofLoxBoxApp::in_library`]).
pub struct OtherLibrary {
    source: Source,
    view: super::collection_view::Browsing,
    /// The playlist shown of each opened export.
    usb: HashMap<PathBuf, Option<usize>>,
    explorer: super::explorer_view::ExplorerView,
    search: String,
    selected: Option<u32>,
    selected_position: Option<usize>,
    range: Option<(usize, usize)>,
    marked: HashSet<usize>,
    focus: Focus,
    reveal_playlist: bool,
    reveal_selected: bool,
    only_missing: bool,
    // Of the settings, so that the first DJ's are the ones remembered.
    sort: Option<Sort>,
    use_collection: bool,
    library_root: Option<PathBuf>,
}

impl Default for OtherLibrary {
    fn default() -> Self {
        Self {
            source: Source::Collection,
            view: Default::default(),
            usb: HashMap::new(),
            explorer: Default::default(),
            search: String::new(),
            selected: None,
            selected_position: None,
            range: None,
            marked: HashSet::new(),
            focus: Focus::Tracks,
            reveal_playlist: false,
            reveal_selected: false,
            only_missing: false,
            sort: None,
            use_collection: true,
            library_root: None,
        }
    }
}

/// The two halves of the library, left to right.
pub const SIDES: usize = 2;

impl RofLoxBoxApp {
    /// Does something in one half of the library (0: the left one, and the
    /// only one unless two DJs play).
    pub(super) fn in_library<R>(&mut self, side: usize, act: impl FnOnce(&mut Self) -> R) -> R {
        if self.library_side == side {
            return act(self);
        }
        let before = std::mem::replace(&mut self.library_side, side);
        self.swap_libraries();
        let result = act(self);
        self.swap_libraries();
        self.library_side = before;
        // A setting saved meanwhile was the other DJ's.
        if self.config.saved_while_swapped.take() {
            self.config.save();
        }
        result
    }

    fn swap_libraries(&mut self) {
        use std::mem::swap;
        let other = &mut self.other_library;
        swap(&mut self.source, &mut other.source);
        self.collection_view.swap_browsing(&mut other.view);
        for library in &mut self.libraries {
            let theirs = other.usb.remove(&library.root).unwrap_or_default();
            let mine = std::mem::replace(&mut library.playlist, theirs);
            other.usb.insert(library.root.clone(), mine);
        }
        swap(&mut self.explorer, &mut other.explorer);
        swap(&mut self.search, &mut other.search);
        swap(&mut self.selected, &mut other.selected);
        swap(&mut self.selected_position, &mut other.selected_position);
        swap(&mut self.range, &mut other.range);
        swap(&mut self.marked, &mut other.marked);
        swap(&mut self.focus, &mut other.focus);
        swap(&mut self.reveal_playlist, &mut other.reveal_playlist);
        swap(&mut self.reveal_selected, &mut other.reveal_selected);
        swap(&mut self.missing_files.only, &mut other.only_missing);
        swap(&mut self.config.sort, &mut other.sort);
        swap(&mut self.config.use_collection, &mut other.use_collection);
        swap(&mut self.config.library_root, &mut other.library_root);
        self.config.library_swapped = !self.config.library_swapped;
        // A playlist or stick gone meanwhile.
        if self.collection_view.node.is_some_and(|n| self.collection.node(n).is_none()) {
            self.collection_view.node = None;
        }
        if let Source::Usb(root) = &self.source
            && !self.libraries.iter().any(|l| &l.root == root)
        {
            self.source = Source::Collection;
        }
    }

    /// The half of the library a DJ's controller works.
    pub(super) fn library_of(&self, dj: usize) -> usize {
        if !self.config.back_to_back {
            return 0;
        }
        self.config.library_sides[dj].min(SIDES - 1)
    }

    /// The half LOAD on `deck` takes the track from.
    pub(super) fn library_for_deck(&self, deck: usize) -> usize {
        self.library_of(self.config.dj_of(deck))
    }

    /// The decks the half being drawn loads into.
    pub(super) fn library_decks(&self) -> Vec<usize> {
        let shown = self.shown_decks();
        if !self.config.back_to_back {
            return shown;
        }
        decks_of(self.library_side, self.config.library_sides, self.config.deck_split)
    }

    /// Something for each half there is.
    pub(super) fn each_library(&mut self, mut act: impl FnMut(&mut Self)) {
        for side in 0..if self.config.back_to_back { SIDES } else { 1 } {
            self.in_library(side, &mut act);
        }
    }

    /// The library: one, or two side by side.
    pub(super) fn library_halves(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if !self.config.back_to_back {
            self.library_ui(ui, ctx);
            return;
        }
        const GAP: f32 = 12.0;
        let whole = ui.available_rect_before_wrap();
        let width = (whole.width() - GAP) / 2.0;
        for side in 0..SIDES {
            let left = whole.left() + side as f32 * (width + GAP);
            let rect = egui::Rect::from_min_size(
                egui::pos2(left, whole.top()),
                egui::vec2(width, whole.height()),
            );
            // The keys work the half clicked last.
            let pressed = ctx.input(|i| {
                i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
            });
            if pressed && ctx.layer_id_at(rect.center()).is_none_or(|l| l == ui.layer_id()) {
                self.keys_library = side;
            }
            let builder = egui::UiBuilder::new().id_salt(("library half", side)).max_rect(rect);
            let mut inside = ui.new_child(builder);
            inside.set_clip_rect(rect.intersect(ui.clip_rect()));
            self.in_library(side, |app| app.library_ui(&mut (&mut inside).into(), ctx));
        }
        let line = ui.visuals().widgets.noninteractive.bg_stroke;
        ui.painter().vline(whole.center().x, whole.y_range(), line);
        ui.allocate_rect(whole, egui::Sense::hover());
    }
}

/// The decks that load from a half of the library, given the half each DJ
/// works; one nobody works loads into any.
fn decks_of(side: usize, sides: [usize; 2], split: DeckSplit) -> Vec<usize> {
    let mut mine: Vec<usize> =
        (0..2).filter(|&dj| sides[dj] == side).flat_map(|dj| split.decks(dj)).collect();
    mine.sort_unstable();
    if mine.is_empty() { (0..super::DECKS).collect() } else { mine }
}

#[cfg(test)]
mod tests {
    use super::{DeckSplit, decks_of};

    #[test]
    fn a_half_loads_into_its_djs_decks() {
        let rows = DeckSplit::Rows;
        assert_eq!(decks_of(0, [0, 1], rows), [0, 1]);
        assert_eq!(decks_of(1, [0, 1], rows), [2, 3]);
        assert_eq!(decks_of(0, [1, 0], rows), [2, 3], "changed places");
        assert_eq!(decks_of(0, [0, 0], rows), [0, 1, 2, 3], "both on the left half");
        assert_eq!(decks_of(1, [0, 0], rows), [0, 1, 2, 3], "nobody's: with the mouse, any");
        assert_eq!(decks_of(0, [0, 1], DeckSplit::Columns), [0, 2]);
        assert_eq!(decks_of(1, [0, 1], DeckSplit::Columns), [1, 3]);
        assert_eq!(decks_of(0, [0, 0], DeckSplit::Columns), [0, 1, 2, 3]);
    }
}
