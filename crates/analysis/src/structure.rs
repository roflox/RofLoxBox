//! Song structure: what each beat and bar of a track sounds like, as the
//! ground for finding its phrases and sections.
//!
//! Every beat gets one row of measurements (loudness, band energies, onsets,
//! kick, pitch content and timbre) from the frames that fall inside it; a
//! bar is the average of its beats.

use crate::spectrum::{for_each_frame, mono};

/// About 93 ms at 44.1 kHz: enough resolution for pitch classes above the
/// bass, short enough for a few frames per beat at 180 BPM.
const FFT_SIZE: usize = 4096;
/// A frame every ~23 ms.
const HOP: usize = 1024;
/// Upper edges of the energy bands: sub and kick, bass, low mids, mids,
/// highs (the last band runs to the top).
const BAND_EDGES_HZ: [f64; 4] = [120.0, 400.0, 2000.0, 6000.0];
/// Mel bands for timbre and onsets.
const MEL_BANDS: usize = 40;
const MEL_LOW_HZ: f64 = 30.0;
const MEL_HIGH_HZ: f64 = 16_000.0;
/// Cepstral coefficients kept for timbre (after the first, which is level).
pub const TIMBRE: usize = 12;
/// Pitch classes count between these frequencies.
const CHROMA_LOW_HZ: f64 = 100.0;
const CHROMA_HIGH_HZ: f64 = 4000.0;
/// Bass onsets this close to a beat count as its kick.
const KICK_WINDOW_S: f64 = 0.05;
/// Floor under energies before taking logs (about −100 dB).
const FLOOR: f64 = 1e-10;

/// What one beat (or bar) sounds like.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Features {
    /// Level in dB (mean power, full scale = 0 dB).
    pub loudness: f32,
    /// Energy per band in dB: sub/kick, bass, low mids, mids, highs.
    pub bands: [f32; 5],
    /// Onset strength: how much new sound starts (mean rise of the mel
    /// spectrum, in dB per frame).
    pub onset: f32,
    /// Bass onset at the beat itself (dB rise): high on a kick.
    pub kick: f32,
    /// Pitch-class profile (C = 0), summing to 1.
    pub chroma: [f32; 12],
    /// Spectral shape (mel cepstrum without its level term).
    pub timbre: [f32; TIMBRE],
}

impl Features {
    /// All measurements in one row, for distances and statistics.
    pub fn to_vec(&self) -> Vec<f32> {
        let mut row = vec![self.loudness];
        row.extend(self.bands);
        row.extend([self.onset, self.kick]);
        row.extend(self.chroma);
        row.extend(self.timbre);
        row
    }

    fn add(&mut self, other: &Features, weight: f32) {
        self.loudness += other.loudness * weight;
        self.onset += other.onset * weight;
        self.kick += other.kick * weight;
        for (a, b) in self.bands.iter_mut().zip(other.bands) {
            *a += b * weight;
        }
        for (a, b) in self.chroma.iter_mut().zip(other.chroma) {
            *a += b * weight;
        }
        for (a, b) in self.timbre.iter_mut().zip(other.timbre) {
            *a += b * weight;
        }
    }

    fn mean(rows: &[Features]) -> Features {
        let mut mean = Features::default();
        if rows.is_empty() {
            return mean;
        }
        let weight = 1.0 / rows.len() as f32;
        for row in rows {
            mean.add(row, weight);
        }
        mean
    }
}

/// One analysis frame's measurements, before they are grouped by beat.
struct Frame {
    power: f64,
    bands: [f64; 5],
    /// Log mel spectrum (dB).
    mel: [f64; MEL_BANDS],
    chroma: [f64; 12],
}

/// The measurements of every beat: `beats` are the beat times in seconds
/// (ascending); beat `i` runs to beat `i + 1`, the last one as long as the
/// one before it. `samples` are interleaved stereo.
pub fn beat_features(samples: &[f32], rate: u32, beats: &[f64]) -> Vec<Features> {
    if beats.is_empty() || rate == 0 {
        return Vec::new();
    }
    let mono = mono(samples);
    let frames = frames(&mono, rate);
    // Mel rises (positive part), per frame; the first frame has none.
    let flux: Vec<f64> = (0..frames.len())
        .map(|i| match i.checked_sub(1) {
            Some(p) => {
                let rise: f64 =
                    frames[i].mel.iter().zip(&frames[p].mel).map(|(a, b)| (a - b).max(0.0)).sum();
                rise / MEL_BANDS as f64
            }
            None => 0.0,
        })
        .collect();
    // Bass rise per frame (dB), for the kick.
    let bass_rise: Vec<f64> = (0..frames.len())
        .map(|i| match i.checked_sub(1) {
            Some(p) => (db(frames[i].bands[0]) - db(frames[p].bands[0])).max(0.0),
            None => 0.0,
        })
        .collect();

    let mut out = Vec::with_capacity(beats.len());
    for (i, &start) in beats.iter().enumerate() {
        let end = match beats.get(i + 1) {
            Some(&next) => next,
            None => start + (start - i.checked_sub(1).map_or(start - 0.5, |p| beats[p])),
        };
        let first = frames_from(start, rate);
        let last = frames_from(end, rate).max(first + 1).min(frames.len());
        let in_beat = frames.get(first..last).unwrap_or_default();
        if in_beat.is_empty() {
            out.push(Features::default());
            continue;
        }
        let n = in_beat.len() as f64;
        let power = in_beat.iter().map(|f| f.power).sum::<f64>() / n;
        let mut bands = [0.0; 5];
        let mut mel = [0.0; MEL_BANDS];
        let mut chroma = [0.0; 12];
        for frame in in_beat {
            for (a, b) in bands.iter_mut().zip(frame.bands) {
                *a += b / n;
            }
            for (a, b) in mel.iter_mut().zip(frame.mel) {
                *a += b / n;
            }
            for (a, b) in chroma.iter_mut().zip(frame.chroma) {
                *a += b;
            }
        }
        let chroma_sum: f64 = chroma.iter().sum();
        let onset = flux[first..last].iter().sum::<f64>() / n;
        // Long frames see a kick coming before its beat: look around it.
        let around = frames_from(start - KICK_WINDOW_S, rate)
            ..frames_from(start + KICK_WINDOW_S, rate).min(frames.len());
        let kick = bass_rise.get(around).unwrap_or_default().iter().copied().fold(0.0, f64::max);
        let cepstrum = dct(&mel);
        out.push(Features {
            loudness: db(power) as f32,
            bands: bands.map(|b| db(b) as f32),
            onset: onset as f32,
            kick: kick as f32,
            chroma: chroma.map(|c| if chroma_sum > 0.0 { (c / chroma_sum) as f32 } else { 0.0 }),
            timbre: std::array::from_fn(|k| cepstrum[k + 1] as f32),
        });
    }
    out
}

