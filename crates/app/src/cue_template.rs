//! Cue templates: where a track's hot and memory cues go, told by its
//! sections ("C at the start of the first drop, B 32 beats before it"), and
//! learning one from tracks that have their cues.

use crate::deck::HOT_CUES;
use crate::lang::{Text, tr};
use crate::sections::{Section, SectionKind};
use std::collections::HashMap;

/// A rule's `slot` when it sets memory cues.
pub const MEMORY: u8 = u8::MAX;

/// Where one hot cue goes, or a memory cue (or several).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rule {
    /// The hot cue: A = 0; or [`MEMORY`].
    pub slot: u8,
    /// Beats after the place below; before it when negative.
    pub beats: i32,
    pub edge: Edge,
    pub pick: Pick,
    pub part: Part,
    /// Sections of this kind in a row count as one.
    pub together: bool,
    /// A hot cue's colour.
    pub color: [u8; 3],
    /// A memory cue's colour; `None`: without one.
    pub memory_color: Option<[u8; 3]>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            slot: 0,
            beats: 0,
            edge: Edge::Start,
            pick: Pick::First,
            part: Part::Drop,
            together: true,
            color: DEFAULT_COLOR,
            memory_color: None,
        }
    }
}

/// A new hot cue's colour, as set on the decks.
pub const DEFAULT_COLOR: [u8; 3] = [40, 200, 80];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Start,
    End,
}

impl Edge {
    pub const ALL: [Self; 2] = [Self::Start, Self::End];

    pub fn label(self) -> Text {
        match self {
            Self::Start => tr("start"),
            Self::End => tr("end"),
        }
    }
}

/// Which of the sections of a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    First,
    Second,
    Third,
    SecondLast,
    Last,
    /// Each of them: for memory cues.
    Every,
}

impl Pick {
    /// The ones that are a single place.
    pub const ONE: [Self; 5] = [Self::First, Self::Second, Self::Third, Self::SecondLast, Self::Last];
    pub const ALL: [Self; 6] =
        [Self::First, Self::Second, Self::Third, Self::SecondLast, Self::Last, Self::Every];

    pub fn label(self) -> Text {
        match self {
            Self::First => tr("first"),
            Self::Second => tr("second"),
            Self::Third => tr("third"),
            Self::SecondLast => tr("second last"),
            Self::Last => tr("last"),
            Self::Every => tr("every"),
        }
    }

    /// The one meant (the first for `Every`).
    fn of<T: Copy>(self, all: &[T]) -> Option<T> {
        match self {
            Self::First | Self::Every => all.first(),
            Self::Second => all.get(1),
            Self::Third => all.get(2),
            Self::SecondLast => all.len().checked_sub(2).and_then(|i| all.get(i)),
            Self::Last => all.last(),
        }
        .copied()
    }
}

/// The kind of section a place is told by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// The whole track, whatever its sections.
    Track,
    Intro,
    BuildUp,
    /// A drop, or the chorus of a vocal track.
    Drop,
    Break,
    Outro,
    Verse,
    Bridge,
    /// A section, whatever its kind.
    Any,
}

impl Part {
    pub const ALL: [Self; 9] = [
        Self::Drop,
        Self::BuildUp,
        Self::Break,
        Self::Intro,
        Self::Outro,
        Self::Verse,
        Self::Bridge,
        Self::Any,
        Self::Track,
    ];

    pub fn label(self) -> Text {
        match self {
            Self::Track => tr("Whole track"),
            Self::Intro => tr("Intro"),
            Self::BuildUp => tr("Build-up"),
            Self::Drop => tr("Drop / chorus"),
            Self::Break => tr("Break"),
            Self::Outro => tr("Outro"),
            Self::Verse => tr("Verse"),
            Self::Bridge => tr("Bridge"),
            Self::Any => tr("Any section"),
        }
    }

