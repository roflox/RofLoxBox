//! Saving what was changed on tracks loaded from a USB stick back to it, a
//! moment after the last change ([`crate::stick_edits`]).

use crate::gui as egui;
use crate::lang::{Text, data, fill, tr, why};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::RofLoxBoxApp;
use crate::stick_edits::{StickEdit, save};
use rofloxbox_library::TempoMarker;

/// How long after the last change of a track it is saved.
const SAVE_AFTER: Duration = Duration::from_secs(1);

type Results = Vec<(StickEdit, anyhow::Result<()>)>;

struct Pending {
    edit: StickEdit,
    changed: Instant,
    /// It could not be saved; tried again with the next change, or before
    /// ejecting and quitting.
    failed: bool,
}

/// Changes on their way to sticks.
#[derive(Default)]
pub(super) struct StickSaving {
    pending: Vec<Pending>,
    /// Those being saved: their sticks, and the results.
    job: Option<(Vec<PathBuf>, mpsc::Receiver<Results>)>,
}

impl RofLoxBoxApp {
    /// Takes in what was changed on the track of `deck`, if it is a stick's.
    pub(super) fn queue_stick_edits(&mut self, deck: usize) {
        let deck = &mut self.decks[deck];
        let Some(track) = deck.track.as_ref() else { return };
        let Some(root) = &track.usb_root else { return };
        let sections_changed = std::mem::take(&mut deck.sections_changed);
        let edited = std::mem::take(&mut deck.edited);
        let grid_edited = std::mem::take(&mut deck.grid_edited);
        (deck.sections_found, deck.analysed) = (false, false);
        if !sections_changed && !edited && !grid_edited {
            return;
        }
        let Some(dat) = track.analysis_path.clone() else {
            self.library_error = Some(fill(
                tr("Changes to {} can't be saved: it has no analysis files on the stick"),
                &[&data(&track.title)],
            ));
            return;
        };
        // Sections count beats: a changed grid moves them too.
        let sections = (sections_changed || (grid_edited && track.sections_edited)).then(|| {
            if track.sections_edited { crate::sections::to_marks(&track.sections) } else { Vec::new() }
        });
        let edit = StickEdit {
            root: root.clone(),
            id: track.id,
            title: track.title.clone(),
            dat,
            sections,
            cues: edited.then(|| crate::stick_edits::deck_cues(track)),
            grid_edited,
            grid: track.beats.first().filter(|_| track.bpm > 0.0).map(|&(start, beat)| {
                TempoMarker { start, bpm: track.bpm, beat: beat.clamp(1, 4) as u8 }
            }),
            duration: track.duration,
        };
        let changed = Instant::now();
        match self.stick_saving.pending.iter_mut().find(|p| p.edit.dat == edit.dat) {
            Some(p) => {
                p.edit.merge(edit);
                (p.changed, p.failed) = (changed, false);
            }
            None => self.stick_saving.pending.push(Pending { edit, changed, failed: false }),
        }
    }

    /// Saves changes a moment old in the background. Call every frame.
    pub(super) fn poll_stick_saving(&mut self, ctx: &egui::Context) {
        if let Some((_, job)) = &self.stick_saving.job {
            match job.try_recv() {
                Ok(results) => {
                    self.stick_saving.job = None;
                    self.stick_edits_saved(results);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.stick_saving.job = None,
            }
        }
        if self.writing_to_stick() {
            return;
        }
        let waiting = self.stick_saving.pending.iter().filter(|p| !p.failed);
        let Some(last) = waiting.map(|p| p.changed).max() else { return };
        if last.elapsed() < SAVE_AFTER {
            ctx.request_repaint_after(SAVE_AFTER - last.elapsed());
            return;
        }
        let edits = self.take_stick_edits(|p| !p.failed);
        let roots = edits.iter().map(|e| e.root.clone()).collect();
        let (tx, job) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(save_all(edits));
            ctx.request_repaint();
        });
        self.stick_saving.job = Some((roots, job));
    }

    /// Saves everything changed on the stick at `root` (all sticks without
    /// one) right now, before it is ejected, read again or the app quits.
    /// Returns whether all of it is saved.
    pub(super) fn finish_stick_saving(&mut self, root: Option<&Path>) -> bool {
        self.save_track_edits();
        let ours = |r: &PathBuf| root.is_none_or(|root| r == root);
        if self.stick_saving.job.as_ref().is_some_and(|(roots, _)| roots.iter().any(ours))
            && let Some((_, job)) = self.stick_saving.job.take()
            && let Ok(results) = job.recv()
        {
            self.stick_edits_saved(results);
        }
        let edits = self.take_stick_edits(|p| ours(&p.edit.root));
        if edits.is_empty() {
            return true;
        }
        let results = save_all(edits);
        let saved = results.iter().all(|(_, result)| result.is_ok());
        self.stick_edits_saved(results);
        saved
    }

    /// Before a track of the stick at `root` is loaded, so that it comes
    /// with what was just changed on it.
    pub(super) fn before_stick_load(&mut self, root: &Path) {
        if !self.writing_to_stick() {
            self.finish_stick_saving(Some(root));
        }
    }

    /// Gives up on changes that could not be saved on `root` (all sticks
    /// without one), once that was said.
    pub(super) fn drop_failed_stick_edits(&mut self, root: Option<&Path>) {
        self.stick_saving
            .pending
            .retain(|p| !(p.failed && root.is_none_or(|root| p.edit.root == root)));
    }

    fn take_stick_edits(&mut self, which: impl Fn(&Pending) -> bool) -> Vec<StickEdit> {
        let pending = std::mem::take(&mut self.stick_saving.pending);
        let (taken, left) = pending.into_iter().partition(which);
        self.stick_saving.pending = left;
        taken.into_iter().map(|p: Pending| p.edit).collect()
    }

    fn stick_edits_saved(&mut self, results: Results) {
        for (mut edit, result) in results {
            let name = data(&edit.title);
            match result {
                Ok(()) => {
                    self.status = Some(fill(tr("Changes to {} are saved on the stick"), &[&name]));
                    // The list shows the new tempo.
                    if let Some(grid) = edit.grid.filter(|_| edit.grid_edited)
                        && let Some(library) = self.libraries.iter_mut().find(|l| l.root == edit.root)
                        && let Some(track) =
                            library.library.tracks.iter_mut().find(|t| t.track.id == edit.id)
                    {
                        track.track.tempo = crate::stick_edits::stored_tempo(grid.bpm);
                    }
                }
                Err(err) => {
                    let why: Text = why(&err);
                    self.library_error = Some(fill(
                        tr("Changes to {} could not be saved on the stick: {}"),
                        &[&name, &why],
                    ));
                    // Changed again meanwhile: both together.
                    let pending = &mut self.stick_saving.pending;
                    match pending.iter_mut().find(|p| p.edit.dat == edit.dat) {
                        Some(p) => {
                            edit.merge(p.edit.clone());
                            p.edit = edit;
                        }
                        None => pending.push(Pending { edit, changed: Instant::now(), failed: true }),
                    }
                }
            }
        }
    }
}

fn save_all(edits: Vec<StickEdit>) -> Results {
    edits
        .into_iter()
        .map(|edit| {
            let result = save(&edit);
            (edit, result)
        })
        .collect()
}
