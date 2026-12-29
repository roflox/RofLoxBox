//! Tracks of the collection whose files are gone (moved, deleted, or on a
//! drive that isn't connected): looked for in the background now and then,
//! marked in the lists, and shown together from the tree.

use crate::gui::{Rows as _, ShowOn as _};
use super::RofLoxBoxApp;
use super::library_tree::TreeEntry;
use crate::lang::{Text, data, fill, keep, tr};
use crate::gui::{self as egui, RichText, Ui};
use rofloxbox_library::AUDIO_EXTENSIONS;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How often the files are looked for.
const EVERY: Duration = Duration::from_secs(60);

const GOOD: egui::Color32 = egui::Color32::from_rgb(70, 200, 110);

#[derive(Default)]
pub(super) struct MissingFiles {
    /// Tracks whose files weren't there at the last look.
    pub(super) ids: HashSet<u32>,
    /// The collection's list shows only these.
    pub(super) only: bool,
    looking: Option<mpsc::Receiver<HashSet<u32>>>,
    last: Option<Instant>,
    /// How many tracks there were at the last look: more or fewer, and it
    /// is time for another.
    tracks: usize,
    /// The window to deal with them: open, the tracks ticked in it, and the
    /// files found for them.
    open: bool,
    ticked: HashSet<u32>,
    found: HashMap<u32, Found>,
    search: Option<Search>,
    note: Option<Text>,
}

/// A file that looks like a missing track's.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    path: PathBuf,
    /// It is the same by name and size (or was chosen by hand).
    sure: bool,
}

/// Files being looked for in the background.
struct Search {
    results: mpsc::Receiver<HashMap<u32, Found>>,
    stop: Arc<AtomicBool>,
    /// Audio files seen so far.
    seen: Arc<AtomicUsize>,
}

/// A track to find the file of.
#[derive(Clone)]
struct Lost {
    id: u32,
    path: PathBuf,
    /// Bytes; 0 when not known.
    size: u64,
}

fn lower_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn lower_extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// How many folder names from the file up two paths share.
fn shared_folders(a: &Path, b: &Path) -> usize {
    let folders = |p: &Path| p.parent().map(Path::to_path_buf).unwrap_or_default();
    let (a, b) = (folders(a), folders(b));
    a.components().rev().zip(b.components().rev()).take_while(|(a, b)| a == b).count()
}

/// The audio files in `folder` and the folders in it, with their sizes.
fn audio_files(folder: &Path, stop: &AtomicBool, seen: &AtomicUsize) -> Vec<(PathBuf, u64)> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if stop.load(Ordering::Relaxed) {
                return files;
            }
            // Links to folders aren't followed: they can go round in circles.
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if AUDIO_EXTENSIONS.contains(&lower_extension(&path).as_str())
                && let Ok(about) = std::fs::metadata(&path)
                && about.is_file()
            {
                seen.fetch_add(1, Ordering::Relaxed);
                files.push((path, about.len()));
            }
        }
    }
    files
}

/// Which of `files` are the lost tracks': by name, of several the one of
/// the same size in the likest folders; for a renamed one, the only file of
/// the very same size and type.
fn match_files(lost: &[Lost], files: &[(PathBuf, u64)]) -> HashMap<u32, Found> {
    let mut by_name: HashMap<String, Vec<&(PathBuf, u64)>> = HashMap::new();
    let mut by_size: HashMap<(u64, String), Vec<&(PathBuf, u64)>> = HashMap::new();
    for file in files {
        by_name.entry(lower_name(&file.0)).or_default().push(file);
        by_size.entry((file.1, lower_extension(&file.0))).or_default().push(file);
    }
    let find = |lost: &Lost| {
        let same_size = |size: u64| lost.size > 0 && size == lost.size;
        if let Some(named) = by_name.get(&lower_name(&lost.path)) {
            let (path, size) = named
                .iter()
                .max_by_key(|(path, size)| (same_size(*size), shared_folders(path, &lost.path)))?;
            return Some(Found { path: path.clone(), sure: same_size(*size) });
        }
        if lost.size == 0 {
            return None;
        }
        match by_size.get(&(lost.size, lower_extension(&lost.path)))?.as_slice() {
            [(path, _)] => Some(Found { path: path.clone(), sure: false }),
            _ => None,
        }
    };
    lost.iter().filter_map(|l| Some((l.id, find(l)?))).collect()
}

