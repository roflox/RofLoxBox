//! One deck: the loaded track, its cue points, loops, tempo and transport.

use crate::lang::{Text, data, fill, keep, tr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rofloxbox_audio::{
    Command, CrossfaderSide, DRUMS, Engine, PARTS, StemLayers, TrackAudio, VOCALS, band_waveform,
    decode_file, peak_waveform,
};
use rofloxbox_control::PadMode;
use rofloxbox_formats::anlz::{
    AnlzFile, CueKind, CueListKind, CueStatus, Section, Waveform, WaveformKind,
};
use rofloxbox_formats::pdb::LibraryTrack;
use crate::gui::{self as egui, Color32};

use crate::library::UsbLibrary;
use crate::waveform::WaveformData;

pub const HOT_CUES: usize = 8;
pub(crate) const HOT_CUE_DEFAULT: Color32 = Color32::from_rgb(40, 200, 80);

/// Audio moved by one turn of the jog, paused or scratching: like a
/// 33⅓ rpm record, 1.8 s.
const JOG_SECONDS_PER_TURN: f64 = 1.8;
/// Speed change per jog step while playing, and how long it lasts.
/// Pitch bend when spinning one turn per second, at sensitivity 1.
const BEND_PER_TURN_PER_SECOND: f64 = 0.25;
/// The bend stops this long after the last jog movement.
const NUDGE_HOLD: Duration = Duration::from_millis(35);
/// Jog speed is measured over this much recent movement.
const JOG_WINDOW: Duration = Duration::from_millis(50);
/// Jog search movement per step.
const SEARCH_SECONDS_PER_STEP: f64 = 0.1;
/// Loop in / out adjust: how far one jog turn moves the point, and how
/// long the adjust lasts untouched (as on Pioneer players).
const LOOP_ADJUST_SECONDS_PER_TURN: f64 = 0.5;
const LOOP_ADJUST_TIMEOUT: Duration = Duration::from_secs(10);
/// Shortest loop an adjust leaves.
const SHORTEST_LOOP: f64 = 0.01;
/// Positions this close to the cue point count as "at the cue".
pub const AT_CUE: f64 = 0.02;
/// Beat-jump pads: back/forward pairs.
pub const BEAT_JUMPS: [f64; 8] = [-1.0, 1.0, -2.0, 2.0, -4.0, 4.0, -8.0, 8.0];
/// How long after letting go of a synced deck's waveform it snaps onto the
/// master's beat: past the engine's coast after a release, and a buffer.
const SNAP_AFTER: std::time::Duration = std::time::Duration::from_millis(120);

/// The BPM a tempo can be typed in as (half-time ambient to double-time
/// drum & bass); beyond is surely a typo.
pub const BPM_LIMITS: std::ops::RangeInclusive<f64> = 20.0..=400.0;

/// The tempo range and fader position that play a track of `track_bpm` at
/// `bpm` (see [`Deck::set_bpm`]).
pub fn plan_bpm(
    track_bpm: f64,
    bpm: f64,
    current: TempoRange,
    ranges: &[TempoRange],
) -> Result<(TempoRange, f32), Text> {
    if !BPM_LIMITS.contains(&bpm) {
        return Err(fill(tr("{} BPM is out of reach: {}–{} BPM"), &[&keep!("{:.2}", bpm), &keep!("{:.0}", BPM_LIMITS.start()), &keep!("{:.0}", BPM_LIMITS.end())]));
    }
    let offset = bpm / track_bpm - 1.0;
    if offset.abs() > TempoRange::WIDE.fraction() + 1e-9 {
        return Err(fill(tr("{} BPM is more than ±100 % from the track's {}"), &[&keep!("{:.2}", bpm), &keep!("{:.2}", track_bpm)]));
    }
    let range = if offset.abs() <= current.fraction() + 1e-9 {
        current
    } else {
        let mut fitting: Vec<TempoRange> =
            ranges.iter().copied().filter(|r| r.fraction() + 1e-9 >= offset.abs()).collect();
        fitting.sort();
        fitting.first().copied().unwrap_or(TempoRange::WIDE)
    };
    Ok((range, (offset / range.fraction()) as f32))
}

/// Beat-loop pad lengths in beats.
pub const BEAT_LOOPS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

/// A tempo fader range: ±`percent` %, where 100 is WIDE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TempoRange(pub u8);

impl TempoRange {
    pub const SIX: TempoRange = TempoRange(6);
    pub const TEN: TempoRange = TempoRange(10);
    pub const SIXTEEN: TempoRange = TempoRange(16);
    pub const WIDE: TempoRange = TempoRange(100);
    /// The ranges TEMPO RANGE steps through unless Settings say otherwise.
    pub const DEFAULTS: [TempoRange; 4] = [Self::SIX, Self::TEN, Self::SIXTEEN, Self::WIDE];

    /// A range of ±`percent` % (1–100).
    pub fn percent(percent: u8) -> Self {
        Self(percent.clamp(1, 100))
    }

    pub fn fraction(self) -> f64 {
        f64::from(self.0.clamp(1, 100)) / 100.0
    }

    pub fn label(self) -> Text {
        if self.0 >= 100 { keep!("WIDE") } else { keep!("±{}%", self.0) }
    }

    /// The next of `ranges` (in order, back to the first); a range not in
    /// the list goes to the first one above it.
    pub fn next(self, ranges: &[TempoRange]) -> Self {
        match ranges.iter().position(|&r| r == self) {
            Some(i) => ranges[(i + 1) % ranges.len()],
            None => ranges
                .iter()
                .copied()
                .find(|&r| r > self)
                .or(ranges.first().copied())
                .unwrap_or(self),
        }
    }

    /// The one of `ranges` closest to this one.
    pub fn nearest(self, ranges: &[TempoRange]) -> Self {
        ranges
            .iter()
            .copied()
            .min_by_key(|r| (i16::from(r.0) - i16::from(self.0)).abs())
            .unwrap_or(self)
    }
}

/// Saved as the percentage; older settings wrote the names Six, Ten,
/// Sixteen and Wide.
impl serde::Serialize for TempoRange {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0)
    }
}

impl<'de> serde::Deserialize<'de> for TempoRange {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Percent(u8),
            Name(String),
        }
        Ok(match Saved::deserialize(deserializer)? {
            Saved::Percent(p) => Self::percent(p),
            Saved::Name(name) => match name.as_str() {
                "Six" => Self::SIX,
                "Sixteen" => Self::SIXTEEN,
                "Wide" => Self::WIDE,
                _ => Self::TEN,
            },
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HotCue {
    pub seconds: f64,
    pub color: Color32,
}

/// Something queued to play when the section playing ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    /// A section, by its place in the track's list.
    Section(usize),
    /// A hot cue, by its slot.
    HotCue(usize),
}

/// Memory cues and loops per track as rekordbox keeps them.
pub const REKORDBOX_MEMORY_POINTS: u32 = rofloxbox_library::REKORDBOX_MEMORY_POINTS as u32;

/// Everything known about the track on a deck.
pub struct LoadedTrack {
    pub id: u32,
    /// The audio file.
    pub path: PathBuf,
    /// From RofLoxBox's collection rather than a USB export.
    pub from_collection: bool,
    /// The export it came from (USB tracks).
    pub usb_root: Option<PathBuf>,
    /// Auto Cue: where the first sound starts, when it was looked for.
    pub first_sound: Option<f64>,
    /// A memory loop rekordbox marked active: it loops when playback gets there.
    pub active_loop: Option<(f64, f64)>,
    pub title: String,
    pub artist: String,
    pub key: Option<String>,
    pub bpm: f64,
    pub duration: f64,
    pub waveform: WaveformData,
    /// Beat times with their bar position.
    pub beats: Vec<(f64, u16)>,
    pub hot_cues: [Option<HotCue>; HOT_CUES],
    pub memory_cues: Vec<f64>,
    /// Stored loops (start, end) from the memory cue list.
    pub memory_loops: Vec<(f64, f64)>,
    /// The memory cues and loops with a colour of their own, by their start.
    pub memory_colors: Vec<(f64, Color32)>,
    /// Memory loops made as beat loops: their length in beats (numerator,
    /// denominator), by their (start, end).
    pub loop_beats: Vec<((f64, f64), (u16, u16))>,
    /// rekordbox's analysis of the track (`.DAT`), to work its waveform out
    /// again.
    pub analysis_path: Option<PathBuf>,
    /// Track gain in dB (Auto Gain), from the collection or the loudness.
    pub gain_db: f32,
    /// Its phrases with their roles (intro, build-up, drop, …).
    pub sections: Vec<crate::sections::Section>,
    /// Whether `sections` were set by hand.
    pub sections_edited: bool,
    /// Where the analysis' phrases start inside its sections.
    pub phrase_ticks: Vec<f64>,
    /// The sections from the analysis, to go back to.
    pub analysed_sections: Vec<crate::sections::Section>,
}

impl LoadedTrack {
    /// Whether sections set by hand start beside the beats.
    fn sections_off_grid(&self) -> bool {
        self.sections_edited && !crate::sections::on_beats(&self.sections, &self.beats)
    }

    /// The length in beats of the memory loop at `range`, if it was made as
    /// a beat loop.
    pub fn loop_beats_of(&self, range: (f64, f64)) -> Option<(u16, u16)> {
        self.loop_beats
            .iter()
            .find(|(r, _)| (r.0 - range.0).abs() < 0.001 && (r.1 - range.1).abs() < 0.001)
            .map(|(_, beats)| *beats)
    }

    /// The colour of the memory cue or loop at `start`, if it has one of its
    /// own.
    pub fn memory_color(&self, start: f64) -> Option<Color32> {
        self.memory_colors.iter().find(|(s, _)| (s - start).abs() < 0.001).map(|(_, color)| *color)
    }

    /// Whether a memory cue or loop starts at `start`.
    fn has_memory_at(&self, start: f64) -> bool {
        let mut starts = self.memory_cues.iter().copied().chain(self.memory_loops.iter().map(|l| l.0));
        starts.any(|s| (s - start).abs() < 0.001)
    }

    /// Drops the colours of memory cues and loops that are gone.
    fn tidy_memory_colors(&mut self) {
        let mut colors = std::mem::take(&mut self.memory_colors);
        colors.retain(|c| self.has_memory_at(c.0));
        self.memory_colors = colors;
    }

    /// Its memory cues and loops as waveform markers.
    #[allow(clippy::type_complexity)]
    pub fn memory_marks(&self) -> (Vec<(f64, Color32)>, Vec<((f64, f64), Color32)>) {
        let color = |start| self.memory_color(start).unwrap_or(crate::waveform::MEMORY_CUE);
        (
            self.memory_cues.iter().map(|&t| (t, color(t))).collect(),
            self.memory_loops.iter().map(|&l| (l, color(l.0))).collect(),
        )
    }

    /// Whether `range` is the track's active loop.
    pub fn is_active_loop(&self, range: (f64, f64)) -> bool {
        self.active_loop
            .is_some_and(|(s, e)| (s - range.0).abs() < 0.001 && (e - range.1).abs() < 0.001)
    }

    fn beat_length(&self) -> f64 {
        if self.bpm > 0.0 { 60.0 / self.bpm } else { 0.5 }
    }

    /// The beat grid as recorded sessions keep it, to redo sync.
    pub fn session_grid(&self) -> rofloxbox_audio::Grid {
        rofloxbox_audio::Grid {
            bpm: self.bpm,
            beats: self.beats.iter().map(|b| b.0).collect(),
            bars: self.beats.iter().map(|b| b.1).collect(),
        }
    }

    /// Position in beats (fractional) at `seconds`, from the beat grid, or
    /// from the BPM if there is none.
    pub fn beat_at(&self, seconds: f64) -> f64 {
        let beats = &self.beats;
        if beats.len() < 2 {
            return seconds / self.beat_length();
        }
        let i = beats.partition_point(|&(t, _)| t <= seconds);
        let (a, b) = match i {
            0 => (0, 1),
            i if i >= beats.len() => (beats.len() - 2, beats.len() - 1),
            i => (i - 1, i),
        };
        let (ta, tb) = (beats[a].0, beats[b].0);
        a as f64 + (seconds - ta) / (tb - ta)
    }

    /// Inverse of [`LoadedTrack::beat_at`].
    pub fn time_of_beat(&self, beat: f64) -> f64 {
        let beats = &self.beats;
        if beats.len() < 2 {
            return beat * self.beat_length();
        }
        let a = (beat.floor().max(0.0) as usize).min(beats.len() - 2);
        let (ta, tb) = (beats[a].0, beats[a + 1].0);
        ta + (beat - a as f64) * (tb - ta)
    }

    /// Where a loop of `beats` made at `seconds` starts: quantized, on
    /// the beat playback is in (for loops under a beat, on a step of the
    /// loop's own length); otherwise right there.
    pub fn beat_loop_start(&self, seconds: f64, beats: f64, quantize: bool) -> f64 {
        if !quantize {
            return seconds;
        }
        let step = beats.min(1.0);
        // A hair of slack: a position right on a beat can read a hair
        // before it, which would floor to the beat before.
        let beat = ((self.beat_at(seconds) + 1e-6) / step).floor() * step;
        self.time_of_beat(beat)
    }

    pub fn nearest_beat_time(&self, seconds: f64) -> f64 {
        self.time_of_beat(self.beat_at(seconds).round())
    }

    /// The bar (counted from 1 at the first downbeat) and the beat in it
    /// (1–4) at `seconds`, like rekordbox's bar counter.
    pub fn bar_and_beat(&self, seconds: f64) -> (i64, u16) {
        let index = self.beat_at(seconds).floor() as i64;
        let beats = &self.beats;
        if beats.len() < 2 {
            return (index.div_euclid(4) + 1, (index.rem_euclid(4) + 1) as u16);
        }
        // Beats before the first downbeat belong to bar 0 (a pickup).
        let first_downbeat = beats.iter().position(|b| b.1 == 1).unwrap_or(0) as i64;
        let in_grid = index.clamp(0, beats.len() as i64 - 1) as usize;
        let beat = if index < 0 { 1 } else { beats[in_grid].1.clamp(1, 4) };
        let bar = (index - first_downbeat).div_euclid(4) + 1;
        (bar, beat)
    }

    /// Whole beats from `seconds` to the next memory cue or loop ahead.
    pub fn beats_to_next_memory(&self, seconds: f64) -> Option<i64> {
        let now = self.beat_at(seconds);
        self.memory_cues
            .iter()
            .copied()
            .chain(self.memory_loops.iter().map(|l| l.0))
            .filter(|&t| t > seconds + 0.01)
            .map(|t| (self.beat_at(t) - now).ceil() as i64)
            .min()
    }

    /// Whether the grid keeps one tempo (every beat within 5 ms of a
    /// straight line), which the grid edits need. No grid counts as one.
    pub fn grid_is_straight(&self) -> bool {
        let n = self.beats.len();
        if n < 3 {
            return true;
        }
        // Least-squares line through (index, time).
        let mean_i = (n - 1) as f64 / 2.0;
        let mean_t = self.beats.iter().map(|b| b.0).sum::<f64>() / n as f64;
        let (mut num, mut den) = (0.0, 0.0);
        for (i, b) in self.beats.iter().enumerate() {
            num += (i as f64 - mean_i) * (b.0 - mean_t);
            den += (i as f64 - mean_i).powi(2);
        }
        let slope = num / den;
        self.beats
            .iter()
            .enumerate()
            .all(|(i, b)| (mean_t + (i as f64 - mean_i) * slope - b.0).abs() < 0.005)
    }

    /// The grid's tempo: the track's BPM, or when it has none (0), the
    /// average beat length of the grid.
    pub fn grid_bpm(&self) -> f64 {
        match (self.bpm > 0.0, self.beats.first(), self.beats.last()) {
            (false, Some(a), Some(b)) if self.beats.len() >= 2 && b.0 > a.0 => {
                60.0 * (self.beats.len() - 1) as f64 / (b.0 - a.0)
            }
            _ => self.bpm,
        }
    }

    /// The first beat and its number in the bar; without a grid, the start.
    fn grid_anchor(&self) -> (f64, u16) {
        self.beats.first().map_or((0.0, 1), |&(t, n)| (t, n.clamp(1, 4)))
    }

    /// Replaces the grid with a straight one at `bpm` that has beat
    /// `number` (1–4) at `anchor`, from the start of the track to its end.
    fn set_straight_grid(&mut self, anchor: f64, number: u16, bpm: f64) {
        self.beats = straight_beats(anchor, number, bpm, self.duration);
        self.bpm = bpm;
    }
}

/// Beats `60 / bpm` apart through `anchor` (beat `number` of its bar), from
/// the start to `duration`.
pub(crate) fn straight_beats(anchor: f64, number: u16, bpm: f64, duration: f64) -> Vec<(f64, u16)> {
    let beat = 60.0 / bpm;
    // Beats before the anchor, back to the start.
    let before = (anchor / beat + 1e-9).floor() as i64;
    let start = anchor - before as f64 * beat;
    let first = i64::from(number.clamp(1, 4)) - 1 - before;
    (0..)
        .map(|i: i64| (start + i as f64 * beat, ((first + i).rem_euclid(4) + 1) as u16))
        .take_while(|b| b.0 < duration)
        .collect()
}

/// Beats as rekordbox counts them down: `bars.beats`, e.g. 9 beats = "2.1".
pub fn bars_label(beats: i64) -> Text {
    keep!("{}.{}", beats / 4, beats % 4)
}

/// A load's first stage: the track ready to play, without its waveform,
/// which follows on the receiver.
type LoadResult = Result<(LoadedTrack, Arc<TrackAudio>, Receiver<WaveformData>)>;

/// An end of a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopEdge {
    In,
    Out,
}

