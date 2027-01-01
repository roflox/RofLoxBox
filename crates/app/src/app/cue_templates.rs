//! Cue templates in the app: the window they are edited in, setting
//! cues by one, and learning one from tracks that have theirs.

use crate::gui::{Choices as _, Show as _, ShowOn as _, Worded as _, Write as _};
use super::RofLoxBoxApp;
use crate::cue_template::{Edge, Example, Fit, Part, Pick, Rule, Template, MEMORY, beat_at, landing, learn};
use crate::deck::{HOT_CUES, HotCue};
use crate::tour::{Tag, Target};
use crate::lang::{Text, data, fill, keep, tr};
use crate::sections::{Section, SectionKind};
use crate::gui::{self as egui, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use rofloxbox_library::{Cue, CueKind, Track};

#[derive(Default)]
pub(super) struct CueTemplates {
    open: bool,
    /// The template shown in the window.
    shown: usize,
    /// How well the rules learned last fit, and for which template.
    fits: Option<(usize, Vec<Fit>)>,
    /// What the last setting or learning came to.
    note: Option<Text>,
    /// The track the window shows the template on, looked up at times.
    preview: Option<(std::time::Instant, Preview)>,
    /// Tracks the last template changed: their cues before and after.
    undo: Vec<(u32, Vec<Cue>, Vec<Cue>)>,
}

impl CueTemplates {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

impl CueTemplates {
    /// Developer aid: `ROFLOXBOX_SHOW_CUE_TEMPLATES` opens the window.
    pub(super) fn new() -> Self {
        Self { open: std::env::var_os("ROFLOXBOX_SHOW_CUE_TEMPLATES").is_some(), ..Self::default() }
    }
}

/// A track to show a template on.
struct Preview {
    /// `None`: the made-up one.
    id: Option<u32>,
    title: String,
    sections: Vec<Section>,
    beats: Vec<(f64, u16)>,
    /// The hot cues it has; `None`: a memory cue.
    cues: Vec<(Option<usize>, f64)>,
}

impl Preview {
    /// A track as many are, for when none is selected.
    fn example() -> Self {
        use SectionKind as K;
        let parts = [
            (64, K::Intro),
            (64, K::BuildUp),
            (64, K::Drop),
            (64, K::Break),
            (32, K::BuildUp),
            (96, K::Drop),
            (64, K::Outro),
        ];
        let mut sections = Vec::new();
        let mut start = 0.0;
        for (beats, kind) in parts {
            let end = start + f64::from(beats) * 0.5;
            sections.push(Section { start, end, kind });
            start = end;
        }
        let beats = (0..448u16).map(|b| (f64::from(b) * 0.5, b % 4 + 1)).collect();
        Self { id: None, title: tr("Example track").into(), sections, beats, cues: Vec::new() }
    }
}

/// What is asked for in a menu or the window.
pub(super) enum CueRequest {
    /// Cues by template (its place in the list) for these tracks.
    Set(Vec<u32>, usize),
    /// A new template from these tracks.
    Learn(Vec<u32>),
    Undo,
    Edit,
}

/// The entries of a "Cues by template" menu for `ids`.
pub(super) fn cue_menu(
    ui: &mut Ui,
    templates: &[Template],
    ids: &[u32],
    undo: usize,
) -> Option<CueRequest> {
    let mut request = None;
    for (i, template) in templates.iter().enumerate() {
        if ui.button(data(&template.name)).clicked() {
            request = Some(CueRequest::Set(ids.to_vec(), i));
        }
    }
    ui.separator();
    if ui
        .button(tr("Learn from these tracks"))
        .on_hover_text(tr("Makes a template from where these tracks have their hot and memory cues"))
        .clicked()
    {
        request = Some(CueRequest::Learn(ids.to_vec()));
    }
    if undo > 0 && ui.button(fill(tr("Undo the last template ({} tracks)"), &[&undo])).clicked() {
        request = Some(CueRequest::Undo);
    }
    if ui.button(tr("Edit templates…")).clicked() {
        request = Some(CueRequest::Edit);
    }
    if request.is_some() {
        ui.close();
    }
    request
}

/// The sections a track shows on a deck, without loading it: set by hand,
/// from its analysis files when `from_files` (as Settings choose), else
/// the ones found.
fn stored_sections(track: &Track, beats: &[(f64, u16)], from_files: bool) -> Vec<Section> {
    if track.sections.is_empty()
        && from_files
        && let Some(path) = &track.analysis
    {
        let sections = crate::sections::in_files(path, beats, track.duration);
        if !sections.is_empty() {
            return sections;
        }
    }
    let marks = if track.sections.is_empty() { &track.analysed_sections } else { &track.sections };
    crate::sections::from_marks(marks, track.duration)
}

fn hot_slot(cue: &Cue) -> Option<usize> {
    match cue.kind {
        CueKind::Hot(slot) => Some(usize::from(slot)).filter(|&s| s < HOT_CUES),
        CueKind::Memory => None,
    }
}

fn is_memory_cue(cue: &Cue) -> bool {
    cue.kind == CueKind::Memory && cue.end.is_none()
}

/// `cues` with those of `template`; the same when it sets none. With more
/// than `limit` memory cues and loops, the rest is left out: how many.
fn with_template(
    cues: &[Cue],
    template: &Template,
    sections: &[Section],
    beats: &[(f64, u16)],
    limit: usize,
) -> (Vec<Cue>, usize) {
    let mut cues = cues.to_vec();
    let mut left_out = 0;
    let all = template.place(sections, beats);
    let near = |cue: &Cue, seconds: f64| (cue.start - seconds).abs() < 0.02;
    let memory: Vec<f64> = all.iter().filter(|p| p.slot.is_none()).map(|p| p.seconds).collect();
    if template.replace && !memory.is_empty() {
        cues.retain(|c| !is_memory_cue(c) || memory.iter().any(|&s| near(c, s)));
    }
    for placed in all {
        let Some(slot) = placed.slot else {
            let on_spot = |c: &Cue| c.kind == CueKind::Memory && near(c, placed.seconds);
            if let Some(i) = cues.iter().position(on_spot) {
                // It stays, in the template's colour if that has one; a loop
                // stays as it is.
                if template.replace && is_memory_cue(&cues[i]) && placed.color.is_some() {
                    cues[i].color = placed.color;
                }
                continue;
            }
            if cues.iter().filter(|c| c.kind == CueKind::Memory).count() >= limit {
                left_out += 1;
                continue;
            }
            cues.push(Cue {
                kind: CueKind::Memory,
                start: placed.seconds,
                end: None,
                color: placed.color,
                name: String::new(),
                active: false,
                loop_beats: None,
            });
            continue;
        };
        let there = cues.iter().position(|c| hot_slot(c) == Some(slot));
        // One there already is kept, or makes room; in the very same place it
        // stays, name and all, and takes the template's colour.
        if let Some(i) = there {
            if !template.replace {
                continue;
            }
            if (cues[i].start - placed.seconds).abs() < 0.001 {
                cues[i].color = placed.color;
                continue;
            }
            cues.remove(i);
        }
        cues.push(Cue {
            kind: CueKind::Hot(slot as u8),
            start: placed.seconds,
            end: None,
            color: placed.color,
            name: String::new(),
            active: false,
            loop_beats: None,
        });
    }
    (cues, left_out)
}

impl RofLoxBoxApp {
    pub(super) fn cue_undo_count(&self) -> usize {
        self.cue_templates.undo.len()
    }

    pub(super) fn open_cue_templates(&mut self) {
        self.cue_templates.open = true;
    }

    pub(super) fn cue_request(&mut self, request: CueRequest) {
        match request {
            CueRequest::Set(ids, template) => self.set_cues_by_template(&ids, template),
            CueRequest::Learn(ids) => self.learn_cue_template(&ids),
            CueRequest::Undo => self.undo_cue_template(),
            CueRequest::Edit => self.cue_templates.open = true,
        }
    }

    /// The sections and beats of a collection track: as on a deck that has
    /// it loaded, else as stored.
    fn sections_and_beats(&self, track: &Track) -> (Vec<Section>, Vec<(f64, u16)>) {
        let loaded = self
            .decks
            .iter()
            .filter_map(|d| d.track.as_ref())
            .find(|t| t.from_collection && t.id == track.id && !t.sections.is_empty());
        if let Some(loaded) = loaded {
            return (loaded.sections.clone(), loaded.beats.clone());
        }
        let beats = track.beats(track.duration);
        (stored_sections(track, &beats, self.config.prefs.file_sections), beats)
    }

    fn set_cues_by_template(&mut self, ids: &[u32], template: usize) {
        let Some(template) = self.config.prefs.cue_templates.get(template).cloned() else { return };
        // What was just changed on the decks first.
        self.save_track_edits();
        let mut changes = Vec::new();
        let (mut unknown, mut same, mut too_many) = (0, 0, 0);
        let limit = match self.config.prefs.memory_points_limit {
            0 => usize::MAX,
            limit => limit as usize,
        };
        for track in ids.iter().filter_map(|&id| self.collection.track(id)) {
            let (sections, beats) = self.sections_and_beats(track);
            if sections.is_empty() || beats.is_empty() {
                unknown += 1;
                continue;
            }
            let (after, left_out) = with_template(&track.cues, &template, &sections, &beats, limit);
            too_many += left_out;
            if after == track.cues {
                same += 1;
            } else {
                changes.push((track.id, track.cues.clone(), after));
            }
        }
        for (id, _, after) in &changes {
            self.store_cues(*id, after);
        }
        let mut note = fill(tr("{}: cues set in {} track(s)"), &[&data(&template.name), &changes.len()]);
        if same > 0 {
            note += fill(tr(", {} had nothing to set"), &[&same]);
        }
        if unknown > 0 {
            note += fill(tr(", {} without sections yet (analyze them first)"), &[&unknown]);
        }
        if too_many > 0 {
            note += fill(
                tr("; {} memory cue(s) left out: a track may have {} (Settings → Deck → Memory points)"),
                &[&too_many, &limit],
            );
        }
        if !changes.is_empty() {
            self.cue_templates.undo = changes;
        }
        self.status = Some(note.clone());
        self.cue_templates.note = Some(note);
    }

    /// Gives a track `cues`, on the decks that have it too.
    fn store_cues(&mut self, id: u32, cues: &[Cue]) {
        self.collection.update_track(id, |t| t.cues = cues.to_vec());
        for deck in &mut self.decks {
            let Some(track) = deck.track.as_mut().filter(|t| t.from_collection && t.id == id) else {
                continue;
            };
            track.hot_cues = [None; HOT_CUES];
            track.memory_cues = cues.iter().filter(|c| is_memory_cue(c)).map(|c| c.start).collect();
            track.memory_cues.sort_by(f64::total_cmp);
            let memory = cues.iter().filter(|c| c.kind == CueKind::Memory);
            track.memory_colors = memory
                .filter_map(|c| c.color.map(|[r, g, b]| (c.start, egui::Color32::from_rgb(r, g, b))))
                .collect();
            for cue in cues {
                if let Some(slot) = hot_slot(cue) {
                    let [r, g, b] = cue.color.unwrap_or(crate::cue_template::DEFAULT_COLOR);
                    let color = egui::Color32::from_rgb(r, g, b);
                    track.hot_cues[slot] = Some(HotCue { seconds: cue.start, color });
                }
            }
        }
    }

    /// Takes the last template's cues back, where they are still as it set
    /// them.
    fn undo_cue_template(&mut self) {
        self.save_track_edits();
        let mut undone = 0;
        for (id, before, after) in std::mem::take(&mut self.cue_templates.undo) {
            if self.collection.track(id).is_some_and(|t| t.cues == after) {
                self.store_cues(id, &before);
                undone += 1;
            }
        }
        let note = fill(tr("Cues as before in {} track(s)"), &[&undone]);
        self.status = Some(note.clone());
        self.cue_templates.note = Some(note);
    }

    /// Makes a template from the cues of these tracks, and shows it.
    fn learn_cue_template(&mut self, ids: &[u32]) {
        self.save_track_edits();
        let mut unknown = 0;
        let mut examples = Vec::new();
        for track in ids.iter().filter_map(|&id| self.collection.track(id)) {
            let mut cues = [None; HOT_CUES];
            for cue in &track.cues {
                if let Some(slot) = hot_slot(cue) {
                    cues[slot] = Some((cue.start, cue.color));
                }
            }
            let memory: Vec<_> =
                track.cues.iter().filter(|c| is_memory_cue(c)).map(|c| (c.start, c.color)).collect();
            if cues.iter().all(Option::is_none) && memory.is_empty() {
                continue;
            }
            let (sections, beats) = self.sections_and_beats(track);
            if sections.is_empty() || beats.is_empty() {
                unknown += 1;
            } else {
                examples.push(Example { sections, beats, cues, memory });
            }
        }
        let templates = &mut self.config.prefs.cue_templates;
        let view = &mut self.cue_templates;
        view.open = true;
        let name = (1..)
            .map(|n| fill(tr("Learned {}"), &[&n]))
            .find(|name| templates.iter().all(|t| t.name != **name))
            .unwrap_or_default();
        let (template, fits) = learn(name.into(), &examples);
        let mut note = if examples.is_empty() {
            tr("No tracks with both cues and sections to learn from")
        } else if template.rules.is_empty() {
            fill(tr("No pattern found in the cues of {} track(s)"), &[&examples.len()])
        } else {
            fill(tr("Learned from {} track(s)"), &[&examples.len()])
        };
        if unknown > 0 {
            note += fill(tr(", {} without sections yet (analyze them first)"), &[&unknown]);
        }
        let unclear: Vec<Text> = fits
            .iter()
            .filter(|f| template.rules.iter().all(|r| r.slot != f.slot))
            .map(|f| letter(f.slot))
            .collect();
        if !template.rules.is_empty() {
            if !unclear.is_empty() {
                note += fill(tr("; no pattern for {}"), &[&Text::join(unclear, ", ")]);
            }
            templates.push(template);
            view.shown = templates.len() - 1;
            view.fits = Some((view.shown, fits));
            self.config.save();
        }
        view.note = Some(note);
    }

    /// Brings the track the window shows up to date: `id`, or a made-up one
    /// when it has no sections yet.
    fn look_up_preview(&mut self, id: Option<u32>) {
        // A second old: sections and cues may have changed.
        let fresh = self.cue_templates.preview.as_ref().is_some_and(|(at, p)| {
            at.elapsed().as_secs_f32() < 1.0 && (p.id == id || p.id.is_none())
        });
        if fresh {
            return;
        }
        let track = id.and_then(|id| self.collection.track(id)).map(|track| {
            let (sections, beats) = self.sections_and_beats(track);
            let cues = track.cues.iter().filter(|c| is_memory_cue(c) || hot_slot(c).is_some());
            let cues = cues.map(|c| (hot_slot(c), c.start)).collect();
            Preview { id: Some(track.id), title: track.title.clone(), sections, beats, cues }
        });
        let preview = track
            .filter(|p| !p.sections.is_empty() && !p.beats.is_empty())
            .unwrap_or_else(Preview::example);
        self.cue_templates.preview = Some((std::time::Instant::now(), preview));
    }

    /// The window templates are made and changed in; call every frame.
    pub(super) fn cue_templates_window(&mut self, ctx: &egui::Context) {
        if !self.cue_templates.open {
            return;
        }
        let selected = self.selected_ids();
        self.look_up_preview(selected.first().copied());
        let mut request = None;
        let mut open = true;
        let mut learn_all = false;
        let before = self.config.prefs.cue_templates.clone();
        let templates = &mut self.config.prefs.cue_templates;
        let view = &mut self.cue_templates;
        egui::Window::new(tr("Cue templates"))
            .id(egui::Id::new("cue templates"))
            .open(&mut open)
            .default_width(640.0)
            .show_in(ctx, |ui| {
                ui.label(
                    RichText::new(tr("Set a track's hot and memory cues by its sections and beat grid."))
                        .small()
                        .weak(),
                );
                ui.horizontal(|ui| {
                    view.shown = view.shown.min(templates.len().saturating_sub(1));
                    let name = templates.get(view.shown).map_or_else(String::new, |t| t.name.clone());
                    egui::ComboBox::from_id_salt("cue template").width(180.0).worded(data(name)).choices(
                        ui,
                        |ui| {
                            for (i, template) in templates.iter().enumerate() {
                                ui.selectable_value(&mut view.shown, i, data(&template.name));
                            }
                        },
                    );
                    if ui.button(tr("New")).clicked() {
                        templates.push(Template {
                            name: tr("New template").into(),
                            rules: vec![Rule::default()],
                            ..Template::default()
                        });
                        view.shown = templates.len() - 1;
                    }
                    let there = view.shown < templates.len();
                    if ui.add_enabled(there, egui::Button::new(tr("Duplicate"))).clicked() {
                        let copy = templates[view.shown].clone();
                        templates.insert(view.shown + 1, copy);
                        view.shown += 1;
                        view.fits = None;
                    }
                    if ui.add_enabled(there, egui::Button::new(tr("Delete"))).clicked() {
                        templates.remove(view.shown);
                        view.fits = None;
                    }
                });
                if let Some(template) = templates.get_mut(view.shown) {
                    let fits = view.fits.as_ref().filter(|(i, _)| *i == view.shown).map(|(_, f)| f);
                    if let Some((_, preview)) = &view.preview {
                        ui.vertical(|ui| preview_strip(ui, template, preview))
                            .response
                            .tour(Target::CueTemplatePreview);
                    }
                    template_editor(ui, template, fits.map_or(&[], Vec::as_slice));
                }
                ui.separator();
                let set = ui.horizontal_wrapped(|ui| {
                    let button = |text: Text| egui::Button::new(fill(text, &[&selected.len()]));
                    let can = !selected.is_empty();
                    if ui
                        .add_enabled(can && view.shown < templates.len(), button(tr("Set in {} selected track(s)")))
                        .clicked()
                    {
                        request = Some(CueRequest::Set(selected.clone(), view.shown));
                    }
                    if !view.undo.is_empty()
                        && ui
                            .button(fill(tr("Undo the last template ({} tracks)"), &[&view.undo.len()]))
                            .clicked()
                    {
                        request = Some(CueRequest::Undo);
                    }
                });
                set.response.tour(Target::CueTemplateSet);
                let learn = ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Learn a new template:"));
                    if ui
                        .add_enabled(
                            !selected.is_empty(),
                            egui::Button::new(fill(tr("from {} selected track(s)"), &[&selected.len()])),
                        )
                        .clicked()
                    {
                        request = Some(CueRequest::Learn(selected.clone()));
                    }
                    learn_all = ui.button(tr("from all tracks with cues")).clicked();
                });
                learn.response.tour(Target::CueTemplateLearn);
                if let Some(note) = &view.note {
                    ui.label(note);
                }
            });
        self.cue_templates.open = open;
        if self.config.prefs.cue_templates != before {
            self.config.save();
        }
        if learn_all {
            let ids = self.collection.tracks.iter().map(|t| t.id).collect();
            request = Some(CueRequest::Learn(ids));
        }
        if let Some(request) = request {
            self.cue_request(request);
        }
    }
}