    fn is(self, kind: SectionKind) -> bool {
        match self {
            Self::Track | Self::Any => true,
            Self::Intro => kind == SectionKind::Intro,
            Self::BuildUp => matches!(kind, SectionKind::BuildUp | SectionKind::BuildDrop),
            Self::Drop => matches!(kind, SectionKind::Drop | SectionKind::Chorus),
            Self::Break => kind == SectionKind::Break,
            Self::Outro => kind == SectionKind::Outro,
            Self::Verse => matches!(kind, SectionKind::Verse(_)),
            Self::Bridge => kind == SectionKind::Bridge,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Template {
    pub name: String,
    /// Hot cues already on the template's pads are replaced, and all memory
    /// cues when it sets any (loops stay); off, only empty pads get one, and
    /// memory cues are added to those there.
    pub replace: bool,
    /// A Build/Drop right before a drop is part of that drop.
    pub build_drop: bool,
    pub rules: Vec<Rule>,
}

/// A cue a template sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// The hot cue; `None`: a memory cue.
    pub slot: Option<usize>,
    pub seconds: f64,
    /// `None`: a memory cue without one.
    pub color: Option<[u8; 3]>,
}

impl Template {
    /// What there is before any is made: 128 and 64 beats before the first
    /// drop, the drop (with a Build/Drop leading into it), and 64 beats
    /// before its end.
    pub fn defaults() -> Vec<Self> {
        let rule = |slot, beats, edge| Rule { slot, beats, edge, ..Rule::default() };
        vec![Self {
            name: "DnB from drop".into(),
            replace: false,
            build_drop: true,
            rules: vec![
                rule(0, -128, Edge::Start),
                rule(1, -64, Edge::Start),
                rule(2, 0, Edge::Start),
                rule(3, -64, Edge::End),
            ],
        }]
    }

    /// One to try things on: up to the first drop in steps of 32 beats, then
    /// the last drop.
    #[cfg(test)]
    pub fn sample() -> Self {
        let rule = |slot, beats, pick, edge| Rule { slot, beats, pick, edge, ..Rule::default() };
        let rules = vec![
            rule(0, -64, Pick::First, Edge::Start),
            rule(1, -32, Pick::First, Edge::Start),
            rule(2, 0, Pick::First, Edge::Start),
            rule(3, 0, Pick::Last, Edge::Start),
            rule(4, -32, Pick::Last, Edge::End),
        ];
        Self { name: "Sample".into(), rules, ..Self::default() }
    }

    /// The sections its rules go by.
    pub fn sections(&self, sections: &[Section]) -> Vec<Section> {
        if self.build_drop { join_build_drops(sections) } else { sections.to_vec() }
    }

    /// Where the cues go in a track. A rule whose section the track
    /// doesn't have, or whose place is outside of it, sets none; nor does
    /// one on the same beat as a rule before it (the last drop when there
    /// is only one). A memory cue can be where a hot cue is.
    pub fn place(&self, sections: &[Section], beats: &[(f64, u16)]) -> Vec<Placed> {
        let sections = &self.sections(sections);
        let mut placed: Vec<(i64, Placed)> = Vec::new();
        for rule in &self.rules {
            let slot = (!rule.is_memory()).then_some(usize::from(rule.slot));
            if slot.is_some_and(|s| s >= HOT_CUES) {
                continue;
            }
            for (_, meant) in rule.beats_in(sections, beats) {
                let Some((beat, seconds)) = landing(beats, meant) else { continue };
                let taken = placed.iter().any(|(b, p)| match slot {
                    Some(_) => p.slot == slot || (p.slot.is_some() && *b == beat),
                    None => p.slot.is_none() && *b == beat,
                });
                if !taken {
                    placed.push((beat, Placed { slot, seconds, color: rule.cue_color() }));
                }
            }
        }
        placed.into_iter().map(|(_, p)| p).collect()
    }
}

/// `sections` with each Build/Drop (or several) that leads into a drop
/// joined to it.
fn join_build_drops(sections: &[Section]) -> Vec<Section> {
    let mut joined: Vec<Section> = Vec::with_capacity(sections.len());
    for section in sections {
        let mut section = section.clone();
        if Part::Drop.is(section.kind) {
            while let Some(before) = joined.pop_if(|s| s.kind == SectionKind::BuildDrop) {
                section.start = before.start;
            }
        }
        joined.push(section);
    }
    joined
}

/// The place in a track a rule counts its beats from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Anchor {
    part: Part,
    pick: Pick,
    edge: Edge,
    together: bool,
}

impl Rule {
    pub fn is_memory(&self) -> bool {
        self.slot == MEMORY
    }

    /// The colour of the cues it sets; `None`: memory cues without one.
    pub fn cue_color(&self) -> Option<[u8; 3]> {
        if self.is_memory() { self.memory_color } else { Some(self.color) }
    }

    /// The beat it counts from, and the one its cue goes on (which can be
    /// outside of the track); several for `Pick::Every`.
    pub fn beats_in(&self, sections: &[Section], beats: &[(f64, u16)]) -> Vec<(i64, i64)> {
        let mut anchor = self.anchor();
        if !self.is_memory() && anchor.pick == Pick::Every {
            anchor.pick = Pick::First;
        }
        let from = anchor.beats(sections, beats);
        from.into_iter().map(|from| (from, from + i64::from(self.beats))).collect()
    }

    /// At the start of section `index` of a track: told as the last of its
    /// kind when it is that and not the first too. `None` for one there is
    /// no telling for (the fourth of six).
    pub fn at_section(sections: &[Section], index: usize, slot: u8) -> Option<Self> {
        let kind = sections.get(index)?.kind;
        let part = Part::ALL.into_iter().find(|p| p.is(kind))?;
        let start = sections[index].start;
        [true, false].into_iter().find_map(|together| {
            let blocks = blocks(sections, part, together);
            [Pick::First, Pick::Last, Pick::Second, Pick::SecondLast, Pick::Third]
                .into_iter()
                .find(|pick| pick.of(&blocks).is_some_and(|b| b.0 == start))
                .map(|pick| Self { slot, part, pick, together, ..Self::default() })
        })
    }

