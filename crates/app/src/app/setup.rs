//! The setup page of the first start (and again from the Layout menu): the
//! language; the view, each choice shown on the app itself, made smaller, with
//! example tracks loaded, and the skin; stems, with a model to download; and the libraries of
//! other DJ apps found on this computer.

use std::path::PathBuf;

use crate::gui::{Show as _, ShowOn as _};
use super::{RofLoxBoxApp, WARN};
use crate::lang::{Text, data, fill, keep, msg, tr};
use crate::layout::LayoutPreset;
use crate::gui::{self as egui, Align, Color32, Layout, RichText, Sense, Stroke, emath::TSTransform, pos2, vec2};

/// The page while it is open.
#[derive(Default)]
pub(super) struct Setup {
    page: Page,
    /// The view chosen, by its place in [`LayoutPreset::choices`].
    view: usize,
    /// The view the page starts with is on the screen.
    shown: bool,
    found: Libraries,
    /// An import was started here: how it went shows on the page.
    imported: bool,
    /// rekordbox's library was read once, whether or not that worked.
    rekordbox_tried: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Language,
    View,
    Stems,
    Libraries,
}

/// The libraries of other DJ apps on this computer.
#[derive(Default)]
struct Libraries {
    rekordbox: bool,
    serato: Vec<PathBuf>,
}

/// The choices' width beside the preview.
const PANEL: f32 = 360.0;
/// The width of the pages without one.
const WIDE: f32 = 560.0;
const MARGIN: f32 = 24.0;
const OK: Color32 = Color32::from_rgb(110, 200, 120);

impl Setup {
    /// Test aid: `ROFLOXBOX_SETUP=n` starts at the view with choice `n`,
    /// `stems` and `libraries` at those pages (also when setup was done
    /// before).
    pub(super) fn new() -> Self {
        let asked = std::env::var("ROFLOXBOX_SETUP").unwrap_or_default();
        let view = asked.parse().ok();
        let page = match asked.as_str() {
            "stems" => Page::Stems,
            "libraries" => Page::Libraries,
            _ if view.is_some() || crate::lang::DEFAULT != crate::lang::ENGLISH => Page::View,
            _ => Page::Language,
        };
        Self { page, view: view.unwrap_or(0), ..Self::default() }
    }
}

impl RofLoxBoxApp {
    pub(super) fn setup_open(&self) -> bool {
        !self.config.setup_done || self.config.before_setup.is_some()
    }

    /// Opens the page again. Tracks on the decks stay there; the examples go
    /// on the empty ones.
    pub(super) fn setup_again(&mut self) {
        self.config.begin_setup();
        self.editing_layout = false;
        self.tour = None;
        // Nothing changes until a language is chosen.
        self.setup = Setup { shown: true, ..Setup::default() };
        self.find_libraries();
    }

    /// The button that opens the page again; returns whether it did.
    pub(super) fn setup_again_button(&mut self, ui: &mut egui::Ui) -> bool {
        // Not in the middle of a set: the page covers the decks.
        let playing = self.engine.as_ref().is_some_and(|e| (0..self.decks.len()).any(|d| e.is_playing(d)));
        let clicked = ui
            .add_enabled(!playing, egui::Button::new(tr("Run setup again…")))
            .on_hover_text(tr("The language, the layout, stems and your libraries, as at the first start; you can cancel it"))
            .on_disabled_hover_text(tr("Stop the decks first"))
            .clicked();
        if clicked {
            self.setup_again();
        }
        clicked
    }

    /// Leaves the page opened again, with everything as it was.
    fn cancel_setup(&mut self, ctx: &egui::Context) {
        self.config.cancel_setup();
        crate::lang::set(&self.config.prefs.language);
        crate::widgets::apply_theme(ctx, &self.config.prefs);
        self.close_setup(ctx);
    }

