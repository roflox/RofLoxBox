//! Moving things on a deck's scrolling waveform by hand: section edges
//! (handles along the bottom edge), hot cues (their flags) and memory cues
//! (their pointers). Dragging moves them a beat at a time, freely with
//! Shift; clicking one jumps there. Right-clicking the waveform changes the
//! section under the pointer. Everywhere else the waveform scrubs and jumps
//! as before.

use crate::gui::{Write as _};
use crate::lang::{Msg, Text, data, fill, keep, msg, tr};
use crate::gui::{
    Align2, Button, Color32, CursorIcon, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    Ui, pos2, vec2,
};

use super::RofLoxBoxApp;
use super::cue_color::{CueRef, Picking};
use crate::sections::{self, CHOICES, SectionKind, Snap};
use crate::waveform::{cue_marker_size, detail_time};

/// Half the width (points) of a section edge's grab area.
const GRAB: f32 = 10.0;
/// Depth of a section handle (points).
const STRIP: f32 = 24.0;
/// A section handle's drawn width (points).
const HANDLE: f32 = 7.0;

/// Something that can be dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Handle {
    /// Where section `n` starts.
    Section(usize),
    HotCue(usize),
    /// The memory cue now at this time.
    Memory(f64),
}

/// What the handles are in the middle of.
#[derive(Default)]
pub(super) struct WaveformHandles {
    /// (deck, what, how far it was from the pointer when grabbed, seconds).
    dragging: Option<(usize, Handle, f64)>,
    /// (deck, section, seconds) the section menu was opened on.
    menu: Option<(usize, usize, f64)>,
}

/// A change picked in the section menu.
enum Change {
    Kind(SectionKind),
    Split(f64),
    Join,
    /// Every section to its nearest bar line.
    ToBars,
    Revert,
}