    fn anchor(&self) -> Anchor {
        // Sections of any kind in a row are the whole track: never as one.
        let together = self.together && self.part != Part::Any;
        Anchor { part: self.part, pick: self.pick, edge: self.edge, together }
    }
}

impl Anchor {
    /// The beats it is on: one, or with `Pick::Every` any number.
    fn beats(self, sections: &[Section], beats: &[(f64, u16)]) -> Vec<i64> {
        if self.pick != Pick::Every || self.part == Part::Track {
            return self.beat(sections, beats).into_iter().collect();
        }
        let edge = |b: (f64, f64)| if self.edge == Edge::Start { b.0 } else { b.1 };
        let blocks = blocks(sections, self.part, self.together);
        blocks.into_iter().filter_map(|b| beat_at(beats, edge(b))).collect()
    }

    /// The beat it is on, counted from the first of `beats`.
    fn beat(self, sections: &[Section], beats: &[(f64, u16)]) -> Option<i64> {
        if self.part == Part::Track {
            let end = i64::try_from(beats.len()).ok().filter(|&n| n > 0)?;
            return Some(if self.edge == Edge::Start { 0 } else { end });
        }
        let (start, end) = self.pick.of(&blocks(sections, self.part, self.together))?;
        beat_at(beats, if self.edge == Edge::Start { start } else { end })
    }
}

/// Where the sections of a kind start and end; ones in a row are one when
/// `together`.
fn blocks(sections: &[Section], part: Part, together: bool) -> Vec<(f64, f64)> {
    let mut blocks: Vec<(f64, f64)> = Vec::new();
    let mut before = false;
    for section in sections {
        let is = part.is(section.kind);
        match blocks.last_mut() {
            Some(last) if is && before && together => last.1 = section.end,
            _ if is => blocks.push((section.start, section.end)),
            _ => {}
        }
        before = is;
    }
    blocks
}

/// How far (beats) before a track a cue may fall and still get a place.
const BEFORE_START: i64 = 4;

/// The beat a cue meant for `beat` goes on, and its time. A grid that starts
/// late goes on backwards; up to a bar before the track is its first beat
/// (a track missing a bit of its first bar), or its very start when that is
/// off by next to nothing.
pub fn landing(beats: &[(f64, u16)], beat: i64) -> Option<(i64, f64)> {
    if let Ok(index) = usize::try_from(beat) {
        return beats.get(index).map(|b| (beat, b.0));
    }
    let first = beats.first()?.0;
    let step = first_step(beats)?;
    // The first beat in the track, an eighth of one early at most.
    let earliest = (-0.125 - first / step).ceil() as i64;
    let on = beat.max(earliest);
    (on - beat <= BEFORE_START).then(|| (on, (first + on as f64 * step).max(0.0)))
}

/// Seconds from the first beat to the second.
fn first_step(beats: &[(f64, u16)]) -> Option<f64> {
    Some(beats.get(1)?.0 - beats.first()?.0).filter(|step| *step > 0.0)
}

/// The beat nearest to `seconds`; past the last one, the one that would
/// follow it; before the first one, counted back from it (below 0).
pub fn beat_at(beats: &[(f64, u16)], seconds: f64) -> Option<i64> {
    let after = beats.partition_point(|b| b.0 < seconds);
    let index = match (after.checked_sub(1).and_then(|i| beats.get(i)), beats.get(after)) {
        (Some(before), Some(next)) if seconds - before.0 < next.0 - seconds => after - 1,
        (Some(last), None) => {
            let step = beats.len().checked_sub(2).map_or(0.5, |i| last.0 - beats[i].0);
            if seconds - last.0 < step / 2.0 { after - 1 } else { after }
        }
        (None, None) => return None,
        (None, Some(first)) => {
            let back = first_step(beats).map_or(0.0, |step| (first.0 - seconds) / step);
            return Some(-(back.round() as i64));
        }
        _ => after,
    };
    i64::try_from(index).ok()
}

/// A track to learn from.
pub struct Example {
    pub sections: Vec<Section>,
    pub beats: Vec<(f64, u16)>,
    /// Its hot cues: where, and their colour.
    pub cues: [Option<(f64, Option<[u8; 3]>)>; HOT_CUES],
    /// Its memory cues (not loops): where, and their colour.
    pub memory: Vec<(f64, Option<[u8; 3]>)>,
}

/// How well what was learned for a hot cue holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    pub slot: u8,
    /// Tracks whose cue is on the very beat the rule says…
    pub hits: usize,
    /// …of those that have the cue. For memory cues: how many of the cues
    /// the rule sets are where one was.
    pub of: usize,
    /// The place learned for a memory cue, of which there can be several.
    place: Option<(Anchor, i32)>,
}

impl Fit {
    /// Whether it tells about `rule`.
    pub fn is_for(&self, rule: &Rule) -> bool {
        self.slot == rule.slot
            && self.place.is_none_or(|place| place == (rule.anchor(), rule.beats))
    }

    pub fn percent(self) -> usize {
        self.hits * 100 / self.of.max(1)
    }
}

