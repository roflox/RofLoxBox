//! The Deck, Mixer, Analysis, EDIT and View pages of the Settings window.

use crate::gui::{Choices as _, Show as _, Unit as _, Worded as _};
use crate::skin::{Corners, Skin};
use crate::lang::{Text, data, fill, keep, tr};
use crate::gui::{self as egui, RichText, Ui};

use crate::config::{CrossfaderCurveSetting, DrawEngine, FaderCurveSetting, Preferences, Theme};
use crate::deck::TempoRange;
use crate::widgets::help;

/// Pages of the Settings window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrefsTab {
    /// The language, and the setup page again.
    #[default]
    General,
    Deck,
    Mixer,
    Analysis,
    Edit,
    Keyboard,
    Stems,
    Library,
    /// Theme, sizes, key display and the Layout menu.
    #[serde(alias = "appearance")]
    View,
    /// How the waveforms are drawn and look.
    Waveforms,
    Audio,
}

impl PrefsTab {
    pub const ALL: [PrefsTab; 11] = [
        PrefsTab::General,
        PrefsTab::Deck,
        PrefsTab::Mixer,
        PrefsTab::Analysis,
        PrefsTab::Edit,
        PrefsTab::Keyboard,
        PrefsTab::Stems,
        PrefsTab::Library,
        PrefsTab::View,
        PrefsTab::Waveforms,
        PrefsTab::Audio,
    ];

    pub fn label(self) -> Text {
        match self {
            PrefsTab::General => tr("General"),
            PrefsTab::Deck => tr("Deck"),
            PrefsTab::Mixer => tr("Mixer"),
            PrefsTab::Analysis => tr("Analysis"),
            PrefsTab::Edit => keep!("EDIT"),
            PrefsTab::Keyboard => tr("Keyboard"),
            PrefsTab::Stems => tr("Stems"),
            PrefsTab::Library => tr("Library"),
            PrefsTab::View => tr("View"),
            PrefsTab::Waveforms => tr("Waveforms"),
            PrefsTab::Audio => tr("Audio"),
        }
    }
}

/// A titled group; `help` (if any) sits behind a "?" after the title.
fn section(ui: &mut Ui, title: Text, help: Text, body: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&title).strong().size(15.0));
        if !help.is_empty() {
            crate::widgets::help(ui, help);
        }
    });
    ui.indent(&*title, body);
}

/// Lock / Unlock radio buttons; returns whether it changed.
fn lock(ui: &mut Ui, locked: &mut bool) -> bool {
    let before = *locked;
    ui.horizontal(|ui| {
        ui.radio_value(locked, true, tr("Lock"));
        ui.radio_value(locked, false, tr("Unlock"));
    });
    *locked != before
}

/// The language; returns whether anything changed.
pub fn general_prefs(ui: &mut Ui, p: &mut Preferences) -> bool {
    let before = p.clone();
    section(ui, tr("Language"), tr("Texts without a translation show in English."), |ui| {
        ui.horizontal(|ui| {
            let languages = crate::lang::all();
            let now = languages.iter().find(|(code, _)| *code == p.language);
            egui::ComboBox::from_id_salt("language")
                .worded(now.map_or(keep!("English"), |(_, name)| data(name)))
                .choices(ui, |ui| {
                    for (code, name) in &languages {
                        ui.selectable_value(&mut p.language, code.clone(), data(name));
                    }
                });
            let folder = ui.button(tr("Open languages folder")).on_hover_text(tr(
                "To change a language, copy its file from the built-in folder there next to that folder, edit it and click Reload. To add one, copy en.toml and name it by its code, like de.toml",
            ));
            if ui
                .button(tr("Reload"))
                .on_hover_text(tr("Looks for language files again, and shows changes to the chosen one"))
                .clicked()
            {
                crate::lang::reload(&p.language);
            }
            if folder.clicked() {
                let dir = crate::lang::folder();
                crate::lang::write_built_in();
                crate::app::open_folder(&dir);
            }
        });
    });
    *p != before
}

