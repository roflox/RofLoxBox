//! A deck's controls, each section drawn in the place the user's layout
//! gives it ([`crate::panes`]), in the form that fits there.

use crate::gui::{Choices as _, Show as _, ShowOn as _, Worded as _, Write as _};
use crate::lang::{Text, data, fill, keep, tr};
use rofloxbox_audio::Engine;
use rofloxbox_control::{DeckAction, PadMode, Value};
use crate::gui::{self as egui, Color32, Rect, RichText, Sense, Slider, Stroke, Ui, UiBuilder, pos2, vec2};

use super::cue_color::CueRef;
use super::deck_edit::{Change, Strip};
use super::deck_sizes::{BIG_TRACK, GAP, LINE, NARROW_TRACK, PAD, Sizes, TITLE, button_lines, shown, units};
use super::{
    CUE_COLOR, RofLoxBoxApp, PLAY_COLOR, WARN, beats_label, hot_cue_marks,
    overview_time, pad_face, pad_mode_short, pad_parameter_caption,
};
use crate::widgets::{RoundIcon, round_button};

/// Accent colours of lit buttons.
const RED: Color32 = Color32::from_rgb(230, 60, 50);
use crate::deck::{Deck, TempoRange, display_key, format_key};
use crate::effects::{Effects, FX_BEATS, PadFxSlot, beat_label};
use crate::layout::{DeckElement, DeckLayout, Section};
use crate::library::format_time;
use crate::waveform::{Markers, draw_overview};

/// What the controls asked for; applied once the deck is drawn.
#[derive(Default)]
struct DeckOut {
    /// Two decks shown: show this deck on this side instead.
    switch_to: Option<usize>,
    play: bool,
    eject: bool,
    toggle_sync: bool,
    make_master_pressed: bool,
    key_sync: bool,
    pad_events: Vec<(DeckAction, bool)>,
    /// Pick this cue's colour, in a menu there.
    pick_color: Option<(CueRef, egui::Pos2)>,
    /// The track's title started being dragged.
    drag_track: bool,
    /// A Pad FX pad set to something else: (slot 0–15, what it does now).
    pad_fx_edits: Vec<(usize, PadFxSlot)>,
    status: Option<Text>,
    /// Separate the track into stems now.
    separate: bool,
}

/// The parts of the app one deck's controls work on.
struct Parts<'a> {
    deck: &'a mut Deck,
    engine: &'a mut Engine,
    effects: &'a Effects,
    cue_held: &'a mut bool,
    pad_held: &'a mut [Option<DeckAction>; 8],
    index: usize,
    is_master: bool,
    /// What has played is greyed out in the whole-track strip.
    grey_played: bool,
    needle_lock: bool,
    /// Track End Warning, seconds (0 = off).
    end_warning: f64,
    /// Eject/Load Lock: a playing deck keeps its track.
    load_lock: bool,
    tempo_ranges: Vec<TempoRange>,
    /// A stem model is set up.
    stem_model: bool,
    /// Stems on the decks are on in Settings.
    live_stems: bool,
    /// The pads are in the layout: GRID edits the grid in their place.
    pads_shown: bool,
    /// Two decks shown: the other deck on this side (1 ↔ 3, 2 ↔ 4), and
    /// whether it is playing unseen.
    other_deck: Option<(usize, bool)>,
    layout: &'a DeckLayout,
    /// The pads are hot cues, whatever mode they are in (EXPORT, where the
    /// modes aren't shown).
    only_hot_cues: bool,
    /// The tempo ring's size at most.
    ring: f32,
    out: DeckOut,
}