pub struct Deck {
    /// The last beat loop made: its (start, end) and length in beats, so a
    /// memory loop stored from it keeps that length.
    beat_loop: Option<((f64, f64), (u16, u16))>,
    pub index: usize,
    pub track: Option<LoadedTrack>,
    /// The decoded audio, kept to reload it when the audio output restarts.
    audio: Option<Arc<TrackAudio>>,
    loading: Option<(String, Receiver<LoadResult>)>,
    /// The loaded track's waveform being worked out (just loaded, or its
    /// detail changed), with the track it is for.
    rewaving: Option<(PathBuf, Receiver<WaveformData>)>,
    /// Beat grid and key being detected for the loaded track.
    analysing: Option<Receiver<Detected>>,
    /// When the grid was last edited: the sections are worked out on the new
    /// one a moment later.
    grid_moved: Option<Instant>,
    /// The grid and sections before these edits: the sections follow from
    /// there, so many small steps don't add up to a wrong bar.
    before_grid_edits: Option<(Vec<(f64, u16)>, Vec<crate::sections::Section>)>,
    /// The sections being worked out are for an edited grid.
    following_grid: bool,
    /// Whether to ask if the ones set by hand are still the ones to use.
    pub ask_sections: Option<AskSections>,
    /// Sections were worked out, for the collection to keep.
    pub sections_found: bool,
    /// Detection filled in the grid or key; the collection should keep it.
    pub analysed: bool,
    pub error: Option<Text>,
    /// Something to tell in the status bar (taken from there each frame).
    pub notice: Option<Text>,
    pub cue_point: f64,
    previewing: bool,
    /// −1.0 (slowest) … 1.0 (fastest).
    pub tempo_fader: f32,
    pub tempo_range: TempoRange,
    /// Tempo set by sync, overriding the fader.
    pub sync_ratio: Option<f64>,
    /// This deck is the master the synced decks follow (kept up to date by
    /// the app): its own tempo fader stays in charge, SYNC or not.
    pub is_master: bool,
    pub sync: bool,
    pub quantize: bool,
    pub vinyl: bool,
    /// Master Tempo: the key stays the same when the tempo changes.
    pub key_lock: bool,
    pub loop_in: Option<f64>,
    pub loop_region: Option<(f64, f64)>,
    pub loop_active: bool,
    /// Loop in / out adjust: the jog moves that end of the active loop
    /// (since the last touch).
    pub loop_adjust: Option<(LoopEdge, Instant)>,
    /// Playback has been inside the active loop: a record let go outside
    /// it leaves the loop.
    in_loop: bool,
    /// The track's active loop was exited (RELOOP/EXIT while in it): not
    /// armed again until it's entered again, or the track loaded again.
    active_loop_off: bool,
    jog_touched: bool,
    /// Turning the whole wheel scratches (wheels that don't feel a touch).
    pub wheel_scratch: bool,
    wheel_grip: WheelGrip,
    nudge_until: Option<Instant>,
    /// Jog steps since the last frame, and the smoothed spin speed
    /// (steps per second) the pitch bend follows.
    nudge_steps: std::collections::VecDeque<(Instant, f64)>,
    nudge_velocity: f64,
    nudge_sent: f64,
    last_poll: Instant,
    /// With SYNC: how far (in beats) this deck sits from the master's beat
    /// on purpose, after the DJ nudged it; drift correction keeps it.
    pub phase_offset: f64,
    /// A nudge or scratch just ended: take the current phase as the offset.
    pub rephase: bool,
    /// Let go of after dragging its waveform while synced: onto the
    /// nearest beat (the master's, or for the master a synced deck's) once
    /// the record has settled, not before this (the engine takes the
    /// release with its next buffers).
    pub snap_at: Option<std::time::Instant>,
    /// The waveform is held by the mouse, stopping the deck.
    grabbed: bool,
    /// The waveform was dragged (grabbed or, paused, just moved) since the
    /// pointer went down.
    waveform_moved: bool,
    pub volume: f32,
    pub trim: f32,
    /// Knob positions, 0.5 = flat.
    pub eq: [f32; 3],
    /// −1.0 … 1.0, 0 = off.
    pub filter: f32,
    pub side: CrossfaderSide,
    pub headphone_cue: bool,
    /// Hot cues play only while held, then return and pause.
    pub hot_cue_gate: bool,
    /// Beats moved by the ◀ / ▶ beat jump.
    pub jump_size: f64,
    /// Multiplier for the beat-jump pads (1 = 1, 2, 4 and 8 beats).
    pub jump_range: f64,
    /// The hot cue currently held in gate mode.
    gate_held: Option<usize>,
    /// The section label held down with the mouse, and the start it returns
    /// to on release when it plays gated.
    section_held: Option<(usize, Option<f64>)>,
    pub slip: bool,
    /// Queue mode: SHIFT + a hot cue queues it instead of deleting it.
    pub queue_mode: bool,
    /// Hot cue pad held while slip mode is on: playback returns on release.
    slip_pad: Option<usize>,
    /// Key shift in semitones.
    pub key_shift: i32,
    /// The key shift was set by key sync.
    pub key_synced: bool,
    pub pad_mode: PadMode,
    /// Live stems of the loaded track.
    pub stems: Stems,
    /// Which stem parts play: vocals, instruments, bass, drums.
    pub stem_on: [bool; PARTS],
    /// Part Isolator: the EQ knobs set the vocal, instrument (with bass) and
    /// drum levels; 0.5 is the full level, as for the EQ.
    pub part_isolator: bool,
    pub isolator: [f32; 3],
    /// The loaded track's cues or beat grid changed and should be saved.
    pub edited: bool,
    /// The beat grid itself changed (saved as one tempo marker).
    pub grid_edited: bool,
    /// The sections were changed by hand (to save).
    pub sections_changed: bool,
    /// Sections and hot cues queued to play next, in order: each starts
    /// when the section playing ends.
    pub section_queue: Vec<Queued>,
    /// The jump asked of the engine for the queue (from, to), and how many
    /// queued jumps it had made when last looked at.
    sent_jump: Option<(f64, f64)>,
    jumps_seen: u64,
    /// The beat-grid edit controls are open.
    pub grid_edit: bool,
    /// The memory list shows in the pads' place.
    pub memory_list: bool,
    pub prefs: DeckPrefs,
    /// Jog steps the controller sends per turn of a wheel.
    pub jog_steps_per_turn: f64,
    /// Instant Doubles: once loaded, pick up where this other deck plays.
    pub double_of: Option<usize>,
    /// The on-screen SHIFT button is latched.
    pub screen_shift: bool,
    /// Pad FX pads show effects A–H (0) or I–P (1).
    pub pad_fx_page: u8,
    /// The Pad FX pads' settings are open in place of the pads (the cog).
    pub pad_fx_settings: bool,
    /// Beat-loop pad lengths are `BEAT_LOOPS` times this.
    pub loop_scale: f64,
    /// Keyboard mode: the hot cue the pads play, once picked.
    pub keyboard_cue: Option<usize>,
    /// Keyboard pads: semitones of pad 1 (pages of eight).
    pub keyboard_base: i32,
    /// Key Shift pads: semitones of pad 1 (pages of eight).
    pub key_shift_base: i32,
    taps: Vec<Instant>,
}

