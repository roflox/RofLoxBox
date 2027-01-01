//! The collection model and its storage.

use rofloxbox_lang::{fill, tr};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::rekordbox_xml::{XmlLibrary, XmlNode, XmlTrack};
use crate::side::{HistoryList, SIDE_FILE, SideStore, TrackExtras};
use crate::scan::ScannedFile;

/// The name of the folder a rekordbox import puts its playlists in.
pub const REKORDBOX_FOLDER: &str = "rekordbox";

/// What a rekordbox import did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ImportSummary {
    pub added: usize,
    pub updated: usize,
    pub playlists: usize,
    /// Tracks whose file was not found on this computer.
    pub missing: usize,
    /// Tracks and playlists removed because rekordbox's library doesn't
    /// have them ([`Collection::mirror_rekordbox`]).
    pub removed: usize,
    pub removed_playlists: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u32,
    pub path: PathBuf,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub comment: String,
    pub year: Option<u16>,
    pub track_number: Option<u32>,
    /// Seconds.
    pub duration: f64,
    pub bpm: Option<f64>,
    /// As written in the tags (`Am`, `8A`, …).
    pub key: Option<String>,
    pub sample_rate: Option<u32>,
    /// kbit/s.
    pub bitrate: Option<u32>,
    #[serde(default)]
    pub has_artwork: bool,
    /// 0–5 stars.
    #[serde(default)]
    pub rating: u8,
    /// rekordbox colour label 1–8.
    pub color: Option<u8>,
    #[serde(default)]
    pub play_count: u32,
    /// Unix seconds.
    pub added: u64,
    pub last_played: Option<u64>,
    /// File size and modification time when the tags were last read.
    pub file_size: u64,
    pub modified: u64,
    /// Hot cues, memory cues and loops.
    #[serde(default)]
    pub cues: Vec<Cue>,
    /// Beat grid: where the tempo starts or changes.
    #[serde(default)]
    pub tempo: Vec<TempoMarker>,
    /// Text fields changed in RofLoxBox; rescans and imports leave them alone.
    /// The audio file is never changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited: Vec<EditedField>,
    /// rekordbox's analysis of the track (`.DAT`, with `.EXT` and `.2EX`
    /// beside it), kept from a USB import: waveforms, grid and cues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<PathBuf>,
    /// Made from another track's stems (an acapella, an instrumental, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<Derived>,
    /// Track gain in dB, like rekordbox's: worked out from the loudness
    /// when the track is first loaded, then changed by hand on the deck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f32>,
    /// The file rekordbox's library still has for this track, after a
    /// converted file replaced it: the next save into rekordbox moves its
    /// entry (cues, grid, playlists and all) over to `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekordbox_path: Option<PathBuf>,
    /// Sections (phrases with their roles) set by hand; when there are any
    /// they win over the analysis.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SectionMark>,
    /// Sections RofLoxBox's analysis found, and the version of the analysis
    /// that found them (0: none yet).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub analysed_sections: Vec<SectionMark>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub analysed_version: u32,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde passes a reference")]
fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A section set by hand: where it starts (seconds; it runs to the next
/// one, the last to the end) and what it is ("Intro", "Build-up", "Drop",
/// "Break", "Outro", "Verse 1", "Chorus", "Bridge").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionMark {
    pub start: f64,
    pub kind: String,
}

impl XmlTrack {
    /// A collection track in the form libraries hand tracks over in.
    pub fn from_track(track: &Track) -> Self {
        let path = track.path.to_string_lossy().into_owned();
        XmlTrack {
            id: path.clone(),
            location: path,
            file: ScannedFile {
                path: track.path.clone(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                album: track.album.clone(),
                genre: track.genre.clone(),
                label: track.label.clone(),
                comment: track.comment.clone(),
                year: track.year,
                track_number: track.track_number,
                duration: track.duration,
                bpm: track.bpm,
                key: track.key.clone(),
                sample_rate: track.sample_rate,
                bitrate: track.bitrate,
                has_artwork: track.has_artwork,
                file_size: track.file_size,
                modified: track.modified,
            },
            rating: Some(track.rating),
            color: track.color,
            play_count: track.play_count,
            added: Some(track.added),
            tempo: track.tempo.clone(),
            cues: track.cues.clone(),
            analysis: track.analysis.clone(),
        }
    }

    /// The track as a collection track with `id` (not added anywhere).
    pub fn to_track(&self, id: u32) -> Track {
        let mut track = self.file.clone().into_track(id);
        track.rating = self.rating.unwrap_or(0);
        track.color = self.color;
        track.play_count = self.play_count;
        if let Some(added) = self.added {
            track.added = added;
        }
        track.tempo = self.tempo.clone();
        track.cues = self.cues.clone();
        track.analysis = self.analysis.clone();
        track
    }
}

/// Where a track made from stems came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Derived {
    /// The original track's id.
    pub original: u32,
    /// The stems it keeps.
    pub stems: Vec<String>,
    /// The separation model's name.
    pub model: String,
}

/// A track field that can be edited in RofLoxBox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditedField {
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Comment,
}

/// New text for a track's fields; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackEdit {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub label: Option<String>,
    pub comment: Option<String>,
}

/// A beat-grid anchor: from `start` on, beats follow at `bpm`, and the beat
/// at `start` is `beat` (1–4) of its bar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TempoMarker {
    /// Seconds.
    pub start: f64,
    pub bpm: f64,
    pub beat: u8,
}