/// The skins to choose from.
pub fn skin_cards(ui: &mut Ui, p: &mut Preferences) {
    ui.horizontal_wrapped(|ui| {
        let chosen = p.chosen_skin();
        for skin in Skin::ALL.into_iter().chain(crate::own_skins::list()) {
            if crate::widgets::skin_card(ui, skin, chosen == skin).clicked() {
                p.choose_skin(skin);
            }
        }
    });
}

/// Making, importing, changing and exporting skins of one's own; returns
/// whether the one in use changed.
fn own_skins(ui: &mut Ui, p: &mut Preferences) -> bool {
    use crate::own_skins as own;
    let note = ui.id().with("skin note");
    let asked = ui.id().with("delete skin");
    let mut went: Option<(anyhow::Result<Skin>, fn(&Text) -> Text)> = None;
    let skin = p.chosen_skin();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let hover = tr("Makes a copy of the chosen skin and lets you pick its colors");
        if ui.button(tr("Make my own…")).on_hover_text(hover).clicked() {
            went = Some((own::copy(skin), |why| fill(tr("The skin couldn't be made: {}"), &[why])));
        }
        if ui.button(tr("Import a skin…")).clicked()
            && let Some(path) =
                rfd::FileDialog::new().add_filter(tr("RofLoxBox skin"), &["toml"]).pick_file()
        {
            went = Some((own::import(&path), |why| fill(tr("Not imported: {}"), &[why])));
        }
    });
    if let Some((result, failed)) = went {
        let text = match result {
            Ok(skin) => {
                p.choose_skin(skin);
                Text::EMPTY
            }
            Err(err) => failed(&crate::lang::why(&err)),
        };
        ui.data_mut(|d| {
            d.insert_temp(note, text);
            d.remove::<bool>(asked);
        });
        return true;
    }
    let mut changed = false;
    if let Some(before) = own::look(skin) {
        let mut look = before.clone();
        let mut said = None;
        ui.group(|ui| {
            skin_colors(ui, &mut look);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Export…")).on_hover_text(tr("Saves the skin as a file to share")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name(format!("{}.toml", own::file_name(&look.name, |_| false)))
                        .add_filter(tr("RofLoxBox skin"), &["toml"])
                        .save_file()
                {
                    said = Some(match own::export(&look, &path) {
                        Ok(()) => fill(tr("Exported {}"), &[&data(&look.name)]),
                        Err(err) => fill(tr("Not exported: {}"), &[&crate::lang::why(&err)]),
                    });
                }
                if !ui.data(|d| d.get_temp(asked).unwrap_or(false)) {
                    if ui.button(tr("Delete")).clicked() {
                        ui.data_mut(|d| d.insert_temp(asked, true));
                    }
                    return;
                }
                ui.label(fill(tr("Delete {}?"), &[&data(&look.name)]));
                if ui.button(tr("Delete it")).clicked() {
                    match own::delete(skin) {
                        Ok(()) => {
                            p.choose_skin(p.skin);
                            changed = true;
                        }
                        Err(err) => said = Some(crate::lang::why(&err)),
                    }
                    ui.data_mut(|d| d.remove::<bool>(asked));
                }
                if ui.button(tr("Cancel")).clicked() {
                    ui.data_mut(|d| d.remove::<bool>(asked));
                }
            });
        });
        if look != before && !changed {
            own::change(skin, look);
            changed = true;
        }
        // Not on every step of a drag.
        if !ui.input(|i| i.pointer.any_down())
            && let Err(err) = own::save()
        {
            said = Some(fill(tr("The skin couldn't be saved: {}"), &[&crate::lang::why(&err)]));
        }
        if let Some(said) = said {
            ui.data_mut(|d| d.insert_temp(note, said));
        }
    }
    if let Some(text) = ui.data(|d| d.get_temp::<Text>(note)).filter(|t| !t.is_empty()) {
        ui.label(text);
    }
    changed
}

