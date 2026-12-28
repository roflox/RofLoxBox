//! Measures phrase analysis against the phrases in tracks' analysis files
//! (`PSSI`), on the grids in those files. Reads a collection (read only):
//! tracks whose `.EXT` has phrases and whose audio is at hand.
//!
//! `cargo run --release -p rofloxbox-analysis --example compare_phrases -- collection.json [limit] [search-dir] [--tune] [--list=N]`
//!
//! Audio that moved is looked for by file name under `search-dir`.
//!
//! Prints what the reference phrases look like, how simple fixed-length
//! guesses score, and how well each group of bar features tells the bars
//! where phrases start from the others (AUC: 0.5 is chance, 1 perfect),
//! then how the phrase search scores. `--tune` searches its settings on
//! the even-numbered tracks and reports both halves. `--list=N` prints, for
//! the N High-mood tracks we disagree with most, both analyses side by side
//! to listen along to.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use rofloxbox_analysis::structure::{
    Features, GROUPS, Label, LabelSettings, PhraseInput, PhraseSettings, REPETITION, SIDES,
    bar_changes, bar_features, bar_repetition, beat_changes, beat_features, label_phrases,
    phrase_beats,
};
use rofloxbox_formats::anlz::{AnlzFile, Mood, SongStructure};
use rofloxbox_library::Collection;

/// One reference track, ready to score.
struct Reference {
    title: String,
    audio: PathBuf,
    structure: SongStructure,
    /// Beat times (s) and their position in the bar (1–4), from the file.
    beats: Vec<(f64, u16)>,
    /// Our measurements on that grid.
    features: Vec<Features>,
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let tune = args.iter().any(|a| a == "--tune");
    args.retain(|a| a != "--tune");
    // `--list=N`: timelines of the N tracks we disagree with most.
    let list: Option<usize> =
        args.iter().find_map(|a| a.strip_prefix("--list=")).and_then(|n| n.parse().ok());
    args.retain(|a| !a.starts_with("--list="));
    let mut args = args.into_iter();
    let collection = Collection::open(Path::new(&args.next().expect("collection.json")))?;
    let limit: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(usize::MAX);
    let search = args.next().map(PathBuf::from);
    let by_name = search.as_deref().map(files_by_name).unwrap_or_default();

    let mut jobs = Vec::new();
    for track in &collection.tracks {
        let Some(dat) = track.analysis.as_ref() else { continue };
        let Ok(ext) = AnlzFile::open(dat.with_extension("EXT")) else { continue };
        let Some(structure) = ext.song_structure().cloned() else { continue };
        let Some(grid) = AnlzFile::open(dat).ok().and_then(|f| f.beat_grid().cloned()) else {
            continue;
        };
        let audio = if track.path.is_file() {
            Some(track.path.clone())
        } else {
            track.path.file_name().and_then(|n| by_name.get(n.to_str()?)).cloned()
        };
        let Some(audio) = audio else { continue };
        let beats = grid.beats.iter().map(|b| (f64::from(b.time_ms) / 1000.0, b.bar_position));
        let name = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} – {}", track.artist, track.title)
        };
        // The same track twice (another file of it) would sit in both
        // halves of the tuning split: keep the first.
        if jobs.iter().any(|j: &(String, PathBuf, SongStructure, Vec<(f64, u16)>)| {
            j.0.to_lowercase() == name.to_lowercase()
        }) {
            continue;
        }
        jobs.push((name, audio, structure, beats.collect::<Vec<_>>()));
        if jobs.len() >= limit {
            break;
        }
    }
    eprintln!("{} tracks with reference phrases and audio", jobs.len());

    let refs = Mutex::new(Vec::new());
    let next = Mutex::new(0usize);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().expect("a worker panicked");
                        *n += 1;
                        *n - 1
                    };
                    let Some((title, audio, structure, beats)) = jobs.get(i) else { break };
                    match measure(audio, beats) {
                        Ok(features) => refs.lock().expect("a worker panicked").push(Reference {
                            title: title.clone(),
                            audio: audio.clone(),
                            structure: structure.clone(),
                            beats: beats.clone(),
                            features,
                        }),
                        Err(e) => eprintln!("{title}: {e:#}"),
                    }
                }
            });
        }
    });
    let mut refs = refs.into_inner().expect("a worker panicked");
    refs.sort_by(|a, b| a.title.cmp(&b.title));

    let tracks: Vec<Prepared> = refs.iter().map(prepare).collect();
    describe(&refs);
    label_evidence(&refs);
    mood_evidence(&refs);
    baselines(&refs);
    feature_evidence(&tracks);
    phase_choice(&refs, &tracks);
    let phrase_settings = detector(&tracks, tune);
    labels(&tracks, &phrase_settings, tune);
    if let Some(n) = list {
        disagreements(&refs, &tracks, &phrase_settings, n);
    }
    hand_marked(&collection, &by_name, &phrase_settings);
    jump_offsets(&refs, &tracks, &phrase_settings);
    Ok(())
}

fn measure(audio: &Path, beats: &[(f64, u16)]) -> Result<Vec<Features>> {
    let audio = rofloxbox_audio::decode_file(audio)
        .with_context(|| format!("decoding {}", audio.display()))?;
    let times: Vec<f64> = beats.iter().map(|b| b.0).collect();
    Ok(beat_features(&audio.to_f32(), audio.sample_rate, &times))
}

/// Audio files below `dir` by file name (the first one found).
fn files_by_name(dir: &Path) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                out.entry(name.to_owned()).or_insert(path);
            }
        }
    }
    out
}

/// Beat indices (0-based) where phrases start, after the first phrase.
fn boundaries(structure: &SongStructure, beats: usize) -> Vec<usize> {
    let mut out: Vec<usize> = structure
        .phrases
        .iter()
        .skip(1)
        .map(|p| usize::from(p.beat).saturating_sub(1))
        .filter(|&b| b < beats)
        .collect();
    out.dedup();
    out
}

