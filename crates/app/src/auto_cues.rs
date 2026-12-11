//! Auto cues: hot cues and memory cues set from a track's sections by rules
//! the user makes ("hot cue D 16 bars before the 1st drop", "a memory cue
//! at every build-up"). Only empty hot cue pads are filled; cues already
//! there are never moved or removed.

use rofloxbox_library::{Cue, CueKind, Track};
use serde::{Deserialize, Serialize};

use crate::deck::HOT_CUES;
use crate::sections::SectionKind;

/// What a rule sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// Hot cue A = 0 … H = 7.
    Hot(u8),
    Memory,
}

impl Target {
    pub fn label(self) -> String {
        match self {
            Self::Hot(n) => format!("Hot cue {}", char::from(b'A' + n)),
            Self::Memory => "Memory cue".into(),
        }
    }
}

/// Which of a track's sections of the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Which {
    /// The 1st, 2nd, … (counted from 1).
    Nth(u8),
    Last,
    /// Every one (memory cues; a hot cue takes the first).
    Every,
    /// Every one, and every so many bars inside it, counted again from
    /// each section's start: phrases (memory cues; a hot cue takes the
    /// first).
    EveryBars(u16),
}

impl Which {
    pub fn label(self) -> String {
        match self {
            Self::Nth(n) => ordinal(n),
            Self::Last => "last".into(),
            Self::Every => "every".into(),
            Self::EveryBars(n) => format!("every {n} bars of"),
        }
    }
}

fn ordinal(n: u8) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, 11) | (2, 12) | (3, 13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// The section "kind" that matches every section.
pub const ANY_SECTION: &str = "Any section";

/// One rule: `target` at the start of the `which` section of kind `section`
/// (as [`SectionKind::name`] gives it), moved by `bars` (negative: before).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub target: Target,
    pub section: String,
    pub which: Which,
    pub bars: i32,
    /// From the section's end (the next one's start) instead of its start.
    #[serde(default)]
    pub from_end: bool,
    /// Memory cues: also every so many bars before and after the cue, over
    /// the whole track ("every 16 bars, counted from the drop").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u16>,
    /// With `repeat`, inside the section itself: every so many bars from
    /// its start instead, plus a cue where it ends (0: none inside; saves
    /// memory cues for the rest of the track). `None`: as `repeat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<u16>,
}

/// What re-cueing replaces: what all the rules set, or only hot cues or
/// only memory cues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Only {
    All,
    Hot,
    Memory,
}

impl Only {
    /// The rules that set what is replaced.
    pub fn rules(self, rules: &[Rule]) -> Vec<Rule> {
        rules
            .iter()
            .filter(|r| match self {
                Self::All => true,
                Self::Hot => matches!(r.target, Target::Hot(_)),
                Self::Memory => r.target == Target::Memory,
            })
            .cloned()
            .collect()
    }
}

/// The rules, and whether they run by themselves when a track's sections
/// are found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCues {
    pub enabled: bool,
    pub rules: Vec<Rule>,
    /// Re-cueing also replaces memory cues set by hand (not loops), for
    /// tracks cued before the rules.
    pub recue_hand_set: bool,
}

/// Off, with no rules: each user sets up their own.
impl Default for AutoCues {
    fn default() -> Self {
        Self { enabled: false, rules: Vec::new(), recue_hand_set: false }
    }
}

/// Rules to start from: B and C 16 bars before the 1st and 2nd drop, D on
/// the 1st drop; memory cues on every drop, every 16 bars around each and
/// every 32 inside, and one 16 bars before the last drop ends (mix-out).
pub fn example_rules() -> Vec<Rule> {
    let rule = |target, section: &str, which| Rule {
        target,
        section: section.into(),
        which,
        bars: 0,
        from_end: false,
        repeat: None,
        inside: None,
    };
    vec![
        Rule { bars: -16, ..rule(Target::Hot(1), "Drop", Which::Nth(1)) },
        Rule { bars: -16, ..rule(Target::Hot(2), "Drop", Which::Nth(2)) },
        rule(Target::Hot(3), "Drop", Which::Nth(1)),
        Rule {
            repeat: Some(16),
            inside: Some(32),
            ..rule(Target::Memory, "Drop", Which::Every)
        },
        Rule { bars: -16, from_end: true, ..rule(Target::Memory, "Drop", Which::Last) },
    ]
}

/// A cue a rule asks for: where, and its name and colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub target: Target,
    pub seconds: f64,
    pub name: String,
    pub color: Option<[u8; 3]>,
    /// The section's own point (not a repeat): kept first under a limit.
    pub key: bool,
}

