//! A deck's controls, drawn element by element in the user's layout. In
//! layout-editing mode the elements can be dragged to other rows, into the
//! side column, or onto "Hide".

use crate::gui::{Choices as _, Show as _, Worded as _, Write as _};
use crate::lang::{Text, data, fill, keep, tr};
use rofloxbox_audio::Engine;
use rofloxbox_control::{DeckAction, PadMode, Value};
use crate::gui::{self as egui, Color32, RichText, Sense, Slider, Stroke, Ui, UiBuilder, vec2};

use super::{
    CUE_COLOR, RofLoxBoxApp, PLAY_COLOR, WARN, beats_label, hot_cue_marks,
    overview_time, pad_face, pad_mode_short, pad_parameter_caption,
};
use crate::widgets::{RoundIcon, round_button};

/// Accent colours of lit buttons.
const RED: Color32 = Color32::from_rgb(230, 60, 50);
use crate::deck::{Deck, TempoRange, display_key, format_key};
use crate::effects::{Effects, FX_BEATS, PadFxSlot, beat_label};
use crate::layout::{DeckElement, DeckLayout, Place, Section};
use crate::library::format_time;
use crate::waveform::{Markers, draw_overview};

/// What the controls asked for; applied once the deck is drawn.
#[derive(Default)]
struct DeckOut {
    /// A section stretched by its edges while editing the layout (across,
    /// down).
    resized: Option<(Section, (f32, f32))>,
    /// Two decks shown: show this deck on this side instead.
    switch_to: Option<usize>,
    play: bool,
    eject: bool,
    toggle_sync: bool,
    make_master_pressed: bool,
    key_sync: bool,
    pad_events: Vec<(DeckAction, bool)>,
    /// Pick this hot cue's colour, in a menu there.
    pick_color: Option<(usize, egui::Pos2)>,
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
    compact: bool,
    is_master: bool,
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
    /// The CUE and Play buttons' size when they fill a column (the side
    /// column's width); their usual size otherwise.
    round_size: Option<f32>,
    /// Two decks shown: the other deck on this side (1 ↔ 3, 2 ↔ 4), and
    /// whether it is playing unseen.
    other_deck: Option<(usize, bool)>,
    /// The deck's layout (what goes by EJECT), and whether it is being
    /// edited (then that is shown apart, to drag).
    layout: &'a DeckLayout,
    editing: bool,
    out: DeckOut,
}

/// A layout change from a drop: the element and where it goes (`None` hides it).
type Move = Option<(Section, Option<Place>)>;

/// The space between the main area and the side column.
const SIDE_SPACE: f32 = 10.0;
/// The side column's width (tempo, key).
const SIDE_WIDTH: f32 = 128.0;
/// The space between controls in a section.
const GAP: f32 = 4.0;
/// The space between sections.
const SECTION_GAP: f32 = 8.0;
/// A control's height (a button row).
const ROW_HEIGHT: f32 = 28.0;
/// The width of a small button ("16", "◀", "×2"); wider ones are a
/// multiple of it, so the same control is the same size everywhere.
const UNIT: f32 = 34.0;