/// A skin's name and colors, to change.
fn skin_colors(ui: &mut Ui, look: &mut crate::own_skins::Look) {
    use crate::own_skins::{BRIGHTNESS, NAME_CHARS};
    egui::Grid::new("own skin").num_columns(2).show_in(ui, |ui| {
        ui.label(tr("Name"));
        ui.add(egui::TextEdit::singleline(&mut look.name).char_limit(NAME_CHARS).desired_width(180.0));
        ui.end_row();
        ui.label(tr("Background"));
        ui.horizontal(|ui| {
            ui.color_edit_button_srgb(&mut look.background.0);
            ui.add(egui::Slider::new(&mut look.strength, 0.0..=1.0).show_value(false).worded(tr("Color")));
            ui.add(egui::Slider::new(&mut look.brightness, BRIGHTNESS).show_value(false).worded(tr("Brightness")));
        });
        ui.end_row();
        for (name, color) in [
            (tr("Lit buttons"), &mut look.accent),
            (tr("Knobs"), &mut look.knob),
            (tr("Selected row, dark theme"), &mut look.selected_dark),
            (tr("Selected row, light theme"), &mut look.selected_light),
        ] {
            ui.label(name);
            ui.color_edit_button_srgb(&mut color.0);
            ui.end_row();
        }
        ui.label(tr("Decks"));
        ui.horizontal(|ui| {
            for (n, color) in look.decks.iter_mut().enumerate() {
                ui.label(keep!("{}", n + 1));
                ui.color_edit_button_srgb(&mut color.0);
            }
        });
        ui.end_row();
        ui.label(tr("Stems"));
        ui.horizontal(|ui| {
            let names = [tr("Vocals"), tr("Instruments"), tr("Bass"), tr("Drums")];
            for (name, color) in names.into_iter().zip(&mut look.stems) {
                ui.color_edit_button_srgb(&mut color.0).on_hover_text(name);
            }
        });
        ui.end_row();
        ui.label(tr("Panels"));
        ui.checkbox(&mut look.on_black, tr("On black, without outlines"));
        ui.end_row();
        ui.label(tr("One color"));
        ui.checkbox(&mut look.one_color, tr("Tempo rings, Q and loops like the lit buttons"));
        ui.end_row();
    });
}

/// How round corners are.
pub fn corner_choice(ui: &mut Ui, p: &mut Preferences) {
    ui.horizontal(|ui| {
        ui.radio_value(&mut p.corners, Corners::Square, tr("Square"));
        ui.radio_value(&mut p.corners, Corners::Soft, tr("Slightly rounded"));
        ui.radio_value(&mut p.corners, Corners::Round, tr("Round"));
    });
}

