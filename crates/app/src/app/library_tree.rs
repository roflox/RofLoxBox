//! The library sidebar: one tree with the collection and every opened
//! rekordbox export (USB sticks are found and dropped as they come and go).

use crate::gui::{Show as _, ShowOn as _};
use crate::lang::{data, fill, keep, tr};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::gui::{self as egui, RichText, ScrollArea, Ui};

use super::{RofLoxBoxApp, Focus, Source};
use crate::library::{UsbLibrary, eject, find_exports};
use crate::usb_export::{ExportRequest, UsbExport};
use crate::usb_import::{ImportRequest, UsbImport, default_destination, playlist_track_ids};
use crate::widgets::disclosure;
use rofloxbox_formats::pdb::{PlaylistKind, PlaylistNode};

/// How often mounted drives are checked for exports.
const USB_CHECK_EVERY: Duration = Duration::from_secs(2);

/// A place in the tree the browse knob can select.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum TreeEntry {
    /// The collection: everything (`None`) or a playlist.
    Collection(Option<u32>),
    /// An export: all its tracks (`None`) or a playlist (index).
    Usb(PathBuf, Option<usize>),
    /// A folder in the explorer.
    Folder(PathBuf),
}

/// A drive being ejected in the background.
pub(super) struct Ejecting {
    root: PathBuf,
    done: mpsc::Receiver<anyhow::Result<()>>,
}

/// An export being imported into the collection.
pub(super) struct Importing {
    root: PathBuf,
    /// The collection folder its playlists go into.
    folder: String,
    /// Rebuild that folder (whole export) or add to it (one playlist).
    replace: bool,
    job: UsbImport,
}

/// Tracks no playlist uses, waiting for the user to confirm their removal.
pub(super) struct Cleanup {
    root: PathBuf,
    ids: Vec<u32>,
    bytes: u64,
}

/// Unused tracks being removed: (export root, removed tracks and bytes).
pub(super) struct Cleaning {
    root: PathBuf,
    done: mpsc::Receiver<anyhow::Result<(usize, u64)>>,
}

/// A collection playlist being exported to a stick.
pub(super) struct Exporting {
    root: PathBuf,
    playlist: String,
    job: UsbExport,
}

/// A change to an export's playlists.
pub(super) enum UsbEdit {
    Create {
        parent: Option<u32>,
        folder: bool,
    },
    Rename(u32, String),
    Delete(u32),
    AddTracks(u32, Vec<u32>),
    /// Playlist, position (from 0).
    RemoveEntry(u32, usize),
}

/// Sidebar state that is not per export.
pub(super) struct LibraryTree {
    pub(super) collection_open: bool,
    /// A stick playlist being renamed: (export root, playlist id, name).
    renaming: Option<(PathBuf, u32, String)>,
    checked: Instant,
    ejecting: Option<Ejecting>,
    importing: Option<Importing>,
    exporting: Option<Exporting>,
    cleanup: Option<Cleanup>,
    cleaning: Option<Cleaning>,
    /// Tracks dropped on another library's playlist, on their way.
    pub(super) transfer: Option<super::transfer::Transfer>,
}

impl Default for LibraryTree {
    fn default() -> Self {
        Self {
            collection_open: true,
            renaming: None,
            checked: Instant::now(),
            ejecting: None,
            importing: None,
            exporting: None,
            cleanup: None,
            cleaning: None,
            transfer: None,
        }
    }
}

impl RofLoxBoxApp {
    /// The export selected in the tree.
    pub(super) fn usb(&self) -> Option<&UsbLibrary> {
        match &self.source {
            Source::Usb(root) => self.libraries.iter().find(|l| &l.root == root),
            Source::Collection | Source::Explorer => None,
        }
    }

    fn usb_mut(&mut self, root: &Path) -> Option<&mut UsbLibrary> {
        self.libraries.iter_mut().find(|l| l.root == root)
    }

    /// Opens an export (once) and, with `select`, shows it.
    pub(super) fn open_usb(&mut self, root: PathBuf, select: bool) {
        if !self.libraries.iter().any(|l| l.root == root) {
            match UsbLibrary::open(&root) {
                Ok(library) => {
                    self.libraries.push(library);
                    self.library_error = None;
                }
                Err(err) => {
                    self.library_error = Some(crate::lang::why(&err));
                    return;
                }
            }
        }
        if select {
            self.set_source(Source::Usb(root));
        }
    }

    /// Drops an export from the tree; its loaded tracks keep playing.
    fn close_usb(&mut self, root: &Path) {
        self.libraries.retain(|l| l.root != root);
        if matches!(&self.source, Source::Usb(r) if r == root) {
            let next = self.libraries.first().map(|l| l.root.clone());
            self.set_source(next.map_or(Source::Collection, Source::Usb));
        }
    }

    /// Whether an export, a copy or a cleanup writes to a stick's database.
    pub(super) fn writing_to_stick(&self) -> bool {
        let tree = &self.tree;
        tree.exporting.is_some() || tree.cleaning.is_some() || tree.transfer.is_some()
    }