/// Bars from beat measurements: `bar_starts` are the beat indices where
/// bars begin (ascending); each bar is the mean of its beats, the last one
/// running to the last beat.
pub fn bar_features(beats: &[Features], bar_starts: &[usize]) -> Vec<Features> {
    bar_starts
        .iter()
        .enumerate()
        .map(|(i, &start)| {
            let end = bar_starts.get(i + 1).copied().unwrap_or(beats.len()).min(beats.len());
            Features::mean(beats.get(start..end).unwrap_or_default())
        })
        .collect()
}

/// Feature groups: loudness, the five bands, onsets, kick, chroma, timbre.
pub const GROUPS: usize = 10;

/// Columns of each group in [`Features::to_vec`].
const GROUP_COLUMNS: [std::ops::Range<usize>; GROUPS] =
    [0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 6..7, 7..8, 8..20, 20..32];

/// Bars quieter than this (dB) count as silence.
const SILENCE_DB: f32 = -50.0;

/// Window sizes (bars on each side) for change scores.
pub const SIDES: [usize; 3] = [1, 2, 4];

/// Longest phrase the search considers, in bars.
const MAX_PHRASE_BARS: usize = 48;

/// How likely a phrase is to last 1, 2, … bars (index 0 is 1 bar): the
/// first phrase of a track, the ones in between, and the last. Measured on
/// the sections of 87 reference tracks (mostly 16 bars, then 8); lengths
/// not listed get [`LENGTH_FLOOR`].
const FIRST_LENGTHS: [f64; 24] = [
    0.005, 0.066, 0.005, 0.025, 0.005, 0.005, 0.015, 0.167, 0.015, 0.025, 0.005, 0.005, 0.005,
    0.005, 0.025, 0.480, 0.066, 0.005, 0.005, 0.015, 0.005, 0.005, 0.005, 0.015,
];
const MIDDLE_LENGTHS: [f64; 24] = [
    0.001, 0.002, 0.001, 0.005, 0.001, 0.002, 0.001, 0.195, 0.001, 0.005, 0.001, 0.006, 0.002,
    0.011, 0.002, 0.685, 0.003, 0.019, 0.002, 0.006, 0.002, 0.005, 0.001, 0.025,
];
const LAST_LENGTHS: [f64; 24] = [
    0.005, 0.005, 0.005, 0.005, 0.005, 0.005, 0.005, 0.167, 0.005, 0.005, 0.005, 0.025, 0.005,
    0.005, 0.005, 0.702, 0.005, 0.005, 0.005, 0.005, 0.005, 0.005, 0.005, 0.005,
];
const LENGTH_FLOOR: f64 = 0.001;

/// Settings of the phrase search.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhraseSettings {
    /// Weight of each feature group in the change score.
    pub group_weights: [f64; GROUPS],
    /// Weight of each window size ([`SIDES`]) in the change score.
    pub side_weights: [f64; SIDES.len()],
    /// How much a bar's change score (standardised over the track) counts
    /// toward placing a boundary there.
    pub change: f64,
    /// Added to a boundary on a 4-, 8- and 16-bar line from the first
    /// downbeat (each line it is on counts).
    pub lines: [f64; 3],
    /// Cost of every boundary.
    pub cost: f64,
    /// Weight of the phrase-length prior (log probability).
    pub lengths: f64,
    /// Weight of each repetition measure ([`bar_repetition`]).
    pub repetition: [f64; REPETITION],
}

impl Default for PhraseSettings {
    /// Tuned with the labelling on half of 87 reference tracks
    /// (`examples/compare_sections --tune`), checked on the other half and
    /// on tracks with sections set by hand.
    fn default() -> Self {
        Self {
            group_weights: [1.5, 1.5, 0.0, 0.0, 0.25, 0.25, 0.25, 0.5, 0.25, 1.5],
            side_weights: [1.0, 1.25, 0.5],
            change: 2.5,
            lines: [0.0, 0.0, 0.0],
            cost: 2.0,
            lengths: 1.75,
            repetition: [0.75, 0.5, 1.25, 1.5],
        }
    }
}

/// How much the music changes at the start of each bar: the bars before
/// against the bars after, over several window sizes, per feature group.
/// Returned as `[side][group][bar]`, from columns standardised over the
/// track; bar 0 scores 0.
pub fn bar_changes(bars: &[Features]) -> Vec<Vec<Vec<f64>>> {
    let rows: Vec<Vec<f32>> = bars.iter().map(Features::to_vec).collect();
    let rows = standardise(&rows);
    SIDES
        .iter()
        .map(|&side| {
            GROUP_COLUMNS
                .iter()
                .map(|columns| {
                    (0..rows.len())
                        .map(|bar| {
                            if bar == 0 {
                                return 0.0;
                            }
                            let before = &rows[bar.saturating_sub(side)..bar];
                            let after = &rows[bar..(bar + side).min(rows.len())];
                            let d: f64 = columns
                                .clone()
                                .map(|c| (column_mean(before, c) - column_mean(after, c)).powi(2))
                                .sum();
                            (d / columns.len() as f64).sqrt()
                        })
                        .collect()
                })
                .collect()
        })
        .collect()
}