/// The deck controls' size (Settings → View → Button size), as an
/// f32's bits: every size above is multiplied by it.
static BUTTON_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// Sets the deck controls' size, in percent.
pub(super) fn set_button_scale(percent: u32) {
    let scale = (percent.clamp(40, 200) as f32) / 100.0;
    BUTTON_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// A scale kept as an f32's bits (1.0 to start with).
struct Scale(std::sync::atomic::AtomicU32);

impl Scale {
    const fn one() -> Self {
        Self(std::sync::atomic::AtomicU32::new(0x3f80_0000))
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn set(&self, value: f32) {
        self.0.store(value.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// The section being drawn's own size across and down (its edges dragged
/// while editing the layout); the side column's widest; the tempo
/// section's width.
static SECTION_X: Scale = Scale::one();
static SECTION_Y: Scale = Scale::one();
static SIDE_SCALE: Scale = Scale::one();
static TEMPO_SCALE: Scale = Scale::one();

/// A width at the deck controls' size, times the section's own width.
fn sx(size: f32) -> f32 {
    base(size) * SECTION_X.get()
}

/// A height at the deck controls' size, times the section's own height.
fn sy(size: f32) -> f32 {
    base(size) * SECTION_Y.get()
}

/// A gap or a round thing: the smaller of the two.
fn s(size: f32) -> f32 {
    base(size) * SECTION_X.get().min(SECTION_Y.get())
}

/// Draws `f` at a section's own size.
fn sized<R>(size: (f32, f32), f: impl FnOnce() -> R) -> R {
    let before = (SECTION_X.get(), SECTION_Y.get());
    SECTION_X.set(size.0);
    SECTION_Y.set(size.1);
    let out = f();
    SECTION_X.set(before.0);
    SECTION_Y.set(before.1);
    out
}

/// `size` at the deck controls' size alone.
fn base(size: f32) -> f32 {
    size * f32::from_bits(BUTTON_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

/// A section's size across and down as drawn: as being dragged now, else
/// as saved.
fn live_size(ui: &Ui, index: usize, section: Section, layout: &DeckLayout) -> (f32, f32) {
    ui.data(|d| d.get_temp::<(f32, f32)>(egui::Id::new(("section size", index, section))))
        .unwrap_or_else(|| layout.size(section))
}

/// The tempo display's size (its own slider), as BUTTON_SCALE.
static RING_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

pub(super) fn set_ring_scale(percent: u32) {
    let scale = (percent.clamp(40, 250) as f32) / 100.0;
    RING_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// How big the tempo display (the ring with the BPM) is at most.
fn ring_size() -> f32 {
    140.0 * f32::from_bits(RING_SCALE.load(std::sync::atomic::Ordering::Relaxed)) * TEMPO_SCALE.get()
}

/// The side column's width: the buttons' size, wider for a big tempo
/// display.
fn side_width() -> f32 {
    let ring = 140.0 * f32::from_bits(RING_SCALE.load(std::sync::atomic::Ordering::Relaxed));
    (base(SIDE_WIDTH).max(ring + 2.0 * base(PANEL_MARGIN)) * SIDE_SCALE.get())
        .max(ring_size() + 2.0 * base(PANEL_MARGIN))
}

/// A deck button lit while `on`, as wide as the section is stretched.
fn toggle(ui: &mut Ui, on: bool, label: Text) -> egui::Response {
    toggle_in(ui, on, label, crate::skin::accent())
}

fn toggle_in(ui: &mut Ui, on: bool, label: Text, accent: Color32) -> egui::Response {
    crate::widgets::lit_button_stretched(ui, label, on, accent, 12.0, 10.0, Some((sx(1.0), sx(ROW_HEIGHT))))
}

/// A section's own width in a column (tempo, key): the column's usual
/// width (room for an unstretched tempo display) times its width stretch;
/// the tempo's at least its ring.
fn column_width(section: Section) -> f32 {
    let ring = 140.0 * f32::from_bits(RING_SCALE.load(std::sync::atomic::Ordering::Relaxed));
    let width = base(SIDE_WIDTH).max(ring + 2.0 * base(PANEL_MARGIN)) * SECTION_X.get();
    if section == Section::Tempo { width.max(ring_size() + 2.0 * base(PANEL_MARGIN)) } else { width }
}

/// The pads' width at most (four across), at the buttons' size.
const PADS_WIDTH: f32 = 440.0;

impl RofLoxBoxApp {
    /// One deck's controls; `mirror` (a deck in the right column) puts the
    /// side column on its left.
    pub(super) fn deck_ui(&mut self, ui: &mut Ui, index: usize, compact: bool, mirror: bool) {
        if self.engine.is_none() {
            ui.label(tr("No audio output"));
            return;
        }
        set_button_scale(self.config.prefs.button_scale);
        set_ring_scale(self.config.prefs.tempo_display_scale);
        let four = self.config.four_decks;
        let layout = self.config.deck_layout(four).clone();
        TEMPO_SCALE.set(live_size(ui, index, Section::Tempo, &layout).0);
        SIDE_SCALE.set(
            layout.side.iter().map(|&sec| live_size(ui, index, sec, &layout).0).fold(1.0f32, f32::max).max(
                if layout.side.is_empty() { 1.0 } else { 0.5 },
            ),
        );
        let editing = self.editing_layout;
        let has_side = editing || layout.side.iter().any(|s| layout.section_shown(*s));
        let main_width = if has_side {
            // And the side panels' outlines.
            let between = s(SIDE_SPACE) + 2.0;
            (ui.available_width() - side_width() - between).max(220.0)
        } else {
            ui.available_width()
        };
        let mut moved: Move = None;
        // The line under the deck name's buttons set to one side.
        let mut align: Option<bool> = None;
        let stem_model = self.stem_model().is_some();
        let other = (index + 2) % rofloxbox_audio::DECKS;
        let other_deck = (!four)
            .then(|| (other, self.engine.as_ref().is_some_and(|e| e.is_playing(other))));
        let Some(engine) = self.engine.as_mut() else { return };
        let mut parts = Parts {
            deck: &mut self.decks[index],
            engine,
            effects: &self.effects,
            cue_held: &mut self.cue_held[index],
            pad_held: &mut self.pad_held[index],
            index,
            compact,
            is_master: self.master == Some(index),
            needle_lock: self.config.prefs.needle_lock,
            end_warning: f64::from(self.config.prefs.track_end_warning),
            load_lock: self.config.prefs.load_lock,
            tempo_ranges: self.config.prefs.tempo_ranges.clone(),
            stem_model,
            live_stems: self.config.prefs.live_stems,
            pads_shown: layout.is_shown(DeckElement::Pads),
            round_size: None,
            other_deck,
            layout: &layout,
            editing,
            out: DeckOut::default(),
        };
        // The overview across the whole deck on top, when the layout says so.
        let wide = layout.overview_wide && layout.is_shown(DeckElement::Overview);
        let top = wide.then(|| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| draw_element(ui, DeckElement::Overview, &mut parts),
            )
            .response
            .rect
        });
        let area = ui.horizontal_top(|ui| {
            // The side column outside: on the right of a left deck, on the
            // left of a right one, so the two decks mirror each other.
            for main in if mirror { [false, true] } else { [true, false] } {
                if main {
                    ui.allocate_ui_with_layout(
                        vec2(main_width, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(main_width);
                            ui.spacing_mut().item_spacing.y = s(SECTION_GAP);
                            // Editing: what goes by EJECT, apart, to drag
                            // (only the transport and SHIFT / GATE / GRID fit).
                            if editing {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(s(SECTION_GAP), s(SECTION_GAP));
                                    ui.label(RichText::new(tr("Under the deck name:")).small().weak());
                                    for &section in &layout.header {
                                        place_section(ui, section, &layout, &mut parts, editing, &mut moved);
                                    }
                                    drop_zone(ui, keep!("+"), 22.0, Some(Place::Header), &mut moved);
                                    ui.separator();
                                    for (right, label) in [(false, tr("◀ Left")), (true, tr("Right ▶"))] {
                                        if ui.selectable_label(layout.header_right == right, label).clicked() {
                                            align = Some(right);
                                        }
                                    }
                                });
                            }
                            for (r, row) in layout.main.iter().enumerate() {
                                let row: Vec<Section> =
                                    row.iter().copied().filter(|s| editing || layout.section_shown(*s)).collect();
                                if row.is_empty() {
                                    continue;
                                }
                                // Sections side by side; one that no longer fits
                                // goes to the next line whole.
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(s(SECTION_GAP), s(SECTION_GAP));
                                    for &section in &row {
                                        keep_together(ui, (index, section), |ui| {
                                            place_section(ui, section, &layout, &mut parts, editing, &mut moved);
                                        });
                                    }
                                    if editing {
                                        drop_zone(ui, keep!("+"), 22.0, Some(Place::RowEnd(r)), &mut moved);
                                    }
                                });
                            }
                            if editing {
                                ui.horizontal(|ui| {
                                    drop_zone(ui, tr("New row"), 120.0, Some(Place::NewRow), &mut moved);
                                    drop_zone(ui, tr("Hide"), 80.0, None, &mut moved);
                                });
                            }
                        },
                    );
                } else if has_side {
                    if !mirror {
                        ui.add_space((s(SIDE_SPACE) - ui.spacing().item_spacing.x).max(0.0));
                    }
                    ui.allocate_ui_with_layout(
                        vec2(side_width(), 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(side_width());
                            ui.spacing_mut().item_spacing.y = s(SECTION_GAP);
                            // The column by the mixer is drawn mirrored on a
                            // right deck: everything in it left for right.
                            set_mirrored(ui, mirror);
                            set_in_side(ui, true);
                            for &section in layout.side.iter().filter(|s| editing || layout.section_shown(**s)) {
                                if mirror {
                                    // Snapped to the far side, as the left deck's
                                    // are to theirs (mirrored).
                                    against_far_side(ui, (index, "side", section), |ui| {
                                        place_section(ui, section, &layout, &mut parts, editing, &mut moved);
                                    });
                                } else {
                                    place_section(ui, section, &layout, &mut parts, editing, &mut moved);
                                }
                            }
                            set_mirrored(ui, false);
                            set_in_side(ui, false);
                            if editing {
                                drop_zone(ui, keep!("+"), side_width() - 4.0, Some(Place::SideEnd), &mut moved);
                            }
                        },
                    );
                    if mirror {
                        ui.add_space((s(SIDE_SPACE) - ui.spacing().item_spacing.x).max(0.0));
                    }
                }
            }
        });
        let area = match top {
            Some(top) => area.response.rect.union(top),
            None => area.response.rect,
        };

        let out = parts.out;
        let ctx = ui.ctx().clone();
        // Tracks dragged from a list or another deck load onto the deck they are dropped on.
        self.deck_drop_target(ui, area, ui.id().with(("track drop", index)), index);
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
        if let Some((slot, at)) = out.pick_color {
            self.cue_color = Some(super::cue_color::Picking { deck: index, slot, at });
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
        if let Some((section, size)) = out.resized {
            self.config.deck_layout_mut(four).set_size(section, size);
            self.config.save();
        }
        if let Some(right) = align {
            self.config.deck_layout_mut(four).header_right = right;
            self.config.save();
        }
        if let Some((section, place)) = moved {
            let layout = self.config.deck_layout_mut(four);
            match place {
                Some(place) => layout.move_to(section, place),
                None => layout.set_section_shown(section, false),
            }
            self.config.save();
        }
    }
}

/// A tempo step of − and + by the BPM: 0.02 % of the original tempo.
const TEMPO_NUDGE_STEP: f64 = 0.0002;

/// rekordbox's jog display: a ring (its mark turns with the music, once
/// per 1.8 s as a record does) round the BPM in big, the tempo in % and the
/// range, and − + for tiny tempo steps.
#[allow(clippy::too_many_arguments)]
fn tempo_display(
    ui: &mut Ui,
    deck: &mut Deck,
    engine: &mut Engine,
    playing: bool,
    position: f64,
    index: usize,
    ranges: &[TempoRange],
    status: &mut Option<Text>,
) {
    let size = ui.available_width().min(ring_size());
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    // Double-click: type the BPM.
    let edit_id = egui::Id::new(("tempo edit", index));
    let mut editing: Option<String> = ui.data(|d| d.get_temp(edit_id));
    if response.double_clicked() && deck.track.is_some() {
        editing = Some(deck.current_bpm().map(crate::deck::format_bpm).unwrap_or_default().into());
    }
    let response = response.on_hover_text(tr("Double-click to type the BPM"));
    let painter = ui.painter_at(rect.expand(2.0));
    let center = rect.center();
    let radius = size / 2.0 - 2.0;
    let color = crate::skin::deck(index);
    painter.circle_stroke(center, radius, Stroke::new(3.0_f32, crate::skin::gray(70)));
    painter.circle_stroke(center, radius - 5.0, Stroke::new(2.0_f32, color));
    // The mark, turning as a record at 33⅓ does (one turn in 1.8 s).
    let turn = (position / 1.8).fract() as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    let mark = center + vec2(turn.cos(), turn.sin()) * (radius - 1.0);
    painter.circle_filled(mark, 4.0, if playing { Color32::WHITE } else { crate::skin::gray(150) });
    let weak = ui.visuals().weak_text_color();
    let strong = ui.visuals().strong_text_color();
    painter.write(center - vec2(0.0, size * 0.25), egui::Align2::CENTER_CENTER, keep!("BPM"), egui::FontId::proportional(10.0), weak);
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
    // The tempo left of the range (right of it when mirrored).
    let (first, second) = if mirrored(ui) {
        (egui::Align2::LEFT_CENTER, egui::Align2::RIGHT_CENTER)
    } else {
        (egui::Align2::RIGHT_CENTER, egui::Align2::LEFT_CENTER)
    };
    let away = if mirrored(ui) { 4.0 } else { -4.0 };
    painter.write(
        egui::pos2(center.x + away, line),
        first,
        keep!("{percent:+.2}%"),
        egui::FontId::proportional(11.0),
        ui.visuals().text_color(),
    );
    painter.write(
        egui::pos2(center.x - away, line),
        second,
        deck.tempo_range.label(),
        egui::FontId::proportional(11.0),
        Color32::from_rgb(110, 200, 110),
    );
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
    // + on the left when mirrored.
    let side = if mirrored(ui) { -1.0 } else { 1.0 };
    let minus = egui::Rect::from_center_size(egui::pos2(center.x - side * button.x * 0.6, y), button);
    if ui.put(minus, small(keep!("−"))).on_hover_text(hover).clicked() {
        deck.set_tempo_fader(deck.tempo_fader - step, engine);
    }
    let hover = if deck.tempo_fader_active() { tr("Tempo +0.02 %") } else { tr("Follows the master (SYNC)") };
    let plus = egui::Rect::from_center_size(egui::pos2(center.x + side * button.x * 0.6, y), button);
    if ui.put(plus, small(keep!("+"))).on_hover_text(hover).clicked() {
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
    let _ = response;
    // − + were put inside the ring: what comes next goes under all of it.
    ui.advance_cursor_after_rect(rect);
}

/// Inside a section's panel, around its controls.
const PANEL_MARGIN: f32 = 8.0;

/// A section of a deck's controls: a panel with its name, controls a row
/// tall and spaced alike.
fn panel(ui: &mut Ui, title: Text, contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(Stroke::new(1.0_f32, crate::skin::gray(48)))
        .corner_radius(crate::skin::corner(6.0))
        .inner_margin(egui::Margin::symmetric(s(PANEL_MARGIN) as i8, 6))
        .show_in(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(s(GAP), s(GAP));
            ui.spacing_mut().interact_size.y = sy(ROW_HEIGHT);
            // Its name above its controls, whatever the row around it.
            ui.vertical(|ui| {
                if !title.is_empty() {
                    ui.label(RichText::new(title).small().weak());
                }
                contents(ui);
            });
        });
}

/// Draws `contents` (a section) whole: when it no longer fits on the line
/// (as wide as it was last frame, or measured unseen the first time), it
/// starts the next one, never half on each.
fn keep_together(ui: &mut Ui, key: impl std::hash::Hash, mut contents: impl FnMut(&mut Ui)) {
    let id = egui::Id::new(("keep together", key));
    let width = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or_else(|| {
        let builder = UiBuilder::new()
            .id_salt(("measure", id))
            .max_rect(ui.max_rect())
            .layout(egui::Layout::left_to_right(egui::Align::Min))
            .sizing_pass()
            .invisible();
        let mut measure = ui.new_child(builder);
        contents(&mut (&mut measure).into());
        measure.min_rect().width()
    });
    let at_line_start = ui.cursor().min.x <= ui.max_rect().left() + 1.0;
    if !at_line_start && ui.max_rect().right() - ui.cursor().min.x < width {
        ui.end_row();
    }
    let rect = ui.scope(|ui| contents(ui)).response.rect;
    ui.data_mut(|d| d.insert_temp(id, rect.width()));
}

/// Whether the controls being drawn are in a right deck's column by the
/// mixer, drawn mirrored (left for right).
fn mirrored(ui: &Ui) -> bool {
    ui.data(|d| d.get_temp::<bool>(egui::Id::new("deck mirrored"))).unwrap_or(false)
}

fn set_mirrored(ui: &Ui, on: bool) {
    ui.data_mut(|d| d.insert_temp(egui::Id::new("deck mirrored"), on));
}

/// Whether the controls being drawn are in the side column.
fn in_side(ui: &Ui) -> bool {
    ui.data(|d| d.get_temp::<bool>(egui::Id::new("deck side"))).unwrap_or(false)
}

fn set_in_side(ui: &Ui, on: bool) {
    ui.data_mut(|d| d.insert_temp(egui::Id::new("deck side"), on));
}

/// Draws `contents` against the right edge: as much space before it as it
/// leaves (its width as last frame).
fn against_far_side(ui: &mut Ui, key: impl std::hash::Hash, contents: impl FnOnce(&mut Ui)) {
    let id = egui::Id::new(("far side", key));
    let width: Option<f32> = ui.data(|d| d.get_temp(id));
    ui.horizontal(|ui| {
        if let Some(width) = width {
            ui.add_space((ui.available_width() - width).max(0.0));
        }
        let rect = ui.scope(contents).response.rect;
        ui.data_mut(|d| d.insert_temp(id, rect.width()));
    });
}

/// Parts of a control side by side, each `weight` units wide and a row
/// tall, filled by `part` (buttons fill their part).
fn split(ui: &mut Ui, weights: &[f32], mut part: impl FnMut(&mut Ui, usize)) {
    let mut order: Vec<usize> = (0..weights.len()).collect();
    if mirrored(ui) {
        order.reverse();
    }
    ui.horizontal(|ui| {
        for i in order {
            let weight = &weights[i];
            let size = vec2(sx(UNIT) * weight + s(GAP) * (weight - 1.0).max(0.0), sy(ROW_HEIGHT));
            let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
            ui.allocate_ui_with_layout(size, layout, |ui| part(ui, i));
        }
    });
}

/// Parts one under another, each a row tall and as wide as there is room.
fn stack(ui: &mut Ui, rows: usize, mut part: impl FnMut(&mut Ui, usize)) {
    ui.vertical(|ui| {
        for i in 0..rows {
            let size = vec2(ui.available_width(), sy(ROW_HEIGHT));
            let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
            ui.allocate_ui_with_layout(size, layout, |ui| part(ui, i));
        }
    });
}

/// Draws a section's shown controls, line by line: the track's as they
/// are, the others in a panel (narrow ones as a column of wide buttons).
fn draw_section(ui: &mut Ui, section: Section, layout: &DeckLayout, p: &mut Parts<'_>) {
    // At the section's own size.
    let (x, y) = live_size(ui, p.index, section, layout);
    if p.editing || in_side(ui) || section == Section::Track {
        sized((x, y), || draw_section_sized(ui, section, layout, p));
        return;
    }
    // Narrower where the deck is too narrow for it. Its full width is
    // measured only while drawn at full size, so that the two don't chase
    // each other.
    let id = egui::Id::new((
        "section width",
        p.index,
        section,
        x.to_bits(),
        y.to_bits(),
        s(1.0).to_bits(),
        &layout.hidden,
    ));
    let room = ui.max_rect().width();
    let full = ui.data(|d| d.get_temp::<f32>(id)).filter(|&full| full > room + 1.0);
    // A little less than its share: margins and gaps stay as they are.
    let fit = full.map_or(1.0, |full| (room / full * 0.96).max(0.6));
    let drawn = ui.scope(|ui| sized((x * fit, y), || draw_section_sized(ui, section, layout, p)));
    if full.is_none() {
        ui.data_mut(|d| d.insert_temp(id, drawn.response.rect.width()));
    }
}

fn draw_section_sized(ui: &mut Ui, section: Section, layout: &DeckLayout, p: &mut Parts<'_>) {
    let lines: Vec<Vec<DeckElement>> = section
        .lines()
        .iter()
        .map(|line| {
            line.iter()
                .copied()
                // Drawn under the whole deck instead.
                .filter(|e| {
                    layout.is_shown(*e)
                        && !(layout.overview_wide && *e == DeckElement::Overview)
                })
                .collect::<Vec<_>>()
        })
        .filter(|line| !line.is_empty())
        .collect();
    if section == Section::Track {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            // The deck's name hidden: what goes by EJECT on a line of its own.
            if !layout.is_shown(DeckElement::Header) {
                header_box(ui, p);
            }
            for line in &lines {
                ui.horizontal_wrapped(|ui| {
                    for &element in line {
                        draw_element(ui, element, p);
                    }
                });
            }
        });
        return;
    }
    // Every control hidden (seen only while editing the layout): say so.
    if lines.is_empty() {
        panel(ui, section.title(), |ui| {
            ui.label(RichText::new(fill(tr("{}: all hidden"), &[&section.label()])).small().weak())
                .on_hover_text(tr("Show its controls in View → Deck elements"));
        });
        return;
    }
    // In the side column, CUE and Play fill it, as wide as its other panels.
    p.round_size = None;
    let fill_column = section == Section::Play && in_side(ui);
    if fill_column {
        let inner = column_width(section) - 2.0 * s(PANEL_MARGIN);
        let across = if layout.is_stacked(section) { 1.0 } else { 2.0 };
        p.round_size = Some((inner - s(GAP) * (across - 1.0)) / across);
    }
    panel(ui, section.title(), |ui| {
        if fill_column {
            ui.set_width(column_width(section) - 2.0 * s(PANEL_MARGIN));
        }
        if layout.is_stacked(section) {
            // One on the other: two lines tall.
            ui.vertical(|ui| {
                for &element in lines.iter().flatten() {
                    draw_element(ui, element, p);
                }
            });
        } else if section.narrow() {
            ui.set_width(column_width(section) - 2.0 * s(PANEL_MARGIN));
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Center), |ui| {
                for &element in lines.iter().flatten() {
                    draw_element(ui, element, p);
                }
            });
        } else {
            // CUE then Play on every deck, mirrored or not.
            let flip = mirrored(ui) && section != Section::Play;
            for line in &lines {
                ui.horizontal(|ui| {
                    let mut line = line.clone();
                    if flip {
                        line.reverse();
                    }
                    for element in line {
                        draw_element(ui, element, p);
                    }
                });
            }
        }
    });
}