    /// Adds exports on newly mounted drives, drops those of removed ones,
    /// and finishes an eject. Call every frame.
    pub(super) fn poll_usb(&mut self, ctx: &egui::Context) {
        self.poll_import(ctx);
        self.poll_export(ctx);
        self.poll_transfer(ctx);
        self.poll_cleaning(ctx);
        self.poll_stick_saving(ctx);
        if let Some(ejecting) = &self.tree.ejecting
            && let Ok(result) = ejecting.done.try_recv()
        {
            let root = ejecting.root.clone();
            self.tree.ejecting = None;
            match result {
                Ok(()) => {
                    self.status = Some(fill(tr("{} ejected: safe to remove"), &[&data(volume_name(&root))]));
                    self.close_usb(&root);
                }
                Err(err) => self.library_error = Some(crate::lang::fill(tr("Could not eject: {}"), &[&crate::lang::why(&err)])),
            }
        }
        if self.tree.checked.elapsed() < USB_CHECK_EVERY {
            ctx.request_repaint_after(USB_CHECK_EVERY);
            return;
        }
        self.tree.checked = Instant::now();
        let found = find_exports();
        let gone: Vec<PathBuf> = self
            .libraries
            .iter()
            .filter(|l| l.removable && !found.contains(&l.root))
            .map(|l| l.root.clone())
            .collect();
        for root in gone {
            self.close_usb(&root);
        }
        let ejecting = self.tree.ejecting.as_ref().map(|e| e.root.clone());
        for root in found {
            if Some(&root) != ejecting.as_ref() && !self.libraries.iter().any(|l| l.root == root) {
                // Show a stick plugged in while nothing else is to browse.
                let select = self.libraries.is_empty() && self.collection.tracks.is_empty();
                self.open_usb(root, select);
            }
        }
        ctx.request_repaint_after(USB_CHECK_EVERY);
    }

    /// Ejects a drive in the background; decks keep playing what they have
    /// loaded (the audio is in memory).
    /// Copies an export's music and analysis to this computer and adds its
    /// tracks and playlists (all, or the playlist or folder at row
    /// `playlist`) to the collection, in the background.
    fn start_import(&mut self, root: &Path, playlist: Option<usize>) {
        if self.tree.importing.is_some() {
            self.status = Some(tr("An import is running already."));
            return;
        }
        self.finish_stick_saving(Some(root));
        let Some(library) = self.libraries.iter().find(|l| l.root == root) else { return };
        let name = library.name();
        let all = &library.library;
        let (playlists, tracks, replace) = match playlist {
            None => (all.playlists.clone(), all.tracks.clone(), true),
            Some(row) => {
                let Some(node) = nth_node(&all.playlists, row, &mut 0) else { return };
                let mut ids = Vec::new();
                playlist_track_ids(std::slice::from_ref(node), &mut ids);
                let tracks = ids.iter().filter_map(|id| all.track(*id).cloned()).collect();
                (vec![node.clone()], tracks, false)
            }
        };
        let request = ImportRequest {
            root: root.to_path_buf(),
            destination: default_destination().join(&name),
            tracks,
            playlists,
        };
        self.tree.importing = Some(Importing {
            root: root.to_path_buf(),
            folder: format!("USB {name}"),
            replace,
            job: UsbImport::start(request),
        });
    }

    /// Puts a collection playlist on a stick (or in a folder, which gets a
    /// new export), in the background.
    pub(super) fn start_export(&mut self, playlist: u32, root: PathBuf) {
        if self.tree.exporting.is_some() {
            self.status = Some(tr("An export is running already."));
            return;
        }
        let Some(node) = self.collection.node(playlist) else { return };
        let tracks =
            node.tracks.iter().filter_map(|id| self.collection.track(*id).cloned()).collect();
        let request = ExportRequest {
            add_to: None,
            root: root.clone(),
            playlist: node.name.clone(),
            tracks,
            key_notation: self.config.prefs.key_notation,
            analysis: self.config.prefs.analysis,
            own_phrases: !self.config.prefs.file_sections,
        };
        let name = node.name.clone();
        self.status = Some(fill(tr("Exporting {} to {}…"), &[&data(&name), &data(volume_name(&root))]));
        self.finish_stick_saving(Some(&root));
        self.tree.exporting =
            Some(Exporting { root, playlist: name, job: UsbExport::start(request) });
    }

    /// Asks to remove the tracks no playlist on the stick uses.
    fn ask_cleanup(&mut self, root: &Path) {
        let Some(library) = self.libraries.iter().find(|l| l.root == root) else { return };
        let used: std::collections::HashSet<u32> = library
            .playlists
            .iter()
            .filter_map(|r| r.track_ids.as_ref())
            .flatten()
            .copied()
            .collect();
        let unused: Vec<&rofloxbox_formats::pdb::LibraryTrack> =
            library.library.tracks.iter().filter(|t| !used.contains(&t.track.id)).collect();
        if unused.is_empty() {
            self.status = Some(fill(tr("Every track on {} is in a playlist."), &[&data(library.name())]));
            return;
        }
        let bytes = unused.iter().map(|t| u64::from(t.track.file_size)).sum();
        let ids = unused.iter().map(|t| t.track.id).collect();
        self.tree.cleanup = Some(Cleanup { root: root.to_path_buf(), ids, bytes });
    }

