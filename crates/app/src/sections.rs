//! A track's sections (phrases with their role: intro, build-up, drop, …)
//! for the decks: read from the track's analysis files when they have them,
//! otherwise worked out from the audio.

use crate::lang::{Text, fill, keep, tr};
use crate::gui::Color32;
use rofloxbox_analysis::structure::{
    Label, LabelSettings, PhraseInput, PhraseSettings, Style, beat_features, phrases,
};
use rofloxbox_audio::TrackAudio;
use rofloxbox_formats::anlz::{BeatGrid, Mood, Phrase, SongStructure};

/// What a section is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    Intro,
    BuildUp,
    /// A build-up between two drops that keeps their energy: half build-up,
    /// half drop. Analysis files, which have no such kind, get a build-up.
    BuildDrop,
    /// A drop that only teases the real one. Set by hand, never found by the
    /// analysis; analysis files, which have no such kind, get a drop.
    FakeDrop,
    Drop,
    Break,
    Outro,
    /// Verses of vocal-led tracks, numbered as the analysis gives them.
    Verse(u8),
    /// The chorus of a vocal-led track.
    Chorus,
    Bridge,
}

impl SectionKind {
    /// The name it is saved under, the same in every language; see
    /// [`Self::label`] for the one to show.
    pub fn name(self) -> String {
        match self {
            Self::Intro => "Intro".into(),
            Self::BuildUp => "Build-up".into(),
            Self::BuildDrop => "Build/Drop".into(),
            Self::FakeDrop => "Fake drop".into(),
            Self::Drop => "Drop".into(),
            Self::Break => "Break".into(),
            Self::Outro => "Outro".into(),
            Self::Verse(n) => format!("Verse {n}"),
            Self::Chorus => "Chorus".into(),
            Self::Bridge => "Bridge".into(),
        }
    }

    /// The name to show, in the chosen language.
    pub fn label(self) -> Text {
        match self {
            Self::Intro => tr("Intro"),
            Self::BuildUp => tr("Build-up"),
            Self::BuildDrop => tr("Build/Drop"),
            Self::FakeDrop => tr("Fake drop"),
            Self::Drop => tr("Drop"),
            Self::Break => tr("Break"),
            Self::Outro => tr("Outro"),
            Self::Verse(n) => fill(tr("Verse {}"), &[&n]),
            Self::Chorus => tr("Chorus"),
            Self::Bridge => tr("Bridge"),
        }
    }

    /// A shorter [`Self::label`], for little room.
    pub fn short_label(self) -> Text {
        match self {
            Self::Intro => tr("In"),
            Self::BuildUp => tr("Build"),
            Self::BuildDrop => tr("B/D"),
            Self::FakeDrop => tr("FD"),
            Self::Drop => tr("Drop"),
            Self::Break => tr("Brk"),
            Self::Outro => tr("Out"),
            Self::Verse(n) => fill(tr("V{}"), &[&n]),
            Self::Chorus => tr("Ch"),
            Self::Bridge => tr("Br"),
        }
    }

    /// The kind a name (as [`SectionKind::name`] gives it) stands for.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "Intro" => Self::Intro,
            "Build-up" => Self::BuildUp,
            "Build/Drop" => Self::BuildDrop,
            "Fake drop" => Self::FakeDrop,
            "Drop" => Self::Drop,
            "Break" => Self::Break,
            "Outro" => Self::Outro,
            "Chorus" => Self::Chorus,
            "Bridge" => Self::Bridge,
            other => Self::Verse(other.strip_prefix("Verse ")?.parse().ok()?),
        })
    }

    pub fn color(self) -> Color32 {
        match self {
            Self::Intro => Color32::from_rgb(70, 170, 200),
            Self::BuildUp => Color32::from_rgb(240, 180, 40),
            Self::BuildDrop => Color32::from_rgb(240, 120, 60),
            Self::FakeDrop => Color32::from_rgb(225, 90, 185),
            Self::Drop | Self::Chorus => Color32::from_rgb(235, 60, 90),
            Self::Break => Color32::from_rgb(90, 110, 235),
            Self::Outro => Color32::from_rgb(110, 150, 170),
            Self::Verse(_) => Color32::from_rgb(90, 200, 110),
            Self::Bridge => Color32::from_rgb(170, 100, 220),
        }
    }
}

/// One phrase: when it starts and ends (seconds) and what it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Section {
    pub start: f64,
    pub end: f64,
    pub kind: SectionKind,
}

/// The section analysis' version: stored sections found by an older one are
/// worked out again.
pub const ANALYSIS_VERSION: u32 = 7;