/// How things look: theme, sizes, keys; returns whether anything changed.
/// `restart`: set when "Restart now" is clicked.
pub fn view_prefs(ui: &mut Ui, config: &mut crate::config::Config, restart: &mut bool) -> bool {
    let before = config.prefs.clone();
    let mut recolored = false;
    let p = &mut config.prefs;
    section(ui, tr("Theme"), tr("Waveforms stay dark."), |ui| {
        ui.radio_value(&mut p.theme, Theme::Dark, tr("Dark"));
        ui.radio_value(&mut p.theme, Theme::Light, tr("Light"));
        ui.radio_value(&mut p.theme, Theme::System, tr("System"))
            .on_hover_text(tr("Follows the system"));
    });
    section(ui, tr("Skin"), tr("Each one is there in dark and light. CUE, PLAY and hot cues keep their colors."), |ui| {
        skin_cards(ui, &mut config.prefs);
        recolored = own_skins(ui, &mut config.prefs);
        if let Some(skin) = crate::presets::SkinRef::of(config.prefs.chosen_skin()) {
            recolored |= crate::app::linked_views(ui, config, &crate::presets::Link::Skin(skin));
        }
    });
    let p = &mut config.prefs;
    section(ui, tr("Corners"), Text::EMPTY, |ui| {
        corner_choice(ui, p);
    });
    section(
        ui,
        tr("Drawing engine"),
        tr("What draws the window. Try another if the screen flickers or stays \
         blank. Used from the next start; one that can't open the window is \
         given up for Automatic at the start after."),
        |ui| {
            for &engine in DrawEngine::choices() {
                let label = if engine == DrawEngine::Automatic {
                    crate::lang::fill(tr("Automatic ({})"), &[&engine.resolved().name()])
                } else {
                    engine.name().clone()
                };
                ui.radio_value(&mut p.draw_engine, engine, label);
            }
            let running = crate::DRAW_ENGINE.get().copied().unwrap_or_default();
            if running.resolved() != p.draw_engine.resolved() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(fill(tr("Now drawn with {}: restart to switch"), &[&running.resolved().name()]))
                        .small()
                        .weak(),
                    );
                    *restart = ui
                        .button(tr("Restart now"))
                        .on_hover_text(
                            tr("Saves and quits, then starts again with the same tracks \
                             loaded. Playback stops; a recording running is finished."),
                        )
                        .clicked();
                });
            }
        },
    );
    section(ui, tr("Text size"), tr("Lists, menus and windows; not deck labels."), |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut p.text_scale, 50..=200).unit(keep!(" %")).step_by(5.0));
            if ui.add_enabled(p.text_scale != 100, egui::Button::new(tr("Reset"))).clicked() {
                p.text_scale = 100;
            }
        });
    });
    section(ui, tr("Button size"), tr("The decks' buttons and pads: smaller fits more on screen."), |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut p.button_scale, 50..=150).unit(keep!(" %")).step_by(5.0));
            if ui.add_enabled(p.button_scale != 100, egui::Button::new(tr("Reset"))).clicked() {
                p.button_scale = 100;
            }
        });
    });
    section(ui, tr("Tempo display size"), tr("The ring with the BPM by each deck."), |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut p.tempo_display_scale, 50..=200).unit(keep!(" %")).step_by(5.0));
            if ui.add_enabled(p.tempo_display_scale != 100, egui::Button::new(tr("Reset"))).clicked() {
                p.tempo_display_scale = 100;
            }
        });
    });
    section(ui, tr("Key display format"), tr("On decks and in lists."), |ui| {
        use crate::deck::KeyNotation;
        ui.radio_value(&mut p.key_notation, KeyNotation::Alphanumeric, tr("Alphanumeric (4A, 8B)"));
        ui.radio_value(&mut p.key_notation, KeyNotation::Classic, tr("Classic (Fm, C)"));
        ui.horizontal(|ui| {
            ui.checkbox(&mut p.highlight_compatible_keys, tr("Highlight compatible keys in the track lists"));
            help(ui, tr("Keys that mix with the master deck's turn green."));
        });
    });
    recolored || *p != before
}

/// How the waveforms are drawn and look; returns whether anything changed.
pub fn waveform_prefs(ui: &mut Ui, p: &mut Preferences, drawing: &mut crate::waveform::WaveformDrawing) -> bool {
    use crate::waveform::WaveformDrawing;
    let (before, drawing_before) = (p.clone(), *drawing);
    section(
        ui,
        tr("Drawing"),
        tr("How the RGB waveforms are drawn; also picked above the waveforms, next to RGB and \
         3-Band. Simplest uses rekordbox's own detail, the others work tracks out four times \
         finer from the audio; loaded tracks follow a change at once."),
        |ui| {
            for choice in WaveformDrawing::ALL {
                let label = if choice == WaveformDrawing::default() {
                    fill(tr("{} (default)"), &[&choice.label()])
                } else {
                    choice.label().clone()
                };
                ui.radio_value(drawing, choice, label).on_hover_text(choice.description());
            }
        },
    );
    section(ui, tr("Waveforms"), keep!(""), |ui| {
        ui.checkbox(&mut p.eq_waveforms, tr("Waveforms follow the EQ"))
            .on_hover_text(tr("Cut bands shrink in the waveforms"));
        ui.checkbox(&mut p.scroll_zoom, tr("Scroll over a waveform to zoom")).on_hover_text(
            tr("Wheel, scroll or pinch"),
        );
    });
    section(ui, tr("Look"), tr("Gradients of each drawing and colours."), |ui| {
        crate::waveform_look::look_prefs(ui, &mut p.waveform_look);
    });
    *p != before || *drawing != drawing_before
}

