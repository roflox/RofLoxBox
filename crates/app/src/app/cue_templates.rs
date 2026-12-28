//! Hot cue templates in the app: the window they are edited in, setting
//! hot cues by one, and learning one from tracks that have theirs.

use super::RofLoxBoxApp;
use crate::cue_template::{Edge, Example, Fit, Part, Pick, Rule, Template, beat_at, learn};
use crate::deck::{HOT_CUES, HotCue};
use crate::lang::{fill, tr};
use crate::sections::{Section, SectionKind};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use rofloxbox_library::{Cue, CueKind, Track};

#[derive(Default)]
pub(super) struct CueTemplates {
    open: bool,
    /// The template shown in the window.
    shown: usize,
    /// How well the rules learned last fit, and for which template.
    fits: Option<(usize, Vec<Fit>)>,
    /// What the last setting or learning came to.
    note: Option<String>,
    /// The track the window shows the template on, looked up at times.
    preview: Option<(std::time::Instant, Preview)>,
    /// Tracks the last template changed: their cues before and after.
    undo: Vec<(u32, Vec<Cue>, Vec<Cue>)>,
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
    /// The hot cues it has.
    cues: Vec<(usize, f64)>,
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
    /// Hot cues by template (its place in the list) for these tracks.
    Set(Vec<u32>, usize),
    /// A new template from these tracks.
    Learn(Vec<u32>),
    Undo,
    Edit,
}