/// A track's bars, measured for the phrase search. Bars follow the grid's
/// downbeat. (In about a quarter of analysed tracks the reference phrases
/// all start on another beat of the bar; nothing measured here predicts
/// which, so the grid decides.)
pub struct PhraseInput {
    /// Beat index where each bar starts.
    bar_starts: Vec<usize>,
    /// [`bar_changes`] of those bars.
    changes: Vec<Vec<Vec<f64>>>,
    /// [`bar_repetition`] of those bars.
    repetition: Vec<Vec<f64>>,
    /// The bars' measurements ([`Features::to_vec`]), standardised over the
    /// track.
    standardised: Vec<Vec<f64>>,
    /// The first full bar with sound, where phrase lines count from.
    first_line: usize,
}

impl PhraseInput {
    /// `beats` from [`beat_features`]; `downbeat` is the index of a beat the
    /// grid calls beat 1.
    pub fn new(beats: &[Features], downbeat: usize) -> Self {
        let first = downbeat % 4;
        let mut bar_starts: Vec<usize> = (first..beats.len()).step_by(4).collect();
        if first > 0 {
            bar_starts.insert(0, 0);
        }
        let bars = bar_features(beats, &bar_starts);
        // Phrase lines count from the first full bar with sound: a partial
        // bar or silence before it belongs to the first phrase.
        let full = usize::from(first > 0);
        let first_line =
            (full..bars.len()).find(|&bar| bars[bar].loudness > SILENCE_DB).unwrap_or(full);
        Self {
            changes: bar_changes(&bars),
            repetition: bar_repetition(&bars),
            standardised: standardise(&bars.iter().map(Features::to_vec).collect::<Vec<_>>()),
            bar_starts,
            first_line,
        }
    }
}

/// Beats where phrases start, after the first phrase (which starts at the
/// beginning).
pub fn phrase_beats(input: &PhraseInput, settings: &PhraseSettings) -> Vec<usize> {
    phrase_changes(input, settings).into_iter().map(|(beat, _)| beat).collect()
}

/// Like [`phrase_beats`], each with how much the music changes there
/// (standardised over the track's bars: 0 is a usual bar, 2 a big change).
pub fn phrase_changes(input: &PhraseInput, settings: &PhraseSettings) -> Vec<(usize, f64)> {
    let (starts, score) = phrase_starts(input, settings);
    starts.into_iter().map(|bar| (input.bar_starts[bar], score[bar])).collect()
}

/// How much the music changes at the start of each bar, as the phrase
/// search sees it (standardised), with the bar's first beat.
pub fn bar_scores(input: &PhraseInput, settings: &PhraseSettings) -> Vec<(usize, f64)> {
    let (_, score) = phrase_starts(input, settings);
    input.bar_starts.iter().copied().zip(score).collect()
}

/// What a phrase is, by its role in the track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Label {
    Intro,
    /// Building up toward a chorus or drop.
    Up,
    /// The main, fullest part: a chorus or drop.
    Chorus,
    /// A quieter stretch between the main parts: a break or breakdown.
    Down,
    Outro,
    /// A build-up between two choruses that keeps their energy: half
    /// build-up, half drop.
    UpChorus,
    /// Between the intro and the build-up to the first chorus. Only found in
    /// styles that have it ([`Style`]).
    Verse,
}

/// A track's style: what its parts usually are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Intro, verse, build-up, drop.
    DrumAndBass,
    /// Any other: nothing is assumed.
    Other,
}

impl Style {
    /// By tempo, as most tracks have no genre.
    pub fn from_bpm(bpm: f64) -> Self {
        if (158.0..=182.0).contains(&bpm) { Self::DrumAndBass } else { Self::Other }
    }

    /// By the time of each beat, ascending.
    pub fn from_beats(times: impl IntoIterator<Item = f64>) -> Self {
        let times: Vec<f64> = times.into_iter().collect();
        let mut steps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
        steps.sort_by(f64::total_cmp);
        steps.get(steps.len() / 2).map_or(Self::Other, |step| Self::from_bpm(60.0 / step.max(1e-9)))
    }
}

/// One phrase of a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Phrase {
    /// The beat it starts at.
    pub start: usize,
    pub label: Label,
    /// How much the music changes there, as [`phrase_changes`] gives it.
    pub change: f64,
}

/// A track's phrases up to beat `end`, labelled, with what is usual in its
/// style.
pub fn phrases(
    input: &PhraseInput,
    end: usize,
    search: &PhraseSettings,
    labels: &LabelSettings,
    style: Style,
) -> Vec<Phrase> {
    let mut starts = vec![(0, 0.0)];
    starts.extend(phrase_changes(input, search));
    let beats: Vec<usize> = starts.iter().map(|s| s.0).collect();
    let labels = label_phrases(input, &beats, end, labels);
    let mut phrases: Vec<Phrase> =
        starts.into_iter().zip(labels).map(|((start, change), label)| Phrase { start, label, change }).collect();
    if style == Style::DrumAndBass {
        drum_and_bass(&mut phrases);
    }
    phrases
}

/// Bars of an intro that holds a build-up too, and of two build-ups that are
/// a verse and a build-up. (23: a phrase can begin a beat or two late.)
const LONG_INTRO: usize = 24;
const LONG_BUILD: usize = 23;

