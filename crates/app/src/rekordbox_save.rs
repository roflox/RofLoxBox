//! Saving RofLoxBox's changes into rekordbox's library (`master.db`): track
//! tags, ratings and colours, hot cues, memory cues and loops, beat grids
//! (in rekordbox's analysis files beside the database), and the playlists
//! of the collection's `rekordbox` folder: made, renamed, moved, reordered
//! or deleted. Tracks put into those playlists that rekordbox doesn't have
//! yet are added to its collection (rekordbox analyses them itself).
//!
//! Rows are written the way rekordbox writes them: each changed track or
//! playlist takes the next number of the library's change count, and the
//! playlists are listed in `masterPlaylists6.xml` too. Saving needs the
//! library as RofLoxBox last read it: when rekordbox changed it since, its
//! changes would be lost, so nothing is written.

use crate::lang::{data, fill, keep, tr};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rofloxbox_formats::anlz::{AnlzFile, Section, SongStructure};
use rofloxbox_library::{Cue, CueKind, Node, NodeKind, Track};
use rusqlite::{Connection, OptionalExtension, params};

use crate::deck::{KeyNotation, format_key, parse_key};
use crate::rekordbox_db::{Backup, HOT_CUE_COLORS, MEMORY_COLORS, Usn, integer, now, rekordbox_closed, write};

/// How far a save is with the tracks' waveforms, which take nearly all of
/// its time; read while it runs.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    /// When the waveforms were begun.
    started: OnceLock<Instant>,
    /// The tracks in the making, by file name, and since when.
    working: Mutex<Vec<(String, Instant)>>,
}

impl Progress {
    fn start(&self, total: usize) {
        self.total.store(total, Ordering::Relaxed);
        let _ = self.started.set(Instant::now());
    }

    /// Makes one track's files with `make`, counting it. A file that makes
    /// the analysis panic is one that can't be read: the save goes on.
    fn track<R>(&self, track: &Track, make: impl FnOnce() -> Option<R>) -> Option<R> {
        let name = track.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Ok(mut working) = self.working.lock() {
            working.push((name.clone(), Instant::now()));
        }
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make));
        if let Ok(mut working) = self.working.lock()
            && let Some(at) = working.iter().position(|(n, _)| *n == name)
        {
            working.remove(at);
        }
        self.done.fetch_add(1, Ordering::Relaxed);
        made.unwrap_or_else(|_| {
            crate::deck::note(crate::lang::fill(tr("Analysing {} crashed: left out"), &[&track.path.display()]));
            None
        })
    }

    /// The track longest in the making, and for how long.
    pub fn slowest(&self) -> Option<(String, Duration)> {
        let working = self.working.lock().ok()?;
        working.iter().min_by_key(|(_, at)| *at).map(|(name, at)| (name.clone(), at.elapsed()))
    }

    /// Tracks done and in all; `None` before the waveforms are begun, or
    /// without any to make.
    pub fn tracks(&self) -> Option<(usize, usize)> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (self.done.load(Ordering::Relaxed).min(total), total))
    }

    /// How long the waveforms have been in the making.
    pub fn elapsed(&self) -> Duration {
        self.started.get().map_or(Duration::ZERO, Instant::elapsed)
    }

    /// How long the rest should take, going by the tracks done; `None`
    /// until there are enough of them to tell.
    pub fn left(&self) -> Option<Duration> {
        let (done, total) = self.tracks()?;
        let each = (done >= 10).then(|| self.elapsed().as_secs_f64() / done as f64)?;
        Some(Duration::from_secs_f64(each * (total - done) as f64))
    }
}

/// The collection as it is to be saved; only one read from rekordbox has
/// one ([`Snapshot::of`]).
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// Every track of the collection; matched to rekordbox's by file path.
    pub tracks: Vec<Track>,
    /// The playlists and folders in the collection's `rekordbox` folder
    /// (the ones at its top without a parent); `None` without that folder,
    /// leaving rekordbox's playlists as they are.
    pub playlists: Option<Vec<Node>>,
    /// Files of tracks removed from the collection: removed from rekordbox's
    /// library too.
    pub removed: Vec<PathBuf>,
    /// Files of tracks added to the collection: added to rekordbox's library.
    pub added: Vec<PathBuf>,
    /// rekordbox's change count when RofLoxBox last read the library.
    read_count: i64,
    /// Every track goes into the library (a new one), not only those of
    /// the saved playlists.
    add_all: bool,
    /// RofLoxBox's analysed sections go into the analysis files as phrases
    /// for every track, replacing rekordbox's (else only where there are
    /// none); sections set by hand always do.
    pub own_phrases: bool,
    /// Where saving it tells how far it is.
    pub progress: Arc<Progress>,
}

impl Snapshot {
    /// What of `collection` goes into rekordbox; `None` if it was never
    /// read from rekordbox (saving would undo all of rekordbox's changes).
    pub fn of(collection: &rofloxbox_library::Collection) -> Option<Self> {
        Some(Self {
            read_count: collection.rekordbox_count?,
            tracks: collection.tracks.clone(),
            playlists: collection.rekordbox_playlists(),
            removed: collection.removed_from_rekordbox.clone(),
            added: collection.added_to_rekordbox.clone(),
            add_all: false,
            own_phrases: false,
            progress: Arc::default(),
        })
    }

    /// The whole collection, to go into a library just made (whose change
    /// count is `count`): every track, its cues and grid, and the playlists.
    pub fn for_new_library(collection: &rofloxbox_library::Collection, count: i64) -> Self {
        Self {
            read_count: count,
            tracks: collection.tracks.clone(),
            playlists: collection.rekordbox_playlists(),
            removed: Vec::new(),
            added: Vec::new(),
            add_all: true,
            own_phrases: false,
            progress: Arc::default(),
        }
    }
}

/// What a save changed.
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    /// Tracks whose tags, rating or colour changed.
    pub tracks: usize,
    /// Tracks whose cues changed.
    pub cues: usize,
    /// Tracks whose beat grid changed.
    pub grids: usize,
    /// Tracks new to rekordbox.
    pub added: usize,
    /// Files whose tracks were removed from rekordbox's library.
    pub removed: Vec<PathBuf>,
    /// Files whose tracks were added to rekordbox's library.
    pub added_files: Vec<PathBuf>,
    /// Tracks given the sections set by hand as phrases.
    pub phrases: usize,
    /// Tracks whose entry in rekordbox moved to the converted file that
    /// replaced the original (or had none to move): done with.
    pub moved: Vec<u32>,
    /// Tracks given RofLoxBox's analysis (waveforms, grid) in rekordbox.
    pub analysed: usize,
    /// Tracks put into rekordbox whose audio couldn't be read for it.
    pub unanalysed: usize,
    /// Analysis files whose cue lists were repaired ([`repair_analysis`]).
    pub repaired: usize,
    /// Tracks whose file path in rekordbox was repaired (written with
    /// Windows's backslashes by an older RofLoxBox).
    pub paths_fixed: usize,
    /// Playlists and folders made, changed or deleted.
    pub playlists: usize,
    /// rekordbox's ids of the playlists and folders made, by node id.
    pub ids: Vec<(u32, String)>,
    /// rekordbox's change count after saving.
    pub count: i64,
}

impl Saved {
    pub fn is_empty(&self) -> bool {
        self.tracks + self.cues + self.grids + self.added + self.playlists + self.moved.len() == 0
            && self.removed.is_empty()
            && self.phrases == 0
    }
}

/// rekordbox changed its library since RofLoxBox read it: saving would undo
/// that, so nothing is written (the app reads it again, keeping both sides'
/// changes, and saves then).
#[derive(Debug)]
pub struct LibraryChanged;

impl std::fmt::Display for LibraryChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&tr("rekordbox changed its library since RofLoxBox read it"))
    }
}

impl std::error::Error for LibraryChanged {}

/// rekordbox is running (and the preference says to wait for it to close).
#[derive(Debug)]
pub struct RekordboxRunning;

impl std::fmt::Display for RekordboxRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&tr("close rekordbox first: its library can't be changed while it runs"))
    }
}

impl std::error::Error for RekordboxRunning {}

/// Writes `snapshot` into rekordbox's library at `path` where it differs.
/// With `wait_closed`, rekordbox must be closed ([`RekordboxRunning`]
/// otherwise); the library is copied into `backups` first.
///
/// With `repair`, also repairs analysis files an older RofLoxBox wrote
/// wrong: cue lists rekordbox refuses ([`repair_analysis`]) and missing
/// waveforms (written again from the audio). What is changed is kept in a
/// dated folder in `backups`.
pub fn save(
    path: &Path,
    key: &str,
    snapshot: &Snapshot,
    backups: &Path,
    wait_closed: bool,
    repair: bool,
) -> Result<Saved> {
    let closed = rekordbox_closed(wait_closed).ok_or(RekordboxRunning)?;
    let share = path.parent().unwrap_or(Path::new("")).join("share");
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let repair_backup = repair.then(|| backups.join(format!("analysis-repair-{stamp}")));
    let written = write(&closed, path, key, backups, |db, usn| {
        if usn.0 != snapshot.read_count {
            return Err(LibraryChanged.into());
        }
        let mut library = Library::open(db, usn)?;
        library.repair = repair_backup.clone();
        library.own_phrases = snapshot.own_phrases;
        let plan = library.save(snapshot, &share)?;
        Ok(plan)
    })?;
    let mut plan = written.result;
    plan.saved.count = written.count;
    if let Some(backup) = &written.backup {
        let list = path.with_file_name("masterPlaylists6.xml");
        if !plan.list.is_empty() && list.is_file() {
            update_playlist_list(&list, &plan.list, backup)?;
        }
        // Side by side; the first that failed is told.
        let written = parallel(&plan.grids, |(dat, track)| {
            write_grid(dat, track, &share, backup)
                .with_context(|| fill(tr("writing the beat grid of {}"), &[&data(&track.title)]))
        });
        written.into_iter().collect::<Result<Vec<()>>>()?;
        let written = parallel(&plan.phrases, |(ext, structure)| {
            write_phrases(ext, structure, &share, backup)
                .with_context(|| fill(tr("writing the phrases of {}"), &[&ext.display()]))
        });
        written.into_iter().collect::<Result<Vec<()>>>()?;
    }
    if let Some(backup) = &repair_backup {
        plan.saved.repaired += repair_analysis(&share.join("PIONEER/USBANLZ"), backup)?;
    }
    Ok(plan.saved)
}

/// The bit of `ContentLink` that says a track's analysis has phrases.
const HAS_PHRASES: i64 = 1 << 16;

/// What is left to do once the database is saved.
#[derive(Default)]
struct Plan {
    saved: Saved,
    /// Changes to `masterPlaylists6.xml`.
    list: Vec<ListChange>,
    /// rekordbox analysis files (`.DAT`) to give the track's grid.
    grids: Vec<(PathBuf, Track)>,
    /// rekordbox analysis files (`.EXT`) to give phrases: sections set by
    /// hand in RofLoxBox.
    phrases: Vec<(PathBuf, SongStructure)>,
}

/// A change to rekordbox's list of playlists, by playlist id.
#[derive(Debug, Clone, PartialEq)]
enum ListChange {
    Add { id: String, parent: String, attribute: i64 },
    Update { id: String, parent: String },
    Remove(String),
}

/// A track of rekordbox's: its ids and its analysis file.
#[derive(Clone)]
struct Content {
    id: String,
    uuid: String,
    analysis: String,
}

struct Library<'a> {
    db: &'a Connection,
    usn: &'a mut Usn,
    now: String,
    /// Tracks by file path: rekordbox can have a file as more than one.
    contents: HashMap<String, Vec<Content>>,
    /// File paths by track id.
    paths: HashMap<String, String>,
    /// Artist, album, genre and label ids by (table, name).
    names: HashMap<(&'static str, String), String>,
    /// Key ids with the key they stand for.
    keys: Vec<(String, (i32, bool))>,
    notation: KeyNotation,
    /// Tracks added without analysis (their audio couldn't be read).
    unanalysed: usize,
    /// Analysis files to write (row id, UUID, the track, what), all at
    /// once at the end, side by side.
    analyses: Vec<(String, String, Track, AnalysisJob)>,
    /// Repairing ([`save`]'s `repair`): where analysis files written again
    /// are kept as they were.
    repair: Option<PathBuf>,
    /// [`Snapshot::own_phrases`].
    own_phrases: bool,
    /// Tracks whose file path an older RofLoxBox wrote with Windows's
    /// backslashes (rekordbox can play them but not analyse them), with the
    /// path as rekordbox writes it: (row id, path).
    backslashed: Vec<(String, String)>,
}