impl Deck {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            track: None,
            audio: None,
            loading: None,
            rewaving: None,
            analysing: None,
            grid_moved: None,
            before_grid_edits: None,
            following_grid: false,
            ask_sections: None,
            sections_found: false,
            analysed: false,
            error: None,
            notice: None,
            cue_point: 0.0,
            previewing: false,
            tempo_fader: 0.0,
            tempo_range: TempoRange::TEN,
            sync_ratio: None,
            is_master: false,
            sync: false,
            quantize: true,
            vinyl: true,
            key_lock: false,
            loop_in: None,
            beat_loop: None,
            loop_region: None,
            loop_active: false,
            loop_adjust: None,
            in_loop: false,
            active_loop_off: false,
            jog_touched: false,
            wheel_scratch: false,
            wheel_grip: WheelGrip::default(),
            nudge_until: None,
            nudge_steps: Default::default(),
            nudge_velocity: 0.0,
            nudge_sent: 0.0,
            last_poll: Instant::now(),
            phase_offset: 0.0,
            rephase: false,
            snap_at: None,
            grabbed: false,
            waveform_moved: false,
            volume: 1.0,
            trim: 0.5,
            eq: [0.5; 3],
            filter: 0.0,
            side: if index % 2 == 0 { CrossfaderSide::A } else { CrossfaderSide::B },
            headphone_cue: false,
            hot_cue_gate: true,
            jump_size: 4.0,
            jump_range: 1.0,
            gate_held: None,
            section_held: None,
            queue_mode: false,
            slip: false,
            slip_pad: None,
            key_shift: 0,
            key_synced: false,
            pad_mode: PadMode::HotCue,
            stems: Stems::None,
            stem_on: [true; PARTS],
            part_isolator: false,
            isolator: [0.5; 3],
            edited: false,
            grid_edited: false,
            sections_changed: false,
            section_queue: Vec::new(),
            sent_jump: None,
            jumps_seen: 0,
            grid_edit: false,
            memory_list: false,
            prefs: DeckPrefs::default(),
            jog_steps_per_turn: 720.0,
            double_of: None,
            screen_shift: false,
            pad_fx_page: 0,
            pad_fx_settings: false,
            loop_scale: 1.0,
            keyboard_cue: None,
            keyboard_base: 0,
            key_shift_base: 0,
            taps: Vec::new(),
        }
    }

    pub fn loading_title(&self) -> Option<&str> {
        self.loading.as_ref().map(|(title, _)| title.as_str())
    }

    /// A track is loading, or its waveform still being worked out.
    pub fn is_settling(&self) -> bool {
        self.loading.is_some() || self.rewaving.is_some()
    }

    pub fn tempo_ratio(&self) -> f64 {
        self.sync_ratio.unwrap_or(1.0 + f64::from(self.tempo_fader) * self.tempo_range.fraction())
    }

    pub fn current_bpm(&self) -> Option<f64> {
        self.track.as_ref().map(|t| t.bpm * self.tempo_ratio())
    }

    /// EQ knobs as display gains for the waveform: 1.0 flat, 0.0 killed.
    pub fn eq_gains(&self) -> [f32; 3] {
        self.eq.map(|knob| {
            let db = eq_db(knob, self.prefs.isolator);
            if db <= rofloxbox_audio::EQ_MIN_DB { 0.0 } else { 10f32.powf(db / 20.0).min(1.6) }
        })
    }

    pub fn is_scratching(&self) -> bool {
        (self.jog_touched && self.vinyl) || self.wheel_grip.holds()
    }

    /// Beat grid and key detection is running for the loaded track.
    pub fn is_analysing(&self) -> bool {
        self.analysing.is_some()
    }

    /// Takes the track off the deck. Settings like tempo range or SYNC stay.
    pub fn eject(&mut self, engine: &mut Engine) {
        engine.send(Command::Unload { deck: self.index });
        self.track = None;
        self.audio = None;
        self.stems = Stems::None;
        self.loading = None;
        self.rewaving = None;
        (self.analysing, self.analysed) = (None, false);
        (self.grid_moved, self.sections_found) = (None, false);
        (self.following_grid, self.ask_sections) = (false, None);
        self.before_grid_edits = None;
        self.error = None;
        self.edited = false;
        self.grid_edited = false;
        self.double_of = None;
        self.cue_point = 0.0;
        (self.loop_in, self.loop_region, self.loop_active) = (None, None, false);
        (self.gate_held, self.slip_pad, self.section_held) = (None, None, None);
    }

    /// Starts decoding a track and reading its analysis in the background.
    pub fn start_load(&mut self, track: &LibraryTrack, library: &UsbLibrary, ctx: &egui::Context) {
        let request = LoadRequest {
            id: track.track.id,
            from_collection: false,
            usb_root: Some(library.root.clone()),
            title: track.track.title.clone(),
            artist: track.artist.clone().unwrap_or_default(),
            key: track.key.clone(),
            bpm: track.track.bpm(),
            audio_path: library.resolve(&track.track.file_path),
            analysis_path: (!track.track.analyze_path.is_empty())
                .then(|| library.resolve(&track.track.analyze_path)),
            known: None,
            auto_cue_db: self.prefs.auto_cue_db,
            waveform_detail: self.prefs.waveform_detail,
            analysis: self.prefs.analysis,
            file_sections: self.prefs.file_sections,
        };
        self.start_request(request.title.clone(), || request.load(), ctx);
    }

    /// Loads a track of RofLoxBox's collection.
    pub fn start_load_file(&mut self, track: &rofloxbox_library::Track, ctx: &egui::Context) {
        let request = LoadRequest {
            id: track.id,
            from_collection: true,
            usb_root: None,
            title: track.title.clone(),
            artist: track.artist.clone(),
            key: track.key.clone(),
            // Imported tracks can have tempo markers without a BPM of their own.
            bpm: track.bpm.or_else(|| track.tempo.first().map(|m| m.bpm)).unwrap_or(0.0),
            audio_path: track.path.clone(),
            analysis_path: track.analysis.clone(),
            known: Some(Known::from_track(track)),
            auto_cue_db: self.prefs.auto_cue_db,
            waveform_detail: self.prefs.waveform_detail,
            analysis: self.prefs.analysis,
            file_sections: self.prefs.file_sections,
        };
        self.start_request(request.title.clone(), || request.load(), ctx);
    }

    /// Loads an audio file that is in no library (from the explorer); `id`
    /// tells it apart on the decks.
    pub fn start_load_path(
        &mut self,
        id: u32,
        file: &rofloxbox_library::ScannedFile,
        ctx: &egui::Context,
    ) {
        let title = if file.title.is_empty() {
            file.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            file.title.clone()
        };
        let request = LoadRequest {
            id,
            from_collection: false,
            usb_root: None,
            title,
            artist: file.artist.clone(),
            key: file.key.clone(),
            bpm: file.bpm.unwrap_or(0.0),
            audio_path: file.path.clone(),
            analysis_path: None,
            known: None,
            auto_cue_db: self.prefs.auto_cue_db,
            waveform_detail: self.prefs.waveform_detail,
            analysis: self.prefs.analysis,
            file_sections: self.prefs.file_sections,
        };
        self.start_request(request.title.clone(), || request.load(), ctx);
    }

    /// Loads example track `n` (of the setup page), made rather than read.
    pub fn start_load_example(&mut self, n: usize, ctx: &egui::Context) {
        let (analysis, detail) = (self.prefs.analysis, self.prefs.waveform_detail);
        let load = move || {
            let (track, audio) = crate::example_track::make(n);
            let title = track.title.clone();
            let waveform = WaveformRequest { title, ext: None, analysis_path: None, analysis, detail };
            Ok((track, Arc::new(audio), waveform))
        };
        self.start_request(String::new(), load, ctx);
    }

    /// An example track is loaded (they have no file), or being made.
    pub fn has_example(&self) -> bool {
        match &self.track {
            Some(track) => track.path.as_os_str().is_empty(),
            None => self.loading_title() == Some(""),
        }
    }

    fn start_request(
        &mut self,
        title: String,
        load: impl FnOnce() -> Result<(LoadedTrack, Arc<TrackAudio>, WaveformRequest)> + Send + 'static,
        ctx: &egui::Context,
    ) {
        let (tx, rx) = channel();
        self.loading = Some((title, rx));
        (self.analysing, self.analysed) = (None, false);
        (self.grid_moved, self.sections_found) = (None, false);
        (self.following_grid, self.ask_sections) = (false, None);
        self.before_grid_edits = None;
        self.error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Ready to play first, the waveform when it is done.
            let (result, waveform) = match load() {
                Ok((track, audio, waveform)) => {
                    let (waveform_tx, waveform_rx) = channel();
                    let work = (audio.clone(), waveform, waveform_tx);
                    (Ok((track, audio, waveform_rx)), Some(work))
                }
                Err(err) => (Err(err), None),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
            if let Some((audio, waveform, waveform_tx)) = waveform {
                let _ = waveform_tx.send(waveform.build(&audio));
                ctx.request_repaint();
            }
        });
    }

    /// Hands a finished load to the engine and runs time-based behavior.
    /// Call every frame.
    /// Works the loaded track's waveform out again when the detail its
    /// drawing wants is not the one it has (the drawing changed), so the
    /// change shows at once; playback goes on.
    fn follow_waveform_detail(&mut self) {
        if let Some((path, rx)) = &self.rewaving {
            match rx.try_recv() {
                Ok(waveform) => {
                    if let Some(track) = self.track.as_mut().filter(|t| t.path == *path) {
                        track.waveform = waveform;
                    }
                    self.rewaving = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rewaving = None,
            }
        }
        let wanted = self.prefs.waveform_detail;
        let (Some(track), Some(audio)) = (self.track.as_ref(), self.audio.clone()) else { return };
        if detail_of(&track.waveform) == wanted || self.loading.is_some() {
            return;
        }
        let (path, analysis_path, analysis) =
            (track.path.clone(), track.analysis_path.clone(), self.prefs.analysis);
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("waveform".into()).spawn(move || {
            let open = |extension: &str| {
                analysis_path.as_ref().and_then(|p| AnlzFile::open(p.with_extension(extension)).ok())
            };
            let _ = tx.send(build_waveform(&audio, open("EXT").as_ref(), open("2EX").as_ref(), analysis, wanted));
        });
        if spawned.is_ok() {
            self.rewaving = Some((path, rx));
        }
    }

    /// Works out the loaded track's sections in the background (it got a
    /// grid after loading), unless it has some or they were set by hand.
    pub fn analyse_sections(&mut self) {
        let (Some(track), Some(audio)) = (&self.track, &self.audio) else { return };
        if !track.sections.is_empty() || track.sections_edited || track.beats.is_empty() {
            return;
        }
        let (audio, beats) = (audio.clone(), track.beats.clone());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let sections = crate::sections::analyse(&audio, &beats);
            let sections = Some(FoundSections { sections, grid: grid_ends(&beats) });
            let _ = tx.send(Detected { grid: None, key: None, sections });
        });
        self.analysing = Some(rx);
    }

    /// After grid edits: once they rest for a moment, the sections are
    /// worked out on the new grid. The old ones show until then.
    fn follow_grid(&mut self) {
        /// Grids are mostly moved in several small steps.
        const REST: Duration = Duration::from_millis(800);
        if self.analysing.is_some() || self.grid_moved.is_none_or(|at| at.elapsed() < REST) {
            return;
        }
        (self.grid_moved, self.before_grid_edits) = (None, None);
        self.following_grid = true;
        let (Some(track), Some(audio)) = (&self.track, &self.audio) else { return };
        let (audio, beats) = (audio.clone(), track.beats.clone());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let sections = crate::sections::analyse(&audio, &beats);
            let sections = Some(FoundSections { sections, grid: grid_ends(&beats) });
            let _ = tx.send(Detected { grid: None, key: None, sections });
        });
        self.analysing = Some(rx);
    }

    /// Whether the sections are still to be worked out on an edited grid.
    pub fn sections_due(&self) -> bool {
        self.grid_moved.is_some() || self.analysing.is_some() || self.sections_found
    }

    /// Takes in sections worked out in the background, unless the grid was
    /// edited meanwhile. Ones set by hand stay on show.
    fn take_sections(&mut self, found: FoundSections) {
        let Some(track) = self.track.as_mut() else { return };
        let (sections, ticks) = found.sections;
        if found.grid != grid_ends(&track.beats) || sections.is_empty() {
            return;
        }
        let after_edit = std::mem::take(&mut self.following_grid);
        self.ask_sections = if !track.sections_edited || track.sections == sections {
            None
        } else if track.sections_off_grid() {
            Some(AskSections::OffGrid)
        } else {
            after_edit.then_some(AskSections::GridChanged)
        };
        if !track.sections_edited && track.sections != sections {
            track.sections = sections.clone();
            // Queued by place in the list, which may have changed.
            self.section_queue.clear();
        }
        track.analysed_sections = sections;
        track.phrase_ticks = ticks;
        self.sections_found = true;
    }

    /// Works the sections out again, after the analysis changed or the
    /// grid was replaced; sections set by hand stay as they are.
    pub fn reanalyse_sections(&mut self) {
        let Some(track) = &mut self.track else { return };
        if track.sections_edited {
            return;
        }
        track.sections.clear();
        track.analysed_sections.clear();
        track.phrase_ticks.clear();
        self.sections_changed = true;
        self.section_queue.clear();
        self.analyse_sections();
    }

    /// Queues a section or hot cue to play when the section playing ends
    /// (after those queued before it); queued again, it plays again.
    pub fn queue(&mut self, item: Queued, engine: &Engine) {
        if self.section_queue.is_empty() {
            self.jumps_seen = engine.jumps_made(self.index);
        }
        self.section_queue.push(item);
    }

    /// Takes the last queued play of `item` off the queue.
    pub fn unqueue(&mut self, item: Queued) {
        if let Some(at) = self.section_queue.iter().rposition(|&q| q == item) {
            self.section_queue.remove(at);
        }
    }

    /// How many times `item` is queued.
    pub fn times_queued(&self, item: Queued) -> usize {
        self.section_queue.iter().filter(|&&q| q == item).count()
    }

    /// Where a queued section or hot cue starts (`None`: gone).
    fn queued_start(&self, item: Queued) -> Option<f64> {
        let track = self.track.as_ref()?;
        match item {
            Queued::Section(i) => track.sections.get(i).map(|s| s.start),
            Queued::HotCue(slot) => track.hot_cues.get(slot).copied().flatten().map(|c| c.seconds),
        }
    }

    /// Forgets the sections queued.
    pub fn clear_section_queue(&mut self) {
        self.section_queue.clear();
    }

    /// Keeps the engine's queued jump in step with the queue: from the end
    /// of the section playing to the start of the next one queued. A jump
    /// made takes that one off the queue.
    fn follow_section_queue(&mut self, engine: &mut Engine) {
        let made = engine.jumps_made(self.index);
        if made != self.jumps_seen {
            self.jumps_seen = made;
            if self.sent_jump.take().is_some() && !self.section_queue.is_empty() {
                self.section_queue.remove(0);
            }
        }
        // A hot cue deleted since it was queued: off the queue.
        while let Some(&first) = self.section_queue.first()
            && self.queued_start(first).is_none()
        {
            self.section_queue.remove(0);
        }
        let position = engine.position_secs(self.index);
        let next = self.section_queue.first().and_then(|&q| self.queued_start(q));
        let wanted = self.track.as_ref().and_then(|track| {
            crate::sections::queued_jump(&track.sections, next?, position)
        });
        if wanted != self.sent_jump {
            let deck = self.index;
            engine.send(match wanted {
                Some((at, to)) => Command::JumpAt { deck, at, to },
                None => Command::ClearJump { deck },
            });
            self.sent_jump = wanted;
        }
    }

    pub fn poll(&mut self, engine: &mut Engine) {
        self.follow_section_queue(engine);
        self.follow_waveform_detail();
        if let Some((_, rx)) = &self.loading
            && let Ok(result) = rx.try_recv()
        {
            self.loading = None;
            match result {
                Ok((track, audio, waveform)) => {
                    self.rewaving = Some((track.path.clone(), waveform));
                    // Loaded onto a playing deck (Eject/Load Lock off): the
                    // new track plays on, from its cue point.
                    let was_playing = engine.is_playing(self.index);
                    self.audio = Some(audio.clone());
                    engine.send(Command::Load { deck: self.index, audio });
                    // New track, new stems; the Part Isolator's levels stay.
                    (self.stems, self.stem_on) = (Stems::None, [true; PARTS]);
                    self.apply_stems(engine);
                    // Auto Cue, else the earliest memory or hot cue, else the start.
                    let earliest_cue = track
                        .memory_cues
                        .iter()
                        .copied()
                        .chain(track.hot_cues.iter().flatten().map(|c| c.seconds))
                        .min_by(f64::total_cmp);
                    self.cue_point = track
                        .first_sound
                        .or(earliest_cue.filter(|_| self.prefs.start_at_first_cue))
                        .unwrap_or(0.0);
                    engine.send(Command::Seek { deck: self.index, seconds: self.cue_point });
                    (self.loop_in, self.loop_region, self.loop_active) = (None, None, false);
                    // Nothing of the last track's loop carries over.
                    (self.in_loop, self.loop_adjust, self.active_loop_off) = (false, None, false);
                    if let Some((start, end)) = track.active_loop {
                        self.loop_in = Some(start);
                        self.loop_region = Some((start, end));
                        self.loop_active = true;
                        engine.send(Command::SetLoop { deck: self.index, start, end });
                    }
                    self.analysing = self.audio.as_ref().and_then(|audio| {
                        detect_missing(&track, audio.clone(), self.prefs.analyze_on_load)
                    });
                    self.ask_sections = track.sections_off_grid().then_some(AskSections::OffGrid);
                    self.track = Some(track);
                    // The engine forgot its queued jump with the old track.
                    (self.section_queue, self.sent_jump) = (Vec::new(), None);
                    (self.edited, self.grid_edited) = (false, false);
                    self.apply_mixer(engine);
                    self.phase_offset = 0.0;
                    self.apply_tempo(engine);
                    if was_playing {
                        engine.send(Command::SetPlaying { deck: self.index, playing: true });
                    }
                }
                Err(err) => self.error = Some(crate::lang::why(&err)),
            }
        }
        if let Some(rx) = &self.analysing
            && let Ok(found) = rx.try_recv()
        {
            self.analysing = None;
            if let Some(track) = self.track.as_mut() {
                // Only what is still missing: a grid edited meanwhile stays.
                if let Some(grid) = found.grid.filter(|_| track.beats.is_empty()) {
                    track.set_straight_grid(
                        grid.first_beat,
                        u16::from(grid.first_number),
                        grid.bpm,
                    );
                    self.analysed = true;
                }
                if let Some(key) = found.key.filter(|_| track.key.is_none()) {
                    track.key = Some(key.camelot());
                    self.analysed = true;
                }
            }
            if let Some(sections) = found.sections {
                self.take_sections(sections);
            }
        }
        self.follow_grid();
        self.follow_loop(engine);
        if self.wheel_grip.stopped(Instant::now()) {
            self.wheel_let_go(engine);
        }
        // Pitch bend follows how fast the jog spins, smoothed over frames.
        let now = Instant::now();
        let dt = now.duration_since(self.last_poll).as_secs_f64().clamp(1e-3, 0.1);
        self.last_poll = now;
        if self.nudge_until.is_some() {
            // Spin speed over the last moments: steady while spinning, zero
            // shortly after the wheel stops.
            while self.nudge_steps.front().is_some_and(|(t, _)| now.duration_since(*t) > JOG_WINDOW)
            {
                self.nudge_steps.pop_front();
            }
            let speed =
                self.nudge_steps.iter().map(|(_, s)| s).sum::<f64>() / JOG_WINDOW.as_secs_f64();
            let spinning = !self.nudge_steps.is_empty();
            let target = if spinning { speed } else { 0.0 };
            // Quick to follow the hand, quicker still to stop with it.
            let settle = if spinning { 0.025 } else { 0.012 };
            self.nudge_velocity += (target - self.nudge_velocity) * (dt / settle).min(1.0);
            let bend = (self.nudge_velocity / self.jog_steps_per_turn
                * BEND_PER_TURN_PER_SECOND
                * self.prefs.bend_sensitivity)
                .clamp(-0.6, 0.6);
            if !spinning && bend.abs() < 0.002 {
                (self.nudge_until, self.nudge_velocity, self.nudge_sent) = (None, 0.0, 0.0);
                self.rephase = true;
                engine.send(Command::SetNudge { deck: self.index, amount: 0.0 });
            } else if (bend - self.nudge_sent).abs() > 0.0005 {
                self.nudge_sent = bend;
                engine.send(Command::SetNudge { deck: self.index, amount: bend });
            }
        }
    }

    /// Where a cue or loop set at `seconds` goes: onto the beat with
    /// quantize, and never before the track's start (the playhead can be
    /// in the lead-in before it).
    fn quantized(&self, seconds: f64) -> f64 {
        let seconds = match (&self.track, self.quantize) {
            (Some(track), true) => track.nearest_beat_time(seconds),
            _ => seconds,
        };
        seconds.max(0.0)
    }

    pub fn toggle_play(&mut self, engine: &mut Engine) {
        if self.track.is_none() {
            return;
        }
        // PLAY while CUE or a gated hot cue is held: keep playing after the
        // release, like a CDJ.
        let section_gated =
            self.section_held.as_mut().and_then(|(_, gate)| gate.take()).is_some();
        let held = std::mem::take(&mut self.previewing)
            | self.gate_held.take().is_some()
            | section_gated;
        let playing = held || !engine.is_playing(self.index);
        engine.send(Command::SetPlaying { deck: self.index, playing });
    }

    pub fn cue_pressed(&mut self, engine: &mut Engine) {
        if self.track.is_none() {
            return;
        }
        let position = engine.position_secs(self.index);
        if engine.is_playing(self.index) {
            engine.send(Command::SetPlaying { deck: self.index, playing: false });
            engine.send(Command::Seek { deck: self.index, seconds: self.cue_point });
        } else if (position - self.cue_point).abs() > AT_CUE {
            self.cue_point = self.quantized(position);
            engine.send(Command::Seek { deck: self.index, seconds: self.cue_point });
        } else {
            self.previewing = true;
            engine.send(Command::SetPlaying { deck: self.index, playing: true });
        }
    }

    pub fn cue_released(&mut self, engine: &mut Engine) {
        if std::mem::take(&mut self.previewing) {
            engine.send(Command::SetPlaying { deck: self.index, playing: false });
            engine.send(Command::Seek { deck: self.index, seconds: self.cue_point });
        }
    }

    pub fn jump_to_start(&mut self, engine: &mut Engine) {
        engine.send(Command::Seek { deck: self.index, seconds: 0.0 });
    }

    /// A hot cue pad was pressed: in gate mode (or with `force_gate`) the
    /// cue plays until the pad is released; otherwise it jumps and plays.
    pub fn hot_cue_pressed(&mut self, slot: usize, force_gate: bool, engine: &mut Engine) {
        let is_set = self.track.as_ref().is_some_and(|t| t.hot_cues[slot].is_some());
        if is_set && self.slip && engine.is_playing(self.index) {
            // Slip: the cue plays while held, then the track carries on
            // where it would have been.
            self.slip_pad = Some(slot);
            engine.send(Command::SlipHold { deck: self.index, held: true });
        } else if is_set
            && (force_gate
                || (self.hot_cue_gate
                    && (!engine.is_playing(self.index) || self.prefs.gate_while_playing)))
        {
            // Gate: plays while held, then back to the cue and paused. Like
            // rekordbox, a playing deck just jumps (unless set otherwise).
            self.gate_held = Some(slot);
        }
        self.hot_cue(slot, engine);
    }

    /// A hot cue pad was released: ends a gated or slipping hot cue.
    pub fn hot_cue_released(&mut self, slot: usize, engine: &mut Engine) {
        if self.slip_pad == Some(slot) {
            self.slip_pad = None;
            engine.send(Command::SlipHold { deck: self.index, held: false });
            return;
        }
        if self.gate_held != Some(slot) {
            return;
        }
        self.gate_held = None;
        if let Some(cue) = self.track.as_ref().and_then(|t| t.hot_cues[slot]) {
            engine.send(Command::SetPlaying { deck: self.index, playing: false });
            engine.send(Command::Seek { deck: self.index, seconds: cue.seconds });
        }
    }

    // Memory cues

    /// Memory cues and loops by start time (the memory list).
    pub fn memory_points(&self) -> Vec<(f64, Option<f64>)> {
        let Some(track) = &self.track else { return Vec::new() };
        let mut points: Vec<(f64, Option<f64>)> = track
            .memory_cues
            .iter()
            .map(|&t| (t, None))
            .chain(track.memory_loops.iter().map(|&(s, e)| (s, Some(e))))
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        points
    }

    /// Calls the previous (`forward = false`) or next memory cue or loop
    /// relative to the cue point (paused) or the position (playing). During
    /// loop playback it halves / doubles the loop instead when the
    /// preference asks for Pioneer's way.
    pub fn memory_call(&mut self, forward: bool, engine: &mut Engine) {
        if self.loop_active && self.prefs.call_resizes_loop {
            self.resize_loop(if forward { 2.0 } else { 0.5 }, engine);
            return;
        }
        if self.prefs.memory_call_lock && engine.is_playing(self.index) {
            return;
        }
        let reference = if engine.is_playing(self.index) {
            engine.position_secs(self.index)
        } else {
            self.cue_point
        };
        let points = self.memory_points();
        let target = if forward {
            points.into_iter().find(|p| p.0 > reference + AT_CUE)
        } else {
            points.into_iter().rev().find(|p| p.0 < reference - AT_CUE)
        };
        let Some((start, end)) = target else { return };
        self.cue_point = start;
        engine.send(Command::Seek { deck: self.index, seconds: start });
        match end {
            Some(end) => {
                self.loop_in = Some(start);
                self.set_loop(start, end, engine);
            }
            // A plain memory cue leaves any active loop.
            // Not the active loop armed ahead: it still catches when
            // playback gets there.
            None if self.loop_active && !self.on_active_loop() => {
                self.loop_active = false;
                engine.send(Command::ClearLoop { deck: self.index });
            }
            None => {}
        }
    }

    /// Stores the active loop, or the cue point (paused) or position
    /// (playing); not past the memory points limit (Settings → Deck).
    pub fn memory_set(&mut self, engine: &mut Engine) {
        let playing = engine.is_playing(self.index);
        let position = self.quantized(engine.position_secs(self.index));
        let (region, active, cue_point) = (self.loop_region, self.loop_active, self.cue_point);
        let beats = region.and_then(|r| self.beats_of_loop(r));
        let limit = self.prefs.memory_points_limit as usize;
        let Some(track) = self.track.as_mut() else { return };
        if limit > 0 && track.memory_cues.len() + track.memory_loops.len() >= limit {
            self.notice = Some(fill(tr("Deck {}: this track has {} memory cues and loops, the most allowed \
                 (Settings → Deck → Memory points)"), &[&(self.index + 1), &limit]));
            return;
        }
        match region.filter(|_| active) {
            Some(range) => {
                if !track.memory_loops.iter().any(|l| (l.0 - range.0).abs() < AT_CUE) {
                    track.memory_loops.push(range);
                    if let Some(beats) = beats {
                        track.loop_beats.push((range, beats));
                    }
                    self.edited = true;
                }
            }
            None => {
                let t = if playing { position } else { cue_point };
                if !track.memory_cues.iter().any(|m| (m - t).abs() < AT_CUE) {
                    track.memory_cues.push(t);
                    self.edited = true;
                    track.memory_cues.sort_by(f64::total_cmp);
                }
            }
        }
    }

    /// Calls one memory cue or loop from the list (the memory call lock
    /// keeps it from a playing deck).
    pub fn memory_go(&mut self, start: f64, end: Option<f64>, engine: &mut Engine) {
        if self.prefs.memory_call_lock && engine.is_playing(self.index) {
            return;
        }
        self.cue_point = start;
        engine.send(Command::Seek { deck: self.index, seconds: start });
        match end {
            Some(end) => {
                self.loop_in = Some(start);
                self.set_loop(start, end, engine);
            }
            // Not the active loop armed ahead: it still catches when
            // playback gets there.
            None if self.loop_active && !self.on_active_loop() => {
                self.loop_active = false;
                engine.send(Command::ClearLoop { deck: self.index });
            }
            None => {}
        }
    }

    /// Makes the memory loop `range` the track's active loop, or not (one
    /// per track, as in rekordbox: it loops by itself when playback gets
    /// there, from the next load on).
    pub fn set_active_loop(&mut self, range: (f64, f64), active: bool) {
        let Some(track) = self.track.as_mut() else { return };
        if track.is_active_loop(range) == active {
            return;
        }
        track.active_loop = if active {
            Some(range)
        } else {
            None
        };
        self.active_loop_off = false;
        self.edited = true;
    }

    /// The loop set is the track's active loop (armed, or looping).
    fn on_active_loop(&self) -> bool {
        self.loop_active && self.region_is_active_loop()
    }

    fn region_is_active_loop(&self) -> bool {
        self.loop_region
            .zip(self.track.as_ref())
            .is_some_and(|(range, track)| track.is_active_loop(range))
    }

    /// Deletes one memory cue (`end` `None`) or loop from the list.
    pub fn memory_remove(&mut self, start: f64, end: Option<f64>) {
        let Some(track) = self.track.as_mut() else { return };
        match end {
            Some(end) => {
                track.memory_loops.retain(|l| (l.0 - start).abs() >= 0.001 || (l.1 - end).abs() >= 0.001);
                if track.is_active_loop((start, end)) {
                    track.active_loop = None;
                }
            }
            None => track.memory_cues.retain(|m| (m - start).abs() >= 0.001),
        }
        track.tidy_memory_colors();
        self.edited = true;
    }

    /// Deletes the memory cue or loop at the cue point.
    pub fn memory_delete(&mut self) {
        let t = self.cue_point;
        if let Some(track) = self.track.as_mut() {
            track.memory_cues.retain(|m| (m - t).abs() >= AT_CUE);
            self.edited = true;
            track.memory_loops.retain(|l| (l.0 - t).abs() >= AT_CUE);
            if track.active_loop.is_some_and(|l| (l.0 - t).abs() < AT_CUE) {
                track.active_loop = None;
            }
            track.tidy_memory_colors();
        }
    }

    /// Jumps to a hot cue and plays, or stores one at the current position.
    pub fn hot_cue(&mut self, slot: usize, engine: &mut Engine) {
        let position = self.quantized(engine.position_secs(self.index));
        let Some(track) = self.track.as_mut() else { return };
        match track.hot_cues[slot] {
            Some(cue) => {
                // A hot cue leaves an active loop, wherever the cue is; the
                // loop stays set for RELOOP.
                if self.loop_active {
                    self.loop_active = false;
                    engine.send(Command::ClearLoop { deck: self.index });
                }
                engine.send(Command::Seek { deck: self.index, seconds: cue.seconds });
                engine.send(Command::SetPlaying { deck: self.index, playing: true });
                // Played straight away: what was queued is dropped.
                self.section_queue.clear();
            }
            None => {
                track.hot_cues[slot] = Some(HotCue { seconds: position, color: HOT_CUE_DEFAULT });
                self.edited = true;
            }
        }
    }

    /// The section label held down with the mouse.
    pub fn section_held(&self) -> Option<usize> {
        self.section_held.map(|(index, _)| index)
    }

    /// Section `index` (starting at `start`) pressed: plays from there. In
    /// gate mode, as a gated hot cue: a paused deck plays while it is held,
    /// with the cue point there, and a playing deck just jumps (unless the
    /// preference gates playing decks too).
    pub fn section_pressed(&mut self, index: usize, start: f64, engine: &mut Engine) {
        let gated = self.hot_cue_gate
            && (!engine.is_playing(self.index) || self.prefs.gate_while_playing);
        if gated {
            self.cue_point = start;
        }
        self.section_held = Some((index, gated.then_some(start)));
        self.clear_section_queue();
        self.play_from(start, engine);
    }

    /// The held section label let go: a gated one goes back to its start
    /// and pauses.
    pub fn section_released(&mut self, engine: &mut Engine) {
        if let Some((_, Some(start))) = self.section_held.take() {
            engine.send(Command::SetPlaying { deck: self.index, playing: false });
            engine.send(Command::Seek { deck: self.index, seconds: start });
        }
    }

    /// Plays from `seconds` (a section's start, clicked): leaves an active
    /// loop, jumps there and plays, as a hot cue does.
    pub fn play_from(&mut self, seconds: f64, engine: &mut Engine) {
        if self.loop_active {
            self.loop_active = false;
            engine.send(Command::ClearLoop { deck: self.index });
        }
        engine.send(Command::Seek { deck: self.index, seconds });
        engine.send(Command::SetPlaying { deck: self.index, playing: true });
    }

    /// SHIFT + hot cue `slot`: queued in queue mode, deleted otherwise.
    pub fn shift_hot_cue(&mut self, slot: usize, engine: &Engine) {
        if self.queue_mode {
            if self.track.as_ref().and_then(|t| t.hot_cues.get(slot).copied().flatten()).is_some() {
                self.queue(Queued::HotCue(slot), engine);
            }
        } else {
            self.clear_hot_cue(slot);
        }
    }

    /// Moves hot cue `slot` to `seconds`.
    pub fn move_hot_cue(&mut self, slot: usize, seconds: f64) {
        let Some(track) = self.track.as_mut() else { return };
        if let Some(cue) = track.hot_cues.get_mut(slot).and_then(Option::as_mut)
            && (cue.seconds - seconds).abs() > 1e-6
        {
            cue.seconds = seconds;
            self.edited = true;
        }
    }

    /// Hot cue `slot`'s colour, if it is set.
    pub fn hot_cue_color(&self, slot: usize) -> Option<Color32> {
        self.track.as_ref()?.hot_cues.get(slot).copied().flatten().map(|c| c.color)
    }

    pub fn set_hot_cue_color(&mut self, slot: usize, color: Color32) {
        let Some(track) = self.track.as_mut() else { return };
        if let Some(cue) = track.hot_cues.get_mut(slot).and_then(Option::as_mut)
            && cue.color != color
        {
            cue.color = color;
            self.edited = true;
        }
    }

    /// The colour of the memory cue or loop at `start`; `None` when there is
    /// none there.
    pub fn memory_color(&self, start: f64) -> Option<Color32> {
        let track = self.track.as_ref().filter(|t| t.has_memory_at(start))?;
        Some(track.memory_color(start).unwrap_or(crate::waveform::MEMORY_CUE))
    }

    pub fn set_memory_color(&mut self, start: f64, color: Color32) {
        let Some(track) = self.track.as_mut().filter(|t| t.has_memory_at(start)) else { return };
        if track.memory_color(start) == Some(color) {
            return;
        }
        track.memory_colors.retain(|(s, _)| (s - start).abs() >= 0.001);
        track.memory_colors.push((start, color));
        self.edited = true;
    }

    /// Moves the memory cue at `from` to `to`; returns where it is now.
    pub fn move_memory_cue(&mut self, from: f64, to: f64) -> f64 {
        let Some(track) = self.track.as_mut() else { return from };
        let Some(i) = track.memory_cues.iter().position(|m| (m - from).abs() < 0.001) else {
            return from;
        };
        if (from - to).abs() < 1e-6 {
            return from;
        }
        let color = track.memory_color(from);
        track.memory_cues[i] = to;
        track.memory_cues.sort_by(f64::total_cmp);
        track.tidy_memory_colors();
        if let Some(color) = color.filter(|_| track.memory_color(to).is_none()) {
            track.memory_colors.push((to, color));
        }
        self.edited = true;
        to
    }

    pub fn clear_hot_cue(&mut self, slot: usize) {
        if let Some(track) = self.track.as_mut() {
            track.hot_cues[slot] = None;
            self.edited = true;
        }
    }

    pub fn seek(&mut self, seconds: f64, engine: &mut Engine) {
        engine.send(Command::Seek { deck: self.index, seconds });
    }

    /// Jumps by a number of beats along the beat grid, keeping the position
    /// within the beat. Like rekordbox, a loop playback is in moves along
    /// with the jump instead of being left behind; one ahead or behind (an
    /// active loop armed, waiting) stays where it is.
    pub fn beat_jump(&mut self, beats: f64, engine: &mut Engine) {
        let Some(track) = &self.track else { return };
        let position = engine.position_secs(self.index);
        const SLACK: f64 = 0.02;
        let active_loop = self
            .loop_region
            .filter(|_| self.loop_active)
            .filter(|(start, end)| (start - SLACK..=end + SLACK).contains(&position));
        let Some((target, moved_loop)) = plan_beat_jump(track, position, active_loop, beats) else {
            return;
        };
        if let Some((start, end)) = moved_loop {
            self.loop_in = Some(start);
            self.set_loop(start, end, engine);
        }
        engine.send(Command::Seek { deck: self.index, seconds: target });
    }

    /// A beat-jump pad: back/forward pairs scaled by the jump range.
    pub fn pad_beat_jump(&mut self, pad: usize, engine: &mut Engine) {
        self.beat_jump(BEAT_JUMPS[pad % BEAT_JUMPS.len()] * self.jump_range, engine);
    }

    /// Scales the beat-jump pads' amounts (×½, ×2, ×1/16, ×16).
    pub fn change_jump_range(&mut self, factor: f64) {
        self.jump_range = (self.jump_range * factor).clamp(1.0 / 32.0, 64.0);
    }

    /// Length in beats of beat-loop pad 0–7.
    pub fn pad_loop_beats(&self, pad: usize) -> f64 {
        BEAT_LOOPS[pad % BEAT_LOOPS.len()] * self.loop_scale
    }

    /// Halves (`0.5`) or doubles (`2.0`) the beat-loop pads' lengths.
    pub fn change_loop_scale(&mut self, factor: f64) {
        self.loop_scale = (self.loop_scale * factor).clamp(1.0 / 16.0, 16.0);
    }

    /// Halves or doubles the size of the ◀ / ▶ beat jump.
    pub fn change_jump_size(&mut self, factor: f64) {
        self.jump_size = (self.jump_size * factor).clamp(1.0 / 8.0, 64.0);
    }

    // Loops

    fn set_loop(&mut self, start: f64, end: f64, engine: &mut Engine) {
        if end <= start {
            return;
        }
        self.loop_region = Some((start, end));
        self.loop_active = true;
        self.in_loop = false;
        engine.send(Command::SetLoop { deck: self.index, start, end });
        // Playback past the new end (OUT a moment late, a loop halved)
        // goes round into it, as if it had played on inside.
        let position = engine.position_secs(self.index);
        if position >= end && position < end + (end - start) {
            let seconds = start + (position - end) % (end - start);
            engine.send(Command::Seek { deck: self.index, seconds });
        }
    }

    /// LOOP IN: the loop's start here; during a loop, Loop In Adjust (the
    /// jog moves the start; pressed again, it ends).
    pub fn loop_in(&mut self, engine: &mut Engine) {
        if self.toggle_loop_adjust(LoopEdge::In) {
            return;
        }
        if self.track.is_some() {
            self.loop_in = Some(self.quantized(engine.position_secs(self.index)));
        }
    }

    /// LOOP OUT: a loop from LOOP IN to here; during a loop, Loop Out
    /// Adjust.
    pub fn loop_out(&mut self, engine: &mut Engine) {
        if self.toggle_loop_adjust(LoopEdge::Out) {
            return;
        }
        let end = self.quantized(engine.position_secs(self.index));
        if let Some(start) = self.loop_in {
            self.set_loop(start, end, engine);
        }
    }

    /// During a loop, starts adjusting `edge` (or ends adjusting it);
    /// `false` without an active loop.
    fn toggle_loop_adjust(&mut self, edge: LoopEdge) -> bool {
        if !self.loop_active || self.loop_region.is_none() {
            return false;
        }
        self.loop_adjust = match self.loop_adjust {
            Some((current, _)) if current == edge => None,
            _ => Some((edge, Instant::now())),
        };
        true
    }

    /// The jog during Loop In / Out Adjust: moves that end of the loop.
    fn adjust_loop(&mut self, steps: i32, engine: &mut Engine) {
        let Some((edge, _)) = self.loop_adjust else { return };
        let Some((start, end)) = self.loop_region else { return };
        self.loop_adjust = Some((edge, Instant::now()));
        let moved = f64::from(steps) * LOOP_ADJUST_SECONDS_PER_TURN / self.jog_steps_per_turn;
        let length = self.audio.as_ref().map_or(f64::MAX, |a| a.duration_secs());
        let (start, end) = match edge {
            LoopEdge::In => ((start + moved).clamp(0.0, (end - SHORTEST_LOOP).max(0.0)), end),
            LoopEdge::Out => {
                let shortest = start + SHORTEST_LOOP;
                (start, (end + moved).clamp(shortest, length.max(shortest)))
            }
        };
        if edge == LoopEdge::In {
            self.loop_in = Some(start);
        }
        self.set_loop(start, end, engine);
        // Playback is kept inside the loop it's adjusting.
        self.in_loop = true;
        let position = engine.position_secs(self.index);
        if position >= end || position < start {
            engine.send(Command::Seek { deck: self.index, seconds: start });
        }
    }

    /// With no loop on (another one left, a memory cue called), the
    /// track's active loop is armed again while it's still ahead, unless
    /// it was exited.
    fn rearm_active_loop(&mut self, engine: &mut Engine) {
        if self.loop_active || self.active_loop_off {
            return;
        }
        let Some((start, end)) = self.track.as_ref().and_then(|t| t.active_loop) else { return };
        if engine.position_secs(self.index) >= end {
            return;
        }
        (self.loop_region, self.loop_active, self.in_loop) = (Some((start, end)), true, false);
        engine.send(Command::SetLoop { deck: self.index, start, end });
    }

    /// Ends a loop adjust left alone, or with the loop gone; leaves the loop
    /// when playback is put outside it (a jump: the jog goes round it, see
    /// the engine).
    fn follow_loop(&mut self, engine: &mut Engine) {
        if !self.loop_active
            || self.loop_adjust.is_some_and(|(_, at)| at.elapsed() > LOOP_ADJUST_TIMEOUT)
        {
            self.loop_adjust = None;
        }
        self.rearm_active_loop(engine);
        let Some((start, end)) = self.loop_region.filter(|_| self.loop_active) else {
            self.in_loop = false;
            return;
        };
        if self.loop_adjust.is_some() || self.jog_touched || self.wheel_grip.holds() || self.grabbed {
            return;
        }
        let position = engine.position_secs(self.index);
        const SLACK: f64 = 0.02;
        // The track's active loop stays armed when playback jumps out of
        // it: it loops again whenever playback gets there (until it's
        // exited), as on a CDJ.
        let armed = self.track.as_ref().is_some_and(|t| t.is_active_loop((start, end)));
        if (start..=end).contains(&position) {
            self.in_loop = true;
        } else if self.in_loop && (position < start - SLACK || position > end + SLACK) {
            self.in_loop = false;
            if !armed {
                self.loop_active = false;
                engine.send(Command::ClearLoop { deck: self.index });
            }
        }
    }

    /// Without a loop of its own, RELOOP and Active Loop use the memory loop
    /// playback is in, or else the next one ahead.
    fn adopt_memory_loop(&mut self, engine: &Engine) {
        if self.loop_region.is_some() {
            return;
        }
        let Some(track) = &self.track else { return };
        let position = engine.position_secs(self.index);
        let inside = track.memory_loops.iter().find(|(s, e)| (*s..*e).contains(&position));
        let ahead = track
            .memory_loops
            .iter()
            .filter(|(s, _)| *s > position)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        self.loop_region = inside.or(ahead).copied();
    }

    pub fn reloop_exit(&mut self, engine: &mut Engine) {
        self.loop_adjust = None;
        self.adopt_memory_loop(engine);
        // Exiting the active loop disarms it; going back into it arms it.
        if self.region_is_active_loop() {
            self.active_loop_off = self.loop_active;
        }
        if self.loop_active {
            self.loop_active = false;
            engine.send(Command::ClearLoop { deck: self.index });
        } else if let Some((start, end)) = self.loop_region {
            self.set_loop(start, end, engine);
            let position = engine.position_secs(self.index);
            if position > end || position < start {
                engine.send(Command::Seek { deck: self.index, seconds: start });
            }
        }
    }

    /// A loop of `beats` from the current beat; pressing the same size again exits.
    pub fn beat_loop(&mut self, beats: f64, engine: &mut Engine) {
        let Some(track) = &self.track else { return };
        let position = engine.position_secs(self.index);
        if self.loop_active
            && let Some((start, end)) = self.loop_region
        {
            let current = track.beat_at(end) - track.beat_at(start);
            if (current - beats).abs() < 1e-6 {
                self.loop_active = false;
                engine.send(Command::ClearLoop { deck: self.index });
                return;
            }
        }
        // Another size during a loop playing: the same start, a new length.
        let start = match self.loop_region {
            Some((start, end)) if self.loop_active && (start..=end).contains(&position) => start,
            _ => track.beat_loop_start(position, beats, self.quantize),
        };
        let end = track.time_of_beat(track.beat_at(start) + beats);
        self.loop_in = Some(start);
        self.set_loop(start, end, engine);
        self.beat_loop = rofloxbox_library::Cue::beats_fraction(beats).map(|b| ((start, end), b));
    }

    /// The length in beats of the loop at `range`, when it is a beat loop:
    /// the one made last, or a memory loop stored as one.
    fn beats_of_loop(&self, range: (f64, f64)) -> Option<(u16, u16)> {
        let same = |r: (f64, f64)| (r.0 - range.0).abs() < 0.001 && (r.1 - range.1).abs() < 0.001;
        self.beat_loop
            .filter(|(r, _)| same(*r))
            .map(|(_, beats)| beats)
            .or_else(|| self.track.as_ref()?.loop_beats_of(range))
    }

    /// Moves the loop back (`-1`) or forward (`1`) by its own length.
    pub fn move_loop(&mut self, direction: f64, engine: &mut Engine) {
        if let Some((start, end)) = self.loop_region {
            let shift = (end - start) * direction.signum();
            if start + shift >= 0.0 {
                self.loop_in = Some(start + shift);
                self.set_loop(start + shift, end + shift, engine);
                engine.send(Command::Shift { deck: self.index, seconds: shift });
            }
        }
    }

    /// Fast search through the track (jog with Shift on many controllers).
    pub fn jog_search(&mut self, steps: i32, engine: &mut Engine) {
        if self.loop_adjust.is_some() {
            return self.adjust_loop(steps, engine);
        }
        engine.send(Command::Shift {
            deck: self.index,
            seconds: f64::from(steps) * SEARCH_SECONDS_PER_STEP,
        });
    }

    /// The loop ½ / ×2 message a Pioneer controller sends from its CALL
    /// buttons during loop playback: CALL as the preference says.
    pub fn call_during_loop(&mut self, forward: bool, engine: &mut Engine) {
        if self.prefs.call_resizes_loop {
            self.resize_loop(if forward { 2.0 } else { 0.5 }, engine);
        } else {
            self.memory_call(forward, engine);
        }
    }

    pub fn resize_loop(&mut self, factor: f64, engine: &mut Engine) {
        if let Some((start, end)) = self.loop_region {
            let new_end = start + (end - start) * factor;
            if new_end - start > 0.01 {
                // A beat loop halved or doubled stays one.
                let beats = self.beats_of_loop((start, end)).and_then(|(n, d)| {
                    rofloxbox_library::Cue::beats_fraction(f64::from(n) / f64::from(d) * factor)
                });
                self.set_loop(start, new_end, engine);
                self.beat_loop = beats.map(|b| ((start, new_end), b));
            }
        }
    }

    // Jog wheel

    /// Jog side or (outside vinyl scratching) top: bends the tempo while
    /// playing, moves through the track while paused.
    pub fn jog(&mut self, steps: i32, engine: &mut Engine) {
        if self.loop_adjust.is_some() {
            return self.adjust_loop(steps, engine);
        }
        if engine.is_playing(self.index) {
            // Bends while spinning; poll() turns the speed into a bend.
            self.nudge_steps.push_back((Instant::now(), f64::from(steps)));
            self.nudge_until = Some(Instant::now() + NUDGE_HOLD);
        } else {
            engine.send(Command::JogMove {
                deck: self.index,
                seconds: f64::from(steps) * JOG_SECONDS_PER_TURN / self.jog_steps_per_turn,
            });
        }
    }

    /// Turns scratching with the whole wheel on or off.
    pub fn toggle_wheel_scratch(&mut self, engine: &mut Engine) {
        self.wheel_scratch = !self.wheel_scratch;
        if self.wheel_grip.release() {
            self.wheel_let_go(engine);
        }
    }

    /// The wheel's side turned: scratches while that is switched on for the
    /// whole wheel, else as [`Deck::jog`].
    pub fn jog_wheel(&mut self, steps: i32, engine: &mut Engine) {
        if !self.wheel_scratch || self.loop_adjust.is_some() || self.track.is_none() {
            return self.jog(steps, engine);
        }
        if self.wheel_grip.turned(Instant::now()) {
            engine.send(Command::Hold { deck: self.index, held: true });
        }
        engine.send(Command::JogMove {
            deck: self.index,
            seconds: f64::from(steps) * JOG_SECONDS_PER_TURN / self.jog_steps_per_turn
                * self.prefs.scratch_sensitivity,
        });
    }

    fn wheel_let_go(&mut self, engine: &mut Engine) {
        self.rephase = true;
        // Unless a hand is still on the record another way.
        if !self.is_scratching() && !self.grabbed {
            engine.send(Command::Hold { deck: self.index, held: false });
        }
    }

    /// Jog top movement.
    pub fn jog_scratch(&mut self, steps: i32, engine: &mut Engine) {
        if self.is_scratching() && self.loop_adjust.is_none() {
            engine.send(Command::JogMove {
                deck: self.index,
                seconds: f64::from(steps) * JOG_SECONDS_PER_TURN / self.jog_steps_per_turn
                    * self.prefs.scratch_sensitivity,
            });
        } else {
            self.jog(steps, engine);
        }
    }

    /// Touching the jog top in vinyl mode holds the record.
    /// The jog or nudge buttons are moving the deck right now.
    pub fn nudging(&self) -> bool {
        self.nudge_until.is_some()
            || self.jog_touched
            || self.wheel_grip.holds()
            || self.grabbed
    }

    /// Taking hold of a running waveform stops the deck, like a hand on the
    /// record; it plays on when let go. Paused decks just move.
    pub fn grab_waveform(&mut self, engine: &mut Engine) {
        if engine.is_playing(self.index) {
            self.grabbed = true;
            engine.send(Command::Hold { deck: self.index, held: true });
        }
    }

    /// The waveform dragged by this many seconds of music.
    pub fn drag_waveform(&mut self, seconds: f64, engine: &mut Engine) {
        let deck = self.index;
        self.waveform_moved = true;
        engine.send(if self.grabbed {
            Command::JogMove { deck, seconds }
        } else {
            Command::Shift { deck, seconds }
        });
    }

    /// Lets go of a dragged waveform: a grabbed deck plays on from exactly
    /// where it was dragged to. A synced deck then snaps onto the nearest
    /// beat (its offset goes, see [`Deck::snap_at`]), playing or paused,
    /// instead of keeping where it was let go, as a nudge does.
    pub fn release_waveform(&mut self, engine: &mut Engine) {
        let grabbed = std::mem::take(&mut self.grabbed);
        let moved = std::mem::take(&mut self.waveform_moved);
        if !grabbed && !moved {
            return;
        }
        if self.sync {
            (self.phase_offset, self.rephase) = (0.0, false);
            self.snap_at = Some(std::time::Instant::now() + SNAP_AFTER);
        } else if grabbed {
            self.rephase = true;
        }
        if grabbed {
            engine.send(Command::Settle { deck: self.index });
            engine.send(Command::Hold { deck: self.index, held: false });
        }
    }

    pub fn jog_touch(&mut self, touched: bool, engine: &mut Engine) {
        if self.jog_touched && !touched {
            self.rephase = true;
        }
        self.jog_touched = touched;
        // Adjusting a loop, the jog top moves the loop, not the record.
        if self.vinyl && (self.loop_adjust.is_none() || !touched) {
            engine.send(Command::Hold { deck: self.index, held: touched });
        }
    }

    // Tempo

    pub fn set_tempo_fader(&mut self, value: f32, engine: &mut Engine) {
        let moved = value.clamp(-1.0, 1.0) - self.tempo_fader;
        self.tempo_fader += moved;
        if self.sync && !self.is_master {
            // A follower's tempo comes from the master.
            return;
        }
        // A master still playing at the tempo sync gave it (it took over
        // from another deck) moves from there, so taking over never jumps.
        self.sync_ratio = moved_ratio(self.sync_ratio, moved, self.tempo_range);
        self.apply_tempo(engine);
    }

    /// Tempo back to ±0 (the master's too, with the synced decks following).
    pub fn reset_tempo(&mut self, engine: &mut Engine) {
        if self.is_master || !self.sync {
            self.sync_ratio = None;
        }
        self.set_tempo_fader(0.0, engine);
    }

    /// Whether the tempo fader does anything now (SYNC on a follower: no).
    pub fn tempo_fader_active(&self) -> bool {
        !self.sync || self.is_master
    }

    pub fn toggle_slip(&mut self, engine: &mut Engine) {
        self.slip = !self.slip;
        engine.send(Command::SetSlip { deck: self.index, on: self.slip });
    }

    // Key

    pub fn set_key_shift(&mut self, semitones: i32, engine: &mut Engine) {
        self.key_shift = semitones.clamp(-12, 12);
        self.key_synced = false;
        engine
            .send(Command::SetKeyShift { deck: self.index, semitones: f64::from(self.key_shift) });
    }

    /// Selects a pad mode; entering Keyboard mode picks its hot cue anew.
    pub fn set_pad_mode(&mut self, mode: PadMode) {
        if mode == PadMode::Keyboard {
            self.keyboard_cue = None;
        }
        self.pad_mode = mode;
        self.memory_list = false;
    }

    /// Key Shift pads set the key to ±0 … +7 semitones from the page.
    pub fn key_shift_pad(&mut self, pad: usize, engine: &mut Engine) {
        self.set_key_shift(self.key_shift_base + (pad % 8) as i32, engine);
    }

    /// Shift + pad 7 / 8 in Key Shift mode: the pads' pitches go down / up a page.
    pub fn key_shift_page(&mut self, direction: i32) {
        self.key_shift_base = (self.key_shift_base + 8 * direction.signum()).clamp(-16, 8);
    }

    /// Keyboard mode. The first pad pressed picks its hot cue (setting one at
    /// the playback position if it is empty); after that each pad plays that
    /// hot cue ±0 … +7 semitones from the page.
    pub fn keyboard_pad(&mut self, pad: usize, engine: &mut Engine) {
        let pad = pad % 8;
        let position = self.quantized(engine.position_secs(self.index));
        let Some(track) = self.track.as_mut() else { return };
        let Some(slot) = self.keyboard_cue else {
            if track.hot_cues[pad].is_none() {
                track.hot_cues[pad] = Some(HotCue { seconds: position, color: HOT_CUE_DEFAULT });
                self.edited = true;
            }
            self.keyboard_cue = Some(pad);
            return;
        };
        let Some(cue) = track.hot_cues[slot] else {
            self.keyboard_cue = None;
            return;
        };
        self.set_key_shift(self.keyboard_base + pad as i32, engine);
        engine.send(Command::Seek { deck: self.index, seconds: cue.seconds });
        engine.send(Command::SetPlaying { deck: self.index, playing: true });
    }

    /// Shift + pad 7 / 8 in Keyboard mode: the pads' pitches go down / up a page.
    pub fn keyboard_page(&mut self, direction: i32) {
        self.keyboard_base = (self.keyboard_base + 8 * direction.signum()).clamp(-16, 8);
    }

    /// The track's key as (pitch class, minor), from names like `Fm`, `C#`,
    /// `Bbm` or Camelot `8A`.
    pub fn key(&self) -> Option<(i32, bool)> {
        parse_key(self.track.as_ref()?.key.as_deref()?)
    }

    /// The key heard now: the track's key moved by the key shift and, without
    /// Master Tempo, by the tempo change.
    pub fn heard_key(&self) -> Option<(i32, bool)> {
        let (pitch, minor) = self.key()?;
        let tempo = if self.key_lock { 0.0 } else { 12.0 * self.tempo_ratio().log2() };
        let shift = (f64::from(self.key_shift) + tempo).round() as i32;
        Some(((pitch + shift).rem_euclid(12), minor))
    }

    /// Tapping four or more times sets the BPM and a straight beat grid that
    /// keeps the first beat where it was.
    pub fn tap_bpm(&mut self) -> Option<f64> {
        let now = Instant::now();
        if self.taps.last().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(2)) {
            self.taps.clear();
        }
        self.taps.push(now);
        if self.taps.len() > 8 {
            self.taps.remove(0);
        }
        if self.taps.len() < 4 {
            return None;
        }
        let span = now.duration_since(self.taps[0]).as_secs_f64();
        // Taps run at the deck's current speed; store the track's own BPM.
        let bpm = 60.0 * (self.taps.len() - 1) as f64 / span / self.tempo_ratio();
        let track = self.track.as_mut()?;
        let (anchor, number) = track.grid_anchor();
        let old = track.beats.clone();
        track.set_straight_grid(anchor, number, bpm);
        self.grid_was_edited(old);
        Some(bpm)
    }

    /// Notes that the grid (`old` before) was edited, and moves the sections
    /// with it at once, also those set by hand; the analysis follows.
    fn grid_was_edited(&mut self, old: Vec<(f64, u16)>) {
        (self.edited, self.grid_edited) = (true, true);
        self.grid_moved = Some(Instant::now());
        let Some(track) = &mut self.track else { return };
        let (old, before) =
            self.before_grid_edits.get_or_insert_with(|| (old, track.sections.clone()));
        let moved = crate::sections::follow_grid(before, Some(old), &track.beats);
        if track.sections != moved {
            track.sections = moved;
            self.sections_changed |= track.sections_edited;
        }
    }

    /// Puts every section on the nearest bar line.
    pub fn sections_to_bars(&mut self) {
        self.edit_sections(|sections, beats| {
            *sections = crate::sections::follow_grid(sections, None, beats);
        });
        self.ask_sections = None;
    }

    /// Applies a grid edit to a straight grid: `edit` gives the new anchor
    /// time, its beat number and the BPM. Returns false (and changes
    /// nothing) without a track or when the grid changes tempo.
    fn edit_grid(&mut self, edit: impl FnOnce(&LoadedTrack) -> Option<(f64, u16, f64)>) -> bool {
        let Some(track) = self.track.as_mut().filter(|t| t.grid_is_straight()) else {
            return false;
        };
        let Some((anchor, number, bpm)) = edit(track).filter(|e| e.2.is_finite() && e.2 > 0.0)
        else {
            return false;
        };
        let old = track.beats.clone();
        track.set_straight_grid(anchor, number, bpm.clamp(20.0, 999.0));
        self.grid_was_edited(old);
        self.remember_grid();
        true
    }

    /// Lets recorded sessions know the track's beat grid as it is now.
    pub fn remember_grid(&self) {
        if let (Some(audio), Some(track)) = (&self.audio, &self.track) {
            rofloxbox_audio::remember_grid(audio, track.session_grid());
        }
    }

    /// Moves the beat grid later (positive) or earlier by `seconds`.
    pub fn shift_grid(&mut self, seconds: f64) -> bool {
        self.edit_grid(|t| {
            let (anchor, number) = t.grid_anchor();
            let bpm = t.grid_bpm();
            (bpm > 0.0).then_some((anchor + seconds, number, bpm))
        })
    }

    /// Sets the track's BPM, keeping the first beat where it is.
    pub fn set_grid_bpm(&mut self, bpm: f64) -> bool {
        self.edit_grid(|t| {
            let (anchor, number) = t.grid_anchor();
            Some((anchor, number, bpm))
        })
    }

    /// Puts a downbeat (beat 1 of a bar) exactly at `position`.
    pub fn downbeat_here(&mut self, position: f64) -> bool {
        self.edit_grid(|t| Some((position, 1, t.grid_bpm())))
    }

    /// Makes the beat nearest `position` beat 1 of its bar; no beat moves.
    pub fn renumber_here(&mut self, position: f64) -> bool {
        self.edit_grid(|t| Some((t.nearest_beat_time(position), 1, t.grid_bpm())))
    }

    /// Fader start: the channel fader opened (play) or closed (back to cue).
    pub fn fader_start(&mut self, play: bool, engine: &mut Engine) {
        if self.track.is_none() {
            return;
        }
        let playing = engine.is_playing(self.index);
        if play && !playing {
            engine.send(Command::SetPlaying { deck: self.index, playing: true });
        } else if !play && playing {
            engine.send(Command::SetPlaying { deck: self.index, playing: false });
            engine.send(Command::Seek { deck: self.index, seconds: self.cue_point });
        }
    }

    /// A hot cue pad is held in slip mode.
    pub fn slip_held(&self) -> bool {
        self.slip_pad.is_some()
    }

    /// Length in beats of the loop playing now.
    pub fn active_loop_beats(&self) -> Option<f64> {
        let (start, end) = self.loop_region.filter(|_| self.loop_active)?;
        let track = self.track.as_ref()?;
        Some(track.beat_at(end) - track.beat_at(start))
    }

    /// Turns the stored loop on or off without moving the playhead.
    pub fn toggle_active_loop(&mut self, engine: &mut Engine) {
        self.adopt_memory_loop(engine);
        if self.region_is_active_loop() {
            self.active_loop_off = self.loop_active;
        }
        if self.loop_active {
            self.loop_active = false;
            engine.send(Command::ClearLoop { deck: self.index });
        } else if let Some((start, end)) = self.loop_region {
            self.set_loop(start, end, engine);
        }
    }

    pub fn toggle_key_lock(&mut self, engine: &mut Engine) {
        self.key_lock = !self.key_lock;
        engine.send(Command::SetKeyLock { deck: self.index, on: self.key_lock });
    }

    /// Plays the track at `bpm` (typed in): within [`BPM_LIMITS`] and what
    /// the tempo can reach (±100 %). A range too narrow for it gives way to
    /// the narrowest of `ranges` that reaches it (else WIDE). A synced
    /// deck following the master can't.
    pub fn set_bpm(&mut self, bpm: f64, ranges: &[TempoRange], engine: &mut Engine) -> Result<(), Text> {
        let Some(track) = &self.track else { return Err(tr("No track on the deck")) };
        if track.bpm <= 0.0 {
            return Err(tr("The track has no BPM yet"));
        }
        if self.sync && !self.is_master {
            return Err(tr("It follows the master's tempo (BEAT SYNC)"));
        }
        let (range, fader) = plan_bpm(track.bpm, bpm, self.tempo_range, ranges)?;
        if range != self.tempo_range {
            self.set_tempo_range(range, engine);
        }
        self.set_tempo_fader(fader, engine);
        Ok(())
    }

    pub fn set_tempo_range(&mut self, range: TempoRange, engine: &mut Engine) {
        self.tempo_range = range;
        if self.tempo_fader_active() && self.sync_ratio.is_none() {
            self.apply_tempo(engine);
        }
    }

    pub fn apply_tempo(&self, engine: &mut Engine) {
        engine.send(Command::SetTempo { deck: self.index, ratio: self.tempo_ratio() });
    }

    /// Leaves sync and returns to the fader's tempo.
    pub fn sync_off(&mut self, engine: &mut Engine) {
        self.sync = false;
        self.sync_ratio = None;
        self.apply_tempo(engine);
    }

    /// Puts the loaded track back into a newly started engine where it was.
    pub fn restore(&self, engine: &mut Engine, position: f64, playing: bool) {
        let Some(audio) = &self.audio else { return };
        let deck = self.index;
        engine.send(Command::Load { deck, audio: audio.clone() });
        if let Stems::Ready(stems) = &self.stems {
            engine.send(Command::SetStems { deck, stems: Some(stems.clone()) });
        }
        self.apply_stems(engine);
        engine.send(Command::Seek { deck, seconds: position });
        if let (true, Some((start, end))) = (self.loop_active, self.loop_region) {
            engine.send(Command::SetLoop { deck, start, end });
        }
        engine.send(Command::SetPlaying { deck, playing });
    }

    /// The loaded track's gain, when Auto Gain is on.
    pub fn track_gain_db(&self) -> f32 {
        match &self.track {
            Some(track) if self.prefs.auto_gain => track.gain_db,
            _ => 0.0,
        }
    }

    /// Changes the loaded track's gain (dragged on the deck); collection
    /// tracks keep it.
    /// Changes the track's sections by hand with `edit` (given them and
    /// the beat grid).
    pub fn edit_sections(
        &mut self,
        edit: impl FnOnce(&mut Vec<crate::sections::Section>, &[(f64, u16)]),
    ) {
        let Some(track) = &mut self.track else { return };
        let before = track.sections.clone();
        edit(&mut track.sections, &track.beats);
        if track.sections != before {
            track.sections_edited = true;
            self.sections_changed = true;
            self.before_grid_edits = None;
            // Queued by place in the list, which may have changed.
            self.section_queue.clear();
        }
    }

    /// Back to the analysis' sections.
    pub fn revert_sections(&mut self) {
        let Some(track) = &mut self.track else { return };
        track.sections = track.analysed_sections.clone();
        track.sections_edited = false;
        self.ask_sections = None;
        self.sections_changed = true;
        self.before_grid_edits = None;
        self.section_queue.clear();
        // Not worked out yet: now.
        self.analyse_sections();
    }

    pub fn set_track_gain(&mut self, db: f32, engine: &mut Engine) {
        let Some(track) = &mut self.track else { return };
        track.gain_db = db.clamp(*TRACK_GAIN_DB.start(), *TRACK_GAIN_DB.end());
        self.apply_mixer(engine);
    }

    /// The loaded track's gain worked out from its loudness.
    pub fn measured_gain_db(&self) -> Option<f32> {
        self.audio.as_deref().map(auto_gain_db)
    }

    /// The decoded track's sample rate and length in frames.
    /// The track's audio as the deck plays it.
    pub fn audio(&self) -> Option<Arc<TrackAudio>> {
        self.audio.clone()
    }

    /// Takes the separated stems, once they are ready.
    pub fn set_stems(&mut self, stems: Arc<StemLayers>, engine: &mut Engine) {
        engine.send(Command::SetStems { deck: self.index, stems: Some(stems.clone()) });
        self.stems = Stems::Ready(stems);
        self.apply_stems(engine);
    }

    /// Whether the part can be turned off on its own (stems ready, and the
    /// model made that stem).
    pub fn has_part(&self, part: usize) -> bool {
        matches!(&self.stems, Stems::Ready(stems) if stems.has(part))
    }

    /// The parts' levels: on or off, times the Part Isolator's knob.
    pub fn stem_levels(&self) -> [f32; PARTS] {
        // Left of the centre cuts (squared, for an even feel), right of it
        // boosts up to +6 dB.
        let knob = |v: f32| if v <= 0.5 { (v * 2.0).powi(2) } else { 1.0 + (v - 0.5) * 2.0 };
        std::array::from_fn(|part| {
            let on = if self.stem_on[part] || !self.has_part(part) { 1.0 } else { 0.0 };
            let isolator = match part {
                _ if !self.part_isolator => 1.0,
                VOCALS => knob(self.isolator[0]),
                DRUMS => knob(self.isolator[2]),
                _ => knob(self.isolator[1]),
            };
            on * isolator
        })
    }

    pub fn apply_stems(&self, engine: &mut Engine) {
        engine.send(Command::SetStemLevels { deck: self.index, levels: self.stem_levels() });
    }

    /// Turns a part off or on (once the stems are ready).
    pub fn toggle_stem(&mut self, part: usize, engine: &mut Engine) {
        if part < PARTS && self.has_part(part) {
            self.stem_on[part] = !self.stem_on[part];
            self.apply_stems(engine);
        }
    }

    /// Takes the stems away: the deck plays the track as it is.
    pub fn clear_stems(&mut self, engine: &mut Engine) {
        (self.stems, self.stem_on, self.part_isolator) = (Stems::None, [true; PARTS], false);
        engine.send(Command::SetStems { deck: self.index, stems: None });
        self.apply_stems(engine);
    }

    pub fn toggle_part_isolator(&mut self, engine: &mut Engine) {
        self.part_isolator = !self.part_isolator;
        self.apply_stems(engine);
    }

    /// Sends all mixer settings of this channel.
    pub fn apply_mixer(&self, engine: &mut Engine) {
        let deck = self.index;
        engine.send(Command::SetVolume { deck, level: self.volume });
        // Trim knob: 0.5 = 0 dB, range ±12 dB.
        let trim_db = (self.trim - 0.5) * 24.0 + self.track_gain_db();
        engine.send(Command::SetTrim { deck, gain: 10f32.powf(trim_db / 20.0) });
        for (band, &knob) in self.eq.iter().enumerate() {
            engine.send(Command::SetEq { deck, band, db: eq_db(knob, self.prefs.isolator) });
        }
        engine.send(Command::SetFilter { deck, position: self.filter });
        engine.send(Command::SetCrossfaderAssign { deck, side: self.side });
        engine.send(Command::SetHeadphoneCue { deck, on: self.headphone_cue });
        engine.send(Command::SetKeyLock { deck, on: self.key_lock });
        engine.send(Command::SetVinylSpeed {
            deck,
            start: self.prefs.vinyl_start,
            brake: self.prefs.vinyl_brake,
        });
        engine.send(Command::SetSlip { deck, on: self.slip });
        engine.send(Command::SetKeyShift { deck, semitones: f64::from(self.key_shift) });
    }
}

