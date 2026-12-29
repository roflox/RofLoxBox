//! Making tracks from stems (Make → acapella, instrumental, …) and the Stems
//! page of Preferences.

use crate::gui::{Show as _};
use crate::lang::{data, fill, keep, tr};
use crate::tour::Tag as _;
use std::path::PathBuf;

use rofloxbox_library::Derived;
use crate::gui::{self as egui, RichText, Ui};

use super::{RofLoxBoxApp, WARN};
use crate::deck::Stems;
use crate::stems::{self, Event, Job, LiveJob, Recipe, StemModel};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

impl RofLoxBoxApp {
    /// The chosen model, else the first one there is, with the Python
    /// from Preferences unless its model.toml names one.
    pub(super) fn stem_model(&self) -> Option<StemModel> {
        let models = &self.stem_models.0;
        let mut model = models
            .iter()
            .find(|m| m.id == self.config.prefs.stem_model)
            .or(models.first())?
            .clone();
        if model.python.is_none() {
            model.python = self.config.prefs.demucs_python.clone();
        }
        Some(model)
    }

    fn stems_folder(&self) -> PathBuf {
        self.config.prefs.stems_folder.clone().unwrap_or_else(stems::default_output_dir)
    }

    /// Queues the tracks for separation and making `recipe` of them.
    pub(super) fn make_stems(&mut self, ids: &[u32], recipe: &Recipe) {
        let Some(model) = self.stem_model() else { return };
        let folder = self.stems_folder();
        for &id in ids {
            let Some(track) = self.collection.track(id) else { continue };
            let path = stems::output_path(&folder, &track.artist, &track.title, &recipe.suffix);
            self.stems.submit(Job {
                track: id,
                title: track.title.clone(),
                input: track.path.clone(),
                model: model.clone(),
                makes: vec![(recipe.clone(), path)],
            });
        }
        self.status = Some(fill(tr("{} queued with {} ({} waiting)"), &[&data(&recipe.label), &data(&model.name), &self.stems.pending()]));
    }

    /// Separates tracks ahead of time, so they load with their stems.
    pub(super) fn prepare_stems(&mut self, ids: &[u32]) {
        let Some(model) = self.stem_model() else { return };
        for &id in ids {
            let Some(track) = self.collection.track(id) else { continue };
            self.stems.submit(Job {
                track: id,
                title: track.title.clone(),
                input: track.path.clone(),
                model: model.clone(),
                makes: Vec::new(),
            });
        }
        self.status = Some(fill(tr("Getting stems ready with {} ({} waiting)"), &[&data(&model.name), &self.stems.pending()]));
    }

    /// Starts separating a deck's track for live stems (from the cache when
    /// it was done before).
    pub(super) fn separate_deck(&mut self, d: usize) {
        if !self.config.prefs.live_stems {
            return;
        }
        let Some(model) = self.stem_model() else { return };
        let deck = &mut self.decks[d];
        let (Some(track), Some(audio)) = (&deck.track, deck.audio()) else {
            return;
        };
        self.stem_playheads[d].store(stems::CANCELLED, Ordering::Relaxed);
        let position = self.engine.as_ref().map_or(0.0, |e| e.position_secs(d));
        self.stem_playheads[d] = Arc::new(AtomicU64::new(position.to_bits()));
        self.live_stems.submit(LiveJob {
            deck: d,
            title: track.title.clone(),
            input: track.path.clone(),
            model,
            audio,
            playhead: self.stem_playheads[d].clone(),
        });
        deck.stems = Stems::Separating(None);
    }

    /// Turns stems on the decks on or off. On, loaded tracks get separated
    /// (when tracks are separated on load); off, every deck plays its
    /// track only and the helper quits.
    pub(super) fn set_live_stems(&mut self, on: bool) {
        self.config.prefs.live_stems = on;
        if !on {
            self.stop_live_stems();
        } else if self.config.prefs.stems_on_load {
            for d in 0..rofloxbox_audio::DECKS {
                if matches!(self.decks[d].stems, Stems::None | Stems::Failed) {
                    self.separate_deck(d);
                }
            }
        }
    }

    /// Stops live stems on every deck.
    fn stop_live_stems(&mut self) {
        for (d, playhead) in self.stem_playheads.iter().enumerate() {
            playhead.store(stems::CANCELLED, Ordering::Relaxed);
            if let Some(engine) = self.engine.as_mut() {
                self.decks[d].clear_stems(engine);
            }
        }
    }