impl RofLoxBoxApp {
    /// The handles of deck `index`'s scrolling waveform at `rect` (whose
    /// own response is `waveform`), showing `visible` seconds around
    /// `position`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn waveform_handles(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        waveform: &Response,
        index: usize,
        vertical: bool,
        position: f64,
        visible: f64,
    ) {
        let Some(track) = &self.decks[index].track else { return };
        let (length, breadth) =
            if vertical { (rect.height(), rect.width()) } else { (rect.width(), rect.height()) };
        let px_per_sec = f64::from(length) / visible;
        let time_at = |p: Pos2| detail_time(rect, vertical, p, position, visible);
        let along_of = |t: f64| length / 2.0 + ((t - position) * px_per_sec) as f32;
        let at = |along: f32, across: f32| {
            if vertical {
                pos2(rect.left() + across, rect.bottom() - along)
            } else {
                pos2(rect.left() + along, rect.top() + across)
            }
        };
        let shown = |a: f32, margin: f32| (-margin..=length + margin).contains(&a);

        // Every handle on screen with where it is and the area that grabs it.
        let flag = cue_marker_size(breadth, self.config.cue_size);
        let mut handles: Vec<(Handle, f64, Rect, Msg)> = Vec::new();
        for (i, section) in track.sections.iter().enumerate().skip(1) {
            let a = along_of(section.start);
            if shown(a, GRAB) {
                let area = Rect::from_two_pos(at(a - GRAB, breadth - STRIP), at(a + GRAB, breadth));
                handles.push((Handle::Section(i), section.start, area, msg("section edge")));
            }
        }
        for &t in &track.memory_cues {
            let a = along_of(t);
            if shown(a, flag) {
                let reach = flag * 0.6;
                let area = Rect::from_two_pos(at(a - reach, 0.0), at(a + reach, flag * 0.8));
                handles.push((Handle::Memory(t), t, area, msg("memory cue")));
            }
        }
        // Hot cues last: their flags are on top.
        for (slot, cue) in track.hot_cues.iter().enumerate() {
            let Some(cue) = cue else { continue };
            let a = along_of(cue.seconds);
            if shown(a, flag * 1.5) {
                let area = Rect::from_two_pos(at(a - 4.0, 0.0), at(a + flag + 2.0, flag + 2.0));
                handles.push((Handle::HotCue(slot), cue.seconds, area, msg("hot cue")));
            }
        }

        let pointer = ui.input(|i| i.pointer.interact_pos());
        let press_origin = ui.input(|i| i.pointer.press_origin());
        let released = ui.input(|i| i.pointer.primary_released());
        let free = ui.input(|i| i.modifiers.shift);
        let mut hovered = None;
        let mut jump = None;
        for &(handle, time, area, what) in &handles {
            let id = ui.id().with(("waveform handle", index, format!("{handle:?}")));
            let response = ui.interact(area, id, Sense::click_and_drag()).on_hover_ui(|ui| {
                ui.label(fill(tr("Drag to move this {} (a beat at a time; hold Shift to place it freely), \
                 click to jump to it"), &[&what.tr()]));
                if matches!(handle, Handle::HotCue(_) | Handle::Memory(_)) {
                    ui.label(tr("Right-click: its color"));
                }
            });
            if response.hovered() {
                hovered = Some(handle);
            }
            if response.drag_started() {
                let grabbed = press_origin.or(pointer).map_or(time, time_at);
                self.waveform_handles.dragging = Some((index, handle, time - grabbed));
            }
            if response.clicked() {
                jump = Some(time);
            }
            if response.secondary_clicked()
                && let Some(at) = pointer
                && let Some(cue) = match handle {
                    Handle::HotCue(slot) => Some(CueRef::Hot(slot)),
                    Handle::Memory(start) => Some(CueRef::Memory(start)),
                    Handle::Section(_) => None,
                }
            {
                self.cue_color = Some(Picking { deck: index, cue, at });
            }
        }

        let dragging = self.waveform_handles.dragging.filter(|d| d.0 == index);
        if hovered.is_some() || dragging.is_some() {
            let icon = match (dragging.is_some(), vertical) {
                (true, _) => CursorIcon::Grabbing,
                (false, true) => CursorIcon::ResizeVertical,
                (false, false) => CursorIcon::ResizeHorizontal,
            };
            ui.ctx().set_cursor_icon(icon);
        }
        // Section menu: right-click anywhere on the waveform.
        if waveform.secondary_clicked()
            && let Some(t) = waveform.interact_pointer_pos().map(time_at)
            && let Some(i) = track.sections.iter().position(|s| t >= s.start && t < s.end)
        {
            self.waveform_handles.menu = Some((index, i, t));
        }

        // Follow the pointer while dragging.
        if let (Some((_, handle, offset)), Some(p)) = (dragging, pointer) {
            let snap = if free { Snap::Free } else { Snap::Beat };
            let deck = &mut self.decks[index];
            let beats = deck.track.as_ref().map(|t| t.beats.clone()).unwrap_or_default();
            let duration = deck.track.as_ref().map_or(0.0, |t| t.duration);
            let to = time_at(p) + offset;
            let to_cue = || sections::snap_time(&beats, to, snap).clamp(0.0, duration);
            match handle {
                Handle::Section(i) => {
                    deck.edit_sections(|s, beats| sections::move_start(s, beats, i, to, snap));
                }
                Handle::HotCue(slot) => deck.move_hot_cue(slot, to_cue()),
                Handle::Memory(from) => {
                    let now = deck.move_memory_cue(from, to_cue());
                    self.waveform_handles.dragging = Some((index, Handle::Memory(now), offset));
                }
            }
        }
        if released && dragging.is_some() {
            self.waveform_handles.dragging = None;
        }
        if let Some(seconds) = jump
            && let Some(engine) = self.engine.as_mut()
        {
            self.decks[index].seek(seconds, engine);
        }

        self.draw_handles(ui, rect, index, vertical, position, visible, hovered, dragging);
        if self.decks[index].track.as_ref().is_some_and(|t| !t.sections.is_empty()) {
            waveform.context_menu(|ui| self.section_menu(ui));
        }
    }

    /// Section handles over the waveform, and while something is dragged,
    /// what it is and where.
    #[allow(clippy::too_many_arguments)]
    fn draw_handles(
        &self,
        ui: &Ui,
        rect: Rect,
        index: usize,
        vertical: bool,
        position: f64,
        visible: f64,
        hovered: Option<Handle>,
        dragging: Option<(usize, Handle, f64)>,
    ) {
        let Some(track) = &self.decks[index].track else { return };
        let (length, breadth) =
            if vertical { (rect.height(), rect.width()) } else { (rect.width(), rect.height()) };
        let px_per_sec = f64::from(length) / visible;
        let along_of = |t: f64| length / 2.0 + ((t - position) * px_per_sec) as f32;
        let at = |along: f32, across: f32| {
            if vertical {
                pos2(rect.left() + across, rect.bottom() - along)
            } else {
                pos2(rect.left() + along, rect.top() + across)
            }
        };
        let painter = ui.painter_at(rect);
        let dragged = dragging.map(|d| d.1);
        for (i, section) in track.sections.iter().enumerate().skip(1) {
            let a = along_of(section.start);
            if !(-HANDLE..=length + HANDLE).contains(&a) {
                continue;
            }
            let handle = Handle::Section(i);
            let active = dragged == Some(handle) || (dragged.is_none() && hovered == Some(handle));
            let area = Rect::from_two_pos(
                at(a - HANDLE / 2.0, breadth - STRIP),
                at(a + HANDLE / 2.0, breadth),
            );
            let fill = if active { Color32::WHITE } else { Color32::from_white_alpha(190) };
            painter.rect_filled(area, crate::skin::corner(2.0), fill);
            let edge = if active { section.kind.color() } else { Color32::from_black_alpha(200) };
            painter.rect_stroke(area, crate::skin::corner(2.0), Stroke::new(1.5_f32, edge), StrokeKind::Outside);
            for k in [-3.0, 0.0, 3.0] {
                let middle = breadth - STRIP / 2.0 + k;
                let (from, to) = (at(a - 2.0, middle), at(a + 2.0, middle));
                painter.line_segment([from, to], Stroke::new(1.0_f32, Color32::from_gray(60)));
            }
        }

        // What is being dragged, next to it.
        let label = match dragged {
            Some(Handle::Section(i)) => {
                track.sections.get(i - 1).zip(track.sections.get(i)).map(|(before, after)| {
                    let text = keep!(
                        "{} {}  |  {} {}",
                        before.kind.label(),
                        sections::length_text(before, &track.beats),
                        after.kind.label(),
                        sections::length_text(after, &track.beats)
                    );
                    (text, after.start, breadth - STRIP - 4.0, Align2::CENTER_BOTTOM)
                })
            }
            Some(Handle::HotCue(slot)) => track.hot_cues.get(slot).copied().flatten().map(|c| {
                let name = fill(tr("Hot cue {}"), &[&char::from(b'A' + slot as u8)]);
                (place_text(&name, c.seconds, &track.beats), c.seconds, 4.0, Align2::LEFT_TOP)
            }),
            Some(Handle::Memory(t)) => {
                Some((place_text(&tr("Memory cue"), t, &track.beats), t, 4.0, Align2::LEFT_TOP))
            }
            None => None,
        };
        if let Some((text, time, across, align)) = label {
            let galley = painter.one_line(text, FontId::proportional(12.0), Color32::WHITE);
            let anchor = at(along_of(time) + 6.0, across);
            let size = galley.size();
            let mut back = align.anchor_size(anchor, size + vec2(8.0, 4.0));
            back = back.translate(vec2(
                (rect.left() - back.left()).max(0.0) - (back.right() - rect.right()).max(0.0),
                (rect.top() - back.top()).max(0.0) - (back.bottom() - rect.bottom()).max(0.0),
            ));
            painter.rect_filled(back, crate::skin::corner(3.0), Color32::from_black_alpha(210));
            painter.galley(back.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        }
    }

    /// The menu of the section it was opened on.
    fn section_menu(&mut self, ui: &mut Ui) {
        let Some((index, i, at)) = self.waveform_handles.menu else {
            ui.close();
            return;
        };
        let Some(track) = &self.decks[index].track else { return };
        let Some(current) = track.sections.get(i).map(|s| s.kind) else { return };
        let edited = track.sections_edited;
        let id = track.from_collection.then_some(track.id);
        ui.strong(fill(tr("Section: {}"), &[&current.label()]));
        let mut change = None;
        for kind in CHOICES {
            let same = std::mem::discriminant(&kind) == std::mem::discriminant(&current);
            if ui.selectable_label(same, kind.label()).clicked() && !same {
                change = Some(Change::Kind(kind));
            }
        }
        ui.separator();
        if ui.button(tr("Split at this bar")).clicked() {
            change = Some(Change::Split(at));
        }
        if ui.add_enabled(i > 0, Button::new(tr("Join with the section before"))).clicked() {
            change = Some(Change::Join);
        }
        let marks = sections::to_marks(&track.sections);
        let off = !track.beats.is_empty() && !sections::on_grid(&marks, &track.beats);
        if ui
            .add_enabled(off, Button::new(tr("All sections to the nearest bar")))
            .on_hover_text(tr("Puts sections that are beside the beat grid's bar lines on them"))
            .clicked()
        {
            change = Some(Change::ToBars);
        }
        if ui.add_enabled(edited, Button::new(tr("Back to the analysis"))).clicked() {
            change = Some(Change::Revert);
        }
        if let Some(id) = id {
            ui.separator();
            let undo = self.cue_undo_count();
            let templates = &self.config.prefs.cue_templates;
            let request = ui
                .menu_button(tr("Cues by template"), |ui| {
                    super::cue_templates::cue_menu(ui, templates, &[id], undo)
                })
                .inner
                .flatten();
            if let Some(request) = request {
                self.cue_request(request);
                self.waveform_handles.menu = None;
                ui.close();
                return;
            }
        }
        let Some(change) = change else { return };
        let deck = &mut self.decks[index];
        match change {
            Change::Kind(kind) => deck.edit_sections(|s, _| s[i].kind = kind),
            Change::Split(t) => deck.edit_sections(|s, beats| sections::split(s, beats, t)),
            Change::Join => deck.edit_sections(|s, _| sections::merge_with_previous(s, i)),
            Change::ToBars => deck.sections_to_bars(),
            Change::Revert => deck.revert_sections(),
        }
        self.waveform_handles.menu = None;
        ui.close();
    }
}

/// "Hot cue A · bar 33.2 · 1:23.4": where a cue is, on the grid if there
/// is one.
fn place_text(name: &Text, seconds: f64, beats: &[(f64, u16)]) -> Text {
    let time = format!("{}:{:04.1}", (seconds / 60.0) as u32, seconds % 60.0);
    let beat = beats.iter().rposition(|b| b.0 <= seconds + 0.01);
    match beat {
        Some(i) => {
            let bar = beats[..=i].iter().filter(|b| b.1 == 1).count().max(1);
            fill(tr("{} · bar {}.{} · {}"), &[name, &bar, &beats[i].1, &data(time)])
        }
        None => keep!("{name} · {time}"),
    }
}
