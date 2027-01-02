//! How large each section of a deck can be, for [`crate::panes`], and how
//! its buttons go in lines.

use std::ops::Range;

use super::deck_view::{base, ring_size};
use crate::gui::{Rect, pos2, vec2};
use crate::layout::{DeckElement, DeckLayout, Section};
use crate::panes::Needs;

/// Around a section's controls, inside its panel.
pub(super) const PAD: f32 = 5.0;
/// Between controls.
pub(super) const GAP: f32 = 4.0;
/// A section's name above its buttons.
pub(super) const TITLE: f32 = 13.0;
/// A small button's width ("16", "◀"): the narrowest, and the usual one.
/// Wider ones are a multiple of it ([`units`]).
const UNIT: (f32, f32) = (23.0, 34.0);
/// A line of buttons: the lowest, the usual, the highest.
pub(super) const LINE: [f32; 3] = [20.0, 28.0, 46.0];
/// A track bar narrower than this has its texts in three lines.
pub(super) const NARROW_TRACK: f32 = 330.0;

/// The track with its title and BPM in big, on four lines.
pub(super) const BIG_TRACK: f32 = 92.0;

pub(super) struct Sizes<'a> {
    pub layout: &'a DeckLayout,
    /// The whole-track waveform keeps its height in a low deck.
    pub keep_overview: bool,
    /// A controller works the deck: CUE and Play are the first to go.
    pub controller: bool,
}

/// The controls of a section that are shown.
pub(super) fn shown(layout: &DeckLayout, section: Section) -> Vec<DeckElement> {
    section.elements().iter().copied().filter(|e| layout.is_shown(*e)).collect()
}

/// How many small buttons wide a control of a button section is.
pub(super) fn units(element: DeckElement) -> f32 {
    use DeckElement as E;
    match element {
        E::LoopInOut => 4.8,
        E::LoopResize | E::MemoryCall => 2.0,
        E::BeatLoops => 4.0,
        E::BeatJump => 6.0,
        E::MemorySet => 4.4,
        E::KeyShift => 3.0,
        E::KeySyncTap => 4.2,
        // One button: by its text.
        _ => (super::deck_view::toggle_label(element).chars().count() as f32 * 0.27 + 0.4).max(1.0),
    }
}

/// How many lines controls take when a small button is `unit` wide.
fn lines_needed(units: &[f32], width: f32, unit: f32) -> usize {
    let (mut lines, mut used) = (1, 0.0);
    for size in units.iter().map(|u| u * unit) {
        if used > 0.0 && used + base(GAP) + size > width + 0.1 {
            lines += 1;
            used = size;
        } else {
            used += size + if used > 0.0 { base(GAP) } else { 0.0 };
        }
    }
    lines
}

/// `units` in `lines` lines at most, as even as they get, in order.
fn in_lines(units: &[f32], lines: usize) -> Vec<Range<usize>> {
    let greedy = |most: f32| {
        let mut out: Vec<Range<usize>> = Vec::new();
        let mut used = f32::INFINITY;
        for (i, unit) in units.iter().enumerate() {
            match out.last_mut() {
                Some(line) if used + unit <= most + 0.01 => {
                    line.end = i + 1;
                    used += unit;
                }
                _ => {
                    out.push(i..i + 1);
                    used = *unit;
                }
            }
        }
        out
    };
    let widest = units.iter().copied().fold(0.0, f32::max);
    let mut sums: Vec<f32> = (0..units.len())
        .flat_map(|from| (from + 1..=units.len()).map(move |to| from..to))
        .map(|range| units[range].iter().sum::<f32>())
        .filter(|sum| *sum >= widest)
        .collect();
    sums.sort_by(f32::total_cmp);
    sums.into_iter().map(greedy).find(|l| l.len() <= lines.max(1)).unwrap_or_default()
}

/// How wide a small button should be: `own`, at their own size, buttons get
/// narrower before they go in another line.
fn wanted_unit(own: bool) -> f32 {
    base(if own { UNIT.0 } else { UNIT.1 })
}