/// What leads to the first drop: a build-up, and before it a verse. Checked
/// on tracks with sections set by hand; the drops stay where they are.
fn drum_and_bass(phrases: &mut Vec<Phrase>) {
    let bars = |from: &Phrase, to: &Phrase| (to.start - from.start) / 4;
    let Some(drop) = phrases.iter().position(|p| p.label == Label::Chorus) else { return };
    if drop == 0 {
        return;
    }
    // A long intro straight into the drop: its end is the build-up.
    if phrases[..drop].iter().all(|p| p.label == Label::Intro)
        && bars(&phrases[0], &phrases[drop]) >= LONG_INTRO
    {
        let last = bars(&phrases[drop - 1], &phrases[drop]);
        if drop > 1 && last <= 17 {
            phrases[drop - 1].label = Label::Up;
        } else if last >= LONG_INTRO {
            let start = phrases[drop].start - 16 * 4;
            phrases.insert(drop, Phrase { start, label: Label::Up, change: 0.0 });
        }
        return;
    }
    // Two build-ups: the first is the verse.
    if drop >= 3
        && phrases[drop - 2..drop].iter().all(|p| p.label == Label::Up)
        && bars(&phrases[drop - 2], &phrases[drop]) >= LONG_BUILD
    {
        phrases[drop - 2].label = Label::Verse;
    }
}

/// Settings of the labelling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelSettings {
    /// Weight of each measurement column (loudness, the five bands, onsets,
    /// kick) in a phrase's energy.
    pub energy_weights: [f64; 8],
    /// Energy (standardised per track) from which a phrase is a chorus.
    pub chorus: f64,
    /// Energy below which a phrase is a break.
    pub down: f64,
    /// How much a kick (standardised) keeps a quiet phrase from being a
    /// break.
    pub kick: f64,
    /// How much being right before a chorus makes a phrase a build-up.
    pub before_chorus: f64,
    /// That counts only when the chorus has at least this much more energy:
    /// a build-up leads up to something bigger (in a track as loud all the
    /// way, a chorus before a chorus is a chorus too).
    pub rise: f64,
    /// …and only for a phrase at least this far above the chorus energy
    /// itself: one plainly as loud as the choruses around it. Lower, quiet
    /// risers before a drop turn into drops too.
    pub steady: f64,
    /// How much coming right after a chorus makes a phrase a break.
    pub after_chorus: f64,
    /// Energy below which the second phrase is still the intro.
    pub intro: f64,
    /// A chorus that leads into a build-up and then into a chorus with at
    /// least this much more energy is part of the build toward it (a loud
    /// verse), not a drop of its own. Infinite: never. 0.5 (checked on
    /// the reference and hand-marked tracks) turns only clear cases.
    pub lead_in: f64,
}

impl Default for LabelSettings {
    /// Tuned with the phrase search (see [`PhraseSettings::default`]). Sub
    /// bass weighs more and the low mids count against, so a loud build-up
    /// with no sub bass under it is no longer called a drop.
    fn default() -> Self {
        Self {
            energy_weights: [3.6875, 1.75, -0.5, -1.125, 0.25, 0.625, 0.4375, -0.25],
            chorus: -0.175,
            down: -1.01875,
            kick: 1.5,
            before_chorus: 0.5,
            rise: 0.0,
            steady: 0.45,
            after_chorus: 1.03125,
            intro: -0.3125,
            lead_in: 0.5,
        }
    }
}

/// Each phrase's mean measurements (loudness, the five bands, onsets,
/// kick; standardised over the track), for phrases starting at `starts`
/// (beat indices) up to `end`, as the labelling sees them.
pub fn phrase_measures(input: &PhraseInput, starts: &[usize], end: usize) -> Vec<[f64; 8]> {
    (0..starts.len())
        .map(|i| {
            let (a, b) = (starts[i], starts.get(i + 1).copied().unwrap_or(end));
            let rows: Vec<&Vec<f64>> = input
                .bar_starts
                .iter()
                .zip(&input.standardised)
                .filter(|(s, _)| **s >= a && **s < b.max(a + 1))
                .map(|(_, row)| row)
                .collect();
            let mut out = [0.0; 8];
            for row in &rows {
                for (o, x) in out.iter_mut().zip(row.iter()) {
                    *o += x / rows.len() as f64;
                }
            }
            out
        })
        .collect()
}

/// Labels for phrases starting at `starts` (beat indices, ascending, the
/// first at the track's start), up to `end` (beat index; the phrases
/// after the last start run to it).
pub fn label_phrases(
    input: &PhraseInput,
    starts: &[usize],
    end: usize,
    settings: &LabelSettings,
) -> Vec<Label> {
    let n = starts.len();
    let weight: f64 = settings.energy_weights.iter().sum::<f64>().max(1e-9);
    // Each phrase's energy and kick, from the bars it holds.
    let measured: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let (a, b) = (starts[i], starts.get(i + 1).copied().unwrap_or(end));
            let bars: Vec<&Vec<f64>> = input
                .bar_starts
                .iter()
                .zip(&input.standardised)
                .filter(|(s, _)| **s >= a && **s < b.max(a + 1))
                .map(|(_, row)| row)
                .collect();
            if bars.is_empty() {
                return (0.0, 0.0);
            }
            let count = bars.len() as f64;
            let energy = bars
                .iter()
                .map(|row| {
                    row.iter().zip(&settings.energy_weights).map(|(x, w)| x * w).sum::<f64>()
                })
                .sum::<f64>()
                / (count * weight);
            let kick = bars.iter().map(|row| row[7]).sum::<f64>() / count;
            (energy, kick)
        })
        .collect();
    let is_chorus = |i: usize| measured.get(i).is_some_and(|m| m.0 >= settings.chorus);
    let mut labels: Vec<Label> = (0..n)
        .map(|i| {
            if i == 0 {
                return Label::Intro;
            }
            if i == n - 1 {
                return Label::Outro;
            }
            let (energy, kick) = measured[i];
            if i == 1 && energy < settings.intro {
                return Label::Intro;
            }
            let chorus = energy - settings.chorus;
            let after = if i > 0 && is_chorus(i - 1) { settings.after_chorus } else { 0.0 };
            let down = settings.down - energy - settings.kick * kick + after;
            let rises = measured.get(i + 1).is_some_and(|m| m.0 - energy >= settings.rise);
            let steady = energy - settings.chorus >= settings.steady;
            let up = if is_chorus(i + 1) && (rises || !steady) {
                settings.before_chorus
            } else {
                0.0
            };
            if chorus >= down.max(up) {
                Label::Chorus
            } else if down > up {
                Label::Down
            } else {
                Label::Up
            }
        })
        .collect();
    // A chorus, then a build-up, then a clearly bigger chorus: the first is
    // part of the way up.
    for i in (1..n.saturating_sub(2)).rev() {
        if labels[i] == Label::Chorus
            && labels[i + 1] == Label::Up
            && labels[i + 2] == Label::Chorus
            && measured[i + 2].0 - measured[i].0 >= settings.lead_in
        {
            labels[i] = Label::Up;
        }
    }
    // Then a build-up between two choruses, as loud as a chorus: both at
    // once.
    for i in 1..n.saturating_sub(1) {
        if labels[i] == Label::Up
            && labels[i - 1] == Label::Chorus
            && labels[i + 1] == Label::Chorus
            && measured[i].0 >= settings.chorus
        {
            labels[i] = Label::UpChorus;
        }
    }
    labels
}