impl<'a> Library<'a> {
    fn open(db: &'a Connection, usn: &'a mut Usn) -> Result<Self> {
        let mut contents = HashMap::new();
        let mut paths = HashMap::new();
        let mut backslashed = Vec::new();
        let mut statement = db.prepare(
            "SELECT FolderPath, ID, UUID, AnalysisDataPath FROM djmdContent
             WHERE rb_local_deleted = 0",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let text = |i: usize| -> rusqlite::Result<String> {
                Ok(row.get::<_, Option<String>>(i)?.unwrap_or_default())
            };
            let path = text(0)?;
            let key = path_key(&path);
            if backslashed_windows_path(&path) {
                backslashed.push((text(1)?, rekordbox_path_text(&path)));
            }
            paths.insert(text(1)?, key.clone());
            let content = Content { id: text(1)?, uuid: text(2)?, analysis: text(3)? };
            contents.entry(key).or_insert_with(Vec::new).push(content);
        }
        let mut names = HashMap::new();
        for table in ["djmdArtist", "djmdAlbum", "djmdGenre", "djmdLabel"] {
            let mut statement = db.prepare(&format!(
                "SELECT Name, ID FROM {table} WHERE rb_local_deleted = 0 ORDER BY created_at"
            ))?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let name: Option<String> = row.get(0)?;
                names.entry((table, name.unwrap_or_default())).or_insert(row.get(1)?);
            }
        }
        let mut keys = Vec::new();
        let mut notation = KeyNotation::Classic;
        let mut statement =
            db.prepare("SELECT ID, ScaleName FROM djmdKey WHERE rb_local_deleted = 0")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            if name.ends_with(['A', 'B']) && name.starts_with(|c: char| c.is_ascii_digit()) {
                notation = KeyNotation::Alphanumeric;
            }
            if let Some(key) = parse_key(&name) {
                keys.push((row.get(0)?, key));
            }
        }
        drop(rows);
        drop(statement);
        Ok(Self {
            db,
            usn,
            now: now(),
            contents,
            paths,
            names,
            keys,
            notation,
            unanalysed: 0,
            analyses: Vec::new(),
            repair: None,
            own_phrases: false,
            backslashed,
        })
    }

    fn save(&mut self, snapshot: &Snapshot, share: &Path) -> Result<Plan> {
        let mut plan = Plan::default();
        // Removed in RofLoxBox: gone from rekordbox, with what refers to them.
        for file in &snapshot.removed {
            let path = path_key(&file.to_string_lossy());
            let Some(rows) = self.contents.remove(&path) else { continue };
            for row in rows {
                self.remove_track(&row.id)?;
                self.paths.remove(&row.id);
            }
            plan.saved.removed.push(file.clone());
        }
        let by_id: HashMap<u32, &Track> = snapshot.tracks.iter().map(|t| (t.id, t)).collect();
        // Tracks of the saved playlists rekordbox doesn't have yet (all of
        // them, into a new library).
        let mut wanted: Vec<u32> = Vec::new();
        if snapshot.add_all {
            wanted.extend(snapshot.tracks.iter().map(|t| t.id));
        }
        // Added to the collection since rekordbox was read.
        wanted.extend(
            snapshot.tracks.iter().filter(|t| snapshot.added.contains(&t.path)).map(|t| t.id),
        );
        for node in snapshot.playlists.iter().flatten() {
            for id in &node.tracks {
                if !wanted.contains(id) {
                    wanted.push(*id);
                }
            }
        }
        // Entries moved to the converted files that replaced their originals,
        // before anything is matched by file.
        for track in &snapshot.tracks {
            if let Some(old) = &track.rekordbox_path {
                self.move_track(old, track)?;
                plan.saved.moved.push(track.id);
            }
        }
        for id in wanted {
            let Some(track) = by_id.get(&id) else { continue };
            let path = path_key(&track.path.to_string_lossy());
            if !self.contents.contains_key(&path) && track.path.is_file() {
                self.add_track(track)?;
                plan.saved.added += 1;
                plan.saved.added_files.push(track.path.clone());
            }
        }
        // A file rekordbox has twice is unchanged when RofLoxBox has it as
        // either; changed, both get RofLoxBox's.
        // Repairing: paths written with backslashes as rekordbox writes them.
        if self.repair.is_some() {
            for (id, path) in std::mem::take(&mut self.backslashed) {
                self.db.execute(
                    "UPDATE djmdContent SET FolderPath = ?2, rb_local_usn = ?3, updated_at = ?4
                     WHERE ID = ?1",
                    params![id, path, self.usn.next(), self.now],
                )?;
                plan.saved.paths_fixed += 1;
            }
        }
        // Tracks just added have their analysis queued already; its files
        // aren't there yet, which must not queue it again.
        let queued: HashSet<String> = self.analyses.iter().map(|(id, ..)| id.clone()).collect();
        for track in &snapshot.tracks {
            let path = path_key(&track.path.to_string_lossy());
            let Some(rows) = self.contents.get(&path).cloned() else { continue };
            let mut differs = true;
            for row in &rows {
                differs &= self.update_track(&row.id, track, false)?;
            }
            if differs {
                for row in &rows {
                    self.update_track(&row.id, track, true)?;
                }
                plan.saved.tracks += 1;
            }
            // No more memory cues than rekordbox keeps; the rest stays here.
            let cues = rofloxbox_library::rekordbox_cues(&track.cues);
            let mut differs = true;
            for row in &rows {
                differs &= self.save_cues(&row.id, &row.uuid, &cues, false)?;
            }
            if differs {
                for row in &rows {
                    self.save_cues(&row.id, &row.uuid, &cues, true)?;
                }
                plan.saved.cues += 1;
            }
            // In rekordbox without analysis (added before RofLoxBox wrote
            // it): it gets RofLoxBox's, so rekordbox shows its waveform.
            if track.path.is_file() {
                for row in rows.iter().filter(|row| !queued.contains(&row.id)) {
                    let dat = share.join(row.analysis.trim_start_matches('/'));
                    let job = if row.analysis.is_empty() {
                        AnalysisJob::Missing
                    } else if !dat.is_file() {
                        // Its files are gone (deleted, or a library moved
                        // without them): written again where they belong.
                        AnalysisJob::Rewrite(row.analysis.clone())
                    } else if self.repair.is_some()
                        && lacks_waveforms(&dat, track.duration > EMPTY_OVERVIEW_MIN_SECS)
                    {
                        // Written by an older RofLoxBox without a waveform
                        // rekordbox shows (rekordbox's own files have them
                        // all): written again, the old files kept.
                        AnalysisJob::Refresh(row.analysis.clone())
                    } else if !dat.with_extension("2EX").is_file() {
                        // Analysed before RofLoxBox wrote 3-band waveforms
                        // (rekordbox's own analyses have them).
                        AnalysisJob::ThreeBand(row.analysis.clone())
                    } else {
                        continue;
                    };
                    self.analyses.push((row.id.clone(), row.uuid.clone(), track.clone(), job));
                }
            }
            let mut grids = Vec::new();
            let mut same = false;
            for row in &rows {
                match grid_differs(&row.analysis, track, share) {
                    Grid::Same => same = true,
                    Grid::Differs(dat) => grids.push((row.id.clone(), dat)),
                    Grid::None => {}
                }
            }
            let grid_written = !same && !grids.is_empty();
            if grid_written {
                for (id, dat) in grids {
                    self.set_bpm(&id, track)?;
                    plan.grids.push((dat, track.clone()));
                }
                plan.saved.grids += 1;
            }
            if self.queue_phrases(&rows, track, share, grid_written, &mut plan)? {
                plan.saved.phrases += 1;
            }
        }
        if let Some(playlists) = &snapshot.playlists {
            self.save_playlists(playlists, &by_id, &mut plan)?;
        }
        self.write_analyses(share, &mut plan, &snapshot.progress)?;
        Ok(plan)
    }

    /// Queues the sections set by hand on `track` as phrases for the
    /// analysis files of its `rows` where they differ (on the grid the file
    /// will have: the collection's when `grid_written`); the rows are marked
    /// changed. Returns whether any were queued.
    fn queue_phrases(
        &mut self,
        rows: &[Content],
        track: &Track,
        share: &Path,
        grid_written: bool,
        plan: &mut Plan,
    ) -> Result<bool> {
        let mut queued = false;
        for row in rows.iter().filter(|r| !r.analysis.is_empty()) {
            let dat = share.join(row.analysis.trim_start_matches('/'));
            let ext = dat.with_extension("EXT");
            let Ok(file) = AnlzFile::open(&ext) else { continue };
            let Some(old) = AnlzFile::open(&dat).ok().and_then(|f| f.beat_grid().cloned()) else {
                continue;
            };
            let grid =
                if grid_written { crate::usb_export::collection_grid(track) } else { old.clone() };
            let existing = file.song_structure();
            // The file's phrases were made for its old grid.
            let own = self.own_phrases || grid_written;
            let marks = crate::sections::phrases_for(track, own, existing.is_some());
            let wanted = match (marks, existing) {
                (Some(marks), _) => crate::sections::song_structure(marks, &grid, existing),
                // None of ours: the file's count beats of the new grid.
                (None, Some(existing)) if grid_written => {
                    let mut moved = existing.clone();
                    crate::usb_export::regrid_phrases(&mut moved, &old, &grid).then_some(moved)
                }
                // Masked ones, as RofLoxBox once wrote them here, don't show.
                (None, Some(existing)) if existing.masked => Some(existing.clone()),
                _ => None,
            };
            let wanted = wanted.map(SongStructure::for_library);
            if wanted.as_ref().or(existing).is_some_and(|s| !s.phrases.is_empty()) {
                queued |= self.mark_phrases(&row.id)?;
            }
            let Some(wanted) = wanted else { continue };
            if existing != Some(&wanted) {
                self.db.execute(
                    "UPDATE djmdContent SET rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?1",
                    params![row.id, self.usn.next(), self.now],
                )?;
                plan.phrases.push((ext, wanted));
                queued = true;
            }
        }
        Ok(queued)
    }

    /// Marks that a track's analysis has phrases: without it they are never
    /// read from the file. Returns whether the mark was missing.
    fn mark_phrases(&mut self, id: &str) -> Result<bool> {
        let link: Option<i64> =
            self.db.query_row("SELECT ContentLink FROM djmdContent WHERE ID = ?1", [id], |r| r.get(0))?;
        let link = link.unwrap_or(0);
        if link & HAS_PHRASES != 0 {
            return Ok(false);
        }
        self.db.execute(
            "UPDATE djmdContent SET ContentLink = ?2, rb_local_usn = ?3, updated_at = ?4 WHERE ID = ?1",
            params![id, link | HAS_PHRASES, self.usn.next(), self.now],
        )?;
        Ok(true)
    }

    /// Writes the queued analysis files, several tracks at a time (each is
    /// worked out from its audio); a track whose audio can't be read is
    /// left for rekordbox to analyse, as before.
    fn write_analyses(
        &mut self,
        share: &Path,
        plan: &mut Plan,
        progress: &Progress,
    ) -> Result<()> {
        plan.saved.unanalysed += self.unanalysed;
        let jobs = std::mem::take(&mut self.analyses);
        let kept = self.repair.clone();
        let own = self.own_phrases;
        progress.start(jobs.len());
        let write = |uuid: &str, track: &Track, job: &AnalysisJob| match job {
            AnalysisJob::Refresh(analysis) => {
                let name = track.path.file_name()?.to_string_lossy().into_owned();
                let dat = share.join(analysis.trim_start_matches('/'));
                if let Some(kept) = &kept {
                    for extension in ["DAT", "EXT", "2EX"] {
                        let file = dat.with_extension(extension);
                        let to = kept.join(file.strip_prefix(share).unwrap_or(&file));
                        if file.is_file() {
                            std::fs::create_dir_all(to.parent()?).ok()?;
                            std::fs::copy(&file, &to).ok()?;
                        }
                    }
                }
                // From the audio: the files it has now are what is lacking.
                let from_audio = Track { analysis: None, ..track.clone() };
                crate::usb_export::write_analysis(
                    share,
                    analysis,
                    &format!("?/{name}"),
                    &from_audio,
                    crate::deck::AnalysisMethod::Rekordbox,
                    own,
                )
                .ok()
                .map(|()| analysis.clone())
            }
            AnalysisJob::ThreeBand(analysis) => {
                let name = track.path.file_name()?.to_string_lossy().into_owned();
                crate::usb_export::write_three_band(share, analysis, &format!("?/{name}"), track)
                    .ok()
                    .map(|()| analysis.clone())
            }
            AnalysisJob::Rewrite(analysis) => {
                let name = track.path.file_name()?.to_string_lossy().into_owned();
                crate::usb_export::write_analysis(
                    share,
                    analysis,
                    &format!("?/{name}"),
                    track,
                    crate::deck::AnalysisMethod::Rekordbox,
                    own,
                )
                .ok()
                .map(|()| analysis.clone())
            }
            _ => write_track_analysis(share, uuid, track),
        };
        let written = parallel(&jobs, |(_, uuid, track, job)| {
            progress.track(track, || write(uuid, track, job))
        });
        for ((id, _, _, job), analysis) in jobs.iter().zip(written) {
            let has_phrases = analysis
                .as_ref()
                .and_then(|file| {
                    let dat = share.join(file.trim_start_matches('/'));
                    AnlzFile::open(dat.with_extension("EXT")).ok()
                })
                .is_some_and(|ext| ext.song_structure().is_some_and(|s| !s.phrases.is_empty()));
            if has_phrases {
                self.mark_phrases(id)?;
            }
            match (analysis, job) {
                (Some(_), AnalysisJob::Added) => {}
                (Some(_), AnalysisJob::ThreeBand(_) | AnalysisJob::Rewrite(_)) => {
                    plan.saved.analysed += 1;
                }
                (Some(_), AnalysisJob::Refresh(_)) => plan.saved.repaired += 1,
                // A track rekordbox had without analysis: pointed at it now.
                (Some(analysis), AnalysisJob::Missing) => {
                    self.db.execute(
                        "UPDATE djmdContent SET AnalysisDataPath = ?2, Analysed = ?3,
                            rb_local_usn = ?4, updated_at = ?5 WHERE ID = ?1",
                        params![id, analysis, ANALYSED, self.usn.next(), self.now],
                    )?;
                    plan.saved.analysed += 1;
                }
                // Added just now: as before, without (rekordbox analyses it).
                (None, AnalysisJob::Added) => {
                    self.db.execute(
                        "UPDATE djmdContent SET AnalysisDataPath = '', Analysed = 0 WHERE ID = ?1",
                        [id],
                    )?;
                    plan.saved.unanalysed += 1;
                }
                (None, _) => {}
            }
        }
        Ok(())
    }

    /// An id for a new row of `table`: a random number not taken yet, as
    /// rekordbox makes them.
    fn new_id(&self, table: &str, column: &str) -> Result<String> {
        loop {
            let mut bytes = [0u8; 4];
            getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!(keep!("no random numbers: {e}")))?;
            let id = u32::from_le_bytes(bytes);
            if id < 100 {
                continue;
            }
            let id = id.to_string();
            let taken = self
                .db
                .query_row(&format!("SELECT 1 FROM {table} WHERE {column} = ?1"), [&id], |_| Ok(()))
                .optional()?
                .is_some();
            if !taken {
                return Ok(id);
            }
        }
    }

    /// The id of the artist, album, genre or label `name` (`None` when
    /// empty), added when rekordbox doesn't have it.
    fn name_id(&mut self, table: &'static str, name: &str) -> Result<Option<String>> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        if let Some(id) = self.names.get(&(table, name.to_owned())) {
            return Ok(Some(id.clone()));
        }
        let id = self.new_id(table, "ID")?;
        self.db.execute(
            &format!(
                "INSERT INTO {table} (ID, Name, UUID, rb_local_usn, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)"
            ),
            params![id, name, uuid()?, self.usn.next(), self.now],
        )?;
        self.names.insert((table, name.to_owned()), id.clone());
        Ok(Some(id))
    }

    /// The id of rekordbox's key for `text` (`None` when not a key), added
    /// in rekordbox's notation when missing.
    fn key_id(&mut self, text: Option<&str>) -> Result<Option<String>> {
        let Some(key) = text.and_then(parse_key) else { return Ok(None) };
        if let Some((id, _)) = self.keys.iter().find(|(_, k)| *k == key) {
            return Ok(Some(id.clone()));
        }
        let id = self.new_id("djmdKey", "ID")?;
        let seq = self.keys.len() as i64 + 1;
        self.db.execute(
            "INSERT INTO djmdKey (ID, ScaleName, Seq, UUID, rb_local_usn, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, &*format_key(key, self.notation), seq, uuid()?, self.usn.next(), self.now],
        )?;
        self.keys.push((id.clone(), key));
        Ok(Some(id))
    }

    /// Moves rekordbox's entries of the file at `old` to `track`'s file (a
    /// converted one that replaced it): its file's details change, nothing
    /// else (cues, grid, analysis, playlists stay).
    fn move_track(&mut self, old: &Path, track: &Track) -> Result<()> {
        let old = path_key(&old.to_string_lossy());
        let new = rekordbox_path(&track.path);
        let new_key = path_key(&new);
        if old == new_key {
            return Ok(());
        }
        let Some(rows) = self.contents.remove(&old) else { return Ok(()) };
        let file_name = track.path.file_name().map(|n| n.to_string_lossy().into_owned());
        let file_size = std::fs::metadata(&track.path).map_or(track.file_size, |m| m.len());
        // As the converted file is: its bitrate, sample rate, bit depth and
        // length (the collection's where the file doesn't say).
        let file = audio_properties(&track.path);
        let bitrate = file.bitrate.or(track.bitrate).unwrap_or(0);
        let sample_rate = file.sample_rate.or(track.sample_rate).unwrap_or(0);
        let length = file.length.unwrap_or(track.duration).round() as i64;
        for row in &rows {
            self.db.execute(
                "UPDATE djmdContent SET FolderPath = ?2, FileNameL = ?3, FileType = ?4,
                    BitRate = ?5, SampleRate = ?6, BitDepth = ?7, Length = ?8, FileSize = ?9,
                    rb_local_usn = ?10, updated_at = ?11 WHERE ID = ?1",
                params![
                    row.id,
                    new,
                    file_name,
                    file_type(&track.path).unwrap_or(0),
                    bitrate,
                    sample_rate,
                    file.bit_depth,
                    length,
                    file_size as i64,
                    self.usn.next(),
                    self.now
                ],
            )?;
            self.paths.insert(row.id.clone(), new_key.clone());
        }
        self.contents.entry(new_key).or_default().extend(rows);
        Ok(())
    }

    /// Adds a track to rekordbox's collection, as its import of a file does,
    /// with its analysis (waveforms, grid, cues) to go into rekordbox's
    /// `share` folder so rekordbox needn't analyse it again.
    /// Deletes a track (row `id`) and every row that refers to it (cues,
    /// playlist entries, history, …), as rekordbox removes one.
    fn remove_track(&mut self, id: &str) -> Result<()> {
        let tables: Vec<String> = {
            let mut statement =
                self.db.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
            let names = statement.query_map([], |r| r.get::<_, String>(0))?;
            names.collect::<rusqlite::Result<_>>()?
        };
        for table in tables.iter().filter(|t| t.as_str() != "djmdContent") {
            let columns =
                format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name = 'ContentID'");
            let refers = self.db.prepare(&columns)?.exists([])?;
            if refers {
                self.db.execute(&format!("DELETE FROM \"{table}\" WHERE ContentID = ?1"), [id])?;
            }
        }
        self.db.execute("DELETE FROM djmdContent WHERE ID = ?1", [id])?;
        self.usn.next();
        Ok(())
    }

    fn add_track(&mut self, track: &Track) -> Result<()> {
        let path = rekordbox_path(&track.path);
        let Some(file_type) = file_type(&track.path) else { return Ok(()) };
        let id = self.new_id("djmdContent", "ID")?;
        let file_id = self.new_id("djmdContent", "rb_file_id")?;
        let uuid = uuid()?;
        // This computer, as rekordbox recorded it for its other tracks.
        let device: Option<(Option<String>, Option<String>, Option<i64>)> = self
            .db
            .query_row(
                "SELECT DeviceID, MasterDBID, ContentLink FROM djmdContent
                 WHERE rb_local_deleted = 0 AND DeviceID IS NOT NULL
                 GROUP BY DeviceID, MasterDBID, ContentLink ORDER BY count(*) DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (device, master_db, link) = device.unwrap_or_default();
        // Set once its phrases are written (see `write_analyses`).
        let link = link.map(|link| link & !HAS_PHRASES);
        let artist = self.name_id("djmdArtist", &track.artist)?;
        let album = self.name_id("djmdAlbum", &track.album)?;
        let genre = self.name_id("djmdGenre", &track.genre)?;
        let label = self.name_id("djmdLabel", &track.label)?;
        let key = self.key_id(track.key.as_deref())?;
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let file_name = track.path.file_name().map(|n| n.to_string_lossy().into_owned());
        let file_size = std::fs::metadata(&track.path).map_or(track.file_size, |m| m.len());
        // Its analysis files are written at the end (see `write_analyses`).
        let analysis = analysis_path(&uuid);
        let analysed = if analysis.is_some() { ANALYSED } else { 0 };
        self.unanalysed += usize::from(analysis.is_none());
        self.db.execute(
            "INSERT INTO djmdContent (ID, FolderPath, FileNameL, Title, ArtistID, AlbumID,
                GenreID, LabelID, KeyID, BPM, Length, TrackNo, BitRate, Commnt, FileType,
                Rating, ReleaseYear, StockDate, ColorID, DJPlayCount, MasterDBID, MasterSongID,
                FileSize, DiscNo, SampleRate, DateCreated, ContentLink, HotCueAutoLoad,
                DeliveryControl, SamplerTrackInfo, SamplerPlayOffset, SamplerGain,
                VideoAssociate, LyricStatus, ServiceID, ExtInfo, rb_file_id, DeviceID, UUID,
                rb_local_usn, created_at, updated_at, AnalysisDataPath, Analysed, BitDepth)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, 0, ?20, ?1, ?21, 0, ?22, ?18, ?23, 'on', 'on', 0, 0, 0.0, '0', 0, 0,
                'null', ?24, ?25, ?26, ?27, ?28, ?28, ?29, ?30, ?31)",
            params![
                id,
                path,
                file_name,
                track.title,
                artist,
                album,
                genre,
                label,
                key,
                track.bpm.map_or(0, |b| (b * 100.0).round() as i64),
                track.duration.round() as i64,
                track.track_number.unwrap_or(0),
                track.bitrate.unwrap_or(0),
                track.comment,
                file_type,
                track.rating.min(5),
                track.year.unwrap_or(0),
                today,
                track.color.filter(|c| (1..=8).contains(c)).unwrap_or(0).to_string(),
                master_db,
                file_size as i64,
                track.sample_rate.unwrap_or(0),
                link,
                file_id,
                device,
                uuid,
                self.usn.next(),
                self.now,
                analysis.as_deref().unwrap_or(""),
                analysed,
                audio_properties(&track.path).bit_depth,
            ],
        )?;
        self.paths.insert(id.clone(), path_key(&path));
        if analysis.is_some() {
            self.analyses.push((id.clone(), uuid.clone(), track.clone(), AnalysisJob::Added));
        }
        let analysis = analysis.unwrap_or_default();
        self.contents.entry(path_key(&path)).or_default().push(Content { id, uuid, analysis });
        Ok(())
    }

    /// Gives a track of rekordbox's the collection's tags, rating and
    /// colour where they differ (only tells, without `write`); returns
    /// whether they did.
    fn update_track(&mut self, id: &str, track: &Track, write: bool) -> Result<bool> {
        let current = self.db.query_row(
            "SELECT c.Title, ar.Name, al.Name, g.Name, l.Name, c.Commnt, c.Rating, c.ColorID,
                    k.ScaleName, c.ReleaseYear, c.TrackNo
             FROM djmdContent c
             LEFT JOIN djmdArtist ar ON ar.ID = c.ArtistID
             LEFT JOIN djmdAlbum al ON al.ID = c.AlbumID
             LEFT JOIN djmdGenre g ON g.ID = c.GenreID
             LEFT JOIN djmdLabel l ON l.ID = c.LabelID
             LEFT JOIN djmdKey k ON k.ID = c.KeyID
             WHERE c.ID = ?1",
            [id],
            |row| {
                let text = |i: usize| -> rusqlite::Result<String> {
                    Ok(row.get::<_, Option<String>>(i)?.unwrap_or_default())
                };
                Ok((
                    [text(0)?, text(1)?, text(2)?, text(3)?, text(4)?, text(5)?],
                    integer(row, 6)?,
                    integer(row, 7)?,
                    text(8)?,
                    integer(row, 9)?,
                    integer(row, 10)?,
                ))
            },
        )?;
        let (texts, rating, color, key, year, number) = current;
        let wanted =
            [&track.title, &track.artist, &track.album, &track.genre, &track.label, &track.comment];
        let color_wanted = i64::from(track.color.filter(|c| (1..=8).contains(c)).unwrap_or(0));
        // A key in another notation is the same key.
        let key_same = match (parse_key(&key), track.key.as_deref().and_then(parse_key)) {
            (Some(a), Some(b)) => a == b,
            (_, None) => true,
            (None, Some(_)) => false,
        };
        let same = texts.iter().zip(wanted).all(|(a, b)| a.trim() == b.trim())
            && rating == i64::from(track.rating.min(5))
            && color == color_wanted
            && key_same
            && year == i64::from(track.year.unwrap_or(0))
            && number == i64::from(track.track_number.unwrap_or(0));
        if same || !write {
            return Ok(!same);
        }
        let artist = self.name_id("djmdArtist", &track.artist)?;
        let album = self.name_id("djmdAlbum", &track.album)?;
        let genre = self.name_id("djmdGenre", &track.genre)?;
        let label = self.name_id("djmdLabel", &track.label)?;
        let key_id = if key_same { None } else { self.key_id(track.key.as_deref())? };
        self.db.execute(
            "UPDATE djmdContent SET Title = ?2, ArtistID = ?3, AlbumID = ?4, GenreID = ?5,
                LabelID = ?6, Commnt = ?7, Rating = ?8, ColorID = ?9,
                KeyID = coalesce(?10, KeyID), ReleaseYear = ?11, TrackNo = ?12,
                rb_local_usn = ?13, updated_at = ?14
             WHERE ID = ?1",
            params![
                id,
                track.title,
                artist,
                album,
                genre,
                label,
                track.comment,
                track.rating.min(5),
                color_wanted.to_string(),
                key_id,
                track.year.unwrap_or(0),
                track.track_number.unwrap_or(0),
                self.usn.next(),
                self.now,
            ],
        )?;
        Ok(true)
    }

    /// Gives a track of rekordbox's the collection's hot cues, memory cues
    /// and loops (only tells, without `write`); returns whether they
    /// changed. rekordbox's other cue kinds stay.
    fn save_cues(&mut self, id: &str, uuid: &str, cues: &[Cue], write: bool) -> Result<bool> {
        // (row id, kind, in, out, hot cue colour, comment, active loop, beat
        // loop size, memory cue colour)
        let mut statement = self.db.prepare(
            "SELECT ID, Kind, InMsec, OutMsec, ColorTableIndex, Comment, ActiveLoop, BeatLoopSize,
                Color
             FROM djmdCue WHERE ContentID = ?1 AND rb_local_deleted = 0 ORDER BY InMsec",
        )?;
        type Row = (String, i64, i64, i64, i64, String, bool, i64, i64);
        let mut existing: Vec<Row> = statement
            .query_map([id], |row| {
                Ok((
                    row.get(0)?,
                    integer(row, 1)?,
                    integer(row, 2)?,
                    integer(row, 3)?,
                    integer(row, 4)?,
                    row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    integer(row, 6)? != 0,
                    integer(row, 7)?,
                    crate::rekordbox_db::cue_color(row, 8)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(statement);
        existing.retain(|c| {
            crate::rekordbox_db::is_memory_kind(c.1) || crate::rekordbox_db::hot_cue_slot(c.1).is_some()
        });
        let mut changed = false;
        let mut used = vec![false; existing.len()];
        // rekordbox marks the active memory loop by its kind (one a track).
        let active = cues.iter().position(|c| c.kind == CueKind::Memory && c.active && c.end.is_some());
        for (index, cue) in cues.iter().enumerate() {
            let kind = match cue.kind {
                CueKind::Memory if Some(index) == active => crate::rekordbox_db::ACTIVE_LOOP_KIND,
                CueKind::Memory => 0,
                CueKind::Hot(slot @ 0..=2) => i64::from(slot) + 1,
                CueKind::Hot(slot @ 3..=7) => i64::from(slot) + 2,
                CueKind::Hot(_) => continue,
            };
            let start = (cue.start * 1000.0).round().max(0.0) as i64;
            let end = cue.end.map_or(-1, |e| (e * 1000.0).round().max(0.0) as i64);
            // Hot cues and memory cues have their colours in different columns.
            let (color, memory_color) = match cue.kind {
                CueKind::Hot(_) => (cue.color.map(nearest_hot_cue_color), None),
                // Numbered from 0 here.
                CueKind::Memory => (None, cue.color.map(|c| nearest_memory_color(c) - 1)),
            };
            let found = existing
                .iter()
                .enumerate()
                // A memory loop may be kind 4 in rekordbox's library: the
                // same cue, kept as it is.
                .position(|(i, c)| {
                    let both_memory = crate::rekordbox_db::is_memory_kind(kind)
                        && crate::rekordbox_db::is_memory_kind(c.1);
                    !used[i] && (c.1 == kind || both_memory) && (c.2 - start).abs() <= 1
                });
            match found {
                Some(i) => {
                    used[i] = true;
                    let row = &existing[i];
                    let out = if row.3 > 0 { row.3 } else { -1 };
                    // Without one here, the library's stays.
                    let color = color.unwrap_or(row.4);
                    let recolored = memory_color.filter(|&c| c != row.8);
                    // A beat loop's length: the collection's where it knows
                    // it, else rekordbox's as it is (a plain cue's too).
                    let size = match cue.loop_beats {
                        Some(beats) if end > start => crate::rekordbox_db::beat_loop_size(Some(beats)),
                        _ => row.7,
                    };
                    let same = out == end
                        && recolored.is_none()
                        && row.4 == color
                        && row.5 == cue.name
                        && row.1 == kind
                        && !row.6
                        && row.7 == size;
                    if !same {
                        if !write {
                            return Ok(true);
                        }
                        // rekordbox keeps its ActiveLoop column at 0.
                        self.db.execute(
                            "UPDATE djmdCue SET OutMsec = ?2, OutFrame = ?3, ColorTableIndex = ?4,
                                Comment = ?5, BeatLoopSize = ?8, ActiveLoop = 0, Kind = ?7,
                                Color = coalesce(?9, Color), updated_at = ?6
                             WHERE ID = ?1",
                            params![row.0, end, frames(end), color, cue.name, self.now, kind, size, recolored],
                        )?;
                        changed = true;
                    }
                }
                None => {
                    if !write {
                        return Ok(true);
                    }
                    let looped = end > start;
                    let cue_id = self.new_id("djmdCue", "ID")?;
                    self.db.execute(
                        "INSERT INTO djmdCue (ID, ContentID, InMsec, InFrame, InMpegFrame,
                            InMpegAbs, OutMsec, OutFrame, OutMpegFrame, OutMpegAbs, Kind, Color,
                            ColorTableIndex, ActiveLoop, Comment, BeatLoopSize, CueMicrosec,
                            InPointSeekInfo, OutPointSeekInfo, ContentUUID, UUID, created_at,
                            updated_at)
                         VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?6, 0, 0, ?7, ?8, ?9, ?14, ?10, ?15, 0,
                            '', '', ?11, ?12, ?13, ?13)",
                        params![
                            cue_id,
                            id,
                            start,
                            frames(start),
                            if looped { end } else { -1 },
                            if looped { frames(end) } else { 0 },
                            kind,
                            // rekordbox's own: -1 for a plain memory cue.
                            memory_color.unwrap_or(if kind == 0 && !looped { -1 } else { 255 }),
                            color.unwrap_or(0),
                            cue.name,
                            uuid,
                            self::uuid()?,
                            self.now,
                            0,
                            if looped { crate::rekordbox_db::beat_loop_size(cue.loop_beats) } else { 0 },
                        ],
                    )?;
                    changed = true;
                }
            }
        }
        for (i, row) in existing.iter().enumerate() {
            if !used[i] {
                if !write {
                    return Ok(true);
                }
                self.db.execute("DELETE FROM djmdCue WHERE ID = ?1", [&row.0])?;
                changed = true;
            }
        }
        if changed {
            self.db.execute(
                "UPDATE djmdContent SET CueUpdated = CAST(coalesce(CueUpdated, 0) + 1 AS TEXT),
                    rb_local_usn = ?2, updated_at = ?3
                 WHERE ID = ?1",
                params![id, self.usn.next(), self.now],
            )?;
        }
        Ok(changed)
    }

    /// Sets the BPM of a track of rekordbox's to its new beat grid's.
    fn set_bpm(&mut self, id: &str, track: &Track) -> Result<()> {
        let bpm = track.tempo.first().map_or(0, |m| (m.bpm * 100.0).round() as i64);
        self.db.execute(
            "UPDATE djmdContent SET BPM = ?2, rb_local_usn = ?3, updated_at = ?4 WHERE ID = ?1",
            params![id, bpm, self.usn.next(), self.now],
        )?;
        Ok(())
    }

    /// Makes rekordbox's playlist tree that of `nodes`: rekordbox's
    /// intelligent playlists, which RofLoxBox doesn't show, keep their place.
    fn save_playlists(
        &mut self,
        nodes: &[Node],
        tracks: &HashMap<u32, &Track>,
        plan: &mut Plan,
    ) -> Result<()> {
        // (parent, seq, name, attribute) by id.
        let mut statement = self.db.prepare(
            "SELECT ID, ParentID, Seq, Name, Attribute FROM djmdPlaylist
             WHERE rb_local_deleted = 0 ORDER BY Seq",
        )?;
        let rows: Vec<(String, String, i64, String, i64)> = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<String>>(1)?.unwrap_or_else(|| "root".into()),
                    integer(row, 2)?,
                    row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    integer(row, 4)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(statement);
        let attribute = |kind: &NodeKind| match kind {
            NodeKind::Playlist => 0,
            NodeKind::Folder => 1,
        };
        // Which of rekordbox's playlists each node is (made when none).
        let mut ids: HashMap<u32, String> = HashMap::new();
        let mut claimed: HashSet<String> = HashSet::new();
        for node in nodes {
            if let Some(id) = &node.rekordbox
                && rows.iter().any(|r| &r.0 == id && r.4 == attribute(&node.kind))
                && claimed.insert(id.clone())
            {
                ids.insert(node.id, id.clone());
            }
        }

        // Deleted in RofLoxBox: gone from rekordbox, with what they hold.
        let mut doomed: Vec<String> = rows
            .iter()
            .filter(|r| matches!(r.4, 0 | 1) && !claimed.contains(&r.0))
            .map(|r| r.0.clone())
            .collect();
        let mut i = 0;
        while i < doomed.len() {
            let parent = doomed[i].clone();
            for row in rows.iter().filter(|r| r.1 == parent) {
                if !doomed.contains(&row.0) {
                    doomed.push(row.0.clone());
                }
            }
            i += 1;
        }
        for id in &doomed {
            self.db.execute("DELETE FROM djmdSongPlaylist WHERE PlaylistID = ?1", [id])?;
            self.db.execute("DELETE FROM djmdPlaylist WHERE ID = ?1", [id])?;
            self.usn.next();
            plan.list.push(ListChange::Remove(id.clone()));
            plan.saved.playlists += 1;
        }

        // Nodes new to rekordbox get their ids now.
        for node in nodes {
            if let std::collections::hash_map::Entry::Vacant(slot) = ids.entry(node.id) {
                let id = loop {
                    let id = self.new_id("djmdPlaylist", "ID")?;
                    if claimed.insert(id.clone()) {
                        break id;
                    }
                };
                slot.insert(id.clone());
                plan.saved.ids.push((node.id, id));
            }
        }
        let made: HashSet<String> = plan.saved.ids.iter().map(|(_, id)| id.clone()).collect();
        // (node, its id, its parent's id), parents first.
        let mut order: Vec<(&Node, String, String)> = Vec::new();
        fn walk<'n>(
            nodes: &'n [Node],
            parent: Option<u32>,
            parent_id: &str,
            ids: &HashMap<u32, String>,
            out: &mut Vec<(&'n Node, String, String)>,
            depth: usize,
        ) {
            if depth > 32 {
                return;
            }
            for node in nodes.iter().filter(|n| n.parent == parent) {
                let id = ids[&node.id].clone();
                out.push((node, id.clone(), parent_id.to_owned()));
                if node.kind == NodeKind::Folder {
                    walk(nodes, Some(node.id), &id, ids, out, depth + 1);
                }
            }
        }
        walk(nodes, None, "root", &ids, &mut order, 0);

        // Each parent's children in order, with rekordbox's intelligent
        // playlists where they were.
        let mut parents: Vec<String> = vec!["root".into()];
        parents.extend(order.iter().filter(|o| o.0.kind == NodeKind::Folder).map(|o| o.1.clone()));
        for parent in &parents {
            let mut children: Vec<String> =
                order.iter().filter(|o| &o.2 == parent).map(|o| o.1.clone()).collect();
            let siblings = rows.iter().filter(|r| &r.1 == parent && !doomed.contains(&r.0));
            for (at, row) in siblings.enumerate() {
                if !matches!(row.4, 0 | 1) {
                    children.insert(at.min(children.len()), row.0.clone());
                }
            }
            for (i, id) in children.iter().enumerate() {
                let seq = i as i64 + 1;
                let node = order.iter().find(|o| &o.1 == id).map(|o| o.0);
                let row = rows.iter().find(|r| &r.0 == id);
                match (node, row) {
                    (Some(node), _) if made.contains(id) => {
                        let attribute = attribute(&node.kind);
                        self.db.execute(
                            "INSERT INTO djmdPlaylist (ID, Seq, Name, ImagePath, Attribute,
                                ParentID, SmartList, UUID, rb_local_usn, created_at, updated_at)
                             VALUES (?1, ?2, ?3, '', ?4, ?5, '', ?6, ?7, ?8, ?8)",
                            params![
                                id,
                                seq,
                                node.name,
                                attribute,
                                parent,
                                uuid()?,
                                self.usn.next(),
                                self.now
                            ],
                        )?;
                        plan.list.push(ListChange::Add {
                            id: id.clone(),
                            parent: parent.clone(),
                            attribute,
                        });
                        plan.saved.playlists += 1;
                    }
                    (Some(node), Some(row)) => {
                        if row.1 != *parent || row.3 != node.name {
                            self.db.execute(
                                "UPDATE djmdPlaylist SET Seq = ?2, Name = ?3, ParentID = ?4,
                                    rb_local_usn = ?5, updated_at = ?6
                                 WHERE ID = ?1",
                                params![id, seq, node.name, parent, self.usn.next(), self.now],
                            )?;
                            plan.list.push(ListChange::Update {
                                id: id.clone(),
                                parent: parent.clone(),
                            });
                            plan.saved.playlists += 1;
                        } else if row.2 != seq {
                            self.db.execute(
                                "UPDATE djmdPlaylist SET Seq = ?2, rb_local_usn = ?3,
                                    updated_at = ?4
                                 WHERE ID = ?1",
                                params![id, seq, self.usn.next(), self.now],
                            )?;
                            plan.saved.playlists += 1;
                        }
                    }
                    (None, Some(row)) if row.2 != seq => {
                        // rekordbox's own, moved along by the others.
                        self.db.execute(
                            "UPDATE djmdPlaylist SET Seq = ?2, updated_at = ?3 WHERE ID = ?1",
                            params![id, seq, self.now],
                        )?;
                    }
                    _ => {}
                }
            }
        }

        // The playlists' tracks.
        for (node, id, _) in &order {
            if node.kind != NodeKind::Playlist {
                continue;
            }
            let wanted: Vec<String> = node
                .tracks
                .iter()
                .filter_map(|t| tracks.get(t))
                .map(|t| path_key(&t.path.to_string_lossy()))
                .filter(|path| self.contents.contains_key(path))
                .collect();
            if self.save_entries(id, &wanted)? && !made.contains(id) {
                self.db.execute(
                    "UPDATE djmdPlaylist SET rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?1",
                    params![id, self.usn.next(), self.now],
                )?;
                plan.list.push(ListChange::Update { id: id.clone(), parent: String::new() });
                plan.saved.playlists += 1;
            }
        }
        Ok(())
    }

    /// Makes a playlist's entries `wanted` (file paths, in order), keeping
    /// the rows of tracks that stay, and entries of tracks RofLoxBox doesn't
    /// have (streamed ones) where they were; returns whether anything
    /// changed.
    fn save_entries(&mut self, playlist: &str, wanted: &[String]) -> Result<bool> {
        let mut statement = self.db.prepare(
            "SELECT ID, ContentID, TrackNo FROM djmdSongPlaylist
             WHERE PlaylistID = ?1 AND rb_local_deleted = 0 ORDER BY TrackNo",
        )?;
        let rows: Vec<(String, String, i64)> = statement
            .query_map([playlist], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    integer(row, 2)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(statement);
        // An entry: a row kept as it is, or a file.
        #[derive(PartialEq)]
        enum Entry<'e> {
            Kept(usize),
            File(&'e str),
        }
        let path_of = |row: &(String, String, i64)| {
            self.paths.get(&row.1).filter(|p| Path::new(p).is_absolute()).map(String::as_str)
        };
        let current: Vec<Entry> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| path_of(row).map_or(Entry::Kept(i), Entry::File))
            .collect();
        let mut entries: Vec<Entry> = wanted.iter().map(|p| Entry::File(p)).collect();
        for (i, entry) in current.iter().enumerate() {
            if let Entry::Kept(row) = entry {
                entries.insert(i.min(entries.len()), Entry::Kept(*row));
            }
        }
        let numbered = rows.iter().enumerate().all(|(i, r)| r.2 == i as i64 + 1);
        if numbered && entries == current {
            return Ok(false);
        }
        let mut pool: HashMap<&str, VecDeque<&(String, String, i64)>> = HashMap::new();
        for row in &rows {
            if let Some(path) = path_of(row) {
                pool.entry(path).or_default().push_back(row);
            }
        }
        for (i, entry) in entries.iter().enumerate() {
            let number = i as i64 + 1;
            let row = match entry {
                Entry::Kept(row) => Some(&rows[*row]),
                Entry::File(path) => pool.get_mut(path).and_then(VecDeque::pop_front),
            };
            match (row, entry) {
                (Some(row), _) if row.2 == number => {}
                (Some(row), _) => {
                    self.db.execute(
                        "UPDATE djmdSongPlaylist SET TrackNo = ?2, rb_local_usn = ?3,
                            updated_at = ?4
                         WHERE ID = ?1",
                        params![row.0, number, self.usn.next(), self.now],
                    )?;
                }
                (None, Entry::File(path)) => {
                    let content = self.contents[*path][0].id.clone();
                    self.db.execute(
                        "INSERT INTO djmdSongPlaylist (ID, PlaylistID, ContentID, TrackNo, UUID,
                            rb_local_usn, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                        params![
                            uuid()?,
                            playlist,
                            content,
                            number,
                            uuid()?,
                            self.usn.next(),
                            self.now
                        ],
                    )?;
                }
                (None, Entry::Kept(_)) => {}
            }
        }
        for row in pool.values().flatten() {
            self.db.execute("DELETE FROM djmdSongPlaylist WHERE ID = ?1", [&row.0])?;
        }
        Ok(true)
    }
}

