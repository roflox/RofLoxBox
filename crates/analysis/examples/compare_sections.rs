//! Scores section analysis against reference sections from a TSV file, one
//! track per line: `audio path \t grid \t sections`, where the grid is
//! `start,bpm,beat|…` tempo markers (or `-` to find one) and the sections
//! are `fraction:kind,…` (where each starts, as a share of the track).
//! Kinds: Intro, Build, Drop, Break, Outro, Verse, Chorus.
//!
//! `cargo run --release -p rofloxbox-analysis --example compare_sections -- refs.tsv [--list] [--tune]`
//!
//! `--tune` searches the settings on the even-numbered tracks; both halves
//! are scored after.
//!
//! `--save=FILE` keeps each track's result; `--against=FILE` lists the
//! tracks that differ from such a file. `--bars` (with `--list`) prints how
//! much changes at each bar near a section start.
//!
//! Prints, over all tracks: how many reference section starts we have
//! within a bar, how many drop starts we find (and how many of ours fall
//! inside a reference build-up: the drop called too early), and the share
//! of time with the same kind.
use std::path::Path;

use anyhow::{Context, Result};
use rofloxbox_analysis::beats::{DEFAULT_RANGE, beat_grid};
use rofloxbox_analysis::structure::{
    Label, LabelSettings, PhraseInput, PhraseSettings, Style, bar_scores, beat_features, phrase_changes,
    phrase_measures, phrases,
};

/// One reference track, measured.
struct Track {
    name: String,
    duration: f64,
    /// Beat times with bar positions.
    beats: Vec<(f64, u16)>,
    /// The track measured for the phrase search (`None` without a downbeat).
    input: Option<PhraseInput>,
    /// (start, kind) of the reference sections, starts on our downbeats.
    truth: Vec<(f64, &'static str)>,
}

fn kind(name: &str) -> &'static str {
    match name {
        "Intro" => "Intro",
        "Build" => "Build",
        "Drop" => "Drop",
        "Break" => "Break",
        "Outro" => "Outro",
        "Verse" | "Verse 1" => "Verse",
        "Chorus" => "Chorus",
        _ => "Other",
    }
}

fn label_kind(label: Label) -> &'static str {
    match label {
        Label::Intro => "Intro",
        Label::Up => "Build",
        Label::UpChorus => "BuildDrop",
        Label::Chorus => "Drop",
        Label::Down => "Break",
        Label::Outro => "Outro",
        Label::Verse => "Verse",
    }
}

/// Beats of tempo markers `(start, bpm, beat of bar)` up to `duration`.
fn marker_beats(markers: &[(f64, f64, u16)], duration: f64) -> Vec<(f64, u16)> {
    let mut beats = Vec::new();
    for (i, &(start, bpm, beat)) in markers.iter().enumerate() {
        let end = markers.get(i + 1).map_or(duration, |m| m.0);
        let step = 60.0 / bpm;
        let mut n = 0u32;
        loop {
            let time = start + f64::from(n) * step;
            if time >= end - 1e-6 {
                break;
            }
            beats.push((time, ((u32::from(beat) - 1 + n) % 4 + 1) as u16));
            n += 1;
        }
    }
    beats
}