impl Track {
    /// Every beat of the grid until `duration`: (seconds, position in bar 1–4).
    pub fn beats(&self, duration: f64) -> Vec<(f64, u16)> {
        let mut beats = Vec::new();
        for (i, marker) in self.tempo.iter().enumerate() {
            if marker.bpm <= 0.0 {
                continue;
            }
            let end = self.tempo.get(i + 1).map_or(duration, |next| next.start);
            let step = 60.0 / marker.bpm;
            let mut n = 0u32;
            loop {
                let time = marker.start + f64::from(n) * step;
                if time >= end - 1e-6 {
                    break;
                }
                let position = (u32::from(marker.beat.clamp(1, 4)) - 1 + n) % 4 + 1;
                beats.push((time, position as u16));
                n += 1;
            }
        }
        beats
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum CueKind {
    /// Hot cue A = 0 … H = 7.
    Hot(u8),
    Memory,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub kind: CueKind,
    /// Seconds.
    pub start: f64,
    /// Loop end in seconds, for loops.
    pub end: Option<f64>,
    /// RGB.
    pub color: Option<[u8; 3]>,
    #[serde(default)]
    pub name: String,
    /// A memory loop that is active: it loops by itself when playback gets
    /// there (one per track, like rekordbox's).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
    /// A loop made as a beat loop: its length in beats as numerator and
    /// denominator (32/1, 1/2), as rekordbox keeps it; `None` for a loop set
    /// by hand (or not known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_beats: Option<(u16, u16)>,
}

impl Cue {
    /// A beat loop's length in beats as numerator / denominator.
    pub fn beats_fraction(beats: f64) -> Option<(u16, u16)> {
        if beats.is_nan() || beats <= 0.0 {
            return None;
        }
        if beats >= 1.0 {
            let n = beats.round();
            ((beats - n).abs() < 1e-6 && n <= f64::from(u16::MAX)).then_some((n as u16, 1))
        } else {
            let d = (1.0 / beats).round();
            ((1.0 / beats - d).abs() < 1e-6 && d <= f64::from(u16::MAX)).then_some((1, d as u16))
        }
    }
}

/// Memory cues and loops per track as rekordbox keeps them (10, as its
/// manual and CDJs' give).
pub const REKORDBOX_MEMORY_POINTS: usize = 10;

/// `cues` as rekordbox and players get them, and the memory points beyond
/// what those keep, which stay in RofLoxBox: the active loop and the first
/// ones in the track go.
fn split_cues(cues: &[Cue]) -> (Vec<Cue>, Vec<Cue>) {
    let mut memory: Vec<usize> =
        (0..cues.len()).filter(|&i| cues[i].kind == CueKind::Memory).collect();
    memory.sort_by(|&a, &b| {
        let (a, b) = (&cues[a], &cues[b]);
        b.active.cmp(&a.active).then(a.start.total_cmp(&b.start))
    });
    let beyond = memory.split_off(memory.len().min(REKORDBOX_MEMORY_POINTS));
    let (mut kept, mut more) = (Vec::new(), Vec::new());
    for (i, cue) in cues.iter().enumerate() {
        if beyond.contains(&i) { more.push(cue.clone()) } else { kept.push(cue.clone()) }
    }
    (kept, more)
}

/// `cues` with no more memory cues and loops than rekordbox keeps.
pub fn rekordbox_cues(cues: &[Cue]) -> Vec<Cue> {
    split_cues(cues).0
}

/// The memory cues and loops beyond those.
pub(crate) fn cues_beyond_rekordbox(cues: &[Cue]) -> Vec<Cue> {
    split_cues(cues).1
}

/// Adds those of `more` that aren't there.
pub(crate) fn add_memory(cues: &mut Vec<Cue>, more: &[Cue]) {
    for cue in more {
        let same = |c: &Cue| {
            c.kind == cue.kind
                && c.end.is_some() == cue.end.is_some()
                && (c.start - cue.start).abs() < 0.002
        };
        if !cues.iter().any(same) {
            cues.push(cue.clone());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NodeKind {
    Folder,
    Playlist,
}

/// A playlist or a folder of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub name: String,
    pub kind: NodeKind,
    /// `None` at the top level.
    pub parent: Option<u32>,
    /// Playlist entries in order; a track may appear more than once.
    #[serde(default)]
    pub tracks: Vec<u32>,
    /// rekordbox's id of this playlist or folder, when it came from
    /// rekordbox's library (or was saved into it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekordbox: Option<String>,
}

impl Node {
    /// The play history's folder.
    fn is_history(&self) -> bool {
        self.parent.is_none() && self.kind == NodeKind::Folder && self.name == HISTORY
    }
}

/// Where playlists and folders are moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Into a folder (at its end), or the top level.
    Into(Option<u32>),
    /// Next to a playlist or folder, in the same folder.
    Before(u32),
    After(u32),
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Collection {
    pub tracks: Vec<Track>,
    /// Playlists and folders; siblings keep the order of this list.
    pub nodes: Vec<Node>,
    /// Folders that were added; rescanned to pick up new files (kept in
    /// the side store).
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// rekordbox's count of changes to its library when the `rekordbox`
    /// folder was last read from it (or saved into it); `None` after an
    /// import from elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekordbox_count: Option<i64>,
    /// Changes rekordbox's library doesn't have yet (saving them waits for
    /// rekordbox to close, maybe until the next start).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rekordbox_unsaved: bool,
    /// Files of tracks removed here since rekordbox's library was last read
    /// or saved into: the next save removes them from it too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_from_rekordbox: Vec<PathBuf>,
    /// Files of tracks added here since rekordbox's library was last read
    /// or saved into: the next save adds them to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_to_rekordbox: Vec<PathBuf>,
    /// What rekordbox's library had of each track (by file) and of its
    /// playlists when last read or saved into, as fingerprints: what changed
    /// here since then is kept when rekordbox changed its library meanwhile
    /// ([`Collection::merge_rekordbox`]).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub rekordbox_prints: HashMap<PathBuf, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekordbox_playlists_print: Option<u64>,
    next_track: u32,
    next_node: u32,
    #[serde(default)]
    version: u32,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    dirty: bool,
    /// The side store as last read or written.
    #[serde(skip)]
    side: SideStore,
    /// rekordbox's library is being read in: its tracks are rekordbox's
    /// already, not ones to add to it.
    #[serde(skip)]
    reading_rekordbox: bool,
    /// Tracks new to the collection (not read in from rekordbox's library)
    /// since this was last taken: the app analyses them.
    #[serde(skip)]
    pub newly_added: Vec<u32>,
}

/// The collection file from before the library cache and the side store.
const LEGACY_FILE: &str = "collection.json";

/// The library cache as written: rekordbox's library as RofLoxBox has it,
/// without RofLoxBox's own data (tracks cleared of it, no play history).
#[derive(Serialize)]
struct CacheView<'a> {
    tracks: Vec<Track>,
    nodes: Vec<&'a Node>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rekordbox_count: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    rekordbox_unsaved: bool,
    #[serde(skip_serializing_if = "<[PathBuf]>::is_empty")]
    removed_from_rekordbox: &'a [PathBuf],
    #[serde(skip_serializing_if = "<[PathBuf]>::is_empty")]
    added_to_rekordbox: &'a [PathBuf],
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    rekordbox_prints: &'a HashMap<PathBuf, u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rekordbox_playlists_print: Option<u64>,
    next_track: u32,
    next_node: u32,
    version: u32,
}

/// The library cache's version: before 1, memory cues could have the colour
/// next to theirs.
const CACHE_VERSION: u32 = 1;

/// What saving into rekordbox writes of a track, as a fingerprint.
fn rekordbox_print(t: &Track) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    (&t.path, &t.title, &t.artist, &t.album, &t.genre, &t.label, &t.comment).hash(&mut h);
    (t.rating, t.color, &t.key, t.year, t.track_number).hash(&mut h);
    serde_json::to_vec(&(&t.cues, &t.tempo)).unwrap_or_default().hash(&mut h);
    h.finish()
}

/// Playlists and folders (with what they hold), as a fingerprint.
fn nodes_print(nodes: &[Node]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    serde_json::to_vec(nodes).unwrap_or_default().hash(&mut h);
    h.finish()
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path).with_context(|| fill(tr("saving {}"), &[&path.display()]))
}

/// Cues, grid, BPM and key: a made track has the original's timing, as the
/// files start on the same sample.
fn copy_timing(source: &Track, track: &mut Track) {
    track.cues = source.cues.clone();
    track.tempo = source.tempo.clone();
    track.bpm = source.bpm;
    track.key = source.key.clone();
}

/// The top-level folder holding the history playlists.
pub const HISTORY: &str = "HISTORY";

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Collection {
    /// Opens the library cache stored at `path` (an empty one if there is
    /// no file yet) with RofLoxBox's own data from the side store beside it
    /// ([`SIDE_FILE`]).
    ///
    /// Without a cache but with an older collection file beside it (which
    /// held both), that is read and split into the two files, and renamed
    /// so it isn't read again.
    pub fn open(path: &Path) -> Result<Self> {
        let legacy = path.with_file_name(LEGACY_FILE);
        let splitting = !path.exists() && legacy.is_file() && legacy != path;
        let source = if splitting { legacy.as_path() } else { path };
        let mut collection: Collection = match std::fs::read(source) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| fill(tr("reading {}"), &[&source.display()]))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Collection::default(),
            Err(e) => return Err(e).with_context(|| fill(tr("opening {}"), &[&source.display()])),
        };
        collection.path = path.to_path_buf();
        collection.next_track = collection
            .next_track
            .max(collection.tracks.iter().map(|t| t.id + 1).max().unwrap_or(1));
        collection.next_node =
            collection.next_node.max(collection.nodes.iter().map(|n| n.id + 1).max().unwrap_or(1));
        let side_path = collection.side_path();
        match std::fs::read(&side_path) {
            Ok(bytes) => {
                let side: SideStore = serde_json::from_slice(&bytes)
                    .with_context(|| fill(tr("reading {}"), &[&side_path.display()]))?;
                collection.apply_side(side);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| fill(tr("opening {}"), &[&side_path.display()])),
        }
        collection.keep_fixed_folders_on_top();
        if collection.version < 1 {
            collection.forget_memory_colors();
        }
        if splitting {
            collection.dirty = true;
            collection.save()?;
            std::fs::rename(&legacy, legacy.with_extension("json.before-split"))?;
        }
        Ok(collection)
    }

    /// Memory cues of rekordbox's library lose their colours here, and it is
    /// read again for them. A save before that is refused, as the library
    /// counts as changed; one without colours leaves the library's.
    fn forget_memory_colors(&mut self) {
        if self.rekordbox_count.is_none() {
            return;
        }
        for track in &mut self.tracks {
            let memory = |c: &&mut Cue| c.kind == CueKind::Memory && c.color.is_some();
            if !track.cues.iter_mut().any(|c| memory(&c)) {
                continue;
            }
            // Still unchanged here, if it was.
            let unchanged = self.rekordbox_prints.get(&track.path) == Some(&rekordbox_print(track));
            track.cues.iter_mut().filter(memory).for_each(|c| c.color = None);
            if unchanged {
                self.rekordbox_prints.insert(track.path.clone(), rekordbox_print(track));
            }
        }
        self.rekordbox_count = Some(-1);
        self.dirty = true;
    }

    fn side_path(&self) -> PathBuf {
        self.path.with_file_name(SIDE_FILE)
    }

    /// Writes the library cache and the side store if anything changed
    /// since they were opened or saved: the cache without RofLoxBox's own
    /// data, which goes into the side store.
    pub fn save(&mut self) -> Result<()> {
        if !self.dirty || self.path.as_os_str().is_empty() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let side = self.side_snapshot();
        write_atomically(&self.side_path(), &serde_json::to_vec(&side)?)?;
        let history = self.history_nodes();
        let cache = CacheView {
            tracks: self
                .tracks
                .iter()
                .map(|t| {
                    let mut t = t.clone();
                    t.clear_extras();
                    t
                })
                .collect(),
            nodes: self.nodes.iter().filter(|n| !history.contains(&n.id)).collect(),
            rekordbox_count: self.rekordbox_count,
            rekordbox_unsaved: self.rekordbox_unsaved,
            removed_from_rekordbox: &self.removed_from_rekordbox,
            added_to_rekordbox: &self.added_to_rekordbox,
            rekordbox_prints: &self.rekordbox_prints,
            rekordbox_playlists_print: self.rekordbox_playlists_print,
            next_track: self.next_track,
            next_node: self.next_node,
            version: CACHE_VERSION,
        };
        write_atomically(&self.path, &serde_json::to_vec(&cache)?)?;
        self.side = side;
        self.dirty = false;
        Ok(())
    }

    /// The history folder and everything in it.
    fn history_nodes(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .nodes
            .iter()
            .filter(|n| n.is_history())
            .map(|n| n.id)
            .collect();
        let mut i = 0;
        while i < out.len() {
            let parent = out[i];
            out.extend(self.nodes.iter().filter(|n| n.parent == Some(parent)).map(|n| n.id));
            i += 1;
        }
        out
    }

    /// Puts the folders RofLoxBox keeps at the top back there: rekordbox's
    /// folder, if it was moved into another one.
    fn keep_fixed_folders_on_top(&mut self) {
        for node in &mut self.nodes {
            let misplaced = node.parent.is_some() && node.name == REKORDBOX_FOLDER;
            if misplaced && node.kind == NodeKind::Folder {
                node.parent = None;
                self.dirty = true;
            }
        }
    }

    /// Puts the side store's data onto the tracks and rebuilds the play
    /// history from it; it is kept for files not (yet) in the collection.
    fn apply_side(&mut self, side: SideStore) {
        let ids: HashMap<PathBuf, u32> =
            self.tracks.iter().map(|t| (t.path.clone(), t.id)).collect();
        for track in &mut self.tracks {
            if let Some(extras) = side.tracks.get(&track.path) {
                extras.apply(track, |p| ids.get(p).copied());
            }
        }
        for id in self.history_nodes() {
            self.nodes.retain(|n| n.id != id);
        }
        // (A folder moved into the history once left an empty list behind.)
        let lists =
            side.history.iter().filter(|l| l.name != REKORDBOX_FOLDER || !l.tracks.is_empty());
        for list in lists {
            let playlist = self.history_playlist(&list.name);
            let tracks: Vec<u32> = list.tracks.iter().filter_map(|p| ids.get(p).copied()).collect();
            if let Some(node) = self.node_mut(playlist) {
                node.tracks = tracks;
            }
        }
        self.folders = side.folders.clone();
        self.side = side;
    }

    /// RofLoxBox's own data as it is now: the tracks' and the history's,
    /// with what the side store has for files not in the collection.
    fn side_snapshot(&self) -> SideStore {
        let files: HashMap<u32, PathBuf> =
            self.tracks.iter().map(|t| (t.id, t.path.clone())).collect();
        let present: std::collections::HashSet<&PathBuf> = files.values().collect();
        let mut tracks: std::collections::BTreeMap<PathBuf, TrackExtras> = self
            .side
            .tracks
            .iter()
            .filter(|(p, _)| !present.contains(p))
            .map(|(p, x)| (p.clone(), x.clone()))
            .collect();
        for track in &self.tracks {
            let extras = TrackExtras::of(track, |id| files.get(&id).cloned());
            if !extras.is_empty() {
                tracks.insert(track.path.clone(), extras);
            }
        }
        let history_folder = self
            .nodes
            .iter()
            .find(|n| n.is_history())
            .map(|n| n.id);
        let history = self
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Playlist)
            .filter(|n| history_folder.is_some() && n.parent == history_folder)
            .map(|n| {
                let mut files: Vec<PathBuf> =
                    n.tracks.iter().filter_map(|id| files.get(id).cloned()).collect();
                // Files not in the collection (yet) stay in the list.
                let unresolved = self
                    .side
                    .history
                    .iter()
                    .filter(|l| l.name == n.name)
                    .flat_map(|l| l.tracks.iter())
                    .filter(|p| !present.contains(p));
                files.extend(unresolved.cloned());
                HistoryList { name: n.name.clone(), tracks: files }
            })
            .collect();
        SideStore { tracks, history, folders: self.folders.clone() }
    }

    /// After tracks came in: gives the ones the side store has data for
    /// (but they have none yet) that data, and puts them back where they
    /// were in the play history.
    fn resolve_side(&mut self) {
        let ids: HashMap<PathBuf, u32> =
            self.tracks.iter().map(|t| (t.path.clone(), t.id)).collect();
        let side = std::mem::take(&mut self.side);
        for track in &mut self.tracks {
            let none = |track: &Track| {
                TrackExtras { more_memory: Vec::new(), ..TrackExtras::of(track, |_| None) }.is_empty()
            };
            if let Some(extras) = side.tracks.get(&track.path)
                && none(track)
            {
                extras.apply(track, |p| ids.get(p).copied());
                self.dirty = true;
            }
        }
        for list in &side.history {
            let wanted: Vec<u32> = list.tracks.iter().filter_map(|p| ids.get(p).copied()).collect();
            let playlist = self.history_playlist(&list.name);
            let Some(node) = self.node_mut(playlist) else { continue };
            // The list's order, then what was added since.
            let mut tracks = wanted.clone();
            tracks.extend(node.tracks.iter().filter(|id| !wanted.contains(id)));
            if node.tracks != tracks {
                node.tracks = tracks;
                self.dirty = true;
            }
        }
        self.side = side;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn track(&self, id: u32) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    /// Changes a track; marks the collection for saving.
    pub fn update_track(&mut self, id: u32, change: impl FnOnce(&mut Track)) {
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) {
            change(track);
            self.dirty = true;
        }
    }

    /// Changes a track's text fields in the collection only (not in the
    /// file) and remembers them as edited.
    pub fn edit_track(&mut self, id: u32, edit: TrackEdit) {
        let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) else { return };
        let fields = [
            (EditedField::Title, edit.title, &mut track.title),
            (EditedField::Artist, edit.artist, &mut track.artist),
            (EditedField::Album, edit.album, &mut track.album),
            (EditedField::Genre, edit.genre, &mut track.genre),
            (EditedField::Label, edit.label, &mut track.label),
            (EditedField::Comment, edit.comment, &mut track.comment),
        ];
        for (field, new, value) in fields {
            if let Some(new) = new.filter(|n| n != value) {
                *value = new;
                if !track.edited.contains(&field) {
                    track.edited.push(field);
                }
            }
        }
        self.dirty = true;
    }

    /// Forgets the edits of a track; the next scan of its file brings the
    /// file's tags back.
    pub fn revert_edits(&mut self, id: u32) {
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) {
            track.edited.clear();
            track.modified = 0;
            self.dirty = true;
        }
    }

    /// (size, modified) of every known file, so a scan can skip unchanged ones.
    pub fn known_files(&self) -> HashMap<PathBuf, (u64, u64)> {
        self.tracks.iter().map(|t| (t.path.clone(), (t.file_size, t.modified))).collect()
    }

    /// Adds a folder to rescan later.
    pub fn add_folder(&mut self, folder: &Path) {
        if !self.folders.iter().any(|f| f == folder) {
            self.folders.push(folder.to_path_buf());
            self.dirty = true;
        }
    }

    /// Merges scanned files: new files become tracks, known ones get their
    /// tags refreshed (keeping rating, cues and play counts). Returns
    /// (added, updated).
    pub fn merge(&mut self, files: Vec<ScannedFile>) -> (usize, usize) {
        let by_path: HashMap<PathBuf, usize> =
            self.tracks.iter().enumerate().map(|(i, t)| (t.path.clone(), i)).collect();
        let (mut added, mut updated) = (0, 0);
        for file in files {
            match by_path.get(&file.path) {
                Some(&i) => {
                    file.apply_to(&mut self.tracks[i]);
                    updated += 1;
                }
                None => {
                    let id = self.next_track;
                    self.next_track += 1;
                    self.note_added(&file.path, id);
                    self.tracks.push(file.into_track(id));
                    added += 1;
                }
            }
        }
        if added + updated > 0 {
            self.dirty = true;
        }
        (added, updated)
    }

    /// Adds the file made from `original`'s stems as a track that carries
    /// the original's cues, grid, key and tags, titled with `suffix`, right
    /// after the original in each of its playlists. A track already at the
    /// file's path is updated instead. Returns the track's id.
    pub fn add_derived(
        &mut self,
        original: u32,
        file: ScannedFile,
        suffix: &str,
        derived: Derived,
    ) -> Option<u32> {
        let source = self.track(original)?.clone();
        let existing = self.tracks.iter().position(|t| t.path == file.path);
        let id = match existing {
            Some(i) => self.tracks[i].id,
            None => {
                let id = self.next_track;
                self.next_track += 1;
                id
            }
        };
        let mut track = file.into_track(id);
        track.title = format!("{} ({suffix})", source.title);
        track.artist = source.artist.clone();
        track.album = source.album.clone();
        track.genre = source.genre.clone();
        track.label = source.label.clone();
        track.year = source.year;
        track.rating = source.rating;
        track.color = source.color;
        track.comment = if source.comment.is_empty() {
            format!("{suffix} of {}, {}", source.title, derived.model)
        } else {
            source.comment.clone()
        };
        track.derived = Some(derived);
        copy_timing(&source, &mut track);
        match existing {
            Some(i) => {
                // Keep what the made track gathered itself.
                let old = &self.tracks[i];
                (track.added, track.play_count, track.last_played) =
                    (old.added, old.play_count, old.last_played);
                self.tracks[i] = track;
            }
            None => {
                self.note_added(&track.path, id);
                self.tracks.push(track);
                for node in &mut self.nodes {
                    if let Some(at) = node.tracks.iter().position(|&t| t == original) {
                        node.tracks.insert(at + 1, id);
                    }
                }
            }
        }
        self.dirty = true;
        Some(id)
    }

    /// Copies the cues, grid and key of a made track's original to it again.
    /// Returns whether there was an original to copy from.
    pub fn update_from_original(&mut self, id: u32) -> bool {
        let Some(original) = self.track(id).and_then(|t| t.derived.as_ref()).map(|d| d.original)
        else {
            return false;
        };
        let Some(source) = self.track(original).cloned() else { return false };
        self.update_track(id, |t| copy_timing(&source, t));
        true
    }

    /// Tracks whose file is gone.
    pub fn missing(&self) -> Vec<u32> {
        self.tracks.iter().filter(|t| !t.path.is_file()).map(|t| t.id).collect()
    }

    /// Removes tracks from the collection and from every playlist; with
    /// the collection read from rekordbox, from rekordbox's library too on
    /// the next save.
    pub fn remove_tracks(&mut self, ids: &[u32]) {
        if self.rekordbox_count.is_some() {
            for track in self.tracks.iter().filter(|t| ids.contains(&t.id)) {
                // Never put into rekordbox: nothing to remove there.
                if let Some(i) = self.added_to_rekordbox.iter().position(|p| p == &track.path) {
                    self.added_to_rekordbox.remove(i);
                    continue;
                }
                let old = track.rekordbox_path.iter().cloned();
                self.removed_from_rekordbox.extend(std::iter::once(track.path.clone()).chain(old));
            }
        }
        self.forget_tracks(ids);
    }

    /// Notes a track new to the collection for adding to rekordbox's
    /// library (when the collection is read from it, and the track isn't
    /// one of its own being read in).
    fn note_added(&mut self, path: &Path, id: u32) {
        if !self.reading_rekordbox {
            self.newly_added.push(id);
        }
        if self.rekordbox_count.is_some()
            && !self.reading_rekordbox
            && !self.added_to_rekordbox.iter().any(|p| p == path)
        {
            self.added_to_rekordbox.push(path.to_path_buf());
        }
    }

    /// Removes tracks from the collection and every playlist, here only.
    fn forget_tracks(&mut self, ids: &[u32]) {
        // Their own data goes too (the side store keeps it only for files
        // not read yet).
        for track in self.tracks.iter().filter(|t| ids.contains(&t.id)) {
            self.side.tracks.remove(&track.path);
            for list in &mut self.side.history {
                list.tracks.retain(|p| p != &track.path);
            }
        }
        self.tracks.retain(|t| !ids.contains(&t.id));
        for node in &mut self.nodes {
            node.tracks.retain(|t| !ids.contains(t));
        }
        self.dirty = true;
    }

    /// Imports a rekordbox XML export. Tracks are matched by file path:
    /// known ones get rekordbox's tags, grid, cues, rating and colour; new
    /// ones are added. rekordbox's playlists replace the ones of the last
    /// import, in a top-level folder called `rekordbox`.
    pub fn import_rekordbox(&mut self, library: XmlLibrary) -> ImportSummary {
        self.rekordbox_count = None;
        self.import_into(library, REKORDBOX_FOLDER, true)
    }

    /// Tracks whose file was replaced or relocated here, which rekordbox's
    /// library still has at the old place until the next save: `library` gets
    /// the new place, so they aren't read in as second tracks. Returns them as
    /// they are here, which counts until that save (a converted file's cues
    /// may be shifted).
    fn follow_moved(&self, library: &mut XmlLibrary) -> Vec<Track> {
        let there: std::collections::HashSet<PathBuf> =
            library.tracks.iter().map(|t| t.file.path.clone()).collect();
        let moved: HashMap<&PathBuf, &Track> = self
            .tracks
            .iter()
            .filter(|t| !there.contains(&t.path))
            .filter_map(|t| Some((t.rekordbox_path.as_ref()?, t)))
            .collect();
        let mut ours = Vec::new();
        for track in &mut library.tracks {
            if let Some(&here) = moved.get(&track.file.path) {
                track.file.path = here.path.clone();
                ours.push(here.clone());
            }
        }
        ours
    }

    /// Points a track at its file's new place (of this size and time);
    /// everything else about it stays. rekordbox's entry follows on the next
    /// save into its library.
    pub fn relocate_track(&mut self, id: u32, path: PathBuf, (size, modified): (u64, u64)) {
        let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) else { return };
        if let Some(waiting) = self.added_to_rekordbox.iter_mut().find(|p| **p == track.path) {
            // Not in rekordbox's library yet: it goes in at the new place.
            *waiting = path.clone();
        } else {
            // Moved twice before a save: still the first place.
            let known = track.rekordbox_path.take().unwrap_or_else(|| track.path.clone());
            track.rekordbox_path = Some(known).filter(|known| *known != path);
        }
        track.path = path;
        (track.file_size, track.modified) = (size, modified);
        self.dirty = true;
    }

    /// Makes the collection rekordbox's library, exactly: reads it like
    /// [`Collection::import_rekordbox`], then removes every track rekordbox
    /// doesn't have (by file; the files stay) and every playlist outside the
    /// `rekordbox` folder and the play history. What RofLoxBox keeps on the
    /// tracks that stay (sections, gain, edits) stays. A library without any
    /// tracks changes nothing: that is one read wrong, not one emptied.
    pub fn mirror_rekordbox(&mut self, mut library: XmlLibrary) -> ImportSummary {
        if library.tracks.is_empty() {
            return ImportSummary::default();
        }
        let moved = self.follow_moved(&mut library);
        // RofLoxBox's own data as it is now (history lists deleted or
        // changed since the last save included), to give back afterwards.
        self.keep_fixed_folders_on_top();
        self.side = self.side_snapshot();
        let keep: std::collections::HashSet<PathBuf> =
            library.tracks.iter().map(|t| t.file.path.clone()).collect();
        self.reading_rekordbox = true;
        let mut summary = self.import_rekordbox(library);
        self.reading_rekordbox = false;
        for ours in moved {
            if let Some(track) = self.tracks.iter_mut().find(|t| t.id == ours.id) {
                *track = ours;
            }
        }
        // Read again: rekordbox's library is what counts now (tracks added
        // here and not saved into it go with the rest it doesn't have).
        self.removed_from_rekordbox.clear();
        self.added_to_rekordbox.clear();
        let kept = |t: &Track| {
            keep.contains(&t.path) || t.rekordbox_path.as_ref().is_some_and(|p| keep.contains(p))
        };
        let gone: Vec<u32> = self.tracks.iter().filter(|t| !kept(t)).map(|t| t.id).collect();
        summary.removed = gone.len();
        self.forget_tracks(&gone);
        let other: Vec<u32> = self
            .nodes
            .iter()
            .filter(|n| n.parent.is_none() && n.name != REKORDBOX_FOLDER && n.name != HISTORY)
            .map(|n| n.id)
            .collect();
        summary.removed_playlists = other.len();
        for id in other {
            self.delete(id);
        }
        self.resolve_side();
        self.note_rekordbox_state();
        summary
    }

    /// Reads rekordbox's library like [`Collection::mirror_rekordbox`] when
    /// it changed while RofLoxBox had changes not saved into it yet: both
    /// sides' changes are kept. Tracks changed here since the last read or
    /// save keep RofLoxBox's version (also of what rekordbox changed in them),
    /// the others take rekordbox's; tracks added or removed here stay added
    /// or removed; the playlists, if changed here, are RofLoxBox's.
    pub fn merge_rekordbox(&mut self, library: XmlLibrary) -> ImportSummary {
        if library.tracks.is_empty() {
            return ImportSummary::default();
        }
        let changed: Vec<Track> = self
            .tracks
            .iter()
            .filter(|t| self.rekordbox_prints.get(&t.path) != Some(&rekordbox_print(t)))
            .cloned()
            .collect();
        let playlists = self.rekordbox_subtree();
        let playlists_changed = self.rekordbox_playlists_print != Some(nodes_print(&playlists));
        let added = self.added_to_rekordbox.clone();
        let removed = self.removed_from_rekordbox.clone();
        let summary = self.mirror_rekordbox(library);
        for ours in changed {
            match self.tracks.iter_mut().find(|t| t.path == ours.path) {
                Some(track) => *track = Track { id: track.id, ..ours },
                // Added here and not in rekordbox's library yet: back.
                None if added.contains(&ours.path) => self.tracks.push(ours),
                // Removed in rekordbox meanwhile.
                None => {}
            }
        }
        let gone: Vec<u32> =
            self.tracks.iter().filter(|t| removed.contains(&t.path)).map(|t| t.id).collect();
        self.forget_tracks(&gone);
        self.added_to_rekordbox =
            added.into_iter().filter(|p| self.tracks.iter().any(|t| &t.path == p)).collect();
        self.removed_from_rekordbox = removed;
        if playlists_changed && !playlists.is_empty() {
            for id in self.rekordbox_subtree().iter().map(|n| n.id) {
                self.nodes.retain(|n| n.id != id);
            }
            let present: std::collections::HashSet<u32> =
                self.tracks.iter().map(|t| t.id).collect();
            for mut node in playlists {
                node.tracks.retain(|id| present.contains(id));
                self.nodes.push(node);
            }
        }
        self.dirty = true;
        summary
    }

    /// The `rekordbox` folder (at the top) with everything in it.
    fn rekordbox_subtree(&self) -> Vec<Node> {
        let Some(root) = self.nodes.iter().find(|n| {
            n.parent.is_none() && n.kind == NodeKind::Folder && n.name == REKORDBOX_FOLDER
        }) else {
            return Vec::new();
        };
        let mut ids = vec![root.id];
        let mut i = 0;
        while i < ids.len() {
            let parent = ids[i];
            ids.extend(self.nodes.iter().filter(|n| n.parent == Some(parent)).map(|n| n.id));
            i += 1;
        }
        self.nodes.iter().filter(|n| ids.contains(&n.id)).cloned().collect()
    }

    /// Notes what rekordbox's library has now (just read or saved into):
    /// every track's and the playlists' fingerprints.
    pub fn note_rekordbox_state(&mut self) {
        self.rekordbox_prints =
            self.tracks.iter().map(|t| (t.path.clone(), rekordbox_print(t))).collect();
        self.rekordbox_playlists_print = Some(nodes_print(&self.rekordbox_subtree()));
        self.dirty = true;
    }

    /// Moves the playlists and folders outside the `rekordbox` folder (but
    /// not the play history) into it, made when missing: they then go into
    /// rekordbox's library with it.
    pub fn adopt_into_rekordbox_folder(&mut self) {
        let outside: Vec<u32> = self
            .nodes
            .iter()
            .filter(|n| n.parent.is_none() && n.name != REKORDBOX_FOLDER && n.name != HISTORY)
            .map(|n| n.id)
            .collect();
        let folder = match self.nodes.iter().find(|n| {
            n.parent.is_none() && n.kind == NodeKind::Folder && n.name == REKORDBOX_FOLDER
        }) {
            Some(folder) => folder.id,
            None => self.create(REKORDBOX_FOLDER, NodeKind::Folder, None),
        };
        if !outside.is_empty() {
            self.move_nodes(&outside, Place::Into(Some(folder)));
        }
    }

    /// The `rekordbox` folder's playlists and folders, the ones at its top
    /// without a parent; `None` when there is no such folder.
    pub fn rekordbox_playlists(&self) -> Option<Vec<Node>> {
        let root = self
            .nodes
            .iter()
            .find(|n| {
                n.parent.is_none() && n.kind == NodeKind::Folder && n.name == REKORDBOX_FOLDER
            })?
            .id;
        let mut inside = vec![root];
        let mut out = Vec::new();
        let mut i = 0;
        while i < inside.len() {
            let parent = inside[i];
            for node in self.nodes.iter().filter(|n| n.parent == Some(parent)) {
                let mut node = node.clone();
                if node.parent == Some(root) {
                    node.parent = None;
                }
                inside.push(node.id);
                out.push(node);
            }
            i += 1;
        }
        // Siblings in the collection's order.
        out.sort_by_key(|n| self.nodes.iter().position(|m| m.id == n.id));
        Some(out)
    }

    /// Notes whether rekordbox's library lacks changes made here.
    pub fn set_rekordbox_unsaved(&mut self, unsaved: bool) {
        if self.rekordbox_unsaved != unsaved {
            self.rekordbox_unsaved = unsaved;
            self.dirty = true;
        }
    }

    /// After saving into rekordbox: the ids it gave new playlists, and its
    /// change count now.
    /// rekordbox's library now has these tracks at their files (after a
    /// converted file replaced the original).
    pub fn moved_in_rekordbox(&mut self, tracks: &[u32]) {
        for track in self.tracks.iter_mut().filter(|t| tracks.contains(&t.id)) {
            track.rekordbox_path = None;
            self.dirty = true;
        }
    }

    /// `removed` and `added`: the files whose tracks the save removed from
    /// rekordbox, and added to it.
    pub fn saved_to_rekordbox(
        &mut self,
        ids: &[(u32, String)],
        count: i64,
        removed: &[PathBuf],
        added: &[PathBuf],
    ) {
        for (node, id) in ids {
            self.set_rekordbox_id(*node, Some(id.clone()));
        }
        self.removed_from_rekordbox.retain(|p| !removed.contains(p));
        self.added_to_rekordbox.retain(|p| !added.contains(p));
        self.note_rekordbox_state();
        self.rekordbox_count = Some(count);
        self.dirty = true;
    }

    /// Adds tracks handed over by another library (or an import): a file
    /// already in the collection is updated (its cues and grid replaced
    /// when the newcomer has some), others are added. Returns their ids,
    /// in order.
    pub fn add_tracks(&mut self, tracks: Vec<XmlTrack>) -> (Vec<u32>, ImportSummary) {
        let mut summary = ImportSummary::default();
        let mut by_path: HashMap<PathBuf, u32> =
            self.tracks.iter().map(|t| (t.path.clone(), t.id)).collect();
        let mut ids = Vec::with_capacity(tracks.len());
        for xml in tracks {
            if !xml.file.path.is_file() {
                summary.missing += 1;
            }
            let id = match by_path.get(&xml.file.path) {
                Some(&id) => {
                    summary.updated += 1;
                    id
                }
                None => {
                    let id = self.next_track;
                    self.next_track += 1;
                    self.note_added(&xml.file.path, id);
                    self.tracks.push(xml.file.clone().into_track(id));
                    by_path.insert(xml.file.path.clone(), id);
                    summary.added += 1;
                    id
                }
            };
            if let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) {
                let (size, modified) = (track.file_size, track.modified);
                xml.file.apply_to(track);
                // Keep the stamp of the file as last read, so rescans still
                // notice changes; rekordbox does not export one.
                if modified != 0 {
                    (track.file_size, track.modified) = (size, modified);
                }
                if let Some(rating) = xml.rating {
                    track.rating = rating;
                }
                track.color = xml.color.or(track.color);
                track.play_count = track.play_count.max(xml.play_count);
                if let Some(added) = xml.added {
                    track.added = added;
                }
                if !xml.tempo.is_empty() {
                    track.tempo = xml.tempo;
                }
                if !xml.cues.is_empty() {
                    // The ones rekordbox never got stay.
                    let more = if self.reading_rekordbox {
                        cues_beyond_rekordbox(&track.cues)
                    } else {
                        Vec::new()
                    };
                    track.cues = xml.cues;
                    add_memory(&mut track.cues, &more);
                }
                if xml.analysis.is_some() {
                    track.analysis = xml.analysis;
                }
            }
            ids.push(id);
        }
        self.dirty |= !ids.is_empty();
        (ids, summary)
    }

    /// Imports tracks and playlists like [`Collection::import_rekordbox`],
    /// with the playlists in the top-level folder `folder`. With `replace`,
    /// that folder is rebuilt; without, its playlists of the same names are
    /// replaced and the others kept.
    pub fn import_into(
        &mut self,
        library: XmlLibrary,
        folder: &str,
        replace: bool,
    ) -> ImportSummary {
        let keys: Vec<(String, String)> =
            library.tracks.iter().map(|t| (t.id.clone(), t.location.clone())).collect();
        let (ids, mut summary) = self.add_tracks(library.tracks);
        let mut by_key: HashMap<String, u32> = HashMap::new();
        let mut by_location: HashMap<String, u32> = HashMap::new();
        for ((key, location), id) in keys.into_iter().zip(ids) {
            by_key.insert(key, id);
            by_location.insert(location, id);
        }

        let before = self.folders_in(folder);
        let existing: Vec<u32> = self
            .nodes
            .iter()
            .filter(|n| n.parent.is_none() && n.kind == NodeKind::Folder && n.name == folder)
            .map(|n| n.id)
            .collect();
        let root = match existing.first() {
            Some(&root) if !replace => {
                // Playlists imported again replace their earlier copies.
                let names: Vec<&str> = library
                    .playlists
                    .iter()
                    .map(|n| match n {
                        XmlNode::Folder { name, .. } | XmlNode::Playlist { name, .. } => {
                            name.as_str()
                        }
                    })
                    .collect();
                let old: Vec<u32> = self
                    .nodes
                    .iter()
                    .filter(|n| n.parent == Some(root) && names.contains(&n.name.as_str()))
                    .map(|n| n.id)
                    .collect();
                for id in old {
                    self.delete(id);
                }
                root
            }
            _ => {
                // Replace the previous import's playlists.
                for id in existing {
                    self.delete(id);
                }
                self.create(folder, NodeKind::Folder, None)
            }
        };
        fn add(
            c: &mut Collection,
            nodes: &[XmlNode],
            parent: u32,
            by_key: &HashMap<String, u32>,
            by_location: &HashMap<String, u32>,
            count: &mut usize,
        ) {
            for node in nodes {
                match node {
                    XmlNode::Folder { name, children, id } => {
                        let folder = c.create(name, NodeKind::Folder, Some(parent));
                        c.set_rekordbox_id(folder, id.clone());
                        add(c, children, folder, by_key, by_location, count);
                    }
                    XmlNode::Playlist { name, keys, by_location: located, id } => {
                        let list = c.create(name, NodeKind::Playlist, Some(parent));
                        c.set_rekordbox_id(list, id.clone());
                        let map = if *located { by_location } else { by_key };
                        let ids: Vec<u32> =
                            keys.iter().filter_map(|k| map.get(k).copied()).collect();
                        c.add_to_playlist(list, &ids);
                        *count += 1;
                    }
                }
            }
        }
        add(self, &library.playlists, root, &by_key, &by_location, &mut summary.playlists);
        self.keep_folder_ids(before, folder);
        self.dirty = true;
        summary
    }

    /// The top-level folder `name` and every folder in it: its id,
    /// rekordbox's id of it, and the names leading to it.
    fn folders_in(&self, name: &str) -> Vec<(u32, Option<String>, Vec<String>)> {
        let folders = || self.nodes.iter().filter(|n| n.kind == NodeKind::Folder);
        let mut found: Vec<_> = folders()
            .filter(|n| n.parent.is_none() && n.name == name)
            .map(|n| (n.id, n.rekordbox.clone(), vec![n.name.clone()]))
            .collect();
        let mut i = 0;
        while i < found.len() {
            let (parent, _, path) = found[i].clone();
            found.extend(folders().filter(|n| n.parent == Some(parent)).map(|n| {
                let path = path.iter().chain([&n.name]).cloned().collect();
                (n.id, n.rekordbox.clone(), path)
            }));
            i += 1;
        }
        found
    }

    /// Gives the folders just imported into `folder` the ids they had
    /// `before`, so what goes by them (which ones are open) stays.
    fn keep_folder_ids(&mut self, mut before: Vec<(u32, Option<String>, Vec<String>)>, folder: &str) {
        before.retain(|(id, ..)| self.node(*id).is_none());
        for (new, rekordbox, path) in self.folders_in(folder) {
            let same = before
                .iter()
                .position(|b| rekordbox.is_some() && b.1 == rekordbox)
                .or_else(|| before.iter().position(|b| b.2 == path));
            let Some(same) = same else { continue };
            let old = before.swap_remove(same).0;
            for node in &mut self.nodes {
                if node.id == new {
                    node.id = old;
                }
                if node.parent == Some(new) {
                    node.parent = Some(old);
                }
            }
        }
    }

    // Playlists

    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Creates a playlist or folder at the end of `parent` (which must be a
    /// folder, or `None` for the top level).
    pub fn create(&mut self, name: &str, kind: NodeKind, parent: Option<u32>) -> u32 {
        let parent = parent.filter(|p| self.node(*p).is_some_and(|n| n.kind == NodeKind::Folder));
        // With rekordbox's library read, the top is for its folder and the
        // history: anything else made there goes into rekordbox's folder.
        let parent = match parent {
            None if self.rekordbox_count.is_some()
                && name != HISTORY
                && name != REKORDBOX_FOLDER =>
            {
                self.nodes
                    .iter()
                    .find(|n| {
                        n.parent.is_none()
                            && n.kind == NodeKind::Folder
                            && n.name == REKORDBOX_FOLDER
                    })
                    .map(|n| n.id)
            }
            parent => parent,
        };
        let id = self.next_node;
        self.next_node += 1;
        self.nodes.push(Node {
            id,
            name: name.to_owned(),
            kind,
            parent,
            tracks: Vec::new(),
            rekordbox: None,
        });
        self.dirty = true;
        id
    }

    pub fn rename(&mut self, id: u32, name: &str) {
        if let Some(node) = self.node_mut(id) {
            node.name = name.to_owned();
            self.dirty = true;
        }
    }

    /// Deletes a playlist, or a folder with everything in it.
    pub fn delete(&mut self, id: u32) {
        let mut doomed = vec![id];
        let mut i = 0;
        while i < doomed.len() {
            let parent = doomed[i];
            doomed.extend(self.nodes.iter().filter(|n| n.parent == Some(parent)).map(|n| n.id));
            i += 1;
        }
        self.nodes.retain(|n| !doomed.contains(&n.id));
        self.dirty = true;
    }

    /// Puts tracks into a playlist in front of the entry at `at` (past the
    /// last: at the end). Returns how many.
    pub fn insert_into_playlist(&mut self, id: u32, tracks: &[u32], at: usize) -> usize {
        let Some(node) = self.node_mut(id).filter(|n| n.kind == NodeKind::Playlist) else {
            return 0;
        };
        let at = at.min(node.tracks.len());
        node.tracks.splice(at..at, tracks.iter().copied());
        self.dirty |= !tracks.is_empty();
        tracks.len()
    }

    /// Appends tracks to a playlist, skipping ones already in it.
    pub fn add_to_playlist(&mut self, id: u32, tracks: &[u32]) -> usize {
        let Some(node) = self.node_mut(id).filter(|n| n.kind == NodeKind::Playlist) else {
            return 0;
        };
        // Duplicates are kept: a track can be in a set twice on purpose.
        node.tracks.extend_from_slice(tracks);
        self.dirty |= !tracks.is_empty();
        tracks.len()
    }

    /// Removes one entry of a playlist, by its position.
    pub fn remove_playlist_entry(&mut self, id: u32, entry: usize) {
        if let Some(node) = self.node_mut(id)
            && entry < node.tracks.len()
        {
            node.tracks.remove(entry);
            self.dirty = true;
        }
    }

    /// Moves playlist entries (by position) together in front of the entry
    /// at `before` (the end when past it), keeping their order.
    pub fn move_in_playlist(&mut self, id: u32, entries: &[usize], before: usize) {
        let Some(node) = self.node_mut(id) else { return };
        let mut moved = Vec::new();
        let mut kept = Vec::new();
        let mut at = None;
        for (i, &track) in node.tracks.iter().enumerate() {
            if i == before {
                at = Some(kept.len());
            }
            if entries.contains(&i) {
                moved.push(track);
            } else {
                kept.push(track);
            }
        }
        if moved.is_empty() {
            return;
        }
        let at = at.unwrap_or(kept.len());
        kept.splice(at..at, moved);
        if kept != node.tracks {
            node.tracks = kept;
            self.dirty = true;
        }
    }

    /// Remembers which playlist or folder of rekordbox's `id` stands for.
    pub fn set_rekordbox_id(&mut self, id: u32, rekordbox: Option<String>) {
        if let Some(node) = self.node_mut(id)
            && node.rekordbox != rekordbox
        {
            node.rekordbox = rekordbox;
            self.dirty = true;
        }
    }

    /// Moves a node into another folder (or the top level), not into itself
    /// or its own children.
    pub fn move_node(&mut self, id: u32, parent: Option<u32>) {
        let mut ancestor = parent;
        while let Some(a) = ancestor {
            if a == id {
                return;
            }
            ancestor = self.node(a).and_then(|n| n.parent);
        }
        if parent.is_some_and(|p| self.node(p).is_none_or(|n| n.kind != NodeKind::Folder)) {
            return;
        }
        if let Some(node) = self.node_mut(id) {
            node.parent = parent;
            self.dirty = true;
        }
    }

    /// Moves playlists and folders (in the tree's order, wherever they
    /// were) to `place`. One inside another that moves goes along inside
    /// it; a folder never goes into itself or what's in it.
    pub fn move_nodes(&mut self, ids: &[u32], place: Place) {
        let parent = match place {
            Place::Into(parent) => parent,
            Place::Before(id) | Place::After(id) => match self.node(id) {
                Some(node) => node.parent,
                None => return,
            },
        };
        // The play history and rekordbox's folder stay at the top, and
        // nothing goes into the history (RofLoxBox makes its lists). With
        // rekordbox's library read, nothing else goes to the top either: it
        // wouldn't be in rekordbox's library, and reading it again drops it.
        let history = self.history_nodes();
        if parent.is_some_and(|p| history.contains(&p))
            || parent.is_none() && self.rekordbox_count.is_some()
        {
            return;
        }
        let fixed = |n: &Node| {
            n.parent.is_none()
                && n.kind == NodeKind::Folder
                && (n.name == HISTORY || n.name == REKORDBOX_FOLDER)
        };
        let ids: Vec<u32> =
            ids.iter().copied().filter(|&id| !self.node(id).is_some_and(fixed)).collect();
        let ids = ids.as_slice();
        if parent.is_some_and(|p| self.node(p).is_none_or(|n| n.kind != NodeKind::Folder)) {
            return;
        }
        let inside = |c: &Self, mut at: Option<u32>, id: u32| {
            while let Some(a) = at {
                if a == id {
                    return true;
                }
                at = c.node(a).and_then(|n| n.parent);
            }
            false
        };
        // In the tree's order; not the place itself, nor what goes along
        // inside another one, nor a folder the place is in.
        let moving: Vec<u32> = self
            .tree()
            .into_iter()
            .map(|(_, n)| n.id)
            .filter(|&id| ids.contains(&id))
            .filter(|&id| !matches!(place, Place::Before(p) | Place::After(p) if p == id))
            .filter(|&id| {
                let parent = self.node(id).and_then(|n| n.parent);
                !ids.iter().any(|&o| o != id && inside(self, parent, o))
            })
            .filter(|&id| !inside(self, parent, id))
            .collect();
        if moving.is_empty() {
            return;
        }
        let mut taken = Vec::new();
        self.nodes.retain(|n| {
            if moving.contains(&n.id) {
                taken.push(n.clone());
                false
            } else {
                true
            }
        });
        taken.sort_by_key(|n| moving.iter().position(|&m| m == n.id));
        for node in &mut taken {
            node.parent = parent;
        }
        // Siblings keep the order of `nodes`: in there, next to the place.
        let at = match place {
            Place::Before(id) => self.nodes.iter().position(|n| n.id == id),
            Place::After(id) => self.nodes.iter().position(|n| n.id == id).map(|i| i + 1),
            Place::Into(_) => None,
        };
        let at = at.unwrap_or(self.nodes.len());
        self.nodes.splice(at..at, taken);
        self.dirty = true;
    }

    /// The history playlist `name` (e.g. "HISTORY 2026-11-04") in the
    /// top-level HISTORY folder, made when missing, like rekordbox's.
    pub fn history_playlist(&mut self, name: &str) -> u32 {
        let folder = match self
            .nodes
            .iter()
            .find(|n| n.is_history())
        {
            Some(folder) => folder.id,
            None => self.create(HISTORY, NodeKind::Folder, None),
        };
        match self
            .nodes
            .iter()
            .find(|n| n.parent == Some(folder) && n.kind == NodeKind::Playlist && n.name == name)
        {
            Some(playlist) => playlist.id,
            None => self.create(name, NodeKind::Playlist, Some(folder)),
        }
    }

    /// Whether `id` is the play history's folder.
    pub fn is_history(&self, id: u32) -> bool {
        self.node(id).is_some_and(Node::is_history)
    }

    /// The tree with each folder's playlists and folders by name (folders
    /// first, the play history last), rather than in their own order: (depth,
    /// node).
    pub fn tree_by_name(&self) -> Vec<(usize, &Node)> {
        fn walk<'a>(
            c: &'a Collection,
            parent: Option<u32>,
            depth: usize,
            out: &mut Vec<(usize, &'a Node)>,
        ) {
            let mut children: Vec<&Node> = c.nodes.iter().filter(|n| n.parent == parent).collect();
            children.sort_by_cached_key(|n| {
                (n.is_history(), n.kind != NodeKind::Folder, n.name.to_lowercase())
            });
            for node in children {
                out.push((depth, node));
                if node.kind == NodeKind::Folder {
                    walk(c, Some(node.id), depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, None, 0, &mut out);
        out
    }

    /// The tree in display order, the play history last: (depth, node).
    pub fn tree(&self) -> Vec<(usize, &Node)> {
        fn walk<'a>(
            c: &'a Collection,
            parent: Option<u32>,
            depth: usize,
            out: &mut Vec<(usize, &'a Node)>,
        ) {
            let children = || c.nodes.iter().filter(|n| n.parent == parent);
            let (history, others) = (|n: &&Node| n.is_history(), |n: &&Node| !n.is_history());
            for node in children().filter(others).chain(children().filter(history)) {
                out.push((depth, node));
                if node.kind == NodeKind::Folder {
                    walk(c, Some(node.id), depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, None, 0, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(c: &Collection) -> Vec<String> {
        c.tree()
            .into_iter()
            .map(|(depth, n)| format!("{}{}", "-".repeat(depth), n.name))
            .collect()
    }

    #[test]
    fn playlists_move_together_into_folders_and_between_others() {
        let mut c = Collection::default();
        let a = c.create("a", NodeKind::Playlist, None);
        let b = c.create("b", NodeKind::Playlist, None);
        let f = c.create("f", NodeKind::Folder, None);
        let g = c.create("g", NodeKind::Folder, Some(f));
        let x = c.create("x", NodeKind::Playlist, Some(g));
        let d = c.create("d", NodeKind::Playlist, None);
        assert_eq!(names(&c), ["a", "b", "f", "-g", "--x", "d"]);

        // Several, picked in any order, into a folder: in the tree's order.
        c.move_nodes(&[d, a], Place::Into(Some(f)));
        assert_eq!(names(&c), ["b", "f", "-g", "--x", "-a", "-d"]);
        // Before and after another one, out of the folder again.
        c.move_nodes(&[a], Place::Before(b));
        assert_eq!(names(&c), ["a", "b", "f", "-g", "--x", "-d"]);
        c.move_nodes(&[d, x], Place::After(a));
        assert_eq!(names(&c), ["a", "x", "d", "b", "f", "-g"]);
        // A folder doesn't go into itself or what's in it.
        c.move_nodes(&[f], Place::Into(Some(g)));
        c.move_nodes(&[f], Place::Into(Some(f)));
        assert_eq!(names(&c), ["a", "x", "d", "b", "f", "-g"]);
        // A folder and something inside it: that goes along, inside.
        let y = c.create("y", NodeKind::Playlist, Some(g));
        c.move_nodes(&[g, y], Place::Before(a));
        assert_eq!(names(&c), ["g", "-y", "a", "x", "d", "b", "f"]);
        // Into the top level: at the end.
        c.move_nodes(&[y], Place::Into(None));
        assert_eq!(names(&c), ["g", "a", "x", "d", "b", "f", "y"]);
        // By name: folders first, without case; their own order stays.
        let by_name: Vec<&str> = c.tree_by_name().iter().map(|(_, n)| n.name.as_str()).collect();
        assert_eq!(by_name, ["f", "g", "a", "b", "d", "x", "y"]);
        assert_eq!(names(&c), ["g", "a", "x", "d", "b", "f", "y"]);
    }

    fn scanned(path: &str, title: &str) -> ScannedFile {
        ScannedFile { path: PathBuf::from(path), title: title.to_owned(), ..ScannedFile::default() }
    }

    #[test]
    fn the_history_comes_last() {
        let mut c = Collection::default();
        c.history_playlist("HISTORY 2026-11-04");
        c.create("set", NodeKind::Playlist, None);
        c.create("z", NodeKind::Folder, None);
        assert_eq!(names(&c), ["set", "z", "HISTORY", "-HISTORY 2026-11-04"]);
        let by_name: Vec<&str> = c.tree_by_name().iter().map(|(_, n)| n.name.as_str()).collect();
        assert_eq!(by_name, ["z", "set", "HISTORY", "HISTORY 2026-11-04"]);
    }

    #[test]
    fn history_playlists_share_one_folder() {
        let mut c = Collection::default();
        let today = c.history_playlist("HISTORY 2026-11-04");
        assert_eq!(c.history_playlist("HISTORY 2026-11-04"), today);
        let tomorrow = c.history_playlist("HISTORY 2026-11-05");
        assert_ne!(tomorrow, today);
        let folder = c.node(today).unwrap().parent.unwrap();
        assert_eq!(c.node(tomorrow).unwrap().parent, Some(folder));
        assert_eq!(c.node(folder).unwrap().name, HISTORY);
        assert_eq!(c.nodes.len(), 3);
    }

    #[test]
    fn merging_keeps_user_data_and_ids() {
        let mut c = Collection::default();
        assert_eq!(c.merge(vec![scanned("/a.mp3", "A"), scanned("/b.mp3", "B")]), (2, 0));
        let a = c.tracks[0].id;
        c.update_track(a, |t| t.rating = 4);
        assert_eq!(c.merge(vec![scanned("/a.mp3", "A (remaster)")]), (0, 1));
        let track = c.track(a).unwrap();
        assert_eq!((track.title.as_str(), track.rating), ("A (remaster)", 4));
        assert_ne!(c.tracks[1].id, a);
    }

    /// A track handed over and taken back keeps what the collection has;
    /// adding it where it already is updates it rather than adding twice.
    #[test]
    fn tracks_are_handed_over_whole() {
        let mut c = Collection::default();
        c.merge(vec![scanned("/song.mp3", "Song")]);
        c.update_track(c.tracks[0].id, |t| {
            t.rating = 4;
            t.cues = vec![Cue { kind: CueKind::Hot(0), start: 1.0, end: None, color: None, name: "A".into(), active: false , loop_beats: None}];
            t.tempo = vec![TempoMarker { start: 0.1, bpm: 128.0, beat: 1 }];
        });
        let original = c.tracks[0].clone();
        let shared = XmlTrack::from_track(&original);
        let back = shared.to_track(original.id);
        assert_eq!((back.rating, &back.cues, &back.tempo), (4, &original.cues, &original.tempo));
        assert_eq!((back.title.as_str(), back.path.as_path()), ("Song", original.path.as_path()));
        let (ids, summary) = c.add_tracks(vec![shared, XmlTrack::from_track(&scanned("/new.mp3", "New").into_track(0))]);
        assert_eq!((summary.updated, summary.added), (1, 1));
        assert_eq!(ids[0], original.id);
        assert_eq!(c.tracks.len(), 2);
    }

    #[test]
    fn made_tracks_carry_the_originals_timing_and_follow_it_in_playlists() {
        let mut c = Collection::default();
        c.merge(vec![scanned("/song.mp3", "Song"), scanned("/other.mp3", "Other")]);
        let (song, other) = (c.tracks[0].id, c.tracks[1].id);
        let cue = Cue {
            kind: CueKind::Hot(2),
            start: 12.5,
            end: Some(16.5),
            color: Some([1, 2, 3]),
            name: "Drop".into(),
            active: false,
            loop_beats: None,
        };
        c.update_track(song, |t| {
            t.cues = vec![cue.clone()];
            t.tempo = vec![TempoMarker { start: 0.1, bpm: 124.0, beat: 1 }];
            t.bpm = Some(124.0);
            t.key = Some("8A".into());
            t.artist = "Artist".into();
            t.rating = 4;
        });
        let playlist = c.create("Set", NodeKind::Playlist, None);
        c.add_to_playlist(playlist, &[song, other]);
        let derived =
            || Derived { original: song, stems: vec!["vocals".into()], model: "htdemucs".into() };
        let made = c
            .add_derived(song, scanned("/Song (Acapella).wav", ""), "Acapella", derived())
            .unwrap();
        let track = c.track(made).unwrap();
        assert_eq!(track.title, "Song (Acapella)");
        assert_eq!((track.artist.as_str(), track.rating), ("Artist", 4));
        assert_eq!(track.cues, [cue]);
        assert_eq!((track.bpm, track.key.as_deref()), (Some(124.0), Some("8A")));
        assert_eq!(track.tempo.len(), 1);
        assert_eq!(c.node(playlist).unwrap().tracks, [song, made, other]);
        // Made again: the same track, no duplicate.
        c.update_track(made, |t| t.play_count = 3);
        let again = c
            .add_derived(song, scanned("/Song (Acapella).wav", ""), "Acapella", derived())
            .unwrap();
        assert_eq!(again, made);
        assert_eq!(c.tracks.len(), 3);
        assert_eq!(c.track(made).unwrap().play_count, 3);
        assert_eq!(c.node(playlist).unwrap().tracks, [song, made, other]);
        // The original's cues move; the made track follows when asked.
        c.update_track(song, |t| t.cues[0].start = 20.0);
        assert!(c.update_from_original(made));
        assert_eq!(c.track(made).unwrap().cues[0].start, 20.0);
        assert!(!c.update_from_original(song));
    }

    #[test]
    fn edits_survive_rescans() {
        let mut c = Collection::default();
        c.merge(vec![scanned("/a.mp3", "From tags")]);
        let id = c.tracks[0].id;
        c.edit_track(id, TrackEdit { title: Some("My name".into()), ..TrackEdit::default() });
        c.merge(vec![ScannedFile {
            artist: "New artist".into(),
            ..scanned("/a.mp3", "From tags")
        }]);
        let track = c.track(id).unwrap();
        assert_eq!((track.title.as_str(), track.artist.as_str()), ("My name", "New artist"));
        c.revert_edits(id);
        c.merge(vec![scanned("/a.mp3", "From tags")]);
        assert_eq!(c.track(id).unwrap().title, "From tags");
    }

    #[test]
    fn playlists_nest_and_delete_with_their_contents() {
        let mut c = Collection::default();
        c.merge(vec![scanned("/a.mp3", "A"), scanned("/b.mp3", "B")]);
        let (a, b) = (c.tracks[0].id, c.tracks[1].id);
        let folder = c.create("Sets", NodeKind::Folder, None);
        let list = c.create("Friday", NodeKind::Playlist, Some(folder));
        let top = c.create("Warmup", NodeKind::Playlist, None);
        assert_eq!(c.add_to_playlist(list, &[a, b, a]), 3, "duplicates are kept");
        c.move_in_playlist(list, &[1], 0);
        assert_eq!(c.node(list).unwrap().tracks, [b, a, a]);
        // Several entries move together, in their order: to the end, and
        // back in front of another.
        let d = c.create("Moves", NodeKind::Playlist, None);
        c.add_to_playlist(d, &[1, 2, 3, 4, 5]);
        c.move_in_playlist(d, &[0, 2], 5);
        assert_eq!(c.node(d).unwrap().tracks, [2, 4, 5, 1, 3]);
        c.move_in_playlist(d, &[3, 4], 1);
        assert_eq!(c.node(d).unwrap().tracks, [2, 1, 3, 4, 5]);
        c.move_in_playlist(d, &[1], 2);
        assert_eq!(c.node(d).unwrap().tracks, [2, 1, 3, 4, 5], "in front of its neighbour: stays");
        c.delete(d);
        c.remove_playlist_entry(list, 2);
        assert_eq!(c.node(list).unwrap().tracks, [b, a], "one entry goes, not every copy");
        let names: Vec<_> = c.tree().iter().map(|(d, n)| (*d, n.name.as_str())).collect();
        assert_eq!(names, [(0, "Sets"), (1, "Friday"), (0, "Warmup")]);
        // A folder cannot go inside itself.
        c.move_node(folder, Some(folder));
        assert_eq!(c.node(folder).unwrap().parent, None);
        c.remove_tracks(&[a]);
        assert_eq!(c.node(list).unwrap().tracks, [b]);
        c.delete(folder);
        assert!(c.node(list).is_none() && c.node(top).is_some());
    }

    #[test]
    fn saves_and_reopens() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-collection-{}", std::process::id()));
        let path = dir.join("collection.json");
        let mut c = Collection::open(&path).unwrap();
        c.merge(vec![scanned("/a.mp3", "A")]);
        let list = c.create("Set", NodeKind::Playlist, None);
        c.add_to_playlist(list, &[c.tracks[0].id]);
        c.save().unwrap();
        let mut reopened = Collection::open(&path).unwrap();
        assert_eq!(reopened.tracks, c.tracks);
        assert_eq!(reopened.nodes, c.nodes);
        // New ids continue after the stored ones.
        reopened.merge(vec![scanned("/b.mp3", "B")]);
        assert!(reopened.tracks[1].id > reopened.tracks[0].id);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Caches from before memory cue colours were right: forgotten once, the
    /// library read again, and the tracks don't count as changed here.
    #[test]
    fn wrong_memory_colors_are_forgotten_once() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-colors-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = dir.join("library-cache.json");
        let mut c = Collection::open(&cache).unwrap();
        c.merge(vec![scanned("/a.mp3", "A")]);
        let id = c.tracks[0].id;
        let cue = |kind| Cue { kind, start: 1.0, end: None, color: Some([1, 80, 248]), name: String::new(), active: false, loop_beats: None };
        c.update_track(id, |t| t.cues = vec![cue(CueKind::Hot(0)), cue(CueKind::Memory)]);
        c.rekordbox_count = Some(7);
        c.note_rekordbox_state();
        c.save().unwrap();
        let colors = |c: &Collection| c.tracks[0].cues.iter().map(|q| q.color).collect::<Vec<_>>();
        let blue = Some([1, 80, 248]);
        let same = Collection::open(&cache).unwrap();
        assert_eq!((colors(&same), same.rekordbox_count), (vec![blue, blue], Some(7)));

        let text = std::fs::read_to_string(&cache).unwrap();
        assert!(text.contains(",\"version\":1"));
        std::fs::write(&cache, text.replace(",\"version\":1", "")).unwrap();
        let mut old = Collection::open(&cache).unwrap();
        assert_eq!((colors(&old), old.rekordbox_count), (vec![blue, None], Some(-1)));
        assert_eq!(old.rekordbox_prints[Path::new("/a.mp3")], rekordbox_print(&old.tracks[0]));
        old.save().unwrap();
        assert!(std::fs::read_to_string(&cache).unwrap().contains(",\"version\":1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving splits the collection: the cache has rekordbox's library
    /// only, the side store RofLoxBox's own data (by file), and reopening
    /// joins them again. Without the cache, the tracks come back from
    /// rekordbox with that data; an older collection file is split once.
    #[test]
    fn own_data_is_kept_beside_the_library_cache() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-side-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = dir.join("library-cache.json");
        let mut c = Collection::open(&cache).unwrap();
        c.merge(vec![scanned("/a.mp3", "A"), scanned("/b.mp3", "B")]);
        let (a, b) = (c.tracks[0].id, c.tracks[1].id);
        c.update_track(a, |t| {
            t.gain_db = Some(-2.5);
            t.sections = vec![SectionMark { start: 0.0, kind: "Intro".into() }];
        });
        c.update_track(b, |t| {
            let stems = vec!["vocals".into()];
            t.derived = Some(Derived { original: a, stems, model: "m".into() });
        });
        let day = c.history_playlist("2027-01-15");
        c.add_to_playlist(day, &[b, a]);
        c.add_folder(Path::new("/music"));
        c.save().unwrap();

        let cached = std::fs::read_to_string(&cache).unwrap();
        assert!(!cached.contains("gain_db") && !cached.contains("Intro"));
        assert!(!cached.contains(HISTORY));
        let side = std::fs::read_to_string(dir.join(SIDE_FILE)).unwrap();
        assert!(side.contains("gain_db") && side.contains("2027-01-15") && side.contains("/music"));
        let reopened = Collection::open(&cache).unwrap();
        assert_eq!(reopened.tracks, c.tracks);
        let history = |c: &Collection| -> Vec<Vec<PathBuf>> {
            let h = c.history_nodes();
            c.nodes
                .iter()
                .filter(|n| h.contains(&n.id) && n.kind == NodeKind::Playlist)
                .map(|n| n.tracks.iter().map(|id| c.track(*id).unwrap().path.clone()).collect())
                .collect()
        };
        assert_eq!(history(&reopened), [[PathBuf::from("/b.mp3"), PathBuf::from("/a.mp3")]]);
        assert_eq!(reopened.folders, [PathBuf::from("/music")]);

        // Changed here, then rekordbox read again: the change stays.
        let mut changed = Collection::open(&cache).unwrap();
        let day = changed.history_playlist("2027-01-15");
        let first = changed.node(day).unwrap().tracks[0];
        changed.remove_playlist_entry(day, 0);
        let xml_ab = br#"<DJ_PLAYLISTS><COLLECTION>
            <TRACK TrackID="1" Name="A" Location="file://localhost/a.mp3"/>
            <TRACK TrackID="2" Name="B" Location="file://localhost/b.mp3"/>
          </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT"/></PLAYLISTS></DJ_PLAYLISTS>"#;
        changed.mirror_rekordbox(XmlLibrary::parse(xml_ab).unwrap());
        let day = changed.history_playlist("2027-01-15");
        assert!(!changed.node(day).unwrap().tracks.contains(&first));

        // The cache gone: rebuilt from rekordbox, with RofLoxBox's data.
        std::fs::remove_file(&cache).unwrap();
        let mut rebuilt = Collection::open(&cache).unwrap();
        assert!(rebuilt.tracks.is_empty());
        let xml = br#"<DJ_PLAYLISTS><COLLECTION>
            <TRACK TrackID="1" Name="A" Location="file://localhost/a.mp3"/>
            <TRACK TrackID="2" Name="B" Location="file://localhost/b.mp3"/>
          </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT"/></PLAYLISTS></DJ_PLAYLISTS>"#;
        rebuilt.mirror_rekordbox(XmlLibrary::parse(xml).unwrap());
        let a2 = rebuilt.tracks.iter().find(|t| t.path == Path::new("/a.mp3")).unwrap();
        assert_eq!((a2.gain_db, a2.sections.len()), (Some(-2.5), 1));
        let b2 = rebuilt.tracks.iter().find(|t| t.path == Path::new("/b.mp3")).unwrap();
        assert_eq!(b2.derived.as_ref().map(|d| d.original), Some(a2.id));
        assert_eq!(history(&rebuilt), [[PathBuf::from("/b.mp3"), PathBuf::from("/a.mp3")]]);

        // An older collection file (both in one) is split, once.
        let old = std::env::temp_dir().join(format!("rofloxbox-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&old);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(LEGACY_FILE), serde_json::to_vec(&c).unwrap()).unwrap();
        let split = Collection::open(&old.join("library-cache.json")).unwrap();
        assert_eq!(split.tracks, c.tracks);
        assert!(old.join("library-cache.json").is_file() && old.join(SIDE_FILE).is_file());
        assert!(!old.join(LEGACY_FILE).exists());
        assert!(old.join("collection.json.before-split").is_file());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&old);
    }

    /// Reading rekordbox's library after it changed while RofLoxBox had
    /// changes to save keeps both: what changed here stays RofLoxBox's, what
    /// changed only there is rekordbox's, and queued additions and removals
    /// stay queued.
    #[test]
    fn a_changed_library_is_merged_with_the_changes_here() {
        let library = |b_title: &str, with_c: bool| {
            let c = if with_c {
                r#"<TRACK TrackID="3" Name="C" Location="file://localhost/c.mp3"/>"#
            } else {
                ""
            };
            let xml = format!(
                r#"<DJ_PLAYLISTS><COLLECTION>
                <TRACK TrackID="1" Name="A" Location="file://localhost/a.mp3"/>
                <TRACK TrackID="2" Name="{b_title}" Location="file://localhost/b.mp3"/>{c}
              </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT"/></PLAYLISTS></DJ_PLAYLISTS>"#
            );
            XmlLibrary::parse(xml.as_bytes()).unwrap()
        };
        let mut c = Collection::default();
        c.mirror_rekordbox(library("B", true));
        c.rekordbox_count = Some(1);
        let id = |c: &Collection, path: &str| {
            c.tracks.iter().find(|t| t.path == Path::new(path)).map(|t| t.id)
        };
        let a = id(&c, "/a.mp3").unwrap();
        c.update_track(a, |t| t.rating = 4);
        c.merge(vec![scanned("/new.mp3", "New")]);
        c.remove_tracks(&[id(&c, "/c.mp3").unwrap()]);
        // Meanwhile rekordbox renamed B (and still has C).
        c.merge_rekordbox(library("B (edit)", true));
        assert_eq!(c.track(a).unwrap().rating, 4, "changed here: RofLoxBox's");
        let b = id(&c, "/b.mp3").unwrap();
        assert_eq!(c.track(b).unwrap().title, "B (edit)", "changed there only: rekordbox's");
        assert!(id(&c, "/new.mp3").is_some(), "added here: still there");
        assert_eq!(c.added_to_rekordbox, [PathBuf::from("/new.mp3")]);
        assert!(id(&c, "/c.mp3").is_none(), "removed here: still gone");
        assert_eq!(c.removed_from_rekordbox, [PathBuf::from("/c.mp3")]);
    }

    /// The history and rekordbox's folder stay at the top, nothing goes
    /// into the history, and (rekordbox's library read) nothing else goes to
    /// the top; rekordbox's folder found inside another goes back up.
    #[test]
    fn the_fixed_folders_stay_on_top() {
        let mut c = Collection { rekordbox_count: Some(1), ..Collection::default() };
        let history = c.create(HISTORY, NodeKind::Folder, None);
        let day = c.history_playlist("2027-01-15");
        let rekordbox = c.create(REKORDBOX_FOLDER, NodeKind::Folder, None);
        let set = c.create("Set", NodeKind::Playlist, Some(rekordbox));
        c.move_nodes(&[rekordbox], Place::Into(Some(history)));
        c.move_nodes(&[set], Place::Into(Some(history)));
        c.move_nodes(&[set], Place::Into(None));
        c.move_nodes(&[set], Place::Before(day));
        assert_eq!(c.node(rekordbox).unwrap().parent, None);
        assert_eq!(c.node(set).unwrap().parent, Some(rekordbox));
        let made = c.create("New", NodeKind::Playlist, None);
        assert_eq!(c.node(made).unwrap().parent, Some(rekordbox), "made at the top: inside");
        // Put there anyway (as before these rules): back on top on reading.
        c.nodes.iter_mut().find(|n| n.id == rekordbox).unwrap().parent = Some(history);
        let xml = br#"<DJ_PLAYLISTS><COLLECTION>
            <TRACK TrackID="1" Name="A" Location="file://localhost/a.mp3"/>
          </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT"/></PLAYLISTS></DJ_PLAYLISTS>"#;
        c.mirror_rekordbox(XmlLibrary::parse(xml).unwrap());
        let top: Vec<&str> =
            c.nodes.iter().filter(|n| n.parent.is_none()).map(|n| n.name.as_str()).collect();
        assert!(top.contains(&REKORDBOX_FOLDER) && top.contains(&HISTORY));
        assert!(c.side_snapshot().history.iter().all(|l| l.name != REKORDBOX_FOLDER));
    }

    #[test]
    fn grid_expands_to_beats_with_bar_positions() {
        let mut c = Collection::default();
        c.merge(vec![scanned("/a.mp3", "A")]);
        let id = c.tracks[0].id;
        c.update_track(id, |t| {
            t.tempo = vec![
                TempoMarker { start: 0.5, bpm: 120.0, beat: 3 },
                TempoMarker { start: 2.0, bpm: 60.0, beat: 2 },
            ]
        });
        let beats = c.track(id).unwrap().beats(4.0);
        assert_eq!(beats, [(0.5, 3), (1.0, 4), (1.5, 1), (2.0, 2), (3.0, 3)]);
    }

    #[test]
    fn rekordbox_import_merges_tracks_and_replaces_its_playlists() {
        let xml = br#"<DJ_PLAYLISTS><COLLECTION>
            <TRACK TrackID="7" Name="A" Location="file://localhost/a.mp3" Rating="255">
              <TEMPO Inizio="0.1" Bpm="128" Metro="4/4" Battito="1"/>
              <POSITION_MARK Type="0" Start="1.5" Num="0"/>
            </TRACK>
            <TRACK TrackID="8" Name="New" Location="file://localhost/new.mp3"/>
          </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT">
            <NODE Name="Set" Type="1" KeyType="0"><TRACK Key="8"/><TRACK Key="7"/></NODE>
          </NODE></PLAYLISTS></DJ_PLAYLISTS>"#;
        let mut c = Collection::default();
        c.merge(vec![scanned("/a.mp3", "A (old tags)")]);
        let a = c.tracks[0].id;
        let summary = c.import_rekordbox(XmlLibrary::parse(xml).unwrap());
        assert_eq!((summary.added, summary.updated, summary.playlists), (1, 1, 1));
        let track = c.track(a).unwrap();
        assert_eq!((track.title.as_str(), track.rating, track.cues.len()), ("A", 5, 1));
        assert_eq!(track.tempo[0].bpm, 128.0);
        let set = c.tree().into_iter().find(|(_, n)| n.name == "Set").unwrap().1.clone();
        assert_eq!(set.tracks.len(), 2);
        assert_eq!(set.tracks[1], a);
        // Importing again replaces the playlists instead of adding copies.
        c.import_rekordbox(XmlLibrary::parse(xml).unwrap());
        assert_eq!(c.tree().iter().filter(|(_, n)| n.name == "Set").count(), 1);
        assert_eq!(c.tracks.len(), 2);
    }

    /// Imported again, folders are the same ones as before, also renamed
    /// ones, with what is in them now.
    #[test]
    fn folders_keep_their_ids_when_imported_again() {
        let folder = |name: &str, id: Option<&str>, children| XmlNode::Folder {
            name: name.into(),
            children,
            id: id.map(Into::into),
        };
        let library = |playlists| XmlLibrary { playlists, ..XmlLibrary::default() };
        let mut c = Collection::default();
        c.import_rekordbox(library(vec![
            folder("Sets", Some("f1"), vec![folder("Friday", None, vec![])]),
            folder("Old", Some("f2"), vec![]),
        ]));
        let id = |c: &Collection, name: &str| c.nodes.iter().find(|n| n.name == name).unwrap().id;
        let before = [REKORDBOX_FOLDER, "Sets", "Friday", "Old"].map(|n| id(&c, n));
        c.import_rekordbox(library(vec![
            folder("New", Some("f3"), vec![]),
            folder("Older", Some("f2"), vec![]),
            folder("Sets", Some("f1"), vec![folder("Friday", None, vec![])]),
        ]));
        assert_eq!([REKORDBOX_FOLDER, "Sets", "Friday", "Older"].map(|n| id(&c, n)), before);
        assert!(!before.contains(&id(&c, "New")));
        let parent = |name: &str| c.node(id(&c, name)).unwrap().parent;
        assert_eq!(parent("Friday"), Some(before[1]));
        assert_eq!(parent("New"), Some(before[0]));
    }

    /// Mirroring makes the collection rekordbox's: tracks it doesn't have
    /// go (with playlists outside its folder, but not the history), the
    /// ones it has keep RofLoxBox's own data, and tracks removed here are
    /// noted for removing from rekordbox.
    #[test]
    fn mirroring_rekordbox_keeps_exactly_its_tracks() {
        let xml = br#"<DJ_PLAYLISTS><COLLECTION>
            <TRACK TrackID="7" Name="A" Location="file://localhost/a.mp3"/>
            <TRACK TrackID="8" Name="B" Location="file://localhost/b.mp3"/>
          </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT">
            <NODE Name="Set" Type="1" KeyType="0"><TRACK Key="7"/></NODE>
          </NODE></PLAYLISTS></DJ_PLAYLISTS>"#;
        let mut c = Collection::default();
        c.merge(vec![scanned("/a.mp3", "A"), scanned("/gone.mp3", "Gone")]);
        let (a, gone) = (c.tracks[0].id, c.tracks[1].id);
        c.update_track(a, |t| t.gain_db = Some(-3.0));
        let usb = c.create("USB stick", NodeKind::Folder, None);
        let copied = c.create("Copied", NodeKind::Playlist, Some(usb));
        c.add_to_playlist(copied, &[gone]);
        c.history_playlist("2027-01-15");

        let summary = c.mirror_rekordbox(XmlLibrary::parse(xml).unwrap());
        assert_eq!((summary.removed, summary.removed_playlists), (1, 1));
        let titles: Vec<&str> = c.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["A", "B"]);
        assert_eq!(c.track(a).unwrap().gain_db, Some(-3.0));
        let top: Vec<&str> =
            c.nodes.iter().filter(|n| n.parent.is_none()).map(|n| n.name.as_str()).collect();
        assert!(top.contains(&REKORDBOX_FOLDER) && top.contains(&HISTORY));
        assert!(!top.contains(&"USB stick"));

        // Removed here (read from rekordbox): noted for rekordbox, until a
        // save took it or rekordbox is read again.
        c.rekordbox_count = Some(1);
        c.remove_tracks(&[a]);
        assert_eq!(c.removed_from_rekordbox, [PathBuf::from("/a.mp3")]);
        c.saved_to_rekordbox(&[], 2, &[PathBuf::from("/a.mp3")], &[]);
        assert!(c.removed_from_rekordbox.is_empty());

        // Added here: queued for rekordbox (tracks read from it never are);
        // removed again before a save, it just leaves the queue.
        assert!(c.added_to_rekordbox.is_empty(), "rekordbox's own tracks aren't queued");
        c.newly_added.clear();
        c.merge(vec![scanned("/new.mp3", "New"), scanned("/other.mp3", "Other")]);
        assert_eq!(c.newly_added.len(), 2, "new tracks are noted for analysing");
        assert_eq!(c.added_to_rekordbox, [PathBuf::from("/new.mp3"), PathBuf::from("/other.mp3")]);
        let other = c.tracks.iter().find(|t| t.title == "Other").unwrap().id;
        c.remove_tracks(&[other]);
        assert_eq!(c.added_to_rekordbox, [PathBuf::from("/new.mp3")]);
        assert!(c.removed_from_rekordbox.is_empty());
        c.saved_to_rekordbox(&[], 3, &[], &[PathBuf::from("/new.mp3")]);
        assert!(c.added_to_rekordbox.is_empty());

        // A library read without tracks changes nothing.
        let (tracks, nodes) = (c.tracks.len(), c.nodes.len());
        assert_eq!(c.mirror_rekordbox(XmlLibrary::default()).removed, 0);
        assert_eq!((c.tracks.len(), c.nodes.len()), (tracks, nodes));
    }

    /// A relocated track stays one track, in its playlists and with its
    /// data, when rekordbox's library is read again before the save that
    /// moves its entry; one not in that library yet goes in at the new place.
    #[test]
    fn a_relocated_track_stays_one_track() {
        let xml = br#"<DJ_PLAYLISTS><COLLECTION>
            <TRACK TrackID="7" Name="A" Location="file://localhost/old/a.mp3"/>
            <TRACK TrackID="8" Name="B" Location="file://localhost/b.mp3"/>
          </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT">
            <NODE Name="Set" Type="1" KeyType="0"><TRACK Key="7"/></NODE>
          </NODE></PLAYLISTS></DJ_PLAYLISTS>"#;
        let read = || XmlLibrary::parse(xml).unwrap();
        let place = |c: &Collection, id| {
            let t = c.track(id).unwrap();
            (t.path.to_str().unwrap().to_owned(), t.rekordbox_path.clone())
        };
        for merge in [false, true] {
            let mut c = Collection::default();
            c.mirror_rekordbox(read());
            c.rekordbox_count = Some(1);
            let a = c.tracks.iter().find(|t| t.title == "A").unwrap().id;
            c.update_track(a, |t| t.gain_db = Some(-3.0));
            c.relocate_track(a, "/new/a.mp3".into(), (5, 6));
            c.relocate_track(a, "/newer/a.mp3".into(), (5, 6));
            let moved = ("/newer/a.mp3".to_owned(), Some(PathBuf::from("/old/a.mp3")));
            assert_eq!(place(&c, a), moved);
            for _ in 0..2 {
                let read = read();
                if merge { c.merge_rekordbox(read) } else { c.mirror_rekordbox(read) };
                assert_eq!((c.tracks.len(), place(&c, a)), (2, moved.clone()), "merge: {merge}");
                assert_eq!(c.track(a).unwrap().gain_db, Some(-3.0));
                let set = c.nodes.iter().find(|n| n.name == "Set").unwrap();
                assert_eq!(set.tracks, [a]);
            }
            // Back where it was: nothing to move.
            c.relocate_track(a, "/old/a.mp3".into(), (5, 6));
            assert_eq!(place(&c, a), ("/old/a.mp3".to_owned(), None));

            c.rekordbox_count = Some(1);
            c.merge(vec![scanned("/new.mp3", "New")]);
            let new = c.tracks.iter().find(|t| t.title == "New").unwrap().id;
            c.relocate_track(new, "/there/new.mp3".into(), (5, 6));
            assert_eq!(place(&c, new), ("/there/new.mp3".to_owned(), None));
            assert_eq!(c.added_to_rekordbox, [PathBuf::from("/there/new.mp3")]);
        }
    }

    /// Rekordbox and players get ten memory points; more stay here, also
    /// when rekordbox's library is read again or this one is rebuilt.
    #[test]
    fn memory_cues_beyond_rekordboxs_stay_here() {
        let memory = |start: f64| Cue {
            kind: CueKind::Memory,
            start,
            end: None,
            color: None,
            name: String::new(),
            active: false,
            loop_beats: None,
        };
        let hot = Cue { kind: CueKind::Hot(0), ..memory(50.0) };
        let active = Cue { end: Some(99.0), active: true, ..memory(90.0) };
        let mut all: Vec<Cue> = (0..12).rev().map(|i| memory(f64::from(i))).collect();
        all.extend([hot.clone(), active.clone()]);
        let kept = rekordbox_cues(&all);
        assert_eq!(kept.len(), 11);
        assert!(kept.contains(&hot) && kept.contains(&active) && kept.contains(&memory(8.0)));
        assert_eq!(cues_beyond_rekordbox(&all), [memory(11.0), memory(10.0), memory(9.0)]);

        let xml = |cues: &[Cue]| {
            let marks: String = cues
                .iter()
                .map(|c| format!("<POSITION_MARK Name=\"\" Type=\"0\" Start=\"{}\" Num=\"-1\"/>", c.start))
                .collect();
            let text = format!(
                "<DJ_PLAYLISTS><COLLECTION><TRACK TrackID=\"7\" Name=\"A\" \
                 Location=\"file://localhost/a.mp3\">{marks}</TRACK></COLLECTION></DJ_PLAYLISTS>"
            );
            XmlLibrary::parse(text.as_bytes()).unwrap()
        };
        let all: Vec<Cue> = (0..12).map(|i| memory(f64::from(i))).collect();
        let mut c = Collection::default();
        c.mirror_rekordbox(xml(&all[..10]));
        let id = c.tracks[0].id;
        c.update_track(id, |t| t.cues = all.clone());
        let starts = |c: &Collection| {
            let mut starts: Vec<f64> = c.tracks[0].cues.iter().map(|q| q.start).collect();
            starts.sort_by(f64::total_cmp);
            starts
        };
        c.mirror_rekordbox(xml(&all[..10]));
        assert_eq!(starts(&c), (0..12).map(f64::from).collect::<Vec<_>>());
        // One taken out in rekordbox is gone here, the others stay.
        c.mirror_rekordbox(xml(&all[1..10]));
        assert_eq!(starts(&c), (1..12).map(f64::from).collect::<Vec<_>>());
        // The library read anew, with only the side store left.
        let mut rebuilt = Collection { side: c.side_snapshot(), ..Collection::default() };
        rebuilt.update_track(id, |_| {});
        rebuilt.add_tracks(xml(&all[1..11]).tracks);
        rebuilt.resolve_side();
        assert_eq!(starts(&rebuilt), (1..12).map(f64::from).collect::<Vec<_>>());
    }
}