/// How tracks are analysed; returns whether anything changed.
pub fn analysis_prefs(ui: &mut Ui, p: &mut Preferences) -> bool {
    let before = p.clone();
    section(ui, tr("Method"), tr("For tracks rekordbox hasn't analysed."), |ui| {
        use crate::deck::AnalysisMethod;
        ui.radio_value(&mut p.analysis, AnalysisMethod::Rekordbox, tr("rekordbox-compatible"));
        ui.radio_value(&mut p.analysis, AnalysisMethod::RofLoxBox, tr("RofLoxBox (quicker)"));
    });
    section(ui, tr("Sections"), tr("Intro, build-up, drop, … on the waveforms."), |ui| {
        ui.radio_value(
            &mut p.file_sections,
            true,
            tr("From the track's analysis files when it has them"),
        );
        ui.radio_value(&mut p.file_sections, false, tr("Worked out by RofLoxBox, for every track"));
        help(
            ui,
            tr("Sections you set by hand win either way. Also what goes into the analysis \
             files when saving to the library and exporting to USB. Takes effect as tracks load."),
        );
    });
    section(ui, tr("On load"), keep!(""), |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut p.analyze_on_load, tr("Analyze BPM, beat grid and key on load"));
            help(ui, tr("Only for tracks missing them; edited ones are kept."));
        });
    });
    ui.add_space(8.0);
    if ui.button(tr("Reset to defaults")).clicked() {
        let defaults = Preferences::default();
        p.analysis = defaults.analysis;
        p.analyze_on_load = defaults.analyze_on_load;
        p.file_sections = defaults.file_sections;
    }
    *p != before
}

/// The EDIT mode's settings; returns whether anything changed.
pub fn edit_prefs(ui: &mut Ui, p: &mut Preferences) -> bool {
    let before = p.clone();
    section(ui, tr("Playback"), keep!(""), |ui| {
        ui.checkbox(&mut p.edit_follow_playhead, tr("Follow playhead"))
            .on_hover_text(tr("The view scrolls along while playing"));
    });
    section(ui, tr("Automation"), keep!(""), |ui| {
        ui.checkbox(&mut p.edit_eq_boost, tr("EQ can boost above 0 dB"))
            .on_hover_text(tr("Otherwise EQ points stop at 0 dB unless you hold Option/Alt"));
    });
    if p.edit_delete.is_some() {
        section(ui, tr("Deleting audio"), tr("What a deck's deleted audio takes along."), |ui| {
            if ui.button(tr("Ask again before deleting audio")).clicked() {
                p.edit_delete = None;
            }
        });
    }
    ui.add_space(8.0);
    if ui.button(tr("Reset to defaults")).clicked() {
        let defaults = Preferences::default();
        p.edit_follow_playhead = defaults.edit_follow_playhead;
        p.edit_eq_boost = defaults.edit_eq_boost;
        p.edit_delete = defaults.edit_delete;
    }
    *p != before
}