/// How a track's beat grid compares with the one in rekordbox's analysis
/// file.
enum Grid {
    Same,
    /// Changed in RofLoxBox: the analysis file to write it into.
    Differs(PathBuf),
    /// No grid of rekordbox's to change (the track's is RofLoxBox's own).
    None,
}

fn grid_differs(analysis: &str, track: &Track, share: &Path) -> Grid {
    if analysis.is_empty() || track.tempo.is_empty() {
        return Grid::None;
    }
    let dat = share.join(analysis.trim_start_matches('/'));
    let Some(grid) = AnlzFile::open(&dat).ok().and_then(|f| f.beat_grid().cloned()) else {
        return Grid::None;
    };
    let original = crate::usb_import::grid_markers(&grid);
    if original.is_empty() {
        Grid::None
    } else if crate::usb_export::same_markers(&original, &track.tempo) {
        Grid::Same
    } else {
        Grid::Differs(dat)
    }
}

/// rekordbox's colour number nearest to a hot cue's colour.
pub(crate) fn nearest_hot_cue_color(rgb: [u8; 3]) -> i64 {
    HOT_CUE_COLORS.iter().min_by_key(|(_, c)| color_distance(*c, rgb)).map_or(0, |(index, _)| *index)
}

/// The number (1–8) of the memory cue colour nearest to `rgb`.
pub(crate) fn nearest_memory_color(rgb: [u8; 3]) -> i64 {
    (1..).zip(MEMORY_COLORS).min_by_key(|(_, c)| color_distance(*c, rgb)).map_or(0, |(number, _)| number)
}