/// Beat indices where bars start: every downbeat, and beat 0 when the
/// track starts mid-bar.
fn bar_starts(beats: &[(f64, u16)]) -> Vec<usize> {
    let mut out: Vec<usize> =
        beats.iter().enumerate().filter(|(_, b)| b.1 == 1).map(|(i, _)| i).collect();
    if out.first() != Some(&0) {
        out.insert(0, 0);
    }
    out
}

fn mood_name(mood: Mood) -> &'static str {
    match mood {
        Mood::High => "High",
        Mood::Mid => "Mid",
        Mood::Low => "Low",
        Mood::Unknown(_) => "Unknown",
    }
}

/// What the reference phrases look like: moods, labels, lengths, and how
/// they sit on the bar grid.
fn describe(refs: &[Reference]) {
    let mut moods: BTreeMap<&str, usize> = BTreeMap::new();
    let mut labels: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut lengths: BTreeMap<usize, usize> = BTreeMap::new();
    let (mut on_downbeat, mut starts) = (0, 0);
    // Bars from the first downbeat to each phrase start, modulo 4, 8, 16.
    let mut aligned = [0usize; 3];
    for r in refs {
        let mood = mood_name(r.structure.mood);
        *moods.entry(mood).or_default() += 1;
        for p in &r.structure.phrases {
            *labels.entry((mood, p.label(r.structure.mood))).or_default() += 1;
        }
        let ends = r.structure.phrases.iter().skip(1).map(|p| p.beat).chain([r.structure.end_beat]);
        for (p, end) in r.structure.phrases.iter().zip(ends) {
            let bars = usize::from(end.saturating_sub(p.beat)).div_ceil(4);
            *lengths.entry(bars).or_default() += 1;
        }
        let first_down = r.beats.iter().position(|b| b.1 == 1).unwrap_or(0);
        for b in boundaries(&r.structure, r.beats.len()) {
            starts += 1;
            if r.beats[b].1 == 1 {
                on_downbeat += 1;
                let bar = (b.saturating_sub(first_down)) / 4;
                for (slot, n) in aligned.iter_mut().zip([4, 8, 16]) {
                    *slot += usize::from(bar % n == 0);
                }
            }
        }
    }
    println!("== Reference phrases: {} tracks", refs.len());
    println!("moods: {moods:?}");
    for ((mood, label), n) in &labels {
        println!("  {mood:<5} {label:<8} {n}");
    }
    let total: usize = lengths.values().sum();
    let common: Vec<String> = {
        let mut v: Vec<_> = lengths.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.iter().take(10).map(|(bars, n)| format!("{bars}: {:.1}%", pct(**n, total))).collect()
    };
    println!("phrase lengths in bars (most common): {}", common.join(", "));
    println!(
        "phrase starts on a downbeat: {:.1}%; of those, on a 4-bar line {:.1}%, 8-bar {:.1}%, 16-bar {:.1}%",
        pct(on_downbeat, starts),
        pct(aligned[0], on_downbeat),
        pct(aligned[1], on_downbeat),
        pct(aligned[2], on_downbeat)
    );
}

fn pct(n: usize, of: usize) -> f64 {
    if of == 0 { 0.0 } else { 100.0 * n as f64 / of as f64 }
}

/// Precision, recall and F-measure of `found` against `truth` (beat
/// indices), each truth matched at most once within `tolerance` beats.
#[derive(Default, Clone, Copy)]
struct Score {
    hits: usize,
    found: usize,
    truth: usize,
}

impl Score {
    fn add(&mut self, found: &[usize], truth: &[usize], tolerance: usize) {
        let mut used = vec![false; truth.len()];
        for &f in found {
            let best = truth
                .iter()
                .enumerate()
                .filter(|(i, t)| !used[*i] && t.abs_diff(f) <= tolerance)
                .min_by_key(|(_, t)| t.abs_diff(f));
            if let Some((i, _)) = best {
                used[i] = true;
                self.hits += 1;
            }
        }
        self.found += found.len();
        self.truth += truth.len();
    }

    /// Like [`Score::add`], for times in seconds within `tolerance`.
    fn add_times(&mut self, found: &[f64], truth: &[f64], tolerance: f64) {
        let mut used = vec![false; truth.len()];
        for &f in found {
            let best = truth
                .iter()
                .enumerate()
                .filter(|(i, t)| !used[*i] && (*t - f).abs() <= tolerance)
                .min_by(|a, b| (a.1 - f).abs().total_cmp(&(b.1 - f).abs()));
            if let Some((i, _)) = best {
                used[i] = true;
                self.hits += 1;
            }
        }
        self.found += found.len();
        self.truth += truth.len();
    }

    fn f(self) -> f64 {
        let (p, r) = (pct(self.hits, self.found), pct(self.hits, self.truth));
        if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 }
    }

    fn text(self) -> String {
        let (p, r) = (pct(self.hits, self.found), pct(self.hits, self.truth));
        format!("P {p:5.1}%  R {r:5.1}%  F {:5.1}%", self.f())
    }
}

