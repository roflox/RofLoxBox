//! Hot cue templates: where a track's hot cues go, told by its sections
//! ("C at the start of the first drop, B 32 beats before it"), and learning
//! one from tracks that have their cues.

use crate::deck::HOT_CUES;
use crate::lang::{msg, tr};
use crate::sections::{Section, SectionKind};
use std::collections::HashMap;

/// Where one hot cue goes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Rule {
    /// The hot cue: A = 0.
    pub slot: u8,
    /// Beats after the place below; before it when negative.
    pub beats: i32,
    pub edge: Edge,
    pub pick: Pick,
    pub part: Part,
    /// Sections of this kind in a row count as one.
    pub together: bool,
    pub color: [u8; 3],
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

    pub fn label(self) -> &'static str {
        tr(match self {
            Self::Start => msg("start"),
            Self::End => msg("end"),
        })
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
}

impl Pick {
    pub const ALL: [Self; 5] = [Self::First, Self::Second, Self::Third, Self::SecondLast, Self::Last];

    pub fn label(self) -> &'static str {
        tr(match self {
            Self::First => msg("first"),
            Self::Second => msg("second"),
            Self::Third => msg("third"),
            Self::SecondLast => msg("second last"),
            Self::Last => msg("last"),
        })
    }

    fn of<T: Copy>(self, all: &[T]) -> Option<T> {
        match self {
            Self::First => all.first(),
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
}

impl Part {
    pub const ALL: [Self; 8] = [
        Self::Drop,
        Self::BuildUp,
        Self::Break,
        Self::Intro,
        Self::Outro,
        Self::Verse,
        Self::Bridge,
        Self::Track,
    ];

    pub fn label(self) -> &'static str {
        tr(match self {
            Self::Track => msg("Whole track"),
            Self::Intro => msg("Intro"),
            Self::BuildUp => msg("Build-up"),
            Self::Drop => msg("Drop / chorus"),
            Self::Break => msg("Break"),
            Self::Outro => msg("Outro"),
            Self::Verse => msg("Verse"),
            Self::Bridge => msg("Bridge"),
        })
    }

    fn is(self, kind: SectionKind) -> bool {
        match self {
            Self::Track => true,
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
    /// Hot cues already on the template's pads are replaced; off, only
    /// empty pads get one.
    pub replace: bool,
    pub rules: Vec<Rule>,
}

/// A hot cue a template sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub slot: usize,
    pub seconds: f64,
    pub color: [u8; 3],
}

impl Template {
    /// What there is before any is made: up to the first drop in steps of
    /// 32 beats, then the last drop.
    pub fn defaults() -> Vec<Self> {
        let rule = |slot, beats, pick, edge| Rule { slot, beats, pick, edge, ..Rule::default() };
        vec![Self {
            name: "Drop".into(),
            replace: false,
            rules: vec![
                rule(0, -64, Pick::First, Edge::Start),
                rule(1, -32, Pick::First, Edge::Start),
                rule(2, 0, Pick::First, Edge::Start),
                rule(3, 0, Pick::Last, Edge::Start),
                rule(4, -32, Pick::Last, Edge::End),
            ],
        }]
    }

    /// Where the hot cues go in a track. A rule whose section the track
    /// doesn't have, or whose place is outside of it, sets none; nor does
    /// one on the same beat as a rule before it (the last drop when there
    /// is only one).
    pub fn place(&self, sections: &[Section], beats: &[(f64, u16)]) -> Vec<Placed> {
        let mut placed: Vec<(i64, Placed)> = Vec::new();
        for rule in &self.rules {
            let slot = usize::from(rule.slot);
            let Some(anchor) = rule.anchor().beat(sections, beats) else { continue };
            let beat = anchor + i64::from(rule.beats);
            let Some(&(seconds, _)) = usize::try_from(beat).ok().and_then(|b| beats.get(b)) else {
                continue;
            };
            if slot < HOT_CUES && !placed.iter().any(|(b, p)| *b == beat || p.slot == slot) {
                placed.push((beat, Placed { slot, seconds, color: rule.color }));
            }
        }
        placed.into_iter().map(|(_, p)| p).collect()
    }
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
    /// The beat it counts from, and the one its hot cue goes on (which can
    /// be outside of the track).
    pub fn beats_in(&self, sections: &[Section], beats: &[(f64, u16)]) -> Option<(i64, i64)> {
        let from = self.anchor().beat(sections, beats)?;
        Some((from, from + i64::from(self.beats)))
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
        Anchor { part: self.part, pick: self.pick, edge: self.edge, together: self.together }
    }
}

impl Anchor {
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

/// The beat nearest to `seconds`; past the last one, the one that would
/// follow it.
pub fn beat_at(beats: &[(f64, u16)], seconds: f64) -> Option<i64> {
    let after = beats.partition_point(|b| b.0 < seconds);
    let index = match (after.checked_sub(1).and_then(|i| beats.get(i)), beats.get(after)) {
        (Some(before), Some(next)) if seconds - before.0 < next.0 - seconds => after - 1,
        (Some(last), None) => {
            let step = beats.len().checked_sub(2).map_or(0.5, |i| last.0 - beats[i].0);
            if seconds - last.0 < step / 2.0 { after - 1 } else { after }
        }
        (None, None) => return None,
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
}

/// How well what was learned for a hot cue holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    pub slot: u8,
    /// Tracks whose cue is on the very beat the rule says…
    pub hits: usize,
    /// …of those that have the cue.
    pub of: usize,
}

impl Fit {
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
/// fitting too few.
pub fn learn(name: String, examples: &[Example]) -> (Template, Vec<Fit>) {
    let anchors: Vec<Anchor> = Part::ALL
        .into_iter()
        .flat_map(|part| Pick::ALL.map(|pick| (part, pick)))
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
            for (beats, hits) in counts {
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
        let fit = Fit { slot: slot as u8, hits, of };
        fits.push(fit);
        // A few tracks out of many are chance.
        let least = examples.len().min(2).max(examples.len() / 20);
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
        });
    }
    (template, fits)
}

/// How far a rule is from a plain one like "at the first drop", 0 to 1.
fn oddness(anchor: Anchor, beats: i64) -> f64 {
    let pick = match anchor.pick {
        Pick::First | Pick::Last => 0.0,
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
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for color in examples.iter().filter_map(|e| e.cues[slot]?.1) {
        *counts.entry(color).or_default() += 1;
    }
    let most = counts.into_iter().max_by_key(|&(color, n)| (n, color));
    most.map_or(DEFAULT_COLOR, |(color, _)| color)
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
            format!("{}{}", (b'A' + p.slot as u8) as char, beat_at(beats, p.seconds).unwrap())
        };
        cues.iter().map(text).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn cues_go_by_the_sections() {
        let template = &Template::defaults()[0];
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
            assert_eq!(rule.beats_in(&sections, &beats).unwrap().1, beat_at(&beats, sections[i].start).unwrap());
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
                Example { sections, beats, cues }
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
        assert_eq!(fits[0], Fit { slot: 0, hits: 6, of: 6 });
        assert_eq!(fits[1], Fit { slot: 1, hits: 5, of: 6 });
        assert_eq!(fits.last().unwrap().slot, 5);
        assert!(!template.replace);
        // It gives the tracks back their cues.
        for (e, i) in examples.iter().zip(0..) {
            let cues = template.place(&e.sections, &e.beats);
            assert!(cues.iter().any(|p| p.slot == 2 && Some(p.seconds) == e.cues[2].map(|c| c.0)), "{i}");
        }
        assert_eq!(learn(String::new(), &[]), (Template::default(), Vec::new()));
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
