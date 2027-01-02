//! Sections, cues and beat grids changed on a track loaded straight from a
//! USB stick, written into the track's analysis files there (`.DAT` and
//! `.EXT`), where players look for them.
//!
//! The files as they were before the first change stay beside them. So does
//! a small file with the sections exactly as set: a player's phrases know
//! fewer kinds (a fake drop is a drop to them).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use rofloxbox_formats::anlz::{AnlzFile, Section, SongStructure};
use rofloxbox_formats::pdb::{Database, DatabaseWriter, Track as Row, write_safely};
use rofloxbox_library::{Cue, CueKind, SectionMark, TempoMarker, Track};
use serde::{Deserialize, Serialize};

use crate::deck::LoadedTrack;
use crate::lang::{fill, tr};
use crate::usb_export::regrid_phrases;
use crate::usb_import::{cues_and_grid, grid_markers};

/// What changed on one track of a stick.
#[derive(Debug, Clone)]
pub struct StickEdit {
    /// The stick.
    pub root: PathBuf,
    /// The track's id there, and its title.
    pub id: u32,
    pub title: String,
    /// Its analysis (`.DAT`).
    pub dat: PathBuf,
    /// The sections set by hand; empty: back to those from before.
    pub sections: Option<Vec<SectionMark>>,
    pub cues: Option<Vec<Cue>>,
    /// Whether the beat grid changed.
    pub grid_edited: bool,
    /// The deck's grid: its first beat and tempo.
    pub grid: Option<TempoMarker>,
    pub duration: f64,
}

impl StickEdit {
    /// Takes in a later change of the same track.
    pub fn merge(&mut self, later: StickEdit) {
        let sections = later.sections.clone().or_else(|| self.sections.take());
        let cues = later.cues.clone().or_else(|| self.cues.take());
        let grid_edited = self.grid_edited || later.grid_edited;
        *self = StickEdit { sections, cues, grid_edited, ..later };
    }
}

/// The file with the sections as set, beside the analysis.
#[derive(Serialize, Deserialize)]
struct Own {
    sections: Vec<SectionMark>,
    /// The phrases from before, as an analysis file with only them.
    before: Option<Vec<u8>>,
}

/// Sections set by hand on a stick's track.
pub struct OwnSections {
    pub marks: Vec<SectionMark>,
    /// The file's phrases from before.
    pub before: Option<SongStructure>,
}

fn own_path(dat: &Path) -> PathBuf {
    dat.with_extension("rofloxbox.json")
}

/// The sections set by hand on the track with this analysis, unless its
/// phrases were written by something else since.
pub fn own_sections(path: &Path, dat: &AnlzFile, ext: &AnlzFile) -> Option<OwnSections> {
    let own: Own = serde_json::from_slice(&std::fs::read(own_path(path)).ok()?).ok()?;
    let now = ext.song_structure()?;
    let (grid, on_stick) = (dat.beat_grid()?, now.clone().for_stick());
    let ours = [crate::sections::song_structure, crate::sections::song_structure_before]
        .iter()
        .any(|write| write(&own.sections, grid, Some(now)).is_some_and(|written| written == on_stick));
    ours.then(|| OwnSections {
        marks: own.sections,
        before: own
            .before
            .and_then(|bytes| AnlzFile::from_bytes(&bytes).ok())
            .and_then(|file| file.song_structure().cloned()),
    })
}

/// A deck's cues as a library keeps them; what the deck doesn't know of
/// them comes from [`keep_details`].
pub fn deck_cues(loaded: &LoadedTrack) -> Vec<Cue> {
    let hot = loaded.hot_cues.iter().enumerate().filter_map(|(n, hot)| {
        let hot = (*hot)?;
        Some(Cue {
            kind: CueKind::Hot(n as u8),
            start: hot.seconds,
            end: None,
            color: Some([hot.color.r(), hot.color.g(), hot.color.b()]),
            name: String::new(),
            active: false,
            loop_beats: None,
        })
    });
    let memory = loaded.memory_cues.iter().map(|&s| (s, None));
    let loops = loaded.memory_loops.iter().map(|&(s, e)| (s, Some(e)));
    let memory = memory.chain(loops).map(|(start, end)| Cue {
        kind: CueKind::Memory,
        start,
        end,
        color: loaded.memory_color(start).map(|c| [c.r(), c.g(), c.b()]),
        name: String::new(),
        active: end.is_some_and(|end| loaded.is_active_loop((start, end))),
        loop_beats: end.and_then(|end| loaded.loop_beats_of((start, end))),
    });
    hot.chain(memory).collect()
}