/// Where the rules put cues on a track with these sections (starts in
/// seconds and kind names, in order) and beats (times with bar positions).
/// Runs of one kind (a drop the analysis cut in 32-bar pieces) count as one
/// section. A first section starting before the first downbeat starts
/// there. Cues that would fall outside the track are left out. Hot cues come
/// in the rules' order (the first rule for a pad wins), memory cues after
/// them, earliest first (a limit keeps the first ones).
pub fn plan(
    rules: &[Rule],
    sections: &[(f64, String)],
    beats: &[(f64, u16)],
    duration: f64,
) -> Vec<Planned> {
    let first_downbeat = beats.iter().find(|b| b.1 == 1).map(|b| b.0);
    // (start, end, kind) per run of a kind.
    let mut runs: Vec<(f64, f64, &str)> = Vec::new();
    for (start, kind) in sections {
        if runs.last().is_none_or(|last| last.2 != kind.as_str()) {
            let start = match first_downbeat {
                Some(down) if runs.is_empty() && *start < down => down,
                _ => *start,
            };
            runs.push((start, duration, kind));
        }
    }
    for i in 1..runs.len() {
        runs[i - 1].1 = runs[i].0;
    }
    let mut planned = Vec::new();
    for rule in rules {
        let any = rule.section == ANY_SECTION;
        let matching: Vec<(f64, f64, &str)> =
            runs.iter().copied().filter(|r| any || r.2 == rule.section).collect();
        let hot = matches!(rule.target, Target::Hot(_));
        // (which one, the section).
        let picked: Vec<(usize, (f64, f64, &str))> = match rule.which {
            Which::Every | Which::EveryBars(_) if hot => {
                matching.first().map(|&r| (0, r)).into_iter().collect()
            }
            Which::Every | Which::EveryBars(_) => matching.iter().copied().enumerate().collect(),
            Which::Nth(n) => {
                let i = usize::from(n.max(1)) - 1;
                matching.get(i).map(|&r| (i, r)).into_iter().collect()
            }
            Which::Last => {
                matching.last().map(|&r| (matching.len() - 1, r)).into_iter().collect()
            }
        };
        // The picked sections' (start, end), for repeats between them.
        let spans: Vec<(f64, f64)> = picked.iter().map(|&(_, (s, e, _))| (s, e)).collect();
        let bar_len = match beats {
            [a, b, ..] => 4.0 * (b.0 - a.0),
            _ => 0.0,
        };
        for (j, &(i, (start, end, kind))) in picked.iter().enumerate() {
            // (time, bars from the section's point, another name, a key cue:
            // the section's own point, kept first under a memory cue limit).
            let anchor = if rule.from_end { end } else { start };
            let mut points: Vec<(f64, i32, Option<&str>, bool)> = vec![(anchor, 0, None, true)];
            // With EveryBars: every so many bars after the start while
            // still inside the section.
            if let (Which::EveryBars(n), false) = (rule.which, hot) {
                let step = i32::from(n.max(1));
                let mut k = 1;
                while let Some(at) = moved_by_bars(beats, start, step * k) {
                    if at >= end - 0.01 || k > 512 {
                        break;
                    }
                    points.push((at, step * k, None, false));
                    k += 1;
                }
            }
            // Repeats: every so many bars before and after the point. With
            // several sections picked (every drop), each counts its own
            // stretch: from a start, the section itself and what comes
            // before it back to the previous one's end (whose start gets a
            // cue too); from an end, the section and what follows it.
            if let (Some(n), false) = (rule.repeat, hot) {
                let step = i32::from(n.max(1));
                let first = beats.first().map_or(0.0, |b| b.0) - 0.01;
                let prev = j.checked_sub(1).map(|p| spans[p]);
                let next = spans.get(j + 1).copied();
                let (back_to, ahead_to, gap) = if rule.from_end {
                    let back = if prev.is_none() { first } else { start - 0.01 };
                    (back, next.map_or(duration, |n| n.0), next.map(|n| n.0))
                } else {
                    let ahead = if next.is_none() { duration } else { end };
                    (prev.map_or(first, |p| p.1 - 0.01), ahead, prev.map(|p| p.1))
                };
                for (direction, bound) in [(-1, back_to), (1, ahead_to)] {
                    for k in 1..=512 {
                        let Some(at) = moved_by_bars(beats, anchor, direction * step * k) else {
                            break;
                        };
                        let past = if direction < 0 { at < bound } else { at >= bound - 0.01 };
                        if past || at < first || at >= duration {
                            break;
                        }
                        points.push((at, direction * step * k, None, false));
                    }
                }
                // Where the stretch between two picked sections starts (a
                // break after a drop), unless a cue is near it already.
                if let Some(at) = gap
                    && points.iter().all(|p| (p.0 - at).abs() > 2.0 * bar_len)
                {
                    let label = runs.iter().find(|r| (r.0 - at).abs() < 0.01).map(|r| r.2);
                    points.push((at, 0, Some(label.unwrap_or(kind)), true));
                }
                // Inside the section: its own step (or none), and a cue
                // where it ends (or starts, counting from its end).
                if let Some(inside) = rule.inside {
                    points.retain(|p| p.3 || p.0 <= start + 0.01 || p.0 >= end - 0.01);
                    let step = i32::from(inside);
                    for k in 1..=512 {
                        let Some(at) = moved_by_bars(beats, start, step * k).filter(|_| step > 0)
                        else {
                            break;
                        };
                        if at >= end - 0.01 {
                            break;
                        }
                        points.push((at, step * k, None, false));
                    }
                    // A cue on that point already (from the count) becomes it.
                    let other = if rule.from_end { start } else { end };
                    let label = runs.iter().find(|r| (r.0 - other).abs() < 0.01).map(|r| r.2);
                    points.retain(|p| p.3 || (p.0 - other).abs() > 0.01);
                    if other < duration - 0.01
                        && points.iter().all(|p| (p.0 - other).abs() > 2.0 * bar_len)
                    {
                        points.push((other, 0, Some(label.unwrap_or(kind)), true));
                    }
                }
            }
            let color = match rule.target {
                Target::Hot(_) => SectionKind::parse(kind).map(|k| {
                    let c = k.color();
                    [c.r(), c.g(), c.b()]
                }),
                Target::Memory => None,
            };
            for (point, into, label, key) in points {
                let Some(seconds) = moved_by_bars(beats, point, rule.bars) else { continue };
                if seconds < 0.0 || seconds >= duration {
                    continue;
                }
                // "Drop", "Build-up 2", "Drop -16", "Intro +16", "Break".
                let name = if let Some(label) = label {
                    label.to_string()
                } else {
                    let mut name = kind.to_string();
                    if rule.from_end {
                        name = format!("{name} end");
                    }
                    if i > 0 && !any {
                        name = format!("{name} {}", i + 1);
                    }
                    if rule.bars + into != 0 {
                        name = format!("{name} {:+}", rule.bars + into);
                    }
                    name
                };
                planned.push(Planned { target: rule.target, seconds, name, color, key });
            }
        }
    }
    // A stable sort: hot cues keep the rules' order; memory cues after them,
    // key ones (a drop's own) first, then earliest first, so a memory cue
    // limit keeps those.
    planned.sort_by(|a, b| match (a.target, b.target) {
        (Target::Memory, Target::Memory) => {
            b.key.cmp(&a.key).then(a.seconds.total_cmp(&b.seconds))
        }
        (Target::Memory, _) => std::cmp::Ordering::Greater,
        (_, Target::Memory) => std::cmp::Ordering::Less,
        _ => std::cmp::Ordering::Equal,
    });
    planned
}

