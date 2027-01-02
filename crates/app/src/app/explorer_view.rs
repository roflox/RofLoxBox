//! The explorer, like rekordbox's: the computer's folders in the sidebar and
//! a folder's audio files in the list, loadable without adding them to the
//! collection.

use crate::gui::{Choices as _, Show as _, ShowOn as _, Worded as _};
use crate::lang::{Msg, Text, data, fill, keep, msg, tr};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use rofloxbox_library::{AUDIO_EXTENSIONS, NodeKind, Place, ScannedFile, read_file};
use crate::gui::{self as egui, RichText, Stroke, Ui};

use super::{RofLoxBoxApp, Focus, Source};
use crate::browser::{Row, TableOptions, sort_rows, track_table};
use crate::widgets::disclosure;

#[derive(Default)]
pub struct ExplorerView {
    /// The EXPLORER section is open in the sidebar.
    pub open: bool,
    /// Folders opened in the tree, and the subfolders read for them.
    expanded: HashSet<PathBuf>,
    subfolders: HashMap<PathBuf, Vec<PathBuf>>,
    /// The folder whose files are listed.
    pub folder: Option<PathBuf>,
    /// Its audio files and those of its subfolders, folder by folder in
    /// name order, as they are found (row ids are positions here).
    files: Vec<ScannedFile>,
    /// Where each file is in `files`.
    positions: HashMap<PathBuf, usize>,
    /// Files still being looked for, then their tags read.
    reading: Option<Receiver<Found>>,
    /// "Add to playlist" asked for the folder shown: the playlist chosen
    /// (`None`: a new one named like the folder).
    adding: Option<Option<u32>>,
}

/// What the background walk of a folder sends.
enum Found {
    /// A file, before its tags are read.
    File(PathBuf),
    /// Its tags.
    Tags(Box<ScannedFile>),
}

/// The most files a folder lists (with its subfolders).
const MOST_FILES: usize = 20_000;

/// Audio files in `folder` and its subfolders (not hidden ones, nor
/// packages such as apps), each folder's files by name before its
/// subfolders'; `found` hears each, and the walk stops when it says no.
fn walk_audio(folder: &Path, found: &mut dyn FnMut(PathBuf) -> bool) {
    let mut stack = vec![folder.to_path_buf()];
    let mut count = 0;
    while let Some(dir) = stack.pop() {
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && !hidden && path.extension().is_none() {
                dirs.push(path);
            } else if kind.is_file() && is_audio(&path) {
                files.push(path);
            }
        }
        files.sort_by_key(|p| name(p).to_lowercase());
        for file in files {
            count += 1;
            if count > MOST_FILES || !found(file) {
                return;
            }
        }
        // Popped in name order.
        dirs.sort_by_key(|p| std::cmp::Reverse(name(p).to_lowercase()));
        stack.extend(dirs);
    }
}

impl ExplorerView {
    pub fn files_get(&self, index: u32) -> Option<&ScannedFile> {
        self.files.get(index as usize)
    }
}

/// Where the tree starts: Music, the home folder and mounted drives.
fn roots() -> Vec<(Text, PathBuf)> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        if home.join("Music").is_dir() {
            roots.push((tr("Music"), home.join("Music")));
        }
        roots.push((tr("Home"), home));
    }
    if cfg!(target_os = "macos") {
        roots.extend(subfolders(Path::new("/Volumes")).into_iter().map(|p| (data(name(&p)), p)));
    } else if cfg!(windows) {
        roots.extend(
            (b'C'..=b'Z')
                .map(|d| PathBuf::from(format!("{}:\\", d as char)))
                .filter(|p| p.is_dir())
                .map(|p| (data(p.display()), p)),
        );
    } else {
        roots.push((keep!("/"), PathBuf::from("/")));
    }
    roots
}

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Visible subfolders of `dir`, by name.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    found.sort_by_key(|p| name(p).to_lowercase());
    found
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// A deck id for a file outside any library: from its path, with the top
/// bit set so it does not look like an export's track id.
pub fn file_id(path: &Path) -> u32 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    (hasher.finish() as u32) | 0x8000_0000
}