fn color_distance(a: [u8; 3], b: [u8; 3]) -> i32 {
    (0..3).map(|i| (i32::from(a[i]) - i32::from(b[i])).pow(2)).sum()
}

/// A time in rekordbox's frames (150 a second), as it stores beside
/// milliseconds.
fn frames(ms: i64) -> i64 {
    if ms < 0 { 0 } else { ms * 150 / 1000 }
}

/// A random UUID (version 4), as rekordbox gives its rows.
/// What to write of a track's analysis for rekordbox.
enum AnalysisJob {
    /// All of it, for a track added just now.
    Added,
    /// All of it, for a track rekordbox has without any.
    Missing,
    /// Just the 3-band waveforms (`.2EX`) beside the analysis at this path.
    ThreeBand(String),
    /// All of it again at this path, where its files are missing.
    Rewrite(String),
    /// All of it again at this path, where its files lack a waveform; the
    /// old files are kept first.
    Refresh(String),
}

/// Whether `path` is a Windows drive path (`C:\…` or `C:/…`).
fn windows_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// A file path as rekordbox writes it: on Windows with `/` between the
/// folders (`C:/Users/…`), as rekordbox's own rows have them. rekordbox
/// plays a file given with backslashes but can't analyse it.
fn rekordbox_path(path: &Path) -> String {
    rekordbox_path_text(&path.to_string_lossy())
}