/// The kinds a section can be set to by hand.
pub const CHOICES: [SectionKind; 10] = [
    SectionKind::Intro,
    SectionKind::BuildUp,
    SectionKind::BuildDrop,
    SectionKind::FakeDrop,
    SectionKind::Drop,
    SectionKind::Break,
    SectionKind::Outro,
    SectionKind::Verse(1),
    SectionKind::Chorus,
    SectionKind::Bridge,
];

/// Sections set by hand, as the collection keeps them (starts only).
pub fn from_marks(marks: &[rofloxbox_library::SectionMark], duration: f64) -> Vec<Section> {
    let mut marks: Vec<(f64, SectionKind)> = marks
        .iter()
        .filter_map(|m| Some((m.start, SectionKind::parse(&m.kind)?)))
        .filter(|m| m.0 < duration)
        .collect();
    marks.sort_by(|a, b| a.0.total_cmp(&b.0));
    marks
        .iter()
        .enumerate()
        .map(|(i, &(start, kind))| Section {
            start: if i == 0 { 0.0 } else { start },
            end: marks.get(i + 1).map_or(duration, |m| m.0),
            kind,
        })
        .collect()
}

/// Sections as the collection keeps them.
pub fn to_marks(sections: &[Section]) -> Vec<rofloxbox_library::SectionMark> {
    sections
        .iter()
        .map(|s| rofloxbox_library::SectionMark { start: s.start, kind: s.kind.name() })
        .collect()
}

/// Whether sections worked out earlier are on the downbeats of `beats`:
/// if not, the grid was changed since.
pub fn on_grid(marks: &[rofloxbox_library::SectionMark], beats: &[(f64, u16)]) -> bool {
    // The first starts with the track.
    marks.iter().skip(1).all(|m| (nearest_downbeat(beats, m.start) - m.start).abs() < 0.015)
}

/// Whether `grid`, the one in a track's analysis file, is still the
/// track's (`beats`): the file's phrases were made for that one.
pub fn file_grid_fits(grid: &BeatGrid, beats: &[(f64, u16)]) -> bool {
    let step = (grid.beats.len() / 16).max(1);
    grid.beats.iter().step_by(step).all(|b| {
        let time = f64::from(b.time_ms) / 1000.0;
        let after = beats.partition_point(|b| b.0 < time);
        let near = [after.checked_sub(1).and_then(|i| beats.get(i)), beats.get(after)];
        // Beats past either grid's end tell nothing.
        let outside = beats.first().is_none_or(|b| time < b.0) || beats.last().is_none_or(|b| time > b.0);
        let same = |n: &&(f64, u16)| (n.0 - time).abs() < 0.02 && n.1 == b.bar_position;
        outside || near.iter().flatten().any(same)
    })
}

/// The downbeat nearest `seconds`, or `seconds` itself without a grid.
pub fn nearest_downbeat(beats: &[(f64, u16)], seconds: f64) -> f64 {
    beats
        .iter()
        .filter(|b| b.1 == 1)
        .map(|b| b.0)
        .min_by(|a, b| (a - seconds).abs().total_cmp(&(b - seconds).abs()))
        .unwrap_or(seconds)
}

/// Whether every section starts on a beat (the first, with the track).
pub fn on_beats(sections: &[Section], beats: &[(f64, u16)]) -> bool {
    let off = |s: &Section| (snap_time(beats, s.start, Snap::Beat) - s.start).abs();
    sections.iter().skip(1).all(|s| off(s) < 0.015)
}

/// `sections` after the grid changed from `old` to `new`: each goes to the
/// nearest bar line of the new one. Only those that were on a beat inside a
/// bar of the old one, so put there on purpose, go to the nearest beat.
pub fn follow_grid(
    sections: &[Section],
    old: Option<&[(f64, u16)]>,
    new: &[(f64, u16)],
) -> Vec<Section> {
    let mut moved = sections.to_vec();
    for i in 1..moved.len() {
        let start = sections[i].start;
        let at = |place: f64| (place - start).abs() < 0.015;
        let to = match old {
            Some(old)
                if !at(nearest_downbeat(old, start)) && at(snap_time(old, start, Snap::Beat)) =>
            {
                snap_time(new, start, Snap::Beat)
            }
            _ => nearest_downbeat(new, start),
        };
        // Never onto or past a neighbour.
        if to > moved[i - 1].start + 0.01 && to < moved[i].end - 0.01 {
            moved[i - 1].end = to;
            moved[i].start = to;
        }
    }
    moved
}

/// Shortest section splitting leaves (seconds).
const SHORTEST: f64 = 0.5;

/// Splits the section around `at` (seconds, put on the nearest downbeat)
/// in two of the same kind.
pub fn split(sections: &mut Vec<Section>, beats: &[(f64, u16)], at: f64) {
    let at = nearest_downbeat(beats, at);
    let Some(i) = sections.iter().position(|s| at > s.start + SHORTEST && at < s.end - SHORTEST)
    else {
        return;
    };
    let second = Section { start: at, ..sections[i] };
    sections[i].end = at;
    sections.insert(i + 1, second);
}