/// Windows (bars) of the repetition measures: checkerboard sizes, then
/// context window sizes.
const CHECKERBOARD: [usize; 2] = [4, 8];
const CONTEXT: [usize; 2] = [2, 4];
/// Number of repetition measures.
pub const REPETITION: usize = CHECKERBOARD.len() + CONTEXT.len();

/// Measures from the bars' self-similarity, per bar (`[measure][bar]`):
/// - checkerboard (Foote): how alike the bars within the blocks before and
///   after a bar are, against how alike they are across it; high between
///   two steady stretches, low inside a build-up;
/// - context: how differently the bars before and after a bar resemble the
///   rest of the track (a chorus bar resembles the other choruses).
pub fn bar_repetition(bars: &[Features]) -> Vec<Vec<f64>> {
    let n = bars.len();
    let rows = standardise(&bars.iter().map(Features::to_vec).collect::<Vec<_>>());
    // Each group counts the same, however many columns it has.
    let scale: Vec<f64> = GROUP_COLUMNS
        .iter()
        .flat_map(|cols| std::iter::repeat_n(1.0 / (cols.len() as f64).sqrt(), cols.len()))
        .collect();
    let distance = |a: &[f64], b: &[f64]| -> f64 {
        a.iter().zip(b).zip(&scale).map(|((x, y), s)| ((x - y) * s).powi(2)).sum::<f64>().sqrt()
    };
    let mut d = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in i + 1..n {
            d[i][j] = distance(&rows[i], &rows[j]);
            d[j][i] = d[i][j];
        }
    }
    let mut all: Vec<f64> = (0..n).flat_map(|i| d[i][i + 1..].to_vec()).collect();
    all.sort_by(f64::total_cmp);
    let median = all.get(all.len() / 2).copied().unwrap_or(1.0).max(1e-9);
    let similar: Vec<Vec<f64>> =
        d.iter().map(|row| row.iter().map(|x| (-x / median).exp()).collect()).collect();

    let block_mean = |a: std::ops::Range<usize>, b: std::ops::Range<usize>| {
        let count = (a.len() * b.len()).max(1) as f64;
        a.flat_map(|i| b.clone().map(move |j| (i, j))).map(|(i, j)| similar[i][j]).sum::<f64>()
            / count
    };
    let mut out = Vec::with_capacity(REPETITION);
    for &k in &CHECKERBOARD {
        out.push(
            (0..n)
                .map(|i| {
                    if i == 0 {
                        return 0.0;
                    }
                    let before = i.saturating_sub(k)..i;
                    let after = i..(i + k).min(n);
                    let within = (block_mean(before.clone(), before.clone())
                        + block_mean(after.clone(), after.clone()))
                        / 2.0;
                    within - block_mean(before, after)
                })
                .collect(),
        );
    }
    for &k in &CONTEXT {
        out.push(
            (0..n)
                .map(|i| {
                    if i == 0 {
                        return 0.0;
                    }
                    let (before, after) = (i.saturating_sub(k)..i, i..(i + k).min(n));
                    let profile = |r: std::ops::Range<usize>| -> Vec<f64> {
                        let len = r.len().max(1) as f64;
                        (0..n)
                            .map(|j| r.clone().map(|i| similar[i][j]).sum::<f64>() / len)
                            .collect()
                    };
                    let (a, b) = (profile(before), profile(after));
                    (a.iter().zip(&b).map(|(x, y)| (x - y).powi(2)).sum::<f64>() / n as f64).sqrt()
                })
                .collect(),
        );
    }
    out
}