const NOTES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

/// `Fm`, `C#`, `Bbm`, `F#min` or Camelot `8A` / `8B` → (pitch class, minor).
pub fn parse_key(text: &str) -> Option<(i32, bool)> {
    let text = text.trim();
    if let Some(number) =
        text.strip_suffix(['A', 'a', 'B', 'b']).and_then(|n| n.parse::<i32>().ok())
        && (1..=12).contains(&number)
    {
        let minor = text.ends_with(['A', 'a']);
        // 8A = A minor, 8B = C major; each step is a fifth.
        let base = if minor { 9 } else { 0 };
        return Some(((base + 7 * (number - 8)).rem_euclid(12), minor));
    }
    let mut chars = text.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let mut pitch: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let rest = if let Some(r) = rest.strip_prefix(['#', '♯']) {
        pitch += 1;
        r
    } else if let Some(r) = rest.strip_prefix(['b', '♭']) {
        pitch -= 1;
        r
    } else {
        &rest
    };
    let minor = rest.starts_with('m') && !rest.starts_with("maj");
    Some((pitch.rem_euclid(12), minor))
}

pub fn key_name((pitch, minor): (i32, bool)) -> Text {
    keep!("{}{}", NOTES[pitch.rem_euclid(12) as usize], if minor { keep!("m") } else { keep!("") })
}