    /// Newly loaded tracks get separated, when Preferences say so.
    fn separate_new_tracks(&mut self) {
        for d in 0..rofloxbox_audio::DECKS {
            let path = self.decks[d].track.as_ref().map(|t| t.path.clone());
            if path == self.stems_for[d] {
                continue;
            }
            self.stems_for[d] = path.clone();
            // The earlier track's separation stops.
            self.stem_playheads[d].store(stems::CANCELLED, Ordering::Relaxed);
            if path.is_some() && self.config.prefs.stems_on_load && self.stem_model().is_some() {
                self.separate_deck(d);
            }
        }
    }

    /// Takes finished separations to the decks and the collection, and
    /// shows progress.
    pub(super) fn poll_stems(&mut self, ctx: &egui::Context) {
        self.poll_stem_download(ctx);
        // With stems on, the model is loaded ahead of the first track, once
        // the decks are done loading (not to slow the start down).
        let wanted = self.stem_model().filter(|_| self.config.prefs.live_stems);
        let settled = !self.decks.iter().any(|d| d.is_settling());
        // Loading goes first: separating and analysing wait until the decks
        // are loaded.
        self.live_stems.set_loading(!settled);
        crate::analyze::set_loading(!settled);
        if settled && wanted != self.stems_warmed {
            self.stems_warmed = wanted.clone();
            match wanted {
                Some(model) => self.live_stems.warm(model),
                None => self.live_stems.rest(),
            }
        }
        self.separate_new_tracks();
        if let Some(engine) = self.engine.as_ref() {
            for (d, playhead) in self.stem_playheads.iter().enumerate() {
                let _ = playhead.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |bits| {
                    (bits != stems::CANCELLED).then(|| engine.position_secs(d).to_bits())
                });
            }
        }
        let events: Vec<Event> =
            self.live_stems.events.try_iter().chain(self.stems.events.try_iter()).collect();
        let current = |decks: &[crate::deck::Deck], deck: usize, input: &PathBuf| {
            decks[deck].track.as_ref().is_some_and(|t| &t.path == input)
        };
        for event in events {
            match event {
                Event::Progress { deck: Some(d), percent, .. } => {
                    if matches!(self.decks[d].stems, Stems::Separating(_)) {
                        self.decks[d].stems = Stems::Separating(percent);
                    }
                }
                Event::Progress { title, percent, deck: None } => {
                    let done = percent.map(|p| format!(": {p}%")).unwrap_or_default();
                    let waiting = self.stems.pending().saturating_sub(1);
                    let more = if waiting > 0 {
                        crate::lang::fill(tr(" ({} more waiting)"), &[&waiting])
                    } else {
                        data(String::new())
                    };
                    self.status = Some(fill(tr("Separating {}{}{}"), &[&data(title), &data(done), &more]));
                }
                Event::Live { deck, input, stems } => {
                    // A track loaded since then keeps its own.
                    if current(&self.decks, deck, &input)
                        && let Some(engine) = self.engine.as_mut()
                    {
                        self.decks[deck].set_stems(stems, engine);
                    }
                }
                Event::Made { track, recipe, path, model } => {
                    let made = rofloxbox_library::read_file(&path).and_then(|file| {
                        let derived =
                            Derived { original: track, stems: recipe.keep.clone(), model };
                        self.collection
                            .add_derived(track, file, &recipe.suffix, derived)
                            .ok_or_else(|| anyhow::anyhow!(tr("the original track is gone")))
                    });
                    match made {
                        Ok(id) => {
                            let title = self.collection.track(id).map(|t| t.title.clone());
                            self.status = Some(fill(tr("Made {}"), &[&data(title.unwrap_or_default())]));
                        }
                        Err(err) => {
                            self.collection_view.error =
                                Some(crate::lang::fill(tr("Could not add {}: {}"), &[&path.display(), &crate::lang::why(&err)]))
                        }
                    }
                }
                Event::Failed { title, error, deck } => {
                    if let Some(d) = deck {
                        self.decks[d].stems = Stems::Failed;
                    }
                    self.collection_view.error =
                        Some(crate::lang::fill(tr("Could not separate {}: {}"), &[&data(title), &error]));
                }
            }
        }
        let separating = self.decks.iter().any(|d| match &d.stems {
            Stems::Separating(_) => true,
            Stems::Ready(layers) => layers.ready_share() < 1.0,
            _ => false,
        });
        if self.stems.pending() > 0 || separating {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// A finished download: the model is there, and chosen, or why not.
    fn poll_stem_download(&mut self, ctx: &egui::Context) {
        let Some(download) = &self.stem_download else { return };
        let Some(outcome) = download.finished() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        };
        let id = download.id;
        self.stem_download = None;
        match outcome {
            Ok(()) => {
                self.stem_models = stems::load_models(&stems::models_dir());
                if self.stem_models.0.iter().any(|m| m.id == id) {
                    self.config.prefs.stem_model = id.to_owned();
                }
                let name = self.stem_models.0.iter().find(|m| m.id == id).map(|m| m.name.clone());
                self.status = Some(fill(tr("{} is ready"), &[&data(name.unwrap_or_else(|| id.to_owned()))]));
            }
            Err(err) if err == keep!("stopped") => {}
            Err(err) => self.collection_view.error = Some(crate::lang::fill(tr("Downloading the model: {}"), &[&err])),
        }
    }