/// Deck settings; returns whether anything changed.
pub fn deck_prefs(ui: &mut Ui, p: &mut Preferences, decks: usize) -> bool {
    let before = p.clone();
    {
        section(ui, tr("Locks"), tr("Locked: a playing deck is kept from these."), |ui| {
            egui::Grid::new("locks").num_columns(2).spacing([16.0, 4.0]).show_in(ui, |ui| {
                let locks = [
                    (tr("Eject/Load Lock"), tr("A playing deck can't be loaded or ejected."), &mut p.load_lock),
                    (tr("Needle Lock"), tr("The small waveform of a playing deck doesn't jump."), &mut p.needle_lock),
                    (tr("Memory Cue Call Lock"), tr("No memory cue calls on a playing deck."), &mut p.memory_call_lock),
                ];
                for (name, help, locked) in locks {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        crate::widgets::help(ui, help);
                    });
                    lock(ui, locked);
                    ui.end_row();
                }
            });
        });
        section(ui, tr("Load"), keep!(""), |ui| {
            ui.checkbox(&mut p.start_at_first_cue, tr("Start at the first cue"));
            ui.checkbox(&mut p.instant_doubles, tr("Instant Doubles"))
                .on_hover_text(tr("Loading a playing track picks up where it is"));
        });
        section(ui, tr("Auto Gain"), tr("Evens out loudness. Drag a deck's dB value to change it."), |ui| {
            ui.checkbox(&mut p.auto_gain, tr("Play tracks at their track gain"));
        });
        section(ui, tr("Track End Warning"), tr("Blinks the deck red this long before the end."), |ui| {
            ui.add(
                egui::Slider::new(&mut p.track_end_warning, 0..=60)
                    .unit(keep!(" s"))
                    .custom_formatter(|v, _| if v == 0.0 { tr("Off").into() } else { format!("{v:.0}") }),
            );
        });
        section(ui, tr("Tempo ranges"), tr("TEMPO RANGE steps through these. WIDE is ±100 %."), |ui| {
            tempo_ranges(ui, &mut p.tempo_ranges);
        });
        section(ui, tr("Beat Sync master"), tr("The loudest playing deck takes over."), |ui| {
            ui.checkbox(&mut p.auto_master, tr("Pass MASTER on when the master deck leaves the mix"));
        });
        section(
            ui,
            tr("Memory points"),
            tr("The most memory cues and loops a track may have; storing more is refused. rekordbox \
             and CDJs keep 10 per track. With more, they and USB exports get the first 10 of \
             the track (and the active loop); the others are only in RofLoxBox."),
            |ui| {
                ui.add(
                    egui::Slider::new(&mut p.memory_points_limit, 0..=100)
                        .worded(tr("per track"))
                        .custom_formatter(|v, _| {
                            if v == 0.0 { tr("No limit").into() } else { format!("{v:.0}") }
                        }),
                );
                let rekordbox = crate::deck::REKORDBOX_MEMORY_POINTS;
                if p.memory_points_limit != rekordbox
                    && ui.button(fill(tr("Back to rekordbox's {}"), &[&rekordbox])).clicked()
                {
                    p.memory_points_limit = rekordbox;
                }
            },
        );
        section(ui, tr("CALL ◀ ▶ during loop playback"), tr("Loop ½ / ×2 can also be mapped in Controller."), |ui| {
            ui.radio_value(&mut p.call_resizes_loop, false, tr("Moves between memory cues and loops"));
            ui.radio_value(&mut p.call_resizes_loop, true, tr("Halves / doubles the loop (Pioneer)"));
        });
        section(ui, tr("Hot Cue Gate"), tr("On: a hot cue on a playing deck also stops on release."), |ui| {
            ui.checkbox(&mut p.gate_while_playing, tr("Gate also while playing"));
        });
        section(ui, tr("Auto Cue"), tr("On load, cue where the music starts."), |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("Auto Cue Level"));
                egui::ComboBox::from_id_salt("auto cue level")
                    .worded(keep!("{:.0} dB", p.auto_cue_level_db))
                    .choices(ui, |ui| {
                        for db in [-36.0, -42.0, -48.0, -54.0, -60.0, -66.0, -72.0, -78.0] {
                            ui.selectable_value(&mut p.auto_cue_level_db, db, fill(tr("{} dB"), &[&keep!("{:.0}", db)]));
                        }
                    });
            });
            ui.horizontal_wrapped(|ui| {
                for deck in 0..decks {
                    ui.checkbox(&mut p.auto_cue[deck], fill(tr("Deck {}"), &[&(deck + 1)]));
                }
            });
        });
        section(ui, tr("Vinyl Speed Adjust"), tr("0 s is instant."), |ui| {
            ui.add(egui::Slider::new(&mut p.vinyl_start, 0.0..=1.0).unit(keep!(" s")).worded(tr("Touch/Release (start up)")));
            ui.add(egui::Slider::new(&mut p.vinyl_brake, 0.0..=3.0).unit(keep!(" s")).worded(tr("Brake (stop)")));
        });
        section(ui, tr("Jog"), keep!(""), |ui| {
            ui.add(egui::Slider::new(&mut p.scratch_sensitivity, 0.25..=3.0).worded(tr("Scratch sensitivity")))
                .on_hover_text(tr("Jog top, VINYL on"));
            ui.add(egui::Slider::new(&mut p.bend_sensitivity, 0.25..=4.0).worded(tr("Pitch bend sensitivity")))
                .on_hover_text(tr("Jog side, or top with VINYL off"));
        });
        ui.add_space(8.0);
        if ui.button(tr("Reset to defaults")).clicked() {
            let defaults = Preferences::default();
            p.load_lock = defaults.load_lock;
            p.needle_lock = defaults.needle_lock;
            p.auto_gain = defaults.auto_gain;
            p.track_end_warning = defaults.track_end_warning;
            p.memory_call_lock = defaults.memory_call_lock;
            p.auto_master = defaults.auto_master;
            p.tempo_ranges = defaults.tempo_ranges.clone();
            p.call_resizes_loop = defaults.call_resizes_loop;
            p.gate_while_playing = defaults.gate_while_playing;
            p.memory_points_limit = defaults.memory_points_limit;
            p.start_at_first_cue = defaults.start_at_first_cue;
            p.instant_doubles = defaults.instant_doubles;
            p.auto_cue = defaults.auto_cue;
            p.auto_cue_level_db = defaults.auto_cue_level_db;
            p.vinyl_start = defaults.vinyl_start;
            p.vinyl_brake = defaults.vinyl_brake;
            p.scratch_sensitivity = defaults.scratch_sensitivity;
            p.bend_sensitivity = defaults.bend_sensitivity;
        }
    }
    *p != before
}