    /// Draws the page over everything; tours wait until it is done.
    pub(super) fn setup_page(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        // Once the language is chosen: their titles are in it.
        let decks = if self.setup.page == Page::View { self.shown_decks() } else { Vec::new() };
        for deck in decks {
            if self.decks[deck].track.is_none() && !self.decks[deck].is_settling() {
                self.decks[deck].start_load_example(deck, ctx);
            }
        }
        if !self.setup.shown {
            self.setup.shown = true;
            self.show_setup_view(self.setup.view);
            self.find_libraries();
        }
        // The app itself, as large as fits beside the choices.
        let preview = (self.setup.page == Page::View).then(|| {
            let room = screen.size() - vec2(PANEL + 3.0 * MARGIN, 2.0 * MARGIN);
            let scale = (room.x / screen.width()).min(room.y / screen.height()).max(0.2);
            let size = screen.size() * scale;
            let min = pos2(screen.left() + MARGIN, screen.center().y - size.y / 2.0);
            (egui::Rect::from_min_size(min, size), scale)
        });
        let transform = preview.map_or(TSTransform::IDENTITY, |(rect, scale)| {
            TSTransform::new(rect.min - screen.min * scale, scale)
        });
        ctx.set_transform_layer(egui::LayerId::background(), transform);

        let area = egui::Area::new(egui::Id::new("setup")).fixed_pos(screen.min).constrain(false);
        area.show_in(ctx, |ui| {
            // Takes every click, also those on the preview.
            ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            let fill = ui.visuals().panel_fill;
            let panel = match preview {
                None => {
                    ui.painter().rect_filled(screen, 0.0, fill);
                    egui::Rect::from_center_size(screen.center(), vec2(WIDE, screen.height() - 2.0 * MARGIN))
                }
                Some((rect, _)) => {
                    // Everything but the preview.
                    for side in [
                        screen.with_max_x(rect.left()),
                        screen.with_min_x(rect.right()),
                        screen.with_max_y(rect.top()),
                        screen.with_min_y(rect.bottom()),
                    ] {
                        ui.painter().rect_filled(side, 0.0, fill);
                    }
                    let frame = Stroke::new(1.0_f32, crate::skin::gray(90));
                    ui.painter().rect_stroke(rect, crate::skin::corner(2.0), frame, egui::StrokeKind::Outside);
                    // Level with the preview, if that leaves room for them.
                    let top = rect.top().min(screen.bottom() - 800.0).max(screen.top() + MARGIN);
                    egui::Rect::from_min_max(
                        pos2(rect.right() + MARGIN, top),
                        screen.max - vec2(MARGIN, MARGIN),
                    )
                }
            };
            let builder = egui::UiBuilder::new().max_rect(panel).layout(Layout::top_down(Align::Min));
            ui.scope_builder(builder, |ui| {
                egui::ScrollArea::vertical().show_in(ui, |ui| match self.setup.page {
                    Page::Language => self.setup_language(ui),
                    Page::View => self.setup_view(ui),
                    Page::Stems | Page::Libraries => {
                        // Room for larger text than beside the preview.
                        for style in [egui::TextStyle::Body, egui::TextStyle::Button] {
                            if let Some(font) = ui.style_mut().text_styles.get_mut(&style) {
                                font.size *= 1.2;
                            }
                        }
                        ui.add_space((ui.clip_rect().height() * 0.12).max(0.0));
                        match self.setup.page {
                            Page::Stems => self.setup_stems(ui),
                            _ => self.setup_libraries(ui),
                        }
                    }
                });
            });
        });
    }