/// How keys are written, like rekordbox's "Key display format".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyNotation {
    /// `Fm`, `Ab`
    Classic,
    /// The Camelot wheel: `4A`, `4B`.
    #[default]
    Alphanumeric,
}

/// Camelot number 1–12 of a key: 8A = A minor, 8B = C major, each step a fifth.
pub fn camelot_number((pitch, minor): (i32, bool)) -> i32 {
    let base = if minor { 9 } else { 0 };
    ((pitch - base) * 7 + 7).rem_euclid(12) + 1
}

/// Keys that mix well on the Camelot wheel: the same key, its relative
/// major/minor (same number), or a fifth up or down (±1, same letter).
pub fn compatible_keys(a: (i32, bool), b: (i32, bool)) -> bool {
    let (na, nb) = (camelot_number(a), camelot_number(b));
    if a.1 != b.1 {
        return na == nb;
    }
    matches!((na - nb).rem_euclid(12), 0 | 1 | 11)
}

pub fn format_key(key: (i32, bool), notation: KeyNotation) -> Text {
    match notation {
        KeyNotation::Classic => key_name(key),
        KeyNotation::Alphanumeric => {
            keep!("{}{}", camelot_number(key), if key.1 { 'A' } else { 'B' })
        }
    }
}

/// A key as written in tags or an export, rewritten in `notation`; text
/// that is not a key stays as it is.
pub fn display_key(text: &str, notation: KeyNotation) -> Text {
    data(parse_key(text).map_or_else(|| text.to_owned(), |key| format_key(key, notation).into()))
}

/// Semitones (−6 … +5) that bring `own` to `target`, or to its relative
/// major/minor when the modes differ.
pub fn key_sync_shift(own: (i32, bool), target: (i32, bool)) -> i32 {
    let as_major = |(pitch, minor): (i32, bool)| if minor { pitch + 3 } else { pitch };
    let difference = (as_major(target) - as_major(own)).rem_euclid(12);
    if difference > 5 { difference - 12 } else { difference }
}

/// Where a beat jump lands, and where an active loop moves to; `None` if
/// the jump would leave the track.
pub fn plan_beat_jump(
    track: &LoadedTrack,
    position: f64,
    active_loop: Option<(f64, f64)>,
    beats: f64,
) -> Option<(f64, Option<(f64, f64)>)> {
    let shift = |t: f64| track.time_of_beat(track.beat_at(t) + beats);
    let target = shift(position);
    if target < 0.0 || target > track.duration {
        return None;
    }
    Some((target, active_loop.map(|(start, end)| (shift(start), shift(end)))))
}

/// EQ knob position to gain: center flat, right end +6 dB. As an
/// isolator the left end cuts the band fully; as an EQ it stops at −26 dB.
pub fn eq_db(knob: f32, isolator: bool) -> f32 {
    use rofloxbox_audio::{EQ_MAX_DB, EQ_MIN_DB};
    let knob = knob.clamp(0.0, 1.0);
    if knob >= 0.5 {
        (knob - 0.5) * 2.0 * EQ_MAX_DB
    } else if isolator {
        // Level falls like the knob's travel; the end kills the band.
        if knob <= 0.02 { EQ_MIN_DB } else { (20.0 * (knob / 0.5).log10()).max(EQ_MIN_DB + 0.1) }
    } else {
        // Just above the kill threshold, so the band stays audible.
        ((0.5 - knob) * 2.0 * EQ_MIN_DB).max(EQ_MIN_DB + 0.1)
    }
}

/// Settings from the Settings window that decks follow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckPrefs {
    pub memory_call_lock: bool,
    pub key_notation: KeyNotation,
    pub call_resizes_loop: bool,
    /// Gated hot cues also stop on release when the deck was playing.
    pub gate_while_playing: bool,
    /// Most memory cues and loops per track; 0 is no limit.
    pub memory_points_limit: u32,
    pub start_at_first_cue: bool,
    /// Auto Cue level in dB, when Auto Cue is on for the deck.
    pub auto_cue_db: Option<f32>,
    pub isolator: bool,
    pub scratch_sensitivity: f64,
    /// Jog pitch bend strength, 1.0 = a quarter faster per turn per second.
    pub bend_sensitivity: f64,
    /// Vinyl Speed Adjust, seconds.
    pub vinyl_start: f64,
    pub vinyl_brake: f64,
    pub analysis: AnalysisMethod,
    /// Sections from a track's analysis files when it has them.
    pub file_sections: bool,
    /// Detect a missing beat grid or key once a track is loaded.
    pub analyze_on_load: bool,
    /// Tracks play at their track gain.
    pub auto_gain: bool,
    pub waveform_detail: crate::waveform::WaveformDetail,
}