/// The least share of its tracks (percent) a rule has to fit: below it the
/// cue goes to no particular place.
const LEAST_FIT: usize = 25;
/// The furthest (beats) a cue is looked for from a section.
const FURTHEST: i64 = 512;

/// The template that puts the most of the examples' hot cues where they
/// are, and how well each cue's rule fits them, also those left out for
/// fitting too few. With Build/Drops as part of the drop when that fits
/// more cues.
pub fn learn(name: String, examples: &[Example]) -> (Template, Vec<Fit>) {
    let apart = learn_from(name.clone(), examples);
    let has_any = |e: &Example| e.sections.iter().any(|s| s.kind == SectionKind::BuildDrop);
    if !examples.iter().any(has_any) {
        return apart;
    }
    let joined: Vec<Example> = examples
        .iter()
        .map(|e| Example {
            sections: join_build_drops(&e.sections),
            beats: e.beats.clone(),
            cues: e.cues,
            memory: e.memory.clone(),
        })
        .collect();
    let (mut template, fits) = learn_from(name, &joined);
    template.build_drop = true;
    // Cues its rules get right, less the memory cues they set wrongly.
    let score = |(template, fits): &(Template, Vec<Fit>)| -> i64 {
        let used = fits.iter().filter(|f| template.rules.iter().any(|r| f.is_for(r)));
        used.map(|f| f.hits as i64 - if f.place.is_some() { (f.of - f.hits) as i64 } else { 0 }).sum()
    };
    let joined = (template, fits);
    if score(&joined) > score(&apart) { joined } else { apart }
}

fn learn_from(name: String, examples: &[Example]) -> (Template, Vec<Fit>) {
    let anchors: Vec<Anchor> = Part::ALL
        .into_iter()
        .filter(|part| *part != Part::Any)
        .flat_map(|part| Pick::ONE.map(|pick| (part, pick)))
        .flat_map(|(part, pick)| Edge::ALL.map(|edge| (part, pick, edge)))
        .flat_map(|(part, pick, edge)| {
            [true, false].map(|together| Anchor { part, pick, edge, together })
        })
        // One whole track: its start and end.
        .filter(|a| a.part != Part::Track || (a.pick == Pick::First && a.together))
        .collect();
    // Every anchor's beat in every example, once.
    let places: Vec<Vec<Option<i64>>> = anchors
        .iter()
        .map(|a| examples.iter().map(|e| a.beat(&e.sections, &e.beats)).collect())
        .collect();
    let mut template = Template { name, ..Template::default() };
    let mut fits = Vec::new();
    // Tracks with memory cues only tell nothing about the hot cues.
    let with_hot = examples.iter().filter(|e| e.cues.iter().any(Option::is_some)).count();
    for slot in 0..HOT_CUES {
        let cues: Vec<Option<i64>> = examples
            .iter()
            .map(|e| e.cues[slot].and_then(|(seconds, _)| beat_at(&e.beats, seconds)))
            .collect();
        let of = cues.iter().flatten().count();
        let mut best: Option<(f64, usize, Anchor, i64)> = None;
        for (anchor, places) in anchors.iter().zip(&places) {
            let mut counts: HashMap<i64, usize> = HashMap::new();
            for (cue, place) in cues.iter().zip(places) {
                if let (Some(cue), Some(place)) = (cue, place)
                    && (cue - place).abs() <= FURTHEST
                {
                    *counts.entry(cue - place).or_default() += 1;
                }
            }
            // Cues a rule moves into the track from just before it fit too.
            let moved_in = |beats: i64| {
                let lands = |((cue, place), e): &((&Option<i64>, &Option<i64>), &Example)| {
                    matches!((cue, place), (Some(cue), Some(place)) if place + beats < 0
                        && place + beats != *cue
                        && landing(&e.beats, place + beats).is_some_and(|l| l.0 == *cue))
                };
                cues.iter().zip(places).zip(examples).filter(lands).count()
            };
            for (beats, hits) in counts {
                let hits = hits + moved_in(beats);
                // Of rules that fit (nearly) as well, the plainest.
                let score = hits as f64 - oddness(*anchor, beats) * (of as f64 * 0.03).max(1.0);
                // Same score: the shorter way, then the order above.
                let better = best.is_none_or(|(s, _, _, b)| {
                    score > s + 1e-9 || ((score - s).abs() <= 1e-9 && beats.abs() < b.abs())
                });
                if better {
                    best = Some((score, hits, *anchor, beats));
                }
            }
        }
        let Some((_, hits, anchor, beats)) = best else { continue };
        let fit = Fit { slot: slot as u8, hits, of, place: None };
        fits.push(fit);
        // A few tracks out of many are chance.
        let least = with_hot.min(2).max(with_hot / 20);
        if fit.percent() < LEAST_FIT || hits < least {
            continue;
        }
        template.rules.push(Rule {
            slot: slot as u8,
            beats: beats as i32,
            edge: anchor.edge,
            pick: anchor.pick,
            part: anchor.part,
            together: anchor.together,
            color: common_color(examples, slot),
            ..Rule::default()
        });
    }
    learn_memory(examples, &mut template, &mut fits);
    (template, fits)
}