/// What each reference label sounds like on High-mood tracks: the mean of
/// its phrases' bar measurements, standardised per track, and where in the
/// track it falls (0 = start, 1 = end).
fn label_evidence(refs: &[Reference]) {
    const COLUMNS: [(&str, usize); 8] = [
        ("loud", 0),
        ("sub", 1),
        ("bass", 2),
        ("lowmid", 3),
        ("mid", 4),
        ("high", 5),
        ("onset", 6),
        ("kick", 7),
    ];
    let mut sums: BTreeMap<&str, (Vec<f64>, f64, usize)> = BTreeMap::new();
    for r in refs.iter().filter(|r| r.structure.mood == Mood::High) {
        let starts = bar_starts(&r.beats);
        let rows: Vec<Vec<f32>> =
            bar_features(&r.features, &starts).iter().map(Features::to_vec).collect();
        let z = zscore(&rows);
        let ends = r.structure.phrases.iter().skip(1).map(|p| p.beat).chain([r.structure.end_beat]);
        for (p, end) in r.structure.phrases.iter().zip(ends) {
            let (a, b) =
                (usize::from(p.beat).saturating_sub(1), usize::from(end).saturating_sub(1));
            let bars: Vec<usize> =
                (0..starts.len()).filter(|&i| starts[i] >= a && starts[i] < b).collect();
            if bars.is_empty() {
                continue;
            }
            let entry =
                sums.entry(p.label(r.structure.mood)).or_insert((vec![0.0; COLUMNS.len()], 0.0, 0));
            for (k, (_, c)) in COLUMNS.iter().enumerate() {
                entry.0[k] += bars.iter().map(|&i| z[i][*c]).sum::<f64>() / bars.len() as f64;
            }
            entry.1 += a as f64 / r.beats.len().max(1) as f64;
            entry.2 += 1;
        }
    }
    println!("\n== What High-mood labels sound like (mean z per phrase; position 0–1)");
    let header: String = COLUMNS.iter().map(|(n, _)| format!("{n:>7}")).collect();
    println!("{:<8} {:>5}{header} {:>5}", "", "n", "pos");
    for (label, (values, position, n)) in &sums {
        let cells: String = values.iter().map(|v| format!("{:>7.2}", v / *n as f64)).collect();
        println!("{label:<8} {n:>5}{cells} {:>5.2}", position / *n as f64);
    }
}

/// Track-level measurements by mood, to see what tells them apart: each
/// track's share of beats with a kick (a bass rise over 6 dB), mean onset
/// strength, loudness spread (dB, deviation of bar loudness) and share of
/// the energy in the sub band.
fn mood_evidence(refs: &[Reference]) {
    println!("\n== Moods: per-track measurements (each track's value, sorted)");
    for mood in [Mood::High, Mood::Mid, Mood::Low] {
        let mut stats: Vec<[f64; 4]> = refs
            .iter()
            .filter(|r| r.structure.mood == mood && !r.features.is_empty())
            .map(|r| {
                let n = r.features.len() as f64;
                let kicks = r.features.iter().filter(|f| f.kick > 6.0).count() as f64 / n;
                let onset = r.features.iter().map(|f| f64::from(f.onset)).sum::<f64>() / n;
                let loud: Vec<f64> = r.features.iter().map(|f| f64::from(f.loudness)).collect();
                let mean = loud.iter().sum::<f64>() / n;
                let spread = (loud.iter().map(|l| (l - mean).powi(2)).sum::<f64>() / n).sqrt();
                let sub = r
                    .features
                    .iter()
                    .map(|f| f64::from(f.bands[0]) - f64::from(f.loudness))
                    .sum::<f64>()
                    / n;
                [kicks, onset, spread, sub]
            })
            .collect();
        if stats.is_empty() {
            continue;
        }
        for (k, name) in ["kick share", "onset", "loud spread", "sub - loud"].iter().enumerate() {
            stats.sort_by(|a, b| a[k].total_cmp(&b[k]));
            let q = |f: f64| stats[((stats.len() - 1) as f64 * f).round() as usize][k];
            println!(
                "{:<5} {name:<12} n {:>3}  10% {:>7.2}  50% {:>7.2}  90% {:>7.2}",
                mood_name(mood),
                stats.len(),
                q(0.1),
                q(0.5),
                q(0.9)
            );
        }
    }
}

/// Columns standardised over the rows.
fn zscore(rows: &[Vec<f32>]) -> Vec<Vec<f64>> {
    let Some(width) = rows.first().map(Vec::len) else { return Vec::new() };
    let n = rows.len() as f64;
    let stats: Vec<(f64, f64)> = (0..width)
        .map(|c| {
            let mean = rows.iter().map(|r| f64::from(r[c])).sum::<f64>() / n;
            let var = rows.iter().map(|r| (f64::from(r[c]) - mean).powi(2)).sum::<f64>() / n;
            (mean, var.sqrt().max(1e-9))
        })
        .collect();
    rows.iter()
        .map(|r| r.iter().zip(&stats).map(|(&x, (m, s))| (f64::from(x) - m) / s).collect())
        .collect()
}

/// Fixed-length guesses from the first downbeat: what any detector has to
/// beat.
fn baselines(refs: &[Reference]) {
    println!("\n== Baselines (boundaries every N bars from the first downbeat)");
    println!("{:<12} {:<34} within 1 bar", "", "exact beat");
    for bars in [8, 16, 32] {
        let (mut exact, mut near) = (Score::default(), Score::default());
        for r in refs {
            let truth = boundaries(&r.structure, r.beats.len());
            let end = usize::from(r.structure.end_beat).min(r.beats.len());
            let first_down = r.beats.iter().position(|b| b.1 == 1).unwrap_or(0);
            let found: Vec<usize> =
                (first_down..end).step_by(4 * bars).filter(|&b| b > 0).collect();
            exact.add(&found, &truth, 0);
            near.add(&found, &truth, 4);
        }
        println!("{:<12} {:<34} {}", format!("{bars} bars"), exact.text(), near.text());
    }
}

const GROUP_NAMES: [&str; GROUPS] = [
    "loudness", "sub/kick", "bass", "low mids", "mids", "highs", "onsets", "kick", "chroma",
    "timbre",
];

/// A reference track ready for the phrase search.
struct Prepared {
    /// Beat index where each bar starts.
    bar_starts: Vec<usize>,
    /// [`bar_changes`] of its bars.
    changes: Vec<Vec<Vec<f64>>>,
    /// The first full bar.
    first_line: usize,
    /// Reference phrase starts (beat indices) and where the last phrase ends.
    truth: Vec<usize>,
    end_beat: usize,
    /// For the phrase search.
    input: PhraseInput,
    /// [`bar_repetition`] of the grid's bars.
    repetition: Vec<Vec<f64>>,
    /// Label of each reference phrase start in `truth`, with the one before.
    transitions: Vec<(String, String)>,
    /// High-mood tracks: where every reference phrase starts (beat index)
    /// and its label.
    labelled: Option<(Vec<usize>, Vec<Label>)>,
}