/// How tracks without rekordbox's analysis are analysed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisMethod {
    /// Waveforms matching rekordbox's analysis files.
    #[default]
    Rekordbox,
    /// RofLoxBox's own, quicker method.
    RofLoxBox,
}

impl Default for DeckPrefs {
    fn default() -> Self {
        Self {
            memory_call_lock: true,
            key_notation: KeyNotation::default(),
            call_resizes_loop: false,
            gate_while_playing: false,
            memory_points_limit: REKORDBOX_MEMORY_POINTS,
            start_at_first_cue: true,
            auto_cue_db: None,
            isolator: true,
            scratch_sensitivity: 1.0,
            bend_sensitivity: 1.0,
            vinyl_start: 0.0,
            vinyl_brake: 0.0,
            analysis: AnalysisMethod::default(),
            file_sections: true,
            analyze_on_load: true,
            auto_gain: true,
            waveform_detail: Default::default(),
        }
    }
}

/// A taken-over tempo (`ratio`, from sync) after the fader moved by
/// `moved`: shifted by as much as the fader would shift its own tempo.
fn moved_ratio(ratio: Option<f64>, moved: f32, range: TempoRange) -> Option<f64> {
    ratio.map(|r| (r + f64::from(moved) * range.fraction()).max(0.05))
}

/// A BPM as shown everywhere, to 0.01: the same tempo reads the same in
/// the playlist and on the decks.
pub fn format_bpm(bpm: f64) -> Text {
    keep!("{bpm:.2}")
}

/// How far from its middle (of 1 to either end) a tempo fader still counts
/// as centred: faders seldom settle on the middle exactly, which played a
/// 130 BPM track at 129.99.
const FADER_CENTRE: f32 = 0.004;

/// A tempo fader's position (−1 to 1) as the tempo follows it: exactly 0
/// around the middle, from there without a jump to the full range.
pub fn fader_with_centre(value: f32) -> f32 {
    let past = (value.abs() - FADER_CENTRE).max(0.0) / (1.0 - FADER_CENTRE);
    if past > 0.0 { past.min(1.0).copysign(value) } else { 0.0 }
}

/// How long a wheel that doesn't feel a touch may stand still before the
/// record is let go.
const WHEEL_LET_GO: Duration = Duration::from_millis(60);

/// The hold of a turning wheel on the record, on wheels that don't feel a
/// touch: it starts with the first step and ends once the wheel stands.
#[derive(Debug, Default)]
struct WheelGrip {
    last_step: Option<Instant>,
}

impl WheelGrip {
    fn holds(&self) -> bool {
        self.last_step.is_some()
    }

    /// The wheel turned; whether that took hold of the record.
    fn turned(&mut self, now: Instant) -> bool {
        self.last_step.replace(now).is_none()
    }

    /// Whether the wheel, holding the record, has stopped: it lets go.
    fn stopped(&mut self, now: Instant) -> bool {
        self.last_step.is_some_and(|t| now.duration_since(t) >= WHEEL_LET_GO) && self.release()
    }

    /// Lets go; whether it held.
    fn release(&mut self) -> bool {
        self.last_step.take().is_some()
    }
}

/// A deck's live stems.
#[derive(Clone, Default)]
pub enum Stems {
    #[default]
    None,
    /// Being separated, with the share done when the model says.
    Separating(Option<u32>),
    Ready(Arc<StemLayers>),
    Failed,
}

/// What detection found for a loaded track.
struct Detected {
    grid: Option<rofloxbox_analysis::beats::Grid>,
    key: Option<rofloxbox_analysis::key::Key>,
    /// Sections worked out on the grid found, or on the track's own (with
    /// the phrase starts in them), for a track loaded without them or whose
    /// grid was edited.
    sections: Option<FoundSections>,
}

/// Why to ask about the sections set by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskSections {
    /// The grid was edited, and the analysis found others on the new one.
    GridChanged,
    /// Some start beside the beats.
    OffGrid,
}

/// Sections (with the phrase starts in them) and the grid they are on.
struct FoundSections {
    sections: (Vec<crate::sections::Section>, Vec<f64>),
    grid: GridEnds,
}

/// A grid's first and last beat, which tell it from an edited one.
type GridEnds = Option<((f64, u16), (f64, u16))>;

fn grid_ends(beats: &[(f64, u16)]) -> GridEnds {
    Some((*beats.first()?, *beats.last()?))
}

/// Detects the beat grid and/or key `track` lacks, in the background;
/// `None` when it has both.
fn detect_missing(
    track: &LoadedTrack,
    audio: Arc<TrackAudio>,
    analyze: bool,
) -> Option<Receiver<Detected>> {
    let (grid, key) = (analyze && track.beats.is_empty(), analyze && track.key.is_none());
    // Loaded without its sections, on a grid it has: they come now.
    let own_grid = (track.analysed_sections.is_empty() && !track.beats.is_empty())
        .then(|| track.beats.clone());
    if !grid && !key && own_grid.is_none() {
        return None;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        use rofloxbox_analysis::beats::{DEFAULT_RANGE, beat_grid};
        let samples = (grid || key).then(|| audio.to_f32());
        let grid = samples
            .as_ref()
            .filter(|_| grid)
            .and_then(|s| beat_grid(s, audio.sample_rate, DEFAULT_RANGE));
        // On the grid found, or the track's own.
        let sections = match (grid, own_grid) {
            (Some(g), _) => {
                let duration = audio.duration_secs();
                let beats = straight_beats(g.first_beat, u16::from(g.first_number), g.bpm, duration);
                Some(FoundSections {
                    sections: crate::sections::analyse(&audio, &beats),
                    grid: grid_ends(&beats),
                })
            }
            (None, Some(beats)) => Some(FoundSections {
                sections: crate::sections::analyse(&audio, &beats),
                grid: grid_ends(&beats),
            }),
            (None, None) => None,
        };
        let found = Detected {
            grid,
            key: samples
                .as_ref()
                .filter(|_| key)
                .and_then(|s| rofloxbox_analysis::key::detect_key(s, audio.sample_rate)),
            sections,
        };
        let _ = tx.send(found);
    });
    Some(rx)
}

/// Lines for the app's log from work in the background (how long loads and
/// separating took): readable on systems without a console.
static LOG_LINES: std::sync::Mutex<Vec<Text>> = std::sync::Mutex::new(Vec::new());

/// Puts a line in the app's log (and on the console).
pub fn note(text: Text) {
    eprintln!("{text}");
    if let Ok(mut notes) = LOG_LINES.lock() {
        notes.push(text);
    }
}

/// The lines noted since the last call.
pub fn take_notes() -> Vec<Text> {
    LOG_LINES.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default()
}

/// When the first sound louder than `db` starts, in seconds.
fn first_sound(audio: &TrackAudio, db: f32) -> Option<f64> {
    let threshold = 10f32.powf(db / 20.0);
    let index = (0..audio.len()).position(|i| audio.sample(i).abs() > threshold)?;
    Some((index / 2) as f64 / f64::from(audio.sample_rate))
}

/// Loudness every track is brought to by Auto Gain, in dB of the gated
/// mean square (about LUFS for full-range club music).
const AUTO_GAIN_TARGET_DB: f32 = -9.0;
/// Track gain range, as on rekordbox's decks.
pub const TRACK_GAIN_DB: std::ops::RangeInclusive<f32> = -12.0..=12.0;