/// Joins section `index` to the one before it (which keeps its kind).
pub fn merge_with_previous(sections: &mut Vec<Section>, index: usize) {
    if index == 0 || index >= sections.len() {
        return;
    }
    sections[index - 1].end = sections[index].end;
    sections.remove(index);
}

/// What something dragged along the waveform lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    /// The nearest beat.
    Beat,
    /// Wherever it is let go.
    Free,
}

/// `to` put on the grid as `snap` says (unchanged without a grid).
pub fn snap_time(beats: &[(f64, u16)], to: f64, snap: Snap) -> f64 {
    match snap {
        Snap::Free => to,
        Snap::Beat => beats
            .iter()
            .map(|b| b.0)
            .min_by(|a, b| (a - to).abs().total_cmp(&(b - to).abs()))
            .unwrap_or(to),
    }
}

/// Moves where section `index` starts (and the one before ends) to `to`,
/// put on the grid as `snap` says, keeping both sections a little long.
pub fn move_start(
    sections: &mut [Section],
    beats: &[(f64, u16)],
    index: usize,
    to: f64,
    snap: Snap,
) {
    if index == 0 || index >= sections.len() {
        return;
    }
    let (low, high) = (sections[index - 1].start, sections[index].end);
    let inside = |t: f64| t > low + 0.01 && t < high - 0.01;
    let at = match snap {
        Snap::Beat if !beats.is_empty() => beats
            .iter()
            .map(|b| b.0)
            .filter(|&t| inside(t))
            .min_by(|a, b| (a - to).abs().total_cmp(&(b - to).abs())),
        _ => (high - low > 2.0 * SHORTEST).then(|| to.clamp(low + SHORTEST, high - SHORTEST)),
    };
    if let Some(at) = at {
        sections[index - 1].end = at;
        sections[index].start = at;
    }
}

/// A section's length on the grid: "8 bars", "7 bars 3 beats", "3 beats".
pub fn length_text(section: &Section, beats: &[(f64, u16)]) -> Text {
    let count =
        beats.iter().filter(|b| b.0 >= section.start - 0.01 && b.0 < section.end - 0.01).count();
    let (bars, rest) = (count / 4, count % 4);
    let bars_text = || if bars == 1 { tr("1 bar") } else { fill(tr("{} bars"), &[&bars]) };
    let beats_text = || if rest == 1 { tr("1 beat") } else { fill(tr("{} beats"), &[&rest]) };
    match (bars, rest) {
        (0, _) => beats_text(),
        (_, 0) => bars_text(),
        _ => keep!("{} {}", bars_text(), beats_text()),
    }
}

/// The sections in a track's analysis files (`dat`, and the `.EXT` beside
/// it), read without its audio; empty when they have none or were made for
/// another grid than `beats`.
pub fn in_files(dat: &std::path::Path, beats: &[(f64, u16)], duration: f64) -> Vec<Section> {
    use rofloxbox_formats::anlz::AnlzFile;
    let (Ok(dat), Ok(ext)) = (AnlzFile::open(dat), AnlzFile::open(dat.with_extension("EXT"))) else {
        return Vec::new();
    };
    match (dat.beat_grid(), ext.song_structure()) {
        (Some(grid), Some(structure)) if file_grid_fits(grid, beats) => {
            merge_runs(&from_file(structure, grid, beats, duration)).0
        }
        _ => Vec::new(),
    }
}

/// Sections from an analysis file's phrases: their beat numbers count
/// beats of `grid`, the grid stored with them.
///
/// Phrases that don't start on a downbeat of `beats` (the grid the deck
/// shows) move to its next downbeat. In about a quarter of analysed tracks
/// the file's phrases all sit on another beat of the bar, mostly one beat
/// early; there the music changes on the grid's next downbeat (measured on
/// 72 drops: 42% exactly there, 11% on the file's line).
pub fn from_file(
    structure: &SongStructure,
    grid: &BeatGrid,
    beats: &[(f64, u16)],
    duration: f64,
) -> Vec<Section> {
    let time_of = |beat: u16| {
        let index = usize::from(beat).checked_sub(1)?;
        grid.beats.get(index).map(|b| f64::from(b.time_ms) / 1000.0)
    };
    let on_downbeat =
        |t: f64| beats.iter().find(|b| b.1 == 1 && b.0 >= t - 0.02).map_or(t, |b| b.0);
    let end = time_of(structure.end_beat).unwrap_or(duration).min(duration);
    let mut starts: Vec<(f64, SectionKind)> = structure
        .phrases
        .iter()
        .filter_map(|p| Some((on_downbeat(time_of(p.beat)?), file_kind(structure.mood, p.kind))))
        .collect();
    // Two phrases moved onto one downbeat: the later one stays.
    starts.dedup_by(|later, earlier| {
        let same = (later.0 - earlier.0).abs() < 0.01;
        if same {
            earlier.1 = later.1;
        }
        same
    });
    let mut out: Vec<Section> = starts
        .iter()
        .enumerate()
        .map(|(i, &(start, kind))| {
            let next = starts.get(i + 1).map_or(end, |s| s.0);
            Section { start, end: next, kind }
        })
        .filter(|s| s.end > s.start)
        .collect();
    // The first phrase starts at the track's start, wherever its first beat is.
    if let Some(first) = out.first_mut() {
        first.start = 0.0;
    }
    out
}