/// `start` moved by `bars` bars (4 beats each) along the grid; past either
/// end of the grid, its first or last beat length carries on. `None`
/// without a grid (unless not moving).
fn moved_by_bars(beats: &[(f64, u16)], start: f64, bars: i32) -> Option<f64> {
    if bars == 0 {
        return Some(start);
    }
    if beats.len() < 2 {
        return None;
    }
    // The beat nearest the start.
    let after = beats.partition_point(|b| b.0 < start).min(beats.len() - 1);
    let nearest = if after > 0 && (start - beats[after - 1].0) < (beats[after].0 - start) {
        after - 1
    } else {
        after
    };
    let target = nearest as i64 + i64::from(bars) * 4;
    let last = beats.len() as i64 - 1;
    Some(if target < 0 {
        beats[0].0 + target as f64 * (beats[1].0 - beats[0].0)
    } else if target > last {
        let n = beats.len();
        beats[n - 1].0 + (target - last) as f64 * (beats[n - 1].0 - beats[n - 2].0)
    } else {
        beats[target as usize].0
    })
}

/// The track's sections: those set by hand, else the analysis'.
pub fn track_sections(track: &Track) -> Vec<(f64, String)> {
    let marks = if track.sections.is_empty() { &track.analysed_sections } else { &track.sections };
    let mut list: Vec<(f64, String)> = marks.iter().map(|m| (m.start, m.kind.clone())).collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    list
}

/// Every track's cues at one moment, by file: a backup to restore from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueBackup {
    /// When it was made ("2026-12-10 14:02").
    pub made: String,
    pub tracks: Vec<BackedUp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackedUp {
    pub path: std::path::PathBuf,
    pub cues: Vec<Cue>,
}

impl CueBackup {
    pub fn of(tracks: &[Track], made: String) -> Self {
        let tracks = tracks
            .iter()
            .map(|t| BackedUp { path: t.path.clone(), cues: t.cues.clone() })
            .collect();
        Self { made, tracks }
    }

    /// The cues it has for a track at `path`, if any.
    pub fn cues_for(&self, path: &std::path::Path) -> Option<&Vec<Cue>> {
        self.tracks.iter().find(|b| b.path == path).map(|b| &b.cues)
    }
}

/// Whether rules may set cues on `track` by themselves: it has no memory
/// cues (loops aside) and nothing on the pads the rules use, i.e. it hasn't
/// been cued yet.
pub fn uncued(rules: &[Rule], track: &Track) -> bool {
    track.cues.iter().all(|c| match c.kind {
        CueKind::Hot(n) => !rules.iter().any(|r| r.target == Target::Hot(n)),
        CueKind::Memory => c.end.is_some(),
    })
}

/// Takes off what the rules set before, so they can set it again: the hot
/// cues on pads the rules use, and (when a rule sets memory cues) memory
/// cues named as auto cues are ("Drop", "Build-up 2", "Drop -16"). Other
/// pads, memory cues and loops stay. With `hand_set`, memory cues set by hand go too (loops always stay).
pub fn clear_for_recue(rules: &[Rule], track: &mut Track, hand_set: bool) {
    let memory = rules.iter().any(|r| r.target == Target::Memory);
    track.cues.retain(|c| match c.kind {
        CueKind::Hot(n) => !rules.iter().any(|r| r.target == Target::Hot(n)),
        CueKind::Memory => {
            !(memory && c.end.is_none() && (hand_set || is_auto_name(&c.name)))
        }
    });
}

/// A name auto cues give: a section kind, then a number or bars or nothing.
fn is_auto_name(name: &str) -> bool {
    crate::sections::CHOICES.iter().any(|kind| {
        let base = match kind {
            SectionKind::Verse(_) => "Verse".to_string(),
            other => other.name(),
        };
        name.strip_prefix(&base).is_some_and(|rest| {
            rest.split_whitespace().all(|w| w.trim_start_matches(['+', '-']).parse::<u32>().is_ok())
        })
    })
}

/// Adds the rules' cues to `track` on `beats`: hot cues only onto empty
/// pads (the first rule for a pad that finds its section wins), memory cues
/// only where there is none yet and while fewer than `memory_limit` memory
/// cues and loops (0: no limit). Returns how many cues were added.
pub fn apply(rules: &[Rule], track: &mut Track, beats: &[(f64, u16)], memory_limit: u32) -> usize {
    let sections = track_sections(track);
    if sections.is_empty() {
        return 0;
    }
    let mut added = 0;
    for cue in plan(rules, &sections, beats, track.duration) {
        let kind = match cue.target {
            Target::Hot(n) if usize::from(n) < HOT_CUES => {
                if track.cues.iter().any(|c| c.kind == CueKind::Hot(n)) {
                    continue;
                }
                CueKind::Hot(n)
            }
            Target::Hot(_) => continue,
            Target::Memory => {
                let memory = track.cues.iter().filter(|c| c.kind == CueKind::Memory);
                let (count, near) = memory.fold((0u32, false), |(n, near), c| {
                    (n + 1, near || (c.start - cue.seconds).abs() < 0.05)
                });
                if near || (memory_limit > 0 && count >= memory_limit) {
                    continue;
                }
                CueKind::Memory
            }
        };
        track.cues.push(Cue {
            kind,
            start: cue.seconds,
            end: None,
            color: cue.color,
            name: cue.name,
            active: false,
            loop_beats: None,
        });
        added += 1;
    }
    added
}