    /// The confirmation for removing unused tracks.
    pub(super) fn cleanup_dialog(&mut self, ctx: &egui::Context) {
        let Some(cleanup) = &self.tree.cleanup else { return };
        let name = volume_name(&cleanup.root);
        let (mut confirm, mut cancel) = (false, false);
        egui::Window::new(fill(tr("Remove unused tracks from {}?"), &[&data(&name)]))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show_in(ctx, |ui| {
                ui.label(fill(tr("{} track(s) ({} GB) are not in any playlist on this stick."), &[&cleanup.ids.len(), &keep!("{:.1}", cleanup.bytes as f64 / 1e9)]));
                ui.label(
                    tr("Their music and analysis files are deleted from the stick. This cannot be undone; the stick's database is backed up first."),
                );
                ui.horizontal(|ui| {
                    let delete = egui::Button::new(RichText::new(tr("Delete")).color(egui::Color32::WHITE))
                        .fill(egui::Color32::from_rgb(170, 40, 40));
                    confirm = ui.add(delete).clicked();
                    cancel = ui.button(tr("Cancel")).clicked();
                });
            });
        if cancel {
            self.tree.cleanup = None;
        }
        if confirm && let Some(cleanup) = self.tree.cleanup.take() {
            self.finish_stick_saving(Some(&cleanup.root));
            let (tx, done) = mpsc::channel();
            let root = cleanup.root.clone();
            std::thread::spawn(move || {
                let _ = tx.send(remove_unused(&root, &cleanup.ids));
            });
            self.status = Some(fill(tr("Removing unused tracks from {}…"), &[&data(&name)]));
            self.tree.cleaning = Some(Cleaning { root: cleanup.root, done });
        }
    }

    /// Finishes removing unused tracks: the stick's library is read again.
    fn poll_cleaning(&mut self, ctx: &egui::Context) {
        let Some(cleaning) = &self.tree.cleaning else { return };
        let Ok(result) = cleaning.done.try_recv() else {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        };
        let root = cleaning.root.clone();
        self.tree.cleaning = None;
        let open = self.libraries.iter().find(|l| l.root == root).map(|l| l.open);
        self.libraries.retain(|l| l.root != root);
        self.open_usb(root.clone(), false);
        if let Some(open) = open
            && let Some(library) = self.usb_mut(&root)
        {
            library.open = open;
        }
        self.status = Some(match result {
            Ok((tracks, bytes)) => crate::lang::fill(tr("Removed {} unused track(s) from {}, {} GB freed."), &[&tracks, &data(volume_name(&root)), &keep!("{:.1}", bytes as f64 / 1e9)]),
            Err(err) => crate::lang::fill(tr("Removing unused tracks: {}"), &[&crate::lang::why(&err)]),
        });
    }

    /// Finishes an export: the stick's library is read again.
    fn poll_export(&mut self, ctx: &egui::Context) {
        let Some(exporting) = &self.tree.exporting else { return };
        let Some(result) = exporting.job.finished() else {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        };
        let Some(exporting) = self.tree.exporting.take() else { return };
        let root = exporting.root;
        match result {
            Ok(done) => {
                self.libraries.retain(|l| l.root != root);
                self.open_usb(root.clone(), false);
                let one_library =
                    self.libraries.iter().any(|l| l.root == root && l.has_one_library());
                let mut text = crate::lang::fill(tr("Exported {} to {}: {} track(s) copied{}."), &[&data(&exporting.playlist), &data(volume_name(&root)), &done.added, &(if done.replaced { tr(", playlist replaced") } else { keep!("") })]);
                if done.missing > 0 {
                    text += crate::lang::fill(tr(" {} track(s) were missing on this computer."), &[&done.missing]);
                }
                if one_library {
                    text += tr(" Its OneLibrary still has the old playlists: in rekordbox, right-click the stick and choose Convert to OneLibrary.");
                }
                self.status = Some(text);
            }
            Err(err) => self.status = Some(fill(tr("Export stopped: {}"), &[&crate::lang::why(&err)])),
        }
    }

    /// Merges a finished import into the collection.
    fn poll_import(&mut self, ctx: &egui::Context) {
        let Some(importing) = &self.tree.importing else { return };
        let Some(result) = importing.job.finished() else {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        };
        let Some(importing) = self.tree.importing.take() else { return };
        match result {
            Ok(imported) => {
                let summary = self.collection.import_into(
                    imported.library,
                    &importing.folder,
                    importing.replace,
                );
                let missing = if imported.missing > 0 {
                    crate::lang::fill(tr(" {} track(s) were not on the stick."), &[&imported.missing])
                } else {
                    data(String::new())
                };
                self.status = Some(fill(tr("Imported {} new and {} known track(s) and {} playlist(s) into the collection folder {}; the music is in {}.{}"), &[&summary.added, &summary.updated, &summary.playlists, &data(&importing.folder), &default_destination().display(), &missing]));
                self.tree.collection_open = true;
            }
            Err(err) => self.status = Some(fill(tr("Import stopped: {}"), &[&crate::lang::why(&err)])),
        }
    }