/// What a rule sets: its hot cue's letter, or a memory cue.
fn letter(slot: u8) -> Text {
    if slot == MEMORY {
        return tr("Memory");
    }
    data(char::from(b'A' + slot).to_string())
}

/// A drop-down of `all` that sets `value`.
fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: (&str, usize),
    value: &mut T,
    all: &[T],
    label: impl Fn(T) -> Text,
) {
    egui::ComboBox::from_id_salt(id).width(60.0).worded(label(*value)).choices(ui, |ui| {
        for &one in all {
            ui.selectable_value(value, one, label(one));
        }
    });
}

/// The template on a track: its sections in their colours with the hot cues
/// on top and the memory cues below. Drag a cue to move it, click a section to
/// put one there.
fn preview_strip(ui: &mut Ui, template: &mut Template, track: &Preview) {
    const FLAG: f32 = 16.0;
    let sections = template.sections(&track.sections);
    let last = track.beats.len() as f32;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width().max(520.0), 62.0 + FLAG), Sense::hover());
    let bar = Rect::from_min_max(pos2(area.left(), area.top() + FLAG + 4.0), area.max - vec2(0.0, FLAG));
    // What is before the grid's first beat goes to the left end.
    let x_of = |beat: i64| bar.left() + beat.max(0) as f32 / last * bar.width();
    let painter = ui.painter_at(area.expand2(vec2(FLAG, 0.0)));
    let free = (0..HOT_CUES as u8).find(|s| template.rules.iter().all(|r| r.slot != *s));

    let mut add = None;
    for (i, section) in sections.iter().enumerate() {
        let (Some(from), Some(to)) =
            (beat_at(&track.beats, section.start), beat_at(&track.beats, section.end))
        else {
            continue;
        };
        let rect = Rect::from_x_y_ranges(x_of(from)..=x_of(to), bar.y_range()).shrink2(vec2(0.5, 0.0));
        let response = ui.interact(rect, ui.id().with(("cue section", i)), Sense::click());
        let strength = if response.hovered() { 0.75 } else { 0.5 };
        painter.rect_filled(rect, crate::skin::corner(2.0), section.kind.color().gamma_multiply(strength));
        let font = FontId::proportional(11.0);
        let names = [section.kind.label(), section.kind.short_label()];
        if let Some(text) = names
            .into_iter()
            .map(|n| painter.one_line(n, font.clone(), Color32::WHITE))
            .find(|g| g.size().x < rect.width() - 4.0)
        {
            painter.galley(rect.left_top() + vec2(3.0, 2.0), text, Color32::WHITE);
        }
        let mut hint = tr("Cmd/Ctrl-click: a memory cue at the start of this section");
        if let Some(slot) = free {
            let hot = fill(tr("Click: hot cue {} at the start of this section"), &[&letter(slot)]);
            hint = keep!("{hot}\n{hint}");
        }
        if response.on_hover_text(hint).clicked() {
            let slot = if ui.input(|i| i.modifiers.command) { Some(MEMORY) } else { free };
            add = slot.and_then(|slot| Rule::at_section(&sections, i, slot));
        }
    }
    // The cues the track has, as small marks at the bottom.
    for &(slot, seconds) in &track.cues {
        let Some(beat) = beat_at(&track.beats, seconds) else { continue };
        let at = pos2(x_of(beat), bar.bottom());
        let height = if slot.is_some() { 12.0 } else { 5.0 };
        painter.line_segment([at, at - vec2(0.0, height)], Stroke::new(1.0_f32, Color32::WHITE));
        let Some(slot) = slot else { continue };
        let font = FontId::proportional(10.0);
        painter.write(at + vec2(2.0, 0.0), Align2::LEFT_BOTTOM, letter(slot as u8), font, Color32::WHITE);
    }
    // Shift: beat by beat, else by bars.
    let step = if ui.input(|i| i.modifiers.shift) { 1 } else { 4 };
    for (i, rule) in template.rules.iter_mut().enumerate() {
        let memory = rule.is_memory();
        let [r, g, b, _] = rule
            .cue_color()
            .map_or(crate::waveform::MEMORY_CUE, |[r, g, b]| Color32::from_rgb(r, g, b))
            .to_array();
        for (n, (from, beat)) in rule.beats_in(&sections, &track.beats).into_iter().enumerate() {
            let lands = landing(&track.beats, beat).map(|l| l.0);
            let at = x_of(lands.unwrap_or(beat).clamp(0, track.beats.len() as i64));
            let top = if memory { bar.bottom() } else { area.top() };
            let flag = Rect::from_min_size(pos2(at - FLAG / 2.0, top), vec2(FLAG, FLAG));
            let response = ui.interact(flag, ui.id().with(("cue flag", i, n)), Sense::drag());
            if response.dragged()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let to = ((pointer.x - bar.left()) / bar.width() * last).clamp(0.0, last - 1.0);
                rule.beats = ((to as i64 - from) as f32 / step as f32).round() as i32 * step;
            }
            let strength = if lands.is_some() { 1.0 } else { 0.35 };
            let color = Color32::from_rgb(r, g, b).gamma_multiply(strength);
            let stroke = Stroke::new(if memory { 1.0_f32 } else { 2.0 }, color);
            if memory {
                painter.line_segment([pos2(at, bar.top()), pos2(at, bar.bottom())], stroke);
                let tip = pos2(at, flag.top() + 2.0);
                let corners = vec![tip, tip + vec2(6.0, 10.0), tip + vec2(-6.0, 10.0)];
                painter.add(egui::Shape::convex_polygon(corners, color, Stroke::NONE));
            } else {
                painter.line_segment([pos2(at, flag.bottom()), pos2(at, bar.bottom())], stroke);
                painter.rect_filled(flag, crate::skin::corner(3.0), color);
                let dark = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 1200;
                let ink = if dark { Color32::BLACK } else { Color32::WHITE };
                painter.write(flag.center(), Align2::CENTER_CENTER, letter(rule.slot), FontId::proportional(12.0), ink);
            }
            response
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                .on_hover_text(tr("Drag to move it by bars; hold Shift for single beats"));
        }
    }
    if let Some(rule) = add {
        template.rules.push(rule);
    }
    let hint = if track.id.is_none() {
        tr("Select a track with sections in the library to see it on that one.")
    } else {
        tr("White marks: the cues it has now (short: memory cues).")
    };
    ui.label(RichText::new(keep!("{} · {hint}", track.title)).small().weak());
}