/// The lines a button section's controls go in, in this much room: as few
/// as it takes, more where there is the height for wider buttons.
pub(super) fn button_lines(elements: &[DeckElement], own: bool, width: f32, height: f32) -> Vec<Range<usize>> {
    let units: Vec<f32> = elements.iter().map(|e| units(*e)).collect();
    let fewest = lines_needed(&units, width, base(UNIT.0));
    let wanted = lines_needed(&units, width, wanted_unit(own));
    let fit = ((height + base(GAP)) / base(LINE[0] + 4.0 + GAP)) as usize;
    in_lines(&units, wanted.min(fit).max(fewest))
}

fn buttons_height(elements: &[DeckElement], own: bool, title: bool, width: f32) -> [f32; 3] {
    let units: Vec<f32> = elements.iter().map(|e| units(*e)).collect();
    let inner = width - 2.0 * base(PAD);
    let fewest = lines_needed(&units, inner, base(UNIT.0)) as f32;
    let wanted = lines_needed(&units, inner, wanted_unit(own)) as f32;
    // The beat loops can go in two lines.
    let most = wanted + if elements.contains(&DeckElement::BeatLoops) { 1.0 } else { 0.0 };
    let title = if title { TITLE } else { 0.0 };
    let of = |lines: f32, line: f32| base(lines * line + (lines - 1.0) * GAP + 2.0 * PAD);
    [of(fewest, LINE[0]), of(wanted, LINE[1]) + base(title), of(most, LINE[2]) + base(title)]
}

impl Needs for Sizes<'_> {
    fn width(&self, section: Section) -> (f32, f32) {
        let (least, most) = self.any_width(section);
        if self.layout.filled { (least, most) } else { (least, most.min(self.own_width(section)).max(least)) }
    }

    fn height(&self, section: Section, width: f32) -> [f32; 3] {
        let [least, usual, most] = self.any_height(section, width);
        // At their own size: no higher than usual.
        [least, usual, if self.layout.filled { most } else { usual }]
    }

    fn goes_first(&self, section: Section) -> bool {
        section == Section::Play && self.controller
    }

    fn grows(&self, section: Section, across: bool) -> bool {
        match section {
            Section::Track | Section::Overview => across || self.layout.filled,
            Section::Pads => across || self.layout.filled,
            Section::Waveform => true,
            Section::CueList => !across,
            Section::Tempo => self.layout.filled,
            _ => false,
        }
    }

    fn fills(&self) -> bool {
        self.layout.filled
    }
}