    /// Changes the playlists of an export in its `export.pdb` (backed up
    /// before the first change) and reads it again.
    pub(super) fn edit_usb(&mut self, root: &Path, edit: UsbEdit) {
        self.before_stick_load(root);
        let Some(library) = self.libraries.iter().find(|l| l.root == root) else { return };
        let pdb = library.pdb_path();
        let one_library = library.has_one_library();
        let selected = library.playlist.and_then(|i| library.playlists.get(i)).map(|r| r.id);
        // A folder something new goes into opens, so it shows.
        let opened = match &edit {
            UsbEdit::Create { parent, .. } => *parent,
            _ => None,
        };
        let closed: Vec<u32> = library
            .collapsed
            .iter()
            .filter_map(|&i| library.playlists.get(i))
            .map(|r| r.id)
            .filter(|&id| Some(id) != opened)
            .collect();
        let result = rofloxbox_formats::pdb::edit_playlists(&pdb, |t| match edit {
            UsbEdit::Create { parent, folder } => {
                let name = if folder { tr("New folder") } else { tr("New playlist") };
                Some((t.create(&name, folder, parent), name))
            }
            UsbEdit::Rename(id, name) => {
                t.rename(id, &name);
                None
            }
            UsbEdit::Delete(id) => {
                t.delete(id);
                None
            }
            UsbEdit::AddTracks(id, tracks) => {
                t.add_tracks(id, &tracks);
                None
            }
            UsbEdit::RemoveEntry(id, position) => {
                t.remove_entry(id, position);
                None
            }
        });
        let created = match result {
            Ok(created) => created,
            Err(err) => {
                self.library_error = Some(crate::lang::fill(tr("Changing the stick's playlists: {}"), &[&crate::lang::why(&err.into())]));
                return;
            }
        };
        // Read it again, keeping how the section looked.
        match UsbLibrary::open(root) {
            Ok(mut fresh) => {
                if let Some(old) = self.libraries.iter_mut().find(|l| l.root == root) {
                    fresh.open = old.open;
                    fresh.playlist =
                        selected.and_then(|id| fresh.playlists.iter().position(|r| r.id == id));
                    fresh.collapsed = (0..fresh.playlists.len())
                        .filter(|&i| closed.contains(&fresh.playlists[i].id))
                        .collect();
                    *old = fresh;
                }
            }
            Err(err) => self.library_error = Some(crate::lang::why(&err)),
        }
        if let Some((id, name)) = created {
            self.tree.renaming = Some((root.to_path_buf(), id, name.clone().into()));
        }
        if one_library {
            self.status = Some(
                tr("Changed the stick's device library. Its OneLibrary still has the old playlists: \
                 in rekordbox, right-click the stick and choose Convert to OneLibrary."),
            );
        }
    }