/// The most rules learned for memory cues.
const MEMORY_RULES: usize = 6;

/// Adds the rules for memory cues: one after another the one that gets the
/// most cues not covered yet, less those it would set where there is none.
fn learn_memory(examples: &[Example], template: &mut Template, fits: &mut Vec<Fit>) {
    let cues: Vec<Vec<(i64, Option<[u8; 3]>)>> = examples
        .iter()
        .map(|e| {
            let on = e.memory.iter().filter_map(|&(s, color)| Some((beat_at(&e.beats, s)?, color)));
            let mut on: Vec<_> = on.collect();
            on.sort_by_key(|c| c.0);
            on.dedup_by_key(|c| c.0);
            on
        })
        .collect();
    let tracks = cues.iter().filter(|c| !c.is_empty()).count();
    let least = tracks.min(2).max(tracks / 10);
    let mut anchors = Vec::new();
    for part in Part::ALL {
        for pick in Pick::ALL {
            for edge in Edge::ALL {
                for together in [true, false] {
                    let plain = match part {
                        Part::Track => pick == Pick::First && together,
                        Part::Any => !together,
                        _ => true,
                    };
                    if plain {
                        anchors.push(Anchor { part, pick, edge, together });
                    }
                }
            }
        }
    }
    // For every anchor: how many places it has in the tracks that have
    // memory cues, and by distance the cues (track, cue) that far from one.
    type Hits = HashMap<i64, Vec<(usize, usize)>>;
    let places: Vec<(usize, Hits)> = anchors
        .iter()
        .map(|anchor| {
            let (mut count, mut hits) = (0, Hits::new());
            for (t, (example, cues)) in examples.iter().zip(&cues).enumerate() {
                if cues.is_empty() {
                    continue;
                }
                for place in anchor.beats(&example.sections, &example.beats) {
                    count += 1;
                    for (c, (cue, _)) in cues.iter().enumerate() {
                        if (cue - place).abs() <= FURTHEST {
                            hits.entry(cue - place).or_default().push((t, c));
                        }
                    }
                }
            }
            (count, hits)
        })
        .collect();
    let mut covered = std::collections::HashSet::new();
    for _ in 0..MEMORY_RULES {
        let mut best: Option<(f64, Anchor, i64, usize, usize)> = None;
        for (anchor, (count, hits)) in anchors.iter().zip(&places) {
            for (&beats, hits) in hits {
                let new = hits.iter().filter(|h| !covered.contains(*h)).count();
                // Two thirds of what it sets have to be right.
                if new < least || hits.len() * 3 < *count * 2 {
                    continue;
                }
                let wrong = count.saturating_sub(hits.len());
                let odd = oddness(*anchor, beats) * (tracks as f64 * 0.1).max(1.0);
                let score = new as f64 - wrong as f64 - odd;
                let better = score > 0.0
                    && best.is_none_or(|(s, _, b, ..)| {
                        score > s + 1e-9 || ((score - s).abs() <= 1e-9 && beats.abs() < b.abs())
                    });
                if better {
                    best = Some((score, *anchor, beats, hits.len(), *count));
                }
            }
        }
        let Some((_, anchor, beats, hits, of)) = best else { break };
        let at = anchors.iter().position(|a| *a == anchor).unwrap_or_default();
        let hit = &places[at].1[&beats];
        covered.extend(hit.iter().copied());
        fits.push(Fit { slot: MEMORY, hits, of, place: Some((anchor, beats as i32)) });
        template.rules.push(Rule {
            slot: MEMORY,
            beats: beats as i32,
            edge: anchor.edge,
            pick: anchor.pick,
            part: anchor.part,
            together: anchor.together,
            memory_color: most_common(hit.iter().map(|&(t, c)| cues[t][c].1)).flatten(),
            ..Rule::default()
        });
    }
}

/// How far a rule is from a plain one like "at the first drop", 0 to 1.
fn oddness(anchor: Anchor, beats: i64) -> f64 {
    let pick = match anchor.pick {
        Pick::First | Pick::Last | Pick::Every => 0.0,
        Pick::Second | Pick::SecondLast => 0.1,
        Pick::Third => 0.15,
    };
    let edge = if anchor.edge == Edge::End { 0.05 } else { 0.0 };
    let part = if matches!(anchor.part, Part::Drop) { 0.0 } else { 0.05 };
    let together = if anchor.together { 0.0 } else { 0.05 };
    let off_phrase = match beats {
        b if b % 16 == 0 => 0.0,
        b if b % 4 == 0 => 0.15,
        _ => 0.3,
    };
    pick + edge + part + together + off_phrase + (beats.abs() as f64 / FURTHEST as f64) * 0.3
}

/// The colour most of the examples give hot cue `slot`.
fn common_color(examples: &[Example], slot: usize) -> [u8; 3] {
    most_common(examples.iter().filter_map(|e| e.cues[slot]?.1)).unwrap_or(DEFAULT_COLOR)
}