/// Names, colours and hot-loop ends the deck does not track, as `stored`
/// has them for the same cues.
pub fn keep_details(cues: &mut [Cue], stored: &[Cue]) {
    for cue in cues {
        let same = |c: &&Cue| c.kind == cue.kind && (c.start - cue.start).abs() < 0.001;
        let Some(old) = stored.iter().find(same) else { continue };
        cue.name.clone_from(&old.name);
        if cue.kind == CueKind::Memory {
            cue.color = cue.color.or(old.color);
            // A beat loop's length, for this same loop.
            let same_loop =
                cue.end.zip(old.end).is_some_and(|(now, was)| (now - was).abs() < 0.001);
            cue.loop_beats = cue.loop_beats.or(old.loop_beats.filter(|_| same_loop));
        } else {
            cue.end = old.end;
        }
    }
}

/// Writes a change into the track's analysis files.
pub fn save(edit: &StickEdit) -> Result<()> {
    let ext_path = edit.dat.with_extension("EXT");
    let reading = |path: &Path| fill(tr("reading {}"), &[&path.display()]);
    let mut dat = AnlzFile::open(&edit.dat).with_context(|| reading(&edit.dat))?;
    let mut ext = if ext_path.exists() {
        Some(AnlzFile::open(&ext_path).with_context(|| reading(&ext_path))?)
    } else {
        None
    };
    // The phrases from before any change here.
    let own = ext.as_ref().and_then(|ext| own_sections(&edit.dat, &dat, ext));
    let had_own = own.is_some();
    let mut before = match own {
        Some(own) => own.before,
        None => ext.as_ref().and_then(|ext| ext.song_structure().cloned()),
    };

    let old_grid = dat.beat_grid().filter(|g| !g.beats.is_empty()).cloned();
    if edit.cues.is_some() || edit.grid_edited || old_grid.is_none() {
        let (stored, _) = cues_and_grid(Some(&dat), ext.as_ref());
        let cues = match &edit.cues {
            Some(cues) => {
                let mut cues = cues.clone();
                keep_details(&mut cues, &stored);
                cues
            }
            None => stored,
        };
        let tempo = match &old_grid {
            Some(grid) if !edit.grid_edited => grid_markers(grid),
            _ => edit.grid.iter().cloned().collect(),
        };
        let track = bare_track(edit, cues, tempo);
        let file_path = dat.path().unwrap_or_default().to_owned();
        (dat, ext, _) =
            crate::usb_export::rekordbox_analysis(dat, ext, None, &file_path, &track, false);
        if let (Some(structure), Some(old), Some(new)) = (&mut before, &old_grid, dat.beat_grid())
            && old != new
            && !regrid_phrases(structure, old, new)
        {
            before = None;
        }
    }

    let mut own_file = None;
    match &edit.sections {
        Some(marks) if !marks.is_empty() => {
            let ext = ext.get_or_insert_with(|| AnlzFile {
                sections: dat.path().map(|p| Section::Path(p.to_owned())).into_iter().collect(),
            });
            let structure = dat
                .beat_grid()
                .and_then(|grid| crate::sections::song_structure(marks, grid, ext.song_structure()))
                .ok_or_else(|| anyhow!(tr("Sections need a beat grid to be saved on a stick")))?;
            crate::rekordbox_save::put_song_structure(ext, structure);
            let before =
                before.map(|s| AnlzFile { sections: vec![Section::SongStructure(s)] }.to_bytes());
            own_file = Some(serde_json::to_vec(&Own { sections: marks.clone(), before })?);
        }
        // Back to the ones from before.
        Some(_) if had_own => {
            if let Some(ext) = &mut ext {
                match before {
                    Some(before) => crate::rekordbox_save::put_song_structure(ext, before),
                    None => ext.sections.retain(|s| !matches!(s, Section::SongStructure(_))),
                }
            }
        }
        _ => {}
    }

    let mut files = vec![(edit.dat.clone(), dat.to_bytes())];
    files.extend(ext.map(|ext| (ext_path, ext.to_bytes())));
    files.extend(own_file.map(|bytes| (own_path(&edit.dat), bytes)));
    write_together(&files)?;
    match edit.grid.filter(|_| edit.grid_edited) {
        Some(grid) => save_tempo(&edit.root, edit.id, grid.bpm),
        None => Ok(()),
    }
}

