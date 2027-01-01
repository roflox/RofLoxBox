//! BPM, beat grid, key and section analysis of collection tracks, in the
//! background.

use crate::lang::{Msg, Text, msg, tr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use rofloxbox_analysis::beats::{DEFAULT_RANGE, Grid, beat_grid};
use rofloxbox_analysis::key::{Key, detect_key};

/// A deck is loading a track: analyses wait meanwhile.
static DECKS_LOADING: AtomicBool = AtomicBool::new(false);

/// The longest an analysis waits for a deck, should a load never end.
const LONGEST_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Threads for the quiet pass over tracks without sections: it runs while
/// the decks are used.
const QUIET_THREADS: usize = 2;

/// Whether a deck is loading a track: analyses wait meanwhile (a step
/// already running finishes first), so loading takes as long as without.
pub fn set_loading(loading: bool) {
    DECKS_LOADING.store(loading, Ordering::Relaxed);
}

/// Waits while a deck is loading, unless cancelled.
fn wait_for_decks(cancelled: &AtomicBool) {
    let started = std::time::Instant::now();
    while DECKS_LOADING.load(Ordering::Relaxed)
        && !cancelled.load(Ordering::Relaxed)
        && started.elapsed() < LONGEST_WAIT
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Which parts of a track an analysis works out. BPM and beat grid are one
/// part: they come from one detection. Sections sit on the grid, so a new
/// grid brings new sections too. Sections set by hand are never replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub grid: bool,
    pub key: bool,
    pub sections: bool,
}

impl Parts {
    pub const ALL: Self = Self { grid: true, key: true, sections: true };
    pub const GRID: Self = Self { grid: true, key: false, sections: true };
    pub const KEY: Self = Self { grid: false, key: true, sections: false };
    pub const SECTIONS: Self = Self { grid: false, key: false, sections: true };

    /// The parts that can be analysed again on their own, with their names
    /// in menus: a new kind of analysis is added here.
    pub const CHOICES: [(Self, Msg); 4] = [
        (Self::ALL, msg("Everything")),
        (Self::GRID, msg("BPM and beat grid")),
        (Self::KEY, msg("Key")),
        (Self::SECTIONS, msg("Sections")),
    ];

    /// What is looked for, in words.
    pub fn describe(self) -> Text {
        let mut parts = Vec::new();
        if self.grid {
            parts.push(tr("BPM and beat grid"));
        }
        if self.key {
            parts.push(tr("key"));
        }
        if self.sections && !self.grid {
            parts.push(tr("sections"));
        }
        Text::join(parts, ", ")
    }
}

/// What the analysis found for one track.
pub struct Analysed {
    pub id: u32,
    /// Replace what the track has (an explicit re-analysis), or only fill
    /// in what is missing.
    pub overwrite: bool,
    pub grid: Option<Grid>,
    pub key: Option<Key>,
    /// Its sections, on the grid it has (or the one found when it had
    /// none, or when replacing it).
    pub sections: Option<Vec<crate::sections::Section>>,
    /// The audio could not be read.
    pub failed: bool,
    /// What was looked for.
    pub parts: Parts,
}

/// A track to analyse.
pub struct Job {
    pub id: u32,
    pub path: PathBuf,
    /// Its beat grid (empty: none).
    pub beats: Vec<(f64, u16)>,
    /// What to look for (sections: on the grid it ends up with).
    pub parts: Parts,
    /// Its analysis file, when sections in there are to be used rather than
    /// worked out, and the track's length in seconds.
    pub stored: Option<(PathBuf, f64)>,
}

impl Job {
    /// The sections its analysis files have, on the grid it has.
    fn stored_sections(&self) -> Option<Vec<crate::sections::Section>> {
        let (path, duration) = self.stored.as_ref().filter(|s| s.1 > 0.0)?;
        if !self.parts.sections || self.beats.is_empty() {
            return None;
        }
        Some(crate::sections::in_files(path, &self.beats, *duration)).filter(|s| !s.is_empty())
    }
}

/// A running analysis of some tracks.
pub struct Analysis {
    pub total: usize,
    pub done: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    pub results: Receiver<Analysed>,
    /// The tracks being analysed right now (one per thread).
    working: Arc<Mutex<Vec<u32>>>,
    /// Results taken in so far (counted by whoever takes them).
    pub received: usize,
    /// Asked for, or BPM, grid or key looked for (else only the sections
    /// of tracks that lack them, quietly).
    pub detect: bool,
}

impl Analysis {
    /// Analyses `tracks` (id, file) on a few threads: each decoded track is
    /// held in memory while it is analysed.
    pub fn start(tracks: Vec<Job>, overwrite: bool) -> Self {
        let total = tracks.len();
        let detect = overwrite || tracks.iter().any(|j| j.parts.grid || j.parts.key);
        let done = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (tx, results) = channel();
        let queue = Arc::new(Mutex::new(tracks.into_iter()));
        let working = Arc::new(Mutex::new(Vec::new()));
        // All cores but one (for the audio and the screen), at most six:
        // each holds a decoded track (some 150 MB for five minutes). The
        // quiet pass gets fewer.
        let most = if detect { 6 } else { QUIET_THREADS };
        let threads = std::thread::available_parallelism()
            .map_or(2, |n| n.get().saturating_sub(1).clamp(1, most))
            .min(total.max(1));
        for _ in 0..threads {
            let (queue, done, cancelled, tx, working) =
                (queue.clone(), done.clone(), cancelled.clone(), tx.clone(), working.clone());
            std::thread::spawn(move || {
                work(&queue, &done, &cancelled, &tx, &working, overwrite);
            });
        }
        Self { total, done, cancelled, results, working, received: 0, detect }
    }

    /// The tracks being analysed right now.
    pub fn working(&self) -> Vec<u32> {
        self.working.lock().map(|w| w.clone()).unwrap_or_default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_finished(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || self.done.load(Ordering::Relaxed) >= self.total
    }
}

fn work(
    queue: &Mutex<std::vec::IntoIter<Job>>,
    done: &AtomicUsize,
    cancelled: &AtomicBool,
    tx: &Sender<Analysed>,
    working: &Mutex<Vec<u32>>,
    overwrite: bool,
) {
    let set = |id: u32, on: bool| {
        if let Ok(mut w) = working.lock() {
            w.retain(|&t| t != id);
            if on {
                w.push(id);
            }
        }
    };
    while !cancelled.load(Ordering::Relaxed) {
        wait_for_decks(cancelled);
        let Some(job) = queue.lock().ok().and_then(|mut q| q.next()) else { break };
        let id = job.id;
        set(id, true);
        let stored = job.stored_sections();
        if stored.is_some() && job.parts == Parts::SECTIONS {
            // Nothing to work out: the audio isn't needed.
            let parts = job.parts;
            let found =
                Analysed { id, overwrite, grid: None, key: None, sections: stored, failed: false, parts };
            set(id, false);
            if cancelled.load(Ordering::Relaxed) || tx.send(found).is_err() {
                break;
            }
            done.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let result = match rofloxbox_audio::decode_file(&job.path) {
            Ok(audio) => {
                wait_for_decks(cancelled);
                let samples = audio.to_f32();
                let parts = job.parts;
                let grid = parts
                    .grid
                    .then(|| beat_grid(&samples, audio.sample_rate, DEFAULT_RANGE))
                    .flatten();
                let key = parts.key.then(|| detect_key(&samples, audio.sample_rate)).flatten();
                wait_for_decks(cancelled);
                // The sections on the grid the track ends up with.
                let beats = match grid {
                    Some(g) if overwrite || job.beats.is_empty() => crate::deck::straight_beats(
                        g.first_beat,
                        u16::from(g.first_number),
                        g.bpm,
                        audio.duration_secs(),
                    ),
                    _ => job.beats,
                };
                let sections = stored.or_else(|| {
                    (parts.sections && !beats.is_empty())
                        .then(|| crate::sections::analyse(&audio, &beats).0)
                        .filter(|s| !s.is_empty())
                });
                Analysed { id, overwrite, grid, key, sections, failed: false, parts }
            }
            Err(_) => Analysed {
                id,
                overwrite,
                grid: None,
                key: None,
                sections: None,
                failed: true,
                parts: job.parts,
            },
        };
        set(id, false);
        if cancelled.load(Ordering::Relaxed) || tx.send(result).is_err() {
            break;
        }
        done.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit stereo WAV of 40 s: kicks at 128 BPM from 0.2 s over an
    /// A minor chord.
    pub(super) fn write_track_for(path: &std::path::Path) {
        write_track(path);
    }

    fn write_track(path: &std::path::Path) {
        let rate = 44_100u32;
        let frames = rate as usize * 40;
        let beat = 60.0 / 128.0;
        let mut data = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let t = i as f64 / f64::from(rate);
            let since = (t - 0.2).rem_euclid(beat);
            let kick = if t >= 0.2 {
                (-since * 30.0).exp() * (since * 60.0 * std::f64::consts::TAU).sin()
            } else {
                0.0
            };
            let chord: f64 = [45.0, 57.0, 60.0, 64.0]
                .iter()
                .map(|m: &f64| {
                    (std::f64::consts::TAU * 440.0 * 2f64.powf((m - 69.0) / 12.0) * t).sin()
                })
                .sum();
            let v = ((0.5 * kick + 0.08 * chord) * 32767.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        std::fs::write(path, wav).unwrap();
    }

    #[test]
    fn analyses_a_file_and_reports_missing_ones() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-analyze-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("track.wav");
        write_track(&file);
        let job = |id, path| Job { id, path, beats: Vec::new(), parts: Parts::ALL, stored: None };
        let analysis = Analysis::start(vec![job(7, file), job(8, dir.join("missing.wav"))], true);
        let mut results: Vec<Analysed> = (0..2)
            .map(|_| analysis.results.recv_timeout(std::time::Duration::from_secs(60)).unwrap())
            .collect();
        results.sort_by_key(|r| r.id);
        let _ = std::fs::remove_dir_all(&dir);

        let found = &results[0];
        assert!(found.overwrite && !found.failed);
        let grid = found.grid.unwrap();
        assert_eq!(grid.bpm, 128.0);
        assert!((grid.first_beat - 0.2).abs() < 0.015, "{grid:?}");
        assert_eq!(found.key.map(Key::camelot).as_deref(), Some("8A"));
        assert!(found.sections.is_some());
        assert!(results[1].failed);
        // A track counts as done just after its result is sent.
        let waited = std::time::Instant::now();
        while !analysis.is_finished() && waited.elapsed().as_secs() < 5 {
            std::thread::yield_now();
        }
        assert!(analysis.is_finished());
    }
}

#[cfg(test)]
mod parts_tests {
    use super::*;

    /// Sections the analysis files have are taken as they are: the audio
    /// isn't even opened (here there is none). On another grid they aren't.
    #[test]
    fn stored_sections_are_not_worked_out_again() {
        use rofloxbox_formats::anlz::{AnlzFile, Beat, BeatGrid, Mood, Phrase, Section, SongStructure};
        let dir = std::env::temp_dir().join(format!("rofloxbox-stored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let beats = crate::deck::straight_beats(0.2, 1, 120.0, 40.0);
        let grid = BeatGrid {
            beats: beats
                .iter()
                .map(|&(t, n)| Beat {
                    bar_position: n,
                    tempo: 12_000,
                    time_ms: (t * 1000.0).round() as u32,
                })
                .collect(),
        };
        let phrase = |beat, kind| Phrase {
            index: 1,
            beat,
            kind,
            k1: 0,
            k2: 0,
            k3: 0,
            b: 0,
            extra_beats: [0; 3],
            fill: false,
            fill_beat: 0,
        };
        let structure = SongStructure {
            mood: Mood::High,
            end_beat: 65,
            bank: 0,
            phrases: vec![phrase(1, 1), phrase(33, 5)],
            unknown: 0,
            masked: true,
            masked_whole: false,
        };
        let dat = dir.join("ANLZ0000.DAT");
        let file = AnlzFile { sections: vec![Section::BeatGrid(grid)] };
        std::fs::write(&dat, file.to_bytes()).unwrap();
        let file = AnlzFile { sections: vec![Section::SongStructure(structure)] };
        std::fs::write(dir.join("ANLZ0000.EXT"), file.to_bytes()).unwrap();
        let job = |beats| Job {
            id: 1,
            path: dir.join("missing.wav"),
            beats,
            parts: Parts::SECTIONS,
            stored: Some((dat.clone(), 40.0)),
        };
        let run = |beats| {
            let analysis = Analysis::start(vec![job(beats)], false);
            analysis.results.recv_timeout(std::time::Duration::from_secs(10)).unwrap()
        };
        let found = run(beats);
        assert!(!found.failed);
        let starts: Vec<f64> = found.sections.unwrap().iter().map(|s| s.start).collect();
        assert_eq!(starts.len(), 2);
        assert!((starts[1] - 16.2).abs() < 0.01, "{starts:?}");
        // The grid was changed since: they'd have to be worked out.
        assert!(run(crate::deck::straight_beats(0.45, 1, 120.0, 40.0)).failed);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_part_is_looked_for_alone() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-parts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("track.wav");
        tests::write_track_for(&file);
        let beats = crate::deck::straight_beats(0.2, 1, 128.0, 40.0);
        let job = |id, parts| Job { id, path: file.clone(), beats: beats.clone(), parts, stored: None };
        let analysis = Analysis::start(vec![job(1, Parts::KEY), job(2, Parts::SECTIONS)], true);
        let mut results: Vec<Analysed> = (0..2)
            .map(|_| analysis.results.recv_timeout(std::time::Duration::from_secs(60)).unwrap())
            .collect();
        results.sort_by_key(|r| r.id);
        let _ = std::fs::remove_dir_all(&dir);
        let (key, sections) = (&results[0], &results[1]);
        assert!(key.key.is_some() && key.grid.is_none() && key.sections.is_none());
        assert!(sections.key.is_none() && sections.grid.is_none() && sections.sections.is_some());
        assert!(analysis.detect, "asked for: shown, not the quiet pass");
    }
}