fn rekordbox_path_text(path: &str) -> String {
    if windows_drive_path(path) { path.replace('\\', "/") } else { path.to_owned() }
}

/// What a file path is looked up by: Windows paths with either slash and
/// in any case (Windows doesn't tell them apart) are the same file.
fn path_key(path: &str) -> String {
    if windows_drive_path(path) { path.replace('\\', "/").to_lowercase() } else { path.to_owned() }
}

/// A Windows path rekordbox has with backslashes (written so by an older
/// RofLoxBox).
fn backslashed_windows_path(path: &str) -> bool {
    windows_drive_path(path) && path.contains('\\')
}

/// The waveform sections every analysis rekordbox writes has: in the
/// `.DAT` the overview and its small version, in the `.EXT` the scrolling
/// and colour waveforms with their overview, in the `.2EX` (when there is
/// one) the 3-band waveform and its overview.
const WAVEFORMS: [(&str, &[&[u8; 4]]); 3] = [
    ("DAT", &[b"PWAV", b"PWV2"]),
    ("EXT", &[b"PWV3", b"PWV5", b"PWV4"]),
    ("2EX", &[b"PWV7", b"PWV6"]),
];

/// The overviews rekordbox draws in its track list, by file.
const OVERVIEWS: [(&str, &[u8; 4]); 3] = [("DAT", b"PWAV"), ("EXT", b"PWV4"), ("2EX", b"PWV6")];

/// A track shorter than this may well have an empty overview (rekordbox's
/// own one-second `silent.mp3`, for one).
const EMPTY_OVERVIEW_MIN_SECS: f64 = 10.0;

/// Whether the analysis at `dat` lacks one of rekordbox's waveforms, or
/// (`long`: the track isn't one that may be silent) has an overview for
/// the track list that is empty (all zeros).
fn lacks_waveforms(dat: &Path, long: bool) -> bool {
    let missing = WAVEFORMS.iter().any(|(extension, wanted)| {
        let path = dat.with_extension(extension);
        match section_tags(&path) {
            Some(tags) => wanted.iter().any(|w| !tags.contains(*w)),
            // No .2EX is done apart ([`AnalysisJob::ThreeBand`]).
            None => *extension != "2EX",
        }
    });
    missing
        || long && OVERVIEWS.iter().any(|(extension, tag)| {
            let Ok(file) = rofloxbox_formats::anlz::AnlzFile::open(dat.with_extension(extension)) else {
                return false;
            };
            file.sections.iter().any(|s| match s {
                Section::Waveform(w) if s.tag() == **tag => w.data.iter().all(|&b| b == 0),
                _ => false,
            })
        })
}

/// The tags of an analysis file's sections; `None` if it can't be read.
fn section_tags(path: &Path) -> Option<Vec<[u8; 4]>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut head = [0u8; 12];
    file.read_exact(&mut head).ok()?;
    if &head[..4] != b"PMAI" {
        return None;
    }
    let mut at = u64::from(u32::from_be_bytes([head[4], head[5], head[6], head[7]]));
    let mut tags = Vec::new();
    while at + 12 <= length {
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head).ok()?;
        let len = u64::from(u32::from_be_bytes([head[8], head[9], head[10], head[11]]));
        if len == 0 {
            break;
        }
        tags.push([head[0], head[1], head[2], head[3]]);
        at += len;
    }
    Some(tags)
}

/// What an audio file says of itself.
struct AudioProperties {
    bitrate: Option<u32>,
    sample_rate: Option<u32>,
    /// 16 for lossy files (as rekordbox has them).
    bit_depth: u32,
    length: Option<f64>,
}

fn audio_properties(path: &Path) -> AudioProperties {
    use lofty::prelude::*;
    let read = lofty::read_from_path(path).ok();
    let properties = read.as_ref().map(|f| f.properties());
    AudioProperties {
        bitrate: properties.and_then(|p| p.audio_bitrate()),
        sample_rate: properties.and_then(|p| p.sample_rate()),
        bit_depth: properties.and_then(|p| p.bit_depth()).map_or(16, u32::from),
        length: properties.map(|p| p.duration().as_secs_f64()).filter(|&s| s > 0.0),
    }
}

/// rekordbox's number for an audio file's type; `None` for one it doesn't
/// take.
fn file_type(path: &Path) -> Option<i64> {
    let extension = path.extension()?.to_string_lossy().to_lowercase();
    Some(match extension.as_str() {
        "mp3" => 1,
        "mp4" => 3,
        "m4a" | "aac" => 4,
        "flac" => 5,
        "wav" => 11,
        "aif" | "aiff" => 12,
        _ => return None,
    })
}

/// Where rekordbox keeps the analysis of the track with `uuid`:
/// `/PIONEER/USBANLZ/<its first 3>/<the rest>/ANLZ0000.DAT`.
fn analysis_path(uuid: &str) -> Option<String> {
    (uuid.len() > 3 && uuid.is_ascii())
        .then(|| format!("/PIONEER/USBANLZ/{}/{}/ANLZ0000.DAT", &uuid[..3], &uuid[3..]))
}

/// `f` of each item, several at a time (all cores but one, at most six:
/// each may hold a decoded track); in the items' order.
fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get().saturating_sub(1).clamp(1, 6))
        .min(items.len().max(1));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let result = f(item);
                    if let Ok(mut results) = results.lock() {
                        results[i] = Some(result);
                    }
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .into_iter()
        .map(|r| r.expect("every item is done once the threads are"))
        .collect()
}

/// What rekordbox's `Analysed` says of a track it analysed itself (every
/// one in its libraries we've seen).
const ANALYSED: i64 = 105;

/// Writes a track's analysis (`.DAT`, `.EXT`) where rekordbox keeps it for
/// the track with `uuid` (`share/PIONEER/USBANLZ/<3>/<rest>/ANLZ0000.DAT`,
/// as rekordbox names them): rekordbox's own if the track came with it,
/// otherwise worked out from the audio, rekordbox's way. Returns the path
/// for `AnalysisDataPath`; `None` if it couldn't be written.
fn write_track_analysis(share: &Path, uuid: &str, track: &Track) -> Option<String> {
    let analysis = analysis_path(uuid)?;
    // rekordbox's newer files give just the file's name.
    let name = track.path.file_name().map(|n| n.to_string_lossy().into_owned())?;
    let written = crate::usb_export::write_analysis(
        share,
        &analysis,
        &format!("?/{name}"),
        track,
        crate::deck::AnalysisMethod::Rekordbox,
        true,
    );
    // Unreadable audio: rekordbox analyses it itself, as before.
    written.ok().map(|()| analysis)
}

fn uuid() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!(keep!("no random numbers: {e}")))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32]))
}

/// A playlist id as `masterPlaylists6.xml` writes it: hexadecimal, `0` for
/// the top.
fn list_id(id: &str) -> String {
    if id == "root" {
        return "0".into();
    }
    id.parse::<u64>().map_or_else(|_| id.to_owned(), |n| format!("{n:X}"))
}

/// Applies `changes` to rekordbox's `masterPlaylists6.xml`, keeping the
/// rest of the file as it is (and a copy of it in `backup`).
fn update_playlist_list(path: &Path, changes: &[ListChange], backup: &Backup) -> Result<()> {
    backup.keep(path, path.parent().unwrap_or(Path::new("")), "")?;
    let text =
        std::fs::read_to_string(path).with_context(|| fill(tr("reading {}"), &[&path.display()]))?;
    let updated = changed_playlist_list(&text, changes, chrono::Utc::now().timestamp_millis());
    let temporary = path.with_extension("xml.RofLoxBox");
    std::fs::write(&temporary, updated)
        .with_context(|| fill(tr("writing {}"), &[&temporary.display()]))?;
    std::fs::rename(&temporary, path).with_context(|| fill(tr("replacing {}"), &[&path.display()]))?;
    Ok(())
}

fn changed_playlist_list(text: &str, changes: &[ListChange], millis: i64) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split(newline).map(str::to_owned).collect();
    let find = |lines: &[String], id: &str| {
        let needle = format!("<NODE Id=\"{}\"", list_id(id));
        lines.iter().position(|l| l.trim_start().starts_with(&needle))
    };
    let set = |line: &str, name: &str, value: &str| -> String {
        let key = format!(" {name}=\"");
        match line.find(&key) {
            Some(start) => {
                let from = start + key.len();
                let end = line[from..].find('"').map_or(line.len(), |e| from + e);
                format!("{}{value}{}", &line[..from], &line[end..])
            }
            None => line.to_owned(),
        }
    };
    for change in changes {
        match change {
            ListChange::Add { id, parent, attribute } => {
                if find(&lines, id).is_some() {
                    continue;
                }
                let line = format!(
                    "    <NODE Id=\"{}\" ParentId=\"{}\" Attribute=\"{attribute}\" \
                     Timestamp=\"{millis}\" Lib_Type=\"0\" CheckType=\"0\"/>",
                    list_id(id),
                    list_id(parent)
                );
                let at = lines
                    .iter()
                    .position(|l| l.trim_start().starts_with("</PLAYLISTS>"))
                    .unwrap_or(lines.len());
                lines.insert(at, line);
            }
            ListChange::Update { id, parent } => {
                if let Some(i) = find(&lines, id) {
                    let mut line = set(&lines[i], "Timestamp", &millis.to_string());
                    if !parent.is_empty() {
                        line = set(&line, "ParentId", &list_id(parent));
                    }
                    lines[i] = line;
                }
            }
            ListChange::Remove(id) => {
                if let Some(i) = find(&lines, id) {
                    lines.remove(i);
                }
            }
        }
    }
    lines.join(newline)
}

/// Writes a track's beat grid into rekordbox's analysis file `dat` (and
/// drops the summary of the old grid from the `.EXT` beside it), keeping
/// copies of both in `backup`.
fn write_grid(dat: &Path, track: &Track, share: &Path, backup: &Backup) -> Result<()> {
    let mut file = AnlzFile::open(dat)?;
    let ext_path = dat.with_extension("EXT");
    let ext = AnlzFile::open(&ext_path).ok();
    for original in [Some(dat), ext.as_ref().map(|_| ext_path.as_path())].into_iter().flatten() {
        backup.keep(original, share, "share")?;
    }
    crate::usb_export::replace_grid(&mut file, crate::usb_export::collection_grid(track));
    replace_file(dat, &file.to_bytes())?;
    if let Some(mut ext) = ext {
        ext.sections.retain(|s| !matches!(s, Section::ExtendedBeatGrid(_)));
        replace_file(&ext_path, &ext.to_bytes())?;
    }
    Ok(())
}

/// Puts `structure` (phrases) into rekordbox's analysis file `ext`, keeping
/// a copy of it in `backup`.
fn write_phrases(
    ext: &Path,
    structure: &SongStructure,
    share: &Path,
    backup: &Backup,
) -> Result<()> {
    let mut file = AnlzFile::open(ext)?;
    backup.keep(ext, share, "share")?;
    put_song_structure(&mut file, structure.clone());
    replace_file(ext, &file.to_bytes())
}

/// Puts `structure` in place of the file's phrases (after the rest when it
/// has none).
pub(crate) fn put_song_structure(file: &mut AnlzFile, structure: SongStructure) {
    match file.sections.iter_mut().find(|s| matches!(s, Section::SongStructure(_))) {
        Some(section) => *section = Section::SongStructure(structure),
        None => file.sections.push(Section::SongStructure(structure)),
    }
}