/// Mixer settings; returns whether anything changed.
pub fn mixer_prefs(ui: &mut Ui, p: &mut Preferences) -> bool {
    let before = p.clone();
    section(ui, tr("Beat FX to step through"), tr("A controller's next / previous FX buttons go through these."), |ui| {
        ui.horizontal_wrapped(|ui| {
            for kind in rofloxbox_audio::BeatFxKind::ALL {
                let mut on = p.beat_fx_cycle.contains(&kind);
                if ui.checkbox(&mut on, kind.label()).changed() {
                    p.beat_fx_cycle.retain(|k| *k != kind);
                    if on {
                        p.beat_fx_cycle.push(kind);
                    }
                }
            }
        });
        if p.beat_fx_cycle.is_empty() {
            ui.label(egui::RichText::new(tr("None chosen: all of them.")).small().weak());
        }
    });
    section(ui, tr("Crossfader Curve"), keep!(""), |ui| {
        for curve in CrossfaderCurveSetting::ALL {
            ui.radio_value(&mut p.crossfader_curve, curve, curve.label());
        }
    });
    section(ui, tr("Channel Fader Curve"), keep!(""), |ui| {
        for curve in FaderCurveSetting::ALL {
            ui.radio_value(&mut p.fader_curve, curve, curve.label());
        }
    });
    section(ui, tr("EQ Type"), tr("Defaults as on the DJM-900NXS2."), |ui| {
        ui.radio_value(
            &mut p.isolator,
            true,
            tr("Isolator (+6 dB … −∞)"),
        );
        ui.radio_value(&mut p.isolator, false, tr("EQ (+6 dB … −26 dB)"));
        let hz =
            |ui: &mut Ui, value: &mut f32, label: &str, range: std::ops::RangeInclusive<f32>| {
                ui.add(egui::Slider::new(value, range).logarithmic(true).unit(keep!(" Hz")).text(label));
            };
        if p.isolator {
            hz(ui, &mut p.iso_low_hz, &tr("LOW / MID split"), 80.0..=800.0);
            hz(ui, &mut p.iso_high_hz, &tr("MID / HI split"), 1_500.0..=10_000.0);
        } else {
            hz(ui, &mut p.eq_low_hz, "LOW", 30.0..=300.0);
            hz(ui, &mut p.eq_mid_hz, "MID", 300.0..=4_000.0);
            hz(ui, &mut p.eq_high_hz, "HI", 3_000.0..=16_000.0);
        }
    });
    section(ui, tr("Knobs"), tr("Scroll over a knob to turn it; hold Shift for fine steps."), |ui| {
        ui.add(
            egui::Slider::new(&mut p.knob_scroll, 0.0..=4.0)
                .worded(tr("Scroll sensitivity"))
                .custom_formatter(|v, _| if v == 0.0 { tr("Off").into() } else { format!("{v:.2}×") }),
        );
        ui.add(
            egui::Slider::new(&mut p.fader_scroll, 0.0..=4.0)
                .worded(tr("Fader scroll sensitivity"))
                .custom_formatter(|v, _| if v == 0.0 { tr("Off").into() } else { format!("{v:.2}×") }),
        );
    });
    section(ui, tr("Master Limiter"), keep!(""), |ui| {
        ui.checkbox(&mut p.limiter, tr("Soften peaks before they clip"));
    });
    ui.add_space(8.0);
    if ui.button(tr("Reset to defaults")).clicked() {
        let defaults = Preferences::default();
        p.crossfader_curve = defaults.crossfader_curve;
        p.fader_curve = defaults.fader_curve;
        p.isolator = defaults.isolator;
        p.eq_low_hz = defaults.eq_low_hz;
        p.eq_mid_hz = defaults.eq_mid_hz;
        p.eq_high_hz = defaults.eq_high_hz;
        p.iso_low_hz = defaults.iso_low_hz;
        p.iso_high_hz = defaults.iso_high_hz;
        p.limiter = defaults.limiter;
        p.knob_scroll = defaults.knob_scroll;
        p.fader_scroll = defaults.fader_scroll;
    }
    *p != before
}