/// The gain that brings a track to [`AUTO_GAIN_TARGET_DB`]: the mean square
/// of 400 ms blocks, leaving out silence and blocks 10 dB below the average
/// (the gating of EBU R 128, without its weighting filter).
pub fn auto_gain_db(audio: &TrackAudio) -> f32 {
    let block = (audio.sample_rate as usize * 2 * 2 / 5).max(2);
    // Loads wait for this: the blocks are shared out over a few threads.
    let blocks = audio.len() / block;
    let power = |i: usize| {
        let square = |s: f32| f64::from(s) * f64::from(s);
        (i * block..(i + 1) * block).map(|s| square(audio.sample(s))).sum::<f64>() / block as f64
    };
    let power = &power;
    let powers: Vec<f64> = std::thread::scope(|scope| {
        let share = blocks.div_ceil(4).max(1);
        let parts: Vec<_> = (0..blocks)
            .step_by(share)
            .map(|from| {
                scope.spawn(move || {
                    (from..(from + share).min(blocks)).map(power).collect::<Vec<f64>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .filter(|&p| p > 1e-7)
            .collect()
    });
    if powers.is_empty() {
        return 0.0;
    }
    let mean = powers.iter().sum::<f64>() / powers.len() as f64;
    let loud: Vec<f64> = powers.iter().copied().filter(|&p| p >= mean * 0.1).collect();
    let gated = loud.iter().sum::<f64>() / loud.len().max(1) as f64;
    // The mean square of both channels together: +3 dB for a stereo sum.
    let db = 10.0 * gated.log10() as f32 + 3.0;
    (AUTO_GAIN_TARGET_DB - db).clamp(*TRACK_GAIN_DB.start(), *TRACK_GAIN_DB.end())
}

/// Grid and cues the collection already has (from a rekordbox import).
struct Known {
    gain_db: Option<f32>,
    sections: Vec<rofloxbox_library::SectionMark>,
    beats: Vec<(f64, u16)>,
    hot_cues: [Option<HotCue>; HOT_CUES],
    memory_cues: Vec<f64>,
    memory_loops: Vec<(f64, f64)>,
    memory_colors: Vec<(f64, Color32)>,
    loop_beats: Vec<((f64, f64), (u16, u16))>,
    active_loop: Option<(f64, f64)>,
}

impl Known {
    fn from_track(track: &rofloxbox_library::Track) -> Self {
        let mut known = Known {
            gain_db: track.gain_db,
            sections: track.sections.clone(),
            beats: track.beats(track.duration.max(1.0) + 1.0),
            hot_cues: [None; HOT_CUES],
            memory_cues: Vec::new(),
            memory_loops: Vec::new(),
            memory_colors: Vec::new(),
            loop_beats: Vec::new(),
            active_loop: None,
        };
        for cue in &track.cues {
            if let (rofloxbox_library::CueKind::Memory, Some([r, g, b])) = (cue.kind, cue.color) {
                known.memory_colors.push((cue.start, Color32::from_rgb(r, g, b)));
            }
            match (cue.kind, cue.end) {
                (rofloxbox_library::CueKind::Hot(n), _) if usize::from(n) < HOT_CUES => {
                    let color =
                        cue.color.map_or(HOT_CUE_DEFAULT, |[r, g, b]| Color32::from_rgb(r, g, b));
                    known.hot_cues[usize::from(n)] = Some(HotCue { seconds: cue.start, color });
                }
                (rofloxbox_library::CueKind::Memory, Some(end)) => {
                    known.memory_loops.push((cue.start, end));
                    if let Some(beats) = cue.loop_beats {
                        known.loop_beats.push(((cue.start, end), beats));
                    }
                    if cue.active {
                        known.active_loop = Some((cue.start, end));
                    }
                }
                (rofloxbox_library::CueKind::Memory, None) => known.memory_cues.push(cue.start),
                _ => {}
            }
        }
        known.memory_cues.sort_by(f64::total_cmp);
        known
    }
}

struct LoadRequest {
    id: u32,
    waveform_detail: crate::waveform::WaveformDetail,
    known: Option<Known>,
    auto_cue_db: Option<f32>,
    from_collection: bool,
    usb_root: Option<PathBuf>,
    title: String,
    artist: String,
    key: Option<String>,
    bpm: f64,
    audio_path: PathBuf,
    analysis_path: Option<PathBuf>,
    analysis: AnalysisMethod,
    file_sections: bool,
}

/// A track's waveform at `detail`: rekordbox's analysis (`ext`, `two_ex`)
/// for Standard, worked out from the audio for High.
fn build_waveform(
    audio: &TrackAudio,
    ext: Option<&AnlzFile>,
    two_ex: Option<&AnlzFile>,
    analysis: AnalysisMethod,
    detail: crate::waveform::WaveformDetail,
) -> WaveformData {
    if detail == crate::waveform::WaveformDetail::High {
        // Its three passes side by side.
        let per_second = crate::waveform::HIGH_COLUMNS_PER_SECOND;
        let (peaks, bands, rgb) = std::thread::scope(|scope| {
            let peaks = scope.spawn(|| rofloxbox_audio::peak_waveform_at(audio, per_second));
            let bands = scope.spawn(|| rofloxbox_audio::band_waveform_at(audio, per_second));
            let rgb = rofloxbox_analysis::waveform::rgb_columns_at(
                &audio.to_f32(),
                audio.sample_rate,
                per_second,
            );
            (peaks.join(), bands.join(), rgb)
        });
        let (peaks, bands) = (
            peaks.unwrap_or_else(|e| std::panic::resume_unwind(e)),
            bands.unwrap_or_else(|e| std::panic::resume_unwind(e)),
        );
        return WaveformData::high_detail(&peaks, bands, &rgb, per_second);
    }
    // Without rekordbox's analysis: worked out to match its files, or
    // RofLoxBox's quicker way.
    let worked_out = || match analysis {
        AnalysisMethod::Rekordbox => {
            let columns = rofloxbox_analysis::waveform::color_detail(&audio.to_f32(), audio.sample_rate);
            let data = columns.iter().flat_map(|c| c.to_be_bytes()).collect();
            let waveform = Waveform { kind: WaveformKind::ColorDetail, entry_len: 2, data };
            let ext = AnlzFile { sections: vec![Section::Waveform(waveform)] };
            WaveformData::from_analysis(Some(&ext), None)
        }
        AnalysisMethod::RofLoxBox => None,
    };
    // The bands alongside, when the analysis files don't have them.
    let from_files = WaveformData::from_analysis(ext, two_ex);
    let (waveform, bands) = std::thread::scope(|scope| {
        let bands = from_files
            .as_ref()
            .is_none_or(|w| !w.has_bands())
            .then(|| scope.spawn(|| band_waveform(audio)));
        let waveform = from_files
            .or_else(worked_out)
            .unwrap_or_else(|| WaveformData::from_peaks(&peak_waveform(audio), Vec::new()));
        (waveform, bands.map(|b| b.join().unwrap_or_else(|e| std::panic::resume_unwind(e))))
    });
    let mut waveform = waveform;
    if !waveform.has_bands()
        && let Some(bands) = bands
    {
        waveform.bands = bands;
    }
    waveform.shape_from_bands();
    waveform
}

/// The detail a waveform was worked out at.
fn detail_of(waveform: &WaveformData) -> crate::waveform::WaveformDetail {
    if waveform.columns_per_second() > crate::waveform::COLUMNS_PER_SECOND {
        crate::waveform::WaveformDetail::High
    } else {
        crate::waveform::WaveformDetail::Standard
    }
}

/// What a loaded track's waveform is worked out from, besides the audio.
struct WaveformRequest {
    title: String,
    ext: Option<AnlzFile>,
    analysis_path: Option<PathBuf>,
    analysis: AnalysisMethod,
    detail: crate::waveform::WaveformDetail,
}

impl WaveformRequest {
    fn build(self, audio: &TrackAudio) -> WaveformData {
        let started = Instant::now();
        let two_ex =
            self.analysis_path.as_ref().and_then(|p| AnlzFile::open(p.with_extension("2EX")).ok());
        let waveform =
            build_waveform(audio, self.ext.as_ref(), two_ex.as_ref(), self.analysis, self.detail);
        note(fill(tr("Waveform of {} in {} s"), &[&data(&self.title), &keep!("{:.2}", started.elapsed().as_secs_f64())]));
        waveform
    }
}

impl LoadRequest {
    /// The track ready to play: audio, grid, cues and gain. Its waveform
    /// takes longer and is left to do.
    fn load(self) -> Result<(LoadedTrack, Arc<TrackAudio>, WaveformRequest)> {
        if !self.audio_path.is_file() {
            let name = self
                .audio_path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            anyhow::bail!(fill(tr("Audio file not found: {}"), &[&data(name)]));
        }
        let started = Instant::now();
        let mut times: Vec<(Text, f64)> = Vec::new();
        let audio =
            decode_file(&self.audio_path).with_context(|| fill(tr("loading {}"), &[&data(&self.title)]))?;
        times.push((tr("decode"), started.elapsed().as_secs_f64()));
        let dat = self.analysis_path.as_ref().and_then(|p| AnlzFile::open(p).ok());
        let ext =
            self.analysis_path.as_ref().and_then(|p| AnlzFile::open(p.with_extension("EXT")).ok());
        // The gain and the auto cue each on a thread of their own while the
        // grid, cues and sections are read here.
        let track = std::thread::scope(|scope| -> Result<LoadedTrack> {
            let auto_cue_db = self.auto_cue_db;
            let stored_gain = self.known.as_ref().and_then(|k| k.gain_db);
            let audio_ref = &audio;
            let gain_db = scope.spawn(move || stored_gain.unwrap_or_else(|| auto_gain_db(audio_ref)));
            let first_sound = scope.spawn(move || auto_cue_db.and_then(|db| first_sound(audio_ref, db)));
            let mut beats: Vec<(f64, u16)> = dat
                .as_ref()
                .and_then(AnlzFile::beat_grid)
                .map(|grid| {
                    grid.beats.iter().map(|b| (f64::from(b.time_ms) / 1000.0, b.bar_position)).collect()
                })
                .unwrap_or_default();
            let bpm = if self.bpm > 0.0 {
                self.bpm
            } else {
                dat.as_ref()
                    .and_then(AnlzFile::beat_grid)
                    .and_then(|g| g.beats.first())
                    .map_or(0.0, |b| b.bpm())
            };

            // Extended cue lists carry colors; fall back to the basic ones.
            let mut hot_cues = [None; HOT_CUES];
            let mut memory_cues = Vec::new();
            let mut memory_loops = Vec::new();
            let mut memory_colors = Vec::new();
            let mut loop_beats = Vec::new();
            let lists: Vec<_> = ext
                .iter()
                .flat_map(|f| f.cue_lists())
                .filter(|l| l.extended)
                .chain(dat.iter().flat_map(|f| f.cue_lists()))
                .collect();
            let extended = lists.iter().any(|l| l.extended && !l.cues.is_empty());
            for list in lists.into_iter().filter(|l| l.extended == extended) {
                for cue in &list.cues {
                    let seconds = f64::from(cue.time_ms) / 1000.0;
                    let memory_color = crate::rekordbox_db::memory_color(cue.color_id.unwrap_or(0).into());
                    if let (CueListKind::Memory, Some([r, g, b])) = (list.kind, memory_color) {
                        memory_colors.push((seconds, Color32::from_rgb(r, g, b)));
                    }
                    match (list.kind, cue.hot_cue) {
                        (CueListKind::Hot, Some(n)) if (1..=HOT_CUES as u32).contains(&n) => {
                            let color = cue.hot_cue_color.map_or(HOT_CUE_DEFAULT, |c| {
                                Color32::from_rgb(c.rgb[0], c.rgb[1], c.rgb[2])
                            });
                            hot_cues[n as usize - 1] = Some(HotCue { seconds, color });
                        }
                        (CueListKind::Memory, _) => match (cue.kind, cue.loop_end_ms) {
                            (CueKind::Loop, Some(end)) => {
                                let range = (seconds, f64::from(end) / 1000.0);
                                memory_loops.push(range);
                                if let Some(beats) = cue.loop_beats {
                                    loop_beats.push((range, beats));
                                }
                            }
                            _ => memory_cues.push(seconds),
                        },
                        _ => {}
                    }
                }
            }
            memory_cues.sort_by(f64::total_cmp);
            // rekordbox's "active loop": flagged in the basic memory cue list.
            let active_loop = dat
                .iter()
                .flat_map(|f| f.cue_lists())
                .filter(|l| !l.extended && l.kind == CueListKind::Memory)
                .flat_map(|l| l.cues.clone())
                .find(|c| c.status == Some(CueStatus::ActiveLoop))
                .and_then(|c| {
                    c.loop_end_ms.map(|end| (f64::from(c.time_ms) / 1000.0, f64::from(end) / 1000.0))
                })
                .filter(|(start, end)| end > start);
            let mut active_loop = active_loop;
            let stored_sections = self.known.as_ref().map(|k| k.sections.clone()).unwrap_or_default();
            if let Some(known) = self.known {
                // Collection tracks: the collection's grid and cues (edited in
                // RofLoxBox) win over rekordbox's analysis, which then only gives
                // the waveform. Otherwise the analysis wins.
                let known_cues = known.hot_cues.iter().any(Option::is_some)
                    || !known.memory_cues.is_empty()
                    || !known.memory_loops.is_empty();
                let no_cues = hot_cues.iter().all(Option::is_none)
                    && memory_cues.is_empty()
                    && memory_loops.is_empty();
                if beats.is_empty() || (self.from_collection && !known.beats.is_empty()) {
                    beats = known.beats;
                }
                if no_cues || (self.from_collection && known_cues) {
                    (hot_cues, memory_cues, memory_loops, memory_colors, loop_beats, active_loop) = (
                        known.hot_cues,
                        known.memory_cues,
                        known.memory_loops,
                        known.memory_colors,
                        known.loop_beats,
                        known.active_loop,
                    );
                }
            }

            // Phrases: the analysis file's (on the grid stored with them) when
            // they are wanted and that grid is still the track's, otherwise
            // worked out on the track's grid.
            // On a stick, the ones set by hand are beside them.
            let on_stick = self.usb_root.as_ref().and(self.analysis_path.as_ref());
            let own = on_stick
                .zip(dat.as_ref().zip(ext.as_ref()))
                .and_then(|(path, (dat, ext))| crate::stick_edits::own_sections(path, dat, ext));
            let structure = match &own {
                Some(own) => own.before.as_ref(),
                None => ext.as_ref().and_then(AnlzFile::song_structure),
            };
            let structure = structure.filter(|_| self.file_sections);
            let from_file = match (structure, dat.as_ref().and_then(AnlzFile::beat_grid)) {
                (Some(structure), Some(grid)) if crate::sections::file_grid_fits(grid, &beats) => {
                    crate::sections::from_file(structure, grid, &beats, audio.duration_secs())
                }
                _ => Vec::new(),
            };
            // Worked out after the load (it takes long on long tracks): see
            // `detect_missing`.
            let (analysed_sections, phrase_ticks) = if from_file.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                crate::sections::merge_runs(&from_file)
            };
            // Set by hand: those win.
            let stored_sections = own.map_or(stored_sections, |own| own.marks);
            let edited = crate::sections::from_marks(&stored_sections, audio.duration_secs());
            let sections_edited = !edited.is_empty();
            let sections = if sections_edited { edited } else { analysed_sections.clone() };
            times.push((tr("grid, cues and sections"), started.elapsed().as_secs_f64()));
            let failed = || anyhow::anyhow!(fill(tr("working out {} failed"), &[&data(&self.title)]));
            let gain_db = gain_db.join().map_err(|_| failed())?;
            let first_sound = first_sound.join().map_err(|_| failed())?;
            times.push((tr("then gain and auto cue"), started.elapsed().as_secs_f64()));
            // Where a slow load spends its time, for the log.
            let mut before = 0.0;
            let stages: Vec<Text> = times
                .iter()
                .map(|(stage, at)| {
                    let text = keep!("{stage} {:.3} s", at - before);
                    before = *at;
                    text
                })
                .collect();
            note(fill(tr("Loaded {} in {} s ({})"), &[&data(&self.title), &keep!("{:.3}", before), &Text::join(stages, ", ")]));
            Ok(LoadedTrack {
                id: self.id,
                path: self.audio_path.clone(),
                from_collection: self.from_collection,
                usb_root: self.usb_root,
                first_sound,
                active_loop,
                title: self.title.clone(),
                artist: self.artist,
                key: self.key,
                bpm,
                duration: audio.duration_secs(),
                waveform: WaveformData::default(),
                beats,
                hot_cues,
                memory_cues,
                memory_loops,
                memory_colors,
                loop_beats,
                analysis_path: self.analysis_path.clone(),
                gain_db,
                sections,
                sections_edited,
                phrase_ticks,
                analysed_sections,
            })
        })?;
        let audio = Arc::new(audio);
        rofloxbox_audio::remember_track(&audio, &self.audio_path);
        rofloxbox_audio::remember_grid(&audio, track.session_grid());
        let waveform = WaveformRequest {
            title: self.title,
            ext,
            analysis_path: self.analysis_path,
            analysis: self.analysis,
            detail: self.waveform_detail,
        };
        Ok((track, audio, waveform))
    }
}

#[cfg(test)]
mod tests {

    /// Time of each step of loading a track:
    /// `ROFLOXBOX_TEST_TRACK=song.wav cargo test -p rofloxbox-app load_steps -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn load_steps() {
        let path = PathBuf::from(std::env::var("ROFLOXBOX_TEST_TRACK").unwrap());
        let time = |name: &str, started: std::time::Instant| {
            eprintln!("{name:>14}: {:6.3} s", started.elapsed().as_secs_f64());
        };
        let started = std::time::Instant::now();
        let audio = decode_file(&path).unwrap();
        time("decode", started);
        let started = std::time::Instant::now();
        let _ = rofloxbox_analysis::waveform::color_detail(&audio.to_f32(), audio.sample_rate);
        time("color waveform", started);
        let started = std::time::Instant::now();
        let _ = band_waveform(&audio);
        time("band waveform", started);
        let started = std::time::Instant::now();
        let _ = peak_waveform(&audio);
        time("peak waveform", started);
        let started = std::time::Instant::now();
        let _ = auto_gain_db(&audio);
        time("auto gain", started);
        let started = std::time::Instant::now();
        let _ = first_sound(&audio, -40.0);
        time("first sound", started);
        // Sections need a grid: a straight one at 128 BPM.
        let beats: Vec<(f64, u16)> = (0..(audio.duration_secs() * 128.0 / 60.0) as usize)
            .map(|i| (0.1 + i as f64 * 60.0 / 128.0, (i % 4 + 1) as u16))
            .collect();
        let started = std::time::Instant::now();
        let _ = crate::sections::analyse(&audio, &beats);
        time("sections", started);
        eprintln!("{:.0} s of audio", audio.duration_secs());
        // The whole load as a deck does it (it logs its stages).
        for detail in [crate::waveform::WaveformDetail::Standard, crate::waveform::WaveformDetail::High] {
            let request = LoadRequest {
                id: 0,
                waveform_detail: detail,
                known: None,
                auto_cue_db: Some(-40.0),
                from_collection: false,
                usb_root: None,
                title: format!("{detail:?}"),
                artist: String::new(),
                key: None,
                bpm: 0.0,
                audio_path: path.clone(),
                // An analysed track's `.DAT` file, if given.
                analysis_path: std::env::var_os("ROFLOXBOX_TEST_ANLZ").map(PathBuf::from),
                analysis: AnalysisMethod::default(),
                file_sections: true,
            };
            let (_, audio, waveform) = request.load().unwrap();
            waveform.build(&audio);
        }
    }

    /// A load alone, then while the quiet section analysis runs, as at the
    /// app's start (same variable as `load_steps`; best in `--release`).
    #[test]
    #[ignore]
    fn load_while_analysing() {
        let path = PathBuf::from(std::env::var("ROFLOXBOX_TEST_TRACK").unwrap());
        let load = |title: &str| {
            let request = LoadRequest {
                id: 0,
                waveform_detail: crate::waveform::WaveformDetail::High,
                known: None,
                auto_cue_db: Some(-40.0),
                from_collection: false,
                usb_root: None,
                title: title.into(),
                artist: String::new(),
                key: None,
                bpm: 0.0,
                audio_path: path.clone(),
                // An analysed track's `.DAT` file, if given.
                analysis_path: std::env::var_os("ROFLOXBOX_TEST_ANLZ").map(PathBuf::from),
                analysis: AnalysisMethod::default(),
                file_sections: true,
            };
            let (_, audio, waveform) = request.load().unwrap();
            waveform.build(&audio);
        };
        load("alone");
        let beats = straight_beats(0.1, 1, 128.0, 360.0);
        let jobs = (0..60)
            .map(|id| crate::analyze::Job {
                id,
                path: path.clone(),
                beats: beats.clone(),
                parts: crate::analyze::Parts::SECTIONS,
                stored: None,
            })
            .collect();
        let analysis = crate::analyze::Analysis::start(jobs, false);
        std::thread::sleep(Duration::from_millis(700));
        for _ in 0..3 {
            load("while analysing");
        }
        // As the app does: the analysis waits for the deck.
        for _ in 0..3 {
            crate::analyze::set_loading(true);
            load("with the analysis waiting");
            crate::analyze::set_loading(false);
            std::thread::sleep(Duration::from_millis(300));
        }
        assert!(!analysis.is_finished(), "it ran all along");
        analysis.cancel();
    }
    use super::*;

    /// A typed BPM: in the current range if it reaches, else the narrowest
    /// of the user's ranges that does, else WIDE; out of reach refused.
    #[test]
    fn typed_bpm_picks_a_range() {
        let ranges = [TempoRange::percent(6), TempoRange::percent(10), TempoRange::percent(16)];
        let six = TempoRange::percent(6);
        let (range, fader) = plan_bpm(174.0, 175.0, six, &ranges).unwrap();
        assert_eq!(range, six);
        assert!((1.0 + f64::from(fader) * 0.06 - 175.0 / 174.0).abs() < 1e-6);
        // 174 → 190 is +9.2 %: ±10 %.
        assert_eq!(plan_bpm(174.0, 190.0, six, &ranges).unwrap().0, TempoRange::percent(10));
        // 174 → 87 is −50 %: WIDE.
        let (range, fader) = plan_bpm(174.0, 87.0, six, &ranges).unwrap();
        assert_eq!((range, fader), (TempoRange::WIDE, -0.5));
        assert!(plan_bpm(174.0, 360.0, six, &ranges).is_err(), "more than ±100 %");
        assert!(plan_bpm(120.0, 500.0, six, &ranges).is_err(), "out of the limits");
        assert!(plan_bpm(120.0, 10.0, six, &ranges).is_err(), "out of the limits");
    }

    #[test]
    fn a_turning_wheel_holds_the_record_until_it_stands() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut grip = WheelGrip::default();
        assert!(!grip.stopped(at(0)) && !grip.holds());
        assert!(grip.turned(at(0)), "the first step takes hold");
        // Slow scratching: a step now and then keeps it.
        assert!(!grip.turned(at(40)) && !grip.stopped(at(80)) && !grip.turned(at(90)));
        assert!(grip.holds() && !grip.stopped(at(149)));
        assert!(grip.stopped(at(150)), "let go once");
        assert!(!grip.stopped(at(200)) && !grip.holds());
        assert!(grip.turned(at(300)), "and taken again");
        assert!(grip.release() && !grip.release());
    }

    #[test]
    fn a_fader_near_its_middle_is_centred() {
        // 24 steps of 8192 off, either way.
        for off in [0.0, 1.0, -1.0, 24.0, -24.0] {
            assert_eq!(fader_with_centre(off / 8192.0), 0.0, "{off} steps");
        }
        assert_eq!((fader_with_centre(1.0), fader_with_centre(-1.0)), (1.0, -1.0));
        // No jump at the edge of the middle, and both sides alike.
        let edge = fader_with_centre(FADER_CENTRE + 1.0 / 8192.0);
        assert!(edge > 0.0 && edge < 2.0 / 8192.0, "{edge}");
        assert_eq!(fader_with_centre(-0.5), -fader_with_centre(0.5));
    }

    /// Worked out through a tempo ratio, a BPM can be a hair off.
    #[test]
    fn bpms_a_hair_off_show_as_they_are() {
        for hundredths in 2000..=40_000 {
            let bpm = f64::from(hundredths) / 100.0;
            let shown = format!("{}.{:02}", hundredths / 100, hundredths % 100);
            for off in [-1e-5, -1e-12, 0.0, 1e-12, 1e-5] {
                assert_eq!(*format_bpm(bpm + off), *shown);
            }
        }
    }

    #[test]
    fn auto_gain_follows_loudness() {
        // A full-scale stereo 100 Hz sine is 0 dB here (as in LUFS), so it comes
        // down to the target; silence and a quiet intro do not count.
        let sine = |amp: f32| -> Vec<f32> {
            (0..44_100 * 4)
                .flat_map(|i| {
                    let s = amp * ((i % 441) as f32 / 441.0 * std::f32::consts::TAU).sin();
                    [s, s]
                })
                .collect()
        };
        let audio = TrackAudio::new(44_100, sine(1.0));
        assert!(
            (auto_gain_db(&audio) - AUTO_GAIN_TARGET_DB).abs() < 0.1,
            "{}",
            auto_gain_db(&audio)
        );
        let mut samples = vec![0.0; 44_100 * 4];
        samples.extend(sine(0.01));
        samples.extend(sine(0.5));
        let half = auto_gain_db(&TrackAudio::new(44_100, samples));
        assert!((half - (AUTO_GAIN_TARGET_DB + 6.0)).abs() < 0.2, "{half}");
        assert_eq!(
            auto_gain_db(&TrackAudio::new(44_100, vec![0.0; 1000])),
            0.0
        );
    }

    fn track(beats: Vec<(f64, u16)>, bpm: f64) -> LoadedTrack {
        LoadedTrack {
            id: 1,
            path: PathBuf::new(),
            from_collection: false,
            usb_root: None,
            first_sound: None,
            active_loop: None,
            title: String::new(),
            artist: String::new(),
            key: None,
            bpm,
            duration: 300.0,
            waveform: WaveformData::default(),
            beats,
            hot_cues: [None; HOT_CUES],
            memory_cues: Vec::new(),
            memory_loops: Vec::new(),
            memory_colors: Vec::new(),
            loop_beats: Vec::new(),
            analysis_path: None,
            gain_db: 0.0,
            sections: Vec::new(),
            sections_edited: false,
            phrase_ticks: Vec::new(),
            analysed_sections: Vec::new(),
        }
    }

    /// A waveform worked out again at another detail comes back at that
    /// detail (what a drawing change does to a loaded track).
    #[test]
    fn waveforms_are_worked_out_at_either_detail() {
        use crate::waveform::WaveformDetail;
        let rate = 44_100u32;
        let samples: Vec<f32> = (0..rate * 2)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
                [v, v]
            })
            .collect();
        let audio = TrackAudio::new(rate, samples);
        for detail in [WaveformDetail::Standard, WaveformDetail::High] {
            let waveform = build_waveform(&audio, None, None, AnalysisMethod::RofLoxBox, detail);
            assert_eq!(detail_of(&waveform), detail);
            assert!(!waveform.detail.is_empty());
        }
    }

    #[test]
    fn beat_loops_start_on_the_beat() {
        // 120 BPM starting at 0.1 s.
        let grid: Vec<(f64, u16)> =
            (0..100).map(|i| (0.1 + f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        let t = track(grid, 120.0);
        // Anywhere in a beat (not on a quarter of it): the beat's start.
        for at in [1.1, 1.2, 1.3, 1.45, 1.599_9] {
            assert!((t.beat_loop_start(at, 4.0, true) - 1.1).abs() < 1e-9, "{at}");
        }
        assert!((t.beat_loop_start(1.6, 4.0, true) - 1.6).abs() < 1e-9);
        // A half-beat loop: on a half beat.
        assert!((t.beat_loop_start(1.45, 0.5, true) - 1.35).abs() < 1e-9);
        // Quantize off: right there.
        assert_eq!(t.beat_loop_start(1.45, 4.0, false), 1.45);
    }

    #[test]
    fn beat_positions_follow_the_grid() {
        // 120 BPM starting at 0.1 s.
        let grid: Vec<(f64, u16)> =
            (0..100).map(|i| (0.1 + f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        let t = track(grid, 120.0);
        assert!((t.beat_at(0.1) - 0.0).abs() < 1e-9);
        assert!((t.beat_at(1.35) - 2.5).abs() < 1e-9);
        assert!((t.time_of_beat(2.5) - 1.35).abs() < 1e-9);
        assert!((t.nearest_beat_time(1.2) - 1.1).abs() < 1e-9);
        // Before the first beat the grid is extended backwards.
        assert!((t.beat_at(0.0) + 0.2).abs() < 1e-9);
    }

    #[test]
    fn beat_positions_without_grid_use_bpm() {
        let t = track(Vec::new(), 128.0);
        assert!((t.time_of_beat(4.0) - 4.0 * 60.0 / 128.0).abs() < 1e-9);
    }

    #[test]
    fn beat_jump_keeps_phase_and_moves_loops() {
        // 120 BPM grid from 0.1 s: beats every 0.5 s.
        let grid: Vec<(f64, u16)> =
            (0..400).map(|i| (0.1 + f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        let t = track(grid, 120.0);
        // 0.2 s into a beat stays 0.2 s into the beat 4 beats later.
        let (target, moved) = plan_beat_jump(&t, 10.3, None, 4.0).unwrap();
        assert!((target - 12.3).abs() < 1e-9 && moved.is_none(), "{target}");
        let (target, _) = plan_beat_jump(&t, 10.3, None, -1.0).unwrap();
        assert!((target - 9.8).abs() < 1e-9, "{target}");
        // An active 2-beat loop moves along with a 1-beat jump.
        let (target, moved) = plan_beat_jump(&t, 20.35, Some((20.1, 21.1)), 1.0).unwrap();
        assert!((target - 20.85).abs() < 1e-9);
        let (start, end) = moved.unwrap();
        assert!((start - 20.6).abs() < 1e-9 && (end - 21.6).abs() < 1e-9, "{start} {end}");
        // Jumps off either end of the track are refused.
        assert!(plan_beat_jump(&t, 1.0, None, -8.0).is_none());
        assert!(plan_beat_jump(&t, 299.0, None, 8.0).is_none());
    }

    /// A deck holding a 120 BPM track (beats every 0.5 s from 0.1 s, the
    /// first one beat 1).
    fn grid_deck() -> Deck {
        let grid = (0..600).map(|i| (0.1 + f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        let mut deck = Deck::new(0);
        deck.track = Some(track(grid, 120.0));
        deck
    }

    /// One active loop per track: making another active moves it, deleting
    /// the active one clears it, and a plain cue never is.
    #[test]
    fn one_active_loop_per_track() {
        let mut deck = grid_deck();
        let track = deck.track.as_mut().unwrap();
        track.memory_loops = vec![(10.0, 12.0), (20.0, 24.0)];
        track.memory_cues = vec![5.0];
        deck.set_active_loop((10.0, 12.0), true);
        assert!(deck.edited);
        deck.set_active_loop((20.0, 24.0), true);
        assert_eq!(deck.track.as_ref().unwrap().active_loop, Some((20.0, 24.0)));
        deck.memory_remove(10.0, Some(12.0));
        assert_eq!(deck.track.as_ref().unwrap().active_loop, Some((20.0, 24.0)));
        deck.memory_remove(20.0, Some(24.0));
        deck.memory_remove(5.0, None);
        let track = deck.track.as_ref().unwrap();
        assert_eq!((track.active_loop, track.memory_loops.len(), track.memory_cues.len()), (None, 0, 0));
        // From the collection: the flagged loop is the active one.
        let mut collection = rofloxbox_library::Collection::default();
        collection.merge(vec![rofloxbox_library::ScannedFile {
            path: "/a.wav".into(),
            ..Default::default()
        }]);
        let mut stored = collection.tracks[0].clone();
        stored.cues = vec![rofloxbox_library::Cue {
            kind: rofloxbox_library::CueKind::Memory,
            start: 30.0,
            end: Some(32.0),
            color: None,
            name: String::new(),
            active: true,
            loop_beats: None,
        }];
        assert_eq!(Known::from_track(&stored).active_loop, Some((30.0, 32.0)));
    }

    fn first_beats(deck: &Deck) -> Vec<(f64, u16)> {
        let beats = &deck.track.as_ref().unwrap().beats;
        beats[..3].iter().map(|&(t, n)| ((t * 1e6).round() / 1e6, n)).collect()
    }

    #[test]
    fn grid_shift_keeps_bars_and_fills_the_start() {
        let mut deck = grid_deck();
        assert!(deck.shift_grid(0.010));
        assert_eq!(first_beats(&deck), [(0.11, 1), (0.61, 2), (1.11, 3)]);
        assert!(deck.grid_edited && deck.edited);
        // Earlier: the downbeat goes before the start, the track starts on 2.
        assert!(deck.shift_grid(-0.2));
        assert_eq!(first_beats(&deck), [(0.41, 2), (0.91, 3), (1.41, 4)]);
        // Later by more than the gap at the start: a beat 4 comes in before.
        assert!(deck.shift_grid(0.14));
        assert_eq!(first_beats(&deck), [(0.05, 1), (0.55, 2), (1.05, 3)]);
        assert!(deck.shift_grid(0.45));
        assert_eq!(first_beats(&deck), [(0.0, 4), (0.5, 1), (1.0, 2)]);
        assert!(deck.track.as_ref().unwrap().beats.last().unwrap().0 < 300.0);
    }

    /// Editing the grid brings sections on the new one; a result for the
    /// grid before is dropped, and sections set by hand stay.
    #[test]
    fn sections_follow_an_edited_grid() {
        use crate::sections::{Section, SectionKind};
        let mut deck = grid_deck();
        let list = |start: f64| {
            vec![
                Section { start: 0.0, end: start, kind: SectionKind::Intro },
                Section { start, end: 300.0, kind: SectionKind::Drop },
            ]
        };
        let found = |deck: &Deck, start| FoundSections {
            sections: (list(start), Vec::new()),
            grid: grid_ends(&deck.track.as_ref().unwrap().beats),
        };
        let shown = |deck: &Deck| deck.track.as_ref().unwrap().sections.clone();
        let first = found(&deck, 16.1);
        deck.take_sections(first);
        assert_eq!(shown(&deck), list(16.1));
        assert!(std::mem::take(&mut deck.sections_found) && !deck.sections_due());

        let late = found(&deck, 32.1);
        assert!(deck.shift_grid(0.25));
        assert!(deck.sections_due());
        deck.take_sections(late);
        assert_eq!(shown(&deck), list(16.35), "with the grid; not the old grid's result");
        assert!(!deck.sections_found);
        let new = found(&deck, 16.35);
        deck.take_sections(new);
        assert_eq!(shown(&deck), list(16.35));

        deck.edit_sections(|s, _| s[1].kind = SectionKind::Break);
        let by_hand = shown(&deck);
        let again = found(&deck, 48.35);
        deck.take_sections(again);
        assert_eq!(deck.ask_sections, None, "the grid wasn't edited");
        // After a grid edit: asked, and either is there to choose.
        deck.following_grid = true;
        let again = found(&deck, 48.35);
        deck.take_sections(again);
        assert_eq!(deck.ask_sections, Some(AskSections::GridChanged));
        assert_eq!(shown(&deck), by_hand);
        // Beside the beats: asked without an edit too.
        deck.edit_sections(|s, _| (s[0].end, s[1].start) = (16.6, 16.6));
        let again = found(&deck, 48.35);
        deck.take_sections(again);
        assert_eq!(deck.ask_sections, Some(AskSections::OffGrid));
        let track = deck.track.as_mut().unwrap();
        assert!(track.sections_off_grid(), "asked on loading as well");
        let beats = std::mem::take(&mut track.beats);
        assert!(!track.sections_off_grid(), "no grid to be beside of");
        track.beats = beats;
        deck.sections_to_bars();
        assert_eq!((shown(&deck)[1].start, deck.ask_sections), (16.35, None));
        assert_eq!(deck.track.as_ref().unwrap().analysed_sections, list(48.35));
        deck.revert_sections();
        assert_eq!(shown(&deck), list(48.35));
        assert!(deck.ask_sections.is_none() && !deck.track.as_ref().unwrap().sections_edited);
    }

    #[test]
    fn a_hot_cue_takes_a_color() {
        let mut deck = grid_deck();
        let red = Color32::from_rgb(230, 40, 40);
        deck.edited = false;
        deck.set_hot_cue_color(2, red);
        assert_eq!((deck.hot_cue_color(2), deck.edited), (None, false), "no cue there");
        let cue = HotCue { seconds: 4.0, color: HOT_CUE_DEFAULT };
        deck.track.as_mut().unwrap().hot_cues[2] = Some(cue);
        deck.set_hot_cue_color(2, HOT_CUE_DEFAULT);
        assert!(!deck.edited, "the same colour changes nothing");
        deck.set_hot_cue_color(2, red);
        assert_eq!((deck.hot_cue_color(2), deck.edited), (Some(red), true));
        // Moved, it keeps it.
        deck.move_hot_cue(2, 8.0);
        assert_eq!(deck.hot_cue_color(2), Some(red));
        deck.track = None;
        assert_eq!(deck.hot_cue_color(2), None);
    }

    /// Memory cues and loops take colours, keep them when moved, and a new
    /// one where a coloured one was deleted has none.
    #[test]
    fn a_memory_cue_takes_a_color() {
        let mut deck = grid_deck();
        let blue = Color32::from_rgb(1, 80, 248);
        deck.edited = false;
        deck.set_memory_color(4.0, blue);
        assert_eq!((deck.memory_color(4.0), deck.edited), (None, false), "no cue there");
        let track = deck.track.as_mut().unwrap();
        track.memory_cues = vec![4.0, 6.0];
        track.memory_loops = vec![(10.0, 12.0)];
        assert_eq!(deck.memory_color(4.0), Some(crate::waveform::MEMORY_CUE));
        deck.set_memory_color(4.0, blue);
        deck.set_memory_color(10.0, blue);
        assert!(deck.edited);
        deck.move_memory_cue(4.0, 8.0);
        let marks = deck.track.as_ref().unwrap().memory_marks();
        assert_eq!(marks.0, [(6.0, crate::waveform::MEMORY_CUE), (8.0, blue)]);
        assert_eq!(marks.1, [((10.0, 12.0), blue)]);
        deck.memory_remove(8.0, None);
        deck.track.as_mut().unwrap().memory_cues.push(8.0);
        assert_eq!(deck.memory_color(8.0), Some(crate::waveform::MEMORY_CUE));
    }

    /// A grid one beat late, with the drop put right by hand: fixing the
    /// grid moves the other sections back a beat and leaves the drop.
    #[test]
    fn sections_set_by_hand_follow_the_grid_too() {
        use crate::sections::{Section, SectionKind as K, Snap, move_start};
        let mut deck = grid_deck();
        assert!(deck.renumber_here(0.6));
        let at = [0.0, 16.6, 32.6, 64.6];
        deck.track.as_mut().unwrap().sections = [K::Intro, K::BuildUp, K::Drop, K::Outro]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| Section { start: at[i], end: *at.get(i + 1).unwrap_or(&300.0), kind })
            .collect();
        deck.before_grid_edits = None;
        let starts = |deck: &Deck| -> Vec<f64> {
            let sections = &deck.track.as_ref().unwrap().sections;
            assert!(sections.windows(2).all(|s| s[0].end == s[1].start));
            sections.iter().map(|s| (s.start * 1000.0).round() / 1000.0).collect()
        };
        deck.edit_sections(|s, beats| move_start(s, beats, 2, 32.1, Snap::Beat));
        assert_eq!(starts(&deck), [0.0, 16.6, 32.1, 64.6]);
        deck.sections_changed = false;
        let wrong = deck.track.as_ref().unwrap().sections.clone();

        assert!(deck.renumber_here(0.1));
        assert_eq!(starts(&deck), [0.0, 16.1, 32.1, 64.1]);
        assert!(deck.sections_changed, "kept in the collection");
        // In many small steps: no drifting into another bar.
        for _ in 0..10 {
            assert!(deck.shift_grid(0.05));
        }
        // (The drop was on no bar line before: it keeps to the beats.)
        assert_eq!(starts(&deck), [0.0, 16.6, 32.1, 64.6]);
        assert!(deck.shift_grid(0.01));
        assert_eq!(starts(&deck), [0.0, 16.61, 32.11, 64.61]);
        assert!(deck.shift_grid(-0.01));
        for _ in 0..10 {
            assert!(deck.shift_grid(-0.05));
        }
        assert_eq!(starts(&deck), [0.0, 16.1, 32.1, 64.1]);

        // The grid fixed before sections followed it: put right in one go.
        let track = deck.track.as_mut().unwrap();
        track.sections = wrong;
        track.beats = (0..600).map(|i| (0.1 + f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        deck.sections_to_bars();
        assert_eq!(starts(&deck), [0.0, 16.1, 32.1, 64.1]);
    }

    /// The whole way with sound: a quiet and a loud half, the bars starting
    /// at 0.1 s, on a grid that has beat 1 elsewhere until it is fixed.
    #[test]
    fn fixing_the_grid_moves_the_sections_onto_it() {
        let rate = 11_025u32;
        let drop = 32.1;
        let samples = (0..rate * 64)
            .flat_map(|i| {
                let t = f64::from(i) / f64::from(rate);
                let since = (t - 0.1).rem_euclid(0.5);
                let kick = (-since * 25.0).exp() * (since * 55.0 * std::f64::consts::TAU).sin();
                let hum = (t * 440.0 * std::f64::consts::TAU).sin() * 0.05;
                let v = if t < drop { hum } else { kick * 0.8 + hum * 2.0 } as f32;
                [v, v]
            })
            .collect();
        let mut deck = Deck::new(0);
        let mut loaded = track(straight_beats(0.1, 3, 120.0, 64.0), 120.0);
        loaded.duration = 64.0;
        deck.track = Some(loaded);
        deck.audio = Some(Arc::new(TrackAudio::new(rate, samples)));
        let settle = |deck: &mut Deck| {
            deck.grid_moved = Instant::now().checked_sub(Duration::from_secs(1));
            deck.follow_grid();
            let found = deck.analysing.take().unwrap().recv().unwrap();
            deck.take_sections(found.sections.unwrap());
            assert!(!deck.sections_due() || deck.sections_found);
            let track = deck.track.as_ref().unwrap();
            let marks = crate::sections::to_marks(&track.sections);
            assert!(crate::sections::on_grid(&marks, &track.beats));
            marks.iter().any(|m| (m.start - drop).abs() < 0.01)
        };
        assert!(!settle(&mut deck), "beat 1 is elsewhere");
        assert!(deck.renumber_here(0.1));
        // Not while the grid is still being moved.
        deck.follow_grid();
        assert!(deck.analysing.is_none() && deck.sections_due());
        assert!(settle(&mut deck), "{:?}", deck.track.as_ref().unwrap().sections);
    }

    #[test]
    fn grid_bpm_keeps_the_first_beat() {
        let mut deck = grid_deck();
        assert!(deck.set_grid_bpm(60.0));
        let track = deck.track.as_ref().unwrap();
        assert_eq!(track.bpm, 60.0);
        assert_eq!(first_beats(&deck), [(0.1, 1), (1.1, 2), (2.1, 3)]);
        assert!(deck.set_grid_bpm(240.0));
        assert_eq!(first_beats(&deck), [(0.1, 1), (0.35, 2), (0.6, 3)]);
    }

    #[test]
    fn downbeat_and_renumbering() {
        let mut deck = grid_deck();
        // A downbeat exactly at 10.3 s: beats move, 10.3 is beat 1.
        assert!(deck.downbeat_here(10.3));
        let track = deck.track.as_ref().unwrap();
        assert_eq!(track.bar_and_beat(10.3).1, 1);
        assert_eq!(first_beats(&deck), [(0.3, 1), (0.8, 2), (1.3, 3)]);
        // Renumbering: the beat nearest 1.75 s (1.8) becomes 1; none move.
        assert!(deck.renumber_here(1.75));
        assert_eq!(first_beats(&deck), [(0.3, 2), (0.8, 3), (1.3, 4)]);
        assert_eq!(deck.track.as_ref().unwrap().bar_and_beat(1.85).1, 1);
    }

    #[test]
    fn grid_edits_use_the_grid_tempo_without_a_bpm() {
        // Collection tracks can have tempo markers but no BPM of their own.
        let mut deck = grid_deck();
        deck.track.as_mut().unwrap().bpm = 0.0;
        assert!((deck.track.as_ref().unwrap().grid_bpm() - 120.0).abs() < 1e-9);
        assert!(deck.shift_grid(0.01));
        assert_eq!(deck.track.as_ref().unwrap().bpm, 120.0);
        assert_eq!(first_beats(&deck), [(0.11, 1), (0.61, 2), (1.11, 3)]);
    }

    #[test]
    fn grids_that_change_tempo_are_left_alone() {
        let mut deck = grid_deck();
        let track = deck.track.as_mut().unwrap();
        // From beat 300 on, 1% slower.
        let from = track.beats[300].0;
        for beat in &mut track.beats[300..] {
            beat.0 += (beat.0 - from) * 0.01;
        }
        assert!(!track.grid_is_straight());
        let before = track.beats.clone();
        assert!(!deck.shift_grid(0.01));
        assert!(!deck.downbeat_here(5.0));
        assert_eq!(deck.track.as_ref().unwrap().beats, before);
        assert!(!deck.grid_edited);
        // Rounded (ms) beat times still count as one tempo.
        let mut deck = grid_deck();
        let track = deck.track.as_mut().unwrap();
        for beat in &mut track.beats {
            beat.0 = (beat.0 * 1000.0 + 0.4).round() / 1000.0;
        }
        assert!(track.grid_is_straight());
    }

    #[test]
    fn a_taken_over_tempo_moves_with_the_fader() {
        // Playing at +3 % from sync; the fader moves up a tenth of its
        // travel on ±10 %: +1 % more, no jump to the fader's own position.
        let ratio = moved_ratio(Some(1.03), 0.1, TempoRange::TEN).unwrap();
        assert!((ratio - 1.04).abs() < 1e-6, "{ratio}");
        assert_eq!(moved_ratio(None, 0.5, TempoRange::TEN), None);
        // Never stopped or reversed by the fader.
        assert_eq!(moved_ratio(Some(0.1), -1.0, TempoRange::WIDE), Some(0.05));
    }

    #[test]
    fn only_a_followers_fader_is_inactive() {
        let mut deck = Deck::new(0);
        assert!(deck.tempo_fader_active());
        deck.sync = true;
        assert!(!deck.tempo_fader_active());
        deck.is_master = true;
        assert!(deck.tempo_fader_active());
    }

    #[test]
    fn tempo_ranges_cycle() {
        let ranges = TempoRange::DEFAULTS;
        assert_eq!(TempoRange::WIDE.next(&ranges), TempoRange::SIX);
        assert_eq!(TempoRange::SIX.next(&ranges), TempoRange::TEN);
        // Not in the list: on to the next one above it.
        assert_eq!(TempoRange::percent(8).next(&ranges), TempoRange::TEN);
        // Just one range: it stays.
        assert_eq!(TempoRange::WIDE.next(&[TempoRange::WIDE]), TempoRange::WIDE);
        assert_eq!(TempoRange::percent(8).nearest(&ranges), TempoRange::SIX);
        assert_eq!(TempoRange::WIDE.label(), "WIDE");
        assert_eq!(TempoRange::percent(25).label(), "±25%");
        assert_eq!(TempoRange::percent(0).fraction(), 0.01);
    }

    #[test]
    fn tempo_ranges_load_old_names_and_percentages() {
        #[derive(serde::Deserialize)]
        struct Saved {
            a: TempoRange,
            b: TempoRange,
            c: TempoRange,
        }
        let saved: Saved = toml::from_str("a = \"Wide\"\nb = \"Six\"\nc = 25").unwrap();
        assert_eq!(
            (saved.a, saved.b, saved.c),
            (TempoRange::WIDE, TempoRange::SIX, TempoRange::percent(25))
        );
    }

    #[test]
    fn eq_knob_curve() {
        use rofloxbox_audio::{EQ_MAX_DB, EQ_MIN_DB};
        for isolator in [true, false] {
            assert_eq!(eq_db(0.5, isolator), 0.0);
            assert!((eq_db(1.0, isolator) - EQ_MAX_DB).abs() < 1e-6);
        }
        assert_eq!(eq_db(0.0, true), EQ_MIN_DB, "isolator kills");
        assert!(eq_db(0.0, false) > EQ_MIN_DB, "EQ only cuts");
        assert!((eq_db(0.25, true) + 6.02).abs() < 0.01, "half travel = −6 dB");
    }

    #[test]
    fn auto_cue_finds_the_first_sound() {
        let mut samples = vec![0.0001f32; 2000];
        samples.extend([0.5, 0.5]);
        let audio = TrackAudio::new(1000, samples);
        assert_eq!(first_sound(&audio, -60.0), Some(1.0));
        assert_eq!(first_sound(&audio, -90.0), Some(0.0), "the noise counts at −90 dB");
    }

    #[test]
    fn keys_parse_and_sync() {
        assert_eq!(parse_key("Fm"), Some((5, true)));
        assert_eq!(parse_key("C#"), Some((1, false)));
        assert_eq!(parse_key("Bbm"), Some((10, true)));
        assert_eq!(parse_key("8A"), Some((9, true)));
        assert_eq!(parse_key("1B"), Some((11, false)));
        assert_eq!(parse_key("12A"), Some((1, true)));
        assert_eq!(key_name((10, true)), "Bbm");
        // Camelot neighbours of 8A (Am): 7A, 9A and 8B.
        let am = parse_key("8A").unwrap();
        for k in ["8A", "7A", "9A", "8B", "Am", "C", "Em", "Dm"] {
            assert!(compatible_keys(am, parse_key(k).unwrap()), "{k}");
        }
        for k in ["10A", "9B", "7B", "F#m", "G"] {
            assert!(!compatible_keys(am, parse_key(k).unwrap()), "{k}");
        }
        assert!(compatible_keys(parse_key("12A").unwrap(), parse_key("1A").unwrap()));
        let both = |text: &str| {
            (
                String::from(display_key(text, KeyNotation::Classic)),
                String::from(display_key(text, KeyNotation::Alphanumeric)),
            )
        };
        assert_eq!(both("4A"), ("Fm".into(), "4A".into()));
        assert_eq!(both("Fm"), ("Fm".into(), "4A".into()));
        assert_eq!(both("C"), ("C".into(), "8B".into()));
        assert_eq!(both("Am"), ("Am".into(), "8A".into()));
        assert_eq!(both("12A"), ("C#m".into(), "12A".into()));
        assert_eq!(both("1B"), ("B".into(), "1B".into()));
        assert_eq!(both("?"), ("?".into(), "?".into()));
        for number in 1..=12 {
            for letter in ["A", "B"] {
                let camelot = format!("{number}{letter}");
                assert_eq!(display_key(&camelot, KeyNotation::Alphanumeric), *camelot);
            }
        }
        // Am → Bm: up two; Am → C (its relative major): no change.
        assert_eq!(key_sync_shift((9, true), (11, true)), 2);
        assert_eq!(key_sync_shift((9, true), (0, false)), 0);
        // Never more than a tritone away.
        assert_eq!(key_sync_shift((0, false), (11, false)), -1);
    }

    #[test]
    fn bar_counter_and_memory_countdown() {
        // 120 BPM, grid starting on beat 4 (a one-beat pickup).
        let beats: Vec<(f64, u16)> =
            (0..40).map(|i| (i as f64 * 0.5, ((i + 3) % 4 + 1) as u16)).collect();
        let mut t = track(beats, 120.0);
        assert_eq!(t.bar_and_beat(0.1), (0, 4), "pickup beat");
        assert_eq!(t.bar_and_beat(0.6), (1, 1));
        assert_eq!(t.bar_and_beat(2.6), (2, 1));
        t.memory_cues = vec![8.5];
        assert_eq!(t.beats_to_next_memory(0.5), Some(16));
        assert_eq!(bars_label(16), "4.0");
        assert_eq!(bars_label(9), "2.1");
        assert_eq!(t.beats_to_next_memory(9.0), None);
    }
}