impl Prepared {
    /// Whether `beat` starts one of the grid's bars.
    fn input_bar_start(&self, beat: usize) -> bool {
        self.bar_starts.contains(&beat)
    }
}

fn prepare(r: &Reference) -> Prepared {
    let bar_starts = bar_starts(&r.beats);
    let bars = bar_features(&r.features, &bar_starts);
    let changes = bar_changes(&bars);
    let repetition = bar_repetition(&bars);
    let first_line = usize::from(bar_starts.len() > 1 && r.beats.first().is_some_and(|b| b.1 != 1));
    let downbeat = r.beats.iter().position(|b| b.1 == 1).unwrap_or(0);
    Prepared {
        input: PhraseInput::new(&r.features, downbeat),
        repetition,
        labelled: (r.structure.mood == Mood::High).then(|| {
            r.structure
                .phrases
                .iter()
                .filter(|p| usize::from(p.beat) <= r.beats.len())
                .map(|p| {
                    let label = match p.label(r.structure.mood) {
                        "Up" => Label::Up,
                        "Chorus" => Label::Chorus,
                        "Down" => Label::Down,
                        "Outro" => Label::Outro,
                        _ => Label::Intro,
                    };
                    (usize::from(p.beat).saturating_sub(1), label)
                })
                .unzip()
        }),
        transitions: r
            .structure
            .phrases
            .windows(2)
            .filter(|w| usize::from(w[1].beat) <= r.beats.len())
            .map(|w| {
                let mood = r.structure.mood;
                (w[0].label(mood).to_owned(), w[1].label(mood).to_owned())
            })
            .collect(),
        truth: boundaries(&r.structure, r.beats.len()),
        end_beat: usize::from(r.structure.end_beat).min(r.beats.len()),
        bar_starts,
        changes,
        first_line,
    }
}

/// For every bar, how much the music changes there, per feature group and
/// window size; the AUC of those values with phrase-start bars as
/// positives. A second table only counts bars on 4-bar lines from the first
/// downbeat, where most phrases start, so it shows what the features add to
/// the grid.
fn feature_evidence(tracks: &[Prepared]) {
    // [on 4-bar lines only][side][group + all] → (change, is a phrase start)
    let mut scored = vec![vec![vec![Vec::<(f64, bool)>::new(); GROUPS + 1]; SIDES.len()]; 2];
    for t in tracks {
        let end_bar = t.bar_starts.partition_point(|&s| s < t.end_beat);
        for bar in 1..end_bar.min(t.bar_starts.len()) {
            let positive = t.truth.contains(&t.bar_starts[bar]);
            let on_line = bar >= t.first_line && (bar - t.first_line) % 4 == 0;
            for (k, by_group) in t.changes.iter().enumerate() {
                let all = by_group.iter().map(|v| v[bar]).sum::<f64>() / GROUPS as f64;
                let values = by_group.iter().map(|v| v[bar]).chain([all]);
                for (g, value) in values.enumerate() {
                    scored[0][k][g].push((value, positive));
                    if on_line {
                        scored[1][k][g].push((value, positive));
                    }
                }
            }
        }
    }
    // Repetition measures: [on lines only][measure].
    let mut repeated = vec![vec![Vec::<(f64, bool)>::new(); REPETITION]; 2];
    for t in tracks {
        let end_bar = t.bar_starts.partition_point(|&s| s < t.end_beat);
        for bar in 1..end_bar.min(t.bar_starts.len()) {
            let positive = t.truth.contains(&t.bar_starts[bar]);
            let on_line = bar >= t.first_line && (bar - t.first_line) % 4 == 0;
            for (m, values) in t.repetition.iter().enumerate() {
                repeated[0][m].push((values[bar], positive));
                if on_line {
                    repeated[1][m].push((values[bar], positive));
                }
            }
        }
    }
    println!("\n== Repetition measures (AUC: all bars, bars on 4-bar lines)");
    for (m, name) in
        ["checkerboard 4", "checkerboard 8", "context 2", "context 4"].iter().enumerate()
    {
        let (a, b) = (auc(&mut repeated[0][m]), auc(&mut repeated[1][m]));
        println!("{name:<16} {a:.3}  {b:.3}");
    }
    for (table, title) in scored.iter_mut().zip(["all bars", "bars on 4-bar lines"]) {
        let values = &table[0][0];
        let positives = values.iter().filter(|s| s.1).count();
        println!(
            "\n== Feature evidence, {title}: {positives} phrase starts among {} bars (AUC)",
            values.len()
        );
        let header: String = SIDES.iter().map(|s| format!("{:>8}", format!("{s} bars"))).collect();
        println!("{:<10} {header}", "");
        for (g, name) in GROUP_NAMES.iter().chain(&["all"]).enumerate() {
            let cells: String = table
                .iter_mut()
                .map(|by_group| format!("{:>8.3}", auc(&mut by_group[g])))
                .collect();
            println!("{name:<10} {cells}");
        }
    }
}

/// Phrase starts found in `tracks`, scored exactly and within a bar.
fn evaluate<'a>(
    tracks: impl Iterator<Item = &'a Prepared>,
    settings: &PhraseSettings,
) -> (Score, Score) {
    evaluate_phases(tracks, settings).0
}