    fn start_eject(&mut self, root: PathBuf) {
        if self.tree.importing.as_ref().is_some_and(|i| i.root == root)
            || self.writing_to_stick()
        {
            self.status = Some(tr("Wait for the import or export to finish, then eject."));
            return;
        }
        if self.decks.iter().any(|d| d.is_settling()) {
            self.status = Some(tr("Wait for the track to finish loading, then eject."));
            return;
        }
        if !self.finish_stick_saving(Some(&root)) {
            // Says what wasn't saved; ejecting again leaves it.
            self.drop_failed_stick_edits(Some(&root));
            return;
        }
        let (tx, done) = mpsc::channel();
        let path = root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(eject(&path));
        });
        self.status = Some(fill(tr("Ejecting {}…"), &[&data(volume_name(&root))]));
        self.tree.ejecting = Some(Ejecting { root, done });
    }

    /// Everything the browse knob steps through, in the order shown: "all
    /// tracks", folders and playlists of open sections, except what is
    /// inside closed folders.
    pub(super) fn tree_entries(&self) -> Vec<TreeEntry> {
        let mut entries = Vec::new();
        if self.tree.collection_open {
            entries.extend(self.collection_browse_entries().into_iter().map(TreeEntry::Collection));
        }
        for library in self.libraries.iter().filter(|l| l.open) {
            entries.push(TreeEntry::Usb(library.root.clone(), None));
            let rows = library.playlists.iter().enumerate();
            let shown = crate::library::rows_on_show(
                rows.map(|(i, row)| (row.depth, library.collapsed.contains(&i))),
            );
            entries.extend(
                shown.into_iter().map(|i| TreeEntry::Usb(library.root.clone(), Some(i))),
            );
        }
        entries.extend(self.explorer_folders().into_iter().map(TreeEntry::Folder));
        entries
    }

    /// The tree entry shown in the list.
    pub(super) fn current_entry(&self) -> TreeEntry {
        match &self.source {
            Source::Collection => TreeEntry::Collection(self.collection_view.node),
            Source::Usb(root) => TreeEntry::Usb(root.clone(), self.usb().and_then(|l| l.playlist)),
            Source::Explorer => {
                self.explorer.folder.clone().map_or(TreeEntry::Collection(None), TreeEntry::Folder)
            }
        }
    }

    /// Where the browse knob is among `entries`: at the one shown in the
    /// list, or at the closed folder it is in.
    pub(super) fn place_in_tree(&self, entries: &[TreeEntry]) -> Option<usize> {
        let mut entry = self.current_entry();
        loop {
            if let Some(i) = entries.iter().position(|e| *e == entry) {
                return Some(i);
            }
            entry = match entry {
                TreeEntry::Collection(Some(id)) => {
                    TreeEntry::Collection(Some(self.collection.node(id)?.parent?))
                }
                TreeEntry::Usb(root, Some(i)) => {
                    let rows = &self.libraries.iter().find(|l| l.root == root)?.playlists;
                    let depth = rows.get(i)?.depth;
                    let folder = rows[..i].iter().rposition(|r| r.depth < depth)?;
                    TreeEntry::Usb(root, Some(folder))
                }
                _ => return None,
            };
        }
    }

    /// Opens or closes the folder selected in the tree; `false` when what
    /// is selected is no folder.
    pub(super) fn toggle_selected_folder(&mut self) -> bool {
        match self.current_entry() {
            TreeEntry::Collection(Some(id)) => self.toggle_collection_folder(id),
            TreeEntry::Usb(root, Some(i)) => {
                let Some(library) = self.usb_mut(&root) else { return false };
                if library.playlists.get(i).is_none_or(|row| row.track_ids.is_some()) {
                    return false;
                }
                if !library.collapsed.remove(&i) {
                    library.collapsed.insert(i);
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn select_entry(&mut self, entry: TreeEntry) {
        self.marked.clear();
        match entry {
            TreeEntry::Collection(node) => {
                self.set_source(Source::Collection);
                self.collection_view.node = node;
                self.missing_files.only = false;
            }
            TreeEntry::Usb(root, playlist) => {
                if let Some(library) = self.usb_mut(&root) {
                    library.playlist = playlist;
                }
                self.set_source(Source::Usb(root));
            }
            TreeEntry::Folder(folder) => self.open_explorer_folder(folder),
        }
    }

    /// The sidebar: the collection, then each export.
    pub(super) fn library_sidebar(&mut self, ui: &mut Ui) {
        if let Some(err) = &self.library_error {
            ui.colored_label(super::WARN, err);
        }
        // The library in a window of its own, or back in the main one.
        let detached = self.config.library_detached;
        let (label, hover) = if detached {
            (tr("Back to the main window"), tr("Put the library back under the decks"))
        } else {
            (tr("Open in its own window"), tr("The library in a window of its own (for another screen)"))
        };
        ui.horizontal(|ui| {
            if self.config.back_to_back {
                // Whose controller works this half.
                let sides = self.config.library_sides;
                let djs: Vec<String> = (0..sides.len())
                    .filter(|&dj| sides[dj] == self.library_side)
                    .map(|dj| (dj + 1).to_string())
                    .collect();
                if !djs.is_empty() {
                    ui.label(RichText::new(keep!("DJ {}", djs.join(" + "))).strong());
                }
                if self.library_side > 0 {
                    return; // one button for both
                }
            }
            if ui.small_button(label).on_hover_text(hover).clicked() {
                self.config.library_detached = !detached;
                self.config.save();
            }
        });
        let tree = ScrollArea::vertical()
            .id_salt("library tree")
            .auto_shrink([false, false])
            .min_scrolled_height(40.0);
        tree.show_in(ui, |ui| {
            ui.set_width(if self.config.back_to_back { 180.0 } else { 230.0 });
            crate::widgets::scroll_while_dragging(ui);
            self.collection_section(ui);
            let roots: Vec<PathBuf> = self.libraries.iter().map(|l| l.root.clone()).collect();
            for root in roots {
                ui.add_space(4.0);
                self.usb_section(ui, &root);
            }
            ui.add_space(4.0);
            self.explorer_section(ui);
            ui.add_space(6.0);
            if ui
                .small_button(tr("Open export folder…"))
                .on_hover_text(tr("A folder with a PIONEER folder"))
                .clicked()
                && let Some(root) = rfd::FileDialog::new()
                    .set_title(tr("Choose the root of a rekordbox USB export"))
                    .pick_folder()
            {
                self.open_usb(root, true);
            }
        });
    }

    fn collection_section(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if disclosure(ui, self.tree.collection_open).clicked() {
                self.tree.collection_open = !self.tree.collection_open;
            }
            ui.label(RichText::new(tr("COLLECTION")).strong());
            ui.menu_button(keep!("…"), |ui| self.collection_tools(ui))
                .response
                .on_hover_text(tr("Add music, import, new playlist"));
            // How the playlists show; their own order stays as arranged.
            let by_name = self.config.playlists_by_name;
            let (label, hint) = if by_name {
                (keep!("A–Z"), tr("Playlists by name (folders first). Click: in their own order again"))
            } else {
                (tr("Own"), tr("Playlists in their own order (drag them to rearrange). Click: by name"))
            };
            if ui.small_button(label).on_hover_text(hint).clicked() {
                self.config.playlists_by_name = !by_name;
                self.config.save();
            }
        });
        self.collection_status(ui);
        if !self.tree.collection_open {
            return;
        }
        let everything = self.source == Source::Collection && self.collection_view.node.is_none();
        let selected = everything && !self.missing_files.only;
        let all = crate::lang::fill(tr("All tracks ({})"), &[&self.collection.tracks.len()]);
        let row = ui.horizontal(|ui| {
            ui.add_space(14.0);
            let response = ui
                .selectable_label(selected, all)
                .on_hover_text(tr("Playlists and folders dropped here go to the top level"));
            if selected && self.reveal_playlist {
                response.scroll_to_me(Some(egui::Align::Center));
            }
            if response.clicked() {
                self.clear_picked();
                self.select_entry(TreeEntry::Collection(None));
                self.focus = Focus::Playlists;
            }
        });
        let rect = row.response.rect.with_max_x(ui.max_rect().right());
        self.top_level_drop_target(ui, rect);
        self.missing_files_row(ui, everything && self.missing_files.only);
        self.collection_tree_rows(ui);
    }

    fn usb_section(&mut self, ui: &mut Ui, root: &Path) {
        let Some(library) = self.libraries.iter().find(|l| l.root == root) else { return };
        let (open, removable, name) = (library.open, library.removable, library.name());
        let mut import: Option<Option<usize>> = None;
        let mut header_edit = None;
        let mut cleanup = false;
        let ejecting = self.tree.ejecting.as_ref().is_some_and(|e| e.root == root);
        let mut toggle_open = false;
        let mut action = None;
        ui.horizontal(|ui| {
            if disclosure(ui, open).clicked() {
                toggle_open = true;
            }
            let kind = if removable { "USB" } else { "EXPORT" };
            ui.label(RichText::new(keep!("{kind}  {name}")).strong())
                .on_hover_text(data(root.display().to_string()));
            ui.menu_button(keep!("…"), |ui| {
                if ui.button(tr("New playlist")).clicked() {
                    header_edit = Some(UsbEdit::Create { parent: None, folder: false });
                    ui.close();
                }
                if ui.button(tr("New folder")).clicked() {
                    header_edit = Some(UsbEdit::Create { parent: None, folder: true });
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("Remove tracks not in any playlist…")).clicked() {
                    cleanup = true;
                    ui.close();
                }
            })
            .response
            .on_hover_text(tr("New playlist or folder on the stick"));
            let importing = self.tree.importing.as_ref().is_some_and(|i| i.root == root);
            if !importing
                && ui
                    .small_button(tr("Import"))
                    .on_hover_text(
                        tr("Copy tracks, cues and playlists to this computer"),
                    )
                    .clicked()
            {
                import = Some(None);
            }
            if ejecting {
                ui.spinner();
            } else if removable {
                if ui
                    .small_button(tr("Eject"))
                    .on_hover_text(tr("Eject; loaded decks keep playing"))
                    .clicked()
                {
                    action = Some(true);
                }
            } else if ui.small_button(keep!("×")).on_hover_text(tr("Close this export")).clicked() {
                action = Some(false);
            }
        });
        if let Some(exporting) = self.tree.exporting.as_ref().filter(|e| e.root == root) {
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.spinner();
                let done = exporting.job.done.load(std::sync::atomic::Ordering::Relaxed);
                ui.label(
                    RichText::new(fill(tr("Exporting {}/{}"), &[&done, &exporting.job.total])).small(),
                );
                cancel = ui.small_button(tr("Cancel")).clicked();
            });
            if cancel {
                exporting.job.cancel();
            }
        }
        if let Some(importing) = self.tree.importing.as_ref().filter(|i| i.root == root) {
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.spinner();
                let done = importing.job.done.load(std::sync::atomic::Ordering::Relaxed);
                ui.label(
                    RichText::new(fill(tr("Importing {}/{}"), &[&done, &importing.job.total])).small(),
                );
                cancel = ui.small_button(tr("Cancel")).clicked();
            });
            if cancel {
                importing.job.cancel();
            }
        }
        if let Some(playlist) = import {
            self.start_import(root, playlist);
        }
        if cleanup {
            self.ask_cleanup(root);
        }
        if let Some(edit) = header_edit {
            self.edit_usb(root, edit);
            return;
        }
        match action {
            Some(true) => self.start_eject(root.to_path_buf()),
            Some(false) => self.close_usb(root),
            None => {}
        }
        if toggle_open && let Some(library) = self.usb_mut(root) {
            library.open = !library.open;
        }
        if !open || action.is_some() {
            return;
        }
        let Some(library) = self.libraries.iter().find(|l| l.root == root) else { return };
        let shown = matches!(&self.source, Source::Usb(r) if r == root);
        let current = library.playlist.filter(|_| shown);
        let mut clicked: Option<Option<usize>> = None;
        let mut toggle_folder = None;
        let mut import_row = None;
        let mut transfer = None;
        let mut edit = None;
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let selected = shown && current.is_none();
            let response = ui.selectable_label(
                selected,
                fill(tr("All tracks ({})"), &[&library.library.tracks.len()]),
            );
            if selected && self.reveal_playlist {
                response.scroll_to_me(Some(egui::Align::Center));
            }
            if response.clicked() {
                clicked = Some(None);
            }
        });
        // Rows inside closed folders are skipped.
        let mut hidden_below: Option<usize> = None;
        for (i, row) in library.playlists.iter().enumerate() {
            if hidden_below.is_some_and(|d| row.depth > d) {
                continue;
            }
            hidden_below = None;
            let folder = row.track_ids.is_none();
            let folder_open = !library.collapsed.contains(&i);
            if folder && !folder_open {
                hidden_below = Some(row.depth);
            }
            ui.horizontal(|ui| {
                ui.add_space(14.0 + row.depth as f32 * 14.0);
                if folder {
                    if disclosure(ui, folder_open).clicked() {
                        toggle_folder = Some(i);
                    }
                } else {
                    ui.add_space(14.0 + ui.spacing().item_spacing.x);
                }
                let label = match &row.track_ids {
                    Some(ids) => format!("♫ {} ({})", row.name, ids.len()),
                    None => row.name.clone(),
                };
                let selected = current == Some(i);
                if let Some((_, _, name)) =
                    self.tree.renaming.as_mut().filter(|(r, id, _)| r == root && *id == row.id)
                {
                    let field = crate::widgets::name_field(ui, name, 150.0);
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.tree.renaming = None;
                    } else if field.lost_focus() {
                        let name = name.trim().to_owned();
                        if !name.is_empty() && name != row.name {
                            edit = Some(UsbEdit::Rename(row.id, name));
                        }
                        self.tree.renaming = None;
                    }
                    return;
                }
                let response = ui
                    .add(egui::Button::selectable(selected, data(label)).truncate())
                    .on_hover_text(data(&row.name));
                response.context_menu(|ui| {
                    let what = if folder { tr("folder") } else { tr("playlist") };
                    if folder {
                        if ui.button(tr("New playlist here")).clicked() {
                            edit = Some(UsbEdit::Create { parent: Some(row.id), folder: false });
                            ui.close();
                        }
                        if ui.button(tr("New folder here")).clicked() {
                            edit = Some(UsbEdit::Create { parent: Some(row.id), folder: true });
                            ui.close();
                        }
                    }
                    if ui.button(tr("Rename")).clicked() {
                        self.tree.renaming = Some((root.to_path_buf(), row.id, row.name.clone()));
                        ui.close();
                    }
                    let delete =
                        if folder { tr("Delete folder and its playlists") } else { tr("Delete playlist") };
                    if ui.button(delete).clicked() {
                        edit = Some(UsbEdit::Delete(row.id));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(fill(tr("Import this {} into the collection"), &[&what])).clicked() {
                        import_row = Some(i);
                        ui.close();
                    }
                });
                // Tracks of this stick dropped on one of its playlists.
                if !folder && response.dnd_hover_payload::<crate::browser::TrackDrag>().is_some() {
                    ui.painter().rect_stroke(
                        response.rect,
                        crate::skin::corner(3.0),
                        egui::Stroke::new(2.0_f32, ui.visuals().selection.bg_fill),
                        egui::StrokeKind::Inside,
                    );
                }
                if !folder
                    && let Some(drag) =
                        crate::widgets::dropped::<crate::browser::TrackDrag>(&response)
                {
                    match &*drag {
                        crate::browser::TrackDrag::Usb(from, ids) if from.as_path() == root => {
                            edit = Some(UsbEdit::AddTracks(row.id, ids.clone()));
                        }
                        // From elsewhere: copied onto the stick.
                        other => transfer = Some((other.clone(), row.id)),
                    }
                }
                if selected && self.reveal_playlist {
                    response.scroll_to_me(Some(egui::Align::Center));
                }
                if response.clicked() {
                    if folder {
                        toggle_folder = Some(i);
                    } else {
                        clicked = Some(Some(i));
                    }
                }
            });
        }
        if let Some(row) = import_row {
            self.start_import(root, Some(row));
        }
        if let Some((drag, playlist)) = transfer {
            self.transfer(&drag, super::transfer::Target::Usb(root.to_path_buf(), playlist));
        }
        if let Some(edit) = edit {
            self.edit_usb(root, edit);
            return;
        }
        if let Some(i) = toggle_folder
            && let Some(library) = self.usb_mut(root)
            && !library.collapsed.remove(&i)
        {
            library.collapsed.insert(i);
        }
        if let Some(playlist) = clicked {
            self.select_entry(TreeEntry::Usb(root.to_path_buf(), playlist));
            self.focus = Focus::Playlists;
        }
    }
}