/// The entries of a "Hot cues by template" menu for `ids`.
pub(super) fn cue_menu(
    ui: &mut Ui,
    templates: &[Template],
    ids: &[u32],
    undo: usize,
) -> Option<CueRequest> {
    let mut request = None;
    for (i, template) in templates.iter().enumerate() {
        if ui.button(&template.name).clicked() {
            request = Some(CueRequest::Set(ids.to_vec(), i));
        }
    }
    ui.separator();
    if ui
        .button(tr("Learn from these tracks"))
        .on_hover_text(tr("Makes a template from where these tracks have their hot cues"))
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
/// from its analysis files when `from_files` (as Preferences choose), else
/// the ones found.
fn stored_sections(track: &Track, beats: &[(f64, u16)], from_files: bool) -> Vec<Section> {
    use rofloxbox_formats::anlz::AnlzFile;
    if track.sections.is_empty()
        && from_files
        && let Some(path) = &track.analysis
        && let (Ok(dat), Ok(ext)) =
            (AnlzFile::open(path), AnlzFile::open(path.with_extension("EXT")))
        && let (Some(grid), Some(structure)) = (dat.beat_grid(), ext.song_structure())
    {
        let phrases = crate::sections::from_file(structure, grid, beats, track.duration);
        if !phrases.is_empty() {
            return crate::sections::merge_runs(&phrases).0;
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

/// `cues` with the hot cues of `template`; the same when it sets none.
fn with_template(
    cues: &[Cue],
    template: &Template,
    sections: &[Section],
    beats: &[(f64, u16)],
) -> Vec<Cue> {
    let mut cues = cues.to_vec();
    for placed in template.place(sections, beats) {
        let there = cues.iter().position(|c| hot_slot(c) == Some(placed.slot));
        // One there already is kept, or makes room; the very same stays.
        if let Some(i) = there {
            if !template.replace || (cues[i].start - placed.seconds).abs() < 0.001 {
                continue;
            }
            cues.remove(i);
        }
        cues.push(Cue {
            kind: CueKind::Hot(placed.slot as u8),
            start: placed.seconds,
            end: None,
            color: Some(placed.color),
            name: String::new(),
            active: false,
            loop_beats: None,
        });
    }
    cues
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
        let (mut unknown, mut same) = (0, 0);
        for track in ids.iter().filter_map(|&id| self.collection.track(id)) {
            let (sections, beats) = self.sections_and_beats(track);
            if sections.is_empty() || beats.is_empty() {
                unknown += 1;
                continue;
            }
            let after = with_template(&track.cues, &template, &sections, &beats);
            if after == track.cues {
                same += 1;
            } else {
                changes.push((track.id, track.cues.clone(), after));
            }
        }
        for (id, _, after) in &changes {
            self.store_cues(*id, after);
        }
        let mut note = fill(tr("{}: hot cues set in {} track(s)"), &[&template.name, &changes.len()]);
        if same > 0 {
            note += &fill(tr(", {} had nothing to set"), &[&same]);
        }
        if unknown > 0 {
            note += &fill(tr(", {} without sections yet (analyze them first)"), &[&unknown]);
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
        let note = fill(tr("Hot cues as before in {} track(s)"), &[&undone]);
        self.status = Some(note.clone());
        self.cue_templates.note = Some(note);
    }

    /// Makes a template from the hot cues of these tracks, and shows it.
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
            if cues.iter().all(Option::is_none) {
                continue;
            }
            let (sections, beats) = self.sections_and_beats(track);
            if sections.is_empty() || beats.is_empty() {
                unknown += 1;
            } else {
                examples.push(Example { sections, beats, cues });
            }
        }
        let templates = &mut self.config.prefs.cue_templates;
        let view = &mut self.cue_templates;
        view.open = true;
        let name = (1..)
            .map(|n| fill(tr("Learned {}"), &[&n]))
            .find(|name| templates.iter().all(|t| t.name != *name))
            .unwrap_or_default();
        let (template, fits) = learn(name, &examples);
        let mut note = if examples.is_empty() {
            tr("No tracks with both hot cues and sections to learn from").to_owned()
        } else if template.rules.is_empty() {
            fill(tr("No pattern found in the hot cues of {} track(s)"), &[&examples.len()])
        } else {
            fill(tr("Learned from {} track(s)"), &[&examples.len()])
        };
        if unknown > 0 {
            note += &fill(tr(", {} without sections yet (analyze them first)"), &[&unknown]);
        }
        let unclear: Vec<String> = fits
            .iter()
            .filter(|f| template.rules.iter().all(|r| r.slot != f.slot))
            .map(|f| letter(f.slot))
            .collect();
        if !template.rules.is_empty() {
            if !unclear.is_empty() {
                note += &fill(tr("; no pattern for {}"), &[&unclear.join(", ")]);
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
            let cues = track.cues.iter().filter_map(|c| Some((hot_slot(c)?, c.start))).collect();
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
        egui::Window::new(tr("Hot cue templates"))
            .id(egui::Id::new("cue templates"))
            .open(&mut open)
            .default_width(640.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr("Set a track's hot cues by its sections and beat grid."))
                        .small()
                        .weak(),
                );
                ui.horizontal(|ui| {
                    view.shown = view.shown.min(templates.len().saturating_sub(1));
                    let name = templates.get(view.shown).map_or("", |t| t.name.as_str());
                    egui::ComboBox::from_id_salt("cue template").width(180.0).selected_text(name).show_ui(
                        ui,
                        |ui| {
                            for (i, template) in templates.iter().enumerate() {
                                ui.selectable_value(&mut view.shown, i, &template.name);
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
                        preview_strip(ui, template, preview);
                    }
                    template_editor(ui, template, fits.map_or(&[], Vec::as_slice));
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let button = |text: &str| egui::Button::new(fill(text, &[&selected.len()]));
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
                ui.horizontal_wrapped(|ui| {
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
                    learn_all = ui.button(tr("from all tracks with hot cues")).clicked();
                });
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

fn letter(slot: u8) -> String {
    char::from(b'A' + slot).to_string()
}

/// A drop-down of `all` that sets `value`.
fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: (&str, usize),
    value: &mut T,
    all: &[T],
    label: impl Fn(T) -> String,
) {
    egui::ComboBox::from_id_salt(id).width(60.0).selected_text(label(*value)).show_ui(ui, |ui| {
        for &one in all {
            ui.selectable_value(value, one, label(one));
        }
    });
}

/// The template on a track: its sections in their colours with the hot cues
/// on top. Drag a cue to move it, click a section to put one there.
fn preview_strip(ui: &mut Ui, template: &mut Template, track: &Preview) {
    const FLAG: f32 = 16.0;
    let last = track.beats.len() as f32;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width().max(520.0), 62.0), Sense::hover());
    let bar = Rect::from_min_max(pos2(area.left(), area.top() + FLAG + 4.0), area.max);
    let x_of = |beat: i64| bar.left() + beat as f32 / last * bar.width();
    let painter = ui.painter_at(area.expand2(vec2(FLAG, 0.0)));
    let free = (0..HOT_CUES as u8).find(|s| template.rules.iter().all(|r| r.slot != *s));

    let mut add = None;
    for (i, section) in track.sections.iter().enumerate() {
        let (Some(from), Some(to)) =
            (beat_at(&track.beats, section.start), beat_at(&track.beats, section.end))
        else {
            continue;
        };
        let rect = Rect::from_x_y_ranges(x_of(from)..=x_of(to), bar.y_range()).shrink2(vec2(0.5, 0.0));
        let response = ui.interact(rect, ui.id().with(("cue section", i)), Sense::click());
        let strength = if response.hovered() && free.is_some() { 0.75 } else { 0.5 };
        painter.rect_filled(rect, 2.0, section.kind.color().gamma_multiply(strength));
        let font = FontId::proportional(11.0);
        let names = [section.kind.label(), section.kind.short_label()];
        if let Some(text) = names
            .into_iter()
            .map(|n| painter.layout_no_wrap(n, font.clone(), Color32::WHITE))
            .find(|g| g.size().x < rect.width() - 4.0)
        {
            painter.galley(rect.left_top() + vec2(3.0, 2.0), text, Color32::WHITE);
        }
        if let Some(slot) = free {
            let hint = fill(tr("Click: hot cue {} at the start of this section"), &[&letter(slot)]);
            if response.on_hover_text(hint).clicked() {
                add = Rule::at_section(&track.sections, i, slot);
            }
        }
    }
    // The hot cues the track has, as small marks at the bottom.
    for &(slot, seconds) in &track.cues {
        let Some(beat) = beat_at(&track.beats, seconds) else { continue };
        let at = pos2(x_of(beat), bar.bottom());
        painter.line_segment([at, at - vec2(0.0, 12.0)], Stroke::new(1.0_f32, Color32::WHITE));
        let font = FontId::proportional(10.0);
        painter.text(at + vec2(2.0, 0.0), Align2::LEFT_BOTTOM, letter(slot as u8), font, Color32::WHITE);
    }
    // Shift: beat by beat, else by bars.
    let step = if ui.input(|i| i.modifiers.shift) { 1 } else { 4 };
    for (i, rule) in template.rules.iter_mut().enumerate() {
        let Some((from, beat)) = rule.beats_in(&track.sections, &track.beats) else { continue };
        let inside = (0..track.beats.len() as i64).contains(&beat);
        let at = pos2(x_of(beat.clamp(0, track.beats.len() as i64)), area.top());
        let flag = Rect::from_min_size(at - vec2(FLAG / 2.0, 0.0), vec2(FLAG, FLAG));
        let response = ui.interact(flag, ui.id().with(("cue flag", i)), Sense::drag());
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let to = ((pointer.x - bar.left()) / bar.width() * last).clamp(0.0, last - 1.0);
            rule.beats = ((to as i64 - from) as f32 / step as f32).round() as i32 * step;
        }
        let [r, g, b] = rule.color;
        let color = Color32::from_rgb(r, g, b).gamma_multiply(if inside { 1.0 } else { 0.35 });
        painter.line_segment([pos2(at.x, flag.bottom()), pos2(at.x, bar.bottom())], Stroke::new(2.0_f32, color));
        painter.rect_filled(flag, 3.0, color);
        let dark = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 1200;
        let ink = if dark { Color32::BLACK } else { Color32::WHITE };
        painter.text(flag.center(), Align2::CENTER_CENTER, letter(rule.slot), FontId::proportional(12.0), ink);
        response
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text(tr("Drag to move it by bars; hold Shift for single beats"));
    }
    if let Some(rule) = add {
        template.rules.push(rule);
    }
    let hint = if track.id.is_none() {
        tr("Select a track with sections in the library to see it on that one.")
    } else {
        tr("White marks: the hot cues it has now.")
    };
    ui.label(RichText::new(format!("{} · {hint}", track.title)).small().weak());
}

fn template_editor(ui: &mut Ui, template: &mut Template, fits: &[Fit]) {
    ui.horizontal(|ui| {
        ui.label(tr("Name:"));
        ui.add(egui::TextEdit::singleline(&mut template.name).desired_width(200.0));
    });
    let mut remove = None;
    egui::Grid::new("cue rules").num_columns(9).spacing([8.0, 6.0]).show(ui, |ui| {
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
        ui.label("");
        ui.end_row();
        let slots: Vec<u8> = (0..HOT_CUES as u8).collect();
        for (i, rule) in template.rules.iter_mut().enumerate() {
            choice(ui, ("cue", i), &mut rule.slot, &slots, letter);
            ui.color_edit_button_srgb(&mut rule.color);
            ui.add(egui::DragValue::new(&mut rule.beats).range(-1024..=1024).speed(1.0))
                .on_hover_text(tr("Minus: that many beats before; 0: right there"));
            choice(ui, ("edge", i), &mut rule.edge, &Edge::ALL, |e| e.label().to_owned());
            let whole = rule.part == Part::Track;
            ui.add_enabled_ui(!whole, |ui| {
                choice(ui, ("pick", i), &mut rule.pick, &Pick::ALL, |p| p.label().to_owned());
            });
            choice(ui, ("part", i), &mut rule.part, &Part::ALL, |p| p.label().to_owned());
            ui.add_enabled(!whole, egui::Checkbox::without_text(&mut rule.together))
                .on_hover_text(tr("Several of these sections right after each other count as one long one"));
            if ui.small_button("✖").on_hover_text(tr("Remove")).clicked() {
                remove = Some(i);
            }
            if let Some(fit) = fits.iter().find(|f| f.slot == rule.slot) {
                ui.label(RichText::new(fill(tr("{} % fit"), &[&fit.percent()])).small().weak())
                    .on_hover_text(fill(tr("As learned: right on the beat in {} of {} tracks"), &[&fit.hits, &fit.of]));
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        template.rules.remove(i);
    }
    ui.horizontal(|ui| {
        let free = (0..HOT_CUES as u8).find(|s| template.rules.iter().all(|r| r.slot != *s));
        if ui.add_enabled(free.is_some(), egui::Button::new(tr("Add hot cue"))).clicked() {
            template.rules.push(Rule { slot: free.unwrap_or(0), ..Rule::default() });
        }
        ui.checkbox(&mut template.replace, tr("Replace hot cues already there"))
            .on_hover_text(tr("Off: only empty pads get a hot cue"));
    });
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
        let mut template = Template::defaults().remove(0);
        let hot = |cues: &[Cue]| {
            let mut hot: Vec<_> =
                cues.iter().filter_map(|c| Some((hot_slot(c)?, c.start, c.name.is_empty()))).collect();
            hot.sort_by_key(|c| c.0);
            hot
        };
        let kept = with_template(&own, &template, &sections, &beats);
        assert_eq!(hot(&kept), [(0, 16.0, true), (1, 5.0, false), (2, 48.0, false), (4, 64.0, true)]);
        template.replace = true;
        let replaced = with_template(&own, &template, &sections, &beats);
        // C was there already: it stays, name and all.
        assert_eq!(hot(&replaced), [(0, 16.0, true), (1, 32.0, true), (2, 48.0, false), (4, 64.0, true)]);
        // Memory cues aren't touched, and doing it again changes nothing.
        assert_eq!(replaced[0], own[0]);
        assert_eq!(with_template(&replaced, &template, &sections, &beats), replaced);
        assert_eq!(with_template(&own, &template, &[], &beats), own);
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
                sets[track.id as usize % 2].push(Example { sections, beats, cues });
            }
        }
        let started = std::time::Instant::now();
        let (template, fits) = learn("half".into(), &sets[0]);
        println!("{} tracks, {:?}", sets[0].len(), started.elapsed());
        for rule in &template.rules {
            let fit = fits.iter().find(|f| f.slot == rule.slot).unwrap();
            let slot = usize::from(rule.slot);
            let (mut hits, mut of) = (0, 0);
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