/// Draws a section; while editing, as a box to drag (whole) onto another
/// section (in front of it, or behind it on its right half) or a drop zone.
fn place_section(
    ui: &mut Ui,
    section: Section,
    layout: &DeckLayout,
    p: &mut Parts<'_>,
    editing: bool,
    moved: &mut Move,
) {
    if !editing {
        draw_section(ui, section, layout, p);
        return;
    }
    let id = egui::Id::new(("deck section", p.index, section));
    let response = ui
        .dnd_drag_source(id, section, |ui| {
            egui::Frame::new()
                .stroke(Stroke::new(1.0_f32, crate::skin::gray(110)))
                .corner_radius(crate::skin::corner(6.0))
                .inner_margin(2.0)
                .show_in(ui, |ui| {
                    ui.add_enabled_ui(false, |ui| draw_section(ui, section, layout, p));
                });
        })
        .response
        .on_hover_text(fill(tr("{} — drag to move"), &[&section.label()]));
    // While dragging, nothing counts as hovered; use the pointer itself.
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    let after = pointer.is_some_and(|pos| pos.x > response.rect.center().x);
    if response.dnd_hover_payload::<Section>().is_some() {
        // Show where it would land.
        let x = if after { response.rect.right() } else { response.rect.left() };
        ui.painter().vline(x, response.rect.y_range(), Stroke::new(3.0_f32, crate::skin::accent()));
    }
    if let Some(dragged) = crate::widgets::dropped::<Section>(&response) {
        *moved = Some((*dragged, Some(Place::Next { to: section, after })));
    }
    // Nothing shown in it: nothing to make bigger.
    if section.resizable() && layout.section_shown(section) {
        resize_edges(ui, section, layout, p, response.rect);
    }
}