    /// The models to choose from, one row each: the built-in ones first
    /// (a Download button for one not downloaded yet), then the others in
    /// the models folder.
    fn model_list(&mut self, ui: &mut Ui) {
        let chosen = self.stem_model().map(|m| m.id.clone());
        for offer in &stems::download::BUILT_IN {
            match self.stem_models.0.iter().find(|m| m.id == offer.id).cloned() {
                Some(model) => self.model_row(ui, &model, chosen.as_deref()),
                None => self.download_row(ui, offer),
            }
        }
        let others: Vec<StemModel> = self
            .stem_models
            .0
            .iter()
            .filter(|m| !stems::download::BUILT_IN.iter().any(|b| b.id == m.id))
            .cloned()
            .collect();
        for model in &others {
            self.model_row(ui, model, chosen.as_deref());
        }
    }

    /// A model there is: chosen with its radio button.
    fn model_row(&mut self, ui: &mut Ui, model: &StemModel, chosen: Option<&str>) {
        ui.horizontal(|ui| {
            if ui.radio(chosen == Some(model.id.as_str()), data(&model.name)).clicked() {
                self.config.prefs.stem_model = model.id.clone();
            }
            ui.label(RichText::new(data(model.stems.join(", "))).small().weak());
            let tag = match stems::tool(model) {
                _ if model.built_in() => tr("built in"),
                Some(tool) => crate::lang::fill(tr("uses {}"), &[&data(tool)]),
                None => data(String::new()),
            };
            ui.label(RichText::new(tag).small().italics().weak());
        });
    }

    /// A built-in model not downloaded yet: downloading it chooses it.
    fn download_row(&mut self, ui: &mut Ui, offer: &'static stems::download::BuiltIn) {
        ui.horizontal(|ui| {
            match &self.stem_download {
                Some(download) if download.id == offer.id => {
                    ui.add(
                        egui::ProgressBar::new(download.progress())
                            .desired_width(90.0)
                            .show_percentage(),
                    );
                    ui.label(keep!("{}", offer.name));
                    if ui.small_button(tr("Stop")).clicked() {
                        download.cancel();
                    }
                }
                _ => {
                    let busy = self.stem_download.is_some();
                    if ui
                        .add_enabled(!busy, egui::Button::new(tr("Download")))
                        .on_hover_text(tr("Downloads it and chooses it; nothing else to install"))
                        .on_disabled_hover_text(tr("One download at a time"))
                        .clicked()
                    {
                        self.stem_download =
                            Some(stems::download::Download::start(offer, stems::models_dir()));
                    }
                    ui.label(RichText::new(keep!("{}", offer.name)).weak());
                    ui.label(RichText::new(data(offer.stems.join(", "))).small().weak());
                    let mut about = keep!("{} MB", offer.megabytes());
                    if let Some(more) = offer.about {
                        about = keep!("{}, {about}", more.tr());
                    }
                    ui.label(RichText::new(about).small().italics().weak());
                }
            }
        });
    }