/// What comes most often.
fn most_common<T: Ord + Copy + std::hash::Hash>(all: impl Iterator<Item = T>) -> Option<T> {
    let mut counts: HashMap<T, usize> = HashMap::new();
    for one in all {
        *counts.entry(one).or_default() += 1;
    }
    counts.into_iter().max_by_key(|&(one, n)| (n, one)).map(|(one, _)| one)
}

#[cfg(test)]
mod tests {
    use super::*;
    use SectionKind as K;

    /// Half a second a beat, and sections given as (first beat, kind).
    fn track(beats: usize, sections: &[(usize, K)]) -> (Vec<Section>, Vec<(f64, u16)>) {
        let time = |beat: usize| beat as f64 * 0.5 + 0.1;
        let list = sections
            .iter()
            .enumerate()
            .map(|(i, &(start, kind))| Section {
                start: if i == 0 { 0.0 } else { time(start) },
                end: sections.get(i + 1).map_or(time(beats), |s| time(s.0)),
                kind,
            })
            .collect();
        (list, (0..beats).map(|b| (time(b), (b % 4) as u16 + 1)).collect())
    }

    /// The beats a template puts cues on, by letter.
    fn placed(template: &Template, (sections, beats): &(Vec<Section>, Vec<(f64, u16)>)) -> String {
        let cues = template.place(sections, beats);
        let text = |p: &Placed| {
            {
                let name = p.slot.map_or('m', |s| (b'A' + s as u8) as char);
                format!("{name}{}", beat_at(beats, p.seconds).unwrap())
            }
        };
        cues.iter().map(text).collect::<Vec<_>>().join(" ")
    }

    /// A grid that doesn't start with the track still gives every cue its
    /// place; one that falls a little before the track goes to its start.
    #[test]
    fn cues_near_the_start_get_a_place() {
        // The drop 128 beats after the track's start, less `short` beats; the
        // grid's first beat `late` beats into the track.
        let first_cue = |short: f64, late: usize| {
            let drop = (128.0 - short) * 0.5;
            let beats: Vec<(f64, u16)> = (0..400)
                .map(|b| (drop + f64::from(b - 128) * 0.5, 1))
                .filter(|b| b.0 >= 0.0)
                .skip(late)
                .collect();
            let sections = [
                Section { start: 0.0, end: drop, kind: K::Intro },
                Section { start: drop, end: drop + 32.0, kind: K::Drop },
            ];
            let rule = Rule { slot: 0, beats: -128, ..Rule::default() };
            let template = Template { rules: vec![rule], ..Template::default() };
            let cues = template.place(&sections, &beats);
            cues.first().map(|c| (c.seconds * 1000.0).round() / 1000.0)
        };
        assert_eq!(first_cue(0.0, 0), Some(0.0));
        assert_eq!(first_cue(0.0, 8), Some(0.0), "the grid starts two bars late");
        assert_eq!(first_cue(-0.5, 1), Some(0.25), "before the grid, in the track");
        assert_eq!(first_cue(0.02, 0), Some(0.0), "off by a hair: the start");
        assert_eq!(first_cue(0.4, 0), Some(0.3), "the first beat in the track");
        assert_eq!(first_cue(3.0, 0), Some(0.0), "three beats missing");
        assert_eq!(first_cue(16.0, 0), None, "no room for it");
    }

    #[test]
    fn the_default_leads_into_the_first_drop() {
        let template = &Template::defaults()[0];
        let long = [(0, K::Intro), (128, K::BuildUp), (192, K::Drop), (320, K::Outro)];
        assert_eq!(placed(template, &track(400, &long)), "A64 B128 C192 D256");
        // A Build/Drop is where the drop starts.
        let built = [(0, K::Intro), (128, K::BuildDrop), (192, K::Drop), (320, K::Outro)];
        assert_eq!(placed(template, &track(400, &built)), "A0 B64 C128 D256");
        // A drop of 64 beats: D would be on top of C.
        let short = [(0, K::Intro), (128, K::Drop), (192, K::Outro)];
        assert_eq!(placed(template, &track(400, &short)), "A0 B64 C128");
    }

    #[test]
    fn cues_go_by_the_sections() {
        let template = &Template::sample();
        let two_drops = track(
            512,
            &[(0, K::Intro), (64, K::BuildUp), (96, K::Drop), (160, K::Break), (256, K::BuildUp),
              (320, K::Drop), (352, K::Drop), (384, K::Outro)],
        );
        // The last drop is two sections in a row: from 320 to 384.
        assert_eq!(placed(template, &two_drops), "A32 B64 C96 D320 E352");
        let mut apart = template.clone();
        apart.rules.iter_mut().for_each(|r| r.together = false);
        // D at the last one alone; E would be 32 before its end, the same beat.
        assert_eq!(placed(&apart, &two_drops), "A32 B64 C96 D352");

        // One drop: D isn't put on top of C. An early one: no room for A.
        let one = track(256, &[(0, K::Intro), (48, K::Drop), (144, K::Outro)]);
        assert_eq!(placed(template, &one), "B16 C48 E112");
        // No drop, or no grid: none.
        assert_eq!(placed(template, &track(64, &[(0, K::Intro)])), "");
        assert_eq!(template.place(&one.0, &[]), []);

        // A vocal track's chorus is its drop; the whole track's end.
        let mut vocal = track(200, &[(0, K::Intro), (32, K::Verse(1)), (96, K::Chorus)]);
        assert_eq!(placed(template, &vocal), "A32 B64 C96 E168");
        let end = Rule { slot: 7, beats: -8, part: Part::Track, edge: Edge::End, ..Rule::default() };
        let whole = Template { rules: vec![end], ..Template::default() };
        vocal.0.clear();
        assert_eq!(placed(&whole, &vocal), "H192");
    }