/// The sections to write as phrases into an analysis file of `track`: the
/// ones set by hand, else RofLoxBox's analysis' when `own` (sections from
/// RofLoxBox for every track) or the file has none (`file_has`: it has).
pub fn phrases_for(
    track: &rofloxbox_library::Track,
    own: bool,
    file_has: bool,
) -> Option<&[rofloxbox_library::SectionMark]> {
    if !track.sections.is_empty() {
        return Some(&track.sections);
    }
    (!track.analysed_sections.is_empty() && (own || !file_has))
        .then_some(track.analysed_sections.as_slice())
}

/// The phrase section (`PSSI`) of an analysis file for sections set by
/// hand (`marks`), one phrase per section, counting beats of `grid` (the
/// beat grid in that file). Tracks with choruses or bridges, or verses and no
/// drop, get the vocal-track kinds, others the build-up/drop ones (a verse
/// is a build-up there). `existing` is the
/// file's own: its lighting bank is kept. Stored as on a stick
/// ([`SongStructure::for_library`] for a computer's library).
pub fn song_structure(
    marks: &[rofloxbox_library::SectionMark],
    grid: &BeatGrid,
    existing: Option<&SongStructure>,
) -> Option<SongStructure> {
    structure_as(marks, grid, existing, false)
}

/// Like [`song_structure`], as versions before 0.56 wrote it: any verse gave
/// the track the vocal kinds. To know files written by them.
pub fn song_structure_before(
    marks: &[rofloxbox_library::SectionMark],
    grid: &BeatGrid,
    existing: Option<&SongStructure>,
) -> Option<SongStructure> {
    structure_as(marks, grid, existing, true)
}

fn structure_as(
    marks: &[rofloxbox_library::SectionMark],
    grid: &BeatGrid,
    existing: Option<&SongStructure>,
    any_verse_is_vocal: bool,
) -> Option<SongStructure> {
    let kinds: Vec<(f64, SectionKind)> =
        marks.iter().filter_map(|m| Some((m.start, SectionKind::parse(&m.kind)?))).collect();
    if kinds.is_empty() || grid.beats.is_empty() {
        return None;
    }
    let has = |wanted: fn(SectionKind) -> bool| kinds.iter().any(|k| wanted(k.1));
    let drops = has(|k| matches!(k, SectionKind::Drop | SectionKind::FakeDrop | SectionKind::BuildDrop));
    let vocal = has(|k| matches!(k, SectionKind::Chorus | SectionKind::Bridge))
        || (has(|k| matches!(k, SectionKind::Verse(_))) && (any_verse_is_vocal || !drops));
    let mood = if vocal { Mood::Mid } else { Mood::High };
    let beat_at = |t: f64| {
        let ms = (t * 1000.0).max(0.0) as u32;
        let i = grid
            .beats
            .iter()
            .enumerate()
            .min_by_key(|(_, b)| b.time_ms.abs_diff(ms))
            .map_or(0, |(i, _)| i);
        u16::try_from(i + 1).unwrap_or(u16::MAX)
    };
    let mut phrases: Vec<Phrase> = Vec::new();
    for (i, &(start, kind)) in kinds.iter().enumerate() {
        let beat = if i == 0 { 1 } else { beat_at(start) };
        if phrases.last().is_some_and(|p| p.beat >= beat) {
            continue;
        }
        phrases.push(Phrase {
            index: u16::try_from(phrases.len() + 1).unwrap_or(u16::MAX),
            beat,
            kind: file_code(mood, kind),
            k1: 0,
            k2: 0,
            k3: 0,
            b: 0,
            extra_beats: [0; 3],
            fill: false,
            fill_beat: 0,
        });
    }
    Some(SongStructure {
        mood,
        end_beat: u16::try_from(grid.beats.len()).unwrap_or(u16::MAX),
        bank: existing.map_or(0, |e| e.bank),
        phrases,
        unknown: existing.map_or(0, |e| e.unknown),
        masked: true,
        masked_whole: true,
    })
}