    /// Which Python runs the fast Demucs helper: found by itself, or picked.
    fn demucs_python_prefs(&mut self, ui: &mut Ui) {
        let model = self.stem_model();
        let found = model.as_ref().and_then(stems::helper_python);
        ui.horizontal(|ui| {
            ui.label(tr("Python for Demucs:"));
            crate::widgets::help(ui, tr("Point to the Python that has Demucs; without it, separating is much slower."));
            let (text, color) = match (&found, &self.config.prefs.demucs_python) {
                (Some(python), _) if !python.is_file() => {
                    (crate::lang::fill(tr("{} (not there)"), &[&python.display()]), Some(WARN))
                }
                (Some(python), Some(_)) => (data(python.display()), None),
                (Some(python), None) => (crate::lang::fill(tr("{} (found)"), &[&python.display()]), None),
                (None, _) if model.as_ref().is_some_and(stems::uses_demucs) => {
                    (tr("not found"), Some(WARN))
                }
                (None, _) => (tr("not used by this model"), None),
            };
            let text = RichText::new(text).small();
            ui.label(match color {
                Some(color) => text.color(color),
                None => text.weak(),
            });
        });
        ui.horizontal(|ui| {
            if ui.button(tr("Choose Python…")).clicked()
                && let Some(picked) = rfd::FileDialog::new()
                    .set_title(tr("The Python Demucs is installed in"))
                    .pick_file()
            {
                self.config.prefs.demucs_python = Some(picked);
            }
            if ui
                .add_enabled(
                    self.config.prefs.demucs_python.is_some(),
                    egui::Button::new(tr("Find it")),
                )
                .clicked()
            {
                self.config.prefs.demucs_python = None;
            }
        });
    }