/// Bars where phrases start (after the first, which starts at bar 0), and
/// every bar's change score (standardised).
fn phrase_starts(input: &PhraseInput, settings: &PhraseSettings) -> (Vec<usize>, Vec<f64>) {
    let (changes, first_line) = (&input.changes, input.first_line);
    let bars = input.bar_starts.len();
    if bars < 2 {
        return (Vec::new(), vec![0.0; bars]);
    }
    // The change score per bar, standardised over the track.
    let mut score = vec![0.0; bars];
    for (by_group, side_weight) in changes.iter().zip(settings.side_weights) {
        for (values, group_weight) in by_group.iter().zip(settings.group_weights) {
            for (s, v) in score.iter_mut().zip(values) {
                *s += side_weight * group_weight * v;
            }
        }
    }
    // Standardised, then the repetition measures (standardised too) added.
    let (mean, sd) = mean_sd(&score[1..]);
    for s in &mut score[1..] {
        *s = (*s - mean) / sd;
    }
    for (values, weight) in input.repetition.iter().zip(settings.repetition) {
        let (mean, sd) = mean_sd(&values[1..]);
        for (s, v) in score.iter_mut().zip(values).skip(1) {
            *s += weight * (v - mean) / sd;
        }
    }
    let (mean, sd) = mean_sd(&score[1..]);
    for s in &mut score[1..] {
        *s = (*s - mean) / sd;
    }
    let gain = |bar: usize| {
        let mut g = settings.change * score[bar] - settings.cost;
        if let Some(offset) = bar.checked_sub(first_line) {
            for (n, bonus) in [4, 8, 16].iter().zip(settings.lines) {
                if offset % n == 0 {
                    g += bonus;
                }
            }
        }
        g
    };
    let prior = |table: &[f64; 24], len: usize| {
        settings.lengths
            * table.get(len - 1).copied().unwrap_or(LENGTH_FLOOR).max(LENGTH_FLOOR).ln()
    };

    // best[j]: the best score of phrases covering bars 0..j with a phrase
    // starting at j; from[j]: where the phrase before it started.
    let mut best = vec![f64::NEG_INFINITY; bars + 1];
    let mut from = vec![0usize; bars + 1];
    best[0] = 0.0;
    for j in 1..=bars {
        let at_end = j == bars;
        // Beats before the first full bar with sound belong to the first
        // phrase, which can't end there.
        if j <= first_line && !at_end {
            continue;
        }
        let here = if at_end { 0.0 } else { gain(j) };
        for len in 1..=MAX_PHRASE_BARS.min(j) {
            let i = j - len;
            if best[i] == f64::NEG_INFINITY {
                continue;
            }
            let table = match (i == 0, at_end) {
                (true, _) => &FIRST_LENGTHS,
                (false, true) => &LAST_LENGTHS,
                (false, false) => &MIDDLE_LENGTHS,
            };
            let total = best[i] + prior(table, len) + here;
            if total > best[j] {
                best[j] = total;
                from[j] = i;
            }
        }
    }
    let mut starts = Vec::new();
    let mut j = from[bars];
    while j > 0 {
        starts.push(j);
        j = from[j];
    }
    starts.reverse();
    (starts, score)
}

fn mean_sd(values: &[f64]) -> (f64, f64) {
    let n = values.len().max(1) as f64;
    let mean = values.iter().sum::<f64>() / n;
    let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
    (mean, sd.max(1e-9))
}

/// How much the music changes at each beat: the `side` beats before
/// against the `side` beats from it on, all columns standardised over the
/// track. Beat 0 scores 0.
pub fn beat_changes(beats: &[Features], side: usize) -> Vec<f64> {
    let rows: Vec<Vec<f32>> = beats.iter().map(Features::to_vec).collect();
    let rows = standardise(&rows);
    let Some(width) = rows.first().map(Vec::len) else { return Vec::new() };
    // Running sums make each window's mean O(width).
    let mut sums = vec![vec![0.0; width]; rows.len() + 1];
    for (i, row) in rows.iter().enumerate() {
        for c in 0..width {
            sums[i + 1][c] = sums[i][c] + row[c];
        }
    }
    let mean = |a: usize, b: usize, c: usize| (sums[b][c] - sums[a][c]) / (b - a).max(1) as f64;
    (0..rows.len())
        .map(|i| {
            if i == 0 {
                return 0.0;
            }
            let (a, b) = (i.saturating_sub(side), (i + side).min(rows.len()));
            let d: f64 = (0..width).map(|c| (mean(a, i, c) - mean(i, b, c)).powi(2)).sum();
            (d / width as f64).sqrt()
        })
        .collect()
}

/// Columns standardised to mean 0 and deviation 1 over the rows.
fn standardise(rows: &[Vec<f32>]) -> Vec<Vec<f64>> {
    let Some(width) = rows.first().map(Vec::len) else { return Vec::new() };
    let n = rows.len() as f64;
    let means: Vec<f64> =
        (0..width).map(|c| rows.iter().map(|r| f64::from(r[c])).sum::<f64>() / n).collect();
    let sds: Vec<f64> = (0..width)
        .map(|c| {
            let var = rows.iter().map(|r| (f64::from(r[c]) - means[c]).powi(2)).sum::<f64>() / n;
            var.sqrt().max(1e-9)
        })
        .collect();
    rows.iter()
        .map(|r| (0..width).map(|c| (f64::from(r[c]) - means[c]) / sds[c]).collect())
        .collect()
}

fn column_mean(rows: &[Vec<f64>], column: usize) -> f64 {
    rows.iter().map(|r| r[column]).sum::<f64>() / rows.len().max(1) as f64
}

/// The first frame whose centre is at or after `time`.
fn frames_from(time: f64, rate: u32) -> usize {
    let centre = time * f64::from(rate) - (FFT_SIZE / 2) as f64;
    (centre / HOP as f64).ceil().max(0.0) as usize
}

fn db(power: f64) -> f64 {
    10.0 * power.max(FLOOR).log10()
}