/// The playlist or folder at a row of the flattened tree (folders before
/// their contents, as [`UsbLibrary::playlists`] lists them).
fn nth_node<'a>(
    nodes: &'a [PlaylistNode],
    row: usize,
    seen: &mut usize,
) -> Option<&'a PlaylistNode> {
    for node in nodes {
        if *seen == row {
            return Some(node);
        }
        *seen += 1;
        if let PlaylistKind::Folder(children) = &node.kind
            && let Some(found) = nth_node(children, row, seen)
        {
            return Some(found);
        }
    }
    None
}

/// Removes tracks from an export and deletes their files (unless another
/// track still uses them), then folders left empty. Returns the number of
/// tracks and bytes removed.
fn remove_unused(root: &Path, ids: &[u32]) -> anyhow::Result<(usize, u64)> {
    let pdb = root.join("PIONEER/rekordbox/export.pdb");
    let removed = rofloxbox_formats::pdb::remove_tracks(&pdb, ids)?;
    let kept =
        rofloxbox_formats::pdb::Database::open(&pdb)?.read_all::<rofloxbox_formats::pdb::Track>()?;
    let still_used = |path: &str, of: fn(&rofloxbox_formats::pdb::Track) -> &str| {
        kept.iter().any(|t| of(t) == path)
    };
    let mut bytes = 0;
    let mut folders = Vec::new();
    let mut delete = |file: PathBuf, bytes: &mut u64| {
        if let Ok(meta) = std::fs::metadata(&file)
            && std::fs::remove_file(&file).is_ok()
        {
            *bytes += meta.len();
            if let Some(parent) = file.parent() {
                folders.push(parent.to_path_buf());
            }
        }
    };
    for track in &removed {
        if !still_used(&track.file_path, |t| &t.file_path) {
            delete(root.join(track.file_path.trim_start_matches('/')), &mut bytes);
        }
        if !track.analyze_path.is_empty() && !still_used(&track.analyze_path, |t| &t.analyze_path) {
            let dat = root.join(track.analyze_path.trim_start_matches('/'));
            for extension in [
                "EXT",
                "2EX",
                "rofloxbox.json",
                "DAT.rofloxbox-backup",
                "EXT.rofloxbox-backup",
            ] {
                delete(dat.with_extension(extension), &mut bytes);
            }
            delete(dat, &mut bytes);
        }
    }
    // Folders left empty go too, up to Contents and USBANLZ.
    let stops = [root.join("Contents"), root.join("PIONEER/USBANLZ"), root.to_path_buf()];
    folders.sort();
    folders.dedup();
    for folder in folders {
        let mut current = Some(folder.as_path());
        while let Some(dir) = current {
            if stops.iter().any(|s| s == dir) || std::fs::remove_dir(dir).is_err() {
                break;
            }
            current = dir.parent();
        }
    }
    Ok((removed.len(), bytes))
}