fn template_editor(ui: &mut Ui, template: &mut Template, fits: &[Fit]) {
    ui.horizontal(|ui| {
        ui.label(tr("Name:"));
        ui.add(egui::TextEdit::singleline(&mut template.name).desired_width(200.0));
    });
    let mut remove = None;
    let rules = egui::Grid::new("cue rules").num_columns(9).spacing([8.0, 6.0]).show_in(ui, |ui| {
        for heading in [
            tr("Hot cue"),
            tr("Color"),
            tr("Beats"),
            tr("from the"),
            tr("of the"),
            tr("Section"),
            tr("In a row as one"),
        ] {
            ui.label(RichText::new(heading).small().weak());
        }
        ui.label(keep!(""));
        ui.end_row();
        let slots: Vec<u8> = (0..HOT_CUES as u8).chain([MEMORY]).collect();
        for (i, rule) in template.rules.iter_mut().enumerate() {
            choice(ui, ("cue", i), &mut rule.slot, &slots, letter);
            let memory = rule.is_memory();
            if memory {
                super::cue_color::memory_color_button(ui, &mut rule.memory_color);
            } else {
                super::cue_color::color_button(ui, &mut rule.color);
                // Only memory cues can be several.
                if rule.pick == Pick::Every {
                    rule.pick = Pick::First;
                }
            }
            ui.add(egui::DragValue::new(&mut rule.beats).range(-1024..=1024).speed(1.0))
                .on_hover_text(tr("Minus: that many beats before; 0: right there"));
            choice(ui, ("edge", i), &mut rule.edge, &Edge::ALL, |e| e.label().clone());
            let whole = rule.part == Part::Track;
            ui.add_enabled_ui(!whole, |ui| {
                choice(ui, ("pick", i), &mut rule.pick, if memory { &Pick::ALL } else { &Pick::ONE }, |p| p.label().clone());
            });
            choice(ui, ("part", i), &mut rule.part, &Part::ALL, |p| p.label().clone());
            ui.add_enabled(!whole && rule.part != Part::Any, egui::Checkbox::without_text(&mut rule.together))
                .on_hover_text(tr("Several of these sections right after each other count as one long one"));
            if ui.small_button(keep!("✖")).on_hover_text(tr("Remove")).clicked() {
                remove = Some(i);
            }
            if let Some(fit) = fits.iter().find(|f| f.is_for(rule)) {
                let hint = if memory {
                    tr("As learned: {} of the {} memory cues this sets are where you had one")
                } else {
                    tr("As learned: right on the beat in {} of {} tracks")
                };
                ui.label(RichText::new(fill(tr("{} % fit"), &[&fit.percent()])).small().weak())
                    .on_hover_text(fill(hint, &[&fit.hits, &fit.of]));
            }
            ui.end_row();
        }
    });
    rules.response.tour(Target::CueTemplateRules);
    if let Some(i) = remove {
        template.rules.remove(i);
    }
    let options = ui.horizontal(|ui| {
        let free = (0..HOT_CUES as u8).find(|s| template.rules.iter().all(|r| r.slot != *s));
        if ui.add_enabled(free.is_some(), egui::Button::new(tr("Add hot cue"))).clicked() {
            template.rules.push(Rule { slot: free.unwrap_or(0), ..Rule::default() });
        }
        if ui
            .button(tr("Add memory cue"))
            .on_hover_text(tr("With \"every\" and \"Any section\" one line sets a memory cue at each section"))
            .clicked()
        {
            template.rules.push(Rule { slot: MEMORY, ..Rule::default() });
        }
        ui.checkbox(&mut template.build_drop, tr("Build/Drop + drop as one")).on_hover_text(tr(
            "A Build/Drop section right before a drop counts as part of that drop: the drop starts where the Build/Drop does",
        ));
        ui.checkbox(&mut template.replace, tr("Replace cues already there")).on_hover_text(tr(
            "Off: only empty pads get a hot cue, and memory cues are added to those there. On: the template's pads are replaced, and all memory cues if it sets any; loops stay",
        ));
    });
    options.response.tour(Target::CueTemplateOptions);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sections::SectionKind;

    #[test]
    fn cues_there_already_are_kept_unless_replaced() {
        let beats: Vec<(f64, u16)> = (0..256u16).map(|b| (f64::from(b) * 0.5, b % 4 + 1)).collect();
        let sections = [
            Section { start: 0.0, end: 48.0, kind: SectionKind::Intro },
            Section { start: 48.0, end: 80.0, kind: SectionKind::Drop },
        ];
        let cue = |kind, start| Cue {
            kind,
            start,
            end: None,
            color: None,
            name: "mine".into(),
            active: false,
            loop_beats: None,
        };
        let own = [cue(CueKind::Memory, 1.0), cue(CueKind::Hot(1), 5.0), cue(CueKind::Hot(2), 48.0)];
        let mut template = Template::sample();
        let hot = |cues: &[Cue]| {
            let mut hot: Vec<_> =
                cues.iter().filter_map(|c| Some((hot_slot(c)?, c.start, c.name.is_empty()))).collect();
            hot.sort_by_key(|c| c.0);
            hot
        };
        let kept = with_template(&own, &template, &sections, &beats, 10).0;
        assert_eq!(hot(&kept), [(0, 16.0, true), (1, 5.0, false), (2, 48.0, false), (4, 64.0, true)]);
        template.replace = true;
        let replaced = with_template(&own, &template, &sections, &beats, 10).0;
        // C was there already: it stays, name and all.
        assert_eq!(hot(&replaced), [(0, 16.0, true), (1, 32.0, true), (2, 48.0, false), (4, 64.0, true)]);
        // In the template's colour then; without replacing, in its own.
        let color = |cues: &[Cue]| cues.iter().find(|c| hot_slot(c) == Some(2)).unwrap().color;
        let c = template.rules.iter_mut().find(|r| r.slot == 2).unwrap();
        c.color = [230, 40, 40];
        assert_eq!((color(&kept), color(&replaced)), (None, Some(crate::cue_template::DEFAULT_COLOR)));
        let replaced = with_template(&replaced, &template, &sections, &beats, 10).0;
        assert_eq!(color(&replaced), Some([230, 40, 40]), "only the colour is new");
        // Memory cues aren't touched, and doing it again changes nothing.
        assert_eq!(replaced[0], own[0]);
        assert_eq!(with_template(&replaced, &template, &sections, &beats, 10).0, replaced);
        assert_eq!(with_template(&own, &template, &[], &beats, 10).0, own);
    
        // Memory cues: added, or in place of those there; loops stay, one on
        // the spot is kept, and no more than a track may have.
        let memory = |cues: &[Cue]| -> Vec<(f64, bool)> {
            let memory = cues.iter().filter(|c| c.kind == CueKind::Memory);
            memory.map(|c| (c.start, c.name.is_empty())).collect()
        };
        let every = Rule { slot: MEMORY, pick: Pick::Every, part: Part::Any, ..Rule::default() };
        let mut template = Template { rules: vec![every], ..Template::default() };
        let looped = Cue { end: Some(9.0), ..cue(CueKind::Memory, 5.0) };
        let own = [cue(CueKind::Memory, 1.0), looped, cue(CueKind::Memory, 48.001)];
        let set = |template: &Template, limit| {
            let (cues, left_out) = with_template(&own, template, &sections, &beats, limit);
            (memory(&cues), left_out)
        };
        let there = [(1.0, false), (5.0, false), (48.001, false)];
        assert_eq!(set(&template, 10), ([&there[..], &[(0.0, true)]].concat(), 0));
        assert_eq!(set(&template, 3), (there.to_vec(), 1));
        template.replace = true;
        assert_eq!(set(&template, 10), (vec![there[1], there[2], (0.0, true)], 0));

        // In the template's colour, if it has one; loops keep theirs.
        let blue = Some([1, 80, 248]);
        let own = [cue(CueKind::Memory, 0.0), Cue { end: Some(50.0), ..cue(CueKind::Memory, 48.0) }];
        let colors = |own: &[Cue], template: &Template| -> Vec<_> {
            with_template(own, template, &sections, &beats, 10).0.iter().map(|c| c.color).collect()
        };
        assert_eq!(colors(&[], &template), [None, None]);
        template.rules[0].memory_color = blue;
        assert_eq!(colors(&[], &template), [blue, blue]);
        assert_eq!(colors(&own, &template), [blue, None]);
        template.replace = false;
        assert_eq!(colors(&own, &template), [None, None]);
        // Without one, a cue there keeps its own.
        let own = [Cue { color: blue, ..cue(CueKind::Memory, 0.0) }];
        template.replace = true;
        template.rules[0].memory_color = None;
        assert_eq!(colors(&own, &template), [blue, None]);
    }

    /// Developer aid: learns from the hot cues of a real collection on half
    /// of its tracks and tells how often the template hits those of the
    /// other half. `ROFLOXBOX_TEST_COLLECTION=collection.json`
    #[test]
    #[ignore = "needs a collection"]
    fn learning_on_a_real_collection() {
        let path = std::env::var("ROFLOXBOX_TEST_COLLECTION").unwrap();
        let collection = rofloxbox_library::Collection::open(std::path::Path::new(&path)).unwrap();
        let mut sets = [Vec::new(), Vec::new()];
        for track in &collection.tracks {
            let beats = track.beats(track.duration);
            let sections = stored_sections(track, &beats, true);
            let mut cues = [None; HOT_CUES];
            for cue in &track.cues {
                if let Some(slot) = hot_slot(cue) {
                    cues[slot] = Some((cue.start, cue.color));
                }
            }
            if !sections.is_empty() && !beats.is_empty() && cues.iter().any(Option::is_some) {
                let memory =
                    track.cues.iter().filter(|c| is_memory_cue(c)).map(|c| (c.start, c.color)).collect();
                sets[track.id as usize % 2].push(Example { sections, beats, cues, memory });
            }
        }
        let started = std::time::Instant::now();
        let (template, fits) = learn("half".into(), &sets[0]);
        println!("{} tracks, {:?}", sets[0].len(), started.elapsed());
        for rule in &template.rules {
            let fit = fits.iter().find(|f| f.is_for(rule)).unwrap();
            let slot = usize::from(rule.slot);
            let (mut hits, mut of) = (0, 0);
            if rule.is_memory() {
                let alone = Template { rules: vec![rule.clone()], ..Template::default() };
                for e in sets[1].iter().filter(|e| !e.memory.is_empty()) {
                    for p in alone.place(&e.sections, &e.beats) {
                        of += 1;
                        hits += usize::from(e.memory.iter().any(|(m, _)| (p.seconds - m).abs() < 0.1));
                    }
                }
                println!("{rule:?}\n  learned {}/{}, others {hits}/{of}", fit.hits, fit.of);
                continue;
            }
            for e in &sets[1] {
                let Some((cue, _)) = e.cues[slot] else { continue };
                of += 1;
                let alone = Template { rules: vec![rule.clone()], ..Template::default() };
                hits += usize::from(
                    alone.place(&e.sections, &e.beats).iter().any(|p| (p.seconds - cue).abs() < 0.1),
                );
            }
            println!("{rule:?}\n  learned {}/{}, others {hits}/{of}", fit.hits, fit.of);
        }
        println!("{fits:?}");
    }
}