/// Also how many tracks got their phrases on the reference's beat of the
/// bar, of those with phrases found and in the reference.
fn evaluate_phases<'a>(
    tracks: impl Iterator<Item = &'a Prepared>,
    settings: &PhraseSettings,
) -> ((Score, Score), (usize, usize)) {
    let (mut exact, mut near) = (Score::default(), Score::default());
    let (mut same_phase, mut phased) = (0, 0);
    for t in tracks {
        let mut found = phrase_beats(&t.input, settings);
        found.retain(|&beat| beat < t.end_beat);
        exact.add(&found, &t.truth, 0);
        near.add(&found, &t.truth, 4);
        if let (Some(f), Some(r)) = (found.first(), t.truth.first()) {
            phased += 1;
            same_phase += usize::from(f % 4 == r % 4);
        }
    }
    ((exact, near), (same_phase, phased))
}

/// How well ways of choosing the beat of the bar phrases start on agree
/// with the reference.
fn phase_choice(refs: &[Reference], tracks: &[Prepared]) {
    println!("\n== Beat of the bar phrases start on (tracks right)");
    let truth: Vec<Option<usize>> = tracks.iter().map(|t| t.truth.first().map(|b| b % 4)).collect();
    let known = truth.iter().flatten().count();
    let grid: Vec<usize> =
        refs.iter().map(|r| r.beats.iter().position(|b| b.1 == 1).unwrap_or(0) % 4).collect();
    let right = |guess: &[usize]| {
        guess.iter().zip(&truth).filter(|(g, t)| t.is_some_and(|t| t == **g)).count()
    };
    let grid_right = right(&grid);
    println!("grid's downbeat       {grid_right} of {known} ({:.1}%)", pct(grid_right, known));
    // Overriding the grid when another beat's changes are stronger (by up
    // to ×1.5) was tried: it never got more right than the grid alone.
    let guess: Vec<usize> = refs
        .iter()
        .map(|r| {
            let mut by_phase = [0.0f64; 4];
            for (i, c) in beat_changes(&r.features, 2).iter().enumerate() {
                by_phase[i % 4] += c * c;
            }
            (0..4).max_by(|a, b| by_phase[*a].total_cmp(&by_phase[*b])).unwrap_or(0)
        })
        .collect();
    let n = right(&guess);
    println!("strongest changes     {n} of {known} ({:.1}%)", pct(n, known));
}

/// Where the search goes wrong: scores on tracks whose phrases follow the
/// grid's downbeat, and the share of reference phrase starts found (within
/// a bar) by the labels on either side.
fn misses(tracks: &[Prepared], settings: &PhraseSettings) {
    let on_grid: Vec<&Prepared> =
        tracks.iter().filter(|t| t.truth.first().is_some_and(|b| t.input_bar_start(*b))).collect();
    let (e, n) = evaluate(on_grid.iter().copied(), settings);
    println!(
        "  {} tracks with phrases on the grid's downbeat: exact {}   within 1 bar {}",
        on_grid.len(),
        e.text(),
        n.text()
    );
    let mut by_kind: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    for t in tracks {
        let mut found = phrase_beats(&t.input, settings);
        found.retain(|&beat| beat < t.end_beat);
        for (beat, kind) in t.truth.iter().zip(&t.transitions) {
            let entry = by_kind.entry(kind.clone()).or_default();
            entry.1 += 1;
            entry.0 += usize::from(found.iter().any(|f| f.abs_diff(*beat) <= 4));
        }
    }
    let mut rows: Vec<_> = by_kind.into_iter().filter(|(_, (_, n))| *n >= 20).collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1.1));
    println!("  found within a bar, by phrase change (20 or more):");
    for ((from, to), (hit, n)) in rows {
        println!("    {from:>8} → {to:<8} {hit:>4} of {n:<4} {:5.1}%", pct(hit, n));
    }
}

const LABELS: [Label; 5] = [Label::Intro, Label::Up, Label::Chorus, Label::Down, Label::Outro];

/// The label of every beat up to `end`, from phrase starts and labels.
fn beat_labels(starts: &[usize], labels: &[Label], end: usize) -> Vec<Label> {
    let mut out = vec![Label::Intro; end];
    for (i, (&start, &label)) in starts.iter().zip(labels).enumerate() {
        let stop = starts.get(i + 1).copied().unwrap_or(end).min(end);
        for slot in out.get_mut(start.min(stop)..stop).unwrap_or_default() {
            *slot = label;
        }
    }
    out
}

/// Per-beat label agreement on High-mood tracks, with the reference's
/// phrase starts (`ours` false) or the search's; and the confusion counts
/// [reference][ours].
fn label_scores<'a>(
    tracks: impl Iterator<Item = &'a Prepared>,
    phrases: &PhraseSettings,
    settings: &LabelSettings,
    ours: bool,
) -> (usize, usize, [[usize; 5]; 5]) {
    let (mut right, mut total) = (0, 0);
    let mut confusion = [[0usize; 5]; 5];
    for t in tracks {
        let Some((ref_starts, ref_labels)) = &t.labelled else { continue };
        let starts: Vec<usize> = if ours {
            let mut s = vec![0];
            s.extend(phrase_beats(&t.input, phrases).into_iter().filter(|&b| b < t.end_beat));
            s
        } else {
            ref_starts.clone()
        };
        let labels = label_phrases(&t.input, &starts, t.end_beat, settings);
        let truth = beat_labels(ref_starts, ref_labels, t.end_beat);
        let guess = beat_labels(&starts, &labels, t.end_beat);
        for (a, b) in truth.iter().zip(&guess) {
            let index = |l: &Label| LABELS.iter().position(|x| x == l).unwrap_or(0);
            confusion[index(a)][index(b)] += 1;
            right += usize::from(a == b);
            total += 1;
        }
    }
    (right, total, confusion)
}