fn prepare(line: &str) -> Result<Track> {
    let mut parts = line.split('\t');
    let path = Path::new(parts.next().context("path")?);
    let grid = parts.next().context("grid")?;
    let sections = parts.next().context("sections")?;
    let audio = rofloxbox_audio::decode_file(path)?;
    let duration = audio.duration_secs();
    let samples = audio.to_f32();
    let mut beats = if grid == "-" {
        let g = beat_grid(&samples, audio.sample_rate, DEFAULT_RANGE).context("no grid")?;
        // Beats before the first found one, back to the start.
        let step = 60.0 / g.bpm;
        let back = (g.first_beat / step).floor();
        let start = g.first_beat - back * step;
        let number = ((i64::from(g.first_number) - 1 - back as i64).rem_euclid(4) + 1) as u16;
        marker_beats(&[(start, g.bpm, number)], duration)
    } else {
        let markers: Vec<(f64, f64, u16)> = grid
            .split('|')
            .filter_map(|m| {
                let mut f = m.split(',');
                Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?.parse().ok()?))
            })
            .collect();
        marker_beats(&markers, duration)
    };
    beats.retain(|b| b.0 >= 0.0);
    let times: Vec<f64> = beats.iter().map(|b| b.0).collect();
    let features = beat_features(&samples, audio.sample_rate, &times);
    let downbeats: Vec<f64> = beats.iter().filter(|b| b.1 == 1).map(|b| b.0).collect();
    let snap = |t: f64| {
        if t < 1.0 {
            return 0.0;
        }
        let d = downbeats
            .iter()
            .copied()
            .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
            .unwrap_or(t);
        if std::env::var_os("RESIDUALS").is_some() {
            let beat = beats.get(1).map_or(0.5, |b| b.0 - beats[0].0);
            eprintln!("residual {:+.2}", (t - d) / beat);
        }
        d
    };
    let truth = sections
        .split(',')
        .filter_map(|s| {
            let (f, k) = s.split_once(':')?;
            // `s12.5`: seconds; otherwise a share of the track.
            let at = match f.strip_prefix('s') {
                Some(seconds) => seconds.parse::<f64>().ok()?,
                None => f.parse::<f64>().ok()? * duration,
            };
            Some((snap(at), kind(k)))
        })
        .collect();
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let input = beats.iter().position(|b| b.1 == 1).map(|d| PhraseInput::new(&features, d));
    Ok(Track { name, duration, beats, input, truth })
}

/// Our sections of a track: (start, kind) per phrase, and the phrase starts.
fn ours(t: &Track, phrase: &PhraseSettings, label: &LabelSettings) -> Vec<(f64, &'static str)> {
    let Some(input) = &t.input else { return Vec::new() };
    // `PLAIN=1`: without what is usual in the style.
    let style = if std::env::var_os("PLAIN").is_some() {
        Style::Other
    } else {
        Style::from_beats(t.beats.iter().map(|b| b.0))
    };
    phrases(input, t.beats.len(), phrase, label, style)
        .iter()
        .map(|p| (if p.start == 0 { 0.0 } else { t.beats[p.start].0 }, label_kind(p.label)))
        .collect()
}

#[derive(Default, Clone, Copy)]
struct Totals {
    /// Reference section starts (after 0), and those we have within a bar.
    starts: usize,
    starts_hit: usize,
    /// Our phrase starts, and those on a reference start.
    ours: usize,
    ours_hit: usize,
    /// Reference drop starts, those we have (a drop starting within a bar).
    drops: usize,
    drops_hit: usize,
    /// Our drop starts, those inside a reference build-up.
    our_drops: usize,
    early: usize,
    /// Reference build-up starts, those we have; our build-up starts.
    builds: usize,
    builds_hit: usize,
    our_builds: usize,
    same: f64,
    all: f64,
}

impl Totals {
    fn add(&mut self, o: &Totals) {
        self.starts += o.starts;
        self.starts_hit += o.starts_hit;
        self.ours += o.ours;
        self.ours_hit += o.ours_hit;
        self.drops += o.drops;
        self.drops_hit += o.drops_hit;
        self.our_drops += o.our_drops;
        self.early += o.early;
        self.builds += o.builds;
        self.builds_hit += o.builds_hit;
        self.our_builds += o.our_builds;
        self.same += o.same;
        self.all += o.all;
    }

    fn boundary_f(&self) -> f64 {
        let r = self.starts_hit as f64 / self.starts.max(1) as f64;
        let p = self.ours_hit as f64 / self.ours.max(1) as f64;
        if r + p > 0.0 { 2.0 * r * p / (r + p) } else { 0.0 }
    }