/// A tempo as the stick's database keeps it.
pub fn stored_tempo(bpm: f64) -> u32 {
    (bpm * 100.0).round() as u32
}

/// Gives the track its new tempo in the stick's database.
fn save_tempo(root: &Path, id: u32, bpm: f64) -> Result<()> {
    let pdb = root.join("PIONEER/rekordbox/export.pdb");
    if !pdb.exists() {
        return Ok(());
    }
    let changing = || fill(tr("writing {}"), &[&pdb.display()]);
    let db = Database::open(&pdb).with_context(changing)?;
    let mut tracks: Vec<Row> = db.read_all().with_context(changing)?;
    let Some(track) = tracks.iter_mut().find(|t| t.id == id) else { return Ok(()) };
    if track.tempo == stored_tempo(bpm) {
        return Ok(());
    }
    track.tempo = stored_tempo(bpm);
    let mut writer = DatabaseWriter::from_database(&db).with_context(changing)?;
    writer.replace_rows(&tracks);
    write_safely(&pdb, &writer.to_bytes()).with_context(changing)
}

/// Writes all files beside the old ones first, then moves them over those,
/// so that a full or unplugged stick leaves the old ones whole. Files that
/// stay the same aren't touched.
fn write_together(files: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    let beside = |path: &Path, end: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    };
    let mut ready = Vec::new();
    for (path, bytes) in files {
        let old = if path.exists() { Some(std::fs::read(path)?) } else { None };
        if old.as_ref() == Some(bytes) {
            continue;
        }
        let writing = || fill(tr("writing {}"), &[&path.display()]);
        let backup = beside(path, ".rofloxbox-backup");
        let ours = path.extension().is_some_and(|e| e == "json");
        if let Some(old) = old.filter(|_| !ours && !backup.exists()) {
            // Under its name only once it is whole.
            let partial = beside(path, ".rofloxbox-new");
            write_through(&partial, &old).with_context(writing)?;
            std::fs::rename(&partial, &backup).with_context(writing)?;
        }
        let new = beside(path, ".rofloxbox-new");
        write_through(&new, bytes).with_context(writing)?;
        ready.push((new, path));
    }
    for (new, path) in ready {
        std::fs::rename(new, path).with_context(|| fill(tr("replacing {}"), &[&path.display()]))?;
    }
    Ok(())
}