fn frames(mono: &[f32], rate: u32) -> Vec<Frame> {
    let bin_hz = f64::from(rate) / FFT_SIZE as f64;
    let bins = FFT_SIZE / 2 + 1;
    let band_of: Vec<usize> = (0..bins)
        .map(|k| BAND_EDGES_HZ.iter().position(|&edge| k as f64 * bin_hz < edge).unwrap_or(4))
        .collect();
    let mel = mel_filters(bin_hz, bins);
    let chroma_bins: Vec<(usize, usize, f64)> = (1..bins)
        .filter_map(|k| {
            let hz = k as f64 * bin_hz;
            if !(CHROMA_LOW_HZ..=CHROMA_HIGH_HZ).contains(&hz) {
                return None;
            }
            let midi = 69.0 + 12.0 * (hz / 440.0).log2();
            let nearest = midi.round();
            let weight = (std::f64::consts::PI * (midi - nearest)).cos().powi(2);
            Some((k, (nearest as i64).rem_euclid(12) as usize, weight))
        })
        .collect();
    // Power normalised so a full-scale sine is 0 dB: a Hann-windowed sine
    // of amplitude A puts 3·A²·N²/32 into the positive bins.
    let scale = 32.0 / (3.0 * FFT_SIZE as f64 * FFT_SIZE as f64);

    let mut out = Vec::with_capacity(mono.len() / HOP + 1);
    for_each_frame(mono, FFT_SIZE, HOP, |_, magnitudes| {
        let power: Vec<f64> = magnitudes.iter().map(|&m| f64::from(m).powi(2) * scale).collect();
        let mut bands = [0.0; 5];
        for (p, &band) in power.iter().zip(&band_of) {
            bands[band] += p;
        }
        let mut mel_db = [0.0; MEL_BANDS];
        for (slot, filter) in mel_db.iter_mut().zip(&mel) {
            let energy: f64 = filter.iter().map(|&(k, w)| power[k] * w).sum();
            *slot = db(energy);
        }
        let mut chroma = [0.0; 12];
        for &(k, class, weight) in &chroma_bins {
            chroma[class] += power[k] * weight;
        }
        out.push(Frame { power: power.iter().sum(), bands, mel: mel_db, chroma });
    });
    out
}

/// Triangular mel filters as (bin, weight) lists.
fn mel_filters(bin_hz: f64, bins: usize) -> Vec<Vec<(usize, f64)>> {
    let to_mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
    let to_hz = |mel: f64| 700.0 * (10f64.powf(mel / 2595.0) - 1.0);
    let (low, high) = (to_mel(MEL_LOW_HZ), to_mel(MEL_HIGH_HZ));
    let edges: Vec<f64> = (0..MEL_BANDS + 2)
        .map(|i| to_hz(low + (high - low) * i as f64 / (MEL_BANDS + 1) as f64))
        .collect();
    (0..MEL_BANDS)
        .map(|b| {
            let (left, centre, right) = (edges[b], edges[b + 1], edges[b + 2]);
            let filter: Vec<(usize, f64)> = (0..bins)
                .filter_map(|k| {
                    let hz = k as f64 * bin_hz;
                    let w = if hz <= left || hz >= right {
                        0.0
                    } else if hz <= centre {
                        (hz - left) / (centre - left)
                    } else {
                        (right - hz) / (right - centre)
                    };
                    (w > 0.0).then_some((k, w))
                })
                .collect();
            // Bands narrower than a bin: the nearest bin.
            if filter.is_empty() {
                vec![(((centre / bin_hz).round() as usize).min(bins - 1), 1.0)]
            } else {
                filter
            }
        })
        .collect()
}