    fn setup_language(&mut self, ui: &mut egui::Ui) {
        // Each language with the title in it: read once.
        let id = egui::Id::new("setup languages");
        let languages: std::sync::Arc<Vec<(String, String, Text)>> = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| {
            let texts = |(code, name): (String, String)| {
                let title = crate::lang::text_in(&code, msg("Choose your language"));
                (code, name, title)
            };
            let all = std::sync::Arc::new(crate::lang::all().into_iter().map(texts).collect());
            ui.data_mut(|d| d.insert_temp(id, std::sync::Arc::clone(&all)));
            all
        });
        ui.vertical_centered(|ui| {
            ui.add_space((ui.clip_rect().height() * 0.25).max(0.0));
            ui.label(RichText::new(keep!("RofLoxBox")).strong().size(30.0));
            ui.add_space(16.0);
            let mut titles: Vec<&Text> = languages.iter().map(|(_, _, title)| title).collect();
            titles.dedup();
            for title in titles {
                ui.label(RichText::new(title).size(17.0));
            }
            ui.add_space(12.0);
            for (code, name, _) in languages.iter() {
                let button = egui::Button::new(RichText::new(data(name)).size(16.0));
                if ui.add_sized([260.0, 40.0], button).clicked() {
                    self.config.prefs.language = code.clone();
                    crate::lang::set(code);
                    self.setup.page = Page::View;
                    self.setup.view = 0;
                    self.show_setup_view(0);
                }
                ui.add_space(4.0);
            }
            if self.config.before_setup.is_some() {
                ui.add_space(12.0);
                if ui.add_sized([260.0, 32.0], egui::Button::new(tr("Cancel"))).clicked() {
                    self.cancel_setup(ui.ctx());
                }
            }
        });
    }

    fn setup_view(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(tr("Choose how it looks")).strong().size(22.0));
        ui.label(RichText::new(tr("You can change it any time in the Layout menus and in Settings > View.")).weak());
        ui.add_space(12.0);
        let four = self.config.four_decks;
        // What was clicked: the view, and for how many decks.
        let mut picked = None;
        for (i, (preset, about)) in LayoutPreset::choices(four).into_iter().enumerate() {
            let on = i == self.setup.view;
            // The card's click is sensed under its buttons, which take theirs.
            let card = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
                egui::Frame::new()
                    .fill(if on { crate::skin::accent().gamma_multiply(0.35) } else { ui.visuals().faint_bg_color })
                    .stroke(Stroke::new(1.0_f32, if on { crate::skin::accent() } else { crate::skin::gray(70) }))
                    .corner_radius(crate::skin::corner(6.0))
                    .inner_margin(12.0)
                    .show_in(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(data(&preset.name)).strong().size(16.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                for (count, label) in [(true, tr("4 decks")), (false, tr("2 decks"))] {
                                    if ui.selectable_label(on && four == count, label).clicked() {
                                        picked = Some((i, count));
                                    }
                                }
                            });
                        });
                        ui.label(about);
                    });
            });
            if card.response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                picked = Some((i, four));
            }
            ui.add_space(4.0);
        }
        if let Some((i, four)) = picked {
            self.config.four_decks = four;
            self.setup.view = i;
            self.show_setup_view(i);
        }
        ui.add_space(8.0);
        ui.label(RichText::new(tr("Pick your colors")).strong().size(16.0));
        let prefs = &mut self.config.prefs;
        let before = (prefs.chosen_skin(), prefs.corners);
        crate::prefs_view::skin_cards(ui, prefs);
        ui.add_space(4.0);
        crate::prefs_view::corner_choice(ui, prefs);
        if (prefs.chosen_skin(), prefs.corners) != before {
            crate::widgets::apply_theme(ui.ctx(), prefs);
        }
        self.setup_buttons(ui, Page::Language, Some(Page::Stems));
    }

    /// What stems are and cost, and a model to download.
    fn setup_stems(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(tr("Stems")).strong().size(22.0));
        ui.label(tr("Stems split a track into vocals, bass, drums and the rest while it plays: take the vocals out, or mix only the drums into the next track."));
        ui.add_space(12.0);
        ui.label(RichText::new(tr("What to expect")).strong());
        for text in [
            tr("The graphics chip or processor works hard while a track is being separated. On an older laptop it can get slow, and the battery drains faster."),
            tr("A new track's stems take a moment to be ready."),
            tr("It isn't perfect: a bit of one part can be heard in another."),
        ] {
            ui.horizontal_top(|ui| {
                ui.label(keep!("•"));
                ui.add(egui::Label::new(text).wrap());
            });
        }
        ui.add_space(16.0);
        let offer = &crate::stems::download::BUILT_IN[0];
        if let Some(download) = &self.stem_download {
            ui.add(egui::ProgressBar::new(download.progress()).show_percentage());
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Downloading; you can go on meanwhile.")).weak());
                if ui.small_button(tr("Stop")).clicked() {
                    download.cancel();
                }
            });
        } else if let Some(model) = self.stem_model() {
            ui.label(RichText::new(fill(tr("{} is ready"), &[&data(&model.name)])).color(OK));
        } else {
            let label = fill(tr("Download stems ({} MB)"), &[&offer.megabytes()]);
            let button = egui::Button::new(RichText::new(label).size(16.0));
            if ui.add_sized([ui.available_width(), 40.0], button).clicked() {
                self.collection_view.error = None;
                self.stem_download =
                    Some(crate::stems::download::Download::start(offer, crate::stems::models_dir()));
            }
            ui.label(RichText::new(tr("Without it everything else works the same. You can also get it later, in Settings > Stems.")).weak());
        }
        self.setup_error(ui);
        self.setup_buttons(ui, Page::View, Some(Page::Libraries));
    }

    /// The user's music: rekordbox's library is used when there is one (and
    /// saved into, for those with a backup); others can be imported.
    fn setup_libraries(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(tr("Your music")).strong().size(22.0));
        ui.add_space(12.0);
        let reading = self.collection_view.reading_library();
        if self.setup.found.rekordbox {
            self.setup_rekordbox(ui, reading);
        } else if import_button(ui, tr("Import a rekordbox export file…"), reading)
            .on_hover_text(tr("rekordbox: File > Export Collection in xml format"))
            .clicked()
        {
            self.collection_view.error = None;
            self.setup.imported |= self.choose_xml();
        }
        // Found by itself, or picked.
        let found = self.setup.found.serato.clone();
        for serato in &found {
            let place = serato.parent().unwrap_or(serato).display();
            if import_button(ui, tr("Import Serato"), reading)
                .on_hover_text(fill(tr("Import Serato library ({})"), &[&place]))
                .clicked()
            {
                self.setup.imported = true;
                self.collection_view.error = None;
                self.import_serato(serato.clone());
            }
        }
        if found.is_empty()
            && import_button(ui, tr("Import Serato…"), reading)
                .on_hover_text(tr("Choose a _Serato_ folder (or the folder or drive it is in)"))
                .clicked()
        {
            self.collection_view.error = None;
            self.setup.imported |= self.choose_serato();
        }
        if reading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Importing; you can go on meanwhile."));
            });
        } else if self.setup.imported
            && self.collection_view.error.is_none()
            && let Some(status) = &self.status
        {
            ui.label(RichText::new(status).color(OK));
        }
        self.setup_error(ui);
        ui.label(RichText::new(tr("You can also do this later, from the COLLECTION menu.")).weak());
        self.setup_buttons(ui, Page::Stems, None);
    }

    /// rekordbox's library, found here: used without asking at the first
    /// start; saving into it only with a backup made.
    fn setup_rekordbox(&mut self, ui: &mut egui::Ui, reading: bool) {
        let read = self.collection.rekordbox_count.is_some();
        let first = self.config.before_setup.is_none();
        let start = first && !read && !reading && !self.setup.rekordbox_tried;
        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .stroke(Stroke::new(1.0_f32, crate::skin::gray(70)))
            .corner_radius(crate::skin::corner(6.0))
            .inner_margin(12.0)
            .show_in(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr("We found your rekordbox library")).strong().size(16.0));
                if !read && !reading && !start {
                    let again = import_button(ui, tr("Use it"), false).clicked();
                    if again {
                        self.use_rekordbox();
                    }
                    return;
                }
                ui.label(tr("Your tracks, playlists and cues will be here too."));
                ui.add_space(8.0);
                ui.checkbox(
                    &mut self.config.prefs.rekordbox_write,
                    tr("Save my changes back to rekordbox"),
                );
                ui.label(
                    RichText::new(tr("Make a backup first! In rekordbox: File > Library > Backup Library."))
                        .color(WARN),
                );
            });
        ui.add_space(6.0);
        if start {
            self.use_rekordbox();
        }
    }

    fn use_rekordbox(&mut self) {
        self.setup.rekordbox_tried = true;
        self.setup.imported = true;
        self.collection_view.error = None;
        self.config.prefs.rekordbox_at_start = true;
        self.import_rekordbox_db(true);
    }

    /// Why a download or an import didn't work.
    fn setup_error(&self, ui: &mut egui::Ui) {
        if let Some(error) = &self.collection_view.error {
            ui.add_space(4.0);
            ui.label(RichText::new(error).color(WARN));
        }
    }

    /// Back, and on to `next`; after the last page, Start.
    fn setup_buttons(&mut self, ui: &mut egui::Ui, back: Page, next: Option<Page>) {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add_sized([100.0, 40.0], egui::Button::new(tr("Back"))).clicked() {
                self.turn_to(back);
            }
            let label = if next.is_some() { tr("Next") } else { tr("Start") };
            let on = egui::Button::new(RichText::new(label).strong().size(16.0)).fill(crate::skin::accent());
            if ui.add_sized([ui.available_width(), 40.0], on).clicked() {
                match next {
                    Some(page) => self.turn_to(page),
                    None => self.finish_setup(ui.ctx()),
                }
            }
        });
        if self.config.before_setup.is_some() {
            ui.add_space(4.0);
            let cancel = egui::Button::new(tr("Cancel"));
            if ui
                .add_sized([ui.available_width(), 32.0], cancel)
                .on_hover_text(tr("Everything back as it was before the setup; what was downloaded or imported stays"))
                .clicked()
            {
                self.cancel_setup(ui.ctx());
            }
        }
    }

    fn turn_to(&mut self, page: Page) {
        self.setup.page = page;
        if page == Page::Language {
            self.eject_examples();
        }
    }

    fn find_libraries(&mut self) {
        self.setup.found = Libraries {
            rekordbox: self.rekordbox_db().is_some_and(|p| p.is_file()),
            serato: rofloxbox_library::serato::find(),
        };
    }

    /// Switches to choice `i`, for two and for four decks.
    fn show_setup_view(&mut self, i: usize) {
        for four in [false, true] {
            let Some((preset, _)) = LayoutPreset::choices(four).into_iter().nth(i) else { return };
            self.config.presets_used[usize::from(four)] = preset.key();
            *self.config.deck_layout_mut(four) = preset.layout;
            if let Some(view) = preset.view {
                self.config.set_view(view);
            }
        }
    }

    /// Takes the example tracks off the decks (one loaded from a controller
    /// meanwhile stays).
    fn eject_examples(&mut self) {
        if let Some(engine) = self.engine.as_mut() {
            for deck in &mut self.decks {
                if deck.has_example() {
                    deck.eject(engine);
                }
            }
        }
    }

    /// Keeps what was chosen; the example tracks go.
    fn finish_setup(&mut self, ctx: &egui::Context) {
        let first = !self.config.setup_done;
        self.config.setup_done = true;
        self.config.before_setup = None;
        // As at any start: with no library here, a new one is made.
        if first
            && self.config.prefs.rekordbox_at_start
            && !self.setup.found.rekordbox
            && !self.collection_view.reading_library()
        {
            self.rekordbox_at_start();
        }
        self.close_setup(ctx);
    }

    fn close_setup(&mut self, ctx: &egui::Context) {
        ctx.set_transform_layer(egui::LayerId::background(), TSTransform::IDENTITY);
        self.eject_examples();
        self.config.save();
    }
}

fn import_button(ui: &mut egui::Ui, label: Text, busy: bool) -> egui::Response {
    let size = vec2(ui.available_width(), 40.0);
    let button = egui::Button::new(RichText::new(label).size(16.0));
    let response = ui.add_enabled_ui(!busy, |ui| ui.add_sized(size, button)).inner;
    ui.add_space(4.0);
    response
}