fn labels(tracks: &[Prepared], phrases: &PhraseSettings, tune: bool) {
    let even = || tracks.iter().step_by(2);
    let odd = || tracks.iter().skip(1).step_by(2);
    let report = |name: &str, settings: &LabelSettings| {
        println!("{name}");
        for (ours, which) in [(false, "reference phrases"), (true, "our phrases")] {
            let (er, et, _) = label_scores(even(), phrases, settings, ours);
            let (or, ot, _) = label_scores(odd(), phrases, settings, ours);
            println!(
                "  {which:<18} even {:5.1}%   odd {:5.1}%  of beats labelled right",
                pct(er, et),
                pct(or, ot)
            );
        }
        let (_, _, confusion) = label_scores(tracks.iter(), phrases, settings, false);
        println!(
            "  reference phrases, all tracks: reference label (rows) → ours (columns), % of row"
        );
        let names: String = LABELS.iter().map(|l| format!("{:>8}", format!("{l:?}"))).collect();
        println!("  {:<8}{names}", "");
        for (label, row) in LABELS.iter().zip(confusion) {
            let sum: usize = row.iter().sum();
            let cells: String = row.iter().map(|n| format!("{:>8.1}", pct(*n, sum))).collect();
            println!("  {:<8}{cells}", format!("{label:?}"));
        }
    };
    println!("\n== Labels (High-mood tracks)");
    // Baseline: every phrase between the intro and the outro a chorus.
    let all_chorus = LabelSettings { chorus: -1e9, intro: -1e9, ..LabelSettings::default() };
    for (ours, which) in [(false, "reference phrases"), (true, "our phrases")] {
        let (r, t, _) = label_scores(tracks.iter(), phrases, &all_chorus, ours);
        println!("baseline (Intro, Chorus…, Outro), {which}: {:.1}%", pct(r, t));
    }
    report("default settings", &LabelSettings::default());
    if !tune {
        return;
    }
    let score = |s: &LabelSettings| {
        let (r, t, _) = label_scores(even(), phrases, s, false);
        pct(r, t)
    };
    let mut best = LabelSettings::default();
    let mut best_score = score(&best);
    let mut step = 0.5;
    while step > 0.03 {
        let mut improved = false;
        for i in 0..14 {
            for sign in [1.0, -1.0] {
                let mut candidate = best;
                let value = match i {
                    i if i < 8 => &mut candidate.energy_weights[i],
                    8 => &mut candidate.chorus,
                    9 => &mut candidate.down,
                    10 => &mut candidate.kick,
                    11 => &mut candidate.before_chorus,
                    12 => &mut candidate.after_chorus,
                    _ => &mut candidate.intro,
                };
                *value += sign * step;
                if i < 8 || (10..=12).contains(&i) {
                    *value = value.max(0.0);
                }
                let s = score(&candidate);
                if s > best_score + 1e-9 {
                    best = candidate;
                    best_score = s;
                    improved = true;
                }
            }
        }
        if !improved {
            step /= 2.0;
        }
    }
    report("tuned on the even tracks (reference phrases)", &best);
    println!("{best:#?}");
}

/// Timelines of the `n` High-mood tracks whose phrases and labels differ
/// most from the reference: every phrase start of either, by time, with
/// the other's start when it is within a bar.
fn disagreements(refs: &[Reference], tracks: &[Prepared], phrases: &PhraseSettings, n: usize) {
    let settings = LabelSettings::default();
    let mut rows: Vec<(f64, usize, Vec<usize>, Vec<Label>)> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        let Some((ref_starts, ref_labels)) = &t.labelled else { continue };
        let mut starts = vec![0];
        starts.extend(phrase_beats(&t.input, phrases).into_iter().filter(|&b| b < t.end_beat));
        let labels = label_phrases(&t.input, &starts, t.end_beat, &settings);
        let truth = beat_labels(ref_starts, ref_labels, t.end_beat);
        let guess = beat_labels(&starts, &labels, t.end_beat);
        let same = truth.iter().zip(&guess).filter(|(a, b)| a == b).count();
        let mut near = Score::default();
        near.add(&starts[1..], &t.truth, 4);
        let agreement = (near.f() + pct(same, truth.len())) / 2.0;
        rows.push((agreement, i, starts, labels));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("\n== The {n} tracks we disagree with most (agreement: boundaries and labels, %)");
    for (agreement, i, starts, labels) in rows.iter().take(n) {
        let (r, t) = (&refs[*i], &tracks[*i]);
        let Some((ref_starts, ref_labels)) = &t.labelled else { continue };
        let time = |beat: usize| {
            let s = r.beats.get(beat).map_or(0.0, |b| b.0);
            format!("{:>2}:{:04.1}", (s / 60.0) as u32, s % 60.0)
        };
        let off_grid = ref_starts.get(1).is_some_and(|b| r.beats.get(*b).is_some_and(|x| x.1 != 1));
        println!(
            "\n{} (agreement {agreement:.0}%{})",
            r.title,
            if off_grid { ", reference phrases off the grid's downbeat" } else { "" }
        );
        println!("  {}", r.audio.display());
        println!("  {:<8} {:<16} ours", "time", "reference");
        // Both lists merged by time; starts within a bar share a row.
        let mut ours: Vec<(usize, Label, bool)> =
            starts.iter().zip(labels).map(|(&b, &l)| (b, l, false)).collect();
        for (&beat, label) in ref_starts.iter().zip(ref_labels) {
            let mate = ours
                .iter_mut()
                .filter(|o| !o.2 && o.0.abs_diff(beat) <= 4)
                .min_by_key(|o| o.0.abs_diff(beat));
            let theirs = format!("{label:?}");
            match mate {
                Some(o) => {
                    o.2 = true;
                    let shift = if o.0 == beat {
                        String::new()
                    } else {
                        format!(" ({:+} beats)", o.0 as i64 - beat as i64)
                    };
                    println!("  {:<8} {theirs:<16} {:?}{shift}", time(beat), o.1);
                }
                None => println!("  {:<8} {theirs:<16} —", time(beat)),
            }
        }
        for (beat, label, _) in ours.iter().filter(|o| !o.2) {
            println!("  {:<8} {:<16} {label:?}  (only ours)", time(*beat), "—");
        }
    }
}