    /// Whether separated stems stay on disk, and how much they take.
    fn stem_cache_prefs(&mut self, ui: &mut Ui) {
        let fresh = self.stem_cache_size.filter(|(at, _)| at.elapsed().as_secs() < 2);
        let bytes = match fresh {
            Some((_, bytes)) => bytes,
            None => {
                let bytes = stems::cache_size();
                self.stem_cache_size = Some((std::time::Instant::now(), bytes));
                bytes
            }
        };
        let separating = self.stems.pending() > 0
            || self.decks.iter().any(|d| match &d.stems {
                Stems::Separating(_) => true,
                Stems::Ready(layers) => layers.ready_share() < 1.0,
                _ => false,
            });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.config.prefs.keep_stems, tr("Keep stems on disk"));
            crate::widgets::help(ui, tr("Keeps stems between runs (up to 2 GB)."));
            ui.label(RichText::new(fill(tr("{} GB now"), &[&keep!("{:.1}", bytes as f64 / 1e9)])).small().weak());
            if ui
                .add_enabled(bytes > 0 && !separating, egui::Button::new(tr("Delete now")))
                .on_disabled_hover_text(tr("Not while separating"))
                .clicked()
            {
                stems::clear_cache();
                self.stem_cache_size = None;
            }
        });
    }

    /// How much of the GPU or processor built-in models may take: less
    /// keeps the app smooth, more separates sooner.
    fn stem_limit_prefs(&mut self, ui: &mut Ui) {
        let p = &mut self.config.prefs;
        let before = (p.stems_live_share, p.stems_make_share, p.stems_threads);
        let percent = |v: f64, _| format!("{v:.0} %");
        egui::Grid::new("stem limits").num_columns(2).spacing([12.0, 4.0]).show_in(ui, |ui| {
            ui.label(tr("Stems on the decks")).on_hover_text(
                tr("The most of the GPU or processor separating for the decks may use. \
                 Lower keeps drawing and the rest of the app smooth; still fast enough \
                 to stay ahead of playback on most machines."),
            );
            ui.add(egui::Slider::new(&mut p.stems_live_share, 10..=100).custom_formatter(percent));
            ui.end_row();
            ui.label(tr("Making stems"))
                .on_hover_text(tr("The most of the GPU or processor making stems may use."));
            ui.add(egui::Slider::new(&mut p.stems_make_share, 10..=100).custom_formatter(percent));
            ui.end_row();
            let cores = std::thread::available_parallelism().map_or(8, |n| n.get()).min(64) as u8;
            ui.label(tr("Processor threads"))
                .on_hover_text(tr("Threads built-in models use when they run on the processor."));
            ui.add(egui::Slider::new(&mut p.stems_threads, 1..=cores.max(2)));
            ui.end_row();
        });
        if (p.stems_live_share, p.stems_make_share, p.stems_threads) != before {
            stems::set_limits(p.stems_live_share, p.stems_make_share, p.stems_threads);
        }
    }

    /// The Stems page of Preferences; returns whether a setting changed.
    pub(super) fn stems_prefs(&mut self, ui: &mut Ui) -> bool {
        let p = &self.config.prefs;
        let before = (
            p.stem_model.clone(),
            p.stems_folder.clone(),
            p.stems_on_load,
            p.live_stems,
            p.demucs_python.clone(),
            p.keep_stems,
            p.stems_gpu,
            (p.stems_live_share, p.stems_make_share, p.stems_threads),
        );
        let dir = stems::models_dir();
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Model")).strong().size(15.0));
            crate::widgets::help(ui, tr("A model is a folder with a model.toml."));
        });
        ui.vertical(|ui| self.model_list(ui)).response.tour(crate::tour::Target::StemModels);
        for error in &self.stem_models.1 {
            ui.label(RichText::new(fill(tr("Not read: {}"), &[&error])).small().color(WARN));
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Open models folder")).clicked() {
                let _ = std::fs::create_dir_all(&dir);
                super::collection_view::reveal(&dir);
            }
            if ui.button(tr("Reload")).clicked() {
                self.stem_models = stems::load_models(&dir);
            }
        });
        ui.add_space(6.0);
        let open = std::mem::take(&mut self.open_stem_presets).then_some(true);
        let presets = egui::CollapsingHeader::new(tr("Add a model that uses another tool"))
            .open(open)
            .show_in(ui, |ui| {
                for preset in &stems::PRESETS {
                    ui.horizontal(|ui| {
                        let there = self.stem_models.0.iter().any(|m| m.id == preset.id);
                        if ui.add_enabled(!there, egui::Button::new(keep!("{}", preset.name))).clicked() {
                            match stems::add_preset(&dir, preset) {
                                Ok(()) => {
                                    self.stem_models = stems::load_models(&dir);
                                    self.status = Some(fill(tr("Added {}; it needs the tool installed: {}"), &[&keep!("{}", preset.name), &keep!("{}", preset.install)]));
                                }
                                Err(err) => self.collection_view.error = Some(crate::lang::why(&err)),
                            }
                        }
                    });
                    ui.indent(preset.id, |ui| crate::widgets::command(ui, preset.install));
                }
            });
        let presets = match presets.body_response {
            Some(body) => presets.header_response.union(body),
            None => presets.header_response,
        };
        egui::Response::from(presets).tour(crate::tour::Target::StemPresets);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Live stems")).strong().size(15.0));
            crate::widgets::help(ui, tr("Stems are made while the track plays. Off keeps the app light."));
        });
        let mut on = self.config.prefs.live_stems;
        if ui
            .checkbox(&mut on, tr("Stems on the decks"))
            .on_hover_text(tr("Off: no separating"))
            .tour(crate::tour::Target::LiveStems)
            .changed()
        {
            self.set_live_stems(on);
        }
        ui.add_enabled_ui(self.config.prefs.live_stems, |ui| {
            ui.checkbox(&mut self.config.prefs.stems_on_load, tr("Separate tracks when they load"));
            self.demucs_python_prefs(ui);
        });
        if stems::gpu_built_in() {
            let on = &mut self.config.prefs.stems_gpu;
            ui.horizontal(|ui| {
                if ui.checkbox(on, tr("Use the GPU")).changed() {
                    // The next piece loads the model on the other device.
                    stems::set_gpu(*on);
                }
                crate::widgets::help(
                    ui,
                    tr("Built-in models separate on the graphics chip: faster, and the processor stays free. Off: on the processor."),
                );
            });
        }
        self.stem_limit_prefs(ui);
        self.stem_cache_prefs(ui);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Made tracks")).strong().size(15.0));
            crate::widgets::help(ui, tr("24-bit WAV, cues and grid stay in place."));
        });
        let folder = self.stems_folder();
        ui.label(data(folder.display().to_string()));
        ui.horizontal(|ui| {
            if ui.button(tr("Choose folder…")).clicked()
                && let Some(picked) = rfd::FileDialog::new()
                    .set_title(tr("Where tracks made from stems go"))
                    .pick_folder()
            {
                self.config.prefs.stems_folder = Some(picked);
            }
            if ui
                .add_enabled(self.config.prefs.stems_folder.is_some(), egui::Button::new(tr("Default")))
                .clicked()
            {
                self.config.prefs.stems_folder = None;
            }
        });
        let p = &self.config.prefs;
        (
            p.stem_model.clone(),
            p.stems_folder.clone(),
            p.stems_on_load,
            p.live_stems,
            p.demucs_python.clone(),
            p.keep_stems,
            p.stems_gpu,
            (p.stems_live_share, p.stems_make_share, p.stems_threads),
        ) != before
    }
}