/// Writes a file all the way onto the medium.
fn write_through(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// The form the export's writer takes a track's cues and grid in.
fn bare_track(edit: &StickEdit, cues: Vec<Cue>, tempo: Vec<TempoMarker>) -> Track {
    Track {
        id: edit.id,
        path: PathBuf::new(),
        title: edit.title.clone(),
        artist: String::new(),
        album: String::new(),
        genre: String::new(),
        label: String::new(),
        comment: String::new(),
        year: None,
        track_number: None,
        duration: edit.duration,
        bpm: None,
        key: None,
        sample_rate: None,
        bitrate: None,
        has_artwork: false,
        rating: 0,
        color: None,
        play_count: 0,
        added: 0,
        last_played: None,
        file_size: 0,
        modified: 0,
        cues,
        tempo,
        edited: Vec::new(),
        analysis: None,
        derived: None,
        gain_db: None,
        rekordbox_path: None,
        sections: Vec::new(),
        analysed_sections: Vec::new(),
        analysed_version: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rofloxbox_formats::anlz::{Beat, BeatGrid, CueList, CueListKind, WaveformKind};

    fn mark(start: f64, kind: &str) -> SectionMark {
        SectionMark { start, kind: kind.into() }
    }

    fn cue(kind: CueKind, start: f64, name: &str) -> Cue {
        Cue { kind, start, end: None, color: None, name: name.into(), active: false, loop_beats: None }
    }

    /// A track's analysis on a 120 BPM grid, without phrases, in a folder
    /// of its own.
    fn analysis(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rofloxbox-stick-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let beats = (0..240u32)
            .map(|i| Beat { bar_position: (i % 4 + 1) as u16, tempo: 12_000, time_ms: i * 500 })
            .collect();
        let list = |kind, extended| {
            Section::Cues(CueList { kind, extended, memory_count: 0, cues: Vec::new() })
        };
        let path = || Section::Path("/Contents/A/B/song.mp3".into());
        let dat = AnlzFile {
            sections: vec![
                path(),
                Section::BeatGrid(BeatGrid { beats }),
                list(CueListKind::Hot, false),
                list(CueListKind::Memory, false),
            ],
        };
        let ext = AnlzFile {
            sections: vec![
                path(),
                list(CueListKind::Hot, false),
                list(CueListKind::Memory, false),
                list(CueListKind::Hot, true),
                list(CueListKind::Memory, true),
            ],
        };
        let file = dir.join("ANLZ0000.DAT");
        std::fs::write(&file, dat.to_bytes()).unwrap();
        std::fs::write(file.with_extension("EXT"), ext.to_bytes()).unwrap();
        file
    }

    fn edit(dat: &Path) -> StickEdit {
        StickEdit {
            root: PathBuf::new(),
            id: 1,
            title: "Song".into(),
            dat: dat.to_owned(),
            sections: None,
            cues: None,
            grid_edited: false,
            grid: Some(TempoMarker { start: 0.0, bpm: 120.0, beat: 1 }),
            duration: 120.0,
        }
    }

    fn read(dat: &Path) -> (AnlzFile, AnlzFile) {
        (AnlzFile::open(dat).unwrap(), AnlzFile::open(dat.with_extension("EXT")).unwrap())
    }

    #[test]
    fn sections_go_onto_the_stick_and_back_again() {
        let path = analysis("sections");
        let original = std::fs::read(path.with_extension("EXT")).unwrap();
        // Two drops beside each other and a fake one: phrases alone would
        // not tell them apart.
        let marks = vec![
            mark(0.0, "Intro"),
            mark(16.0, "Fake drop"),
            mark(32.0, "Drop"),
            mark(48.0, "Drop"),
            mark(64.0, "Outro"),
        ];
        save(&StickEdit { sections: Some(marks.clone()), ..edit(&path) }).unwrap();
        let (dat, ext) = read(&path);
        let beats: Vec<u16> = ext.song_structure().unwrap().phrases.iter().map(|p| p.beat).collect();
        assert_eq!(beats, [1, 33, 65, 97, 129]);
        assert!(ext.song_structure().unwrap().masked_whole, "players undo it for every byte");
        let own = own_sections(&path, &dat, &ext).unwrap();
        assert_eq!(own.marks, marks);
        assert!(own.before.is_none());
        // The original is kept, by later changes too.
        save(&StickEdit { sections: Some(marks[..3].to_vec()), ..edit(&path) }).unwrap();
        let backup = path.with_extension("EXT.rofloxbox-backup");
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        // Back to the analysis: the file is as it was.
        save(&StickEdit { sections: Some(Vec::new()), ..edit(&path) }).unwrap();
        assert_eq!(std::fs::read(path.with_extension("EXT")).unwrap(), original);
        let (dat, ext) = read(&path);
        assert!(own_sections(&path, &dat, &ext).is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// Verses saved by an older version are still known as set by hand.
    #[test]
    fn verses_saved_before_stay() {
        let path = analysis("verses");
        let marks = vec![mark(0.0, "Intro"), mark(16.0, "Verse 1"), mark(32.0, "Drop")];
        save(&StickEdit { sections: Some(marks.clone()), ..edit(&path) }).unwrap();
        let (dat, mut ext) = read(&path);
        assert_eq!(own_sections(&path, &dat, &ext).unwrap().marks, marks);
        let grid = dat.beat_grid().unwrap();
        let old = crate::sections::song_structure_before(&marks, grid, None).unwrap();
        assert_ne!(ext.song_structure().unwrap().mood, old.mood);
        crate::rekordbox_save::put_song_structure(&mut ext, old);
        assert_eq!(own_sections(&path, &dat, &ext).unwrap().marks, marks);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn phrases_written_by_something_else_win() {
        let path = analysis("others");
        let marks = vec![mark(0.0, "Intro"), mark(16.0, "Fake drop")];
        save(&StickEdit { sections: Some(marks), ..edit(&path) }).unwrap();
        let (dat, mut ext) = read(&path);
        let others = [mark(0.0, "Intro"), mark(40.0, "Drop")];
        let theirs =
            crate::sections::song_structure(&others, dat.beat_grid().unwrap(), None).unwrap();
        crate::rekordbox_save::put_song_structure(&mut ext, theirs.clone());
        std::fs::write(path.with_extension("EXT"), ext.to_bytes()).unwrap();
        assert!(own_sections(&path, &dat, &ext).is_none());
        // Changed again, and back: to theirs.
        save(&StickEdit { sections: Some(vec![mark(0.0, "Drop")]), ..edit(&path) }).unwrap();
        save(&StickEdit { sections: Some(Vec::new()), ..edit(&path) }).unwrap();
        assert_eq!(read(&path).1.song_structure().unwrap().phrases, theirs.phrases);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn cues_go_onto_the_stick_and_names_stay() {
        let path = analysis("cues");
        let named = vec![
            cue(CueKind::Hot(0), 8.0, "Vocal"),
            cue(CueKind::Hot(5), 10.0, "Low"),
            cue(CueKind::Memory, 4.0, "Here"),
        ];
        save(&StickEdit { cues: Some(named), ..edit(&path) }).unwrap();
        // The deck knows no names; the sections stay as they are.
        let marks = vec![mark(0.0, "Intro"), mark(16.0, "Fake drop")];
        save(&StickEdit { sections: Some(marks.clone()), ..edit(&path) }).unwrap();
        // Written again: names of hot cues from D on stay too.
        let now = vec![
            cue(CueKind::Hot(0), 8.0, ""),
            cue(CueKind::Hot(4), 12.0, ""),
            cue(CueKind::Hot(5), 10.0, ""),
            cue(CueKind::Memory, 4.0, ""),
        ];
        save(&StickEdit { cues: Some(now), ..edit(&path) }).unwrap();
        let (dat, ext) = read(&path);
        let (cues, _) = cues_and_grid(Some(&dat), Some(&ext));
        let found: Vec<_> = cues.iter().map(|c| (c.kind, c.start, c.name.as_str())).collect();
        assert_eq!(
            found,
            [
                (CueKind::Hot(0), 8.0, "Vocal"),
                (CueKind::Hot(4), 12.0, ""),
                (CueKind::Hot(5), 10.0, "Low"),
                (CueKind::Memory, 4.0, "Here"),
            ]
        );
        assert_eq!(own_sections(&path, &dat, &ext).unwrap().marks, marks);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_new_grid_goes_onto_the_stick_with_the_sections_on_it() {
        let path = analysis("grid");
        let first = vec![mark(0.0, "Intro"), mark(16.0, "Drop")];
        save(&StickEdit { sections: Some(first), ..edit(&path) }).unwrap();
        // A quarter of a second later.
        let moved = vec![mark(0.0, "Intro"), mark(16.25, "Drop")];
        save(&StickEdit {
            sections: Some(moved.clone()),
            grid_edited: true,
            grid: Some(TempoMarker { start: 0.25, bpm: 120.0, beat: 1 }),
            ..edit(&path)
        })
        .unwrap();
        let (dat, ext) = read(&path);
        assert_eq!(dat.beat_grid().unwrap().beats[0].time_ms, 250);
        assert_eq!(own_sections(&path, &dat, &ext).unwrap().marks, moved);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn later_changes_join_earlier_ones() {
        let mut first = StickEdit {
            sections: Some(vec![mark(0.0, "Intro")]),
            grid_edited: true,
            ..edit(Path::new("a"))
        };
        first.merge(StickEdit { cues: Some(Vec::new()), ..edit(Path::new("a")) });
        assert!(first.sections.is_some() && first.cues.is_some() && first.grid_edited);
    }

    /// Sets sections on every track of a copied `USBANLZ` folder and takes
    /// them back:
    /// `ROFLOXBOX_TEST_USBANLZ=copy cargo test -p rofloxbox-app stick_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn stick_copy() {
        let root = PathBuf::from(std::env::var("ROFLOXBOX_TEST_USBANLZ").unwrap());
        assert!(!root.starts_with("/Volumes"), "only on a copy");
        let (mut done, mut without_grid, mut cues_same) = (0, 0, 0);
        for outer in std::fs::read_dir(&root).unwrap().flatten() {
            for inner in std::fs::read_dir(outer.path()).into_iter().flatten().flatten() {
                let path = inner.path().join("ANLZ0000.DAT");
                let ext_path = path.with_extension("EXT");
                if !path.is_file() || !ext_path.is_file() {
                    continue;
                }
                // As the writer puts them: it completes cue entries some
                // files have cut short.
                let whole = |f: AnlzFile| AnlzFile::from_bytes(&f.to_bytes()).unwrap();
                let (dat, ext) = read(&path);
                let (dat, ext) = (whole(dat), whole(ext));
                let Some(grid) = dat.beat_grid().filter(|g| g.beats.len() > 200) else {
                    without_grid += 1;
                    continue;
                };
                let was = [dat.to_bytes(), ext.to_bytes()];
                let at = |beat: usize| f64::from(grid.beats[beat].time_ms) / 1000.0;
                let marks = vec![mark(0.0, "Intro"), mark(at(64), "Fake drop"), mark(at(128), "Drop")];
                let base = edit(&path);
                save(&StickEdit { sections: Some(marks.clone()), ..base.clone() }).unwrap();
                let (dat_now, ext_now) = read(&path);
                assert_eq!(own_sections(&path, &dat_now, &ext_now).unwrap().marks, marks);
                // Nothing but the phrases changed.
                let others = |f: &AnlzFile| {
                    let mut f = f.clone();
                    f.sections.retain(|s| !matches!(s, Section::SongStructure(_)));
                    f
                };
                assert!(dat_now == dat, "{}", path.display());
                let (now, then) = (others(&ext_now).sections, others(&ext).sections);
                let tags = |s: &[Section]| -> Vec<String> {
                    s.iter().map(|s| String::from_utf8_lossy(&s.tag()).into_owned()).collect()
                };
                assert_eq!(tags(&now), tags(&then), "{}", path.display());
                for (now, then) in now.iter().zip(&then) {
                    let tag = now.tag();
                    assert!(now == then, "{} {}", String::from_utf8_lossy(&tag), path.display());
                }
                assert!(ext_now.waveform(WaveformKind::ColorDetail).is_some());
                save(&StickEdit { sections: Some(Vec::new()), ..base.clone() }).unwrap();
                let now = [std::fs::read(&path).unwrap(), std::fs::read(&ext_path).unwrap()];
                assert!(now == was, "not as before: {}", path.display());
                // The same cues written again are the same cues.
                let (cues, tempo) = cues_and_grid(Some(&dat), Some(&ext));
                save(&StickEdit { cues: Some(cues.clone()), ..base }).unwrap();
                let (dat, ext) = read(&path);
                let (again, tempo_again) = cues_and_grid(Some(&dat), Some(&ext));
                assert_eq!(tempo, tempo_again);
                // In any order.
                let sorted = |mut cues: Vec<Cue>| {
                    cues.sort_by_key(|c| format!("{:?} {:?}", c.kind, c.start));
                    cues
                };
                let (cues, again) = (sorted(cues), sorted(again));
                cues_same += usize::from(cues == again);
                done += 1;
            }
        }
        // A new tempo changes that track alone in the database.
        let stick = root.parent().and_then(Path::parent).unwrap();
        let pdb = stick.join("PIONEER/rekordbox/export.pdb");
        let rows = || Database::open(&pdb).unwrap().read_all::<Row>().unwrap();
        let mut expected = rows();
        expected[3].tempo = 12_345;
        save_tempo(stick, expected[3].id, 123.45).unwrap();
        assert!(rows() == expected);
        eprintln!("{done} tracks, same cues in {cues_same}, {without_grid} without a grid");
        assert!(done > 0);
    }
}