/// The right and bottom edges of a section being edited: drag one to make
/// the section wider or narrower, taller or shorter (50–200 %), double-click
/// it to put that way back to 100 %.
fn resize_edges(ui: &mut Ui, section: Section, layout: &DeckLayout, p: &mut Parts<'_>, rect: egui::Rect) {
    if section.round() {
        resize_corner(ui, section, layout, p, rect);
        return;
    }
    let live = egui::Id::new(("section size", p.index, section));
    for across in [true, false] {
        // A strip along the edge, short of the corner so the two don't meet.
        let (thick, inset) = (8.0, 10.0);
        let strip = if across {
            egui::Rect::from_min_max(
                egui::pos2(rect.right() - thick, rect.top() + inset),
                egui::pos2(rect.right(), rect.bottom() - inset),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(rect.left() + inset, rect.bottom() - thick),
                egui::pos2(rect.right() - inset, rect.bottom()),
            )
        };
        let id = egui::Id::new(("section edge", p.index, section, across));
        let (cursor, what) = if across {
            (egui::CursorIcon::ResizeHorizontal, tr("wider or narrower"))
        } else {
            (egui::CursorIcon::ResizeVertical, tr("taller or shorter"))
        };
        let handle = ui
            .interact(strip, id, Sense::click_and_drag())
            .on_hover_cursor(cursor)
            .on_hover_text(fill(tr("Drag to make {} {} (double-click: 100 %)"), &[&section.label(), &what]));
        let hot = handle.hovered() || handle.dragged();
        let color = if hot { crate::skin::accent() } else { crate::skin::gray(110) };
        // A grip in the middle of the edge; the whole edge lit while held.
        let c = strip.center();
        let (grip, line) = if across {
            (
                [egui::pos2(rect.right() - 3.0, c.y - 12.0), egui::pos2(rect.right() - 3.0, c.y + 12.0)],
                [egui::pos2(rect.right() - 1.0, rect.top()), egui::pos2(rect.right() - 1.0, rect.bottom())],
            )
        } else {
            (
                [egui::pos2(c.x - 12.0, rect.bottom() - 3.0), egui::pos2(c.x + 12.0, rect.bottom() - 3.0)],
                [egui::pos2(rect.left(), rect.bottom() - 1.0), egui::pos2(rect.right(), rect.bottom() - 1.0)],
            )
        };
        ui.painter().line_segment(grip, Stroke::new(3.0_f32, color));
        if hot {
            ui.painter().line_segment(line, Stroke::new(1.5_f32, crate::skin::accent()));
        }
        let now = live_size(ui, p.index, section, layout);
        if handle.double_clicked() {
            let size = if across { (1.0, now.1) } else { (now.0, 1.0) };
            p.out.resized = Some((section, size));
            ui.data_mut(|d| d.remove::<(f32, f32)>(live));
            return;
        }
        if handle.dragged()
            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
        {
            // The edge goes where the pointer is, along its own way only: the
            // size scales by how far the pointer is from the section's left
            // (top) compared with its right (bottom) edge. In 5 % steps, held
            // at 100 % near it.
            let (from, to, at, was) = if across {
                (rect.left(), rect.right(), pos.x, now.0)
            } else {
                (rect.top(), rect.bottom(), pos.y, now.1)
            };
            let ratio = (at - from) / (to - from).max(1.0);
            let wanted = (was * ratio).clamp(0.5, 2.0);
            let v = if (wanted - 1.0).abs() < 0.04 { 1.0 } else { (wanted * 20.0).round() / 20.0 };
            let size = if across { (v, now.1) } else { (now.0, v) };
            ui.data_mut(|d| d.insert_temp(live, size));
            ui.ctx().request_repaint();
        }
        if handle.drag_stopped() {
            if let Some(size) = ui.data(|d| d.get_temp::<(f32, f32)>(live)) {
                p.out.resized = Some((section, size));
            }
            ui.data_mut(|d| d.remove::<(f32, f32)>(live));
        }
    }
}