/// The lost tracks that are found by moving their paths the way `from` went
/// to `to`: the rest of a folder or drive one file was chosen from.
fn moved_alike(lost: &[Lost], from: &Path, to: &Path) -> HashMap<u32, Found> {
    let (mut old, mut new) = (from.parent(), to.parent());
    while let (Some(a), Some(b)) = (old, new)
        && a.file_name().is_some()
        && a.file_name() == b.file_name()
    {
        (old, new) = (a.parent(), b.parent());
    }
    let (Some(old), Some(new)) = (old, new) else { return HashMap::new() };
    let file = |l: &Lost| Some(new.join(l.path.strip_prefix(old).ok()?)).filter(|p| p.is_file());
    let found = |l: &Lost| {
        let path = file(l)?;
        let size = std::fs::metadata(&path).ok()?.len();
        Some((l.id, Found { path, sure: l.size == size }))
    };
    lost.iter().filter_map(found).collect()
}

/// The tracks (id, file) whose file isn't there. Streamed tracks have no
/// file: their "path" isn't one from the root.
fn look(files: Vec<(u32, PathBuf)>) -> HashSet<u32> {
    files.into_iter().filter(|(_, p)| p.is_absolute() && !p.is_file()).map(|(id, _)| id).collect()
}

impl MissingFiles {
    /// Developer aid: `ROFLOXBOX_SHOW_MISSING_FILES` opens the window.
    pub(super) fn new() -> Self {
        let open = std::env::var_os("ROFLOXBOX_SHOW_MISSING_FILES").is_some();
        Self { open, only: open, ..Self::default() }
    }
}