impl Sizes<'_> {
    /// The part of `rect` a section takes at its own size.
    pub fn own_size(&self, section: Section, rect: Rect, mirror: bool, sized: &[(Section, bool)]) -> Rect {
        if self.layout.filled || matches!(
            section,
            Section::Track | Section::Overview | Section::Waveform | Section::CueList | Section::Space(..)
        ) {
            return rect;
        }
        // What was dragged to a size has it.
        let own = |across| !sized.contains(&(section, across));
        let wide = section == Section::Functions && self.layout.stacked.contains(&section);
        let width = if own(true) && !wide { rect.width().min(self.own_width(section)) } else { rect.width() };
        let height = if own(false) { rect.height().min(self.height(section, width)[1]) } else { rect.height() };
        // Against the outside, which is the other one on a mirrored deck.
        let left = if mirror { rect.right() - width } else { rect.left() };
        Rect::from_min_size(pos2(left, rect.top()), vec2(width, height))
    }

    fn play_stacked(&self) -> bool {
        self.layout.stacked.contains(&Section::Play)
    }

    pub fn jump_stacked(&self) -> bool {
        self.layout.stacked.contains(&Section::Jump)
    }

    fn own_width(&self, section: Section) -> f32 {
        let pads = 2.0 * base(PAD);
        match section {
            Section::Track | Section::Overview | Section::Waveform => f32::INFINITY,
            Section::CueList => base(270.0),
            Section::Jump if self.jump_stacked() => base(74.0) + pads,
            Section::Pads => base(440.0) + pads,
            Section::Play if self.play_stacked() => base(62.0) + pads,
            Section::Play => base(62.0 * 2.0 + GAP) + pads,
            Section::Tempo | Section::Fader => f32::INFINITY,
            _ => {
                let units: Vec<f32> = shown(self.layout, section).into_iter().map(units).collect();
                base(units.iter().sum::<f32>() * UNIT.1 + GAP * units.len() as f32) + pads
            }
        }
    }

    fn any_width(&self, section: Section) -> (f32, f32) {
        let shown = shown(self.layout, section);
        let pads = 2.0 * base(PAD);
        match section {
            Section::Track => (150.0, f32::INFINITY),
            Section::Overview | Section::Waveform => (110.0, f32::INFINITY),
            Section::CueList => (base(190.0), base(330.0)),
            Section::Jump if self.jump_stacked() => (base(62.0) + pads, base(90.0) + pads),
            Section::Play if self.play_stacked() => (base(40.0) + pads, base(76.0) + pads),
            Section::Play => (base(40.0) + pads, base(96.0) * shown.len() as f32 + pads),
            Section::Pads => (base(170.0) + pads, f32::INFINITY),
            Section::Tempo => (base(64.0) + pads, ring_size(self.layout.platter) + pads),
            Section::Fader => (base(40.0) + pads, base(66.0) + pads),
            _ => {
                let widest = shown.iter().map(|e| units(*e)).fold(1.0, f32::max);
                let all: f32 = shown.iter().map(|e| units(*e)).sum();
                (base(widest * UNIT.0) + pads, base(all * 60.0) + pads)
            }
        }
    }

    fn any_height(&self, section: Section, width: f32) -> [f32; 3] {
        let shown = shown(self.layout, section);
        let pads = 2.0 * base(PAD);
        let inner = width - pads;
        match section {
            Section::Track if !self.layout.filled && width >= NARROW_TRACK => [24.0, BIG_TRACK, BIG_TRACK],
            Section::Track if width < NARROW_TRACK => [24.0, 62.0, 64.0],
            Section::Track => [24.0, 46.0, 48.0],
            Section::Overview => {
                // The labels below it always have their room.
                let labels = if self.layout.is_shown(DeckElement::SectionLabels) { SECTION_LABELS } else { 0.0 };
                let usual = 48.0 + labels;
                [if self.keep_overview { usual } else { 26.0 + labels }, usual, usual + 18.0]
            }
            Section::Waveform => [40.0, 110.0, f32::INFINITY],
            Section::CueList => [base(60.0), base(130.0), f32::INFINITY],
            Section::Jump if self.jump_stacked() => [44.0, 60.0, 84.0].map(|h| base(h) + pads),
            Section::Play if shown.len() > 1 => {
                let beside = (inner - base(GAP)) / 2.0;
                if beside >= base(38.0) {
                    let usual = beside.min(base(60.0));
                    [base(28.0) + pads, usual + pads, beside.max(usual) + pads]
                } else {
                    let (usual, gap) = (inner.min(base(60.0)), base(GAP) + pads);
                    [base(52.0) + gap, 2.0 * usual + gap, 2.0 * inner.max(usual) + gap]
                }
            }
            Section::Play => [base(28.0), inner.min(base(60.0)), inner.max(base(28.0))].map(|h| h + pads),
            Section::Pads if !self.layout.is_shown(DeckElement::Pads) => LINE.map(|h| base(h) + pads),
            Section::Pads => {
                let modes = if self.layout.is_shown(DeckElement::PadModes) { 24.0 } else { 0.0 };
                // In one line where they are wide enough for it.
                let lowest = if inner >= base(8.0 * 42.0) { 24.0 } else { 50.0 };
                [lowest, 128.0, 240.0].map(|h| base(h + modes) + pads)
            }
            Section::Tempo => {
                let ring = ring_size(self.layout.platter);
                [base(20.0), inner.min(ring), ring].map(|h| h + pads)
            }
            Section::Fader => {
                let slider = self.layout.is_shown(DeckElement::TempoFader);
                let buttons = (shown.len() - usize::from(slider)) as f32;
                let of = |line: f32, fader: f32| {
                    base(buttons * (line + GAP) + if slider { fader } else { -GAP }) + pads
                };
                [of(LINE[0], 50.0), of(26.0, 130.0), of(34.0, 260.0)]
            }
            _ => buttons_height(&shown, !self.layout.filled, !section.title().is_empty(), width),
        }
    }
}