/// A section's phrase kind in an analysis file of `mood`.
fn file_code(mood: Mood, kind: SectionKind) -> u16 {
    use SectionKind::{Break, Bridge, BuildDrop, BuildUp, Chorus, Drop, FakeDrop, Intro, Outro, Verse};
    match (mood, kind) {
        (_, Intro) => 1,
        (Mood::High, BuildUp | BuildDrop | Verse(_)) => 2,
        (Mood::High, Break | Bridge) => 3,
        (Mood::High, Drop | FakeDrop | Chorus) => 5,
        (Mood::High, Outro) => 6,
        (_, Verse(n)) => u16::from(n).clamp(1, 6) + 1,
        (_, BuildUp | BuildDrop) => 2,
        (_, Break | Bridge) => 8,
        (_, Drop | FakeDrop | Chorus) => 9,
        (_, Outro) => 10,
    }
}

/// A file's phrase kind as a section.
fn file_kind(mood: Mood, kind: u16) -> SectionKind {
    match (mood, kind) {
        (_, 1) => SectionKind::Intro,
        (Mood::High, 2) => SectionKind::BuildUp,
        (Mood::High, 3) => SectionKind::Break,
        (Mood::High, 5) => SectionKind::Drop,
        (Mood::High, 6) => SectionKind::Outro,
        (Mood::Low, 2..=4) => SectionKind::Verse(1),
        (Mood::Low, 5..=7) => SectionKind::Verse(2),
        (Mood::Mid | Mood::Unknown(_), 2..=7) => SectionKind::Verse((kind - 1) as u8),
        (_, 8) => SectionKind::Bridge,
        (_, 9) => SectionKind::Chorus,
        (_, 10) => SectionKind::Outro,
        _ => SectionKind::Drop,
    }
}

/// A change at least this big (standardised over the track) keeps two
/// phrases of one kind apart as sections.
const STRONG_CHANGE: f64 = 1.5;
/// Longest section made by joining phrases of one kind, in beats (32 bars).
const LONGEST_JOINED: usize = 128;

/// Sections worked out from the audio on `beats` (times with bar
/// positions), and where phrases start inside them. Phrases of one kind
/// make one section, unless the music clearly changes between them or the
/// section would pass 32 bars. Drops are the exception: each phrase of a
/// drop is a drop section of its own, as drops have parts too. Empty
/// without a grid.
pub fn analyse(audio: &TrackAudio, beats: &[(f64, u16)]) -> (Vec<Section>, Vec<f64>) {
    let Some(downbeat) = beats.iter().position(|b| b.1 == 1) else {
        return (Vec::new(), Vec::new());
    };
    if beats.len() < 32 {
        return (Vec::new(), Vec::new());
    }
    let times: Vec<f64> = beats.iter().map(|b| b.0).collect();
    let features = beat_features(&audio.to_f32(), audio.sample_rate, &times);
    let input = PhraseInput::new(&features, downbeat);
    let style = Style::from_beats(times.iter().copied());
    let (search, labels) = (PhraseSettings::default(), LabelSettings::default());
    let phrases = phrases(&input, beats.len(), &search, &labels, style);
    let kind_of = |label: Label| match label {
        Label::Intro => SectionKind::Intro,
        Label::Up => SectionKind::BuildUp,
        Label::UpChorus => SectionKind::BuildDrop,
        Label::Chorus => SectionKind::Drop,
        Label::Down => SectionKind::Break,
        Label::Outro => SectionKind::Outro,
        Label::Verse => SectionKind::Verse(1),
    };
    let duration = audio.duration_secs();
    // (first beat, kind) of each section.
    let mut sections: Vec<(usize, SectionKind)> = Vec::new();
    let mut ticks = Vec::new();
    for (i, phrase) in phrases.iter().enumerate() {
        let (beat, kind) = (phrase.start, kind_of(phrase.label));
        let end = phrases.get(i + 1).map_or(beats.len(), |next| next.start);
        let strong = i > 0 && phrase.change >= STRONG_CHANGE;
        if kind == SectionKind::Drop {
            sections.push((beat, kind));
            continue;
        }
        match sections.last() {
            Some(&(first, last)) if last == kind && !strong && end - first <= LONGEST_JOINED => {
                ticks.push(times[beat]);
            }
            _ => sections.push((beat, kind)),
        }
    }
    let sections = sections
        .iter()
        .enumerate()
        .map(|(i, &(beat, kind))| Section {
            start: if i == 0 { 0.0 } else { times[beat] },
            end: sections.get(i + 1).map_or(duration, |next| times[next.0]),
            kind,
        })
        .collect();
    (sections, ticks)
}