    fn text(&self) -> String {
        format!(
            "starts {}/{} found, {}/{} of ours right (F {:.1}%) | drops {}/{} found ({:.1}%), {} of our {} drops inside a build-up | build-ups {}/{} found, {} of ours | same kind {:.1}% of time",
            self.starts_hit,
            self.starts,
            self.ours_hit,
            self.ours,
            100.0 * self.boundary_f(),
            self.drops_hit,
            self.drops,
            100.0 * self.drops_hit as f64 / self.drops.max(1) as f64,
            self.early,
            self.our_drops,
            self.builds_hit,
            self.builds,
            self.our_builds,
            100.0 * self.same / self.all.max(1e-9),
        )
    }
}

fn score(t: &Track, guess: &[(f64, &'static str)]) -> Totals {
    // A build-up/drop counts as a build-up: the references have no such kind.
    let guess: Vec<(f64, &'static str)> =
        guess.iter().map(|&(t, k)| (t, if k == "BuildDrop" { "Build" } else { k })).collect();
    let guess = guess.as_slice();
    let bar = t.beats.get(4).map_or(2.0, |b| b.0 - t.beats[0].0);
    let near = |list: &[f64], x: f64| list.iter().any(|y| (y - x).abs() < bar * 0.6);
    let truth_starts: Vec<f64> = t.truth.iter().skip(1).map(|s| s.0).collect();
    let our_starts: Vec<f64> = guess.iter().skip(1).map(|s| s.0).collect();
    let starts_of = |list: &[(f64, &str)], k: &str| -> Vec<f64> {
        list.windows(2).filter(|w| w[1].1 == k && w[0].1 != k).map(|w| w[1].0).collect()
    };
    let drop_starts = |list: &[(f64, &str)]| starts_of(list, "Drop");
    let truth_drops = drop_starts(&t.truth);
    let our_drops = drop_starts(guess);
    let truth_builds = starts_of(&t.truth, "Build");
    let our_builds = starts_of(guess, "Build");
    let kind_at = |list: &[(f64, &'static str)], at: f64| {
        list.iter().rev().find(|s| s.0 <= at + 1e-6).map_or("Intro", |s| s.1)
    };
    let step = 0.25;
    let steps = (t.duration / step) as usize;
    let same = (0..steps)
        .filter(|&i| {
            let at = i as f64 * step;
            let (a, b) = (kind_at(&t.truth, at), kind_at(guess, at));
            a == b || (a == "Chorus" && b == "Drop")
        })
        .count();
    Totals {
        starts: truth_starts.len(),
        starts_hit: truth_starts.iter().filter(|&&x| near(&our_starts, x)).count(),
        ours: our_starts.len(),
        ours_hit: our_starts.iter().filter(|&&x| near(&truth_starts, x)).count(),
        drops: truth_drops.len(),
        drops_hit: truth_drops.iter().filter(|&&x| near(&our_drops, x)).count(),
        our_drops: our_drops.len(),
        early: our_drops
            .iter()
            .filter(|&&x| !near(&truth_drops, x) && kind_at(&t.truth, x + bar * 0.5) == "Build")
            .count(),
        builds: truth_builds.len(),
        builds_hit: truth_builds.iter().filter(|&&x| near(&our_builds, x)).count(),
        our_builds: our_builds.len(),
        same: same as f64 * step,
        all: steps as f64 * step,
    }
}

/// What tuning maximises: drop and build-up starts found and right, section starts
/// found and right, and the share of time with the same kind; drops called
/// inside a build-up count against.
fn objective(t: &Totals) -> f64 {
    let r = t.drops_hit as f64 / t.drops.max(1) as f64;
    let p = (t.our_drops - t.early.min(t.our_drops)) as f64 / t.our_drops.max(1) as f64;
    let drop_f = if r + p > 0.0 { 2.0 * r * p / (r + p) } else { 0.0 };
    let (br, bp) = (
        t.builds_hit as f64 / t.builds.max(1) as f64,
        t.builds_hit as f64 / t.our_builds.max(1) as f64,
    );
    let build_f = if br + bp > 0.0 { 2.0 * br * bp / (br + bp) } else { 0.0 };
    2.0 * drop_f + 1.5 * build_f + t.boundary_f() + t.same / t.all.max(1e-9)
}

/// Coordinate search over the settings, on the even-numbered tracks.
fn tune(
    tracks: &[Track],
    mut phrase: PhraseSettings,
    mut label: LabelSettings,
) -> (PhraseSettings, LabelSettings) {
    let train: Vec<&Track> = tracks.iter().step_by(2).collect();
    let eval = |p: &PhraseSettings, l: &LabelSettings| {
        let mut t = Totals::default();
        for tr in &train {
            t.add(&score(tr, &ours(tr, p, l)));
        }
        objective(&t)
    };
    let mut best = eval(&phrase, &label);
    println!("start {best:.4}");
    for round in 0..4 {
        let step = [0.5, 0.25, 0.125, 0.0625][round];
        let mut improved = true;
        while improved {
            improved = false;
            // Each setting as a mutable reference, by index.
            for k in 0..40 {
                for dir in [-1.0, 1.0] {
                    let (mut p, mut l) = (phrase, label);
                    let slot: Option<&mut f64> = match k {
                        0..=9 => Some(&mut p.group_weights[k]),
                        10..=12 => Some(&mut p.side_weights[k - 10]),
                        13 => Some(&mut p.change),
                        14..=16 => Some(&mut p.lines[k - 14]),
                        17 => Some(&mut p.cost),
                        18 => Some(&mut p.lengths),
                        19..=22 => Some(&mut p.repetition[k - 19]),
                        23..=30 => Some(&mut l.energy_weights[k - 23]),
                        31 => Some(&mut l.chorus),
                        32 => Some(&mut l.down),
                        33 => Some(&mut l.kick),
                        34 => Some(&mut l.before_chorus),
                        35 => Some(&mut l.after_chorus),
                        36 => Some(&mut l.intro),
                        _ => None,
                    };
                    let Some(v) = slot else { continue };
                    *v += dir * step;
                    if k < 23 && k != 17 && *v < 0.0 {
                        continue;
                    }
                    let score = eval(&p, &l);
                    if score > best + 1e-6 {
                        (best, phrase, label, improved) = (score, p, l, true);
                        println!("round {round} setting {k} -> {score:.4}");
                    }
                }
            }
        }
    }
    (phrase, label)
}

fn timeline(list: &[(f64, &str)], bar: f64) -> String {
    let short = |k: &str| match k {
        "Intro" => "In",
        "Build" => "Bu",
        "BuildDrop" => "BD",
        "Drop" => "Dr",
        "Break" => "Br",
        "Outro" => "Ou",
        "Verse" => "Ve",
        "Chorus" => "Ch",
        _ => "??",
    };
    list.iter().map(|(t, k)| format!("{}@{:.0}", short(k), t / bar)).collect::<Vec<_>>().join(" ")
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = args.first().context("refs.tsv")?;
    let list = args.iter().any(|a| a == "--list");
    let text = std::fs::read_to_string(file)?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tracks: Vec<Track> = std::thread::scope(|s| {
        let chunk = lines.len().div_ceil(8).max(1);
        let handles: Vec<_> = lines
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().map(|l| prepare(l)).collect::<Vec<_>>()))
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect::<Vec<_>>()
    })
    .into_iter()
    .zip(&lines)
    .filter_map(|(t, l)| {
        t.map_err(|e| eprintln!("skipped {}: {e}", l.split('\t').next().unwrap_or(""))).ok()
    })
    .collect();
    println!("{} tracks", tracks.len());

    let (mut phrase, mut label) = (PhraseSettings::default(), LabelSettings::default());
    // `--lines=a,b,c`: bonus for starts on 4-, 8- and 16-bar lines.
    if let Some(lines) = args.iter().find_map(|a| a.strip_prefix("--lines=")) {
        for (slot, value) in phrase.lines.iter_mut().zip(lines.split(',')) {
            *slot = value.parse().context("lines")?;
        }
    }
    if args.iter().any(|a| a == "--tune") {
        (phrase, label) = tune(&tracks, phrase, label);
        println!("{phrase:?}\n{label:?}");
    }
    let half = |odd: usize| -> Totals {
        let mut t = Totals::default();
        for tr in tracks.iter().skip(odd).step_by(2) {
            t.add(&score(tr, &ours(tr, &phrase, &label)));
        }
        t
    };
    println!("train (even): {}\ntest (odd):   {}", half(0).text(), half(1).text());
    let option = |name: &str| args.iter().find_map(|a| a.strip_prefix(name));
    let before: std::collections::HashMap<String, String> = match option("--against=") {
        Some(file) => std::fs::read_to_string(file)?
            .lines()
            .filter_map(|l| l.split_once('\t').map(|(n, r)| (n.to_owned(), r.to_owned())))
            .collect(),
        None => Default::default(),
    };
    let mut results = String::new();
    let (mut better, mut worse, mut same) = (0, 0, 0);
    let mut all = Totals::default();
    for t in &tracks {
        let guess = ours(t, &phrase, &label);
        let s = score(t, &guess);
        all.add(&s);
        {
            let bar = t.beats.get(4).map_or(2.0, |b| b.0 - t.beats[0].0);
            let value = objective(&s);
            let result = format!("{value:.4}\t{}", timeline(&guess, bar));
            results += &format!("{}\t{result}\n", t.name);
            if let Some((was, line)) = before.get(&t.name).and_then(|r| r.split_once('\t')) {
                let was: f64 = was.parse().unwrap_or(0.0);
                if value > was + 1e-3 {
                    better += 1;
                } else if value < was - 1e-3 {
                    worse += 1;
                } else {
                    same += 1;
                }
                if line != timeline(&guess, bar) {
                    println!(
                        "\n{} {was:.2} -> {value:.2}\n  ref:    {}\n  before: {line}\n  now:    {}",
                        t.name,
                        timeline(&t.truth, bar),
                        timeline(&guess, bar)
                    );
                }
            }
            if args.iter().any(|a| a == "--bars")
                && let Some(input) = &t.input
            {
                let starts: Vec<f64> = t.truth.iter().chain(&guess).map(|s| s.0 / bar).collect();
                let near: Vec<String> = bar_scores(input, &phrase)
                    .iter()
                    .map(|&(b, s)| (t.beats[b].0 / bar, s))
                    .filter(|(at, _)| starts.iter().any(|s| (s - at).abs() < 2.6))
                    .map(|(at, s)| format!("{at:.0}:{s:+.1}"))
                    .collect();
                println!("\n{}\n  {}", t.name, near.join(" "));
            }
        }
        if list {
            let bar = t.beats.get(4).map_or(2.0, |b| b.0 - t.beats[0].0);
            println!(
                "\n{}\n  ref:  {}\n  ours: {}",
                t.name,
                timeline(&t.truth, bar),
                timeline(&guess, bar)
            );
            if std::env::var_os("MEASURES").is_some()
                && let Some(input) = &t.input
            {
                let mut starts = vec![0];
                starts.extend(phrase_changes(input, &phrase).iter().map(|c| c.0));
                for (b, m) in starts.iter().zip(phrase_measures(input, &starts, t.beats.len())) {
                    let e: f64 =
                        m.iter().zip(&label.energy_weights).map(|(x, w)| x * w).sum::<f64>()
                            / label.energy_weights.iter().sum::<f64>();
                    println!(
                        "    bar {:>4.0}: energy {e:+.2} | loud {:+.2} sub {:+.2} bass {:+.2} \
                         lowmid {:+.2} mid {:+.2} high {:+.2} onset {:+.2} kick {:+.2}",
                        t.beats[*b].0 / bar,
                        m[0],
                        m[1],
                        m[2],
                        m[3],
                        m[4],
                        m[5],
                        m[6],
                        m[7]
                    );
                }
            }
        }
    }
    println!("{}", all.text());
    if !before.is_empty() {
        println!("against the saved run: {better} better, {worse} worse, {same} the same");
    }
    if let Some(file) = option("--save=") {
        std::fs::write(file, results)?;
    }
    Ok(())
}