/// The corner of round buttons being edited: they grow and shrink the same
/// both ways (a circle stretched one way only would not change), as far as
/// the pointer is along the diagonal from their top left. Double-click: 100 %.
fn resize_corner(ui: &mut Ui, section: Section, layout: &DeckLayout, p: &mut Parts<'_>, rect: egui::Rect) {
    let live = egui::Id::new(("section size", p.index, section));
    let size = 14.0;
    let corner = egui::Rect::from_min_size(rect.right_bottom() - vec2(size, size), vec2(size, size));
    let handle = ui
        .interact(corner, egui::Id::new(("section corner", p.index, section)), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeNwSe)
        .on_hover_text(fill(tr("Drag to make {} bigger or smaller (double-click: 100 %)"), &[&section.label()]));
    let color = if handle.hovered() || handle.dragged() { crate::skin::accent() } else { crate::skin::gray(140) };
    for k in 1..=3 {
        let o = k as f32 * 3.5;
        ui.painter().line_segment(
            [egui::pos2(corner.right() - o, corner.bottom() - 1.0), egui::pos2(corner.right() - 1.0, corner.bottom() - o)],
            Stroke::new(1.5_f32, color),
        );
    }
    if handle.double_clicked() {
        p.out.resized = Some((section, (1.0, 1.0)));
        ui.data_mut(|d| d.remove::<(f32, f32)>(live));
        return;
    }
    if handle.dragged()
        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
    {
        let now = live_size(ui, p.index, section, layout);
        let was = now.0.min(now.1);
        let (to_pointer, to_corner) = (pos - rect.left_top(), rect.right_bottom() - rect.left_top());
        let ratio = to_pointer.dot(to_corner) / to_corner.length_sq().max(1.0);
        let wanted = (was * ratio).clamp(0.5, 2.0);
        let v = if (wanted - 1.0).abs() < 0.04 { 1.0 } else { (wanted * 20.0).round() / 20.0 };
        ui.data_mut(|d| d.insert_temp(live, (v, v)));
        ui.ctx().request_repaint();
    }
    if handle.drag_stopped() {
        if let Some(size) = ui.data(|d| d.get_temp::<(f32, f32)>(live)) {
            p.out.resized = Some((section, size));
        }
        ui.data_mut(|d| d.remove::<(f32, f32)>(live));
    }
}

/// A target for dropping sections: the end of a row, a new row, the side
/// column, or `None` to hide them.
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

fn drop_zone(ui: &mut Ui, text: Text, width: f32, place: Option<Place>, moved: &mut Move) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    let hovered = response.dnd_hover_payload::<Section>().is_some();
    let color = if hovered { crate::skin::accent() } else { crate::skin::gray(70) };
    ui.painter().rect_stroke(rect, crate::skin::corner(3.0), Stroke::new(1.0_f32, color), egui::StrokeKind::Inside);
    ui.painter().write(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(11.0),
        color,
    );
    if let Some(dragged) = crate::widgets::dropped::<Section>(&response) {
        *moved = Some((*dragged, place));
    }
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

/// The sections that go by EJECT (transport, SHIFT / GATE / GRID), in a
/// line, or in several with `wrap`, `gap` between them; returns how wide it is.
fn header_line(ui: &mut Ui, shown: &[Section], gap: f32, wrap: bool, p: &mut Parts<'_>) -> f32 {
    let layout = p.layout;
    let contents = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.x = s(GAP);
        ui.spacing_mut().interact_size.y = sy(ROW_HEIGHT) * 0.8;
        for (i, &section) in shown.iter().enumerate() {
            if i > 0 {
                ui.add_space(gap);
            }
            // At the section's own size.
            sized(live_size(ui, p.index, section, layout), || {
                ui.spacing_mut().item_spacing.x = s(GAP);
                ui.spacing_mut().interact_size.y = sy(ROW_HEIGHT) * 0.8;
                for element in section.elements().filter(|e| layout.is_shown(*e)) {
                    draw_element(ui, element, p);
                }
            });
        }
    };
    let line = if wrap { ui.horizontal_wrapped(contents) } else { ui.horizontal(contents) };
    line.response.rect.width()
}