/// Runs of phrases of one kind as one section each (a 32-bar drop made of
/// four phrases is one drop), and where the phrases inside them start.
pub fn merge_runs(phrases: &[Section]) -> (Vec<Section>, Vec<f64>) {
    let mut sections: Vec<Section> = Vec::new();
    let mut ticks = Vec::new();
    for phrase in phrases {
        match sections.last_mut() {
            Some(last) if last.kind == phrase.kind => {
                last.end = phrase.end;
                ticks.push(phrase.start);
            }
            _ => sections.push(*phrase),
        }
    }
    (sections, ticks)
}

/// Where playback jumps at `position` for what is queued next (starting
/// at `next`): from the end of the section playing to there.
pub fn queued_jump(sections: &[Section], next: f64, position: f64) -> Option<(f64, f64)> {
    let playing = sections.iter().find(|s| position >= s.start && position < s.end)?;
    Some((playing.end, next))
}

/// The section playing at `seconds`, and how far into it: (index, bar
/// within it from 1, its length in bars), counted on `beats`.
pub fn at(
    sections: &[Section],
    beats: &[(f64, u16)],
    seconds: f64,
) -> Option<(usize, usize, usize)> {
    let index = sections.iter().position(|s| seconds >= s.start && seconds < s.end)?;
    let section = sections[index];
    let bars_between = |from: f64, to: f64| {
        beats.iter().filter(|b| b.1 == 1 && b.0 >= from - 0.01 && b.0 < to - 0.01).count()
    };
    let length = bars_between(section.start, section.end).max(1);
    let bar = bars_between(section.start, seconds + 0.01).clamp(1, length);
    Some((index, bar, length))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rofloxbox_formats::anlz::{Beat, Phrase};

    fn phrase(index: u16, beat: u16, kind: u16) -> Phrase {
        Phrase {
            index,
            beat,
            kind,
            k1: 0,
            k2: 0,
            k3: 0,
            b: 0,
            extra_beats: [0; 3],
            fill: false,
            fill_beat: 0,
        }
    }

    #[test]
    fn sections_are_split_moved_merged_and_kept() {
        // A downbeat every 2 s.
        let beats: Vec<(f64, u16)> =
            (0..120).map(|i| (f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        let mut sections = vec![
            Section { start: 0.0, end: 16.0, kind: SectionKind::Intro },
            Section { start: 16.0, end: 60.0, kind: SectionKind::Drop },
        ];
        split(&mut sections, &beats, 31.3); // → 32 s, the nearest downbeat
        assert_eq!(
            (sections[1].end, sections[2].start, sections[2].kind),
            (32.0, 32.0, SectionKind::Drop)
        );
        sections[2].kind = SectionKind::Break;
        move_start(&mut sections, &beats, 1, 12.1, Snap::Beat); // → 12 s, a beat
        assert_eq!((sections[0].end, sections[1].start), (12.0, 12.0));
        move_start(&mut sections, &beats, 1, 13.4, Snap::Beat); // → 13.5 s
        assert_eq!(sections[1].start, 13.5);
        move_start(&mut sections, &beats, 1, 13.37, Snap::Free);
        assert_eq!(sections[1].start, 13.37);
        assert_eq!(snap_time(&beats, 13.37, Snap::Beat), 13.5);
        move_start(&mut sections, &beats, 1, 13.4, Snap::Beat);
        assert_eq!(length_text(&sections[0], &beats), "6 bars 3 beats");
        move_start(&mut sections, &beats, 1, 12.0, Snap::Beat);
        // Kept as the collection keeps it, and read back.
        let marks = to_marks(&sections);
        assert_eq!(marks[2].kind, "Break");
        assert_eq!(from_marks(&marks, 60.0), sections);
        merge_with_previous(&mut sections, 2);
        assert_eq!(sections.len(), 2);
        assert_eq!((sections[1].end, sections[1].kind), (60.0, SectionKind::Drop));
        assert_eq!(SectionKind::parse("Verse 3"), Some(SectionKind::Verse(3)));
    }

    #[test]
    fn hand_set_sections_come_first_then_the_analysis_as_set() {
        let mark = |kind: &str| rofloxbox_library::SectionMark { start: 0.0, kind: kind.into() };
        let mut track = rofloxbox_library::XmlTrack::default().to_track(1);
        assert!(phrases_for(&track, true, false).is_none(), "nothing to write");
        track.analysed_sections = vec![mark("Drop")];
        assert!(phrases_for(&track, true, true).is_some(), "ours, over the file's");
        assert!(phrases_for(&track, false, true).is_none(), "the file's kept");
        assert!(phrases_for(&track, false, false).is_some(), "ours where the file has none");
        track.sections = vec![mark("Intro")];
        assert_eq!(phrases_for(&track, false, true).unwrap()[0].kind, "Intro", "by hand: always");
    }

    #[test]
    fn a_queued_section_follows_the_one_playing() {
        let section = |start: f64, end: f64| Section { start, end, kind: SectionKind::Drop };
        let sections = [section(0.0, 10.0), section(10.0, 20.0), section(20.0, 30.0)];
        // Playing the first, the third next: at 10 s, on to 20 s.
        assert_eq!(queued_jump(&sections, 20.0, 4.0), Some((10.0, 20.0)));
        // Then playing the third, a hot cue at 3.5 s next: at 30 s, back there.
        assert_eq!(queued_jump(&sections, 3.5, 25.0), Some((30.0, 3.5)));
        // Past the last section: nowhere to jump from.
        assert_eq!(queued_jump(&sections, 0.0, 31.0), None);
    }

    #[test]
    fn phrases_of_one_kind_make_one_section() {
        let phrase = |start: f64, end: f64, kind| Section { start, end, kind };
        use SectionKind::{BuildUp, Drop, Intro};
        let (sections, ticks) = merge_runs(&[
            phrase(0.0, 10.0, Intro),
            phrase(10.0, 20.0, BuildUp),
            phrase(20.0, 30.0, Drop),
            phrase(30.0, 40.0, Drop),
            phrase(40.0, 50.0, Drop),
        ]);
        assert_eq!(
            sections,
            [phrase(0.0, 10.0, Intro), phrase(10.0, 20.0, BuildUp), phrase(20.0, 50.0, Drop)]
        );
        assert_eq!(ticks, [30.0, 40.0]);
    }

    /// Sections set by hand go into an analysis file as phrases, on the
    /// file's grid, and come back out as the same sections.
    #[test]
    fn sections_set_by_hand_become_file_phrases() {
        let grid = BeatGrid {
            beats: (0..200)
                .map(|i| Beat {
                    bar_position: (i % 4 + 1) as u16,
                    tempo: 12000,
                    time_ms: 100 + i * 500,
                })
                .collect(),
        };
        let mark =
            |start: f64, kind: &str| rofloxbox_library::SectionMark { start, kind: kind.into() };
        let marks =
            [mark(0.0, "Intro"), mark(16.1, "Build-up"), mark(32.1, "Drop"), mark(64.1, "Outro")];
        let structure = song_structure(&marks, &grid, None).unwrap();
        assert_eq!(structure.mood, Mood::High);
        let beats: Vec<(u16, u16)> = structure.phrases.iter().map(|p| (p.beat, p.kind)).collect();
        assert_eq!(beats, [(1, 1), (33, 2), (65, 5), (129, 6)]);
        assert!(structure.masked && structure.masked_whole);
        let back = from_file(&structure, &grid, &[], 100.0);
        let kinds: Vec<SectionKind> = back.iter().map(|s| s.kind).collect();
        use SectionKind::{BuildUp, Drop, Intro, Outro};
        assert_eq!(kinds, [Intro, BuildUp, Drop, Outro]);
        // A vocal track's kinds.
        let vocal =
            song_structure(&[mark(0.0, "Intro"), mark(16.1, "Verse 2")], &grid, None).unwrap();
        assert_eq!((vocal.mood, vocal.phrases[1].kind), (Mood::Mid, 3));
    }

    /// A fake drop stays one here; analysis files get a drop, or a chorus in
    /// a vocal track.
    /// A verse before the drop doesn't turn the drops into choruses.
    #[test]
    fn a_verse_keeps_the_drops() {
        let beats = (0..64).map(|i| Beat {
            bar_position: (i % 4 + 1) as u16,
            tempo: 17_400,
            time_ms: i * 345,
        });
        let grid = BeatGrid { beats: beats.collect() };
        let codes = |kinds: &[&str]| {
            let marks: Vec<_> = kinds
                .iter()
                .enumerate()
                .map(|(i, k)| rofloxbox_library::SectionMark { start: i as f64 * 8.0 * 0.345, kind: (*k).into() })
                .collect();
            let written = song_structure(&marks, &grid, None).unwrap();
            (written.mood, written.phrases.iter().map(|p| p.kind).collect::<Vec<_>>())
        };
        assert_eq!(
            codes(&["Intro", "Verse 1", "Build-up", "Drop", "Break", "Outro"]),
            (Mood::High, vec![1, 2, 2, 5, 3, 6])
        );
        assert_eq!(codes(&["Intro", "Verse 1", "Chorus"]), (Mood::Mid, vec![1, 2, 9]));
        assert_eq!(codes(&["Intro", "Verse 1", "Verse 2"]).0, Mood::Mid);
    }

    #[test]
    fn a_fake_drop_is_a_drop_elsewhere() {
        let fake = SectionKind::FakeDrop;
        assert!(CHOICES.contains(&fake));
        assert_eq!(SectionKind::parse(&fake.name()), Some(fake));
        for mood in [Mood::High, Mood::Mid, Mood::Low] {
            assert_eq!(file_code(mood, fake), file_code(mood, SectionKind::Drop));
        }
    }

    #[test]
    fn file_phrases_become_timed_sections() {
        // 120 BPM: a beat every 500 ms, from 100 ms.
        let grid = BeatGrid {
            beats: (0..200)
                .map(|i| Beat {
                    bar_position: (i % 4 + 1) as u16,
                    tempo: 12000,
                    time_ms: 100 + i * 500,
                })
                .collect(),
        };
        let structure = SongStructure {
            mood: Mood::High,
            end_beat: 129,
            bank: 0,
            phrases: vec![phrase(1, 1, 1), phrase(2, 33, 2), phrase(3, 65, 5), phrase(4, 97, 6)],
            unknown: 0,
            masked: false,
            masked_whole: false,
        };
        let beats: Vec<(f64, u16)> =
            grid.beats.iter().map(|b| (f64::from(b.time_ms) / 1000.0, b.bar_position)).collect();
        let sections = from_file(&structure, &grid, &beats, 120.0);
        let kinds: Vec<SectionKind> = sections.iter().map(|s| s.kind).collect();
        use SectionKind::{BuildUp, Drop, Intro, Outro};
        assert_eq!(kinds, [Intro, BuildUp, Drop, Outro]);
        assert_eq!(sections[0].start, 0.0);
        assert_eq!((sections[1].start, sections[3].end), (16.1, 64.1));

        // 4 bars into the drop (from 32.1 s): bar 5 of 8.
        assert_eq!(at(&sections, &beats, 32.1 + 8.0 + 0.2), Some((2, 5, 8)));

        // Phrases a beat early (on beat 4 of a bar) move to the downbeat.
        let early = SongStructure {
            phrases: vec![phrase(1, 1, 1), phrase(2, 32, 2), phrase(3, 64, 5)],
            ..structure
        };
        let sections = from_file(&early, &grid, &beats, 120.0);
        assert_eq!((sections[1].start, sections[2].start), (16.1, 32.1));
    }

    /// However far off the grid was, sections end up on the new one.
    #[test]
    fn sections_never_stay_beside_the_grid() {
        let grid = |first: f64| crate::deck::straight_beats(first, 1, 120.0, 200.0);
        let new = grid(0.1);
        let list = |by: f64| -> Vec<Section> {
            let at = [0.0, 16.1 + by, 48.1 + by, 64.1 + by, 200.0];
            at.windows(2).map(|w| Section { start: w[0], end: w[1], kind: SectionKind::Drop }).collect()
        };
        assert!(on_beats(&list(0.0), &new));
        // Fractions of a beat (0.5 s) and whole ones, early and late.
        for by in [0.02, 0.1, 0.25, -0.25, 0.37, 0.5, -0.5, 0.8] {
            let old = grid(2.1 + by);
            assert_eq!(on_beats(&list(by), &new), (by % 0.5).abs() < 0.001, "{by}");
            assert_eq!(follow_grid(&list(by), Some(&old), &new), list(0.0), "with the grid, {by}");
            // Beside the old grid too, or no telling what that was.
            assert_eq!(follow_grid(&list(by), None, &new), list(0.0), "to the bars, {by}");
        }
        assert_eq!(follow_grid(&list(0.25), Some(&new), &new), list(0.0));
        // On beat 2 on purpose: stays on that beat.
        assert_eq!(follow_grid(&list(0.5), Some(&new), &new), list(0.5));
    }

    #[test]
    fn a_changed_grid_is_told() {
        let beats = |first: f64, number: u16, bpm: f64| {
            crate::deck::straight_beats(first, number, bpm, 200.0)
        };
        let own = beats(0.1, 1, 120.0);
        let mark = |start: f64| rofloxbox_library::SectionMark { start, kind: "Drop".into() };
        let marks = [mark(0.0), mark(16.1), mark(48.1)];
        assert!(on_grid(&marks, &own));
        assert!(!on_grid(&marks, &beats(0.2, 1, 120.0)), "moved");
        assert!(!on_grid(&marks, &beats(0.1, 2, 120.0)), "another beat 1");
        assert!(!on_grid(&marks, &beats(0.1, 1, 121.0)), "another tempo");
        assert!(on_grid(&[], &own));

        let grid = |beats: &[(f64, u16)]| BeatGrid {
            beats: beats
                .iter()
                .map(|b| Beat { bar_position: b.1, tempo: 12000, time_ms: (b.0 * 1000.0) as u32 })
                .collect(),
        };
        assert!(file_grid_fits(&grid(&own), &own));
        // The file's may end earlier or start later.
        assert!(file_grid_fits(&grid(&own[8..300]), &own));
        for other in [beats(0.2, 1, 120.0), beats(0.1, 2, 120.0), beats(0.1, 1, 121.0)] {
            assert!(!file_grid_fits(&grid(&own), &other));
        }
    }
}