/// The tempo ranges to step through: common ones to tick, others to add;
/// the last one left cannot be taken away.
fn tempo_ranges(ui: &mut Ui, ranges: &mut Vec<TempoRange>) {
    let last = ranges.len() == 1;
    let mut delete = None;
    egui::Grid::new("tempo ranges").num_columns(2).striped(true).spacing([24.0, 3.0]).show_in(
        ui,
        |ui| {
            for &range in ranges.iter() {
                ui.label(range.label());
                let button = ui.add_enabled(!last, egui::Button::new(tr("Delete")).small());
                if button.on_disabled_hover_text(tr("At least one range stays")).clicked() {
                    delete = Some(range);
                }
                ui.end_row();
            }
        },
    );
    if let Some(range) = delete {
        ranges.retain(|r| *r != range);
    }
    ui.horizontal(|ui| {
        let id = ui.id().with("new tempo range");
        let mut percent: u8 = ui.data(|d| d.get_temp(id)).unwrap_or(12);
        ui.label(tr("Add ±"));
        ui.add(egui::DragValue::new(&mut percent).range(1..=100).unit(keep!(" %")));
        ui.data_mut(|d| d.insert_temp(id, percent));
        let range = TempoRange::percent(percent);
        if ui.add_enabled(!ranges.contains(&range), egui::Button::new(tr("Add"))).clicked() {
            ranges.push(range);
            ranges.sort();
        }
    });
}