/// Sections as (start in seconds, coarse kind), to compare analyses with
/// sections set by hand.
type Timeline = Vec<(f64, &'static str)>;

/// The kinds compared: build-ups, drops/choruses and breaks under one name
/// each, whatever names an analysis uses.
fn coarse(name: &str) -> &'static str {
    match name {
        "Intro" => "Intro",
        "Up" | "UpChorus" | "Build-up" => "Build-up",
        "Chorus" | "Drop" => "Drop/Chorus",
        "Down" | "Break" => "Break",
        "Outro" => "Outro",
        "Bridge" => "Bridge",
        n if n.starts_with("Verse") => "Verse",
        _ => "Other",
    }
}

/// Our sections and the analysis file's, scored against the sections set
/// by hand in the collection: the share of time with the same kind, and
/// where the kind changes (within a bar).
fn hand_marked(
    collection: &Collection,
    by_name: &HashMap<String, PathBuf>,
    settings: &PhraseSettings,
) {
    println!("\n== Sections set by hand");
    let marked: Vec<_> = collection.tracks.iter().filter(|t| !t.sections.is_empty()).collect();
    if marked.is_empty() {
        println!("none yet");
        return;
    }
    // [ours, file]: (same time, all time, change score)
    let mut totals = [(0.0, 0.0, Score::default()), (0.0, 0.0, Score::default())];
    for track in marked {
        let audio_path = if track.path.is_file() {
            Some(track.path.clone())
        } else {
            track.path.file_name().and_then(|n| by_name.get(n.to_str()?)).cloned()
        };
        let Some(audio) = audio_path.and_then(|p| rofloxbox_audio::decode_file(&p).ok()) else {
            println!("{}: audio not found", track.title);
            continue;
        };
        let duration = audio.duration_secs();
        let beats = track.beats(duration);
        let Some(downbeat) = beats.iter().position(|b| b.1 == 1) else { continue };
        let truth: Timeline = track.sections.iter().map(|m| (m.start, coarse(&m.kind))).collect();
        let times: Vec<f64> = beats.iter().map(|b| b.0).collect();
        let features = beat_features(&audio.to_f32(), audio.sample_rate, &times);
        let input = PhraseInput::new(&features, downbeat);
        let mut starts = vec![0];
        starts.extend(phrase_beats(&input, settings));
        let labels = label_phrases(&input, &starts, beats.len(), &LabelSettings::default());
        let ours: Timeline = starts
            .iter()
            .zip(&labels)
            .map(|(&b, l)| (times[b], coarse(&format!("{l:?}"))))
            .collect();
        let file = track.analysis.as_ref().and_then(|dat| {
            let structure =
                AnlzFile::open(dat.with_extension("EXT")).ok()?.song_structure()?.clone();
            let grid = AnlzFile::open(dat).ok()?.beat_grid()?.clone();
            let timeline: Timeline = structure
                .phrases
                .iter()
                .filter_map(|p| {
                    let beat = grid.beats.get(usize::from(p.beat).checked_sub(1)?)?;
                    Some((f64::from(beat.time_ms) / 1000.0, coarse(p.label(structure.mood))))
                })
                .collect();
            Some(timeline)
        });
        let bar = track.tempo.first().map_or(2.0, |m| 240.0 / m.bpm);
        let mut line = format!("{:<50.50}", format!("{} – {}", track.artist, track.title));
        for (k, guess) in [Some(&ours), file.as_ref()].into_iter().enumerate() {
            let Some(guess) = guess else {
                line += "  file: —";
                continue;
            };
            let (same, all) = same_time(&truth, guess, duration);
            let mut changes = Score::default();
            changes.add_times(&kind_changes(guess), &kind_changes(&truth), bar);
            totals[k].0 += same;
            totals[k].1 += all;
            totals[k].2.hits += changes.hits;
            totals[k].2.found += changes.found;
            totals[k].2.truth += changes.truth;
            let who = if k == 0 { "ours" } else { "file" };
            line += &format!(
                "  {who}: {:5.1}% same, changes F {:5.1}%",
                100.0 * same / all.max(1e-9),
                changes.f()
            );
        }
        println!("{line}");
    }
    for (k, who) in ["ours", "file"].iter().enumerate() {
        let (same, all, changes) = totals[k];
        if all > 0.0 {
            println!(
                "all, {who}: {:.1}% of time the same kind; section changes {}",
                100.0 * same / all,
                changes.text()
            );
        }
    }
}

/// Seconds where `a` and `b` give the same kind, of all, over the track.
fn same_time(a: &Timeline, b: &Timeline, duration: f64) -> (f64, f64) {
    let kind_at =
        |t: &Timeline, at: f64| t.iter().rev().find(|s| s.0 <= at).map_or("Intro", |s| s.1);
    let step = 0.1;
    let steps = (duration / step) as usize;
    let same =
        (0..steps).filter(|&i| kind_at(a, i as f64 * step) == kind_at(b, i as f64 * step)).count();
    (same as f64 * step, steps as f64 * step)
}

/// Times where the kind of section changes.
fn kind_changes(t: &Timeline) -> Vec<f64> {
    t.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1].0).collect()
}