    #[test]
    fn a_clicked_section_becomes_a_rule() {
        let (sections, beats) = track(
            512,
            &[(0, K::Intro), (64, K::Drop), (128, K::Break), (192, K::Drop), (224, K::Drop),
              (256, K::Break), (320, K::Drop), (384, K::Outro)],
        );
        let rule = |i| {
            let rule = Rule::at_section(&sections, i, 0).unwrap();
            // It leads back to that section.
            assert_eq!(rule.beats_in(&sections, &beats)[0].1, beat_at(&beats, sections[i].start).unwrap());
            (rule.part, rule.pick, rule.together)
        };
        assert_eq!(rule(0), (Part::Intro, Pick::First, true));
        assert_eq!(rule(1), (Part::Drop, Pick::First, true));
        assert_eq!(rule(3), (Part::Drop, Pick::Second, true));
        assert_eq!(rule(4), (Part::Drop, Pick::SecondLast, false));
        assert_eq!(rule(5), (Part::Break, Pick::Last, true));
        assert_eq!(rule(6), (Part::Drop, Pick::Last, true));
        assert_eq!(rule(7), (Part::Outro, Pick::First, true));
    }

    #[test]
    fn a_pattern_is_learned_from_tracks_with_cues() {
        let color = [1, 2, 3];
        let drops = [(96, 320), (128, 384), (64, 256), (160, 416), (112, 336), (80, 300)];
        let examples: Vec<Example> = drops
            .iter()
            .enumerate()
            .map(|(i, &(first, last))| {
                let (sections, beats) = track(
                    640,
                    &[(0, K::Intro), (first - 32 - i % 2 * 8, K::BuildUp), (first, K::Drop),
                      (first + 64, K::Break), (last, K::Drop), (last + 64 + i * 8, K::Outro)],
                );
                let at = |beat: usize| Some((beats[beat].0, Some(color)));
                let mut cues = [None; HOT_CUES];
                cues[0] = at(first - 64);
                // One track's B is somewhere else.
                cues[1] = at(if i == 2 { 7 } else { first - 32 });
                cues[2] = at(first);
                cues[3] = at(last + 64 + i * 8 - 32);
                // Anywhere: nothing to learn.
                cues[5] = at([11, 201, 33, 470, 599, 142][i]);
                Example { sections, beats, cues, memory: Vec::new() }
            })
            .collect();
        let (template, fits) = learn("mine".into(), &examples);
        let rule = |slot, beats, pick, edge| Rule { slot, beats, pick, edge, color, ..Rule::default() };
        assert_eq!(
            template.rules,
            [
                rule(0, -64, Pick::First, Edge::Start),
                rule(1, -32, Pick::First, Edge::Start),
                rule(2, 0, Pick::First, Edge::Start),
                rule(3, -32, Pick::Last, Edge::End),
            ]
        );
        assert_eq!(fits[0], Fit { slot: 0, hits: 6, of: 6, place: None });
        assert_eq!(fits[1], Fit { slot: 1, hits: 5, of: 6, place: None });
        assert_eq!(fits.last().unwrap().slot, 5);
        assert!(!template.replace);
        // It gives the tracks back their cues.
        for (e, i) in examples.iter().zip(0..) {
            let cues = template.place(&e.sections, &e.beats);
            assert!(cues.iter().any(|p| p.slot == Some(2) && Some(p.seconds) == e.cues[2].map(|c| c.0)), "{i}");
        }
        assert_eq!(learn(String::new(), &[]), (Template::default(), Vec::new()));
    }

    fn memory(beats: i32, pick: Pick, part: Part, together: bool) -> Rule {
        Rule { slot: MEMORY, beats, pick, part, together, ..Rule::default() }
    }

    #[test]
    fn memory_cues_go_by_the_sections_too() {
        let song = track(
            512,
            &[(0, K::Intro), (64, K::BuildUp), (96, K::Drop), (160, K::Drop), (224, K::Break),
              (320, K::Drop), (384, K::Outro)],
        );
        let with = |rules: Vec<Rule>| placed(&Template { rules, ..Template::default() }, &song);
        assert_eq!(with(vec![memory(0, Pick::Every, Part::Any, true)]), "m0 m64 m96 m160 m224 m320 m384");
        assert_eq!(with(vec![memory(-32, Pick::Every, Part::Drop, true)]), "m64 m288");
        // On a hot cue: both; twice on a beat: once.
        let hot = Rule::default();
        let first = memory(0, Pick::First, Part::Drop, true);
        let every = memory(0, Pick::Every, Part::Drop, false);
        assert_eq!(with(vec![hot.clone(), first, every]), "A96 m96 m160 m320");
        // "Every" is nothing for a hot cue: the first.
        assert_eq!(with(vec![Rule { pick: Pick::Every, ..hot }]), "A96");
    }