/// A rule in words, as the rules editor reads ("Hot cue B: 16 bars before
/// the end of the 1st Build-up").
pub fn describe(r: &Rule) -> String {
    let place = match (r.bars, r.from_end) {
        (0, false) => "at the start of".to_string(),
        (0, true) => "at the end of".to_string(),
        (b, end) => format!(
            "{} bars {} {}",
            b.unsigned_abs(),
            if b < 0 { "before" } else { "after" },
            if end { "the end of" } else { "the start of" }
        ),
    };
    let which = match r.which {
        Which::Every | Which::EveryBars(_) => r.which.label(),
        _ => format!("the {}", r.which.label()),
    };
    let mut text = format!("{}: {place} {which} {}", r.target.label(), r.section);
    if let Some(n) = r.repeat {
        text += &format!(", + every {n} bars around it");
    }
    match r.inside {
        Some(0) => text += ", nothing inside it",
        Some(n) => text += &format!(", every {n} bars inside it"),
        None => {}
    }
    text
}

/// Rules that fit how tracks were already cued by hand: for each hot cue
/// pad, and for memory cues. Cues auto cues named are left out (they'd only
/// teach it its own rules back).
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub rules: Vec<Rule>,
    /// How many hand-set cues they land on, of how many.
    pub fits: usize,
    pub of: usize,
    /// Another wording that fits almost as often (often the same point).
    pub runner_up: Option<(Vec<Rule>, usize)>,
}

/// Suggestions from `tracks` (each with its beats), hot cue pads first. A
/// pad without a rule fitting at least a quarter of its cues gets none.
pub fn suggest(tracks: &[(Track, Vec<(f64, u16)>)], memory_limit: u32) -> Vec<Suggestion> {
    let rule = |target, section: &str, which, bars, from_end| Rule {
        target,
        section: section.into(),
        which,
        bars,
        from_end,
        repeat: None,
        inside: None,
    };
    let sectioned: Vec<_> = tracks
        .iter()
        .filter(|(_, beats)| beats.len() > 1)
        .map(|(t, beats)| {
            let tolerance = 0.5 * (beats[1].0 - beats[0].0); // half a beat
            (t, beats.as_slice(), track_sections(t), tolerance)
        })
        .filter(|s| !s.2.is_empty())
        .collect();
    let by_hand = |c: &&Cue| !is_auto_name(&c.name);
    let mut out = Vec::new();

    // Hot cues: every simple rule, simplest first (so a tie keeps the
    // plainest wording), tried on every track once.
    let mut candidates = Vec::new();
    for from_end in [false, true] {
        for bars in [0, -16, 16, -8, 8, -32, 32, -4, 4, -24, 24] {
            for kind in crate::sections::CHOICES.iter().map(|k| k.name()) {
                for which in [Which::Nth(1), Which::Nth(2), Which::Nth(3), Which::Last] {
                    candidates.push(rule(Target::Hot(0), &kind, which, bars, from_end));
                }
            }
        }
    }
    let lands: Vec<Vec<Option<f64>>> = candidates
        .iter()
        .map(|c| {
            sectioned
                .iter()
                .map(|(t, beats, sections, _)| {
                    plan(std::slice::from_ref(c), sections, beats, t.duration)
                        .first()
                        .map(|p| p.seconds)
                })
                .collect()
        })
        .collect();
    for pad in 0..HOT_CUES as u8 {
        // (track, where the pad's hand-set cue is).
        let cued: Vec<(usize, f64)> = sectioned
            .iter()
            .enumerate()
            .filter_map(|(i, (t, ..))| {
                t.cues
                    .iter()
                    .filter(by_hand)
                    .find(|c| c.kind == CueKind::Hot(pad))
                    .map(|c| (i, c.start))
            })
            .collect();
        let mut scored: Vec<(usize, usize)> = lands
            .iter()
            .enumerate()
            .map(|(c, land)| {
                let fits = cued
                    .iter()
                    .filter(|&&(i, at)| land[i].is_some_and(|l| (l - at).abs() <= sectioned[i].3))
                    .count();
                (c, fits)
            })
            .collect();
        // Most fits first; the order above breaks ties.
        scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let Some(&(best, fits)) = scored.first().filter(|s| s.1 >= 3 && s.1 * 4 >= cued.len()) else {
            continue;
        };
        let target = |c: usize| Rule { target: Target::Hot(pad), ..candidates[c].clone() };
        out.push(Suggestion {
            rules: vec![target(best)],
            fits,
            of: cued.len(),
            runner_up: scored.get(1).filter(|s| s.1 * 10 >= fits * 9).map(|&(c, f)| (vec![target(c)], f)),
        });
    }

    // Memory cues: whole sets, scored by applying them (the limit, which
    // cues it keeps first) where the track's hand-set memory cues were.
    let memory = |section: &str, which, repeat, inside, from_end| Rule {
        repeat,
        inside,
        ..rule(Target::Memory, section, which, 0, from_end)
    };
    let end = Rule { bars: -16, ..rule(Target::Memory, "Drop", Which::Last, 0, true) };
    let drops = |inside| memory("Drop", Which::Every, Some(16), inside, false);
    let sets: Vec<Vec<Rule>> = vec![
        vec![memory(ANY_SECTION, Which::EveryBars(16), None, None, false)],
        vec![memory(ANY_SECTION, Which::Nth(1), Some(16), None, false)],
        vec![drops(None)],
        vec![drops(Some(32))],
        vec![drops(Some(0))],
        vec![memory("Drop", Which::Every, Some(16), None, true)],
        vec![drops(None), end.clone()],
        vec![drops(Some(32)), end.clone()],
        vec![drops(Some(0)), end],
    ];
    // Hand-set memory cues (loops aside), per track.
    let hand: Vec<Vec<f64>> = sectioned
        .iter()
        .map(|(t, ..)| {
            let mine = t.cues.iter().filter(by_hand);
            mine.filter(|c| c.kind == CueKind::Memory && c.end.is_none()).map(|c| c.start).collect()
        })
        .collect();
    let of: usize = hand.iter().map(Vec::len).sum();
    if of > 0 {
        let mut scored: Vec<(usize, usize, usize)> = sets
            .iter()
            .enumerate()
            .map(|(s, set)| {
                let (mut fits, mut set_cues) = (0, 0);
                for ((t, beats, _, tolerance), mine) in sectioned.iter().zip(&hand) {
                    if mine.is_empty() {
                        continue;
                    }
                    let mut copy = (*t).clone();
                    copy.cues.retain(|c| c.kind != CueKind::Memory || c.end.is_some());
                    apply(set, &mut copy, beats, memory_limit);
                    let set_at: Vec<f64> = copy
                        .cues
                        .iter()
                        .filter(|c| c.kind == CueKind::Memory && c.end.is_none())
                        .map(|c| c.start)
                        .collect();
                    set_cues += set_at.len();
                    fits += mine.iter().filter(|m| set_at.iter().any(|a| (a - *m).abs() <= *tolerance)).count();
                }
                (s, fits, set_cues)
            })
            .collect();
        // Fits the hand-set cues best, counting cues set where there were
        // none against it (F1).
        let score = |&(_, fits, set_cues): &(usize, usize, usize)| 2 * fits * 1000 / (of + set_cues).max(1);
        scored.sort_by(|a, b| score(b).cmp(&score(a)).then(a.0.cmp(&b.0)));
        let (best, fits, _) = scored[0];
        if fits >= 3 && fits * 4 >= of {
            out.push(Suggestion {
                rules: sets[best].clone(),
                fits,
                of,
                runner_up: scored
                    .get(1)
                    .filter(|s| score(s) * 10 >= score(&scored[0]) * 9)
                    .map(|s| (sets[s.0].clone(), s.1)),
            });
        }
    }
    out
}