/// The line under the deck's name with its buttons (transport, SHIFT /
/// GATE / GRID), against its right or left side as the layout says
/// (mirrored on a right deck). Wrapped where the deck is too narrow for it.
/// Not while editing (its sections are shown apart then).
fn header_box(ui: &mut Ui, p: &mut Parts<'_>) {
    let layout = p.layout;
    let shown: Vec<Section> = layout.header.iter().copied().filter(|s| layout.section_shown(*s)).collect();
    if p.editing || shown.is_empty() {
        return;
    }
    // How wide these buttons are at this size, once they were on one line:
    // against the right side, a line too long would push the deck's other
    // contents out on the left.
    let sizes: Vec<_> = shown
        .iter()
        .map(|&section| {
            let (x, y) = live_size(ui, p.index, section, layout);
            (section, x.to_bits(), y.to_bits())
        })
        .collect();
    let id = egui::Id::new(("header line", p.index, sizes, &layout.hidden, s(1.0).to_bits()));
    let width = ui.data(|d| d.get_temp::<f32>(id));
    let over = width.map_or(0.0, |w| w - ui.available_width());
    // Slightly too long: the gaps between the sections close up first.
    let gaps = (shown.len() - 1) as f32;
    let tight = over > 0.0 && over <= s(SECTION_GAP) * gaps;
    let gap = if tight { s(SECTION_GAP) - over / gaps } else { s(SECTION_GAP) };
    if over > 0.0 && !tight {
        header_line(ui, &shown, gap, true, p);
        return;
    }
    let right = layout.header_right != mirrored(ui);
    let direction = if right {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    ui.horizontal(|ui| {
        ui.with_layout(direction, |ui| {
            let width = header_line(ui, &shown, gap, false, p);
            if !tight {
                ui.data_mut(|d| d.insert_temp(id, width));
            }
        });
    });
}

fn draw_element(ui: &mut Ui, element: DeckElement, p: &mut Parts<'_>) {
    use DeckElement as E;
    let compact = p.compact;
    let index = p.index;
    let deck = &mut *p.deck;
    let engine = &mut *p.engine;
    let playing = engine.is_playing(index);
    let position = engine.position_secs(index);
    let big = if compact { vec2(sx(60.0), s(32.0)) } else { vec2(sx(76.0), s(44.0)) };
    match element {
        E::Header => {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(fill(tr("DECK {}"), &[&(index + 1)]))
                            .strong()
                            .color(crate::skin::deck(index)),
                    );
                    // Two decks shown: the other deck on this side, lit
                    // while it plays unseen.
                    if let Some((other, playing)) = p.other_deck {
                        let label = RichText::new(keep!("⇄ {}", other + 1)).small().strong();
                        let label = if playing { label.color(crate::skin::deck(other)) } else { label.weak() };
                        let hint = if playing {
                            crate::lang::fill(tr("Show deck {} (playing)"), &[&(other + 1)])
                        } else {
                            crate::lang::fill(tr("Show deck {} here"), &[&(other + 1)])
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
                    if let Some(title) = p.deck.loading_title() {
                        ui.spinner();
                        ui.label(fill(tr("Loading {}…"), &[&data(title.to_owned())]));
                    }
                    if p.deck.track.is_some() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let locked = p.load_lock && p.engine.is_playing(index);
                            let hint = if locked {
                                tr("Eject/Load Lock: stop the deck first")
                            } else {
                                tr("Take the track off this deck")
                            };
                            let eject = ui
                                .add_enabled(!locked, egui::Button::new(RichText::new(tr("EJECT")).small()))
                                .on_hover_text(&hint)
                                .on_disabled_hover_text(hint);
                            p.out.eject = eject.clicked();
                        });
                    }
                });
                header_box(ui, p);
                if let Some(err) = &p.deck.error {
                    ui.colored_label(WARN, err);
                }
            });
        }
        E::Title => match &deck.track {
            Some(track) => {
                // Dragging the title takes the track to a playlist or another deck.
                let response = if compact {
                    ui.label(RichText::new(keep!("{} — {}", track.title, track.artist)).strong())
                } else {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(data(&track.title)).size(18.0).strong());
                        ui.label(data(&track.artist));
                    })
                    .response
                };
                let response = response
                    .interact(Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text(tr("Drag to a playlist, deck or channel"));
                p.out.drag_track |= response.drag_started();
            }
            // As tall as a loaded one's, so every deck is the same size.
            None if compact => {
                ui.label(RichText::new(tr("Empty — double-click a track in the library")).weak());
            }
            None => {
                ui.vertical(|ui| {
                    ui.label(RichText::new(tr("Empty")).size(18.0).weak());
                    ui.label(RichText::new(tr("Double-click a track in the library")).weak());
                });
            }
        },
        E::Info => {
            let size = if compact { 20.0 } else { 26.0 };
            let Some(track) = &deck.track else {
                // Placeholders, as tall as the values.
                ui.label(RichText::new(keep!("---.--")).size(size).monospace().weak());
                ui.label(RichText::new(tr("BPM")).weak());
                return;
            };
            ui.label(
                RichText::new(crate::deck::format_bpm(deck.current_bpm().unwrap_or(0.0)))
                    .size(size)
                    .monospace(),
            );
            ui.label(tr("BPM"));
            if deck.is_analysing() {
                ui.spinner().on_hover_text(tr("Detecting the beat grid and key"));
            }
            ui.separator();
            ui.label(
                RichText::new(keep!("{:+.2}%", (deck.tempo_ratio() - 1.0) * 100.0)).monospace(),
            );
            if let Some(heard) = deck.heard_key() {
                ui.separator();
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
                ui.separator();
                ui.label(RichText::new(display_key(key, deck.prefs.key_notation)).monospace());
            }
            let mut new_gain = None;
            if deck.prefs.auto_gain {
                ui.separator();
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
                new_gain = measured.or(response.changed().then_some(gain));
            }
            ui.separator();
            let size = if compact { 15.0 } else { 20.0 };
            ui.label(RichText::new(format_time(position)).size(size).monospace());
            let remaining =
                RichText::new(keep!("-{}", format_time(track.duration - position))).size(size).monospace();
            ui.label(match end_warning(ui, p.end_warning, track.duration - position, playing) {
                Some(true) => remaining.color(RED),
                _ => remaining.weak(),
            });
            // Bar counter, and bars until the next memory cue, like rekordbox.
            ui.separator();
            let (bar, beat) = track.bar_and_beat(position);
            ui.label(RichText::new(keep!("{bar}.{beat}")).size(size).monospace())
                .on_hover_text(tr("Bar and beat"));
            if let Some(beats) = track.beats_to_next_memory(position) {
                let soon = beats <= 16;
                let color = if soon { CUE_COLOR } else { ui.visuals().weak_text_color() };
                ui.label(
                    RichText::new(fill(tr("{} Bars"), &[&crate::deck::bars_label(beats)]))
                        .size(size * 0.8)
                        .monospace()
                        .color(color),
                )
                .on_hover_text(tr("Bars.beats to the next memory cue"));
            }
            if let Some(db) = new_gain {
                deck.set_track_gain(db, engine);
            }
        }
        E::Overview => {
            let height = if compact { 28.0 } else { 44.0 };
            let width = ui.available_width().max(160.0);
            // Below it, with stems, which parts of the track have them (room
            // kept without, so every deck is the same size).
            let strip_height = if compact { 3.0 } else { 4.0 };
            // The sections as labels to click (room kept without them too).
            let labels_height = if compact { 16.0 } else { 20.0 };
            let below = labels_height + 2.0 + strip_height + 2.0;
            let Some(track) = &deck.track else {
                let (whole, _) = ui.allocate_exact_size(vec2(width, height + below), Sense::hover());
                let rect = egui::Rect::from_min_size(whole.min, vec2(width, height));
                ui.painter().rect_filled(rect, crate::skin::corner(2.0), ui.visuals().extreme_bg_color);
                return;
            };
            let strip = match &deck.stems {
                crate::deck::Stems::Ready(layers) => Some((layers.clone(), strip_height)),
                _ => None,
            };
            let (whole, response) = ui.allocate_exact_size(vec2(width, height + below), Sense::click_and_drag());
            let rect = egui::Rect::from_min_size(whole.min, vec2(width, height));
            let hot_cues = hot_cue_marks(track);
            let markers = Markers {
                beats: &[],
                hot_cues: &hot_cues,
                memory_cues: &track.memory_cues,
                memory_loops: &track.memory_loops,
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
            let (clicked, held) =
                section_labels(ui, labels, track, &deck.section_queue, shown, deck.hot_cue_gate, id);
            if !track.sections.is_empty() {
                let target = crate::tour::Target::SectionLabels;
                crate::tour::mark_first(ui.ctx(), labels, target, false);
            }
            if let Some((layers, h)) = &strip {
                let under = egui::Rect::from_min_size(
                    labels.left_bottom() + vec2(0.0, 2.0),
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
            let size = p.round_size.unwrap_or(big.y);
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
            let size = p.round_size.unwrap_or(big.y);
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
            let button = toggle_in(ui, deck.queue_mode, keep!("QUEUE"), RED).on_hover_text(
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
            split(ui, &[1.2, 1.2, 1.8], |ui, i| match i {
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
                if ui.button(label).on_hover_text(hover).clicked() {
                    deck.resize_loop(factor, engine);
                }
            });
        }
        E::BeatLoops => {
            const BEATS: [f64; 4] = [1.0, 4.0, 8.0, 16.0];
            split(ui, &[1.0; 4], |ui, i| {
                {
                    let beats = BEATS[i];
                    if ui.button(keep!("{beats}")).on_hover_text(fill(tr("{}-beat loop"), &[&beats])).clicked() {
                        deck.beat_loop(beats, engine);
                    }
                }
            });
        }
        E::BeatJump => {
            // JUMP ◀ − 4 beats + ▶: the arrows jump, − and + set how far.
            let size = deck.jump_size;
            split(ui, &[1.0, 1.0, 2.2, 1.0, 1.0], |ui, i| match i + 1 {
                1 => {
                    if ui.button(keep!("◀")).on_hover_text(tr("Jump back")).clicked() {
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
                    let beats = if size == 1.0 { tr("1 beat") } else { crate::lang::fill(tr("{} beats"), &[&beats_label(size)]) };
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
                    if ui.button(keep!("▶")).on_hover_text(tr("Jump forward")).clicked() {
                        deck.beat_jump(deck.jump_size, engine);
                    }
                }
            });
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
                    if ui.button(keep!("◀")).on_hover_text(tr("Previous memory cue")).clicked() {
                        deck.memory_call(false, engine);
                    }
                }
                _ => {
                    if ui.button(keep!("▶")).on_hover_text(tr("Next memory cue")).clicked() {
                        deck.memory_call(true, engine);
                    }
                }
            });
        }
        E::MemorySet => {
            split(ui, &[1.2, 1.8], |ui, i| {
                if i == 0 {
                    let set = ui.button(tr("SET"));
                    if set.on_hover_text(tr("Save the cue or loop as a memory cue")).clicked() {
                        deck.memory_set(engine);
                    }
                } else {
                    let delete = ui.button(tr("DELETE"));
                    if delete.on_hover_text(tr("Delete the memory cue here")).clicked() {
                        deck.memory_delete();
                    }
                }
            });
        }
        E::PadModes => {
            // Pad modes like rekordbox; the controller's mode buttons switch them too.
            // Narrower where the deck is, as the pads are.
            let room = (ui.available_width() - 8.0 * s(GAP)) / 9.0;
            let fits = if room > sx(UNIT) { (room + s(GAP)) / (sx(UNIT) + s(GAP)) } else { room / sx(UNIT) };
            let weight = fits.clamp(0.6, if compact { 1.0 } else { 1.3 });
            // Then the memory list, in the pads' place.
            split(ui, &[weight; 9], |ui, i| {
                let Some(&mode) = PadMode::ALL.get(i) else {
                    let label = RichText::new(tr("MEM")).small();
                    let hover = tr("MEMORY: the track's memory cues and loops, and which loop is active");
                    if ui.selectable_label(deck.memory_list && !deck.grid_edit, label).on_hover_text(hover).clicked() {
                        deck.grid_edit = false;
                        deck.memory_list = !deck.memory_list;
                    }
                    return;
                };
                let label = RichText::new(pad_mode_short(mode)).small();
                let lit = deck.pad_mode == mode && !deck.grid_edit && !deck.memory_list;
                if ui.selectable_label(lit, label).on_hover_text(mode.label()).clicked() {
                    deck.grid_edit = false;
                    deck.set_pad_mode(mode);
                }
            });
        }
        E::PadShift if deck.grid_edit => {}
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
            let pads = PadBox::new(ui, compact);
            pads.show_in(ui, |ui| grid_editor(ui, deck, position, index, compact, &mut p.out));
        }
        E::Pads if deck.memory_list => {
            let pads = PadBox::new(ui, compact);
            pads.show_in(ui, |ui| memory_list(ui, deck, engine, position, &pads, compact, &mut p.out));
        }
        E::Pads if deck.pad_mode == PadMode::PadFx => {
            let shift_held = deck.screen_shift || ui.input(|i| i.modifiers.shift);
            pad_fx_area(ui, deck, p.effects, p.pad_held, &mut p.out, shift_held, index, compact);
        }
        E::Pads if deck.pad_mode == PadMode::Stems => {
            stems_pads(ui, deck, engine, &mut p.out, p.stem_model, p.live_stems, compact);
        }
        E::Pads => {
            let shift_held = deck.screen_shift || ui.input(|i| i.modifiers.shift);
            let pads = PadBox::new(ui, compact);
            pads.show_in(ui, |ui| {
                for row in [0..4, 4..8] {
                    ui.horizontal(|ui| {
                        for slot in row {
                            let face = pad_face(deck, slot, shift_held, p.effects, engine, index);
                            let text = RichText::new(face.label)
                                .strong()
                                .size(if compact { 11.0 } else { 13.0 });
                            // Held pads must keep counting as held past egui's click time.
                            let button = egui::Button::new(text)
                                .fill(face.fill)
                                .min_size(pads.pad)
                                .sense(Sense::click_and_drag());
                            let response = ui
                                .add_enabled(deck.track.is_some() || deck.pad_mode == PadMode::Sampler, button)
                                .on_hover_text(face.hover);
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
                                    p.out.pick_color = Some((slot, response.rect.left_bottom()));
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
                if (down.is_some() || up.is_some()) && mode != PadMode::HotCue {
                    let caption = pad_parameter_caption(deck, p.effects, shift_held);
                    let (less, more) = match mode {
                        PadMode::BeatJump if shift_held => (tr("Shorter jumps (÷16)"), tr("Longer jumps (×16)")),
                        PadMode::BeatJump => (tr("Shorter jumps (½); Shift: ÷16"), tr("Longer jumps (×2); Shift: ×16")),
                        PadMode::BeatLoop => (tr("Shorter loops (½)"), tr("Longer loops (×2)")),
                        _ => (tr("Previous"), tr("Next")),
                    };
                    ui.horizontal(|ui| {
                        let side = (pads.size.x - 3.0 * s(PAD_GAP)) / 4.0;
                        let arrow = |ui: &mut Ui, label: Text, action: Option<DeckAction>, hover: Text| {
                            let button = egui::Button::new(RichText::new(label).strong()).min_size(vec2(side, 0.0));
                            ui.add_enabled(action.is_some(), button).on_hover_text(hover).clicked()
                        };
                        if arrow(ui, keep!("<"), down, less) && let Some(action) = down {
                            p.out.pad_events.extend([(action, true), (action, false)]);
                        }
                        ui.add_sized(
                            vec2(2.0 * side + s(PAD_GAP), ui.spacing().interact_size.y),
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
                    .worded(range.label())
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
                        if ui.button(keep!("−")).on_hover_text(tr("Key down a semitone")).clicked() {
                            deck.set_key_shift(deck.key_shift - 1, engine);
                        }
                    }
                    1 => {
                        let shift = ui.button(keep!("{:+}", deck.key_shift));
                        if shift.on_hover_text(tr("Semitones; click to reset")).clicked() {
                            deck.set_key_shift(0, engine);
                        }
                    }
                    _ => {
                        if ui.button(keep!("+")).on_hover_text(tr("Key up a semitone")).clicked() {
                            deck.set_key_shift(deck.key_shift + 1, engine);
                        }
                    }
                });
            }
        }
        E::KeySyncTap => {
            stack(ui, 2, |ui, row| {
                if row == 0 {
                    p.out.key_sync = toggle(ui, deck.key_synced, tr("KEY SYNC"))
                        .on_hover_text(tr("Match the master's key"))
                        .clicked();
                } else if ui.button(tr("TAP")).on_hover_text(tr("Tap the BPM")).clicked()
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
                ui.vertical(|ui| grid_editor(ui, deck, position, index, compact, &mut p.out));
            }
        }
        E::TempoFader => {
            // Like on a CDJ, pulling the fader down makes the track faster.
            let mut fader = -deck.tempo_fader;
            ui.spacing_mut().slider_width = sy(if compact { 110.0 } else { 170.0 });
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
            tempo_display(ui, deck, engine, playing, position, index, &ranges, &mut p.out.status);
        }
        E::TempoReset => {
            if ui.button(tr("RESET")).on_hover_text(tr("Tempo back to ±0")).clicked() {
                deck.reset_tempo(engine);
            }
        }
        E::Nudge => {
            stack(ui, 2, |ui, row| {
                if row == 0 {
                    caption(ui, keep!("NUDGE"));
                    return;
                }
                split(ui, &[1.0, 1.0], |ui, i| {
                    let (label, steps, hover) =
                        if i == 0 { (keep!("−"), -3, tr("Nudge slower (hold)")) } else { (keep!("+"), 3, tr("Nudge faster (hold)")) };
                    let button = ui.add(egui::Button::new(label).sense(Sense::click_and_drag()));
                    if button.on_hover_text(hover).is_pointer_button_down_on() {
                        deck.jog(steps, engine);
                    }
                });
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
    compact: bool,
    out: &mut DeckOut,
) {
    let Some(track) = &deck.track else {
        ui.label(RichText::new(tr("Load a track to edit its beat grid")).weak());
        return;
    };
    let (straight, old_bpm) = (track.grid_is_straight(), track.grid_bpm());
    let size = if compact { 12.0 } else { 14.0 };
    let width = ui.available_width();
    let row_height = if compact { 24.0 } else { 30.0 };
    let wide =
        |ui: &mut Ui, n: f32| vec2((ui.available_width() - (n - 1.0) * s(PAD_GAP)) / n, row_height);
    let mut edited = false;
    ui.add_enabled_ui(straight, |ui| {
        ui.set_width(width);
        ui.horizontal(|ui| {
            // The main one: the grid's beat 1 goes where the needle is.
            let renumber = wide(ui, 4.0);
            let start = egui::Button::new(RichText::new(tr("GRID STARTS HERE")).strong().size(size))
                .fill(CUE_COLOR.gamma_multiply(0.35))
                .min_size(vec2(ui.available_width() - renumber.x - s(PAD_GAP), row_height));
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
    let lit = STEM_COLORS[1];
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

/// The stem parts' colours on the STEMS pads.
pub(super) const STEM_COLORS: [Color32; 4] = [
    Color32::from_rgb(235, 200, 60),
    Color32::from_rgb(90, 200, 120),
    Color32::from_rgb(70, 150, 235),
    Color32::from_rgb(225, 90, 70),
];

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
    compact: bool,
) {
    use crate::deck::Stems;
    let pads = PadBox::new(ui, compact);
    let size = if compact { 11.0 } else { 13.0 };
    let loaded = deck.track.is_some();
    let ready = matches!(deck.stems, Stems::Ready(_));
    pads.show_in(ui, |ui| {
        ui.horizontal(|ui| {
            for (part, label) in rofloxbox_control::STEM_PARTS.iter().enumerate() {
                let color = STEM_COLORS[part];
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

/// A small name in front of (or above) a group of buttons.
fn caption(ui: &mut Ui, text: Text) {
    ui.label(RichText::new(text).small().weak());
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
    compact: bool,
    out: &mut DeckOut,
) {
    let Some(track) = &deck.track else {
        ui.label(RichText::new(tr("Load a track to see its memory cues")).weak());
        return;
    };
    let points = deck.memory_points();
    let bpm = track.bpm;
    let active: Vec<bool> =
        points.iter().map(|&(s, e)| e.is_some_and(|e| track.is_active_loop((s, e)))).collect();
    // The one playback is at or past last.
    let here = points.iter().rposition(|p| p.0 <= position + 0.005);
    let size = if compact { 11.0 } else { 13.0 };
    let row = pads.row;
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
                    let main = width - active_w - delete_w - 2.0 * s(PAD_GAP);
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
                    let delete = egui::Button::new(RichText::new(keep!("✕")).size(size)).min_size(vec2(delete_w, row));
                    if ui.add(delete).on_hover_text(tr("Delete it")).clicked() {
                        remove = Some((start, end));
                    }
                });
            }
        });
    ui.horizontal(|ui| {
        let side = (pads.size.x - 3.0 * s(PAD_GAP)) / 4.0;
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

struct PadBox {
    size: egui::Vec2,
    /// A settings row.
    row: f32,
    /// The pads' (or settings') part, above the bottom row.
    body: f32,
    pad: egui::Vec2,
}

const PAD_GAP: f32 = 3.0;

impl PadBox {
    fn new(ui: &Ui, compact: bool) -> Self {
        // At the buttons' size; narrower when the row is.
        let width = ui.available_width().min(sx(PADS_WIDTH)).max(sx(200.0));
        // Four settings rows (two columns of four pads), whatever the width,
        // so the pads keep their shape on small screens.
        let row = sy(if compact { 22.0 } else { 26.0 });
        let body = 4.0 * row + 3.0 * s(PAD_GAP);
        let footer = ui.spacing().interact_size.y;
        Self {
            size: vec2(width, body + s(PAD_GAP) + footer),
            row,
            body,
            pad: vec2((width - 3.0 * s(PAD_GAP)) / 4.0, (body - s(PAD_GAP)) / 2.0),
        }
    }

    /// Draws `contents` in the box, with the pads' spacing.
    fn show_in(&self, ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        ui.allocate_ui_with_layout(self.size, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_size(self.size);
            ui.spacing_mut().item_spacing = vec2(s(PAD_GAP), s(PAD_GAP));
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
    compact: bool,
) {
    let pads = PadBox::new(ui, compact);
    let PadBox { row, body, pad, .. } = pads;
    pads.show_in(ui, |ui| {
        let shift = if shift_held { 8 } else { 0 };
        let page = usize::from(deck.pad_fx_page) * 8;
        if deck.pad_fx_settings {
            pad_fx_settings(ui, deck, effects, pad_held, out, shift_held, index, row, body);
        } else {
            for pads in [0..4, 4..8] {
                ui.horizontal(|ui| {
                    for slot in pads {
                        let fx = (slot + shift + page) % 16;
                        let set = effects.pad_slot(fx);
                        let lit = effects.pad == Some((index, fx as u8));
                        let text = RichText::new(set.short())
                            .strong()
                            .size(if compact { 11.0 } else { 13.0 })
                            .color(if lit { Color32::WHITE } else { pad_fx_color(set.effect) });
                        let button = egui::Button::new(text)
                            .fill(if lit {
                                crate::skin::accent().gamma_multiply(0.6)
                            } else {
                                crate::skin::gray(30)
                            })
                            .min_size(pad)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Each section's drawn size (width, height) at a stretch, in the main
    /// area (900 wide) or the side column.
    fn measure(engine: &mut Engine, section: Section, side: bool, stretch: (f32, f32)) -> (f32, f32) {
        let ctx = egui::Context::default();
        let mut layout = DeckLayout::everything();
        layout.set_size(section, stretch);
        let effects = Effects::default();
        let mut deck = Deck::new(0);
        let (mut cue_held, mut pad_held) = (false, [None; 8]);
        let mut size = (0.0, 0.0);
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 1000.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                use crate::gui::ShowOn as _;
                egui::CentralPanel::default().show_in(ctx, |ui| {
                    set_in_side(ui, side);
                    SIDE_SCALE.set(if side { layout.size(section).0.max(1.0) } else { 1.0 });
                    TEMPO_SCALE.set(layout.size(Section::Tempo).0);
                    let width = if side { side_width() } else { 900.0 };
                    let mut p = Parts {
                        deck: &mut deck,
                        engine: &mut *engine,
                        effects: &effects,
                        cue_held: &mut cue_held,
                        pad_held: &mut pad_held,
                        index: 0,
                        compact: false,
                        is_master: false,
                        needle_lock: false,
                        end_warning: 0.0,
                        load_lock: false,
                        tempo_ranges: vec![],
                        stem_model: false,
                        live_stems: false,
                        pads_shown: true,
                        round_size: None,
                        other_deck: None,
                        layout: &layout,
                        editing: false,
                        out: DeckOut::default(),
                    };
                    let r = ui
                        .allocate_ui_with_layout(
                            vec2(width, 900.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_max_width(width);
                                draw_section(ui, section, &layout, &mut p)
                            },
                        )
                        .response
                        .rect;
                    size = (r.width().round(), r.height().round());
                });
            });
        }
        size
    }

    /// Run by hand (it opens the audio output): prints each section's size
    /// at 50 / 100 / 200 % each way, and checks that each way does
    /// something.
    #[test]
    #[ignore]
    fn every_section_stretches() {
        let mut engine = Engine::start(&rofloxbox_audio::AudioOptions::default()).expect("audio output");
        let mut bad = vec![];
        for section in Section::ALL.into_iter().filter(|s| s.resizable()) {
            for side in [false, true] {
                // Round buttons are stretched both ways at once.
                let (big, small) = if section.round() { ((2.0, 2.0), (0.5, 0.5)) } else { ((2.0, 1.0), (0.5, 1.0)) };
                let (tall_s, short_s) = if section.round() { (big, small) } else { ((1.0, 2.0), (1.0, 0.5)) };
                let one = measure(&mut engine, section, side, (1.0, 1.0));
                let wide = measure(&mut engine, section, side, big);
                let narrow = measure(&mut engine, section, side, small);
                let tall = measure(&mut engine, section, side, tall_s);
                let short = measure(&mut engine, section, side, short_s);
                println!(
                    "{:<20} {:<5} 100%: {:>4}x{:<4} w200: {:>4}x{:<4} w50: {:>4}x{:<4} h200: {:>4}x{:<4} h50: {:>4}x{:<4}",
                    section.label(),
                    if side { "side" } else { "main" },
                    one.0, one.1, wide.0, wide.1, narrow.0, narrow.1, tall.0, tall.1, short.0, short.1
                );
                if wide.0 < one.0 * 1.3 || narrow.0 > one.0 - 8.0 {
                    bad.push(format!("{} ({}) width", section.label(), if side { "side" } else { "main" }));
                }
                // Shorter only as far as the buttons' text allows (one row
                // under a title: a few points).
                if tall.1 < one.1 * 1.3 || short.1 > one.1 - 5.0 {
                    bad.push(format!("{} ({}) height", section.label(), if side { "side" } else { "main" }));
                }
            }
        }
        assert!(bad.is_empty(), "stretching does little: {bad:#?}");
    }
}