/// Repairs the analysis files below `dir` (a `PIONEER/USBANLZ` folder:
/// rekordbox's `share`, or a stick's) whose cue lists an older RofLoxBox
/// wrote so that rekordbox refuses them — without waveform, beat grid or
/// cues. Only those cue lists change; each file repaired is copied into
/// `backup` first (at its place below `dir`). Returns how many tracks were
/// repaired.
pub fn repair_analysis(dir: &Path, backup: &Path) -> Result<usize> {
    let mut repaired = 0;
    let Ok(outer) = std::fs::read_dir(dir) else { return Ok(0) };
    for folder in outer.flatten() {
        let Ok(inner) = std::fs::read_dir(folder.path()) else { continue };
        for track in inner.flatten() {
            let dat = track.path().join("ANLZ0000.DAT");
            let Ok(dat_bytes) = std::fs::read(&dat) else { continue };
            let ext = dat.with_extension("EXT");
            let ext_bytes = std::fs::read(&ext).ok();
            // A file that can't be read is left as it is.
            let Ok(fixed) = rofloxbox_formats::anlz::repair_cue_lists(&dat_bytes, ext_bytes.as_deref())
            else {
                continue;
            };
            if fixed.is_empty() {
                continue;
            }
            for (path, new) in [(&dat, &fixed.dat), (&ext, &fixed.ext)] {
                let Some(new) = new else { continue };
                let relative = path.strip_prefix(dir).unwrap_or(path);
                let kept = backup.join(relative);
                if let Some(parent) = kept.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(path, &kept).with_context(|| fill(tr("backing up {}"), &[&path.display()]))?;
                replace_file(path, new)?;
            }
            repaired += 1;
        }
    }
    Ok(repaired)
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("RofLoxBox");
    std::fs::write(&temporary, bytes)
        .with_context(|| fill(tr("writing {}"), &[&temporary.display()]))?;
    std::fs::rename(&temporary, path).with_context(|| fill(tr("replacing {}"), &[&path.display()]))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rekordbox_db::tests::library;
    use rofloxbox_formats::anlz::{Beat, BeatGrid};
    use rofloxbox_library::{Collection, ScannedFile};

    const LIST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\r\n\
        <MASTER_PLAYLIST Version=\"3.0.0\" AutomaticSync=\"0\">\r\n  <PLAYLISTS>\r\n\
        \x20   <NODE Id=\"f1\" ParentId=\"0\" Attribute=\"1\" Timestamp=\"0\" Lib_Type=\"0\" CheckType=\"0\"/>\r\n\
        \x20   <NODE Id=\"p1\" ParentId=\"f1\" Attribute=\"0\" Timestamp=\"0\" Lib_Type=\"0\" CheckType=\"0\"/>\r\n\
        \x20   <NODE Id=\"p2\" ParentId=\"0\" Attribute=\"0\" Timestamp=\"0\" Lib_Type=\"0\" CheckType=\"0\"/>\r\n\
        \x20   <NODE Id=\"s1\" ParentId=\"0\" Attribute=\"4\" Timestamp=\"0\" Lib_Type=\"0\" CheckType=\"0\"/>\r\n\
        \x20 </PLAYLISTS>\r\n</MASTER_PLAYLIST>\r\n";

    /// Analysis files with the memory cue list header an older RofLoxBox
    /// wrote are repaired in place, a copy kept; healthy ones aren't
    /// touched.
    #[test]
    fn broken_analysis_files_are_repaired_with_a_copy_kept() {
        use rofloxbox_formats::anlz::{Cue, CueKind, CueList, CueListKind};
        let root = std::env::temp_dir().join(format!("rofloxbox-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("USBANLZ");
        let cue = |time_ms| Cue {
            hot_cue: None,
            kind: CueKind::Cue,
            time_ms,
            loop_end_ms: None,
            status: None,
            color_id: None,
            loop_beats: None,
            comment: None,
            hot_cue_color: None,
            order: None,
            trailer: Vec::new(),
        };
        let file = AnlzFile {
            sections: vec![Section::Cues(CueList {
                kind: CueListKind::Memory,
                extended: false,
                memory_count: u32::MAX,
                cues: vec![cue(100), cue(200)],
            })],
        };
        let healthy = file.to_bytes();
        let mut broken = healthy.clone();
        broken[28 + 0x14..28 + 0x18].copy_from_slice(&[0xff; 4]);
        for (name, bytes) in [("bad", &broken), ("good", &healthy)] {
            std::fs::create_dir_all(dir.join("P001").join(name)).unwrap();
            std::fs::write(dir.join("P001").join(name).join("ANLZ0000.DAT"), bytes).unwrap();
        }
        let backup = root.join("backup");
        assert_eq!(repair_analysis(&dir, &backup).unwrap(), 1);
        assert_eq!(std::fs::read(dir.join("P001/bad/ANLZ0000.DAT")).unwrap(), healthy);
        assert_eq!(std::fs::read(backup.join("P001/bad/ANLZ0000.DAT")).unwrap(), broken);
        assert!(!backup.join("P001/good").exists());
        assert_eq!(repair_analysis(&dir, &backup).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A rekordbox library in a new folder: `master.db` (track `t1` with an
    /// analysis file holding a 174 BPM grid), `masterPlaylists6.xml`, and a
    /// new audio file `New.mp3`.
    fn folder(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rofloxbox-rbsave-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("share/PIONEER/USBANLZ/a")).unwrap();
        library(&root.join("master.db"), "secret");
        let db = crate::rekordbox_db::connect(&root.join("master.db"), "secret", true).unwrap();
        db.execute(
            "UPDATE djmdContent SET AnalysisDataPath = '/PIONEER/USBANLZ/a/ANLZ0000.DAT'
             WHERE ID = 't1'",
            [],
        )
        .unwrap();
        drop(db);
        std::fs::write(root.join("masterPlaylists6.xml"), LIST).unwrap();
        let beats = (0..8)
            .map(|i| Beat {
                bar_position: i % 4 + 1,
                tempo: 17400,
                time_ms: 100 + u32::from(i) * 345,
            })
            .collect();
        let dat = AnlzFile {
            sections: vec![
                Section::Path("/music/One.wav".into()),
                Section::BeatGrid(BeatGrid { beats }),
            ],
        };
        std::fs::write(root.join("share/PIONEER/USBANLZ/a/ANLZ0000.DAT"), dat.to_bytes()).unwrap();
        std::fs::write(root.join("New.mp3"), b"not really audio").unwrap();
        root
    }

    /// The collection with rekordbox's library at `root` read into it.
    fn collection(root: &Path) -> Collection {
        let opened = crate::rekordbox_db::open_any(&root.join("master.db"), "secret").unwrap();
        let mut collection = Collection::default();
        collection.import_rekordbox(opened.library);
        collection.rekordbox_count = Some(opened.count);
        collection
    }

    fn snapshot(c: &Collection) -> Snapshot {
        Snapshot::of(c).expect("read from rekordbox")
    }

    fn plain(root: &Path) -> Connection {
        crate::rekordbox_db::connect(&root.join("master.db"), "secret", false).unwrap()
    }

    fn node(c: &Collection, name: &str) -> u32 {
        c.nodes.iter().find(|n| n.name == name).unwrap().id
    }

    /// Two seconds of a 440 Hz tone at `path` (16-bit mono WAV).
    fn tone(path: &Path) {
        let rate = 44_100u32;
        let samples: Vec<i16> = (0..rate * 2)
            .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 12_000.0) as i16)
            .collect();
        let data_len = samples.len() as u32 * 2;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        std::fs::write(path, wav).unwrap();
    }

    /// Repairing writes a track's analysis again when it lacks one of
    /// rekordbox's waveforms (an older RofLoxBox left out the small
    /// overview rekordbox shows in the track list), keeping the old files;
    /// a plain save leaves it.
    #[test]
    fn repair_writes_missing_waveforms_again() {
        let root = folder("refresh");
        let backups = root.join("backups");
        let mut c = collection(&root);
        let path = root.join("Tone.wav");
        tone(&path);
        c.merge(vec![ScannedFile {
            path: path.clone(),
            title: "Tone".into(),
            duration: 2.0,
            bpm: Some(120.0),
            sample_rate: Some(44_100),
            ..ScannedFile::default()
        }]);
        let id = c.tracks.iter().find(|t| t.path == path).unwrap().id;
        let list = c.create("With tone", NodeKind::Playlist, Some(node(&c, "Sets")));
        c.add_to_playlist(list, &[id]);
        save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        let analysis: String = plain(&root)
            .query_row("SELECT AnalysisDataPath FROM djmdContent WHERE FolderPath = ?1", [path.to_string_lossy()], |r| r.get(0))
            .unwrap();
        let ext = root.join("share").join(analysis.trim_start_matches('/')).with_extension("EXT");
        // As an older RofLoxBox wrote it: without the colour overview.
        let mut file = AnlzFile::open(&ext).unwrap();
        file.sections.retain(|s| s.tag() != *b"PWV4");
        let old = file.to_bytes();
        std::fs::write(&ext, &old).unwrap();
        let c = collection(&root);

        let plain_save = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        assert_eq!(plain_save.repaired, 0);
        assert_eq!(std::fs::read(&ext).unwrap(), old);

        let repaired = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, true).unwrap();
        assert_eq!(repaired.repaired, 1, "{repaired:?}");
        assert!(AnlzFile::open(&ext).unwrap().sections.iter().any(|s| s.tag() == *b"PWV4"));
        let kept: Vec<_> = walk(&backups).into_iter().filter(|p| p.ends_with("ANLZ0000.EXT")).collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(std::fs::read(&kept[0]).unwrap(), old);
        // Nothing more to repair.
        let again = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, true).unwrap();
        assert_eq!(again.repaired, 0);
    }

    /// An overview of nothing but zeros counts as missing, except for a
    /// short track (one that may be silent); a missing one always does.
    #[test]
    fn empty_overviews_count_as_missing_for_long_tracks() {
        use rofloxbox_formats::anlz::{Waveform, WaveformKind};
        let dir = std::env::temp_dir().join(format!("rofloxbox-overview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wave = |kind, entry_len, byte| Section::Waveform(Waveform { kind, entry_len, data: vec![byte; 60] });
        let write = |ext: &str, sections| {
            std::fs::write(dir.join(format!("ANLZ0000.{ext}")), AnlzFile { sections }.to_bytes()).unwrap();
        };
        let dat = dir.join("ANLZ0000.DAT");
        write("DAT", vec![wave(WaveformKind::Preview, 1, 5), wave(WaveformKind::TinyPreview, 1, 5)]);
        write("2EX", vec![wave(WaveformKind::ThreeBandDetail, 3, 5), wave(WaveformKind::ThreeBandPreview, 3, 5)]);
        let ext = |overview| {
            vec![
                wave(WaveformKind::Detail, 1, 5),
                wave(WaveformKind::ColorDetail, 2, 5),
                wave(WaveformKind::ColorPreview, 6, overview),
            ]
        };
        write("EXT", ext(5));
        assert!(!lacks_waveforms(&dat, true));
        write("EXT", ext(0));
        assert!(lacks_waveforms(&dat, true));
        assert!(!lacks_waveforms(&dat, false));
        write("EXT", ext(5)[..2].to_vec());
        assert!(lacks_waveforms(&dat, false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows paths are the same file whichever way their slashes lean and
    /// in any case; rekordbox gets them with `/`. Other paths are as they are.
    #[test]
    fn windows_paths_match_and_are_written_as_rekordbox_writes_them() {
        assert_eq!(path_key("C:\\Music\\Night Raver.wav"), path_key("c:/music/night raver.WAV"));
        assert_eq!(rekordbox_path_text("C:\\Music\\A, B - Night Raver.wav"), "C:/Music/A, B - Night Raver.wav");
        assert_eq!(rekordbox_path_text("/Users/me/a\\b.wav"), "/Users/me/a\\b.wav");
        assert_ne!(path_key("/Users/Me/a.wav"), path_key("/Users/me/a.wav"));
        assert!(backslashed_windows_path("D:\\x.wav") && !backslashed_windows_path("D:/x.wav"));
    }

    /// Repairing rewrites a track's path an older RofLoxBox gave rekordbox
    /// with backslashes (rekordbox plays it but can't analyse it); a plain
    /// save leaves it.
    #[test]
    fn repair_writes_backslashed_paths_with_slashes() {
        let root = folder("slashes");
        let backups = root.join("backups");
        let db = crate::rekordbox_db::connect(&root.join("master.db"), "secret", true).unwrap();
        db.execute("UPDATE djmdContent SET FolderPath = 'C:\\Music\\One.wav' WHERE ID = 't1'", []).unwrap();
        drop(db);
        let c = collection(&root);
        let path_of = || -> String {
            plain(&root).query_row("SELECT FolderPath FROM djmdContent WHERE ID = 't1'", [], |r| r.get(0)).unwrap()
        };
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        assert_eq!((saved.paths_fixed, path_of()), (0, "C:\\Music\\One.wav".to_owned()));
        let c = collection(&root);
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, true).unwrap();
        assert_eq!((saved.paths_fixed, path_of()), (1, "C:/Music/One.wav".to_owned()));
        let c = collection(&root);
        let again = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, true).unwrap();
        assert_eq!(again.paths_fixed, 0);
    }

    /// Every file below `dir`.
    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    /// A track new to rekordbox goes in with RofLoxBox's analysis where
    /// rekordbox keeps its own (named by the track's UUID), so rekordbox
    /// shows its waveform without analysing it again.
    #[test]
    fn added_tracks_come_with_their_analysis() {
        use rofloxbox_formats::anlz::WaveformKind;
        let root = folder("analysis");
        let backups = root.join("backups");
        let mut c = collection(&root);
        let rate = 44_100u32;
        let path = root.join("Tone.wav");
        tone(&path);
        c.merge(vec![ScannedFile {
            path: path.clone(),
            title: "Tone".into(),
            duration: 2.0,
            bpm: Some(120.0),
            sample_rate: Some(rate),
            ..ScannedFile::default()
        }]);
        let tone = c.tracks.iter().find(|t| t.path == path).unwrap().id;
        let list = c.create("With tone", NodeKind::Playlist, Some(node(&c, "Sets")));
        c.add_to_playlist(list, &[tone]);

        let saved =
            save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        assert_eq!((saved.added, saved.unanalysed), (1, 0), "{saved:?}");
        let (uuid, analysis, analysed): (String, String, i64) = plain(&root)
            .query_row(
                "SELECT UUID, AnalysisDataPath, Analysed FROM djmdContent WHERE FolderPath = ?1",
                [path.to_str().unwrap()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            analysis,
            format!("/PIONEER/USBANLZ/{}/{}/ANLZ0000.DAT", &uuid[..3], &uuid[3..])
        );
        assert_eq!(analysed, ANALYSED);
        let dat = root.join("share").join(analysis.trim_start_matches('/'));
        let waveforms = |file: &AnlzFile| -> Vec<WaveformKind> {
            file.sections
                .iter()
                .filter_map(|s| match s {
                    Section::Waveform(w) => Some(w.kind),
                    _ => None,
                })
                .collect()
        };
        let dat_file = AnlzFile::open(&dat).unwrap();
        assert!(waveforms(&dat_file).contains(&WaveformKind::Preview));
        assert!(matches!(&dat_file.sections[0], Section::Path(p) if p == "?/Tone.wav"));
        let ext = AnlzFile::open(dat.with_extension("EXT")).unwrap();
        assert!(waveforms(&ext).contains(&WaveformKind::ColorDetail));
        // The 3-band waveforms too, so rekordbox 7 needn't work them out.
        let two_ex = AnlzFile::open(dat.with_extension("2EX")).unwrap();
        assert_eq!(
            waveforms(&two_ex),
            [WaveformKind::ThreeBandDetail, WaveformKind::ThreeBandPreview]
        );
        let detail = two_ex.waveform(WaveformKind::ThreeBandDetail).unwrap();
        assert_eq!(detail.data.len(), 300 * 3, "150 columns a second");
        assert!(detail.data.iter().all(|&v| v <= 127));
        let pwvc = |s: &Section| matches!(s, Section::Unknown { tag, .. } if tag == b"PWVC");
        assert!(two_ex.sections.iter().any(pwvc));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A converted file that replaced its original: rekordbox's entry
    /// moves to it (same row, cues and all), no second one is added.
    #[test]
    fn a_replaced_track_moves_in_rekordbox() {
        let root = folder("moved");
        let backups = root.join("backups");
        let mut c = collection(&root);
        let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
        c.update_track(one, |t| {
            t.rekordbox_path = Some(t.path.clone());
            t.path = PathBuf::from("/music/One.mp3");
            (t.bitrate, t.sample_rate) = (Some(320), Some(44_100));
        });
        // In a playlist rekordbox gets, where it would be added if unknown.
        let list = c.create("Moved", NodeKind::Playlist, Some(node(&c, "Sets")));
        c.add_to_playlist(list, &[one]);
        let saved =
            save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        assert_eq!((saved.moved.clone(), saved.added), (vec![one], 0), "{saved:?}");
        let (path, file_type, bitrate): (String, i64, i64) = plain(&root)
            .query_row(
                "SELECT FolderPath, FileType, BitRate FROM djmdContent WHERE ID = 't1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((path.as_str(), file_type, bitrate), ("/music/One.mp3", 1, 320));
        c.moved_in_rekordbox(&saved.moved);
        assert!(c.track(one).unwrap().rekordbox_path.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Memory cues' colours go into the library and come back; one without a
    /// colour here leaves the library's as it is.
    #[test]
    fn saves_memory_cue_colors() {
        let root = folder("memory-colors");
        let backups = root.join("backups");
        let mut c = collection(&root);
        let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
        let color_at = |c: &Collection, start: f64| {
            let track = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap();
            track.cues.iter().find(|q| (q.start - start).abs() < 1e-6).unwrap().color
        };
        assert_eq!(color_at(&c, 3.0), Some(MEMORY_COLORS[4]));
        let new = |start: f64, color| Cue {
            kind: CueKind::Memory,
            start,
            end: None,
            color,
            name: String::new(),
            active: false,
            loop_beats: None,
        };
        c.update_track(one, |t| {
            for cue in t.cues.iter_mut().filter(|q| q.kind == CueKind::Memory) {
                // The active loop (at 0.1 s) turns blue, the yellow one unknown.
                cue.color = cue.active.then_some(MEMORY_COLORS[6]);
            }
            t.cues.extend([new(20.0, Some(MEMORY_COLORS[7])), new(21.0, None)]);
        });
        save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        let c = collection(&root);
        let colors = [0.1, 3.0, 20.0, 21.0].map(|start| color_at(&c, start));
        assert_eq!(colors, [Some(MEMORY_COLORS[6]), Some(MEMORY_COLORS[4]), Some(MEMORY_COLORS[7]), None]);
        let db = crate::rekordbox_db::connect(&root.join("master.db"), "secret", true).unwrap();
        let purple: i64 = db
            .query_row("SELECT Color FROM djmdCue WHERE InMsec = 20000", [], |row| row.get(0))
            .unwrap();
        assert_eq!(purple, 7, "pink is 0");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The active loop goes to rekordbox's ActiveLoop and comes back from
    /// it; moving it to another loop clears the old one.
    #[test]
    fn saves_the_active_loop() {
        let root = folder("active");
        let backups = root.join("backups");
        let mut c = collection(&root);
        let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
        let memory_loop = |start: f64, active| Cue {
            kind: CueKind::Memory,
            start,
            end: Some(start + 4.0),
            color: None,
            name: String::new(),
            active,
            loop_beats: Some((8, 1)),
        };
        // The library's own active loop (kind 4, at 0.1 s) is read as one.
        assert!(c.track(one).unwrap().cues.iter().any(|q| q.active && (q.start - 0.1).abs() < 1e-6));
        c.update_track(one, |t| {
            for cue in &mut t.cues {
                cue.active = false;
            }
            t.cues.extend([memory_loop(20.0, true), memory_loop(40.0, false)]);
        });
        save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        // rekordbox marks the active loop by its kind (4); its ActiveLoop
        // column stays 0.
        let flags = |root: &Path| -> Vec<(i64, i64)> {
            let db = plain(root);
            let mut statement = db
                .prepare(
                    "SELECT InMsec, Kind FROM djmdCue
                     WHERE ContentID = 't1' AND Kind IN (0, 4) AND OutMsec > 0
                        AND coalesce(ActiveLoop, 0) = 0
                     ORDER BY InMsec",
                )
                .unwrap();
            statement
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let saved = flags(&root);
        assert!(
            saved.contains(&(100, 0)) && saved.contains(&(20_000, 4)) && saved.contains(&(40_000, 0)),
            "{saved:?}"
        );
        // Their length in beats, as rekordbox keeps it (8 beats: 0x0008_0001);
        // the library's own loop keeps its 2.
        let sizes: Vec<(i64, i64)> = {
            let db = plain(&root);
            let mut statement = db
                .prepare("SELECT InMsec, coalesce(BeatLoopSize, 0) FROM djmdCue WHERE ContentID = 't1' AND OutMsec > 0 ORDER BY InMsec")
                .unwrap();
            statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        assert!(sizes.contains(&(100, 0x0002_0001)) && sizes.contains(&(20_000, 0x0008_0001)), "{sizes:?}");
        let mut c = collection(&root);
        let read = |c: &Collection| -> Vec<f64> {
            let track = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap();
            track.cues.iter().filter(|q| q.active).map(|q| q.start).collect()
        };
        assert_eq!(read(&c), [20.0]);
        let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
        c.update_track(one, |t| {
            for cue in &mut t.cues {
                cue.active = cue.end.is_some() && (cue.start - 40.0).abs() < 0.01;
            }
        });
        save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        let saved = flags(&root);
        assert!(saved.contains(&(20_000, 0)) && saved.contains(&(40_000, 4)), "{saved:?}");
        assert_eq!(read(&collection(&root)), [40.0]);
    }

    #[test]
    fn saves_tags_cues_grids_tracks_and_playlists() {
        let root = folder("all");
        let backups = root.join("backups");
        let mut c = collection(&root);
        let id = |c: &Collection, path: &str| {
            c.tracks.iter().find(|t| t.path == Path::new(path)).unwrap().id
        };
        let (one, two) = (id(&c, "/music/One.wav"), id(&c, "/music/Two.wav"));
        assert_eq!(c.track(one).unwrap().tempo.len(), 1, "the grid was read");
        c.update_track(one, |t| {
            t.title = "One (edit)".into();
            t.artist = "Someone".into();
            t.genre = "Drum & Bass".into();
            t.rating = 5;
            t.color = Some(6);
            // The same key in the other notation: no change.
            t.key = Some("Am".into());
            let hot = |t: &rofloxbox_library::Track, n| {
                t.cues.iter().position(|c| c.kind == CueKind::Hot(n)).unwrap()
            };
            let (a, d) = (hot(t, 0), hot(t, 3));
            t.cues[a].start = 1.5;
            t.cues[d].name = "build".into();
            t.cues.push(Cue {
                kind: CueKind::Memory,
                start: 10.0,
                end: None,
                color: None,
                name: String::new(),
                active: false,
                loop_beats: None,
            });
            t.tempo[0].start = 0.12;
        });
        c.merge(vec![ScannedFile {
            path: root.join("New.mp3"),
            title: "New".into(),
            artist: "Artist".into(),
            album: String::new(),
            genre: String::new(),
            label: String::new(),
            comment: String::new(),
            year: Some(2025),
            track_number: None,
            duration: 181.4,
            bpm: Some(172.0),
            key: Some("5A".into()),
            sample_rate: Some(44100),
            bitrate: Some(320),
            has_artwork: false,
            file_size: 16,
            modified: 0,
        }]);
        let new = id(&c, root.join("New.mp3").to_str().unwrap());
        let friday = node(&c, "Friday");
        c.rename(friday, "Saturday");
        c.move_in_playlist(friday, &[1], 0);
        c.delete(node(&c, "All"));
        let made = c.create("Made", NodeKind::Playlist, Some(node(&c, "Sets")));
        c.add_to_playlist(made, &[new, one]);

        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        assert_eq!((saved.tracks, saved.cues, saved.grids, saved.added), (1, 1, 1, 1), "{saved:?}");
        assert_eq!(saved.ids.len(), 1);
        assert_eq!(saved.ids[0].0, made);

        let db = plain(&root);
        let count: i64 = db.query_row("SELECT int_1 FROM agentRegistry", [], |r| r.get(0)).unwrap();
        assert_eq!(count, saved.count);
        assert!(count > 500);
        let row: (String, String, String, i64, String, String, i64) = db
            .query_row(
                "SELECT c.Title, ar.Name, g.Name, c.Rating, c.ColorID, c.KeyID, c.BPM
                 FROM djmdContent c JOIN djmdArtist ar ON ar.ID = c.ArtistID
                 JOIN djmdGenre g ON g.ID = c.GenreID WHERE c.ID = 't1'",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "One (edit)".into(),
                "Someone".into(),
                "Drum & Bass".into(),
                5,
                "6".into(),
                "k1".into(),
                17400
            )
        );
        let untouched: i64 = db
            .query_row("SELECT rb_local_usn FROM djmdContent WHERE ID = 't2'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(untouched, 401);

        let mut statement = db
            .prepare(
                "SELECT ID, Kind, InMsec, OutMsec, Comment, InFrame FROM djmdCue ORDER BY InMsec",
            )
            .unwrap();
        let cues: Vec<(String, i64, i64, i64, String, Option<i64>)> = statement
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let kinds: Vec<(i64, i64, i64, &str)> =
            cues.iter().map(|c| (c.1, c.2, c.3, c.4.as_str())).collect();
        assert_eq!(
            kinds,
            [
                (4, 100, 900, ""),
                (1, 1500, -1, ""),
                (5, 2000, -1, "build"),
                (0, 3000, 5000, ""),
                (0, 10000, -1, "")
            ]
        );
        assert_eq!(cues[2].0, "c2", "a changed cue keeps its row");
        assert_eq!(cues[1].5, Some(225), "frames beside milliseconds");

        let (new_id, file_type, device): (String, i64, String) = db
            .query_row(
                "SELECT ID, FileType, DeviceID FROM djmdContent WHERE FileNameL = 'New.mp3'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((file_type, device.as_str()), (1, "dev"));

        let entries = |playlist: &str| -> Vec<(String, String)> {
            let mut statement = db
                .prepare("SELECT ID, ContentID FROM djmdSongPlaylist WHERE PlaylistID = ?1 ORDER BY TrackNo")
                .unwrap();
            statement
                .query_map([playlist], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(entries("p1"), [("e2".into(), "t1".into()), ("e1".into(), "t2".into())]);
        assert!(entries("p2").is_empty());
        let made_id = &saved.ids[0].1;
        let made_entries: Vec<String> = entries(made_id).into_iter().map(|e| e.1).collect();
        assert_eq!(made_entries, [new_id, "t1".to_owned()]);
        let mut statement = db
            .prepare("SELECT ID, ParentID, Seq, Name FROM djmdPlaylist ORDER BY ParentID, Seq")
            .unwrap();
        let playlists: Vec<(String, String, i64, String)> = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            playlists,
            [
                ("p1".into(), "f1".into(), 1, "Saturday".into()),
                (made_id.clone(), "f1".into(), 2, "Made".into()),
                ("f1".into(), "root".into(), 1, "Sets".into()),
                ("s1".into(), "root".into(), 2, "Smart".into()),
            ]
        );

        let list = std::fs::read_to_string(root.join("masterPlaylists6.xml")).unwrap();
        assert!(!list.contains("Id=\"p2\""));
        let made_hex = format!("{:X}", made_id.parse::<u64>().unwrap());
        assert!(list.contains(&format!("<NODE Id=\"{made_hex}\" ParentId=\"f1\" Attribute=\"0\"")));
        assert!(!list.contains("Id=\"p1\" ParentId=\"f1\" Attribute=\"0\" Timestamp=\"0\""));
        assert!(list.ends_with("</MASTER_PLAYLIST>\r\n"));

        let dat = AnlzFile::open(root.join("share/PIONEER/USBANLZ/a/ANLZ0000.DAT")).unwrap();
        assert_eq!(dat.beat_grid().unwrap().beats[0].time_ms, 120);
        let backup = std::fs::read_dir(&backups).unwrap().next().unwrap().unwrap().path();
        for kept in ["master.db", "masterPlaylists6.xml", "share/PIONEER/USBANLZ/a/ANLZ0000.DAT"] {
            assert!(backup.join(kept).is_file(), "{kept} backed up");
        }

        // Saved again: nothing left to change, nothing written.
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);
        let again = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false).unwrap();
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1);

        // Read back, the library is what RofLoxBox had.
        let reread = collection(&root);
        let one = reread.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap();
        // Hot cues A and D, the memory cue, and both memory loops (the
        // kind 4 one kept as it was).
        assert_eq!(one.cues.len(), 5);
        assert!((one.tempo[0].start - 0.12).abs() < 0.001);
        let _ = std::fs::remove_dir_all(&root);
        let _ = two;
    }

    /// A track whose analysis panics is left out and counted; it isn't
    /// shown as in the making any more.
    #[test]
    fn a_crashing_track_does_not_stop_the_save() {
        let root = folder("crash");
        let track = collection(&root).tracks[0].clone();
        let progress = Progress::default();
        progress.start(2);
        let made = parallel(&[true, false], |&bad| {
            progress.track(&track, || {
                assert!(!bad, "a broken file");
                Some(1)
            })
        });
        assert_eq!(made, [None, Some(1)]);
        assert_eq!(progress.tracks(), Some((2, 2)));
        assert!(progress.slowest().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A library made from nothing reads back empty (its defaults in place),
    /// then takes the whole collection: tracks and playlists.
    #[test]
    fn a_new_library_takes_the_whole_collection() {
        let root = std::env::temp_dir().join(format!("rofloxbox-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("master.db");
        let count = crate::rekordbox_db::create(&path, "secret").unwrap();
        assert!(root.join("share").is_dir() && root.join("masterPlaylists6.xml").is_file());
        assert!(crate::rekordbox_db::create(&path, "secret").is_err(), "never over a library");
        let opened = crate::rekordbox_db::open_any(&path, "secret").unwrap();
        assert!(opened.library.tracks.is_empty() && opened.library.playlists.is_empty());
        assert_eq!(opened.count, count);
        let db = plain(&root);
        let rows = |table: &str| -> i64 {
            db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
        };
        assert_eq!((rows("djmdColor"), rows("djmdMenuItems"), rows("djmdProperty")), (8, 27, 1));
        drop(db);

        std::fs::write(root.join("One.mp3"), b"not really audio").unwrap();
        let xml = format!(
            r#"<DJ_PLAYLISTS><COLLECTION>
              <TRACK TrackID="1" Name="One" Location="file://localhost{}/One.mp3">
                <POSITION_MARK Type="0" Start="1.5" Num="0"/>
              </TRACK>
            </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT">
              <NODE Name="Set" Type="1" KeyType="0"><TRACK Key="1"/></NODE>
            </NODE></PLAYLISTS></DJ_PLAYLISTS>"#,
            root.display()
        );
        let mut c = Collection::default();
        c.import_rekordbox(rofloxbox_library::XmlLibrary::parse(xml.as_bytes()).unwrap());
        let snapshot = Snapshot::for_new_library(&c, count);
        let saved = save(&path, "secret", &snapshot, &root.join("b"), false, false).unwrap();
        assert_eq!(saved.added, 1);
        assert_eq!(snapshot.progress.tracks(), Some((1, 1)), "each track once");
        let reread = crate::rekordbox_db::open_any(&path, "secret").unwrap().library;
        assert_eq!(reread.tracks.len(), 1);
        assert_eq!(reread.tracks[0].cues.len(), 1);
        assert_eq!(reread.playlists.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Sections set by hand go into rekordbox's analysis file as phrases on
    /// its grid (the file kept in the backup); saved again, nothing changes.
    #[test]
    fn sections_set_by_hand_go_into_the_analysis_file() {
        let root = folder("phrases");
        let ext = root.join("share/PIONEER/USBANLZ/a/ANLZ0000.EXT");
        let file = AnlzFile { sections: vec![Section::Path("/music/One.wav".into())] };
        std::fs::write(&ext, file.to_bytes()).unwrap();
        let mut c = collection(&root);
        let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
        let mark =
            |start: f64, kind: &str| rofloxbox_library::SectionMark { start, kind: kind.into() };
        c.update_track(one, |t| t.sections = vec![mark(0.0, "Intro"), mark(1.48, "Drop")]);
        let backups = root.join("b");
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        let saved = saved.unwrap();
        assert_eq!(saved.phrases, 1);
        let written = AnlzFile::open(&ext).unwrap();
        let structure = written.song_structure().unwrap();
        let phrases: Vec<(u16, u16)> = structure.phrases.iter().map(|p| (p.beat, p.kind)).collect();
        assert_eq!(phrases, [(1, 1), (5, 5)]);
        assert!(!structure.masked, "read as it is there");
        assert!(written.path().is_some(), "the rest of the file stays");
        assert_eq!(content_link(&root), 77 | HAS_PHRASES, "the other marks stay");
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);
        let again = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        assert!(again.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn content_link(root: &Path) -> i64 {
        plain(root)
            .query_row("SELECT ContentLink FROM djmdContent WHERE ID = 't1'", [], |r| r.get(0))
            .unwrap()
    }

    /// A file that has phrases already, without the mark: only that is added.
    #[test]
    fn phrases_without_the_mark_get_it() {
        let root = folder("unmarked-phrases");
        let ext = root.join("share/PIONEER/USBANLZ/a/ANLZ0000.EXT");
        let dat = AnlzFile::open(ext.with_extension("DAT")).unwrap();
        let marks = [rofloxbox_library::SectionMark { start: 0.0, kind: "Drop".into() }];
        let theirs = crate::sections::song_structure(&marks, dat.beat_grid().unwrap(), None);
        let file = AnlzFile { sections: vec![Section::SongStructure(theirs.unwrap().for_library())] };
        std::fs::write(&ext, file.to_bytes()).unwrap();
        let before = std::fs::read(&ext).unwrap();
        let mut c = collection(&root);
        assert_eq!(content_link(&root), 77);
        let backups = root.join("b");
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        let saved = saved.unwrap();
        assert_eq!(saved.phrases, 1);
        assert_eq!(content_link(&root), 77 | HAS_PHRASES);
        assert_eq!(std::fs::read(&ext).unwrap(), before);
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);
        let again = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        assert!(again.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Phrases an older RofLoxBox wrote masked into the library are written
    /// again as they should be.
    #[test]
    fn masked_phrases_in_the_library_are_repaired() {
        let root = folder("masked-phrases");
        let ext = root.join("share/PIONEER/USBANLZ/a/ANLZ0000.EXT");
        let dat = AnlzFile::open(ext.with_extension("DAT")).unwrap();
        let marks = [rofloxbox_library::SectionMark { start: 0.0, kind: "Drop".into() }];
        let theirs = crate::sections::song_structure(&marks, dat.beat_grid().unwrap(), None);
        let theirs = SongStructure { masked_whole: false, ..theirs.unwrap() };
        let file = AnlzFile { sections: vec![Section::SongStructure(theirs.clone())] };
        std::fs::write(&ext, file.to_bytes()).unwrap();
        let c = collection(&root);
        let backups = root.join("b");
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        assert_eq!(saved.unwrap().phrases, 1);
        let now = AnlzFile::open(&ext).unwrap();
        assert_eq!(now.song_structure(), Some(&theirs.for_library()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A track added to the collection goes into rekordbox's library on the
    /// next save, and leaves the queue.
    #[test]
    fn adds_tracks_added_here() {
        let root = folder("add");
        let mut c = collection(&root);
        let file = root.join("New.mp3");
        let xml = rofloxbox_library::XmlTrack {
            location: file.to_string_lossy().into_owned(),
            ..rofloxbox_library::XmlTrack::from_track(&c.tracks[0])
        };
        let xml = rofloxbox_library::XmlTrack {
            file: rofloxbox_library::ScannedFile { path: file.clone(), ..xml.file.clone() },
            ..xml
        };
        c.add_tracks(vec![xml]);
        assert_eq!(c.added_to_rekordbox, std::slice::from_ref(&file));
        let backups = root.join("b");
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        let saved = saved.unwrap();
        assert_eq!(saved.added_files, std::slice::from_ref(&file));
        let db = plain(&root);
        let rows: i64 = db
            .query_row("SELECT COUNT(*) FROM djmdContent WHERE FileNameL = 'New.mp3'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rows, 1);
        drop(db);
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);
        assert!(c.added_to_rekordbox.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// RofLoxBox's analysed sections replace rekordbox's phrases when they
    /// are to be used for every track, and leave them alone otherwise.
    #[test]
    fn analysed_sections_replace_the_files_phrases_when_set_to() {
        for own in [false, true] {
            let root = folder(if own { "own-phrases" } else { "file-phrases" });
            let ext = root.join("share/PIONEER/USBANLZ/a/ANLZ0000.EXT");
            let theirs = SongStructure {
                mood: rofloxbox_formats::anlz::Mood::High,
                end_beat: 8,
                bank: 0,
                phrases: Vec::new(),
                unknown: 0,
                masked: false,
                masked_whole: false,
            };
            let path = Section::Path("/music/One.wav".into());
            let file = AnlzFile { sections: vec![path, Section::SongStructure(theirs)] };
            std::fs::write(&ext, file.to_bytes()).unwrap();
            let mut c = collection(&root);
            let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
            let mark = |start: f64, kind: &str| rofloxbox_library::SectionMark {
                start,
                kind: kind.into(),
            };
            let analysed = vec![mark(0.0, "Intro"), mark(1.48, "Drop")];
            c.update_track(one, |t| t.analysed_sections = analysed);
            let mut snapshot = snapshot(&c);
            snapshot.own_phrases = own;
            let backups = root.join("b");
            let saved = save(&root.join("master.db"), "secret", &snapshot, &backups, false, false);
            assert_eq!(saved.unwrap().phrases, usize::from(own));
            let phrases = AnlzFile::open(&ext).unwrap().song_structure().unwrap().phrases.len();
            assert_eq!(phrases, if own { 2 } else { 0 });
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// A track removed in RofLoxBox is removed from rekordbox with its cues
    /// and playlist entries; the other tracks stay as they were.
    #[test]
    fn removes_tracks_removed_here() {
        let root = folder("remove");
        let mut c = collection(&root);
        let one = c.tracks.iter().find(|t| t.path == Path::new("/music/One.wav")).unwrap().id;
        c.remove_tracks(&[one]);
        let backups = root.join("b");
        let saved = save(&root.join("master.db"), "secret", &snapshot(&c), &backups, false, false);
        let saved = saved.unwrap();
        assert_eq!(saved.removed, [PathBuf::from("/music/One.wav")]);
        let db = plain(&root);
        let count = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM djmdContent WHERE ID = 't1'"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM djmdCue WHERE ContentID = 't1'"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM djmdSongPlaylist WHERE ContentID = 't1'"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM djmdContent WHERE ID = 't2'"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM djmdSongPlaylist WHERE ContentID = 't2'"), 1);
        drop(db);
        // Read back: the collection is rekordbox's, without the track.
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);
        assert!(c.removed_from_rekordbox.is_empty());
        let reread = collection(&root);
        assert!(reread.tracks.iter().all(|t| t.path != Path::new("/music/One.wav")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_a_library_changed_since_read() {
        let root = folder("changed");
        let mut c = collection(&root);
        c.rekordbox_count = Some(499);
        let first = c.tracks[0].id;
        c.update_track(first, |t| t.rating = 1);
        let before = std::fs::read(root.join("master.db")).unwrap();
        let err =
            save(&root.join("master.db"), "secret", &snapshot(&c), &root.join("b"), false, false).unwrap_err();
        assert!(err.to_string().contains("changed its library"), "{err}");
        // Never read from rekordbox: there's nothing to save with.
        c.rekordbox_count = None;
        assert!(Snapshot::of(&c).is_none());
        assert_eq!(std::fs::read(root.join("master.db")).unwrap(), before);
        // Without the rekordbox folder, rekordbox's playlists stay.
        let mut c = collection(&root);
        c.delete(node(&c, "rekordbox"));
        let saved =
            save(&root.join("master.db"), "secret", &snapshot(&c), &root.join("b"), false, false).unwrap();
        assert!(saved.is_empty(), "{saved:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Saves into a copy of a real rekordbox library (`master.db`,
    /// `masterPlaylists6.xml`, `share/`) with a copy of RofLoxBox's collection
    /// beside it: unchanged first (nothing may change), then with a few
    /// edits. `ROFLOXBOX_RB_COPY=folder cargo test -p rofloxbox-app
    /// real_copy_save -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_copy_save() {
        let root = PathBuf::from(std::env::var("ROFLOXBOX_RB_COPY").unwrap());
        let path = root.join("master.db");
        let key = crate::rekordbox_db::fetch_key().unwrap();
        let backups = root.join("backups");
        let mut c = Collection::open(&root.join("collection.json")).unwrap();
        let opened = crate::rekordbox_db::open_any(&path, &key).unwrap();
        let (tracks, cues) = (
            opened.library.tracks.len(),
            opened.library.tracks.iter().map(|t| t.cues.len()).sum::<usize>(),
        );
        let rows =
            |path: &Path| opened.library.tracks.iter().filter(|t| t.file.path == path).count();
        let rows: HashMap<PathBuf, usize> =
            c.tracks.iter().map(|t| (t.path.clone(), rows(&t.path))).collect();
        c.import_rekordbox(opened.library);
        c.rekordbox_count = Some(opened.count);
        let saved = save(&path, &key, &snapshot(&c), &backups, false, false).unwrap();
        println!("unchanged: {saved:?}");
        // Only tags edited in RofLoxBox go over.
        let edited = c.tracks.iter().filter(|t| !t.edited.is_empty()).count();
        assert!(saved.tracks <= edited);
        assert_eq!((saved.cues, saved.grids, saved.added, saved.playlists), (0, 0, 0, 0));
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);

        // A hot cue, a renamed and reordered playlist, a new one.
        let playlists = c.rekordbox_playlists().unwrap();
        let list =
            playlists.iter().find(|n| n.kind == NodeKind::Playlist && n.tracks.len() > 2).unwrap();
        let (list, name, first) = (list.id, list.name.clone(), list.tracks[0]);
        let track = c.track(first).unwrap().clone();
        let free = (0..8).find(|s| !track.cues.iter().any(|q| q.kind == CueKind::Hot(*s))).unwrap();
        c.update_track(first, |t| {
            t.cues.push(Cue {
                kind: CueKind::Hot(free),
                start: 30.0,
                end: None,
                color: Some([230, 40, 40]),
                name: "RofLoxBox".into(),
                active: false,
                loop_beats: None,
            })
        });
        c.rename(list, &format!("{name} (RofLoxBox)"));
        c.move_in_playlist(list, &[0], 3);
        let top = c.nodes.iter().find(|n| n.name == "rekordbox" && n.parent.is_none()).unwrap().id;
        let made = c.create("RofLoxBox test", NodeKind::Playlist, Some(top));
        // A track rekordbox doesn't have, and a beat grid moved.
        let new = c
            .tracks
            .iter()
            .find(|t| {
                rows[&t.path] == 0
                    && t.path.is_file()
                    && t.path.extension().is_some_and(|e| e == "mp3" || e == "wav")
            })
            .map(|t| t.id);
        c.add_to_playlist(made, &[first]);
        c.add_to_playlist(made, &new.into_iter().collect::<Vec<_>>());
        let gridded = c
            .tracks
            .iter()
            .find(|t| rows[&t.path] == 1 && !t.tempo.is_empty() && t.analysis.is_some())
            .map(|t| t.id)
            .unwrap();
        c.update_track(gridded, |t| t.tempo[0].start += 0.01);
        // The new track's cues go along.
        let new_cues = usize::from(new.is_some_and(|n| !c.track(n).unwrap().cues.is_empty()));
        let saved = save(&path, &key, &snapshot(&c), &backups, false, false).unwrap();
        println!("edited: {saved:?}");
        assert_eq!(
            (saved.cues, saved.ids.len(), saved.tracks, saved.grids, saved.added),
            (1 + new_cues, 1, 0, 1, usize::from(new.is_some()))
        );
        c.saved_to_rekordbox(&saved.ids, saved.count, &saved.removed, &saved.added_files);
        let again = save(&path, &key, &snapshot(&c), &backups, false, false).unwrap();
        assert!(again.is_empty(), "{again:?}");

        let reread = crate::rekordbox_db::open_any(&path, &key).unwrap();
        assert_eq!(reread.library.tracks.len(), tracks + usize::from(new.is_some()));
        // A file rekordbox has twice gets the cue on both.
        assert_eq!(
            reread.library.tracks.iter().map(|t| t.cues.len()).sum::<usize>(),
            cues + rows[&track.path] + new.map_or(0, |n| c.track(n).unwrap().cues.len())
        );
        let mut back = Collection::default();
        back.import_rekordbox(reread.library);
        let cue = back
            .tracks
            .iter()
            .find(|t| t.path == track.path)
            .unwrap()
            .cues
            .iter()
            .find(|q| q.kind == CueKind::Hot(free))
            .cloned();
        println!("cue read back: {cue:?}");
        assert_eq!(cue.map(|q| (q.start, q.name)), Some((30.0, "RofLoxBox".into())));
        let renamed = back.nodes.iter().find(|n| n.name == format!("{name} (RofLoxBox)")).unwrap();
        let original = c.node(list).unwrap();
        let paths = |c: &Collection, ids: &[u32]| -> Vec<PathBuf> {
            ids.iter().map(|i| c.track(*i).unwrap().path.clone()).collect()
        };
        assert_eq!(paths(&back, &renamed.tracks), paths(&c, &original.tracks));
        assert!(
            back.nodes
                .iter()
                .any(|n| n.name == "RofLoxBox test"
                    && n.tracks.len() == 1 + usize::from(new.is_some()))
        );
        let moved = c.track(gridded).unwrap();
        let back_grid = &back.tracks.iter().find(|t| t.path == moved.path).unwrap().tempo;
        println!("grid {:?} -> {:?}", moved.tempo.first(), back_grid.first());
        assert!((back_grid[0].start - moved.tempo[0].start).abs() < 0.002);
        println!("{} tracks, {} playlists read back", back.tracks.len(), back.nodes.len());
    }

    #[test]
    fn edits_the_playlist_list_in_place() {
        let changes = [
            ListChange::Remove("p2".into()),
            ListChange::Add { id: "3092974715".into(), parent: "root".into(), attribute: 0 },
            ListChange::Update { id: "p1".into(), parent: "root".into() },
        ];
        let text = changed_playlist_list(LIST, &changes, 1234);
        assert!(text.contains("<NODE Id=\"B85B0C7B\" ParentId=\"0\" Attribute=\"0\" Timestamp=\"1234\" Lib_Type=\"0\" CheckType=\"0\"/>\r\n  </PLAYLISTS>"));
        assert!(text.contains("<NODE Id=\"p1\" ParentId=\"0\" Attribute=\"0\" Timestamp=\"1234\""));
        assert!(!text.contains("p2"));
        assert_eq!(text.matches("\r\n").count(), LIST.matches("\r\n").count());
    }

    #[test]
    fn hot_cue_colours_and_ids() {
        assert_eq!(nearest_hot_cue_color([40, 226, 20]), 22);
        assert_eq!(nearest_hot_cue_color([250, 30, 30]), 42);
        let id = uuid().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert_eq!(frames(22070), 3310);
        assert_eq!(frames(-1), 0);
    }
}