/// DCT-II of the log mel spectrum (orthonormal), the first `TIMBRE + 1`
/// coefficients.
fn dct(mel: &[f64; MEL_BANDS]) -> [f64; TIMBRE + 1] {
    let n = MEL_BANDS as f64;
    std::array::from_fn(|k| {
        let sum: f64 = mel
            .iter()
            .enumerate()
            .map(|(i, &x)| x * (std::f64::consts::PI * k as f64 * (i as f64 + 0.5) / n).cos())
            .sum();
        sum * if k == 0 { (1.0 / n).sqrt() } else { (2.0 / n).sqrt() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    /// Phrases starting at these bars.
    fn at_bars(list: &[(usize, Label)]) -> Vec<Phrase> {
        list.iter().map(|&(bar, label)| Phrase { start: bar * 4, label, change: 1.0 }).collect()
    }

    #[test]
    fn drum_and_bass_has_a_build_up_and_a_verse() {
        use Label::{Chorus, Down, Intro, Up, Verse};
        let check = |before: &[(usize, Label)], after: &[(usize, Label)]| {
            let mut phrases = at_bars(before);
            drum_and_bass(&mut phrases);
            let now: Vec<_> = phrases.iter().map(|p| (p.start / 4, p.label)).collect();
            assert_eq!(now, after);
        };
        // The second half of the intro, or a part of its own.
        check(&[(0, Intro), (16, Intro), (32, Chorus)], &[(0, Intro), (16, Up), (32, Chorus)]);
        check(&[(0, Intro), (34, Chorus)], &[(0, Intro), (18, Up), (34, Chorus)]);
        // Only before the first drop.
        check(
            &[(0, Intro), (16, Up), (32, Up), (48, Chorus), (64, Up), (80, Up), (96, Chorus)],
            &[(0, Intro), (16, Verse), (32, Up), (48, Chorus), (64, Up), (80, Up), (96, Chorus)],
        );
        // Nothing to add.
        for same in [
            &[(0, Intro), (16, Chorus)][..],
            &[(0, Intro), (16, Up), (32, Chorus)],
            &[(0, Intro), (16, Down), (32, Chorus)],
            &[(0, Intro), (8, Up), (16, Up), (24, Chorus)],
            &[(0, Chorus), (16, Up)],
            &[(0, Intro), (16, Down)],
        ] {
            check(same, same);
        }
    }

    #[test]
    fn only_fast_tracks_are_drum_and_bass() {
        for (bpm, style) in [
            (124.0, Style::Other),
            (150.0, Style::Other),
            (174.0, Style::DrumAndBass),
            (200.0, Style::Other),
        ] {
            assert_eq!(Style::from_beats((0..64).map(|i| f64::from(i) * 60.0 / bpm)), style, "{bpm}");
        }
        assert_eq!(Style::from_beats([]), Style::Other);
    }

    /// Other styles get what the search and the labelling give, unchanged.
    #[test]
    fn other_styles_stay_as_they_are() {
        let samples = signal(90.0, 440.0, 124.0, true);
        let times: Vec<f64> = (0..180).map(|i| f64::from(i) * 60.0 / 124.0).collect();
        let input = PhraseInput::new(&beat_features(&samples, RATE, &times), 0);
        let (search, label) = (PhraseSettings::default(), LabelSettings::default());
        let found = phrases(&input, times.len(), &search, &label, Style::from_beats(times.iter().copied()));
        let mut starts = vec![0];
        starts.extend(phrase_beats(&input, &search));
        let labels = label_phrases(&input, &starts, times.len(), &label);
        let plain: Vec<_> = starts.into_iter().zip(labels).collect();
        assert_eq!(found.iter().map(|p| (p.start, p.label)).collect::<Vec<_>>(), plain);
    }

    /// Stereo test signal: `seconds` of silence, then a sine at `hz` with a
    /// short bass thump on every beat of `bpm`.
    fn signal(seconds: f64, hz: f64, bpm: f64, kicks: bool) -> Vec<f32> {
        let frames = (seconds * f64::from(RATE)) as usize;
        let beat = 60.0 / bpm;
        (0..frames)
            .flat_map(|i| {
                let t = i as f64 / f64::from(RATE);
                let since = t % beat;
                let kick = if kicks && since < 0.08 {
                    (std::f64::consts::TAU * 55.0 * t).sin() * (1.0 - since / 0.08)
                } else {
                    0.0
                };
                let x = (0.3 * (std::f64::consts::TAU * hz * t).sin() + 0.6 * kick) as f32;
                [x, x]
            })
            .collect()
    }

    #[test]
    fn pitch_kick_and_level_show_up_per_beat() {
        let bpm = 120.0;
        let beats: Vec<f64> = (0..16).map(|i| f64::from(i) * 0.5).collect();
        // A (440 Hz) with kicks, then the same without.
        let with = beat_features(&signal(8.0, 440.0, bpm, true), RATE, &beats);
        let without = beat_features(&signal(8.0, 440.0, bpm, false), RATE, &beats);
        assert_eq!(with.len(), 16);
        let middle = with[8];
        let a = 9;
        assert!(middle.chroma[a] > 0.8, "chroma {:?}", middle.chroma);
        assert!(middle.kick > without[8].kick + 10.0, "{} vs {}", middle.kick, without[8].kick);
        assert!(middle.bands[0] > without[8].bands[0] + 20.0);
        // A 0.3 sine is about −10.5 dB.
        assert!((without[8].loudness + 10.5).abs() < 1.5, "{}", without[8].loudness);

        let bars = bar_features(&with, &[0, 4, 8, 12]);
        assert_eq!(bars.len(), 4);
        assert!((bars[2].chroma.iter().sum::<f32>() - 1.0).abs() < 1e-3);
    }

    /// Bars that sound one way for 16 bars, then another for 8, and so on:
    /// phrases start where the sound changes.
    #[test]
    fn phrases_start_where_the_sound_changes() {
        let lengths = [16, 8, 16, 8, 16];
        let mut beats = Vec::new();
        for (part, bars) in lengths.iter().enumerate() {
            let loud = part % 2 == 0;
            for _ in 0..bars * 4 {
                beats.push(Features {
                    loudness: if loud { -6.0 } else { -14.0 },
                    bands: if loud {
                        [-10.0, -12.0, -15.0, -18.0, -22.0]
                    } else {
                        [-40.0, -30.0, -16.0, -18.0, -30.0]
                    },
                    onset: if loud { 3.0 } else { 1.0 },
                    kick: if loud { 12.0 } else { 0.0 },
                    chroma: std::array::from_fn(|c| if c == part % 12 { 0.5 } else { 0.5 / 11.0 }),
                    timbre: std::array::from_fn(|k| if loud { k as f32 } else { -(k as f32) }),
                });
            }
        }
        let input = PhraseInput::new(&beats, 0);
        let found = phrase_beats(&input, &PhraseSettings::default());
        // Every change of sound is found (bars 16, 24, 40, 48 → beats).
        for bar in [16, 24, 40, 48] {
            assert!(found.contains(&(bar * 4)), "bar {bar} missing from {found:?}");
        }
        // And phrases stay whole bars.
        assert!(found.iter().all(|b| b % 4 == 0));
    }

    /// A track that is quiet, builds, drops, breaks and drops again before a
    /// quiet end, in 8-bar phrases.
    #[test]
    fn phrases_are_labelled_by_energy_and_place() {
        // Loudness (dB) of each 8-bar phrase.
        let levels = [-24.0, -14.0, -6.0, -6.0, -20.0, -14.0, -6.0, -24.0];
        let mut beats = Vec::new();
        for level in levels {
            for _ in 0..32 {
                let band = |offset: f32| level + offset;
                beats.push(Features {
                    loudness: level,
                    bands: [band(-4.0), band(-6.0), band(-9.0), band(-12.0), band(-16.0)],
                    onset: (level + 30.0) / 8.0,
                    kick: if level > -10.0 { 12.0 } else { 0.0 },
                    chroma: [1.0 / 12.0; 12],
                    timbre: [0.0; TIMBRE],
                });
            }
        }
        let input = PhraseInput::new(&beats, 0);
        let starts: Vec<usize> = (0..levels.len()).map(|i| i * 32).collect();
        let labels = label_phrases(&input, &starts, beats.len(), &LabelSettings::default());
        use Label::{Chorus, Down, Intro, Outro, Up};
        assert_eq!(labels, [Intro, Up, Chorus, Chorus, Down, Up, Chorus, Outro]);
    }

    #[test]
    fn empty_input_gives_no_beats() {
        assert!(beat_features(&[], RATE, &[]).is_empty());
        let beats = beat_features(&[], RATE, &[0.0, 0.5]);
        assert_eq!(beats.len(), 2);
    }
}