impl RofLoxBoxApp {
    /// Shows the audio files of a folder and its subfolders: found, then
    /// their tags read, in the background (given up when another folder is
    /// opened).
    pub(super) fn open_explorer_folder(&mut self, folder: PathBuf) {
        let (tx, rx) = channel();
        let root = folder.clone();
        std::thread::spawn(move || {
            let mut found = Vec::new();
            walk_audio(&root, &mut |path| {
                found.push(path.clone());
                tx.send(Found::File(path)).is_ok()
            });
            for path in found {
                let file = read_file(&path).unwrap_or_else(|_| ScannedFile {
                    title: stem(&path),
                    path: path.clone(),
                    ..ScannedFile::default()
                });
                if tx.send(Found::Tags(Box::new(file))).is_err() {
                    break;
                }
            }
        });
        let view = &mut self.explorer;
        view.files.clear();
        view.positions.clear();
        view.reading = Some(rx);
        view.folder = Some(folder);
        self.selected = None;
        self.set_source(Source::Explorer);
    }

    /// Takes in tags read so far. Call every frame.
    pub(super) fn poll_explorer(&mut self, ctx: &egui::Context) {
        let view = &mut self.explorer;
        let Some(rx) = &view.reading else { return };
        loop {
            match rx.try_recv() {
                // Until its tags arrive, the file's name.
                Ok(Found::File(path)) => {
                    view.positions.insert(path.clone(), view.files.len());
                    view.files.push(ScannedFile {
                        title: stem(&path),
                        path,
                        ..ScannedFile::default()
                    });
                }
                Ok(Found::Tags(file)) => {
                    if let Some(&i) = view.positions.get(&file.path) {
                        view.files[i] = *file;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    view.reading = None;
                    break;
                }
            }
        }
    }

    /// The EXPLORER part of the sidebar.
    pub(super) fn explorer_section(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if disclosure(ui, self.explorer.open).clicked() {
                self.explorer.open = !self.explorer.open;
            }
            ui.label(RichText::new(tr("EXPLORER")).strong()).on_hover_text(
                tr("Load files without adding them"),
            );
        });
        if !self.explorer.open {
            return;
        }
        for (label, path) in roots() {
            self.folder_row(ui, &path, label, 1);
        }
    }

    fn folder_row(&mut self, ui: &mut Ui, path: &Path, label: Text, depth: usize) {
        let expanded = self.explorer.expanded.contains(path);
        let selected =
            self.source == Source::Explorer && self.explorer.folder.as_deref() == Some(path);
        ui.horizontal(|ui| {
            ui.add_space(14.0 * depth as f32 - 14.0);
            if disclosure(ui, expanded).clicked() {
                if expanded {
                    self.explorer.expanded.remove(path);
                } else {
                    // Read again on every opening, so new folders show up.
                    self.explorer.subfolders.insert(path.to_path_buf(), subfolders(path));
                    self.explorer.expanded.insert(path.to_path_buf());
                }
            }
            let response = ui.selectable_label(selected, keep!("🗀 {label}"));
            if response.clicked() {
                self.open_explorer_folder(path.to_path_buf());
                self.focus = Focus::Playlists;
            }
            response.context_menu(|ui| {
                if ui.button(tr("Add to playlist…")).on_hover_text(ADD_HINT.tr()).clicked() {
                    self.open_explorer_folder(path.to_path_buf());
                    self.start_adding_folder();
                    ui.close();
                }
            });
        });
        if !expanded {
            return;
        }
        let children = self.explorer.subfolders.get(path).cloned().unwrap_or_default();
        for child in children {
            self.folder_row(ui, &child, data(name(&child)), depth + 1);
        }
    }

    /// The folders shown in the explorer tree, top to bottom (for browsing
    /// with the keys and the browse knob).
    pub(super) fn explorer_folders(&self) -> Vec<PathBuf> {
        fn walk(view: &ExplorerView, path: &Path, out: &mut Vec<PathBuf>) {
            out.push(path.to_path_buf());
            if view.expanded.contains(path) {
                for child in view.subfolders.get(path).into_iter().flatten() {
                    walk(view, child, out);
                }
            }
        }
        let mut out = Vec::new();
        if self.explorer.open {
            for (_, root) in roots() {
                walk(&self.explorer, &root, &mut out);
            }
        }
        out
    }

    /// The folder's files as list rows; ids are positions in the folder.
    pub(super) fn explorer_rows(&self) -> Vec<Row> {
        let needle = self.search.trim().to_lowercase();
        let mut rows: Vec<Row> = self
            .explorer
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                needle.is_empty()
                    || [&f.title, &f.artist, &f.album, &f.genre, &f.label]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&needle))
            })
            .map(|(i, f)| Row {
                id: i as u32,
                entry: None,
                position: i,
                title: f.title.clone(),
                artist: f.artist.clone(),
                album: f.album.clone(),
                genre: f.genre.clone(),
                label: f.label.clone(),
                bpm: f.bpm,
                key: f
                    .key
                    .as_deref()
                    .map(|k| crate::deck::display_key(k, self.config.prefs.key_notation).into()),
                duration: f.duration,
                year: f.year,
                rating: 0,
                plays: 0,
                added: String::new(),
                bitrate: f.bitrate,
                comment: f.comment.clone(),
                artwork: f.has_artwork.then(|| crate::artwork::Cover::Embedded(f.path.clone())),
                preview: Some(crate::preview::Source { audio: f.path.clone(), analysis: None }),
                cues: None,
                track_number: f.track_number,
                path: f.path.clone(),
                size: f.file_size,
                sample_rate: f.sample_rate,
                ..Row::default()
            })
            .collect();
        sort_rows(&mut rows, self.config.sort);
        rows
    }

    /// Loads a file of the folder shown: as its collection track when the
    /// collection has it (grid, cues), otherwise as a plain file.
    pub(super) fn load_from_explorer(&mut self, index: u32, deck: usize, ctx: &egui::Context) {
        let Some(file) = self.explorer.files.get(index as usize).cloned() else { return };
        // Tags not read yet (just opened folder): read this one now.
        let file = if self.explorer.reading.is_some() {
            read_file(&file.path).unwrap_or(file)
        } else {
            file
        };
        if let Some(id) = self.collection.tracks.iter().find(|t| t.path == file.path).map(|t| t.id)
        {
            self.load_from_collection(id, deck, ctx);
            return;
        }
        if self.load_blocked(deck) {
            return;
        }
        let id = file_id(&file.path);
        self.mark_double(deck, id, false);
        self.decks[deck].start_load_path(id, &file, ctx);
    }

    /// The folder's files: search, load buttons and the list.
    pub(super) fn explorer_list(&mut self, ui: &mut Ui, stroke: Stroke, ctx: &egui::Context) {
        let Some(folder) = self.explorer.folder.clone() else {
            ui.label(tr("Choose a folder in EXPLORER."));
            return;
        };
        let shown = self.library_decks();
        let mut load = None;
        ui.horizontal(|ui| {
            ui.label(keep!("🔍"));
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .worded(tr("Search title, artist, album, genre, label"))
                    .desired_width(320.0),
            );
            if let Some(id) = self.selected {
                ui.separator();
                for &deck in &shown {
                    if ui.button(fill(tr("Load to deck {}"), &[&(deck + 1)])).clicked() {
                        load = Some((id, deck));
                    }
                }
            }
            ui.separator();
            if ui.button(tr("Add to playlist…")).on_hover_text(ADD_HINT.tr()).clicked() {
                self.start_adding_folder();
            }
            if ui
                .button(tr("Add folder to collection"))
                .on_hover_text(tr("Add with subfolders, kept scanned"))
                .clicked()
            {
                self.add_music(vec![folder.clone()]);
            }
            if self.explorer.reading.is_some() {
                ui.spinner();
            }
        });
        ui.label(RichText::new(data(folder.display().to_string())).small().weak());
        let rows = self.explorer_rows();
        if rows.is_empty() {
            ui.add_space(20.0);
            ui.label(tr("No audio files in this folder."));
        }
        // Deck markers: which row each deck plays.
        let loaded: Vec<Option<u32>> = self
            .decks
            .iter()
            .map(|d| {
                let id =
                    d.track.as_ref().filter(|t| !t.from_collection && t.usb_root.is_none())?.id;
                self.explorer.files.iter().position(|f| file_id(&f.path) == id).map(|i| i as u32)
            })
            .collect();
        let free = self.free_deck(&loaded);
        let options = TableOptions {
            selected: self.selected,
            selected_position: None,
            reveal_position: self.range_end(),
            reveal_selected: std::mem::take(&mut self.reveal_selected),
            loaded: &loaded,
            played: &self.played_files,
            draggable: true,
            marked: &self.marked,
            editable_rating: false,
            reorder: None,
            compatible_with: self.compatible_key(),
        };
        let selection = self.selected_ids();
        let group = |row: &Row| {
            if self.marked.contains(&row.position) { selection.clone() } else { vec![row.id] }
        };
        let mut add: Option<Vec<u32>> = None;
        let output = egui::Frame::new()
            .stroke(stroke)
            .show_in(ui, |ui| {
                track_table(
                    ui,
                    &rows,
                    &mut self.config.columns,
                    &mut self.config.sort,
                    &options,
                    &mut |ui, row| {
                        for &deck in &shown {
                            if ui.button(fill(tr("Load to deck {}"), &[&(deck + 1)])).clicked() {
                                load = Some((row.id, deck));
                                ui.close();
                            }
                        }
                        ui.separator();
                        let ids = group(row);
                        let label = match ids.len() {
                            1 => tr("Add to collection"),
                            n => crate::lang::fill(tr("Add {} tracks to collection"), &[&n]),
                        };
                        if ui.button(label).clicked() {
                            add = Some(ids);
                            ui.close();
                        }
                    },
                )
            })
            .inner;
        if output.layout_changed {
            self.config.save();
        }
        if let Some((id, position)) = output.clicked {
            self.click_track(id, position, output.modifiers);
        }
        if let Some((id, position)) = output.drag_started {
            self.start_track_drag(ui.ctx(), id, position);
        }
        if let (Some(id), Some(deck)) = (output.double_clicked, free) {
            load = Some((id, deck));
        }
        if let Some(indices) = add {
            let paths: Vec<PathBuf> = indices
                .iter()
                .filter_map(|&i| self.explorer.files_get(i).map(|f| f.path.clone()))
                .collect();
            self.add_music(paths);
        }
        if let Some((id, deck)) = load {
            self.selected = Some(id);
            self.load_from_explorer(id, deck, ctx);
        }
    }

    /// Opens "Add to playlist" for the folder shown, with the playlist of
    /// the folder's name chosen if there is one.
    fn start_adding_folder(&mut self) {
        let Some(folder) = &self.explorer.folder else { return };
        let wanted = name(folder);
        let same = self.collection.tree().into_iter().find(|(_, n)| {
            n.kind == NodeKind::Playlist && n.name.trim().eq_ignore_ascii_case(wanted.trim())
        });
        self.explorer.adding = Some(same.map(|(_, n)| n.id));
    }

    /// The folder's files that aren't in `playlist` yet (all of them for a
    /// new one).
    fn folder_files_missing_from(&self, playlist: Option<u32>) -> Vec<PathBuf> {
        let inside: HashSet<&Path> = playlist
            .and_then(|id| self.collection.node(id))
            .map(|node| {
                node.tracks
                    .iter()
                    .filter_map(|&t| self.collection.track(t))
                    .map(|t| t.path.as_path())
                    .collect()
            })
            .unwrap_or_default();
        self.explorer
            .files
            .iter()
            .map(|f| f.path.clone())
            .filter(|p| !inside.contains(p.as_path()))
            .collect()
    }

    /// "Add to playlist": the folder's tracks not in the chosen playlist
    /// yet go into it.
    pub(super) fn add_folder_dialog(&mut self, ctx: &egui::Context) {
        let Some(chosen) = self.explorer.adding else { return };
        let Some(folder) = self.explorer.folder.clone() else {
            self.explorer.adding = None;
            return;
        };
        let folder_name = name(&folder);
        // Every playlist, with the folders it's in.
        let playlists: Vec<(u32, String)> = self
            .collection
            .tree()
            .into_iter()
            .filter(|(_, n)| n.kind == NodeKind::Playlist)
            .map(|(_, n)| {
                let mut label = n.name.clone();
                let mut parent = n.parent;
                while let Some(p) = parent.and_then(|p| self.collection.node(p)) {
                    label = format!("{} / {label}", p.name);
                    parent = p.parent;
                }
                (n.id, label)
            })
            .collect();
        let new_label = crate::lang::fill(tr("New playlist \"{}\""), &[&data(&folder_name)]);
        let label_of = |id: Option<u32>| match id {
            None => new_label.clone(),
            Some(id) => data(playlists
                .iter()
                .find(|(p, _)| *p == id)
                .map_or_else(String::new, |(_, l)| l.clone())),
        };
        let missing = self.folder_files_missing_from(chosen);
        let total = self.explorer.files.len();
        let (mut choice, mut answer) = (chosen, None);
        egui::Window::new(fill(tr("Add \"{}\" to a playlist"), &[&data(&folder_name)]))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show_in(ctx, |ui| {
                egui::ComboBox::from_label(tr("Playlist"))
                    .worded(label_of(choice))
                    .width(320.0)
                    .choices(ui, |ui| {
                        ui.selectable_value(&mut choice, None, &new_label);
                        for (id, label) in &playlists {
                            ui.selectable_value(&mut choice, Some(*id), data(label));
                        }
                    });
                ui.label(match (missing.len(), total) {
                    (_, 0) => tr("There are no audio files in this folder."),
                    (0, n) => crate::lang::fill(tr("All {} tracks are in it already."), &[&n]),
                    (m, n) if m == n => crate::lang::fill(tr("None of the {} tracks are in it yet."), &[&n]),
                    (m, n) => crate::lang::fill(tr("{} of the {} tracks aren't in it yet."), &[&m, &n]),
                });
                ui.label(
                    RichText::new(tr("Only this folder's files, not its subfolders.")).small().weak(),
                );
                ui.horizontal(|ui| {
                    let add = crate::lang::fill(tr("Add {} track(s)"), &[&missing.len()]);
                    if ui.add_enabled(!missing.is_empty(), egui::Button::new(add)).clicked() {
                        answer = Some(true);
                    }
                    if ui.button(tr("Cancel")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        answer = Some(false);
                    }
                });
            });
        self.explorer.adding = Some(choice);
        match answer {
            Some(true) => {
                self.explorer.adding = None;
                let playlist = choice.unwrap_or_else(|| {
                    let first = self.collection.tree().first().map(|(_, n)| n.id);
                    let id = self.collection.create(&folder_name, NodeKind::Playlist, None);
                    if let Some(first) = first {
                        self.collection.move_nodes(&[id], Place::Before(first));
                    }
                    id
                });
                let count = missing.len();
                self.add_files_to_playlist(missing, playlist, None);
                let name =
                    self.collection.node(playlist).map_or_else(String::new, |n| n.name.clone());
                self.status = Some(fill(tr("Adding {} track(s) to {}"), &[&count, &data(name)]));
            }
            Some(false) => self.explorer.adding = None,
            None => {}
        }
    }
}

const ADD_HINT: Msg = msg("Adds this folder's tracks that aren't in a playlist yet to it \
                        (the playlist named like the folder, if there is one)");