/// What the section labels take, with the gap above them.
pub(super) const SECTION_LABELS: f32 = 20.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::Pos2;
    use crate::layout::LayoutPreset;

    #[test]
    fn lines_are_even() {
        assert_eq!(in_lines(&[1.0, 1.0, 1.0, 1.0], 2), [0..2, 2..4]);
        assert_eq!(in_lines(&[3.0, 1.0, 1.0, 1.0], 2), [0..1, 1..4]);
        assert_eq!(in_lines(&[3.0, 1.0], 5).len(), 2);
        assert!(in_lines(&[], 1).is_empty());
    }

    /// The presets on a usual screen: two decks have room for all they show.
    #[test]
    fn presets_fit() {
        for four in [false, true] {
            for preset in LayoutPreset::built_in(four) {
                let layout = &preset.layout;
                let sizes = Sizes { layout, keep_overview: true, controller: false };
                let size = match preset.id {
                    // As wide as the window.
                    "export" => vec2(1240.0, 330.0),
                    _ if four => vec2(620.0, 330.0),
                    _ => vec2(620.0, 420.0),
                };
                let rect = Rect::from_min_size(Pos2::ZERO, size);
                let placed =
                    layout.panes.place(rect, 6.0, false, &sizes, &|s| layout.section_shown(s));
                assert_eq!(placed.left_out, [], "{} (four: {four})", preset.name);
            }
        }
    }

    /// The library pulled up: the waveform stays as it is, the rest gives
    /// way, and the beat grid button is still there.
    #[test]
    fn the_waveform_keeps_its_height_in_a_low_deck() {
        for preset in LayoutPreset::built_in(true).iter().filter(|p| !["export", "stack"].contains(&p.id)) {
            let layout = &preset.layout;
            let height = |keep_overview, high| {
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(650.0, high));
                let sizes = Sizes { layout, keep_overview, controller: false };
                let placed = layout.panes.place(rect, 6.0, false, &sizes, &|s| layout.section_shown(s));
                assert!(!placed.left_out.contains(&Section::Functions), "{}", preset.name);
                placed.sections.iter().find(|(s, _)| *s == Section::Overview).map(|(_, r)| r.height().round())
            };
            for high in [420.0, 330.0, 270.0, 230.0] {
                assert!(height(true, high) >= Some(68.0), "{} {high}", preset.name);
            }
            // Switched off, it gives way too where it is tight.
            assert!(preset.id != "advanced" || height(false, 230.0) < Some(60.0), "{:?}", height(false, 230.0));
        }
    }

    /// With hardly any room the track and its waveform are what is left.
    #[test]
    fn the_track_and_its_waveform_go_last() {
        for preset in LayoutPreset::built_in(false).iter().filter(|p| p.id != "export") {
            let layout = &preset.layout;
            let left = |high| {
                let sizes = Sizes { layout, keep_overview: true, controller: false };
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(650.0, high));
                let placed = layout.panes.place(rect, 6.0, false, &sizes, &|s| layout.section_shown(s));
                let mut left: Vec<Section> = placed.sections.iter().map(|(s, _)| *s).collect();
                left.sort_by_key(|s| *s != Section::Track);
                left
            };
            assert_eq!(left(100.0), [Section::Track, Section::Overview], "{}", preset.name);
        }
    }

    /// CUE and Play are on the controller, if there is one; without it they
    /// stay longest.
    #[test]
    fn cue_and_play_go_first_with_a_controller() {
        for preset in LayoutPreset::built_in(false).iter().filter(|p| p.id != "export") {
            let layout = &preset.layout;
            let out = |controller, high: u16| {
                let sizes = Sizes { layout, keep_overview: true, controller };
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(650.0, f32::from(high)));
                layout.panes.place(rect, 6.0, false, &sizes, &|s| layout.section_shown(s)).left_out
            };
            assert_eq!(out(true, 420), [], "{}", preset.name);
            for high in (100..420).rev() {
                let (with, without) = (out(true, high), out(false, high));
                if layout.section_shown(Section::Play) {
                    assert!(with.is_empty() || with.contains(&Section::Play), "{} {high}: {with:?}", preset.name);
                }
                // No more of the others go because of it.
                let others = with.iter().filter(|s| **s != Section::Play).count();
                assert!(others <= without.len(), "{} {high}: {with:?}, {without:?}", preset.name);
            }
        }
        let layout = &DeckLayout::advanced();
        let sizes = Sizes { layout, keep_overview: true, controller: false };
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(650.0, 170.0));
        let placed = layout.panes.place(rect, 6.0, false, &sizes, &|s| layout.section_shown(s));
        assert!(!placed.left_out.contains(&Section::Play), "{:?}", placed.left_out);
    }

    /// In the same window four decks are half as high: they never have room
    /// for more sections than two decks.
    #[test]
    fn two_decks_have_room_for_all_that_four_have() {
        let mut wrong = Vec::new();
        for (two, four) in LayoutPreset::built_in(false).iter().zip(LayoutPreset::built_in(true)) {
            if two.id == "export" {
                continue; // never has four
            }
            for width in [420.0, 520.0, 620.0, 720.0, 840.0, 1000.0] {
                for height in [300.0, 380.0, 460.0, 540.0, 660.0, 800.0] {
                    let placed = |layout: &crate::layout::DeckLayout, height| {
                        let rect = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
                        layout.panes.place(rect, 6.0, false, &Sizes { layout, keep_overview: true, controller: false }, &|s| layout.section_shown(s))
                    };
                    let (few, many) = (placed(&two.layout, height), placed(&four.layout, height / 2.0 - 3.0));
                    if few.left_out.len() > many.left_out.len() {
                        wrong.push(format!("{} {width}x{height}: {:?}", two.id, few.left_out));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Four decks on a laptop, with the effects and waveform settings above
    /// them: GRID still has room in every preset.
    #[test]
    fn small_decks_keep_the_beat_grid_button() {
        for preset in LayoutPreset::built_in(true).iter().filter(|p| p.id != "export") {
            let layout = &preset.layout;
            let sizes = Sizes { layout, keep_overview: true, controller: false };
            for size in [vec2(650.0, 250.0), vec2(560.0, 230.0)] {
                let rect = Rect::from_min_size(Pos2::ZERO, size);
                let placed = layout.panes.place(rect, 6.0, false, &sizes, &|s| layout.section_shown(s));
                assert!(!placed.left_out.contains(&Section::Functions), "{} {size:?}: {:?}", preset.name, placed.left_out);
            }
        }
    }

    /// Every line with a grip can be moved, in all presets, by hand sizes or
    /// filled, mirrored or not.
    #[test]
    fn lines_of_presets_move() {
        let mut stuck = Vec::new();
        for (four, size) in [(false, vec2(620.0, 420.0)), (false, vec2(720.0, 600.0)), (true, vec2(620.0, 330.0))] {
            for preset in LayoutPreset::built_in(four) {
                // (EXPORT is as wide as the window, and never lower than this.)
                let size = if preset.id == "export" { vec2(size.x * 2.0, size.y.max(400.0)) } else { size };
                let rect = Rect::from_min_size(Pos2::ZERO, size);
                for (filled, mirror) in [(false, false), (false, true), (true, false), (true, true)] {
                    let mut layout = preset.layout.clone();
                    layout.filled = filled;
                    let sizes = Sizes { layout: &layout, keep_overview: false, controller: false };
                    let place = |panes: &crate::panes::Pane| {
                        panes.place(rect, 6.0, mirror, &sizes, &|s| layout.section_shown(s))
                    };
                    for (n, line) in place(&layout.panes).dividers.iter().enumerate().filter(|(_, d)| d.moves) {
                        let at = |r: Rect| if line.upright { r.left() } else { r.top() };
                        let furthest = [-10.0, 10.0].map(|by| {
                            let mut panes = layout.panes.clone();
                            for _ in 0..2 {
                                let now = place(&panes).dividers[n].clone();
                                panes.drag(&now, by);
                            }
                            (at(place(&panes).dividers[n].rect) - at(line.rect)) / by
                        });
                        // (In a tight deck it soon gets to the smallest sizes.)
                        if furthest[0].max(furthest[1]) < 0.3 || furthest.iter().any(|f| *f < -0.1) {
                            stuck.push(format!("{} {four} {filled} {mirror} line {n} ({}): {furthest:?}", preset.name, line.upright));
                        }
                    }
                }
            }
        }
        assert!(stuck.is_empty(), "{} stuck:\n{}", stuck.len(), stuck.join("\n"));
    }
}