impl RofLoxBoxApp {
    /// Looks for the tracks' files when it is time; call every frame. In
    /// the background: a sleeping or network drive takes long to answer.
    pub(super) fn poll_missing_files(&mut self, ctx: &egui::Context) {
        let count = self.collection.tracks.len();
        let missing = &mut self.missing_files;
        if let Some(found) = &missing.looking {
            match found.try_recv() {
                Ok(ids) => missing.ids = ids,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            missing.looking = None;
        }
        let due = missing.last.is_none_or(|at| at.elapsed() >= EVERY) || missing.tracks != count;
        if !due {
            return;
        }
        missing.last = Some(Instant::now());
        missing.tracks = count;
        let files = self.collection.tracks.iter().map(|t| (t.id, t.path.clone())).collect();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(look(files));
            ctx.request_repaint();
        });
        self.missing_files.looking = Some(rx);
    }

    /// Looks again at the next frame.
    pub(super) fn look_for_files_now(&mut self) {
        self.missing_files.last = None;
    }

    /// Whether the list shows only the tracks whose files are missing.
    pub(super) fn only_missing_files(&self) -> bool {
        self.missing_files.only && self.collection_view.node.is_none()
    }

    /// "Missing files" in the tree, when there are any.
    pub(super) fn missing_files_row(&mut self, ui: &mut Ui, selected: bool) {
        let count =
            self.collection.tracks.iter().filter(|t| self.missing_files.ids.contains(&t.id)).count();
        if count == 0 && !selected {
            return;
        }
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let text = RichText::new(fill(tr("⚠ Missing files ({})"), &[&count])).color(super::WARN);
            let response = ui.selectable_label(selected, text).on_hover_text(tr(
                "Tracks whose files aren't where they were: moved, deleted, or on a drive that isn't connected. Checked every minute",
            ));
            if response.clicked() {
                self.clear_picked();
                self.select_entry(TreeEntry::Collection(None));
                self.missing_files.only = true;
                self.look_for_files_now();
            }
        });
    }

    /// Opens the window to find or remove missing tracks, with `ids` ticked.
    pub(super) fn open_missing_files(&mut self, ids: &[u32]) {
        let missing = &mut self.missing_files;
        missing.ticked = ids.iter().copied().filter(|id| missing.ids.contains(id)).collect();
        missing.open = true;
        missing.note = None;
    }

    fn lost_tracks(&self) -> Vec<Lost> {
        let ids = &self.missing_files.ids;
        self.collection
            .tracks
            .iter()
            .filter(|t| ids.contains(&t.id))
            .map(|t| Lost { id: t.id, path: t.path.clone(), size: t.file_size })
            .collect()
    }

    /// Looks for the lost files in the background, `how` it is told.
    fn search_files(
        &mut self,
        ctx: &egui::Context,
        how: impl FnOnce(&[Lost], &AtomicBool, &AtomicUsize) -> HashMap<u32, Found> + Send + 'static,
    ) {
        if let Some(search) = self.missing_files.search.take() {
            search.stop.store(true, Ordering::Relaxed);
        }
        let lost = self.lost_tracks();
        let (tx, results) = mpsc::channel();
        let (stop, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (thread_stop, thread_seen, ctx) = (stop.clone(), seen.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(how(&lost, &thread_stop, &thread_seen));
            ctx.request_repaint();
        });
        self.missing_files.search = Some(Search { results, stop, seen });
    }

    /// Takes in what a search found: files for tracks that have none yet;
    /// the sure ones are ticked.
    fn poll_file_search(&mut self) {
        let missing = &mut self.missing_files;
        let Some(search) = &missing.search else { return };
        let found = match search.results.try_recv() {
            Ok(found) => found,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => HashMap::new(),
        };
        missing.search = None;
        let (mut sure, mut unsure) = (0, 0);
        for (id, file) in found {
            if missing.found.contains_key(&id) {
                continue;
            }
            if file.sure {
                sure += 1;
                missing.ticked.insert(id);
            } else {
                unsure += 1;
                missing.ticked.remove(&id);
            }
            missing.found.insert(id, file);
        }
        let mut note = fill(tr("Found {} file(s)"), &[&(sure + unsure)]);
        if unsure > 0 {
            note += fill(tr(", {} to check: another size or name (not ticked)"), &[&unsure]);
        }
        missing.note = Some(note);
    }

    /// Points the ticked tracks at the files found for them. Their cues,
    /// grid and playlists stay; the library saved to follows on the next
    /// save.
    fn relocate_ticked(&mut self) {
        self.save_track_edits();
        let mut taken: HashSet<PathBuf> =
            self.collection.tracks.iter().map(|t| t.path.clone()).collect();
        let missing = &mut self.missing_files;
        let (mut moved, mut already) = (0, 0);
        for id in missing.ticked.clone() {
            let Some(found) = missing.found.get(&id) else { continue };
            // Two tracks of one file would be mixed up everywhere.
            if !taken.insert(found.path.clone()) {
                already += 1;
                continue;
            }
            let path = found.path.clone();
            let about = rofloxbox_library::file_stamp(&path);
            self.collection.relocate_track(id, path, about);
            missing.ids.remove(&id);
            missing.found.remove(&id);
            missing.ticked.remove(&id);
            moved += 1;
        }
        let mut note = fill(tr("Relocated {} track(s)"), &[&moved]);
        if already > 0 {
            note += fill(tr(", {} not: their file is in the collection as another track"), &[&already]);
        }
        missing.note = Some(note.clone());
        self.status = Some(note);
        self.look_for_files_now();
    }

    /// The window to find or remove missing tracks; call every frame.
    pub(super) fn missing_files_window(&mut self, ctx: &egui::Context) {
        self.poll_file_search();
        if !self.missing_files.open {
            return;
        }
        let mut lost: Vec<(u32, String, PathBuf)> = self
            .collection
            .tracks
            .iter()
            .filter(|t| self.missing_files.ids.contains(&t.id))
            .map(|t| {
                let name =
                    if t.artist.is_empty() { t.title.clone() } else { format!("{} – {}", t.artist, t.title) };
                (t.id, name, t.path.clone())
            })
            .collect();
        lost.sort_by(|a, b| a.2.cmp(&b.2));
        let missing = &mut self.missing_files;
        missing.ticked.retain(|id| lost.iter().any(|l| l.0 == *id));
        let mut open = true;
        let (mut relocate, mut remove, mut search_in, mut choose) = (false, false, None, None);
        egui::Window::new(tr("Missing files"))
            .id(egui::Id::new("missing files"))
            .open(&mut open)
            .default_size([760.0, 420.0])
            .show_in(ctx, |ui| {
                ui.label(tr("Relocating keeps a track's cues, beat grid and playlists. Files aren't moved or deleted."));
                ui.horizontal(|ui| {
                    let searching = missing.search.is_some();
                    if ui
                        .add_enabled(!searching && !lost.is_empty(), egui::Button::new(tr("Search in a folder…")))
                        .on_hover_text(tr("Looks for the missing files by name and size in a folder or drive, with everything in it"))
                        .clicked()
                    {
                        search_in = rfd::FileDialog::new().set_title(tr("Folder to search")).pick_folder();
                    }
                    if let Some(search) = &missing.search {
                        ui.spinner();
                        ui.label(fill(tr("{} files looked at"), &[&search.seen.load(Ordering::Relaxed)]));
                        if ui.button(tr("Stop")).clicked() {
                            search.stop.store(true, Ordering::Relaxed);
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(200));
                    }
                });
                ui.separator();
                let mut all = !lost.is_empty() && missing.ticked.len() == lost.len();
                if ui.checkbox(&mut all, fill(tr("All ({})"), &[&lost.len()])).changed() {
                    missing.ticked = if all { lost.iter().map(|l| l.0).collect() } else { HashSet::new() };
                }
                let row_height = 40.0;
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height() - 70.0).rows_in(
                    ui,
                    row_height,
                    lost.len(),
                    |ui, range| {
                        for (id, name, path) in &lost[range] {
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), row_height),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let mut ticked = missing.ticked.contains(id);
                                    if ui.checkbox(&mut ticked, keep!("")).changed() {
                                        if ticked {
                                            missing.ticked.insert(*id);
                                        } else {
                                            missing.ticked.remove(id);
                                        }
                                    }
                                    if ui.button(tr("Choose file…")).clicked() {
                                        choose = Some((*id, path.clone()));
                                    }
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(egui::Label::new(data(name)).truncate());
                                        let (text, color) = match missing.found.get(id) {
                                            Some(f) if f.sure => (format!("→ {}", f.path.display()), GOOD),
                                            Some(f) => (format!("→ ? {}", f.path.display()), super::WARN),
                                            None => (path.display().to_string(), ui.visuals().weak_text_color()),
                                        };
                                        ui.add(egui::Label::new(RichText::new(data(text)).small().color(color)).truncate())
                                            .on_hover_text(data(path.display().to_string()));
                                    });
                                },
                            );
                        }
                    },
                );
                ui.separator();
                ui.horizontal(|ui| {
                    let ready = missing.ticked.iter().filter(|id| missing.found.contains_key(id)).count();
                    relocate = ui
                        .add_enabled(ready > 0, egui::Button::new(fill(tr("Relocate selected ({})"), &[&ready])))
                        .on_hover_text(tr("The ticked tracks a file was found or chosen for"))
                        .clicked();
                    let ticked = missing.ticked.len();
                    remove = ui
                        .add_enabled(ticked > 0, egui::Button::new(fill(tr("Remove selected from collection… ({})"), &[&ticked])))
                        .clicked();
                });
                if let Some(note) = &missing.note {
                    ui.label(note);
                }
            });
        missing.open = open;
        if let Some(folder) = search_in {
            // Another folder: what the last one gave but isn't sure of goes.
            missing.found.retain(|_, f| f.sure);
            missing.note = None;
            self.search_files(ctx, move |lost, stop, seen| {
                match_files(lost, &audio_files(&folder, stop, seen))
            });
        }
        if let Some((id, old)) = choose {
            self.choose_file(ctx, id, old);
        }
        if relocate {
            self.relocate_ticked();
        }
        if remove {
            // Asks first.
            let ids = self.missing_files.ticked.iter().copied().collect();
            self.ask_to_forget(ids);
        }
    }

    /// Asks for a track's file; the others that moved the same way are then
    /// found on their own.
    fn choose_file(&mut self, ctx: &egui::Context, id: u32, old: PathBuf) {
        let name = old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(path) = rfd::FileDialog::new()
            .set_title(fill(tr("Where is {}?"), &[&data(name)]))
            .add_filter(tr("Audio"), &AUDIO_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        self.missing_files.found.insert(id, Found { path: path.clone(), sure: true });
        self.missing_files.ticked.insert(id);
        self.search_files(ctx, move |lost, _, _| moved_alike(lost, &old, &path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_that_are_gone_are_missing() {
        let there = std::env::current_exe().unwrap();
        let gone = there.with_file_name("no such track.mp3");
        let folder = there.parent().unwrap().to_path_buf();
        let files = vec![(1, there), (2, gone), (3, folder), (4, "spotify:track:1".into())];
        assert_eq!(look(files), HashSet::from([2, 3]));
    }

    fn lost(id: u32, path: &str, size: u64) -> Lost {
        Lost { id, path: path.into(), size }
    }

    #[test]
    fn files_are_matched_by_name_size_and_folder() {
        let files = [
            ("/new/House/One.mp3", 100),
            ("/new/Techno/one.MP3", 100),
            ("/new/Two.mp3", 77),
            ("/new/Renamed.mp3", 300),
            ("/new/Same A.wav", 400),
            ("/new/Same B.wav", 400),
        ]
        .map(|(p, size)| (PathBuf::from(p), size));
        let tracks = [
            lost(1, "/old/Techno/One.mp3", 100),
            lost(2, "/old/Two.mp3", 99),
            lost(3, "/old/Three.mp3", 300),
            lost(4, "/old/Four.wav", 400),
            lost(5, "/old/Five.mp3", 0),
            lost(6, "/old/Six.wav", 300),
        ];
        let found = match_files(&tracks, &files);
        let get = |id| found.get(&id).map(|f| (f.path.to_str().unwrap(), f.sure));
        assert_eq!(get(1), Some(("/new/Techno/one.MP3", true)));
        assert_eq!(get(2), Some(("/new/Two.mp3", false)), "another size");
        assert_eq!(get(3), Some(("/new/Renamed.mp3", false)), "another name");
        assert_eq!((get(4), get(5), get(6)), (None, None, None));
    }

    #[test]
    fn one_file_chosen_finds_the_rest_of_its_folder() {
        let root = std::env::temp_dir().join(format!("moved-{}", std::process::id()));
        for (file, text) in [("Music/A/1.mp3", "one"), ("Music/B/2.mp3", "two!"), ("Music/A/x.txt", "")] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let tracks = [
            lost(1, "/old/Music/A/1.mp3", 3),
            lost(2, "/old/Music/B/2.mp3", 4),
            lost(3, "/old/Music/B/3.mp3", 5),
            lost(4, "/elsewhere/Music/B/2.mp3", 4),
        ];
        let found = moved_alike(&tracks, &tracks[0].path, &root.join("Music/A/1.mp3"));
        assert_eq!(found[&2], Found { path: root.join("Music/B/2.mp3"), sure: true });
        assert_eq!(found.len(), 2);
        let (stop, seen) = (AtomicBool::new(false), AtomicUsize::new(0));
        assert_eq!(audio_files(&root, &stop, &seen).len(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