/// The name shown for a drive or export folder.
fn volume_name(root: &Path) -> String {
    root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exports the tracks of `ROFLOXBOX_TEST_EXPORT` to a new stick, deletes
    /// the playlist and removes the unused tracks (skipped without it).
    #[test]
    fn unused_tracks_and_their_files_go() {
        let Some(source) = std::env::var_os("ROFLOXBOX_TEST_EXPORT").map(PathBuf::from) else {
            return;
        };
        let temp = std::env::temp_dir().join(format!("rofloxbox-cleanup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let library = UsbLibrary::open(&source).unwrap();
        let files = library
            .library
            .tracks
            .iter()
            .filter_map(|t| rofloxbox_library::read_file(&library.resolve(&t.track.file_path)).ok())
            .collect();
        let mut collection = rofloxbox_library::Collection::default();
        collection.merge(files);
        let tracks = collection.tracks.clone();
        let stick = temp.join("stick");
        crate::usb_export::run_for_tests(&crate::usb_export::ExportRequest {
            add_to: None,
            root: stick.clone(),
            playlist: "Gone".into(),
            tracks,
            key_notation: crate::deck::KeyNotation::Alphanumeric,
            analysis: crate::deck::AnalysisMethod::Rekordbox,
            own_phrases: true,
        })
        .unwrap();
        let pdb = stick.join("PIONEER/rekordbox/export.pdb");
        rofloxbox_formats::pdb::edit_playlists(&pdb, |t| {
            let ids: Vec<u32> = t.nodes.iter().map(|n| n.id).collect();
            for id in ids {
                t.delete(id);
            }
        })
        .unwrap();
        let exported = UsbLibrary::open(&stick).unwrap();
        let ids: Vec<u32> = exported.library.tracks.iter().map(|t| t.track.id).collect();
        let (count, bytes) = remove_unused(&stick, &ids).unwrap();
        assert_eq!(count, ids.len());
        assert!(bytes > 0);
        assert!(UsbLibrary::open(&stick).unwrap().library.tracks.is_empty());
        // Only the empty top folders are left.
        let left = |dir: &str| std::fs::read_dir(stick.join(dir)).map_or(0, |d| d.count());
        assert_eq!((left("Contents"), left("PIONEER/USBANLZ")), (0, 0));
        let _ = std::fs::remove_dir_all(&temp);
    }
}