/// Where the music changes around phrase starts into a chorus/drop: for
/// each, the offset in beats (−8 … +8) at which the loudness of the 8 beats
/// after against the 8 before rises most. 0 means the phrase line is where
/// the music changes; +4 means the change comes a bar after the line.
fn jump_offsets(refs: &[Reference], tracks: &[Prepared], settings: &PhraseSettings) {
    let best_offset = |r: &Reference, b: usize| -> Option<i64> {
        let loud = |a: usize, z: usize| -> Option<f64> {
            let beats = r.features.get(a..z)?;
            Some(beats.iter().map(|f| f64::from(f.loudness)).sum::<f64>() / beats.len() as f64)
        };
        (-8i64..=8)
            .filter_map(|k| {
                let at = usize::try_from(b as i64 + k).ok()?;
                Some((k, loud(at, at + 8)? - loud(at.checked_sub(8)?, at)?))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(k, _)| k)
    };
    println!(
        "\n== Where the loudness jumps around phrase starts into a drop (beats after the line)"
    );
    let mut file: BTreeMap<i64, usize> = BTreeMap::new();
    // Tracks whose file phrases are off the grid's downbeat: where the jump
    // falls relative to the grid's nearest downbeat after the line.
    let mut off_line: BTreeMap<i64, usize> = BTreeMap::new();
    let mut off_downbeat: BTreeMap<i64, usize> = BTreeMap::new();
    let mut ours: BTreeMap<i64, usize> = BTreeMap::new();
    for (r, t) in refs.iter().zip(tracks) {
        let mood = r.structure.mood;
        for w in r.structure.phrases.windows(2) {
            if w[1].label(mood) == "Chorus" && w[0].label(mood) != "Chorus" {
                let line = usize::from(w[1].beat).saturating_sub(1);
                if let Some(k) = best_offset(r, line) {
                    *file.entry(k).or_default() += 1;
                    if r.beats.get(line).is_some_and(|b| b.1 != 1) {
                        *off_line.entry(k).or_default() += 1;
                        let to_downbeat = r.beats[line..].iter().position(|b| b.1 == 1);
                        if let Some(d) = to_downbeat {
                            *off_downbeat.entry(k - d as i64).or_default() += 1;
                        }
                    }
                }
            }
        }
        let mut starts = vec![0];
        starts.extend(phrase_beats(&t.input, settings));
        let labels = label_phrases(&t.input, &starts, r.beats.len(), &LabelSettings::default());
        for (w, l) in starts.windows(2).zip(labels.windows(2)) {
            if l[1] == Label::Chorus && l[0] != Label::Chorus {
                if let Some(k) = best_offset(r, w[1]) {
                    *ours.entry(k).or_default() += 1;
                }
            }
        }
    }
    for (name, counts) in [
        ("file", &file),
        ("ours", &ours),
        ("file, off-grid tracks, from the line", &off_line),
        ("file, off-grid tracks, from the grid's next downbeat", &off_downbeat),
    ] {
        let total: usize = counts.values().sum();
        let cells: Vec<String> =
            counts.iter().map(|(k, n)| format!("{k:+}: {:.0}%", pct(*n, total))).collect();
        println!("{name} ({total}): {}", cells.join("  "));
    }
}

/// What the tuning maximises: the two F-measures together.
fn objective(scores: (Score, Score)) -> f64 {
    scores.0.f() + scores.1.f()
}

fn detector(tracks: &[Prepared], tune: bool) -> PhraseSettings {
    let even = || tracks.iter().step_by(2);
    let odd = || tracks.iter().skip(1).step_by(2);
    let report = |name: &str, settings: &PhraseSettings| {
        let (e, n) = evaluate(even(), settings);
        let (oe, on) = evaluate(odd(), settings);
        let (ae, an) = evaluate(tracks.iter(), settings);
        println!("{name}");
        println!("  even tracks  exact {}   within 1 bar {}", e.text(), n.text());
        println!("  odd tracks   exact {}   within 1 bar {}", oe.text(), on.text());
        println!("  all tracks   exact {}   within 1 bar {}", ae.text(), an.text());
        let (same, of) = evaluate_phases(tracks.iter(), settings).1;
        println!("  beat of the bar right in {same} of {of} tracks ({:.1}%)", pct(same, of));
    };
    println!("\n== Phrase search (boundaries before the reference's end)");
    report("default settings", &PhraseSettings::default());
    if !tune {
        misses(tracks, &PhraseSettings::default());
        return PhraseSettings::default();
    }
    // Coordinate search: nudge one setting at a time while it helps.
    let mut best = PhraseSettings::default();
    let mut best_score = objective(evaluate(even(), &best));
    let mut step = 0.5;
    while step > 0.03 {
        let mut improved = false;
        for i in 0..parameter_count() {
            for sign in [1.0, -1.0] {
                let mut candidate = best;
                let value = parameter(&mut candidate, i);
                *value = (*value + sign * step).max(0.0);
                let score = objective(evaluate(even(), &candidate));
                if score > best_score + 1e-9 {
                    best = candidate;
                    best_score = score;
                    improved = true;
                }
            }
        }
        if !improved {
            step /= 2.0;
        }
    }
    report("tuned on the even tracks", &best);
    misses(tracks, &best);
    println!("{best:#?}");
    best
}

fn parameter_count() -> usize {
    GROUPS + SIDES.len() + 6 + REPETITION
}

fn parameter(s: &mut PhraseSettings, i: usize) -> &mut f64 {
    let sides = SIDES.len();
    match i {
        i if i < GROUPS => &mut s.group_weights[i],
        i if i < GROUPS + sides => &mut s.side_weights[i - GROUPS],
        i => match i - GROUPS - sides {
            0 => &mut s.change,
            1 => &mut s.lines[0],
            2 => &mut s.lines[1],
            3 => &mut s.lines[2],
            4 => &mut s.cost,
            5 => &mut s.lengths,
            r => &mut s.repetition[r - 6],
        },
    }
}

/// Area under the ROC curve: the chance that a positive scores above a
/// negative (ties count half).
fn auc(values: &mut [(f64, bool)]) -> f64 {
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut rank_sum, mut positives) = (0.0, 0usize);
    let mut i = 0;
    while i < values.len() {
        let mut j = i;
        while j < values.len() && values[j].0 == values[i].0 {
            j += 1;
        }
        let rank = (i + j + 1) as f64 / 2.0; // ranks from 1, ties averaged
        for v in &values[i..j] {
            if v.1 {
                rank_sum += rank;
                positives += 1;
            }
        }
        i = j;
    }
    let negatives = values.len() - positives;
    if positives == 0 || negatives == 0 {
        return 0.5;
    }
    (rank_sum - (positives * (positives + 1)) as f64 / 2.0) / (positives * negatives) as f64
}