/// The deck controls' size (Settings → View → Button size), as an
/// f32's bits: every size above is multiplied by it.
static BUTTON_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// Sets the deck controls' size, in percent.
pub(super) fn set_button_scale(percent: u32) {
    let scale = (percent.clamp(40, 200) as f32) / 100.0;
    BUTTON_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// `size` at the deck controls' size.
pub(super) fn base(size: f32) -> f32 {
    size * f32::from_bits(BUTTON_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

/// The tempo display's size (its own slider), as BUTTON_SCALE.
static RING_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

pub(super) fn set_ring_scale(percent: u32) {
    let scale = (percent.clamp(40, 250) as f32) / 100.0;
    RING_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// How big the tempo display (the ring with the BPM) is at most; as a
/// platter it is bigger.
pub(super) fn ring_size(platter: bool) -> f32 {
    let size = if platter { 230.0 } else { 150.0 };
    size * f32::from_bits(RING_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

/// A deck button lit while `on`, filling its place.
fn toggle(ui: &mut Ui, on: bool, label: Text) -> egui::Response {
    toggle_in(ui, on, label, crate::skin::accent())
}

fn toggle_in(ui: &mut Ui, on: bool, label: Text, accent: Color32) -> egui::Response {
    crate::widgets::lit_button_filling(ui, label, on, crate::skin::lit(accent))
}

/// A button that is never lit, filling its place.
fn press(ui: &mut Ui, label: Text) -> egui::Response {
    toggle(ui, false, label)
}

/// What the button of a one-button control says.
pub(super) fn toggle_label(element: DeckElement) -> Text {
    use DeckElement as E;
    match element {
        E::Sync => tr("BEAT SYNC"),
        E::Master => keep!("MASTER"),
        E::Quantize => keep!("Q"),
        E::MasterTempo => keep!("MT"),
        E::Vinyl => tr("VINYL"),
        E::Slip => keep!("SLIP"),
        E::QueueMode => keep!("CUE NEXT"),
        E::PadShift => keep!("SHIFT"),
        E::Gate => tr("GATE"),
        E::GridEdit => tr("GRID"),
        _ => keep!(""),
    }
}

/// A section's name on its chip and while it is dragged.
pub(super) fn section_name(section: Section) -> Text {
    section.label()
}

impl RofLoxBoxApp {
    /// How high a deck is when nothing limits it, for decks in rows.
    pub(super) fn usual_deck_height(&self, width: f32) -> f32 {
        set_button_scale(self.config.prefs.button_scale);
        set_ring_scale(self.config.prefs.tempo_display_scale);
        let layout = self.config.shown_layout();
        let (sizes, inner) = (Sizes { layout }, width - 2.0 * FRAME);
        let waveforms = self.config.show_waveforms;
        let shown = |s| layout.section_shown(s) && (waveforms || s != Section::Waveform);
        let height = layout.panes.usual_height(inner, base(f32::from(layout.gap)), &sizes, &shown);
        height + 2.0 * FRAME + if self.editing_layout { 60.0 } else { 0.0 }
    }

    /// One deck's controls, filling `ui`; `mirror` (a deck in the right
    /// column) draws it left for right, unless the layout says not to.
    pub(super) fn deck_ui(&mut self, ui: &mut Ui, index: usize, mirror: bool) {
        if self.engine.is_none() {
            ui.label(tr("No audio output"));
            return;
        }
        set_button_scale(self.config.prefs.button_scale);
        set_ring_scale(self.config.prefs.tempo_display_scale);
        let four = self.config.four();
        let layout = self.config.shown_layout().clone();
        let editing = self.editing_layout;
        let mirror = mirror && layout.mirror;
        let (whole, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let sizes = Sizes { layout: &layout };
        let place = |area| {
            let waveforms = self.config.show_waveforms;
            let shown = |s| layout.section_shown(s) && (waveforms || s != Section::Waveform);
            let mut placed = layout.panes.place(area, base(f32::from(layout.gap)), mirror, &sizes, &shown);
            for (section, rect) in &mut placed.sections {
                *rect = sizes.own_size(*section, *rect, mirror, &placed.sized);
            }
            placed
        };
        let mut area = whole;
        let mut placed = place(area);
        // Editing: what isn't shown on top, to drag in. (Twice, as the strip
        // itself takes room.)
        let mut strip = None;
        for _ in 0..if editing { 2 } else { 0 } {
            let chips = Strip::new(ui, &layout, &placed.left_out, whole);
            area = whole.with_min_y((whole.top() + chips.height).min(whole.bottom() - 24.0));
            placed = place(area);
            strip = Some(chips);
        }
        let stem_model = self.stem_model().is_some();
        let other = (index + 2) % rofloxbox_audio::DECKS;
        let other_deck = (!four)
            .then(|| (other, self.engine.as_ref().is_some_and(|e| e.is_playing(other))));
        let only_hot_cues = self.config.exporting().is_some() && !layout.is_shown(DeckElement::PadModes);
        let Some(engine) = self.engine.as_mut() else { return };
        let mut parts = Parts {
            deck: &mut self.decks[index],
            engine,
            effects: &self.effects,
            cue_held: &mut self.cue_held[index],
            pad_held: &mut self.pad_held[index],
            index,
            is_master: self.master == Some(index),
            grey_played: self.config.prefs.overview_grey_played,
            needle_lock: self.config.prefs.needle_lock,
            end_warning: f64::from(self.config.prefs.track_end_warning),
            load_lock: self.config.prefs.load_lock,
            tempo_ranges: self.config.prefs.tempo_ranges.clone(),
            stem_model,
            live_stems: self.config.prefs.live_stems,
            only_hot_cues,
            pads_shown: !only_hot_cues
                && layout.is_shown(DeckElement::Pads)
                && placed.sections.iter().any(|(s, _)| *s == Section::Pads),
            other_deck,
            layout: &layout,
            // Dragged to a size, it fills that.
            ring: ring_size(layout.platter)
                * if placed.sized.iter().any(|(s, _)| *s == Section::Tempo) { 3.0 } else { 1.0 },
            out: DeckOut::default(),
        };
        for (section, rect) in &placed.sections {
            inside(ui, *rect, ("section", index, section), |ui| {
                if editing {
                    ui.disable();
                }
                draw_section(ui, *section, &mut parts);
            });
        }

        let out = parts.out;
        for (_, rect) in placed.sections.iter().filter(|(s, _)| *s == Section::Waveform) {
            inside(ui, *rect, ("waveform", index), |ui| {
                if editing {
                    ui.disable();
                }
                self.deck_waveform(ui, index, rect.size(), false);
            });
        }
        let ctx = ui.ctx().clone();
        // Tracks dragged from a list or another deck load onto the deck they are dropped on.
        self.deck_drop_target(ui, whole, ui.id().with(("track drop", index)), index);
        if out.drag_track {
            self.start_deck_drag(&ctx, index);
        }
        for (slot, pad) in out.pad_fx_edits {
            self.set_pad_fx(slot, pad);
        }
        for (action, pressed) in out.pad_events {
            self.apply_deck_event(index, action, Value::Pressed(pressed), &ctx);
        }
        if out.eject {
            self.eject_deck(index);
        }
        if out.play {
            self.play_pause(index);
        }
        if out.toggle_sync {
            self.toggle_sync(index);
        }
        if out.make_master_pressed {
            self.make_master(index);
        }
        if out.key_sync {
            self.key_sync(index);
        }
        if let Some((cue, at)) = out.pick_color {
            self.cue_color = Some(super::cue_color::Picking { deck: index, cue, at });
        }
        if out.status.is_some() {
            self.status = out.status;
        }
        if out.separate {
            self.separate_deck(index);
        }
        if let Some(deck) = out.switch_to {
            self.active_decks[deck % 2] = deck;
        }
        let change = strip.and_then(|strip| {
            super::deck_edit::edit(ui, index, area, &strip, &layout, &placed, mirror)
        });
        let Some(change) = change else { return };
        let layout = self.config.shown_layout_mut();
        match change {
            Change::Move(section, place) => layout.move_to(section, place),
            Change::Hide(section) => layout.set_section_shown(section, false),
            Change::Resize(panes, done) => {
                layout.panes = panes;
                if !done {
                    return;
                }
            }
        }
        self.config.save();
    }
}

/// A tempo step of − and + by the BPM: 0.02 % of the original tempo.
const TEMPO_NUDGE_STEP: f64 = 0.0002;

/// The tempo in a ring (its mark turns with the music, once per 1.8 s as a
/// record does), or on a white platter with a hand: the BPM in big, the
/// tempo in % and the range, and − + for tiny tempo steps. Where it is
/// small, less of it; in a low place only the BPM and tempo.
#[allow(clippy::too_many_arguments)]
fn tempo_display(
    ui: &mut Ui,
    deck: &mut Deck,
    engine: &mut Engine,
    playing: bool,
    position: f64,
    index: usize,
    ranges: &[TempoRange],
    platter: bool,
    most: f32,
    status: &mut Option<Text>,
) {
    let place = ui.max_rect();
    let size = place.width().min(place.height()).min(most);
    if size < 60.0 {
        tempo_line(ui, deck);
        return;
    }
    let rect = Rect::from_center_size(place.center(), vec2(size, size));
    let response: egui::Response = ui.interact(rect, egui::Id::new(("tempo", index)), Sense::click());
    // Double-click: type the BPM.
    let edit_id = egui::Id::new(("tempo edit", index));
    let mut editing: Option<String> = ui.data(|d| d.get_temp(edit_id));
    if response.double_clicked() && deck.track.is_some() {
        editing = Some(deck.current_bpm().map(crate::deck::format_bpm).unwrap_or_default().into());
    }
    response.on_hover_text(tr("Double-click to type the BPM"));
    let painter = ui.painter_at(rect.expand(2.0));
    let center = rect.center();
    let radius = size / 2.0 - 2.0;
    let color = crate::skin::lit(crate::skin::deck(index));
    // The mark, turning as a record at 33⅓ does (one turn in 1.8 s).
    let turn = (position / 1.8).fract() as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    let way = vec2(turn.cos(), turn.sin());
    let (weak, strong, text_color);
    if platter {
        painter.circle(center, radius, Color32::from_gray(238), Stroke::new(3.0_f32, color));
        painter.circle_stroke(center, radius * 0.74, Stroke::new(1.0_f32, Color32::from_gray(200)));
        let hand = [center + way * radius * 0.76, center + way * (radius - 3.0)];
        painter.line_segment(hand, Stroke::new((size * 0.06).max(4.0), Color32::BLACK));
        painter.line_segment(hand, Stroke::new((size * 0.025).max(2.0), Color32::from_rgb(250, 205, 40)));
        weak = Color32::from_gray(120);
        strong = Color32::from_gray(15);
        text_color = Color32::from_gray(50);
    } else {
        painter.circle_stroke(center, radius, Stroke::new(3.0_f32, crate::skin::gray(70)));
        painter.circle_stroke(center, radius - 5.0, Stroke::new(2.0_f32, color));
        let mark = center + way * (radius - 1.0);
        painter.circle_filled(mark, 4.0, if playing { Color32::WHITE } else { crate::skin::gray(150) });
        weak = ui.visuals().weak_text_color();
        strong = ui.visuals().strong_text_color();
        text_color = ui.visuals().text_color();
    }
    // What there is room for.
    let (all, times) = (size >= 100.0, platter && size >= 140.0 && deck.track.is_some());
    if all && !times {
        let above = center - vec2(0.0, size * 0.25);
        painter.write(above, egui::Align2::CENTER_CENTER, keep!("BPM"), egui::FontId::proportional(10.0), weak);
    }
    if times {
        let length = deck.track.as_ref().map_or(0.0, |t| t.duration);
        let font = egui::FontId::monospace(size * 0.075);
        let (played, left) = (format_time(position), keep!("-{}", format_time(length - position)));
        let up = |by: f32| center - vec2(0.0, size * by);
        painter.write(up(0.26), egui::Align2::CENTER_CENTER, played, font.clone(), text_color);
        painter.write(up(0.175), egui::Align2::CENTER_CENTER, left, font, weak);
    }
    match deck.current_bpm() {
        _ if editing.is_some() => {}
        Some(bpm) => {
            // Rounded as a whole, then split: 129.999 is 130.00.
            let text = crate::deck::format_bpm(bpm);
            let (whole, decimals) = text.split_at(text.find('.').unwrap_or(text.len()));
            let (whole, decimals) = (whole.to_owned(), decimals.to_owned());
            let big = ui.painter().one_line(data(whole), egui::FontId::proportional(size * 0.2), strong);
            let small = ui.painter().one_line(data(decimals), egui::FontId::proportional(size * 0.11), strong);
            let width = big.size().x + small.size().x;
            let left = center.x - width / 2.0;
            let baseline = center.y - size * 0.02;
            painter.galley(egui::pos2(left, baseline - big.size().y / 2.0), big.clone(), strong);
            painter.galley(
                egui::pos2(left + big.size().x, baseline + big.size().y / 2.0 - small.size().y - 2.0),
                small,
                strong,
            );
        }
        None => {
            painter.write(center, egui::Align2::CENTER_CENTER, keep!("—"), egui::FontId::proportional(size * 0.18), weak);
        }
    }
    let percent = (deck.tempo_ratio() - 1.0) * 100.0;
    let line = center.y + size * 0.15;
    // The tempo left of the range.
    let font = egui::FontId::proportional((size * 0.08).clamp(8.0, 13.0));
    let tempo = keep!("{percent:+.2}%");
    if all {
        painter.write(pos2(center.x - 2.0, line), egui::Align2::RIGHT_CENTER, tempo, font.clone(), text_color);
        let green = if platter { Color32::from_rgb(30, 120, 40) } else { Color32::from_rgb(110, 200, 110) };
        painter.write(pos2(center.x + 6.0, line), egui::Align2::LEFT_CENTER, deck.tempo_range.label(), font, green);
    } else {
        painter.write(pos2(center.x, line), egui::Align2::CENTER_CENTER, tempo, font, text_color);
    }
    // Clicking the tempo and range: the next of the saved ranges.
    let line_rect = egui::Rect::from_center_size(egui::pos2(center.x, line), vec2(size * 0.8, size * 0.12));
    let cycle = ui
        .interact(line_rect, egui::Id::new(("tempo range cycle", index)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr("Click: the next tempo range"));
    if cycle.hovered() {
        painter.rect_stroke(line_rect, crate::skin::corner(3.0), Stroke::new(1.0_f32, crate::skin::gray(90)), egui::StrokeKind::Inside);
    }
    if cycle.clicked() && !ranges.is_empty() {
        let next = deck.tempo_range.next(ranges);
        deck.set_tempo_range(next, engine);
    }
    // − + under them, small and well inside the ring.
    let button = vec2(size * 0.12, size * 0.09).max(vec2(18.0, 15.0));
    let y = center.y + size * 0.27;
    let small = |text: Text| egui::Button::new(egui::RichText::new(text).size((size * 0.06).clamp(10.0, 14.0))).small();
    let step = (TEMPO_NUDGE_STEP / deck.tempo_range.fraction()) as f32;
    let hover = if deck.tempo_fader_active() { tr("Tempo −0.02 %") } else { tr("Follows the master (SYNC)") };
    let minus = egui::Rect::from_center_size(egui::pos2(center.x - button.x * 0.6, y), button);
    if all && ui.put(minus, small(keep!("−"))).on_hover_text(hover).clicked() {
        deck.set_tempo_fader(deck.tempo_fader - step, engine);
    }
    let hover = if deck.tempo_fader_active() { tr("Tempo +0.02 %") } else { tr("Follows the master (SYNC)") };
    let plus = egui::Rect::from_center_size(egui::pos2(center.x + button.x * 0.6, y), button);
    if all && ui.put(plus, small(keep!("+"))).on_hover_text(hover).clicked() {
        deck.set_tempo_fader(deck.tempo_fader + step, engine);
    }
    // The BPM being typed, where it shows: Enter sets it, Esc (or clicking
    // away) cancels.
    if let Some(mut text) = editing {
        let field = egui::Rect::from_center_size(center - vec2(0.0, size * 0.02), vec2(size * 0.62, size * 0.2));
        let edit = ui.put(
            field,
            egui::TextEdit::singleline(&mut text)
                .font(egui::FontId::proportional(size * 0.14))
                .horizontal_align(egui::Align::Center),
        );
        if !edit.has_focus() && !edit.lost_focus() {
            edit.request_focus();
        }
        let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if edit.lost_focus() || escape {
            if enter && !escape {
                match text.trim().replace(',', ".").parse::<f64>() {
                    Ok(bpm) => {
                        if let Err(why) = deck.set_bpm(bpm, ranges, engine) {
                            *status = Some(fill(tr("Deck {}: {}"), &[&(index + 1), &why]));
                        }
                    }
                    Err(_) => *status = Some(fill(tr("Deck {}: \"{}\" is not a BPM"), &[&(index + 1), &data(text.trim().to_owned())])),
                }
            }
            ui.data_mut(|d| d.remove::<String>(edit_id));
        } else {
            ui.data_mut(|d| d.insert_temp(edit_id, text));
        }
    }
}

/// The BPM and tempo on a line, where there is no room for the ring.
fn tempo_line(ui: &Ui, deck: &Deck) {
    let rect = ui.max_rect();
    let size = (rect.height() * 0.8).min(rect.width() * 0.2).clamp(9.0, 24.0);
    let bpm = deck.current_bpm().map_or(keep!("—"), crate::deck::format_bpm);
    let tempo = keep!("{:+.2}%", (deck.tempo_ratio() - 1.0) * 100.0);
    let strong = ui.visuals().strong_text_color();
    let painter = ui.painter_at(rect);
    let below = rect.height() >= size * 1.9;
    let up = if below { size * 0.4 } else { 0.0 };
    let wide = rect.width() >= size * 6.5;
    if !below && wide {
        let font = egui::FontId::proportional(size);
        painter.write(rect.left_center(), egui::Align2::LEFT_CENTER, bpm, font, strong);
        let font = egui::FontId::proportional(size * 0.6);
        painter.write(rect.right_center(), egui::Align2::RIGHT_CENTER, tempo, font, ui.visuals().text_color());
        return;
    }
    let center = rect.center();
    painter.write(center - vec2(0.0, up), egui::Align2::CENTER_CENTER, bpm, egui::FontId::proportional(size), strong);
    if below {
        let at = center + vec2(0.0, size * 0.6);
        let font = egui::FontId::proportional((size * 0.6).max(8.0));
        painter.write(at, egui::Align2::CENTER_CENTER, tempo, font, ui.visuals().text_color());
    }
}

/// Draws in `rect`, whatever comes around it; nothing sticks out of it.
fn inside<R>(ui: &mut Ui, rect: Rect, salt: impl std::hash::Hash, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let builder = UiBuilder::new().id_salt(salt).max_rect(rect);
    let mut child = ui.new_child(builder.layout(egui::Layout::top_down(egui::Align::Min)));
    child.shrink_clip_rect(rect.expand(1.0));
    contents(&mut (&mut child).into())
}

/// A place filled by the one thing drawn in it.
fn fill_cell(ui: &mut Ui, rect: Rect, salt: impl std::hash::Hash, contents: impl FnOnce(&mut Ui)) {
    let builder = UiBuilder::new().id_salt(salt).max_rect(rect);
    let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
    let mut child = ui.new_child(builder.layout(layout));
    child.shrink_clip_rect(rect.expand(1.0));
    child.spacing_mut().button_padding.x = 2.0;
    child.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    contents(&mut (&mut child).into());
}

/// `rect` in parts side by side, as wide as their weights.
fn beside(rect: Rect, weights: &[f32]) -> Vec<Rect> {
    let gap = base(GAP).min(rect.width() * 0.02);
    let room = rect.width() - gap * (weights.len() as f32 - 1.0);
    let all: f32 = weights.iter().sum();
    let mut x = rect.left();
    let part = |weight: &f32| {
        let part = Rect::from_min_max(pos2(x, rect.top()), pos2(x + room * weight / all, rect.bottom()));
        x = part.right() + gap;
        part
    };
    weights.iter().map(part).collect()
}

/// `rect` in parts one on the other, as high as their weights.
fn stacked(rect: Rect, weights: &[f32]) -> Vec<Rect> {
    let gap = base(GAP).min(rect.height() * 0.04);
    let room = rect.height() - gap * (weights.len() as f32 - 1.0);
    let all: f32 = weights.iter().sum();
    let mut y = rect.top();
    let part = |weight: &f32| {
        let part = Rect::from_min_max(pos2(rect.left(), y), pos2(rect.right(), y + room * weight / all));
        y = part.bottom() + gap;
        part
    };
    weights.iter().map(part).collect()
}

/// Parts of a control side by side, filling its place; `part` fills each.
fn split(ui: &mut Ui, weights: &[f32], mut part: impl FnMut(&mut Ui, usize)) {
    for (i, rect) in beside(ui.max_rect(), weights).into_iter().enumerate() {
        fill_cell(ui, rect, i, |ui| part(ui, i));
    }
}

/// Around a deck, for its frame.
pub(super) const FRAME: f32 = 4.0;

/// A section in the place `ui` is.
fn draw_section(ui: &mut Ui, section: Section, p: &mut Parts<'_>) {
    let rect = ui.max_rect();
    match section {
        Section::Track => return track_bar(ui, p),
        Section::Overview => return draw_element(ui, DeckElement::Overview, p),
        // (The app draws the waveform.)
        Section::Waveform | Section::Space(..) => return,
        _ => {}
    }
    let outline =
        if crate::skin::on_black() { Stroke::NONE } else { Stroke::new(1.0_f32, crate::skin::gray(48)) };
    let fill = ui.visuals().faint_bg_color;
    ui.painter().rect(rect, crate::skin::corner(6.0), fill, outline, egui::StrokeKind::Inside);
    let inner = rect.shrink(base(PAD));
    inside(ui, inner, "inner", |ui| match section {
        Section::Play => play_buttons(ui, p),
        Section::Pads if p.only_hot_cues => {
            let deck = &mut *p.deck;
            let was = (deck.pad_mode, deck.memory_list, deck.grid_edit);
            (deck.pad_mode, deck.memory_list, deck.grid_edit) = (PadMode::HotCue, false, false);
            pads_section(ui, p);
            (p.deck.pad_mode, p.deck.memory_list, p.deck.grid_edit) = was;
        }
        Section::Pads => pads_section(ui, p),
        Section::Jump if p.layout.stacked.contains(&Section::Jump) => draw_element(ui, DeckElement::BeatJump, p),
        Section::CueList => cue_list(ui, p),
        Section::Tempo => draw_element(ui, DeckElement::TempoDisplay, p),
        Section::Fader => fader_section(ui, p),
        _ => button_section(ui, section, p),
    });
}

/// Buttons in as many lines as it takes, filling their place.
fn button_section(ui: &mut Ui, section: Section, p: &mut Parts<'_>) {
    let mut rect = ui.max_rect();
    let elements = shown(p.layout, section);
    let lines = button_lines(&elements, !p.layout.filled, rect.width(), rect.height());
    let count = lines.len() as f32;
    let title = section.title();
    if !title.is_empty() && rect.height() >= base(count * LINE[0] + (count - 1.0) * GAP + TITLE) {
        let font = egui::FontId::proportional(9.5);
        let color = ui.visuals().weak_text_color();
        ui.painter().write(rect.left_top(), egui::Align2::LEFT_TOP, title, font, color);
        rect.min.y += base(TITLE);
    }
    // The beat loops twice as high, where there is room for all of them.
    let roomy = rect.height() >= base((count + 1.0) * (LINE[0] + GAP));
    let weight = |line: &std::ops::Range<usize>| {
        if roomy && elements[line.clone()].contains(&DeckElement::BeatLoops) { 2.0 } else { 1.0 }
    };
    let weights: Vec<f32> = lines.iter().map(weight).collect();
    let most = base(weights.iter().sum::<f32>() * (LINE[2] + GAP));
    if rect.height() > most {
        rect = Rect::from_center_size(rect.center(), vec2(rect.width(), most));
    }
    for (row, line) in stacked(rect, &weights).into_iter().zip(lines) {
        let widths: Vec<f32> = elements[line.clone()].iter().map(|e| units(*e)).collect();
        for (cell, &element) in beside(row, &widths).into_iter().zip(&elements[line]) {
            fill_cell(ui, cell, element.label().to_string(), |ui| draw_element(ui, element, p));
        }
    }
}

/// CUE and Play as big as fits: side by side, or one on the other.
fn play_buttons(ui: &mut Ui, p: &mut Parts<'_>) {
    let elements = shown(p.layout, Section::Play);
    let (rect, count) = (ui.max_rect(), elements.len().max(1) as f32);
    let gap = base(GAP);
    let across = ((rect.width() - gap * (count - 1.0)) / count).min(rect.height());
    let down = ((rect.height() - gap * (count - 1.0)) / count).min(rect.width());
    let (size, step) = if across >= down {
        (across, vec2(across + gap, 0.0))
    } else {
        (down, vec2(0.0, down + gap))
    };
    let first = rect.center() - step * (count - 1.0) / 2.0;
    for (i, element) in elements.into_iter().enumerate() {
        let place = Rect::from_center_size(first + step * i as f32, vec2(size, size));
        inside(ui, place, i, |ui| draw_element(ui, element, p));
    }
}

/// The pads, with their modes over them, or beside them where that is
/// usual.
fn pads_section(ui: &mut Ui, p: &mut Parts<'_>) {
    let rect = ui.max_rect();
    let modes = p.layout.is_shown(DeckElement::PadModes);
    let pads = p.layout.is_shown(DeckElement::Pads);
    let gap = base(GAP);
    let (tabs, rest) = match (modes, pads) {
        (false, _) => (None, rect),
        (true, false) => (Some(rect), rect),
        (true, true) if p.layout.platter && rect.height() >= 130.0 && rect.width() >= 250.0 => {
            let width = base(38.0);
            let tabs = rect.with_max_x(rect.left() + width);
            (Some(tabs), rect.with_min_x(tabs.right() + gap))
        }
        (true, true) => {
            let height = (rect.height() * 0.18).clamp(16.0, base(28.0));
            let tabs = rect.with_max_y(rect.top() + height);
            (Some(tabs), rect.with_min_y(tabs.bottom() + gap))
        }
    };
    if let Some(tabs) = tabs {
        inside(ui, tabs, "modes", |ui| draw_element(ui, DeckElement::PadModes, p));
    }
    if pads {
        inside(ui, rest, "pads", |ui| draw_element(ui, DeckElement::Pads, p));
    }
}

/// The tempo fader as high as there is room, with its buttons.
fn fader_section(ui: &mut Ui, p: &mut Parts<'_>) {
    use DeckElement as E;
    let rect = ui.max_rect();
    let elements = shown(p.layout, Section::Fader);
    // The range on top, the rest under the fader.
    let order: Vec<E> = [E::TempoRange, E::TempoFader, E::Nudge, E::TempoReset]
        .into_iter()
        .filter(|e| elements.contains(e))
        .collect();
    let buttons = order.iter().filter(|e| **e != E::TempoFader).count() as f32;
    let gap = base(GAP);
    let fader = order.contains(&E::TempoFader);
    let line = if fader { base(24.0).min(rect.height() * 0.2) } else { rect.height() };
    let line = line.min((rect.height() - gap * (buttons - 1.0)) / buttons.max(1.0)).min(base(34.0));
    let slider = rect.height() - buttons * (line + gap);
    let mut y = rect.top();
    for element in order {
        let height = if element == E::TempoFader { slider } else { line };
        let mut place = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), height));
        if element == E::TempoFader {
            // egui draws a slider at the left of its place.
            place = Rect::from_center_size(place.center(), vec2(ui.spacing().interact_size.y, height));
        }
        fill_cell(ui, place, element.label().to_string(), |ui| draw_element(ui, element, p));
        y += height + gap;
    }
}

/// The track's bar: the deck, the title and artist on the left, the BPM and
/// times on the right, in one to three lines as fits.
fn track_bar(ui: &mut Ui, p: &mut Parts<'_>) {
    let rect = ui.max_rect();
    let color = crate::skin::deck(p.index);
    ui.painter().rect_filled(rect, crate::skin::corner(4.0), ui.visuals().faint_bg_color);
    let edge = rect.with_max_x(rect.left() + 3.0);
    ui.painter().rect_filled(edge, crate::skin::corner(2.0), color);
    let inner = Rect::from_min_max(rect.min + vec2(8.0, 1.0), rect.max - vec2(5.0, 1.0));
    if rect.height() >= BIG_TRACK - 6.0 {
        let rows = stacked(inner, &[18.0, 23.0, 17.0, 28.0]);
        bar_line(ui, rows[0], p, eject, deck_name);
        bar_line(ui, rows[1], p, |_, _| {}, |ui, p| title(ui, p, 18.0, false));
        bar_line(ui, rows[2], p, |_, _| {}, artist);
        bar_line(ui, rows[3], p, |_, _| {}, |ui, p| {
            bpm(ui, p, 24.0);
            times(ui, p, 19.0);
            details(ui, p);
        });
        return;
    }
    let lines = match rect.height() {
        h if h >= 58.0 && rect.width() < NARROW_TRACK => 3,
        h if h >= 38.0 => 2,
        _ => 1,
    };
    let rows = stacked(inner, &vec![1.0; lines]);
    match lines {
        1 => bar_line(
            ui,
            rows[0],
            p,
            |ui, p| {
                eject(ui, p);
                times(ui, p, 15.0);
                bpm(ui, p, 15.0);
            },
            |ui, p| {
                deck_name(ui, p);
                title(ui, p, 14.0, true);
            },
        ),
        2 => {
            bar_line(
                ui,
                rows[0],
                p,
                |ui, p| {
                    eject(ui, p);
                    times(ui, p, 17.0);
                    bpm(ui, p, 19.0);
                },
                |ui, p| {
                    deck_name(ui, p);
                    title(ui, p, 16.0, false);
                },
            );
            bar_line(ui, rows[1], p, details, artist);
        }
        _ => {
            bar_line(ui, rows[0], p, eject, deck_name);
            bar_line(ui, rows[1], p, |_, _| {}, |ui, p| title(ui, p, 14.0, true));
            bar_line(ui, rows[2], p, |ui, p| times(ui, p, 14.0), |ui, p| bpm(ui, p, 15.0));
        }
    }
}

/// A line of the track's bar: `right` against its right side, and `left` in
/// what that leaves.
fn bar_line(
    ui: &mut Ui,
    rect: Rect,
    p: &mut Parts<'_>,
    right: impl FnOnce(&mut Ui, &mut Parts<'_>),
    left: impl FnOnce(&mut Ui, &mut Parts<'_>),
) {
    let mut line = |salt: &str, rect: Rect, layout: egui::Layout| {
        let mut child = ui.new_child(UiBuilder::new().id_salt((salt, rect.top() as i32)).max_rect(rect).layout(layout));
        child.shrink_clip_rect(rect.expand2(vec2(1.0, 3.0)));
        child.spacing_mut().interact_size.y = rect.height().min(18.0);
        child.spacing_mut().button_padding.y = 0.0;
        child.spacing_mut().item_spacing.x = 7.0;
        child
    };
    let mut child = line("right", rect, egui::Layout::right_to_left(egui::Align::Center));
    right(&mut (&mut child).into(), p);
    let used = child.min_rect();
    let edge = if used.width() > 1.0 { used.left() - 8.0 } else { rect.right() };
    let rest = rect.with_max_x(edge.max(rect.left()));
    let mut child = line("left", rest, egui::Layout::left_to_right(egui::Align::Center));
    left(&mut (&mut child).into(), p);
}

fn deck_name(ui: &mut Ui, p: &mut Parts<'_>) {
    let index = p.index;
    if p.layout.is_shown(DeckElement::Header) {
        let name = if ui.available_width() > 260.0 {
            fill(tr("DECK {}"), &[&(index + 1)])
        } else {
            keep!("{}", index + 1)
        };
        ui.label(RichText::new(name).strong().color(crate::skin::deck(index)));
        // Two decks shown: the other deck on this side, lit while it plays
        // unseen.
        if let Some((other, playing)) = p.other_deck {
            let label = RichText::new(keep!("⇄ {}", other + 1)).small().strong();
            let label = if playing { label.color(crate::skin::deck(other)) } else { label.weak() };
            let hint = if playing {
                fill(tr("Show deck {} (playing)"), &[&(other + 1)])
            } else {
                fill(tr("Show deck {} here"), &[&(other + 1)])
            };
            if ui.small_button(label).on_hover_text(hint).clicked() {
                p.out.switch_to = Some(other);
            }
        }
        if p.deck.sync {
            ui.label(RichText::new(tr("SYNC")).small().strong().color(crate::skin::accent()));
        }
        if p.is_master {
            ui.label(RichText::new(tr("MASTER")).small().strong().color(CUE_COLOR));
        }
    }
    if let Some(title) = p.deck.loading_title() {
        ui.spinner();
        let loading = fill(tr("Loading {}…"), &[&data(title.to_owned())]);
        ui.add(egui::Label::new(loading).truncate());
    }
}

fn eject(ui: &mut Ui, p: &mut Parts<'_>) {
    if p.deck.track.is_none() || !p.layout.is_shown(DeckElement::Header) {
        return;
    }
    let locked = p.load_lock && p.engine.is_playing(p.index);
    let hint = if locked {
        tr("Eject/Load Lock: stop the deck first")
    } else {
        tr("Take the track off this deck")
    };
    let button = egui::Button::new(RichText::new(keep!("⏏")).size(12.0));
    let eject = ui.add_enabled(!locked, button).on_hover_text(&hint).on_disabled_hover_text(hint);
    p.out.eject = eject.clicked();
}

/// The title, dragged to a playlist or another deck; with the artist after
/// it when `artist`.
fn title(ui: &mut Ui, p: &mut Parts<'_>, size: f32, artist: bool) {
    if artist && let Some(err) = &p.deck.error {
        ui.add(egui::Label::new(RichText::new(err).color(WARN)).truncate()).on_hover_text(err);
        return;
    }
    if !p.layout.is_shown(DeckElement::Title) || p.deck.loading_title().is_some() {
        return;
    }
    let Some(track) = &p.deck.track else {
        let empty = if artist { tr("Empty — double-click a track in the library") } else { tr("Empty") };
        ui.add(egui::Label::new(RichText::new(empty).size(size).weak()).truncate());
        return;
    };
    let text = if artist && !track.artist.is_empty() {
        keep!("{} — {}", track.title, track.artist)
    } else {
        data(&track.title)
    };
    let label = egui::Label::new(RichText::new(text).size(size).strong()).truncate().selectable(false);
    let response = ui
        .add(label.sense(Sense::drag()))
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(tr("Drag to a playlist, deck or channel"));
    p.out.drag_track |= response.drag_started();
}

fn artist(ui: &mut Ui, p: &mut Parts<'_>) {
    if let Some(err) = &p.deck.error {
        ui.add(egui::Label::new(RichText::new(err).color(WARN)).truncate()).on_hover_text(err);
        return;
    }
    if !p.layout.is_shown(DeckElement::Title) {
        return;
    }
    let text = match &p.deck.track {
        Some(track) => RichText::new(data(&track.artist)),
        None => RichText::new(tr("Double-click a track in the library")).weak(),
    };
    ui.add(egui::Label::new(text).truncate().selectable(false));
}

fn bpm(ui: &mut Ui, p: &mut Parts<'_>, size: f32) {
    if !p.layout.is_shown(DeckElement::Info) {
        return;
    }
    let text = match &p.deck.track {
        Some(_) => RichText::new(crate::deck::format_bpm(p.deck.current_bpm().unwrap_or(0.0))),
        None => RichText::new(keep!("---.--")).weak(),
    };
    ui.label(text.size(size).monospace().strong()).on_hover_text(tr("BPM"));
    if p.deck.track.is_some() && p.deck.is_analysing() {
        ui.spinner().on_hover_text(tr("Detecting the beat grid and key"));
    }
}

/// The time played and left.
fn times(ui: &mut Ui, p: &mut Parts<'_>, size: f32) {
    let Some(track) = &p.deck.track else { return };
    if !p.layout.is_shown(DeckElement::Info) {
        return;
    }
    let position = p.engine.position_secs(p.index);
    let left = track.duration - position;
    let remaining = RichText::new(keep!("-{}", format_time(left))).size(size).monospace();
    let remaining = match end_warning(ui, p.end_warning, left, p.engine.is_playing(p.index)) {
        Some(true) => remaining.color(RED),
        _ => remaining.weak(),
    };
    let played = RichText::new(format_time(position)).size(size).monospace();
    if ui.layout().prefer_right_to_left() {
        ui.label(remaining);
        if ui.available_width() > 200.0 {
            ui.label(played);
        }
    } else {
        ui.label(played);
        ui.label(remaining);
    }
}

/// From the right: the key, the tempo, the gain, and the bars, as many as
/// there is room for.
fn details(ui: &mut Ui, p: &mut Parts<'_>) {
    let deck = &mut *p.deck;
    let Some(track) = &deck.track else { return };
    if !p.layout.is_shown(DeckElement::Info) {
        return;
    }
    // The artist keeps some of the line.
    const ARTIST: f32 = 90.0;
    if let Some(heard) = deck.heard_key() {
        // The key heard now; the shift in semitones when there is one.
        let shifted = deck.key() != Some(heard);
        let mut text = format_key(heard, deck.prefs.key_notation);
        if deck.key_shift != 0 {
            text += data(format!(" {:+}", deck.key_shift));
        }
        let color = if deck.key_synced {
            crate::skin::accent()
        } else if shifted {
            WARN
        } else {
            ui.visuals().text_color()
        };
        ui.label(RichText::new(text).monospace().color(color));
    } else if let Some(key) = &track.key {
        ui.label(RichText::new(display_key(key, deck.prefs.key_notation)).monospace());
    }
    ui.label(RichText::new(keep!("{:+.2}%", (deck.tempo_ratio() - 1.0) * 100.0)).monospace());
    let position = p.engine.position_secs(p.index);
    if ui.available_width() > ARTIST + 60.0 {
        let (bar, beat) = track.bar_and_beat(position);
        ui.label(RichText::new(keep!("{bar}.{beat}")).monospace()).on_hover_text(tr("Bar and beat"));
    }
    if ui.available_width() > ARTIST + 80.0
        && let Some(beats) = track.beats_to_next_memory(position)
    {
        let color = if beats <= 16 { CUE_COLOR } else { ui.visuals().weak_text_color() };
        let bars = fill(tr("{} Bars"), &[&crate::deck::bars_label(beats)]);
        ui.label(RichText::new(bars).small().monospace().color(color))
            .on_hover_text(tr("Bars.beats to the next memory cue"));
    }
    if !deck.prefs.auto_gain || ui.available_width() < ARTIST + 60.0 {
        return;
    }
    let mut gain = track.gain_db;
    let response = ui
        .add(
            egui::DragValue::new(&mut gain)
                .range(crate::deck::TRACK_GAIN_DB)
                .speed(0.05)
                .fixed_decimals(1)
                .custom_formatter(|v, _| format!("{v:+.1} dB")),
        )
        .on_hover_text(tr("Track gain: drag; right-click to re-measure"));
    let mut measured = None;
    response.context_menu(|ui| {
        if ui.button(tr("Measure again")).clicked() {
            measured = deck.measured_gain_db();
            ui.close();
        }
        if ui.button(tr("0 dB")).clicked() {
            measured = Some(0.0);
            ui.close();
        }
    });
    if let Some(db) = measured.or(response.changed().then_some(gain)) {
        deck.set_track_gain(db, p.engine);
    }
}

/// A white outline and, in the top corner, how many times it is queued.
fn queued_badge(ui: &Ui, rect: egui::Rect, times: usize) {
    let painter = ui.painter();
    painter.rect_stroke(rect, crate::skin::corner(4.0), Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Inside);
    let font = egui::FontId::proportional(12.0);
    let galley = painter.one_line(data(times.to_string()), font, Color32::BLACK);
    let size = galley.size() + vec2(6.0, 2.0);
    let corner = egui::Rect::from_min_size(rect.right_top() + vec2(-size.x - 3.0, 3.0), size);
    painter.rect_filled(corner, crate::skin::corner(3.0), Color32::WHITE);
    painter.galley(corner.min + vec2(3.0, 1.0), galley, Color32::BLACK);
}

/// The track's sections as a row of labels (under the overview), each as
/// wide as its part of the track, the one playing lit and the ones `queued`
/// outlined, with how many times. Returns the one clicked with Shift (its
/// index, and the keys held) and the one the mouse button is down on
/// without Shift (it plays while held with `gate`).
fn section_labels(
    ui: &mut Ui,
    rect: egui::Rect,
    track: &crate::deck::LoadedTrack,
    queued: &[crate::deck::Queued],
    position: f64,
    gate: bool,
    id: egui::Id,
) -> (Option<(usize, egui::Modifiers)>, Option<usize>) {
    ui.painter().rect_filled(rect, crate::skin::corner(2.0), ui.visuals().extreme_bg_color);
    if track.sections.is_empty() || track.duration <= 0.0 {
        return (None, None);
    }
    let modifiers = ui.input(|input| input.modifiers);
    let x_of = |t: f64| rect.left() + (t / track.duration).clamp(0.0, 1.0) as f32 * rect.width();
    let font = egui::FontId::proportional((rect.height() * 0.62).clamp(9.0, 13.0));
    let (mut clicked, mut held) = (None, None);
    for (i, section) in track.sections.iter().enumerate() {
        let (left, right) = (x_of(section.start) + 1.0, x_of(section.end) - 1.0);
        let area = egui::Rect::from_x_y_ranges(left..=right.max(left + 2.0), rect.y_range());
        let length = crate::sections::length_text(section, &track.beats);
        let click = if gate {
            tr("hold to play from here, back here on release (GATE; a playing deck jumps)")
        } else {
            tr("click to play from here")
        };
        let response = ui.interact(area, id.with(i), Sense::click_and_drag()).on_hover_text(fill(tr("{} · {}: {}; Shift-click to play it when the section \
             playing ends (again to play it once more); Shift-Option-click to take one off"), &[&section.kind.label(), &length, &click]));
        let color = section.kind.color();
        let playing = position >= section.start && position < section.end;
        let fill = match (playing, response.hovered()) {
            (true, _) => color.gamma_multiply(0.85),
            (false, true) => color.gamma_multiply(0.45),
            (false, false) => color.gamma_multiply(0.22),
        };
        let painter = ui.painter_at(rect);
        painter.rect_filled(area, crate::skin::corner(3.0), fill);
        // The name, shorter when it doesn't fit, then the bars, or nothing;
        // queued, with a badge of how many times.
        let times = queued.iter().filter(|&&q| q == crate::deck::Queued::Section(i)).count();
        let badge = (times > 0).then(|| {
            painter.one_line(data(times.to_string()), font.clone(), Color32::BLACK)
        });
        let badge_width = badge.as_ref().map_or(0.0, |b| b.size().x + 8.0);
        let text_color = if playing { Color32::BLACK } else { color };
        let bars = track.beats.iter().filter(|b| {
            b.1 == 1 && b.0 >= section.start - 0.01 && b.0 < section.end - 0.01
        });
        let names = [section.kind.label(), section.kind.short_label(), data(bars.count().to_string())];
        for name in names {
            let galley = painter.one_line(name, font.clone(), text_color);
            if galley.size().x + badge_width <= area.width() - 4.0 {
                let width = galley.size().x + badge_width;
                let middle = area.center();
                let at = egui::pos2(middle.x - width / 2.0, middle.y - galley.size().y / 2.0);
                painter.galley(at, galley.clone(), text_color);
                if let Some(badge) = &badge {
                    let left = at.x + galley.size().x + 4.0;
                    let size = badge.size() + vec2(4.0, 0.0);
                    let top = area.center().y - size.y / 2.0;
                    let back = egui::Rect::from_min_size(egui::pos2(left, top), size);
                    painter.rect_filled(back, crate::skin::corner(3.0), Color32::WHITE);
                    painter.galley(back.min + vec2(2.0, 0.0), badge.clone(), Color32::BLACK);
                }
                break;
            }
        }
        if times > 0 {
            let outline = Stroke::new(2.0_f32, Color32::WHITE);
            painter.rect_stroke(area, crate::skin::corner(3.0), outline, egui::StrokeKind::Inside);
        }
        if modifiers.shift {
            if response.clicked() {
                clicked = Some((i, modifiers));
            }
        } else if response.is_pointer_button_down_on()
            && ui.input(|input| input.pointer.primary_down())
        {
            held = Some(i);
        }
    }
    (clicked, held)
}

/// Track End Warning for a deck `remaining` seconds from the end: `None`
/// when off or not near the end, else whether the blink is lit now. Once a
/// second, twice a second in the last 10.
fn end_warning(ui: &Ui, warning: f64, remaining: f64, playing: bool) -> Option<bool> {
    if warning <= 0.0 || !playing || remaining > warning || remaining <= 0.0 {
        return None;
    }
    let rate = if remaining <= 10.0 { 2.0 } else { 1.0 };
    Some((ui.input(|i| i.time) * rate).fract() < 0.5)
}

fn draw_element(ui: &mut Ui, element: DeckElement, p: &mut Parts<'_>) {
    use DeckElement as E;
    let index = p.index;
    let deck = &mut *p.deck;
    let engine = &mut *p.engine;
    let playing = engine.is_playing(index);
    let position = engine.position_secs(index);
    match element {
        // Drawn as sections.
        E::Waveform | E::CueList => {}
        // In the track's bar.
        E::Header | E::Title | E::Info => {}
        E::Overview => {
            let place = ui.max_rect();
            let width = place.width();
            // Below it the sections as labels to click, and with stems which
            // parts of the track have them (room kept without them, so every
            // deck looks the same). Without the labels where it is low.
            let labels_height = if place.height() < 46.0 { 0.0 } else { (place.height() * 0.28).clamp(15.0, 20.0) };
            let strip_height = 3.0;
            let below = strip_height + 2.0 + if labels_height > 0.0 { labels_height + 2.0 } else { 0.0 };
            let height = place.height() - below;
            let Some(track) = &deck.track else {
                let (whole, _) = ui.allocate_exact_size(place.size(), Sense::hover());
                let rect = egui::Rect::from_min_size(whole.min, vec2(width, height));
                ui.painter().rect_filled(rect, crate::skin::corner(2.0), ui.visuals().extreme_bg_color);
                return;
            };
            let strip = match &deck.stems {
                crate::deck::Stems::Ready(layers) => Some((layers.clone(), strip_height)),
                _ => None,
            };
            let (whole, response) = ui.allocate_exact_size(place.size(), Sense::click_and_drag());
            let rect = egui::Rect::from_min_size(whole.min, vec2(width, height));
            let hot_cues = hot_cue_marks(track);
            let (memory_cues, memory_loops) = track.memory_marks();
            let markers = Markers {
                beats: &[],
                hot_cues: &hot_cues,
                memory_cues: &memory_cues,
                memory_loops: &memory_loops,
                cue_point: deck.cue_point,
                active_loop: deck.loop_region.map(|r| (r, deck.loop_active)),
                grid_strength: 0.0,
                cue_size: 1.0,
                slip: engine.slip_position_secs(index),
                sections: &track.sections,
                phrase_ticks: &track.phrase_ticks,
            };
            let shown = engine.display_position_secs(index);
            draw_overview(&ui.painter_at(rect), rect, &track.waveform, shown, track.duration, &markers);
            let labels = egui::Rect::from_min_size(
                rect.left_bottom() + vec2(0.0, 2.0),
                vec2(width, labels_height),
            );
            let id = ui.id().with(("section labels", index));
            let (clicked, held) = if labels_height > 0.0 {
                section_labels(ui, labels, track, &deck.section_queue, shown, deck.hot_cue_gate, id)
            } else {
                (None, None)
            };
            if !track.sections.is_empty() && labels_height > 0.0 {
                let target = crate::tour::Target::SectionLabels;
                crate::tour::mark_first(ui.ctx(), labels, target, false);
            }
            if p.grey_played {
                // The sections too, and a line through both that stands out
                // on any waveform.
                let both = rect.union(labels);
                let x = rect.left() + (shown / track.duration).clamp(0.0, 1.0) as f32 * rect.width();
                let painter = ui.painter_at(both.expand(1.0));
                let played = egui::Rect::from_x_y_ranges(both.left()..=x, both.y_range());
                painter.rect_filled(played, 0.0, Color32::from_rgba_unmultiplied(48, 48, 48, 185));
                let line = [egui::pos2(x, both.top()), egui::pos2(x, both.bottom())];
                painter.line_segment(line, Stroke::new(7.0_f32, Color32::BLACK));
                painter.line_segment(line, Stroke::new(3.0_f32, Color32::WHITE));
            }
            if let Some((layers, h)) = &strip {
                let under = egui::Rect::from_min_size(
                    pos2(place.left(), place.bottom() - *h),
                    vec2(width, *h),
                );
                stems_strip(ui, under, layers);
            }
            if end_warning(ui, p.end_warning, track.duration - shown, playing) == Some(true) {
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, crate::skin::corner(2.0), RED.gamma_multiply(0.3));
                painter.rect_stroke(rect, crate::skin::corner(2.0), Stroke::new(2.0_f32, RED), egui::StrokeKind::Inside);
            }
            if let Some(pointer) = response
                .interact_pointer_pos()
                .filter(|p| rect.contains(*p))
                .filter(|_| response.clicked() || response.dragged())
            {
                // Needle Lock: no jumping around a playing track.
                if !(p.needle_lock && playing) {
                    let seconds = overview_time(rect, pointer, track.duration);
                    deck.seek(seconds, engine);
                }
            }
            if let Some((section, modifiers)) = clicked {
                let item = crate::deck::Queued::Section(section);
                if modifiers.alt {
                    deck.unqueue(item);
                } else {
                    // Played when the one playing ends.
                    deck.queue(item, engine);
                }
            }
            // Pressed: plays from there (with GATE, while held); let go:
            // a gated section goes back to its start.
            if held != deck.section_held() {
                deck.section_released(engine);
                let start = held.and_then(|i| deck.track.as_ref()?.sections.get(i).map(|s| s.start));
                if let (Some(i), Some(start)) = (held, start) {
                    deck.section_pressed(i, start, engine);
                }
            }
        }
        E::Cue => {
            // Lit while held, or paused at the cue point (like a CDJ).
            let at_cue = deck.track.is_some() && !playing && (position - deck.cue_point).abs() < crate::deck::AT_CUE;
            let size = ui.max_rect().width().min(ui.max_rect().height());
            let cue = round_button(ui, RoundIcon::Text(keep!("CUE")), CUE_COLOR, at_cue || *p.cue_held, size);
            let held = cue.is_pointer_button_down_on();
            if held && !*p.cue_held {
                deck.cue_pressed(engine);
            } else if !held && *p.cue_held {
                deck.cue_released(engine);
            }
            *p.cue_held = held;
        }
        E::Play => {
            let icon = if playing { RoundIcon::Pause } else { RoundIcon::Play };
            let size = ui.max_rect().width().min(ui.max_rect().height());
            if round_button(ui, icon, PLAY_COLOR, playing, size).clicked() {
                p.out.play = true;
            }
        }
        E::Sync => p.out.toggle_sync = toggle(ui, deck.sync, tr("BEAT SYNC")).clicked(),
        E::Master => p.out.make_master_pressed = toggle_in(ui, p.is_master, keep!("MASTER"), CUE_COLOR).clicked(),
        E::Quantize => {
            if toggle_in(ui, deck.quantize, keep!("Q"), RED)
                .on_hover_text(tr("Snap cues and loops to the beat"))
                .clicked()
            {
                deck.quantize = !deck.quantize;
            }
        }
        E::Vinyl => {
            if toggle(ui, deck.vinyl, tr("VINYL"))
                .on_hover_text(tr("Jog top scratches"))
                .clicked()
            {
                deck.vinyl = !deck.vinyl;
            }
        }
        E::QueueMode => {
            let button = toggle_in(ui, deck.queue_mode, keep!("CUE NEXT"), RED).on_hover_text(
                tr("SHIFT + a hot cue queues it instead of deleting it: it plays when the \
                 section playing ends (Shift-click a section to queue that)"),
            );
            let target = crate::tour::Target::QueueMode;
            crate::tour::mark_first(ui.ctx(), button.rect, target, button.clicked());
            if button.clicked() {
                deck.queue_mode = !deck.queue_mode;
            }
        }
        E::Slip => {
            if toggle_in(ui, deck.slip, keep!("SLIP"), RED)
                .on_hover_text(tr("Return where the track would be"))
                .clicked()
            {
                deck.toggle_slip(engine);
            }
        }
        E::LoopInOut => {
            let looping = deck.loop_active;
            // During a loop, IN / OUT adjust that end with the jog.
            let adjusting = |edge| deck.loop_adjust.is_some_and(|(e, _)| e == edge);
            let (in_adj, out_adj) =
                (adjusting(crate::deck::LoopEdge::In), adjusting(crate::deck::LoopEdge::Out));
            let adjust_tip = tr("During a loop: move this end with the jog; press again when done");
            split(ui, &[1.0, 1.0, 1.3], |ui, i| match i {
                0 => {
                    let lit = in_adj || (deck.loop_in.is_some() && !looping);
                    let label = if in_adj { keep!("IN ADJ") } else { keep!("IN") };
                    if toggle_in(ui, lit, label, CUE_COLOR).on_hover_text(&adjust_tip).clicked() {
                        deck.loop_in(engine);
                    }
                }
                1 => {
                    let label = if out_adj { keep!("OUT ADJ") } else { keep!("OUT") };
                    let lit = out_adj || (looping && !in_adj);
                    if toggle_in(ui, lit, label, CUE_COLOR).on_hover_text(&adjust_tip).clicked() {
                        deck.loop_out(engine);
                    }
                }
                _ => {
                    let label = if looping { keep!("EXIT") } else { keep!("RELOOP") };
                    if toggle_in(ui, looping, label, CUE_COLOR).clicked() {
                        deck.reloop_exit(engine);
                    }
                }
            });
        }
        E::LoopResize => {
            split(ui, &[1.0, 1.0], |ui, i| {
                let (label, factor, hover) =
                    if i == 0 { (keep!("½"), 0.5, tr("Halve the loop")) } else { (keep!("×2"), 2.0, tr("Double the loop")) };
                if press(ui, label).on_hover_text(hover).clicked() {
                    deck.resize_loop(factor, engine);
                }
            });
        }
        E::BeatLoops => {
            const BEATS: [f64; 8] = [0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];
            const FEW: [f64; 4] = [1.0, 4.0, 8.0, 16.0];
            // All of them on one or two lines where there is the room.
            let place = ui.max_rect();
            let lines: Vec<&[f64]> = if place.height() >= base(2.0 * LINE[0]) {
                BEATS.chunks(4).collect()
            } else if place.width() >= base(8.0 * 32.0) {
                vec![&BEATS]
            } else {
                vec![&FEW]
            };
            let now = deck.loop_region.filter(|_| deck.loop_active).zip(deck.track.as_ref());
            let now = now.map(|((from, to), track)| (to - from) * track.bpm / 60.0);
            for (rect, line) in stacked(place, &vec![1.0; lines.len()]).into_iter().zip(lines) {
                inside(ui, rect, ("loops", rect.top() as i32), |ui| {
                    split(ui, &vec![1.0; line.len()], |ui, i| {
                        let beats = line[i];
                        let lit = now.is_some_and(|now| (now / beats - 1.0).abs() < 0.02);
                        let button = toggle_in(ui, lit, beats_label(beats), CUE_COLOR);
                        if button.on_hover_text(fill(tr("{}-beat loop"), &[&beats_label(beats)])).clicked() {
                            deck.beat_loop(beats, engine);
                        }
                    });
                });
            }
        }
        E::BeatJump => {
            // JUMP ◀ − 4 beats + ▶: the arrows jump, − and + set how far.
            let size = deck.jump_size;
            let mut part = |ui: &mut Ui, i: usize| match i + 1 {
                1 => {
                    if press(ui, keep!("◀")).on_hover_text(tr("Jump back")).clicked() {
                        deck.beat_jump(-deck.jump_size, engine);
                    }
                }
                2 => {
                    let shorter = ui.add_enabled(size > 1.0 / 8.0, egui::Button::new(keep!("−")));
                    if shorter.on_hover_text(tr("Shorter jumps (½)")).clicked() {
                        deck.change_jump_size(0.5);
                    }
                }
                3 => {
                    let beats = if ui.max_rect().width() < 62.0 {
                        beats_label(size)
                    } else if size == 1.0 {
                        tr("1 beat")
                    } else {
                        fill(tr("{} beats"), &[&beats_label(size)])
                    };
                    ui.label(RichText::new(beats).monospace())
                        .on_hover_text(tr("How far ◀ ▶ jump"));
                }
                4 => {
                    let longer = ui.add_enabled(size < 64.0, egui::Button::new(keep!("+")));
                    if longer.on_hover_text(tr("Longer jumps (×2)")).clicked() {
                        deck.change_jump_size(2.0);
                    }
                }
                _ => {
                    if press(ui, keep!("▶")).on_hover_text(tr("Jump forward")).clicked() {
                        deck.beat_jump(deck.jump_size, engine);
                    }
                }
            };
            if p.layout.stacked.contains(&Section::Jump) {
                // ◀ ▶ over − 4 +.
                let rows = stacked(ui.max_rect(), &[1.2, 1.0]);
                let over = beside(rows[0], &[1.0, 1.0]).into_iter().zip([0, 4]);
                let under = beside(rows[1], &[0.8, 1.2, 0.8]).into_iter().zip([1, 2, 3]);
                for (cell, i) in over.chain(under) {
                    fill_cell(ui, cell, i, |ui| part(ui, i));
                }
            } else {
                split(ui, &[1.0, 0.8, 2.2, 0.8, 1.0], part);
            }
        }
        E::Gate => {
            if toggle(ui, deck.hot_cue_gate, tr("GATE"))
                .on_hover_text(tr("Hot cues play only while held"))
                .clicked()
            {
                deck.hot_cue_gate = !deck.hot_cue_gate;
            }
        }
        E::MemoryCall => {
            // ◀ MEMORY ▶, as on a CDJ.
            split(ui, &[1.0, 1.0], |ui, i| match i {
                0 => {
                    if press(ui, keep!("◀")).on_hover_text(tr("Previous memory cue")).clicked() {
                        deck.memory_call(false, engine);
                    }
                }
                _ => {
                    if press(ui, keep!("▶")).on_hover_text(tr("Next memory cue")).clicked() {
                        deck.memory_call(true, engine);
                    }
                }
            });
        }
        E::MemorySet => {
            split(ui, &[1.2, 1.8], |ui, i| {
                if i == 0 {
                    let set = press(ui, tr("SET"));
                    if set.on_hover_text(tr("Save the cue or loop as a memory cue")).clicked() {
                        deck.memory_set(engine);
                    }
                } else {
                    let delete = press(ui, tr("DELETE"));
                    if delete.on_hover_text(tr("Delete the memory cue here")).clicked() {
                        deck.memory_delete();
                    }
                }
            });
        }
        E::PadModes => {
            // The controller's mode buttons switch them too. Then the memory
            // list, in the pads' place.
            let place = ui.max_rect();
            let cells = if place.height() > place.width() {
                stacked(place, &[1.0; 9])
            } else {
                beside(place, &[1.0; 9])
            };
            for (i, cell) in cells.into_iter().enumerate() {
                fill_cell(ui, cell, i, |ui| {
                    let Some(&mode) = PadMode::ALL.get(i) else {
                        let hover = tr("MEMORY: the track's memory cues and loops, and which loop is active");
                        let lit = deck.memory_list && !deck.grid_edit;
                        if toggle(ui, lit, tr("MEM")).on_hover_text(hover).clicked() {
                            deck.grid_edit = false;
                            deck.memory_list = !deck.memory_list;
                        }
                        return;
                    };
                    let lit = deck.pad_mode == mode && !deck.grid_edit && !deck.memory_list;
                    if toggle(ui, lit, pad_mode_short(mode)).on_hover_text(mode.label()).clicked() {
                        deck.grid_edit = false;
                        deck.set_pad_mode(mode);
                    }
                });
            }
        }
        E::PadShift => {
            // SHIFT works like the controller's: latch it on screen or hold
            // the keyboard's Shift key. (The pads' ◀ ▶ are under them.)
            if toggle_in(ui, deck.screen_shift, keep!("SHIFT"), CUE_COLOR)
                .on_hover_text(tr("The pads' second functions (or hold Shift)"))
                .clicked()
            {
                deck.screen_shift = !deck.screen_shift;
            }
        }
        E::Pads if deck.grid_edit => {
            let pads = PadBox::new(ui, p.layout.platter, false);
            pads.show_in(ui, |ui| {
                pads.settings(ui, |ui| grid_editor(ui, deck, position, index, &mut p.out));
            });
        }
        E::Pads if deck.memory_list => {
            let pads = PadBox::new(ui, p.layout.platter, true);
            pads.show_in(ui, |ui| memory_list(ui, deck, engine, position, &pads, &mut p.out));
        }
        E::Pads if deck.pad_mode == PadMode::PadFx => {
            let shift_held = deck.screen_shift || ui.input(|i| i.modifiers.shift);
            pad_fx_area(ui, deck, p.effects, p.pad_held, &mut p.out, shift_held, index, p.layout.platter);
        }
        E::Pads if deck.pad_mode == PadMode::Stems => {
            stems_pads(ui, deck, engine, &mut p.out, p.stem_model, p.live_stems, p.layout.platter);
        }
        E::Pads => {
            let shift_held = deck.screen_shift || ui.input(|i| i.modifiers.shift);
            // Hot cues have nothing to set under them.
            let settings = deck.pad_mode != PadMode::HotCue
                && deck.pad_mode.parameter_action(true, shift_held).is_some();
            let pads = PadBox::new(ui, p.layout.platter, settings);
            pads.show_in(ui, |ui| {
                for row in pads.rows() {
                    ui.horizontal(|ui| {
                        for slot in row {
                            let face = pad_face(deck, slot, shift_held, p.effects, engine, index);
                            let text = RichText::new(face.label)
                                .strong()
                                .size(pads.text);
                            // Held pads must keep counting as held past egui's click time.
                            let (text, fill) = pads.face(text, face.fill);
                            let button = egui::Button::new(text)
                                .fill(fill)
                                .min_size(pads.pad)
                                .truncate()
                                .sense(Sense::click_and_drag());
                            let response = ui
                                .add_enabled(deck.track.is_some() || deck.pad_mode == PadMode::Sampler, button)
                                .on_hover_text(face.hover);
                            pads.bar(ui, response.rect, face.fill);
                            // A hot cue queued: outlined, with how many times.
                            let queued = crate::deck::Queued::HotCue(slot);
                            let times = deck.times_queued(queued);
                            if deck.pad_mode == PadMode::HotCue && times > 0 {
                                queued_badge(ui, response.rect, times);
                            }
                            let held = &mut p.pad_held[slot];
                            // Cmd/Ctrl-click: its colour, instead of playing it.
                            if deck.pad_mode == PadMode::HotCue
                                && held.is_none()
                                && ui.input(|i| i.modifiers.command)
                                && deck.hot_cue_color(slot).is_some()
                            {
                                if response.clicked() {
                                    p.out.pick_color = Some((CueRef::Hot(slot), response.rect.left_bottom()));
                                }
                                continue;
                            }
                            hold_pad(ui, &response, deck.pad_mode, slot, shift_held, held, &mut p.out);
                        }
                    });
                }
                // Under the pads, as the controller's ◀ ▶: what they do
                // (the jump distances, loop lengths, sampler bank, pages).
                let mode = deck.pad_mode;
                let (down, up) =
                    (mode.parameter_action(false, shift_held), mode.parameter_action(true, shift_held));
                if pads.footer && (down.is_some() || up.is_some()) && mode != PadMode::HotCue {
                    let caption = pad_parameter_caption(deck, p.effects, shift_held);
                    let (less, more) = match mode {
                        PadMode::BeatJump if shift_held => (tr("Shorter jumps (÷16)"), tr("Longer jumps (×16)")),
                        PadMode::BeatJump => (tr("Shorter jumps (½); Shift: ÷16"), tr("Longer jumps (×2); Shift: ×16")),
                        PadMode::BeatLoop => (tr("Shorter loops (½)"), tr("Longer loops (×2)")),
                        _ => (tr("Previous"), tr("Next")),
                    };
                    ui.horizontal(|ui| {
                        let side = (pads.size.x - 3.0 * PAD_GAP) / 4.0;
                        let arrow = |ui: &mut Ui, label: Text, action: Option<DeckAction>, hover: Text| {
                            let button = egui::Button::new(RichText::new(label).strong()).min_size(vec2(side, 0.0));
                            ui.add_enabled(action.is_some(), button).on_hover_text(hover).clicked()
                        };
                        if arrow(ui, keep!("<"), down, less) && let Some(action) = down {
                            p.out.pad_events.extend([(action, true), (action, false)]);
                        }
                        ui.add_sized(
                            vec2(2.0 * side + PAD_GAP, ui.spacing().interact_size.y),
                            egui::Label::new(RichText::new(caption).small().monospace()),
                        );
                        if arrow(ui, keep!(">"), up, more) && let Some(action) = up {
                            p.out.pad_events.extend([(action, true), (action, false)]);
                        }
                    });
                }
            });
        }
        E::TempoRange => {
            {
                let mut range = deck.tempo_range;
                egui::ComboBox::from_id_salt(("range", index))
                    .worded(RichText::new(range.label()).size(11.0))
                    .width(ui.available_width())
                    .choices(ui, |ui| {
                        for &option in &p.tempo_ranges {
                            ui.selectable_value(&mut range, option, option.label());
                        }
                    });
                if range != deck.tempo_range {
                    deck.set_tempo_range(range, engine);
                }
            }
        }
        E::MasterTempo => {
            if toggle_in(ui, deck.key_lock, keep!("MT"), RED)
                .on_hover_text(tr("Keep the key at any tempo"))
                .clicked()
            {
                deck.toggle_key_lock(engine);
            }
        }
        E::KeyShift => {
            {
                split(ui, &[1.0, 1.0, 1.0], |ui, i| match i {
                    0 => {
                        if press(ui, keep!("−")).on_hover_text(tr("Key down a semitone")).clicked() {
                            deck.set_key_shift(deck.key_shift - 1, engine);
                        }
                    }
                    1 => {
                        let shift = press(ui, keep!("{:+}", deck.key_shift));
                        if shift.on_hover_text(tr("Semitones; click to reset")).clicked() {
                            deck.set_key_shift(0, engine);
                        }
                    }
                    _ => {
                        if press(ui, keep!("+")).on_hover_text(tr("Key up a semitone")).clicked() {
                            deck.set_key_shift(deck.key_shift + 1, engine);
                        }
                    }
                });
            }
        }
        E::KeySyncTap => {
            split(ui, &[1.6, 1.0], |ui, i| {
                if i == 0 {
                    p.out.key_sync = toggle(ui, deck.key_synced, tr("KEY SYNC"))
                        .on_hover_text(tr("Match the master's key"))
                        .clicked();
                } else if press(ui, tr("TAP")).on_hover_text(tr("Tap the BPM")).clicked()
                    && let Some(bpm) = deck.tap_bpm()
                {
                    p.out.status = Some(fill(tr("Deck {}: BPM set to {} by tapping"), &[&(index + 1), &keep!("{:.2}", bpm)]));
                }
            });
        }
        E::GridEdit => {
            if toggle(ui, deck.grid_edit, tr("GRID"))
                .on_hover_text(tr("Edit the beat grid"))
                .clicked()
            {
                deck.grid_edit = !deck.grid_edit;
                deck.memory_list &= !deck.grid_edit;
            }
            // Without the pads on screen, the editor opens under the button.
            if deck.grid_edit && !p.pads_shown {
                let at = ui.max_rect().left_bottom() + vec2(0.0, 4.0);
                egui::Area::new(egui::Id::new(("grid editor", index)))
                    .order(egui::Order::Foreground)
                    .fixed_pos(at)
                    .show_in(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show_in(ui, |ui| {
                            ui.set_width(300.0);
                            ui.set_max_height(110.0);
                            grid_editor(ui, deck, position, index, &mut p.out);
                        });
                    });
            }
        }
        E::TempoFader => {
            // Like on a CDJ, pulling the fader down makes the track faster.
            let mut fader = -deck.tempo_fader;
            ui.spacing_mut().slider_width = ui.available_height();
            let slider = ui.add_enabled(
                deck.tempo_fader_active(),
                Slider::new(&mut fader, -1.0..=1.0).vertical().show_value(false),
            );
            if slider.changed() {
                deck.set_tempo_fader(crate::deck::fader_with_centre(-fader), engine);
            }
            slider.on_disabled_hover_text(tr("Follows the master (SYNC)"));
        }
        E::TempoDisplay => {
            let ranges = p.tempo_ranges.clone();
            tempo_display(ui, deck, engine, playing, position, index, &ranges, p.layout.platter, p.ring, &mut p.out.status);
        }
        E::TempoReset => {
            if press(ui, tr("RESET")).on_hover_text(tr("Tempo back to ±0")).clicked() {
                deck.reset_tempo(engine);
            }
        }
        E::Nudge => {
            split(ui, &[1.0, 1.0], |ui, i| {
                    let (label, steps, hover) =
                        if i == 0 { (keep!("−"), -3, tr("Nudge slower (hold)")) } else { (keep!("+"), 3, tr("Nudge faster (hold)")) };
                    let button = ui.add(egui::Button::new(label).sense(Sense::click_and_drag()));
                    if button.on_hover_text(hover).is_pointer_button_down_on() {
                        deck.jog(steps, engine);
                    }
            });
        }
    }
}

/// The beat-grid editor, shown in the pads' box while GRID is on.
fn grid_editor(
    ui: &mut Ui,
    deck: &mut Deck,
    position: f64,
    index: usize,
    out: &mut DeckOut,
) {
    let Some(track) = &deck.track else {
        ui.label(RichText::new(tr("Load a track to edit its beat grid")).weak());
        return;
    };
    let (straight, old_bpm) = (track.grid_is_straight(), track.grid_bpm());
    let width = ui.available_width();
    let row_height = ((ui.available_height() - 2.0 * PAD_GAP) / 3.0).clamp(18.0, 32.0);
    let size = (row_height * 0.5).min(14.0);
    let wide =
        |ui: &mut Ui, n: f32| vec2((ui.available_width() - (n - 1.0) * PAD_GAP) / n, row_height);
    let mut edited = false;
    ui.add_enabled_ui(straight, |ui| {
        ui.set_width(width);
        ui.horizontal(|ui| {
            // The main one: the grid's beat 1 goes where the needle is.
            let renumber = wide(ui, 4.0);
            let start = egui::Button::new(RichText::new(tr("GRID STARTS HERE")).strong().size(size))
                .fill(CUE_COLOR.gamma_multiply(0.35))
                .min_size(vec2(ui.available_width() - renumber.x - PAD_GAP, row_height));
            if ui
                .add(start)
                .on_hover_text(tr("Beat 1 here"))
                .clicked()
            {
                edited |= deck.downbeat_here(position);
            }
            if ui
                .add(egui::Button::new(keep!("1 ↻")).min_size(renumber))
                .on_hover_text(tr("Nearest beat starts the bar"))
                .clicked()
            {
                edited |= deck.renumber_here(position);
            }
        });
        // Moving the grid: 1, 10 and 100 ms a click.
        ui.horizontal(|ui| {
            let w = wide(ui, 6.0);
            for (label, ms) in [("◀◀◀", -100), ("◀◀", -10), ("◀", -1), ("▶", 1), ("▶▶", 10), ("▶▶▶", 100_i32)] {
                let way = if ms < 0 { tr("earlier") } else { tr("later") };
                if ui
                    .add(egui::Button::new(keep!("{label}")).min_size(w))
                    .on_hover_text(fill(tr("Move the grid {} ms {}"), &[&ms.abs(), &way]))
                    .clicked()
                {
                    edited |= deck.shift_grid(f64::from(ms) / 1000.0);
                }
            }
        });
        let mut bpm = old_bpm;
        let mut changed = false;
        ui.horizontal(|ui| {
            let w = wide(ui, 5.0);
            if ui.add(egui::Button::new(keep!("−")).min_size(w)).on_hover_text(tr("BPM −0.01")).clicked() {
                (bpm, changed) = (bpm - 0.01, true);
            }
            // Only a drag or typing counts: a BPM the field merely
            // shows (even one outside its range) is no edit.
            let field = ui
                .add_sized(
                    w,
                    egui::DragValue::new(&mut bpm)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .range(20.0..=999.0)
                        .clamp_existing_to_range(false),
                )
                .on_hover_text(tr("BPM: drag or type"));
            changed |= field.changed() && (field.dragged() || field.has_focus() || field.lost_focus());
            if ui.add(egui::Button::new(keep!("+")).min_size(w)).on_hover_text(tr("BPM +0.01")).clicked() {
                (bpm, changed) = (bpm + 0.01, true);
            }
            if ui.add(egui::Button::new(keep!("÷2")).min_size(w)).on_hover_text(tr("Halve the BPM")).clicked() {
                (bpm, changed) = (bpm / 2.0, true);
            }
            if ui.add(egui::Button::new(keep!("×2")).min_size(w)).on_hover_text(tr("Double the BPM")).clicked() {
                (bpm, changed) = (bpm * 2.0, true);
            }
        });
        // Kept to two decimals, like the display.
        if changed && (bpm - old_bpm).abs() > 1e-9 {
            edited |= deck.set_grid_bpm((bpm * 100.0).round() / 100.0);
        }
    })
    .response
    .on_disabled_hover_text(tr("Variable-tempo grids can't be edited yet"));
    if edited {
        let bpm = deck.track.as_ref().map_or(0.0, |t| t.bpm);
        out.status = Some(fill(tr("Deck {}: beat grid edited ({} BPM)"), &[&(index + 1), &keep!("{:.2}", bpm)]));
    }
}

/// Presses a pad while the pointer is down on it and lets go on release.
/// Shift-click or right-click is Shift + pad.
fn hold_pad(
    ui: &Ui,
    response: &egui::Response,
    mode: PadMode,
    slot: usize,
    shift_held: bool,
    held: &mut Option<DeckAction>,
    out: &mut DeckOut,
) {
    let down = |button| ui.input(|i| i.pointer.button_down(button));
    let on = response.is_pointer_button_down_on();
    let primary = on && down(egui::PointerButton::Primary);
    let secondary = on && down(egui::PointerButton::Secondary);
    match (*held, primary || secondary) {
        (None, true) => {
            if let Some(action) = mode.pad_action(slot as u8, secondary || shift_held) {
                out.pad_events.push((action, true));
                *held = Some(action);
            }
        }
        (Some(action), false) => {
            out.pad_events.push((action, false));
            *held = None;
        }
        _ => {}
    }
}

/// A strip under the overview showing which parts of the track have their
/// stems: lit where they play, dim where the deck still plays the original.
fn stems_strip(ui: &Ui, rect: egui::Rect, layers: &rofloxbox_audio::StemLayers) {
    let painter = ui.painter_at(rect);
    let lit = Color32::from_rgb(90, 200, 120);
    painter.rect_filled(rect, 1.0, lit.gamma_multiply(0.25));
    let ready: Vec<bool> = layers.ready_blocks().collect();
    let x = |block: usize| rect.left() + rect.width() * block as f32 / ready.len() as f32;
    let mut start = None;
    for (block, &done) in ready.iter().chain([&false]).enumerate() {
        match (done, start) {
            (true, None) => start = Some(block),
            (false, Some(from)) => {
                let run = egui::Rect::from_x_y_ranges(x(from)..=x(block), rect.y_range());
                painter.rect_filled(run, 0.0, lit);
                start = None;
            }
            _ => {}
        }
    }
    let share = layers.ready_share();
    ui.interact(rect, ui.id().with("stems strip"), Sense::hover()).on_hover_text(if share < 1.0 {
        crate::lang::fill(tr("Stems {}% ready"), &[&keep!("{:.0}", share * 100.0)])
    } else {
        tr("Stems ready")
    });
}

/// STEMS pad mode, like the GRV6's: pads 1–4 turn the vocals, instruments,
/// bass and drums off and on; 5 is Part Isolator; 6 shows the separation
/// (or starts it).
fn stems_pads(
    ui: &mut Ui,
    deck: &mut Deck,
    engine: &mut Engine,
    out: &mut DeckOut,
    stem_model: bool,
    live_stems: bool,
    bars: bool,
) {
    use crate::deck::Stems;
    let pads = PadBox::new(ui, bars, false);
    let size = pads.text;
    let loaded = deck.track.is_some();
    let ready = matches!(deck.stems, Stems::Ready(_));
    let line = if pads.one_line {
        egui::Layout::left_to_right(egui::Align::Min)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    // Both rows on one line where it is low.
    pads.show_in(ui, |ui| {
        ui.with_layout(line, |ui| {
        ui.horizontal(|ui| {
            for (part, label) in rofloxbox_control::STEM_PARTS.iter().enumerate() {
                let color = crate::skin::stem(part);
                let on = deck.stem_on[part] && deck.has_part(part);
                let text = RichText::new(keep!("{label}")).strong().size(size);
                let button = egui::Button::new(if on { text.color(Color32::BLACK) } else { text.color(color) })
                    .fill(if on { color.gamma_multiply(0.85) } else { crate::skin::gray(30) })
                    .min_size(pads.pad);
                let hover = if !ready {
                    tr("Available once the track is separated (pad 6)")
                } else if deck.has_part(part) {
                    crate::lang::fill(tr("Turn the {} off or on"), &[&data(label.to_lowercase())])
                } else {
                    tr("This stem model has no such part; it stays in INST")
                };
                if ui.add_enabled(ready && deck.has_part(part), button).on_disabled_hover_text(&hover).on_hover_text(&hover).clicked() {
                    deck.toggle_stem(part, engine);
                }
            }
        });
        ui.horizontal(|ui| {
            let iso = egui::Button::new(RichText::new(tr("ISOLATOR")).strong().size(size))
                .fill(if deck.part_isolator { crate::skin::accent().gamma_multiply(0.6) } else { crate::skin::gray(30) })
                .min_size(pads.pad);
            if ui
                .add_enabled(ready, iso)
                .on_hover_text(tr("HI / MID / LOW: vocal, inst, drums"))
                .clicked()
            {
                deck.toggle_part_isolator(engine);
            }
            let (label, hover, enabled) = match &deck.stems {
                Stems::Ready(layers) if layers.ready_share() < 1.0 => (
                    keep!("{:.0}%", layers.ready_share() * 100.0),
                    tr("Separating piece by piece; the parts already work where it's done"),
                    false,
                ),
                Stems::Ready(_) => (tr("READY"), tr("The track is separated"), false),
                Stems::Separating(percent) => (
                    percent.map_or(keep!("…"), |p| keep!("{p}%")),
                    tr("Separating; the track plays as it is meanwhile"),
                    false,
                ),
                Stems::Failed => (tr("RETRY"), tr("Separating failed (see the log); try again"), true),
                Stems::None if !live_stems => {
                    (tr("OFF"), tr("Stems are turned off in Settings, Stems"), false)
                }
                Stems::None if !stem_model => {
                    (tr("NO MODEL"), tr("Add a stem model in Settings, Stems"), false)
                }
                Stems::None => (tr("SEPARATE"), tr("Separate the track into stems"), true),
            };
            let status = egui::Button::new(RichText::new(label).strong().size(size))
                .fill(crate::skin::gray(30))
                .min_size(pads.pad);
            let response = ui.add_enabled(loaded && enabled, status);
            if response.on_hover_text(&hover).on_disabled_hover_text(hover).clicked() {
                out.separate = true;
            }
            for _ in 0..2 {
                ui.add_enabled(false, egui::Button::new(keep!("")).fill(crate::skin::gray(22)).min_size(pads.pad));
            }
        });
        });
    });
}

/// Effect names in colours by kind, as on rekordbox's Pad FX pads.
fn pad_fx_color(kind: rofloxbox_audio::BeatFxKind) -> Color32 {
    use rofloxbox_audio::BeatFxKind as K;
    match kind {
        K::Roll => Color32::from_rgb(90, 205, 235),
        K::Echo | K::Delay | K::LowCutEcho | K::Spiral => Color32::from_rgb(95, 150, 235),
        K::Reverb => Color32::from_rgb(120, 215, 70),
        K::Flanger | K::Phaser | K::Filter | K::Helix => Color32::from_rgb(70, 175, 145),
        K::Trans | K::Pitch | K::MobiusSaw | K::MobiusTri => Color32::from_rgb(185, 125, 235),
    }
}

/// The pads' box, the same in every pad mode: as tall as the Pad FX
/// settings need, four pads across and two rows filling it above a row for
/// pages and the cog.
/// The memory list in the pads' place: the track's memory cues and loops
/// in order, the one played last lit. A row calls it; a loop's ACTIVE makes
/// it the track's active loop (it loops by itself when playback gets
/// there, as in rekordbox; one per track); ✕ deletes. Under them, as under
/// the pads: MEMORY stores the cue point or the loop playing.
fn memory_list(
    ui: &mut Ui,
    deck: &mut Deck,
    engine: &mut Engine,
    position: f64,
    pads: &PadBox,
    out: &mut DeckOut,
) {
    let Some(track) = &deck.track else {
        ui.label(RichText::new(tr("Load a track to see its memory cues")).weak());
        return;
    };
    let points = deck.memory_points();
    let colors: Vec<Color32> =
        points.iter().map(|p| track.memory_color(p.0).unwrap_or(crate::waveform::MEMORY_CUE)).collect();
    let bpm = track.bpm;
    let active: Vec<bool> =
        points.iter().map(|&(s, e)| e.is_some_and(|e| track.is_active_loop((s, e)))).collect();
    // The one playback is at or past last.
    let here = points.iter().rposition(|p| p.0 <= position + 0.005);
    let row = pads.row;
    let size = (row * 0.5).clamp(10.0, 13.0);
    let mut call = None;
    let mut remove = None;
    let mut set_active = None;
    egui::ScrollArea::vertical()
        .id_salt(("memory list", deck.index))
        .max_height(pads.body)
        .min_scrolled_height(pads.body)
        .auto_shrink([false, false])
        .show_in(ui, |ui| {
            if points.is_empty() {
                ui.add_space(row * 0.5);
                ui.label(
                    RichText::new(tr("No memory cues yet. MEMORY below stores the cue point, or the loop playing."))
                        .weak(),
                );
            }
            for (i, &(start, end)) in points.iter().enumerate() {
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    let (active_w, delete_w) = (width * 0.24, row);
                    let color_w = row * 0.6;
                    let main = width - active_w - delete_w - color_w - 3.0 * PAD_GAP;
                    let what = match end {
                        Some(end) if bpm > 0.0 => {
                            let beats = ((end - start) * bpm / 60.0 * 100.0).round() / 100.0;
                            crate::lang::fill(tr("LOOP {} beats"), &[&beats_label(beats)])
                        }
                        Some(end) => fill(tr("LOOP {} s"), &[&keep!("{:.2}", end - start)]),
                        None => keep!("CUE"),
                    };
                    let tenths = (start * 10.0).round() as u64;
                    let time = format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10);
                    let text = RichText::new(keep!("{:>2}  {time}   {what}", i + 1)).monospace().size(size);
                    let color = egui::Button::new(keep!("")).fill(colors[i]).min_size(vec2(color_w, row));
                    let color = ui.add(color).on_hover_text(tr("Pick its color"));
                    if color.clicked() {
                        out.pick_color = Some((CueRef::Memory(start), color.rect.left_bottom()));
                    }
                    let mut button = egui::Button::new(text).min_size(vec2(main, row)).selected(here == Some(i));
                    if active[i] {
                        button = button.stroke(Stroke::new(1.5f32, WARN));
                    }
                    if ui.add(button).on_hover_text(tr("Call it")).clicked() {
                        call = Some((start, end));
                    }
                    if let Some(end) = end {
                        let label = RichText::new(tr("ACTIVE")).size(size - 2.0).strong();
                        let button = egui::Button::new(label)
                            .fill(if active[i] { WARN.gamma_multiply(0.6) } else { Color32::TRANSPARENT })
                            .min_size(vec2(active_w, row));
                        let hover = if active[i] {
                            tr("Active loop: it loops by itself when playback gets there. Click to stop that")
                        } else {
                            tr("Make it the active loop: it loops by itself when playback gets there (one per track)")
                        };
                        if ui.add(button).on_hover_text(hover).clicked() {
                            set_active = Some(((start, end), !active[i]));
                        }
                    } else {
                        ui.add_space(active_w);
                    }
                    let delete = egui::Button::new(RichText::new(keep!("×")).size(size)).min_size(vec2(delete_w, row));
                    if ui.add(delete).on_hover_text(tr("Delete it")).clicked() {
                        remove = Some((start, end));
                    }
                });
            }
        });
    ui.horizontal(|ui| {
        let side = (pads.size.x - 3.0 * PAD_GAP) / 4.0;
        let store = egui::Button::new(RichText::new(tr("MEMORY")).strong()).min_size(vec2(side, 0.0));
        if ui.add(store).on_hover_text(tr("Store the cue point, or the loop playing")).clicked() {
            deck.memory_set(engine);
        }
        let count = points.len();
        let loops = points.iter().filter(|p| p.1.is_some()).count();
        ui.label(
            RichText::new(fill(tr("{} cues, {} loops"), &[&(count - loops), &loops])).small().monospace(),
        );
    });
    if let Some((start, end)) = call {
        deck.memory_go(start, end, engine);
    }
    if let Some((range, on)) = set_active {
        deck.set_active_loop(range, on);
        let what = if on { tr("is now the active loop") } else { tr("is no longer active") };
        out.status = Some(fill(tr("Deck {}: the loop at {} {}"), &[&(deck.index + 1), &format_time(range.0), &what]));
    }
    if let Some((start, end)) = remove {
        deck.memory_remove(start, end);
    }
}

/// The track's memory cues, or its hot cues, one under the other. Clicking
/// one goes there.
fn cue_list(ui: &mut Ui, p: &mut Parts<'_>) {
    let rect = ui.max_rect();
    let tab = egui::Id::new(("cue list shows hot cues", p.index));
    let mut hot = ui.data(|d| d.get_temp(tab).unwrap_or(false));
    let tabs = rect.with_max_y(rect.top() + base(20.0));
    inside(ui, tabs, "tabs", |ui| {
        split(ui, &[1.0, 1.0], |ui, i| {
            let (on, name) = if i == 0 { (!hot, tr("Memory")) } else { (hot, tr("Hot cues")) };
            if toggle(ui, on, name).clicked() {
                hot = i == 1;
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(tab, hot));
    let rest = rect.with_min_y((tabs.bottom() + base(GAP)).min(rect.bottom()));
    inside(ui, rest, "cues", |ui| {
        if hot {
            return hot_cue_list(ui, p);
        }
        let pads = PadBox { row: 20.0, ..PadBox::new(ui, false, true) };
        let position = p.engine.position_secs(p.index);
        pads.show_in(ui, |ui| memory_list(ui, p.deck, p.engine, position, &pads, &mut p.out));
    });
}

fn hot_cue_list(ui: &mut Ui, p: &mut Parts<'_>) {
    const ROW: f32 = 20.0;
    let Some(track) = &p.deck.track else {
        ui.label(RichText::new(tr("Load a track to see its hot cues")).weak());
        return;
    };
    let cues = track.hot_cues;
    ui.spacing_mut().item_spacing = vec2(PAD_GAP, PAD_GAP);
    ui.spacing_mut().button_padding.x = 2.0;
    egui::ScrollArea::vertical().id_salt(("hot cue list", p.index)).auto_shrink([false, false]).show_in(ui, |ui| {
        for (slot, cue) in cues.into_iter().enumerate() {
            ui.horizontal(|ui| {
                let main = ui.available_width() - ROW * 1.6 - 2.0 * PAD_GAP;
                let letter = char::from(b'A' + slot as u8);
                let Some(cue) = cue else {
                    ui.add_space(ROW * 0.6 + PAD_GAP);
                    ui.add_sized(
                        vec2(main, ROW),
                        egui::Label::new(RichText::new(keep!("{letter}  —")).monospace().size(10.0).weak()),
                    );
                    return;
                };
                let color = egui::Button::new(keep!("")).fill(cue.color).min_size(vec2(ROW * 0.6, ROW));
                let color = ui.add(color).on_hover_text(tr("Pick its color"));
                if color.clicked() {
                    p.out.pick_color = Some((CueRef::Hot(slot), color.rect.left_bottom()));
                }
                let tenths = (cue.seconds * 10.0).round() as u64;
                let time = format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10);
                let text = RichText::new(keep!("{letter}  {time}")).monospace().size(10.0);
                let button = egui::Button::new(text).min_size(vec2(main, ROW));
                if ui.add(button).on_hover_text(tr("Go there")).clicked() {
                    p.deck.seek(cue.seconds, p.engine);
                }
                let delete = egui::Button::new(RichText::new(keep!("×")).size(10.0)).min_size(vec2(ROW, ROW));
                if ui.add(delete).on_hover_text(tr("Delete it")).clicked() {
                    p.deck.clear_hot_cue(slot);
                }
            });
        }
    });
}

struct PadBox {
    size: egui::Vec2,
    /// A settings row.
    row: f32,
    /// The pads' (or settings') part, above the bottom row.
    body: f32,
    pad: egui::Vec2,
    /// The pads' text size.
    text: f32,
    /// All eight on one line, where it is low and wide.
    one_line: bool,
    /// Room for the row under the pads.
    footer: bool,
    /// Dark pads with their colour as a bar at the bottom.
    bars: bool,
}

const PAD_GAP: f32 = 3.0;

impl PadBox {
    /// Filling `ui`; with a row `under` the pads where there is room.
    fn new(ui: &Ui, bars: bool, under_them: bool) -> Self {
        let size = ui.max_rect().size();
        let under = ui.spacing().interact_size.y.min(20.0);
        let footer = under_them && size.y >= base(52.0) + under;
        let body = if footer { size.y - under - PAD_GAP } else { size.y };
        let one_line = body < base(49.0);
        let (across, down) = if one_line { (8.0, 1.0) } else { (4.0, 2.0) };
        let pad = vec2(
            (size.x - (across - 1.0) * PAD_GAP) / across,
            (body - (down - 1.0) * PAD_GAP) / down,
        );
        Self {
            size,
            row: ((body - 3.0 * PAD_GAP) / 4.0).clamp(18.0, 30.0),
            body,
            pad,
            text: (pad.y * 0.32).min(pad.x * 0.18).clamp(9.0, 15.0),
            one_line,
            footer,
            bars,
        }
    }

    /// The pads of each line.
    fn rows(&self) -> Vec<std::ops::Range<usize>> {
        if self.one_line { std::iter::once(0..8).collect() } else { vec![0..4, 4..8] }
    }

    /// A pad's text and colour as drawn.
    fn face(&self, text: egui::Rich, fill: Color32) -> (egui::Rich, Color32) {
        if self.bars {
            (text.color(Color32::from_gray(230)), Color32::from_gray(14))
        } else {
            (text, fill)
        }
    }

    /// The colour of a pad drawn dark.
    fn bar(&self, ui: &Ui, pad: Rect, color: Color32) {
        if self.bars {
            let bar = pad.shrink(2.0);
            let bar = bar.with_min_y(bar.bottom() - (pad.height() * 0.12).clamp(3.0, 7.0));
            ui.painter().rect_filled(bar, crate::skin::corner(2.0), color.to_opaque());
        }
    }

    /// Draws settings in the pads' place, scrolled where they don't fit.
    fn settings(&self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        egui::ScrollArea::vertical()
            .id_salt("pad settings")
            .max_height(self.body)
            // As high as the pads, so that the row under them stays put.
            .auto_shrink([false, false])
            .show_in(ui, contents);
    }

    /// Draws `contents` in the box, with the pads' spacing.
    fn show_in(&self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        inside(ui, ui.max_rect(), "pads", |ui| {
            ui.spacing_mut().item_spacing = vec2(PAD_GAP, PAD_GAP);
            ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.min(20.0);
            ui.spacing_mut().button_padding.x = 2.0;
            contents(ui);
        });
    }
}

/// Pad FX mode: the pads, or with the cog their settings (rekordbox's Pad
/// FX panel), in the same box: as tall as the settings need, so switching
/// moves nothing. Both end in the same row: pages 1 (A–H) and 2 (I–P), the cog.
#[allow(clippy::too_many_arguments)]
fn pad_fx_area(
    ui: &mut Ui,
    deck: &mut Deck,
    effects: &Effects,
    pad_held: &mut [Option<DeckAction>; 8],
    out: &mut DeckOut,
    shift_held: bool,
    index: usize,
    bars: bool,
) {
    let pads = PadBox::new(ui, bars, true);
    let row = pads.row;
    pads.show_in(ui, |ui| {
        let shift = if shift_held { 8 } else { 0 };
        let page = usize::from(deck.pad_fx_page) * 8;
        if deck.pad_fx_settings {
            pads.settings(ui, |ui| {
                pad_fx_settings(ui, deck, effects, pad_held, out, shift_held, index, row, 4.0 * row + 3.0 * PAD_GAP);
            });
        } else {
            for slots in pads.rows() {
                ui.horizontal(|ui| {
                    for slot in slots {
                        let fx = (slot + shift + page) % 16;
                        let set = effects.pad_slot(fx);
                        let lit = effects.pad == Some((index, fx as u8));
                        let text = RichText::new(set.short())
                            .strong()
                            .size(pads.text)
                            .color(if lit { Color32::WHITE } else { pad_fx_color(set.effect) });
                        let button = egui::Button::new(text)
                            .fill(if lit {
                                crate::skin::accent().gamma_multiply(0.6)
                            } else {
                                crate::skin::gray(30)
                            })
                            .min_size(pads.pad)
                            .sense(Sense::click_and_drag());
                        let response =
                            ui.add_enabled(deck.track.is_some(), button).on_hover_text(fill(tr("Pad {}: hold {}; Shift {}"), &[&(char::from(b'A' + fx as u8)), &set.label(), &(effects.pad_slot((fx + 8) % 16).label())]));
                        hold_pad(
                            ui,
                            &response,
                            PadMode::PadFx,
                            slot,
                            shift_held,
                            &mut pad_held[slot],
                            out,
                        );
                    }
                });
            }
        }
        if !pads.footer {
            return;
        }
        ui.horizontal(|ui| {
            for (n, label) in [keep!("1"), keep!("2")].into_iter().enumerate() {
                if ui
                    .selectable_label(
                        usize::from(deck.pad_fx_page) == n,
                        RichText::new(label).strong(),
                    )
                    .on_hover_text(if n == 0 { tr("Pads A–H") } else { tr("Pads I–P") })
                    .clicked()
                {
                    deck.pad_fx_page = n as u8;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hover = if deck.pad_fx_settings {
                    tr("Back to the pads")
                } else {
                    tr("Set what each pad does")
                };
                if ui.selectable_label(deck.pad_fx_settings, keep!("⚙")).on_hover_text(hover).clicked() {
                    deck.pad_fx_settings = !deck.pad_fx_settings;
                }
                if deck.pad_fx_settings
                    && ui
                        .small_button(keep!("↺"))
                        .on_hover_text(tr("Reset these pads"))
                        .clicked()
                {
                    let defaults = PadFxSlot::defaults().into_iter().enumerate();
                    out.pad_fx_edits.extend(defaults.skip(page).take(8));
                }
            });
        });
    });
}

/// rekordbox's Pad FX panel: each pad of the page held by its name and set
/// with its effect, beat and level lists, `body` tall.
#[allow(clippy::too_many_arguments)]
fn pad_fx_settings(
    ui: &mut Ui,
    deck: &Deck,
    effects: &Effects,
    pad_held: &mut [Option<DeckAction>; 8],
    out: &mut DeckOut,
    shift_held: bool,
    index: usize,
    row: f32,
    body: f32,
) {
    use rofloxbox_audio::BeatFxKind;
    const LEVELS: [u32; 11] = [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
    let page = usize::from(deck.pad_fx_page) * 8;
    let shift = if shift_held { 8 } else { 0 };
    let gap = ui.spacing().item_spacing.x;
    let column_width = (ui.available_width() - gap) / 2.0;
    // Narrow decks get narrower beat and level lists.
    let list = if column_width < 260.0 { 36.0 } else { 52.0 };
    let lists = 18.0 + 2.0 * list + 3.0 * gap + 3.0 * 12.0;
    let name_width = (column_width - lists).max(40.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), body),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.set_min_height(body);
            for column in [0..4, 4..8] {
                ui.vertical(|ui| {
                    ui.set_width(column_width);
                    for pad in column {
                        let slot = (pad + shift + page) % 16;
                        let mut set = effects.pad_slot(slot);
                        let lit = effects.pad == Some((index, slot as u8));
                        ui.horizontal(|ui| {
                            let fill = if lit {
                                crate::skin::accent().gamma_multiply(0.6)
                            } else {
                                crate::skin::gray(22)
                            };
                            let name = RichText::new(set.effect.label()).strong().color(if lit {
                                Color32::WHITE
                            } else {
                                pad_fx_color(set.effect)
                            });
                            let button = egui::Button::new(name)
                                .fill(fill)
                                .min_size(vec2(name_width, row))
                                .sense(Sense::click_and_drag());
                            let response = ui
                                .add_enabled(deck.track.is_some(), button)
                                .on_hover_text(crate::lang::fill(tr("Pad {}: hold for {}"), &[&(char::from(b'A' + slot as u8)), &set.label()]));
                            hold_pad(
                                ui,
                                &response,
                                PadMode::PadFx,
                                pad,
                                shift_held,
                                &mut pad_held[pad],
                                out,
                            );
                            egui::ComboBox::from_id_salt(("pad fx effect", index, slot))
                                .worded(keep!(""))
                                .width(18.0)
                                .choices(ui, |ui| {
                                    for kind in BeatFxKind::ALL {
                                        let text =
                                            RichText::new(kind.label()).color(pad_fx_color(kind));
                                        ui.selectable_value(&mut set.effect, kind, text);
                                    }
                                })
                                .response
                                .on_hover_text(tr("Effect"));
                            egui::ComboBox::from_id_salt(("pad fx beat", index, slot))
                                .worded(beat_label(set.beats))
                                .width(list)
                                .choices(ui, |ui| {
                                    for beats in FX_BEATS {
                                        ui.selectable_value(
                                            &mut set.beats,
                                            beats,
                                            beat_label(beats),
                                        );
                                    }
                                })
                                .response
                                .on_hover_text(tr("Beat"));
                            let mut level = (set.depth * 100.0).round() as u32;
                            egui::ComboBox::from_id_salt(("pad fx level", index, slot))
                                .worded(data(level.to_string()))
                                .width(list)
                                .choices(ui, |ui| {
                                    for value in LEVELS {
                                        ui.selectable_value(&mut level, value, data(value.to_string()));
                                    }
                                })
                                .response
                                .on_hover_text(tr("Level/Depth"));
                            set.depth = level as f32 / 100.0;
                        });
                        if set != effects.pad_slot(slot) {
                            out.pad_fx_edits.push((slot, set));
                        }
                    }
                });
            }
        },
    );
}