    /// Build/Drop and the drop after it: one drop, when the template says so.
    #[test]
    fn a_build_drop_can_be_part_of_the_drop() {
        let parts = |first: usize| {
            track(
                512,
                &[(0, K::Intro), (first - 32, K::BuildDrop), (first, K::Drop), (first + 64, K::Break),
                  (320, K::BuildDrop), (352, K::Break)],
            )
        };
        let every = Rule { edge: Edge::End, ..memory(0, Pick::Every, Part::BuildUp, true) };
        let mut template = Template { rules: vec![Rule::default(), every], ..Template::default() };
        assert_eq!(placed(&template, &parts(96)), "A96 m96 m352");
        template.build_drop = true;
        // One that leads to no drop stays a build-up.
        assert_eq!(placed(&template, &parts(96)), "A64 m352");
        // Also when drops in a row are told apart.
        template.rules[0].together = false;
        assert_eq!(placed(&template, &parts(96)), "A64 m352");

        // Learned from the cues: A is where the drop starts, Build/Drop
        // included, which only some of the tracks have.
        let examples: Vec<Example> = (0..8usize)
            .map(|i| {
                let first = 96 + i * 8;
                // What is before it differs, so only the drop tells the place.
                let before = if i % 4 < 2 { K::Break } else { K::Verse(1) };
                let long = 16 + i % 4 * 8;
                let start = if i % 2 == 0 { K::Drop } else { K::BuildDrop };
                let (sections, beats) = track(
                    512,
                    &[(0, K::Intro), (20 + i * i, before), (first - long, start), (first, K::Drop),
                      (first + 64 + i * 4, K::Break)],
                );
                let mut cues = [None; HOT_CUES];
                cues[0] = Some((beats[first - long].0, None));
                Example { sections, beats, cues, memory: Vec::new() }
            })
            .collect();
        let (template, fits) = learn(String::new(), &examples);
        assert!(template.build_drop, "{template:?} {fits:?}");
        assert_eq!((template.rules[0].part, template.rules[0].beats, fits[0].hits), (Part::Drop, 0, 8));
    }

    #[test]
    fn memory_cues_are_learned() {
        let example = |i: usize, marks: &dyn Fn(&[usize]) -> Vec<usize>| {
            let starts = [0, 64 + i * 4, 128 + i * 12, 256 + i * 20, 400 + i * 4];
            let (sections, beats) = track(
                640,
                &[(starts[0], K::Intro), (starts[1], K::Drop), (starts[2], K::Break),
                  (starts[3], K::Drop), (starts[4], K::Outro)],
            );
            // All but one track's are blue.
            let color = (i != 2).then_some([1, 80, 248]);
            let memory = marks(&starts).into_iter().map(|b| (beats[b].0, color)).collect();
            Example { sections, beats, cues: [None; HOT_CUES], memory }
        };
        let learned = |marks: &dyn Fn(&[usize]) -> Vec<usize>| {
            let examples: Vec<Example> = (0..6).map(|i| example(i, marks)).collect();
            learn(String::new(), &examples)
        };
        let blue = |rule| Rule { memory_color: Some([1, 80, 248]), ..rule };
        let (template, fits) = learned(&|s| s.to_vec());
        assert_eq!(template.rules, [blue(memory(0, Pick::Every, Part::Any, false))]);
        assert_eq!((fits[0].hits, fits[0].of), (30, 30));
        assert!(fits[0].is_for(&template.rules[0]));
        assert!(!fits[0].is_for(&memory(-32, Pick::First, Part::Drop, true)));
        // Before each drop, and at the end part.
        let (template, _) = learned(&|s| vec![s[1] - 32, s[3] - 32, s[4]]);
        assert_eq!(template.rules.len(), 2, "{:?}", template.rules);
        assert_eq!(template.rules[0], blue(memory(-32, Pick::Every, Part::Drop, true)));
        // The outro's start is the last drop's end.
        let end = Rule { edge: Edge::End, ..memory(0, Pick::Last, Part::Drop, true) };
        assert_eq!(template.rules[1], blue(end));
        // Anywhere: nothing.
        let (template, _) = learned(&|s| vec![s[1] * 7 % 97 + s[2] % 13 * s[3] % 211]);
        assert_eq!(template.rules, []);
    }

    #[test]
    fn templates_are_kept_as_they_are() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct File {
            templates: Vec<Template>,
        }
        let file = File { templates: Template::defaults() };
        let text = toml::to_string(&file).unwrap();
        assert_eq!(toml::from_str::<File>(&text).unwrap().templates, file.templates, "{text}");
    }
}