#[cfg(test)]
fn rule_for_test(target: Target, section: &str, which: Which) -> Rule {
    Rule {
        target,
        section: section.into(),
        which,
        bars: 0,
        from_end: false,
        repeat: None,
        inside: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 120 BPM: a beat every 0.5 s, a bar every 2 s, from 0.
    fn beats() -> Vec<(f64, u16)> {
        (0..400).map(|i| (f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect()
    }

    fn sections() -> Vec<(f64, String)> {
        [
            (0.0, "Intro"),
            (16.0, "Build-up"),
            (32.0, "Drop"),
            (64.0, "Drop"),
            (96.0, "Break"),
            (112.0, "Build-up"),
            (120.0, "Build-up"),
            (128.0, "Drop"),
            (180.0, "Outro"),
        ]
        .into_iter()
        .map(|(s, k)| (s, k.to_string()))
        .collect()
    }

    fn rule(target: Target, section: &str, which: Which, bars: i32) -> Rule {
        Rule {
            target,
            section: section.into(),
            which,
            bars,
            from_end: false,
            repeat: None,
            inside: None,
        }
    }

    fn times(rules: &[Rule]) -> Vec<f64> {
        let mut t: Vec<f64> =
            plan(rules, &sections(), &beats(), 200.0).iter().map(|p| p.seconds).collect();
        t.sort_by(f64::total_cmp);
        t
    }

    #[test]
    fn runs_of_one_kind_count_once() {
        // The 2nd build-up is the one at 112 s, not the piece at 120 s.
        assert_eq!(times(&[rule(Target::Hot(2), "Build-up", Which::Nth(2), 0)]), [112.0]);
        // The 2nd drop is at 128 s: 32 → 64 is one drop.
        assert_eq!(times(&[rule(Target::Hot(3), "Drop", Which::Nth(2), 0)]), [128.0]);
        assert_eq!(times(&[rule(Target::Memory, "Drop", Which::Every, 0)]), [32.0, 128.0]);
        assert_eq!(times(&[rule(Target::Memory, "Drop", Which::Last, 0)]), [128.0]);
    }

    #[test]
    fn bars_before_and_after_follow_the_grid() {
        // 16 bars = 32 s at 120 BPM.
        assert_eq!(times(&[rule(Target::Hot(1), "Drop", Which::Nth(1), -16)]), [0.0]);
        assert_eq!(times(&[rule(Target::Hot(1), "Drop", Which::Nth(1), 8)]), [48.0]);
        // Before the start of the track: left out.
        assert!(times(&[rule(Target::Hot(1), "Build-up", Which::Nth(1), -16)]).is_empty());
        // A section that isn't there: nothing.
        assert!(times(&[rule(Target::Hot(1), "Drop", Which::Nth(3), 0)]).is_empty());
        // Every, for a hot cue: the first.
        assert_eq!(times(&[rule(Target::Hot(1), "Build-up", Which::Every, 0)]), [16.0]);
    }

    #[test]
    fn names_say_where() {
        let p =
            plan(&[rule(Target::Hot(3), "Drop", Which::Nth(2), -16)], &sections(), &beats(), 200.0);
        assert_eq!(p[0].name, "Drop 2 -16");
        assert!(p[0].color.is_some());
    }

    fn track() -> Track {
        let mut collection = rofloxbox_library::Collection::default();
        collection.merge(vec![rofloxbox_library::ScannedFile {
            path: "/a.wav".into(),
            ..Default::default()
        }]);
        let mut t = collection.tracks[0].clone();
        t.duration = 200.0;
        t.analysed_sections = sections()
            .into_iter()
            .map(|(start, kind)| rofloxbox_library::SectionMark { start, kind })
            .collect();
        t
    }

    #[test]
    fn only_empty_pads_and_new_memory_cues() {
        let mut t = track();
        t.cues.push(Cue {
            kind: CueKind::Hot(1),
            start: 5.0,
            end: None,
            color: None,
            name: "mine".into(),
            active: false,
            loop_beats: None,
        });
        let rules = [
            rule(Target::Hot(1), "Build-up", Which::Nth(1), 0),
            rule(Target::Hot(3), "Drop", Which::Nth(1), 0),
            // A fallback for D: taken only when the first rule finds nothing.
            rule(Target::Hot(3), "Break", Which::Nth(1), 0),
            rule(Target::Memory, "Drop", Which::Every, 0),
        ];
        assert_eq!(apply(&rules, &mut t, &beats(), 10), 3);
        let hot = |n| t.cues.iter().find(|c| c.kind == CueKind::Hot(n)).map(|c| c.start);
        assert_eq!((hot(1), hot(3)), (Some(5.0), Some(32.0)));
        // Again: nothing new.
        assert_eq!(apply(&rules, &mut t, &beats(), 10), 0);
        // Hand-set sections win over the analysis'.
        let mut t = track();
        t.sections = vec![rofloxbox_library::SectionMark { start: 50.0, kind: "Drop".into() }];
        apply(&rules[1..2], &mut t, &beats(), 10);
        assert_eq!(t.cues[0].start, 50.0);
    }

    #[test]
    fn recue_replaces_only_what_rules_set() {
        let mut t = track();
        let cue = |kind, start, name: &str| Cue {
            kind,
            start,
            end: None,
            color: None,
            name: name.into(),
            active: false,
            loop_beats: None,
        };
        t.cues = vec![
            cue(CueKind::Hot(0), 1.0, "my A"),
            cue(CueKind::Hot(3), 2.0, "Drop"),
            cue(CueKind::Memory, 3.0, ""),
            cue(CueKind::Memory, 4.0, "Drop 2 -16"),
        ];
        let rules = [
            rule(Target::Hot(3), "Drop", Which::Nth(2), 0),
            rule(Target::Memory, "Break", Which::Every, 0),
        ];
        let mut all = t.clone();
        clear_for_recue(&rules, &mut t, false);
        let left: Vec<f64> = t.cues.iter().map(|c| c.start).collect();
        assert_eq!(left, [1.0, 3.0]);
        // Also the hand-set memory cue; a memory loop stays.
        all.cues.push(Cue { end: Some(6.0), ..cue(CueKind::Memory, 5.0, "") });
        clear_for_recue(&rules, &mut all, true);
        let left: Vec<f64> = all.cues.iter().map(|c| c.start).collect();
        assert_eq!(left, [1.0, 5.0]);
        apply(&rules, &mut t, &beats(), 10);
        let d = t.cues.iter().find(|c| c.kind == CueKind::Hot(3)).unwrap();
        assert_eq!(d.start, 128.0);
    }

    #[test]
    fn phrases_restart_at_each_section() {
        // Intro 0–16 s (8 bars), build-up 16–32, drop 32–96 (one run of 32
        // bars), break 96–112, build-up 112–128, drop 128–180, outro.
        let rule = rule(Target::Memory, ANY_SECTION, Which::EveryBars(16), 0);
        assert_eq!(
            times(&[rule]),
            [0.0, 16.0, 32.0, 64.0, 96.0, 112.0, 128.0, 160.0, 180.0]
        );
        // Every 16 bars of the drops only.
        let drops = super::rule_for_test(Target::Memory, "Drop", Which::EveryBars(16));
        assert_eq!(times(&[drops]), [32.0, 64.0, 128.0, 160.0]);
        // A memory cue limit keeps the earliest.
        let mut t = track();
        let rule = super::rule_for_test(Target::Memory, ANY_SECTION, Which::EveryBars(16));
        assert_eq!(apply(&[rule], &mut t, &beats(), 3), 3);
        let starts: Vec<f64> = t.cues.iter().map(|c| c.start).collect();
        assert_eq!(starts, [0.0, 16.0, 32.0]);
    }

    #[test]
    fn every_16_bars_counted_from_the_drop() {
        // Drop 32–96 s; 16 bars = 32 s; the grid runs 0–200 s.
        let mut from_start = rule(Target::Memory, "Drop", Which::Nth(1), 0);
        from_start.repeat = Some(16);
        assert_eq!(times(&[from_start.clone()]), [0.0, 32.0, 64.0, 96.0, 128.0, 160.0, 192.0]);
        // From the drop's end (96 s, where the break starts), 8 bars off:
        // the grid shifts with it.
        let mut sections = sections();
        sections[3] = (80.0, "Drop".into());
        sections[4] = (104.0, "Break".into());
        let mut from_end = from_start;
        from_end.from_end = true;
        let mut p = plan(&[from_end], &sections, &beats(), 200.0);
        p.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
        let t: Vec<f64> = p.iter().map(|p| p.seconds).collect();
        assert_eq!(t, [8.0, 40.0, 72.0, 104.0, 136.0, 168.0]);
        assert_eq!(p[3].name, "Drop end");
    }

    #[test]
    fn every_drop_counts_its_own_phrases() {
        // 120 BPM (a bar = 2 s): drop 32–96 s, an 8-bar break 96–112, a
        // 16-bar build-up 112–144, the 2nd drop 144–208, outro to 240.
        let sections: Vec<(f64, String)> = [
            (0.0, "Intro"),
            (16.0, "Build-up"),
            (32.0, "Drop"),
            (96.0, "Break"),
            (112.0, "Build-up"),
            (144.0, "Drop"),
            (208.0, "Outro"),
        ]
        .into_iter()
        .map(|(s, k)| (s, k.to_string()))
        .collect();
        let beats: Vec<(f64, u16)> = (0..480).map(|i| (f64::from(i) * 0.5, (i % 4 + 1) as u16)).collect();
        let mut every = rule(Target::Memory, "Drop", Which::Every, 0);
        every.repeat = Some(16);
        let mut p = plan(&[every], &sections, &beats, 240.0);
        let names: Vec<String> = p.iter().map(|p| p.name.clone()).collect();
        // Both drops and the break between them come first (kept under a
        // limit).
        assert_eq!(names[..3], ["Drop", "Break", "Drop 2"]);
        p.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
        let t: Vec<f64> = p.iter().map(|p| p.seconds).collect();
        // The 2nd build-up and drop line up with the 2nd drop, not with
        // 16-bar steps from the 1st; the break gets its own cue.
        assert_eq!(t, [0.0, 32.0, 64.0, 96.0, 112.0, 144.0, 176.0, 208.0]);
        assert_eq!(p[3].name, "Break");
    }

    /// Bensley – Sinking Ship (174 BPM) as RofLoxBox's analysis splits it:
    /// a 48-bar drop, an 8-bar break, a 16-bar build-up, the 2nd drop.
    #[test]
    fn bensley_gets_a_cue_on_both_drops_and_the_build_up() {
        let beat = 60.0 / 174.0;
        let beats: Vec<(f64, u16)> =
            (0..600).map(|i| (11.75 - 32.0 * beat + f64::from(i) * beat, (i % 4 + 1) as u16)).collect();
        let at = |bars: f64| 11.75 + bars * 4.0 * beat;
        let sections: Vec<(f64, String)> = [
            (0.0, "Intro"),
            (at(0.0), "Build-up"),
            (at(32.0), "Drop"),
            (at(64.0), "Drop"),
            (at(80.0), "Break"),
            (at(88.0), "Build-up"),
            (at(104.0), "Drop"),
            (at(136.0), "Outro"),
        ]
        .into_iter()
        .map(|(s, k)| (s, k.to_string()))
        .collect();
        let mut every = rule(Target::Memory, "Drop", Which::Every, 0);
        every.repeat = Some(16);
        let mut t = track();
        t.duration = 204.88;
        t.analysed_sections = sections
            .into_iter()
            .map(|(start, kind)| rofloxbox_library::SectionMark { start, kind })
            .collect();
        assert_eq!(apply(&[every], &mut t, &beats, 10), 10);
        let mut bars: Vec<i64> =
            t.cues.iter().map(|c| ((c.start - 11.75) / (4.0 * beat)).round() as i64).collect();
        bars.sort_unstable();
        // Build-up, -16, drop, +16, +32, break, build-up, 2nd drop, +16, outro.
        assert_eq!(bars, [0, 16, 32, 48, 64, 80, 88, 104, 120, 136]);
    }

    /// Netsky – Everyday (174 BPM): two 80-bar drops. Skipping their
    /// insides leaves cues for the second half.
    #[test]
    fn netsky_saves_memory_cues_for_the_end() {
        let beat = 60.0 / 174.0;
        let bar = 4.0 * beat;
        let beats: Vec<(f64, u16)> =
            (0..930).map(|i| (1.07 + f64::from(i) * beat, (i % 4 + 1) as u16)).collect();
        let at = |bars: f64| 1.07 + bars * bar;
        let sections: Vec<(f64, String)> = [
            (0.0, "Intro"),
            (at(8.0), "Build-up"),
            (at(32.0), "Drop"),
            (at(112.0), "Break"),
            (at(120.0), "Build-up"),
            (at(144.0), "Drop"),
            (at(224.0), "Outro"),
        ]
        .into_iter()
        .map(|(s, k)| (s, k.to_string()))
        .collect();
        let mut every = rule(Target::Memory, "Drop", Which::Every, 0);
        every.repeat = Some(16);
        let bars_of = |rule: &Rule| -> Vec<i64> {
            let mut t = track();
            t.duration = 319.48;
            t.analysed_sections = sections
                .iter()
                .map(|(start, kind)| rofloxbox_library::SectionMark { start: *start, kind: kind.clone() })
                .collect();
            apply(std::slice::from_ref(rule), &mut t, &beats, 10);
            let mut bars: Vec<i64> =
                t.cues.iter().map(|c| ((c.start - 1.07) / bar).round() as i64).collect();
            bars.sort_unstable();
            bars
        };
        // Through the drops: the limit runs out before the 2nd drop's end.
        assert!(!bars_of(&every).contains(&224));
        every.inside = Some(0);
        // Intro, -16, drop, its end (the break), the build-up's phrase, the
        // 2nd drop, its end (the outro).
        assert_eq!(bars_of(&every), [0, 16, 32, 112, 128, 144, 224]);
        // Every 32 bars inside the drops: the 2nd drop's last one gives way
        // to the limit, its end (the outro) stays.
        every.inside = Some(32);
        assert_eq!(bars_of(&every), [0, 16, 32, 64, 96, 112, 128, 144, 176, 224]);
        // Plus a cue 16 bars before the last drop ends (a mix-out point),
        // kept under the limit ahead of the phrases.
        let mut end = rule(Target::Memory, "Drop", Which::Last, -16);
        end.from_end = true;
        let both = [every.clone(), end];
        let mut t = track();
        t.duration = 319.48;
        t.analysed_sections = sections
            .iter()
            .map(|(start, kind)| rofloxbox_library::SectionMark { start: *start, kind: kind.clone() })
            .collect();
        apply(&both, &mut t, &beats, 10);
        let mut bars: Vec<i64> = t.cues.iter().map(|c| ((c.start - 1.07) / bar).round() as i64).collect();
        bars.sort_unstable();
        assert_eq!(bars, [0, 16, 32, 64, 96, 112, 128, 144, 208, 224]);
    }

    #[test]
    fn only_uncued_tracks_are_cued_by_themselves() {
        let rules = [rule(Target::Hot(1), "Drop", Which::Nth(1), -16)];
        let mut t = track();
        assert!(uncued(&rules, &t));
        // A on its own (a pad no rule uses), or a memory loop: still uncued.
        t.cues.push(Cue { kind: CueKind::Hot(0), ..t_cue(1.0) });
        t.cues.push(Cue { end: Some(3.0), ..t_cue(2.0) });
        assert!(uncued(&rules, &t));
        // A memory cue, or the rules' pad taken: cued already.
        let mut m = t.clone();
        m.cues.push(t_cue(4.0));
        assert!(!uncued(&rules, &m));
        t.cues.push(Cue { kind: CueKind::Hot(1), ..t_cue(5.0) });
        assert!(!uncued(&rules, &t));
    }

    fn t_cue(start: f64) -> Cue {
        Cue {
            kind: CueKind::Memory,
            start,
            end: None,
            color: None,
            name: String::new(),
            active: false,
            loop_beats: None,
        }
    }

    #[test]
    fn a_backup_gives_back_the_cues() {
        let mut t = track();
        t.path = "/music/a.mp3".into();
        t.cues = vec![t_cue(1.0), Cue { kind: CueKind::Hot(0), ..t_cue(2.0) }];
        let backup = CueBackup::of(std::slice::from_ref(&t), "now".into());
        let read: CueBackup =
            serde_json::from_str(&serde_json::to_string(&backup).unwrap()).unwrap();
        assert_eq!(read.cues_for(&t.path), Some(&t.cues));
        assert_eq!(read.cues_for(std::path::Path::new("/music/b.mp3")), None);
    }

    #[test]
    fn suggests_what_most_tracks_were_cued_like() {
        // B on the 1st drop (32 s) on 8 of 10 tracks; C nowhere in particular.
        let tracks: Vec<(Track, Vec<(f64, u16)>)> = (0..10)
            .map(|i| {
                let mut t = track();
                let b = if i < 8 { 32.0 } else { 77.25 };
                let c = 5.25 + f64::from(i) * 13.7;
                t.cues = vec![
                    Cue { kind: CueKind::Hot(1), ..t_cue(b) },
                    Cue { kind: CueKind::Hot(2), ..t_cue(c) },
                    // Auto cues aren't learnt from.
                    Cue { kind: CueKind::Hot(3), name: "Drop".into(), ..t_cue(32.0) },
                ];
                (t, beats())
            })
            .collect();
        let s = suggest(&tracks, 10);
        let b = s.iter().find(|s| s.rules[0].target == Target::Hot(1)).unwrap();
        assert_eq!((b.fits, b.of), (8, 10));
        assert_eq!(b.rules[0], rule(Target::Hot(1), "Drop", Which::Nth(1), 0));
        assert!(!s.iter().any(|s| s.rules[0].target == Target::Hot(2)), "{s:?}");
        assert!(!s.iter().any(|s| s.rules[0].target == Target::Hot(3)), "{s:?}");
    }

    #[test]
    fn rules_read_as_in_the_editor() {
        let mut r = rule(Target::Hot(1), "Drop", Which::Nth(1), -16);
        assert_eq!(describe(&r), "Hot cue B: 16 bars before the start of the 1st Drop");
        r.from_end = true;
        r.which = Which::Last;
        assert_eq!(describe(&r), "Hot cue B: 16 bars before the end of the last Drop");
    }

    #[test]
    fn suggests_memory_cues_counted_from_the_drop() {
        // Memory cues on each drop and every 16 bars (32 s) around it.
        let tracks: Vec<(Track, Vec<(f64, u16)>)> = (0..6)
            .map(|_| {
                let mut t = track();
                t.cues = [0.0, 32.0, 64.0, 96.0, 128.0, 160.0, 192.0].map(t_cue).to_vec();
                (t, beats())
            })
            .collect();
        let s = suggest(&tracks, 10);
        let m = s.iter().find(|s| s.rules[0].target == Target::Memory).unwrap();
        assert_eq!((m.fits, m.of), (42, 42), "{m:?}");
    }

    /// On a real library: `ROFLOXBOX_DATA_DIR=<a copy> cargo test --release
    /// -p rofloxbox-app real_library_suggestions -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_library_suggestions() {
        let started = std::time::Instant::now();
        let collection =
            rofloxbox_library::Collection::open(&rofloxbox_library::collection_path()).unwrap();
        let tracks: Vec<(Track, Vec<(f64, u16)>)> = collection
            .tracks
            .iter()
            .map(|t| (t.clone(), t.beats(t.duration.max(1.0) + 1.0)))
            .collect();
        let loaded = started.elapsed();
        let s = suggest(&tracks, 10);
        println!("{} tracks, loaded in {loaded:?}, suggested in {:?}", tracks.len(), started.elapsed() - loaded);
        for s in &s {
            let show = |rules: &[Rule]| {
                rules
                    .iter()
                    .map(|r| format!("{} | bars {} | end {} | {} | {} | repeat {:?} inside {:?}", r.target.label(), r.bars, r.from_end, r.which.label(), r.section, r.repeat, r.inside))
                    .collect::<Vec<_>>()
                    .join("  +  ")
            };
            println!("{}  →  {}/{} ({}%)", show(&s.rules), s.fits, s.of, 100 * s.fits / s.of.max(1));
            if let Some((r, f)) = &s.runner_up {
                println!("      or {}  →  {f}", show(r));
            }
        }
    }

    #[test]
    fn memory_limit_holds() {
        let mut t = track();
        assert_eq!(apply(&[rule(Target::Memory, "Drop", Which::Every, 0)], &mut t, &beats(), 1), 1);
    }
}
