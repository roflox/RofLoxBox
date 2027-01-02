//! The main window.

mod collection_view;
mod controller_pictures;
mod convert_view;
mod cue_color;
mod cue_templates;
mod deck_edit;
mod deck_sizes;
mod deck_view;
mod explorer_view;
mod history;
mod hotplug;
mod back_to_back;
mod keyboard;
mod library_tree;
mod missing_files;
mod mix_editor;
mod recording;
mod selection;
mod stick_saving;
mod session;
mod setup;
mod status_bar;
mod transfer;
mod two_libraries;
mod stems_view;
mod waveform_handles;

pub(crate) use collection_view::open_folder;
use crate::gui::{Shown as _, Choices as _, Menu as _, Rows as _, Show as _, ShowOn as _, Unit as _, Worded as _, Write as _};
use crate::lang::{Text, data, fill, from_file, keep, tr};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rofloxbox_audio::{
    AudioOptions, BeatFxKind, ColorFxKind, Command, CrossfaderSide, DECKS, Engine, FxTarget,
};
use rofloxbox_control::rekordbox;
use rofloxbox_control::{
    Action, ActionKind, ControlEvent, DeckAction, DeckFeedback, Feedback, GlobalAction,
    GlobalFeedback, PadMode, Value, input_ports,
};
use crate::gui::{
    self as egui, Align, Color32, Layout, RichText, ScrollArea, Sense, Slider, Stroke, Ui, vec2,
};

use crate::browser::{Row, TableOptions, sort_rows, track_table};
use crate::config::{AudioQuality, Config};
use crate::controller::{Controller, DjDecks};
use crate::tour::{Tag as _, Target};
use crate::deck::{
    AT_CUE, BEAT_JUMPS, Deck, DeckPrefs, HOT_CUES, LoopEdge, display_key, key_sync_shift,
};
use crate::effects::Effects;
use crate::library::find_exports;
use crate::prefs_view::{
    PrefsTab, analysis_prefs, deck_prefs, edit_prefs, mixer_prefs, view_prefs,
};
use collection_view::CollectionView;
use rofloxbox_library::Collection;

/// Which library the browser shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// RofLoxBox's own collection.
    Collection,
    /// An opened rekordbox export, by its root.
    Usb(PathBuf),
    /// A folder of the computer (the explorer).
    Explorer,
}
use crate::waveform::{
    HotCueMark, Markers, WaveformStyle, detail_time, draw_detail, overview_time,
};
use crate::widgets::{crossfader, fader, knob, meter};

const CUE_COLOR: Color32 = Color32::from_rgb(255, 170, 0);
/// How much of the track (seconds) the scrolling waveforms can show.
const ZOOM_SECONDS: std::ops::RangeInclusive<f64> = 0.5..=60.0;
const PLAY_COLOR: Color32 = Color32::from_rgb(40, 190, 90);
const WARN: Color32 = Color32::from_rgb(255, 120, 90);
/// A newer version is out.
const UPDATE: Color32 = Color32::from_rgb(110, 200, 110);
/// Mixer sizes: a channel strip's narrowest width, the gap between strips,
/// and the master/phones column with its gap.
const MIXER_STRIP: f32 = 50.0;
const MIXER_SPACING: f32 = 4.0;
const MIXER_MASTER: f32 = 70.0;
/// The parts in the master/phones column.
const MIXER_MASTER_PARTS: [crate::parts::MixerPart; 4] = [
    crate::parts::MixerPart::MasterLevel,
    crate::parts::MixerPart::MasterMeter,
    crate::parts::MixerPart::PhonesMix,
    crate::parts::MixerPart::PhonesLevel,
];
/// How often synced decks are checked for phase drift (the same as when
/// an edited session is synced again).
const DRIFT_CHECK: Duration =
    Duration::from_millis((rofloxbox_audio::SYNC_CHECK_SECS * 1000.0) as u64);
/// Phase error (in beats) that sync corrects.
const DRIFT_LIMIT: f64 = rofloxbox_audio::SYNC_DRIFT_BEATS;
/// Auto master: below this gain (about −30 dB) the master has left the mix…
const OUT_OF_MIX: f32 = 0.03;
/// …and a deck must be above this one (about −20 dB) to take over, so a
/// fade halfway does not pass MASTER back and forth.
const IN_MIX: f32 = 0.1;

/// A screen block dropped on an edge of another.
type ScreenMove = (
    crate::screen_layout::ScreenBlock,
    crate::screen_layout::ScreenBlock,
    crate::screen_layout::Edge,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Playlists,
    Tracks,
}

pub struct RofLoxBoxApp {
    config: Config,
    engine: Option<Engine>,
    engine_error: Option<Text>,
    /// Jog steps per turn the engine was last told (None: not since it started).
    jog_resolution: Option<u32>,
    decks: Vec<Deck>,
    master: Option<usize>,
    /// The master deck has been heard in the mix since it became master;
    /// only then does leaving the mix pass MASTER on.
    master_heard: Option<usize>,
    last_drift_check: Instant,
    /// The sync state and phase offsets last told to the engine, for
    /// recorded sessions.
    sync_sent: Option<(Option<usize>, [bool; DECKS])>,
    offsets_sent: [Option<f64>; DECKS],
    crossfader: f32,
    /// The second DJ's, for decks 3 and 4 back to back.
    second_crossfader: f32,
    /// What the engine was last told of the second DJ's decks (None: not
    /// since it started).
    second_sent: Option<Option<rofloxbox_audio::SecondDj>>,
    master_volume: f32,
    headphone_mix: f32,
    headphone_volume: f32,
    /// Opened rekordbox exports (USB sticks and folders), in tree order.
    libraries: Vec<crate::library::UsbLibrary>,
    library_error: Option<Text>,
    tree: library_tree::LibraryTree,
    stick_saving: stick_saving::StickSaving,
    source: Source,
    collection: Collection,
    collection_view: CollectionView,
    cue_templates: cue_templates::CueTemplates,
    missing_files: missing_files::MissingFiles,
    /// Files dragged in from the file manager.
    os_drag: crate::os_drop::OsDrag,
    /// A drag played by itself (`ROFLOXBOX_DRAG`, a test aid).
    scripted_drag: Option<crate::os_drop::ScriptedDrag>,
    explorer: explorer_view::ExplorerView,
    search: String,
    selected: Option<u32>,
    /// More tracks selected along with `selected` (see `selection`).
    marked: std::collections::HashSet<usize>,
    focus: Focus,
    /// Where the other DJ is in the library (see `two_libraries`), the half
    /// in the fields above now, and the half the keys work.
    other_library: two_libraries::OtherLibrary,
    library_side: usize,
    keys_library: usize,
    /// The controllers: the second only while two DJs play back to back.
    controllers: [Controller; 2],
    /// The one whose mapping the Controller window shows.
    edited: usize,
    show_controller: bool,
    show_prefs: bool,
    prefs_tab: PrefsTab,
    effects: Effects,
    status_bar: status_bar::StatusBar,
    /// The deck whose track is being dragged off it.
    deck_drag: Option<usize>,
    /// Deck elements can be dragged around.
    editing_layout: bool,
    /// Name typed for saving the deck layout as a preset.
    preset_name: String,
    /// The saved preset brings the shortcuts and the skin used now.
    preset_with: [bool; 2],
    /// How the last preset export or import went.
    preset_note: Option<Text>,
    moved_window: bool,
    /// Guided tours, and the one showing.
    tours: Vec<crate::tour::Tour>,
    tour: Option<crate::tour::Running>,
    setup: setup::Setup,
    /// "Add a preset" on the Stems page opens (for a tour step).
    open_stem_presets: bool,
    /// A built-in stems model being downloaded.
    stem_download: Option<crate::stems::download::Download>,
    hotplug: hotplug::Hotplug,
    /// Each deck's jog bend at the last frame, to notice it ending.
    was_bending: [bool; DECKS],
    /// F12: window and screen details for troubleshooting.
    show_diagnostics: bool,
    frame_times: crate::frame_times::FrameTimes,
    /// The master being recorded.
    recording: Option<rofloxbox_audio::Recording>,
    /// A recording just stopped, being named: its WAV and the name typed.
    naming: Option<(PathBuf, String)>,
    /// A session being replayed into a WAV.
    replay: Option<recording::Replay>,
    /// PERFORMANCE or EDIT (a recorded set as a little DAW).
    mode: mix_editor::Mode,
    edit_view: mix_editor::EditView,
    /// The deck each side of the controller drives (left 1/3, right 2/4).
    active_decks: [usize; 2],
    /// What's new is open.
    whats_new: bool,
    /// The side of the one deck EXPORT shows: where a control was last used.
    export_side: usize,
    keyboard: keyboard::KeyboardMixer,
    /// Separates tracks into stems in the background.
    stems: crate::stems::Separator,
    /// Separates loaded tracks for live stems, apart from the queue of
    /// tracks being made.
    live_stems: crate::stems::LiveSeparator,
    /// The stem cache's size, and when it was measured (for Settings).
    stem_cache_size: Option<(Instant, u64)>,
    /// Each deck's position for its live separation (see `LiveJob::playhead`).
    stem_playheads: [std::sync::Arc<std::sync::atomic::AtomicU64>; DECKS],
    /// The model the live separator was last asked to have ready.
    stems_warmed: Option<crate::stems::StemModel>,
    /// The track each deck's stems were asked for.
    stems_for: [Option<PathBuf>; DECKS],
    /// The models in the models folder, and the ones that could not be read.
    stem_models: (Vec<crate::stems::StemModel>, Vec<Text>),
    /// Position of the selected row in the list, telling duplicate tracks
    /// apart (`None`: the first copy).
    selected_position: Option<usize>,
    /// A range selected with Shift: the positions of the row it started at
    /// (the selected one) and of the row it goes to.
    range: Option<(usize, usize)>,
    /// The playlist sidebar scrolls to the selected playlist (browse knob).
    reveal_playlist: bool,
    /// The list scrolls to the selected track on the next frame (set when the
    /// controller's browse knob moves the selection).
    reveal_selected: bool,
    /// When the remembered settings were last compared and saved.
    session_checked: Instant,
    /// For flashing LEDs.
    started: Instant,
    /// Sample rates and buffer range of the device shown in the Audio window.
    audio_caps: Option<AudioCaps>,
    action_filter: String,
    import_choice: Option<usize>,
    cue_held: [bool; DECKS],
    /// Files played since the start, green in the track lists.
    played_files: std::collections::HashSet<PathBuf>,
    /// Playing time per deck, for the history.
    played: [history::Played; DECKS],
    history_tick: Instant,
    /// Hot cue pads held with the mouse, for gate mode.
    pad_held: [[Option<DeckAction>; HOT_CUES]; DECKS],
    seconds_visible: f64,
    /// Sections and cues being moved by hand on a scrolling waveform.
    waveform_handles: waveform_handles::WaveformHandles,
    /// A hot cue's colour is being picked.
    cue_color: Option<cue_color::Picking>,
    status: Option<Text>,
    screenshot: Option<Screenshot>,
    /// Test aid: the window asks to close at this time.
    close_at: Option<Instant>,
    /// What each held controller pad (deck, pad) started.
    pads_held: HashMap<(usize, u8), DeckAction>,
    /// Quitting starts the app again (Settings' "Restart now").
    restart: bool,
    /// What the restart before this start left, applied on the first frame.
    restart_state: Option<session::RestartState>,
    /// Test aid (`ROFLOXBOX_AUTOPLAY`): start every loaded deck once its
    /// track is in.
    autoplay: bool,
    /// Looking for a newer release.
    update: crate::update::UpdateCheck,
}

/// Developer aid: `ROFLOXBOX_SCREENSHOT=out.png` loads tracks, saves an image
/// of the window once they are ready, and quits.
struct Screenshot {
    path: PathBuf,
    requested: bool,
    /// Earliest time to take it (`ROFLOXBOX_SCREENSHOT_DELAY`, seconds).
    not_before: Instant,
}

impl RofLoxBoxApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // The window is there: the drawing engine works.
        crate::draw_engine_started();
        let mut config = Config::load();
        crate::stems::set_gpu(config.prefs.stems_gpu);
        crate::stems::set_limits(
            config.prefs.stems_live_share,
            config.prefs.stems_make_share,
            config.prefs.stems_threads,
        );
        // Left over from a run that didn't quit normally.
        if !config.prefs.keep_stems {
            crate::stems::clear_cache();
        }
        crate::lang::set(&config.prefs.language);
        crate::widgets::apply_theme(&cc.egui_ctx, &config.prefs);
        // Test aid: everything this much larger, as in a smaller window.
        if let Some(zoom) = std::env::var("ROFLOXBOX_ZOOM").ok().and_then(|z| z.parse().ok()) {
            cc.egui_ctx.set_zoom_factor(zoom);
        }
        let keyboard = keyboard::KeyboardMixer::new(&config.prefs);
        if let Some(root) = std::env::var_os("ROFLOXBOX_LIBRARY") {
            config.library_root = Some(root.into());
        }
        if std::env::var_os("ROFLOXBOX_FOUR_DECKS").is_some() {
            config.show_decks(true);
        }
        if std::env::var_os("ROFLOXBOX_VERTICAL").is_some() {
            config.vertical_waveforms = true;
        }
        // Test aid: a ready-made screen arrangement by number.
        if let Some(layout) = std::env::var("ROFLOXBOX_SCREEN")
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| crate::screen_layout::ScreenLayout::built_in().into_iter().nth(n))
        {
            config.screen_layout = layout.1;
        }
        if std::env::var_os("ROFLOXBOX_HIDE_MIXER").is_some() {
            config.show_mixer = false;
        }
        let pad_mode = std::env::var("ROFLOXBOX_PAD_MODE").ok().and_then(|name| {
            PadMode::ALL
                .into_iter()
                .find(|m| m.label().eq_ignore_ascii_case(&name.replace('_', " ")))
        });
        if std::env::var_os("ROFLOXBOX_THREE_BAND").is_some() {
            config.waveform_style = WaveformStyle::ThreeBand;
        }
        let mut app = Self {
            engine: None,
            engine_error: None,
            jog_resolution: None,
            decks: (0..DECKS).map(Deck::new).collect(),
            master: None,
            master_heard: None,
            last_drift_check: Instant::now(),
            sync_sent: None,
            offsets_sent: [None; DECKS],
            crossfader: 0.0,
            second_crossfader: 0.0,
            second_sent: None,
            master_volume: 0.8,
            headphone_mix: 0.0,
            headphone_volume: 0.8,
            libraries: Vec::new(),
            library_error: None,
            tree: Default::default(),
            stick_saving: Default::default(),
            source: Source::Collection,
            collection: Collection::default(),
            collection_view: CollectionView::default(),
            cue_templates: cue_templates::CueTemplates::new(),
            missing_files: missing_files::MissingFiles::new(),
            os_drag: crate::os_drop::OsDrag::new(),
            scripted_drag: crate::os_drop::ScriptedDrag::from_env(),
            explorer: Default::default(),
            search: String::new(),
            selected: None,
            marked: Default::default(),
            focus: Focus::Tracks,
            controllers: Default::default(),
            edited: 0,
            other_library: Default::default(),
            library_side: 0,
            keys_library: 0,
            show_controller: std::env::var_os("ROFLOXBOX_SHOW_CONTROLLER").is_some(),
            show_prefs: std::env::var_os("ROFLOXBOX_SHOW_AUDIO").is_some()
                || std::env::var_os("ROFLOXBOX_SHOW_PREFS").is_some()
                || std::env::var_os("ROFLOXBOX_SHOW_LIBRARY_PREFS").is_some()
                || std::env::var_os("ROFLOXBOX_SHOW_VIEW_PREFS").is_some()
                || std::env::var_os("ROFLOXBOX_SHOW_WAVEFORM_PREFS").is_some()
                || std::env::var_os("ROFLOXBOX_SHOW_ANALYSIS_PREFS").is_some(),
            prefs_tab: if std::env::var_os("ROFLOXBOX_SHOW_MIXER_PREFS").is_some() {
                PrefsTab::Mixer
            } else if std::env::var_os("ROFLOXBOX_SHOW_KEYBOARD_PREFS").is_some() {
                PrefsTab::Keyboard
            } else if std::env::var_os("ROFLOXBOX_SHOW_STEMS_PREFS").is_some() {
                PrefsTab::Stems
            } else if std::env::var_os("ROFLOXBOX_SHOW_LIBRARY_PREFS").is_some() {
                PrefsTab::Library
            } else if std::env::var_os("ROFLOXBOX_SHOW_AUDIO").is_some() {
                PrefsTab::Audio
            } else if std::env::var_os("ROFLOXBOX_SHOW_VIEW_PREFS").is_some() {
                PrefsTab::View
            } else if std::env::var_os("ROFLOXBOX_SHOW_WAVEFORM_PREFS").is_some() {
                PrefsTab::Waveforms
            } else if std::env::var_os("ROFLOXBOX_SHOW_ANALYSIS_PREFS").is_some() {
                PrefsTab::Analysis
            } else {
                PrefsTab::default()
            },
            effects: Effects::default(),
            status_bar: status_bar::StatusBar::default(),
            deck_drag: None,
            editing_layout: std::env::var_os("ROFLOXBOX_EDIT_LAYOUT").is_some(),
            reveal_selected: false,
            reveal_playlist: false,
            selected_position: None,
            range: None,
            active_decks: [0, 1],
            export_side: 0,
            keyboard,
            stems: Default::default(),
            live_stems: Default::default(),
            stem_cache_size: None,
            stem_playheads: Default::default(),
            stems_warmed: None,
            stems_for: Default::default(),
            stem_models: crate::stems::load_models(&crate::stems::models_dir()),
            recording: None,
            naming: None,
            replay: None,
            // Test aid: start in EDIT mode with this session.
            mode: if std::env::var_os("ROFLOXBOX_EDIT_SESSION").is_some() {
                mix_editor::Mode::Edit
            } else {
                mix_editor::Mode::Performance
            },
            edit_view: mix_editor::EditView::default(),
            moved_window: false,
            tours: Vec::new(),
            tour: None,
            setup: setup::Setup::new(),
            open_stem_presets: false,
            stem_download: None,
            hotplug: Default::default(),
            was_bending: [false; DECKS],
            frame_times: Default::default(),
            show_diagnostics: std::env::var_os("ROFLOXBOX_DIAGNOSTICS").is_some(),
            session_checked: Instant::now(),
            started: Instant::now(),
            audio_caps: None,
            action_filter: String::new(),
            import_choice: None,
            cue_held: [false; DECKS],
            played: Default::default(),
            played_files: Default::default(),
            history_tick: Instant::now(),
            pad_held: [[None; HOT_CUES]; DECKS],
            seconds_visible: keyboard::DEFAULT_SECONDS_VISIBLE,
            status: None,
            pads_held: HashMap::new(),
            restart: false,
            restart_state: session::take_restart_state(),
            close_at: std::env::var("ROFLOXBOX_CLOSE_AFTER")
                .ok()
                .and_then(|s| s.parse().ok())
                .map(|s| Instant::now() + Duration::from_secs(s)),
            waveform_handles: waveform_handles::WaveformHandles::default(),
            cue_color: None,
            screenshot: std::env::var_os("ROFLOXBOX_SCREENSHOT").map(|p| {
                let delay = std::env::var("ROFLOXBOX_SCREENSHOT_DELAY")
                    .ok()
                    .and_then(|d| d.parse().ok())
                    .unwrap_or(0);
                Screenshot {
                    path: p.into(),
                    requested: false,
                    not_before: Instant::now() + Duration::from_secs(delay),
                }
            }),
            autoplay: std::env::var_os("ROFLOXBOX_AUTOPLAY").is_some(),
            update: Default::default(),
            preset_name: String::new(),
            preset_with: [false; 2],
            preset_note: None,
            whats_new: false,
            config,
        };
        app.load_tours();
        // After an update; test aid: always.
        let news = app.config.whats_new_seen < crate::whats_new::newest() && app.screenshot.is_none();
        app.whats_new = news || std::env::var_os("ROFLOXBOX_SHOW_WHATS_NEW").is_some();
        app.restore_session();
        // Test aid: record into this folder from the start.
        let record_to = std::env::var_os("ROFLOXBOX_RECORD").map(PathBuf::from);
        if let Some(dir) = &record_to {
            app.config.recordings_dir = Some(dir.clone());
        }
        app.effects.load_samples(&crate::config::samples_dir());
        // Test aid: analyze tracks without a grid or key from the start.
        if std::env::var_os("ROFLOXBOX_ANALYZE").is_some() {
            app.analyze_missing();
        }
        // Test aid: the beat-grid edit controls open.
        if std::env::var_os("ROFLOXBOX_GRID_EDIT").is_some() {
            app.decks.iter_mut().for_each(|d| d.grid_edit = true);
        }
        if let Some(mode) = pad_mode {
            for deck in &mut app.decks {
                deck.set_pad_mode(mode);
            }
        }
        app.start_engine(app.config.audio_device.clone());
        match Collection::open(&rofloxbox_library::collection_path()) {
            Ok(collection) => app.collection = collection,
            Err(err) => app.collection_view.error = Some(crate::lang::why(&err)),
        }
        let prefer_collection = app.config.use_collection;
        // Every plugged-in export, and the last one used (it may be a folder).
        let last = app.config.library_root.clone().filter(|r| r.join("PIONEER").is_dir());
        for root in find_exports().into_iter().chain(last.clone()) {
            app.open_usb(root, false);
        }
        // Start in the collection when it has music, or when there is no export.
        let usb = last
            .filter(|r| app.libraries.iter().any(|l| &l.root == r))
            .or_else(|| app.libraries.first().map(|l| l.root.clone()));
        match usb {
            Some(root) if !(prefer_collection && !app.collection.tracks.is_empty()) => {
                app.set_source(Source::Usb(root));
            }
            _ => app.set_source(Source::Collection),
        }
        let only = std::env::var("ROFLOXBOX_PORT_FILTER").ok();
        let ports: Vec<String> = input_ports()
            .into_iter()
            .filter(|p| only.as_ref().is_none_or(|f| p.contains(f.as_str())))
            .collect();
        // Tests can force a port (for example a virtual test device).
        let forced = std::env::var("ROFLOXBOX_MIDI_PORT").ok();
        let second = app.second_port();
        let port = forced
            .clone()
            .or_else(|| app.config.midi_port.clone().filter(|p| ports.contains(p)))
            .or_else(|| {
                ports
                    .iter()
                    .filter(|p| second.as_ref() != Some(*p))
                    .find(|p| {
                        rekordbox::find_for_port_with(p, &[crate::config::extra_mapping_dir()])
                            .is_some()
                            || ["GRV", "DDJ", "AlphaTheta", "XDJ"].iter().any(|k| p.contains(k))
                    })
                    .cloned()
            });
        app.note_ports(ports);
        if let Some(port) = port {
            if forced.is_some() {
                app.controllers[0].open(&port, &cc.egui_ctx);
            } else {
                app.connect_controller(0, &port, &cc.egui_ctx);
            }
        }
        app.start_back_to_back(&cc.egui_ctx);
        if record_to.is_some() {
            app.toggle_recording();
        }
        // Test aid: this folder shown in the explorer.
        if let Some(folder) = std::env::var_os("ROFLOXBOX_EXPLORER") {
            app.explorer.open = true;
            app.open_explorer_folder(folder.into());
        }
        // Not on test runs (screenshots, autoplay): no network then.
        // (Test aid ROFLOXBOX_UPDATE_AS=<version>: checks as that version.)
        let test_update = std::env::var_os("ROFLOXBOX_UPDATE_AS").is_some();
        if test_update || (app.config.prefs.check_updates && app.screenshot.is_none() && !app.autoplay) {
            app.update.start();
        }
        // A new user is asked first, on the setup page.
        if app.config.prefs.rekordbox_at_start && app.config.setup_done {
            app.rekordbox_at_start();
        }
        // Test aid: start with the log open.
        app.status_bar.log_open = std::env::var_os("ROFLOXBOX_SHOW_LOG").is_some();
        // Test aid: the page opened again at the view asked for.
        if app.config.setup_done && std::env::var_os("ROFLOXBOX_SETUP").is_some() {
            app.config.begin_setup();
        }
        if (app.screenshot.is_some() || app.autoplay) && !app.setup_open() {
            let ids = app.visible_track_ids();
            let decks = if app.config.four() { DECKS } else { 2 };
            for (deck, id) in ids.into_iter().cycle().take(decks).enumerate() {
                app.selected = Some(id);
                app.load_selected(deck, &cc.egui_ctx);
            }
        }
        app
    }

    fn deck_count(&self) -> usize {
        if self.config.four() { DECKS } else { 2 }
    }

    /// The decks on screen: all four, or with two the active one on each
    /// side (1 or 3, 2 or 4; the other plays on unseen). EXPORT has one or
    /// both of those, and any other until it stops playing.
    fn shown_decks(&self) -> Vec<usize> {
        let Some(count) = self.config.exporting() else {
            return if self.config.four() { (0..DECKS).collect() } else { self.active_decks.to_vec() };
        };
        let playing = |d| self.engine.as_ref().is_some_and(|e| e.is_playing(d));
        export_decks(self.active_decks, (count == 1).then_some(self.export_side), playing)
    }

    /// (Re)starts the audio output with the configured options; loaded
    /// tracks carry on where they were.
    fn start_engine(&mut self, device: Option<String>) {
        self.finish_recording();
        let state: Vec<(f64, bool)> = (0..DECKS)
            .map(|d| {
                self.engine.as_ref().map_or((0.0, false), |e| (e.position_secs(d), e.is_playing(d)))
            })
            .collect();
        self.engine = None;
        let mut options = AudioOptions {
            device: device.clone(),
            sample_rate: self.config.sample_rate,
            buffer_frames: self.config.buffer_frames,
            quality: self.config.audio_quality.engine(),
        };
        // Test aid: no audio output, as on a computer without one.
        let mut result = if std::env::var_os("ROFLOXBOX_NO_AUDIO").is_some() {
            Err(anyhow::anyhow!(keep!("no audio output (ROFLOXBOX_NO_AUDIO)")))
        } else {
            Engine::start(&options)
        };
        if result.is_err() && (options.sample_rate.is_some() || options.buffer_frames.is_some()) {
            // The device may not take the chosen rate or buffer size.
            (options.sample_rate, options.buffer_frames) = (None, None);
            if let Ok(engine) = Engine::start(&options) {
                self.status = Some(
                    tr("The sample rate or buffer size is not supported; using the device's defaults"),
                );
                (self.config.sample_rate, self.config.buffer_frames) = (None, None);
                result = Ok(engine);
            }
        }
        match result {
            Ok(mut engine) => {
                for (deck, &(position, playing)) in self.decks.iter_mut().zip(&state) {
                    deck.apply_mixer(&mut engine);
                    deck.apply_tempo(&mut engine);
                    deck.restore(&mut engine, position, playing);
                }
                self.effects.apply_all(&mut engine);
                let jogs = engine
                    .take_jog_sender()
                    .map(|sender| std::sync::Arc::new(std::sync::Mutex::new(sender)));
                for controller in &mut self.controllers {
                    controller.set_jog_sender(jogs.clone());
                }
                self.jog_resolution = None;
                self.second_sent = None;
                self.engine = Some(engine);
                self.apply_preferences();
                let Some(mut engine) = self.engine.take() else { return };
                engine.send(Command::SetCrossfader(self.crossfader));
                engine.send(Command::SetMasterVolume(self.master_volume));
                engine.send(Command::SetHeadphoneMix(self.headphone_mix));
                engine.send(Command::SetHeadphoneVolume(self.headphone_volume));
                self.engine = Some(engine);
                self.engine_error = None;
                self.config.audio_device = device;
                self.config.save();
                self.start_mirror();
            }
            Err(err) => self.engine_error = Some(crate::lang::why(&err)),
        }
    }

    /// Plays the master on the chosen second output too (Settings →
    /// Audio), or not.
    fn start_mirror(&mut self) {
        let Some(engine) = self.engine.as_mut() else { return };
        // Not onto the output itself (heard twice, out of step).
        let wanted = self.config.mirror_device.clone().filter(|d| *d != engine.info().device);
        if let Err(err) = engine.mirror_to(wanted.as_deref()) {
            self.status = Some(fill(tr("Can't play the master on {} too: {}"), &[&data(wanted.unwrap_or_default()), &crate::lang::why(&err)]));
            let _ = engine.mirror_to(None);
        }
    }

    fn set_source(&mut self, source: Source) {
        if self.source == source {
            return;
        }
        self.selected = None;
        self.marked.clear();
        self.config.use_collection = source == Source::Collection;
        if let Source::Usb(root) = &source {
            self.config.library_root = Some(root.clone());
        }
        self.source = source;
        self.config.save();
    }

    fn load_selected(&mut self, deck: usize, ctx: &egui::Context) {
        if self.source == Source::Collection {
            if let Some(id) = self.selected {
                self.load_from_collection(id, deck, ctx);
            }
            return;
        }
        if self.source == Source::Explorer {
            if let Some(index) = self.selected {
                self.load_from_explorer(index, deck, ctx);
            }
            return;
        }
        if self.load_blocked(deck) {
            return;
        }
        let Some(id) = self.selected else { return };
        self.mark_double(deck, id, false);
        if let Source::Usb(root) = self.source.clone() {
            self.before_stick_load(&root);
        }
        // Borrowing fields one by one, so a deck can be changed meanwhile.
        let Source::Usb(root) = &self.source else { return };
        let Some(library) = self.libraries.iter().find(|l| &l.root == root) else { return };
        let Some(track) = library.library.track(id) else { return };
        self.decks[deck].start_load(track, library, ctx);
    }

    /// Takes a deck's track off, after saving its cue and grid edits.
    fn eject_deck(&mut self, index: usize) {
        if self.load_blocked(index) {
            return;
        }
        self.save_track_edits();
        let Some(engine) = self.engine.as_mut() else { return };
        self.decks[index].eject(engine);
        if self.master == Some(index)
            && !(self.config.prefs.auto_master && self.hand_over_master(index))
        {
            self.master = None;
        }
    }

    /// Eject/Load Lock: a playing deck keeps its track.
    fn load_blocked(&mut self, deck: usize) -> bool {
        let playing = self.engine.as_ref().is_some_and(|e| e.is_playing(deck));
        if playing && self.config.prefs.load_lock {
            self.status = Some(fill(tr("Deck {} is playing — pause it first (or turn off Eject/Load Lock in Settings)"), &[&(deck + 1)]));
        }
        playing && self.config.prefs.load_lock
    }

    /// Instant Doubles: loading a track that plays on another deck makes
    /// this deck pick it up there once loaded.
    fn mark_double(&mut self, deck: usize, id: u32, from_collection: bool) {
        self.decks[deck].double_of = None;
        if !self.config.prefs.instant_doubles {
            return;
        }
        let Some(engine) = &self.engine else { return };
        self.decks[deck].double_of = (0..DECKS).find(|&d| {
            d != deck
                && engine.is_playing(d)
                && self.decks[d]
                    .track
                    .as_ref()
                    .is_some_and(|t| t.id == id && t.from_collection == from_collection)
        });
    }

    /// Finishes Instant Doubles for decks whose track just loaded.
    fn finish_doubles(&mut self) {
        let Some(engine) = self.engine.as_mut() else { return };
        for deck in 0..DECKS {
            let Some(source) = self.decks[deck].double_of else { continue };
            if self.decks[deck].loading_title().is_some() {
                continue;
            }
            self.decks[deck].double_of = None;
            let (fader, range, key_lock) = {
                let s = &self.decks[source];
                (s.tempo_fader, s.tempo_range, s.key_lock)
            };
            let d = &mut self.decks[deck];
            d.tempo_range = range;
            d.set_tempo_fader(fader, engine);
            if d.key_lock != key_lock {
                d.toggle_key_lock(engine);
            }
            engine.send(Command::Seek { deck, seconds: engine.position_secs(source) });
            engine.send(Command::SetPlaying { deck, playing: engine.is_playing(source) });
        }
    }

    /// Hands the Settings to the decks and the engine.
    /// Tells the decks and the engine how many steps the connected
    /// controller's jog sends per turn, so a turn moves the same distance on
    /// every controller.
    fn sync_jog_resolution(&mut self) {
        let steps = self.controllers[0].mapping().jog_steps_per_turn();
        for (index, deck) in self.decks.iter_mut().enumerate() {
            let dj = self.config.dj_of(index);
            let controller = &self.controllers[dj];
            deck.jog_steps_per_turn = f64::from(controller.mapping().jog_steps_per_turn());
        }
        if let Some(engine) = self.engine.as_mut()
            && self.jog_resolution != Some(steps)
        {
            engine.send(Command::SetJogResolution(f64::from(steps)));
            self.jog_resolution = Some(steps);
        }
        self.sync_second_dj();
    }

    /// Tells the engine what the second DJ's decks have of their own.
    fn sync_second_dj(&mut self) {
        let second = self.config.back_to_back.then(|| rofloxbox_audio::SecondDj {
            decks: self.config.dj_decks(1),
            crossfader: self.config.has_crossfader().then_some(self.second_crossfader),
            jog_steps_per_turn: f64::from(self.controllers[1].mapping().jog_steps_per_turn()),
        });
        if let Some(engine) = self.engine.as_mut()
            && self.second_sent != Some(second)
            && engine.send(Command::SetSecondDj(second))
        {
            self.second_sent = Some(second);
        }
    }

    /// Sets what a Pad FX pad does and keeps it in the settings.
    pub(super) fn set_pad_fx(&mut self, slot: usize, pad: crate::effects::PadFxSlot) {
        let p = &mut self.config.prefs;
        if p.pad_fx.len() < crate::effects::PAD_FX_SLOTS {
            p.pad_fx =
                (0..crate::effects::PAD_FX_SLOTS).map(|i| self.effects.pad_slot(i)).collect();
        }
        p.pad_fx[slot] = pad;
        self.effects.set_pad_slots(&p.pad_fx);
        self.config.save();
    }

    fn apply_preferences(&mut self) {
        if self.config.prefs.tempo_ranges.is_empty() {
            self.config.prefs.tempo_ranges = crate::deck::TempoRange::DEFAULTS.to_vec();
        }
        let p = self.config.prefs.clone();
        let drawing = self.config.waveform_drawing;
        crate::widgets::set_knob_scroll(p.knob_scroll);
        self.effects.set_pad_slots(&p.pad_fx);
        // A range taken off the list: stopped decks move to the nearest one;
        // a playing deck keeps its range (and tempo) until changed.
        if let Some(engine) = self.engine.as_mut() {
            for (index, deck) in self.decks.iter_mut().enumerate() {
                if !p.tempo_ranges.contains(&deck.tempo_range) && !engine.is_playing(index) {
                    let nearest = deck.tempo_range.nearest(&p.tempo_ranges);
                    deck.set_tempo_range(nearest, engine);
                }
            }
        }
        for (index, deck) in self.decks.iter_mut().enumerate() {
            deck.prefs = DeckPrefs {
                memory_call_lock: p.memory_call_lock,
                key_notation: p.key_notation,
                call_resizes_loop: p.call_resizes_loop,
                gate_while_playing: p.gate_while_playing,
                memory_points_limit: p.memory_points_limit,
                start_at_first_cue: p.start_at_first_cue,
                auto_cue_db: p.auto_cue[index].then_some(p.auto_cue_level_db),
                isolator: p.isolator,
                scratch_sensitivity: f64::from(p.scratch_sensitivity),
                bend_sensitivity: f64::from(p.bend_sensitivity),
                vinyl_start: f64::from(p.vinyl_start),
                vinyl_brake: f64::from(p.vinyl_brake),
                analysis: p.analysis,
                file_sections: p.file_sections,
                analyze_on_load: p.analyze_on_load,
                auto_gain: p.auto_gain,
                waveform_detail: drawing.detail(),
            };
        }
        let Some(engine) = self.engine.as_mut() else { return };
        for deck in &self.decks {
            deck.apply_mixer(engine);
        }
        engine.send(Command::SetEqSettings(p.eq_settings()));
        engine.send(Command::SetBendSensitivity(f64::from(p.bend_sensitivity)));
        engine.send(Command::SetCrossfaderCurve(p.crossfader_curve.engine()));
        engine.send(Command::SetFaderCurve(p.fader_curve.engine()));
        engine.send(Command::SetLimiter(p.limiter));
    }

    /// Applying, saving and deleting deck layout presets.
    fn layout_presets_menu(&mut self, ui: &mut Ui, four: bool) {
        use crate::layout::LayoutPreset;
        let current = self.config.shown_layout().clone();
        let view = self.config.view();
        let in_use = self.config.preset_in_use();
        // Two DJs need their four decks.
        let both = self.config.back_to_back;
        let offered = |preset: &LayoutPreset| !both || preset.view.as_ref().is_none_or(|v| v.export_decks == 0);
        // A check mark by the one in use, and its name.
        let button = |ui: &mut Ui, preset: &LayoutPreset| {
            let used = in_use.as_ref().filter(|(key, _)| *key == preset.key());
            ui.label(if used.is_some() { keep!("✔") } else { keep!("") });
            let name = data(&preset.name);
            let name = if used.is_some_and(|(_, changed)| *changed) { fill(tr("{} (changed)"), &[&name]) } else { name };
            ui.add_enabled(offered(preset), egui::Button::selectable(used.is_some(), name)).clicked()
        };
        let mut chosen = None;
        let mut delete = None;
        let mut relinked = false;
        // Controllers to link presets to: connected now, used before, linked.
        let mut ports: Vec<String> =
            self.controllers.iter().filter_map(|c| c.port().map(str::to_owned)).collect();
        ports.extend(self.config.midi_port.clone());
        ports.extend(self.config.layout_presets.iter().filter_map(|p| match &p.controller {
            Some(crate::layout::ControllerLink::Port(port)) => Some(port.clone()),
            _ => None,
        }));
        ports.sort();
        ports.dedup();
        egui::Grid::new("view presets").num_columns(4).min_col_width(12.0).spacing([6.0, 3.0]).show_in(ui, |ui| {
            for preset in LayoutPreset::built_in(four) {
                if button(ui, &preset) {
                    chosen = Some(preset.clone());
                }
                let mut links = self.config.links_of(&preset);
                if links_menu(ui, &self.config, &mut links, None, &[]) {
                    self.config.set_links(crate::presets::ViewId::App(preset.id), links);
                    relinked = true;
                }
                ui.end_row();
            }
            if !self.config.layout_presets.is_empty() {
                ui.separator();
                ui.separator();
                ui.separator();
                ui.end_row();
            }
            for i in 0..self.config.layout_presets.len() {
                let preset = &self.config.layout_presets[i];
                if button(ui, preset) {
                    chosen = Some(preset.clone());
                }
                let (mut links, mut controller) = (preset.links.clone(), preset.controller.clone());
                if links_menu(ui, &self.config, &mut links, Some(&mut controller), &ports) {
                    let preset = &mut self.config.layout_presets[i];
                    (preset.links, preset.controller) = (links, controller);
                    relinked = true;
                }
                if ui.small_button(keep!("×")).on_hover_text(tr("Delete this preset")).clicked() {
                    delete = Some(i);
                }
                ui.end_row();
            }
        });
        if relinked {
            self.config.save();
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.preset_name)
                    .worded(tr("Preset name"))
                    .desired_width(140.0),
            );
            let name = self.preset_name.trim().to_owned();
            if ui.add_enabled(!name.is_empty(), egui::Button::new(tr("Save current"))).clicked() {
                // Saving under an existing name replaces that preset, which
                // keeps its links.
                let old = self.config.layout_presets.iter().find(|p| p.name == name);
                let controller = old.and_then(|p| p.controller.clone());
                let mut links = old.map(|p| p.links.clone()).unwrap_or_default();
                let [with_keys, with_skin] = self.preset_with;
                if with_keys {
                    links.keys = Some(self.config.prefs.keys.clone());
                }
                if with_skin {
                    links.skin = crate::presets::SkinRef::of(self.config.prefs.chosen_skin());
                }
                self.config.layout_presets.retain(|p| p.name != name);
                let preset = LayoutPreset {
                    name,
                    layout: current.clone(),
                    view: Some(view.clone()),
                    controller,
                    links,
                    id: "",
                };
                if self.config.exporting().is_none() {
                    self.config.presets_used[usize::from(four)] = preset.key();
                }
                self.config.layout_presets.push(preset);
                self.preset_name.clear();
                self.config.save();
            }
        });
        ui.horizontal(|ui| {
            let [with_keys, with_skin] = &mut self.preset_with;
            let keys = self.config.prefs.keys.label();
            ui.checkbox(with_keys, keep!("⌨ {keys}"))
                .on_hover_text(tr("The preset brings the shortcuts used now"));
            let skin = self.config.prefs.chosen_skin().name();
            ui.checkbox(with_skin, keep!("🎨 {skin}")).on_hover_text(tr("The preset brings the skin used now"));
        });
        ui.horizontal(|ui| {
            let any = !self.config.layout_presets.is_empty();
            if ui
                .add_enabled(any, egui::Button::new(tr("Export presets…")))
                .on_hover_text(tr("Save presets to a file"))
                .clicked()
            {
                self.preset_note = Some(export_views(&self.config));
            }
            if ui
                .button(tr("Import presets…"))
                .on_hover_text(tr("Add presets from a file"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title(tr("Import layout presets"))
                    .add_filter(tr("RofLoxBox presets"), &["json"])
                    .pick_file()
            {
                self.preset_note = Some(match self.config.import_views(&path) {
                    Ok(count) => {
                        self.config.save();
                        crate::lang::fill(tr("Imported {} preset(s)"), &[&count])
                    }
                    Err(err) => crate::lang::fill(tr("Not imported: {}"), &[&crate::lang::why(&err)]),
                });
            }
        });
        if let Some(note) = &self.preset_note {
            ui.label(RichText::new(note).small().weak());
        }
        if let Some(i) = delete {
            self.config.layout_presets.remove(i);
            self.config.save();
        }
        if let Some(preset) = chosen {
            self.config.use_view(preset, four);
            crate::widgets::apply_theme(ui.ctx(), &self.config.prefs);
            self.config.save();
            ui.close();
        }
    }

    /// Track ids in the order the list shows them.
    fn visible_track_ids(&self) -> Vec<u32> {
        self.visible_rows().into_iter().map(|(id, _)| id).collect()
    }

    /// (track, position in the list) in the order the list shows them; the
    /// position tells duplicates apart.
    fn visible_rows(&self) -> Vec<(u32, usize)> {
        let rows = match self.source {
            Source::Collection => self.collection_rows(),
            Source::Usb(_) => self.usb_rows(),
            Source::Explorer => self.explorer_rows(),
        };
        rows.into_iter().map(|r| (r.id, r.position)).collect()
    }

    // Sync

    /// The key the track lists light up compatible keys for (when on):
    /// what the master deck plays now, key shift and tempo included.
    fn compatible_key(&self) -> Option<(i32, bool)> {
        if !self.config.prefs.highlight_compatible_keys {
            return None;
        }
        self.decks[self.master_deck()?].heard_key()
    }

    /// The deck others follow: the chosen master if loaded, otherwise a
    /// playing deck that is not itself synced (an audible one first).
    fn master_deck(&self) -> Option<usize> {
        let engine = self.engine.as_ref()?;
        self.master.filter(|&m| self.decks[m].track.is_some()).or_else(|| {
            let free = |d: &usize| {
                self.decks[*d].track.is_some() && !self.decks[*d].sync && engine.is_playing(*d)
            };
            // Every deck: one not on screen (two decks shown) plays too.
            let decks = 0..DECKS;
            decks
                .clone()
                .filter(free)
                .find(|&d| self.mix_gain(d) > IN_MIX)
                .or_else(|| decks.clone().find(free))
        })
    }

    /// How loud a deck reaches the mix through its channel fader and the
    /// crossfader (0–1).
    fn mix_gain(&self, deck: usize) -> f32 {
        let d = &self.decks[deck];
        let p = &self.config.prefs;
        rofloxbox_audio::channel_gain(
            d.volume,
            if self.config.has_crossfader() { d.side } else { CrossfaderSide::Thru },
            if self.config.dj_of(deck) == 1 { self.second_crossfader } else { self.crossfader },
            p.crossfader_curve.engine(),
            p.fader_curve.engine(),
        )
    }

    /// Whether a deck is loaded, playing and louder than `threshold` in the mix.
    fn in_mix(&self, deck: usize, threshold: f32) -> bool {
        self.decks[deck].track.is_some()
            && self.engine.as_ref().is_some_and(|e| e.is_playing(deck))
            && self.mix_gain(deck) > threshold
    }

    /// Auto master: when the master deck leaves the mix (paused, or faded
    /// out with its fader or the crossfader), the loudest other deck in the
    /// mix takes over. Without another one, the master stays. Call every
    /// frame.
    fn update_master(&mut self) {
        // The deck synced decks follow is the master, chosen or not (so it
        // shows as master and can hand over).
        if self.master.is_none() && self.decks.iter().any(|d| d.sync) {
            self.master = self.master_deck();
        }
        if !self.config.prefs.auto_master {
            return;
        }
        let Some(current) = self.master else { return };
        let gains = self.playing_gains();
        // A master chosen while silent (a track being prepared) keeps it
        // until it has been heard.
        if gains[current].is_some_and(|g| g > IN_MIX) {
            self.master_heard = Some(current);
        }
        if let Some(next) = next_master(&gains, current, self.master_heard == Some(current)) {
            self.set_master_from(current, next);
        }
    }

    /// Each deck's gain in the mix while it plays a track (`None` otherwise).
    fn playing_gains(&self) -> Vec<Option<f32>> {
        (0..DECKS).map(|d| self.in_mix(d, -1.0).then(|| self.mix_gain(d))).collect()
    }

    /// Makes the loudest deck in the mix (other than `from`) the master.
    fn hand_over_master(&mut self, from: usize) -> bool {
        let Some(next) = loudest_in_mix(&self.playing_gains(), from) else { return false };
        self.set_master_from(from, next);
        true
    }

    /// MASTER pressed: this deck leads from now on. Like on CDJs and in
    /// rekordbox, pressing it on the master changes nothing.
    fn make_master(&mut self, deck: usize) {
        if self.decks[deck].track.is_some() {
            self.master = Some(deck);
        }
    }

    fn set_master_from(&mut self, from: usize, next: usize) {
        self.master = Some(next);
        self.status =
            Some(fill(tr("Deck {} is now the master (deck {} left the mix)"), &[&(next + 1), &(from + 1)]));
    }

    fn toggle_sync(&mut self, deck: usize) {
        let Some(engine) = self.engine.as_mut() else { return };
        if self.decks[deck].sync {
            self.decks[deck].sync_off(engine);
            return;
        }
        if self.decks[deck].track.is_none() {
            return;
        }
        match self.master_deck().filter(|&m| m != deck) {
            Some(master) => {
                self.master.get_or_insert(master);
                self.decks[deck].sync = true;
                (self.decks[deck].phase_offset, self.decks[deck].rephase) = (0.0, false);
                self.follow_master(deck, true);
            }
            // Like rekordbox: with no other deck to follow, SYNC still turns
            // on and this deck becomes the master the others follow.
            None => {
                self.decks[deck].sync = true;
                self.master.get_or_insert(deck);
            }
        }
    }

    /// Matches a synced deck's tempo to the master and, if `align`, its beat phase.
    fn follow_master(&mut self, deck: usize, align: bool) {
        let Some(master) = self.master_deck().filter(|&m| m != deck) else { return };
        let Some(engine) = self.engine.as_mut() else { return };
        let (Some(master_bpm), Some(master_track)) =
            (self.decks[master].current_bpm(), self.decks[master].track.as_ref())
        else {
            return;
        };
        let master_beat = master_track.beat_at(engine.position_secs(master));
        let target = &mut self.decks[deck];
        let Some(track) = target.track.as_ref() else { return };
        if track.bpm <= 0.0 {
            return;
        }
        let ratio = master_bpm / track.bpm;
        if target.sync_ratio.is_none_or(|r| (r - ratio).abs() > 1e-6) {
            target.sync_ratio = Some(ratio);
            engine.send(Command::SyncTempo { deck, ratio: target.tempo_ratio() });
        }
        // While the DJ nudges, leave the phase alone; afterwards keep the
        // offset they chose (the grid can be off, so they get the last word).
        if align && engine.is_playing(master) && !target.nudging() && !engine.is_bending(deck) {
            let beat = track.beat_at(engine.position_secs(deck));
            let mut phase = beat.fract() - master_beat.fract();
            phase -= phase.round();
            if std::mem::take(&mut target.rephase) {
                target.phase_offset = phase;
                return;
            }
            let mut error = phase - target.phase_offset;
            error -= error.round();
            if error.abs() > DRIFT_LIMIT {
                let seconds = track.time_of_beat(beat - error) - track.time_of_beat(beat);
                engine.send(Command::SyncShift { deck, seconds });
            }
        }
    }

    /// A synced deck whose waveform was let go of: onto the nearest beat of
    /// the master, or for the master itself, of a synced deck playing
    /// (whose beat it then keeps), playing or paused.
    fn snap_onto_beat(&mut self, deck: usize) {
        let master = self.master_deck();
        let Some(engine) = self.engine.as_mut() else { return };
        let reference = match master {
            Some(master) if master != deck => Some(master),
            _ => (0..DECKS).find(|&d| {
                d != deck && self.decks[d].sync && self.decks[d].track.is_some() && engine.is_playing(d)
            }),
        };
        let Some(reference) = reference else { return };
        let (Some(other), Some(track)) = (self.decks[reference].track.as_ref(), self.decks[deck].track.as_ref())
        else {
            return;
        };
        if track.bpm <= 0.0 || other.bpm <= 0.0 {
            return;
        }
        let beat = track.beat_at(engine.position_secs(deck));
        let mut phase = beat.fract() - other.beat_at(engine.position_secs(reference)).fract();
        phase -= phase.round();
        if phase.abs() > 1e-4 {
            let seconds = track.time_of_beat(beat - phase) - track.time_of_beat(beat);
            engine.send(Command::SyncShift { deck, seconds });
        }
        let target = &mut self.decks[deck];
        (target.phase_offset, target.rephase) = (0.0, false);
    }

    fn update_sync(&mut self) {
        self.update_master();
        let master = self.master_deck();
        for (d, deck) in self.decks.iter_mut().enumerate() {
            deck.is_master = master == Some(d);
        }
        // A jog bend (handled in the audio engine) that just ended leaves
        // the phase where the DJ put it.
        if let Some(engine) = &self.engine {
            for deck in 0..DECKS {
                let bending = engine.is_bending(deck);
                if self.was_bending[deck] && !bending {
                    self.decks[deck].rephase = true;
                }
                self.was_bending[deck] = bending;
            }
        }
        let check_drift = self.last_drift_check.elapsed() >= DRIFT_CHECK;
        if check_drift {
            self.last_drift_check = Instant::now();
        }
        for deck in 0..DECKS {
            if self.decks[deck].sync {
                let playing = self.engine.as_ref().is_some_and(|e| e.is_playing(deck));
                // A waveform let go of: onto the master's nearest beat once
                // the record has settled (not bending or coasting).
                let settled = self.engine.as_ref().is_some_and(|e| !e.is_bending(deck));
                let due = self.decks[deck].snap_at.is_some_and(|at| Instant::now() >= at);
                if due && settled {
                    self.decks[deck].snap_at = None;
                    self.snap_onto_beat(deck);
                    continue;
                }
                self.follow_master(deck, check_drift && playing);
            }
        }
        // For recorded sessions, so an edited one can be synced again: who
        // leads, who follows, and the phase each keeps.
        let synced = std::array::from_fn(|d| self.decks[d].sync);
        let offsets: [f64; DECKS] = std::array::from_fn(|d| self.decks[d].phase_offset);
        let Some(engine) = self.engine.as_mut() else { return };
        if self.sync_sent != Some((master, synced))
            && engine.send(Command::SyncState { master, synced })
        {
            self.sync_sent = Some((master, synced));
        }
        for (deck, offset) in offsets.into_iter().enumerate() {
            if self.offsets_sent[deck] != Some(offset)
                && engine.send(Command::SyncOffset { deck, beats: offset })
            {
                self.offsets_sent[deck] = Some(offset);
            }
        }
    }

    fn play_pause(&mut self, deck: usize) {
        let Some(engine) = self.engine.as_mut() else { return };
        let was_playing = engine.is_playing(deck);
        self.decks[deck].toggle_play(engine);
        if !was_playing && self.decks[deck].sync {
            self.follow_master(deck, true);
        }
    }

    // Controller

    /// Does what controller `from` asks.
    fn apply_event(&mut self, from: usize, event: ControlEvent, ctx: &egui::Context) {
        // A switch put on another function: every flip is a press.
        if let Value::Switched(_) = event.value
            && !matches!(event.action, Action::Deck(_, DeckAction::HeadphoneCue))
        {
            for pressed in [true, false] {
                self.apply_event(from, ControlEvent { value: Value::Pressed(pressed), ..event }, ctx);
            }
            return;
        }
        match event.action {
            // A pad of the deck's mode; let go, it ends what it started,
            // even if the mode changed meanwhile.
            Action::Deck(d, DeckAction::Pad(pad)) if d < DECKS => {
                let action = match event.value {
                    Value::Pressed(true) => {
                        let shown = self.shown_deck(d);
                        let shift = self.controllers[from].shift_held();
                        let action = self.decks[shown].pad_mode.pad_action(pad, shift);
                        if let Some(action) = action {
                            self.pads_held.insert((d, pad), action);
                        }
                        action
                    }
                    _ => self.pads_held.remove(&(d, pad)),
                };
                if let Some(action) = action {
                    self.apply_deck_event(d, action, event.value, ctx);
                }
            }
            Action::Deck(d, action) if d < DECKS => {
                self.apply_deck_event(d, action, event.value, ctx)
            }
            Action::Deck(..) => {}
            Action::Global(action) if self.config.back_to_back => {
                self.apply_dj_event(from, action, event.value);
            }
            Action::Global(action) => self.apply_global_event(action, event.value),
        }
    }

    /// Two DJs: what on a controller is its DJ's own stays with their two
    /// decks; the rest (browsing, effects) both share, the last one to move
    /// something wins. The master and the headphones are the first DJ's.
    fn apply_dj_event(&mut self, dj: usize, action: GlobalAction, value: Value) {
        use GlobalAction as G;
        let own = DjDecks(self.config.dj_decks(dj));
        let pressed = matches!(value, Value::Pressed(true));
        match action {
            G::MasterVolume | G::HeadphoneMix | G::HeadphoneVolume | G::MasterCue
                if dj == 1 => {}
            G::Crossfader if dj == 1 => {
                if let Value::Absolute(v) = value {
                    self.second_crossfader = v * 2.0 - 1.0;
                    self.sync_second_dj();
                }
            }
            G::WheelScratch if pressed => self.toggle_wheel_scratch(Some(own)),
            G::CrossfaderStartPlayA
            | G::CrossfaderStartPlayB
            | G::CrossfaderStartCueA
            | G::CrossfaderStartCueB
                if pressed =>
            {
                self.crossfader_start(action, Some(own));
            }
            G::BrowseTurn
            | G::BrowsePress
            | G::BrowseBack
            | G::BrowseForward
            | G::BrowsePageUp
            | G::BrowsePageDown
            | G::BrowseTop
            | G::BrowseBottom
            | G::SwitchFocus => {
                let side = self.library_of(dj);
                self.in_library(side, |app| app.apply_global_event(action, value));
            }
            _ => self.apply_global_event(action, value),
        }
    }

    /// Scratching with the whole wheel, on one DJ's decks or on all.
    fn toggle_wheel_scratch(&mut self, own: Option<DjDecks>) {
        let Some(engine) = self.engine.as_mut() else { return };
        let of = |d: usize| own.is_none_or(|own| own.has(d));
        // Off once all have it, so decks that differ come together.
        let on = !self.decks.iter().enumerate().all(|(d, deck)| !of(d) || deck.wheel_scratch);
        for (d, deck) in self.decks.iter_mut().enumerate() {
            if of(d) && deck.wheel_scratch != on {
                deck.toggle_wheel_scratch(engine);
            }
        }
    }

    /// The crossfader left an end: the decks of its other side start.
    fn crossfader_start(&mut self, action: GlobalAction, own: Option<DjDecks>) {
        use GlobalAction as G;
        if !self.config.has_crossfader() {
            return;
        }
        let Some(engine) = self.engine.as_mut() else { return };
        let side = match action {
            G::CrossfaderStartPlayA | G::CrossfaderStartCueA => CrossfaderSide::A,
            _ => CrossfaderSide::B,
        };
        let play = matches!(action, G::CrossfaderStartPlayA | G::CrossfaderStartPlayB);
        for (d, deck) in self.decks.iter_mut().enumerate() {
            if deck.side == side && own.is_none_or(|own| own.has(d)) {
                deck.fader_start(play, engine);
            }
        }
    }

    /// The deck a controller's deck `d` works: a two-deck controller (no
    /// layers for decks 3 and 4) with two decks on screen works the deck
    /// shown on each side (1 or 3, 2 or 4).
    fn shown_deck(&self, d: usize) -> usize {
        if self.config.back_to_back {
            return d; // its controller's own already
        }
        let layers = self.controllers[0]
            .mapping()
            .bindings
            .iter()
            .any(|b| matches!(b.action, Action::Deck(d, _) if d >= 2));
        if !layers && !self.config.four() { self.active_decks[d % 2] } else { d }
    }

    fn apply_deck_event(
        &mut self,
        d: usize,
        action: DeckAction,
        value: Value,
        ctx: &egui::Context,
    ) {
        use DeckAction as A;
        let pressed = matches!(value, Value::Pressed(true));
        let d = self.shown_deck(d);
        // The deck a control layer is on becomes that side's active deck;
        // mixer channel controls do not switch layers. Controllers with DECK
        // buttons say so themselves: other messages arriving just after a
        // switch (for the deck left behind) must not switch back.
        let mixer = action.is_channel();
        let deck_buttons = self
            .controllers
            .iter()
            .flat_map(|controller| &controller.mapping().bindings)
            .any(|b| matches!(b.action, Action::Deck(_, A::Select)));
        let switches = if deck_buttons { action == A::Select } else { !mixer };
        if switches && (action != A::Select || pressed) && self.active_decks[d % 2] != d {
            self.active_decks[d % 2] = d;
        }
        if switches && pressed {
            self.export_side = d % 2;
        }
        if action == A::Select {
            return;
        }
        match (action, value) {
            (A::PlayPause, _) if pressed => return self.play_pause(d),
            (A::Sync, _) if pressed => return self.toggle_sync(d),
            (A::SyncMaster, _) if pressed => return self.make_master(d),
            (A::Load, _) if pressed => {
                let side = self.library_for_deck(d);
                return self.in_library(side, |app| app.load_selected(d, ctx));
            }
            (A::KeySync, _) if pressed => return self.key_sync(d),
            (A::TapBpm, _) if pressed => {
                if let Some(bpm) = self.decks[d].tap_bpm() {
                    self.status = Some(fill(tr("Deck {}: BPM set to {} by tapping"), &[&(d + 1), &keep!("{:.2}", bpm)]));
                }
                return;
            }
            (A::PadMode(mode), _) if pressed => return self.decks[d].set_pad_mode(mode),
            (A::SamplerStop(n), _) if pressed => return self.sampler_shift_pad(d, n),
            (A::SamplerBankDown, _) if pressed => return self.effects.change_bank(-1),
            (A::SamplerBankUp, _) if pressed => return self.effects.change_bank(1),
            (A::PadFx(slot), Value::Pressed(true)) => {
                let slot = (slot + 8 * self.decks[d].pad_fx_page) % 16;
                self.effects.pad = Some((d, slot));
                return;
            }
            (A::PadFx(_), Value::Pressed(false)) => {
                if self.effects.pad.is_some_and(|(deck, _)| deck == d) {
                    self.effects.pad = None;
                }
                return;
            }
            _ => {}
        }
        let Some(engine) = self.engine.as_mut() else { return };
        let deck = &mut self.decks[d];
        match (action, value) {
            (A::Cue, Value::Pressed(true)) => deck.cue_pressed(engine),
            (A::Cue, Value::Pressed(false)) => deck.cue_released(engine),
            (A::JumpToStart, _) if pressed => deck.jump_to_start(engine),
            (A::HotCue(n), Value::Pressed(true)) => {
                deck.hot_cue_pressed(usize::from(n), false, engine)
            }
            (A::HotCue(n) | A::HotCueGate(n), Value::Pressed(false)) => {
                deck.hot_cue_released(usize::from(n), engine);
            }
            (A::HotCueGate(n), Value::Pressed(true)) => {
                deck.hot_cue_pressed(usize::from(n), true, engine)
            }
            (A::HotCueGateMode, _) if pressed => deck.hot_cue_gate = !deck.hot_cue_gate,
            (A::HotCueDelete(n), _) if pressed => deck.shift_hot_cue(usize::from(n), engine),
            (A::QueueMode, _) if pressed => deck.queue_mode = !deck.queue_mode,
            (A::MemoryPrev, _) if pressed => deck.memory_call(false, engine),
            (A::MemoryNext, _) if pressed => deck.memory_call(true, engine),
            (A::MemorySet, _) if pressed => deck.memory_set(engine),
            (A::MemoryDelete, _) if pressed => deck.memory_delete(),
            (A::LoopMoveBack, _) if pressed => deck.move_loop(-1.0, engine),
            (A::LoopMoveForward, _) if pressed => deck.move_loop(1.0, engine),
            (A::JogSearch, Value::Relative(steps)) => deck.jog_search(steps, engine),
            (A::CrossfaderAssignA | A::CrossfaderAssignThru | A::CrossfaderAssignB, _)
                if pressed =>
            {
                deck.side = match action {
                    A::CrossfaderAssignA => CrossfaderSide::A,
                    A::CrossfaderAssignB => CrossfaderSide::B,
                    _ => CrossfaderSide::Thru,
                };
                deck.apply_mixer(engine);
            }
            (A::TempoFader, Value::Absolute(v)) => {
                deck.set_tempo_fader(crate::deck::fader_with_centre(v * 2.0 - 1.0), engine);
            }
            (A::TempoRangeCycle, _) if pressed => {
                let next = deck.tempo_range.next(&self.config.prefs.tempo_ranges);
                deck.set_tempo_range(next, engine);
            }
            (A::Quantize, _) if pressed => deck.quantize = !deck.quantize,
            (A::Vinyl, _) if pressed => deck.vinyl = !deck.vinyl,
            (A::KeyLock, _) if pressed => deck.toggle_key_lock(engine),
            (A::JogTouch, Value::Pressed(touched)) => deck.jog_touch(touched, engine),
            (A::JogTurn, Value::Relative(steps)) => deck.jog_wheel(steps, engine),
            (A::WheelScratch, _) if pressed => deck.toggle_wheel_scratch(engine),
            (A::JogScratch, Value::Relative(steps)) => deck.jog_scratch(steps, engine),
            (A::LoopIn, _) if pressed => deck.loop_in(engine),
            (A::LoopOut, _) if pressed => deck.loop_out(engine),
            (A::ReloopExit, _) if pressed => deck.reloop_exit(engine),
            (A::AutoLoop, _) if pressed => deck.beat_loop(4.0, engine),
            (A::LoopHalf, _) if pressed => deck.call_during_loop(false, engine),
            (A::LoopDouble, _) if pressed => deck.call_during_loop(true, engine),
            (A::LoopResizeHalf, _) if pressed => deck.resize_loop(0.5, engine),
            (A::LoopResizeDouble, _) if pressed => deck.resize_loop(2.0, engine),
            (A::LoopSizeTurn, Value::Relative(steps)) => {
                deck.resize_loop(2f64.powi(steps.clamp(-4, 4)), engine);
            }
            (A::BeatJump(n), _) if pressed => deck.pad_beat_jump(usize::from(n), engine),
            (A::BeatJumpBack, _) if pressed => deck.beat_jump(-deck.jump_size, engine),
            (A::BeatJumpForward, _) if pressed => deck.beat_jump(deck.jump_size, engine),
            (A::BeatJumpRangeHalf, _) if pressed => deck.change_jump_range(0.5),
            (A::BeatJumpRangeDouble, _) if pressed => deck.change_jump_range(2.0),
            (A::BeatLoop(n), _) if pressed => {
                deck.beat_loop(deck.pad_loop_beats(usize::from(n)), engine)
            }
            (A::Volume, Value::Absolute(v)) => {
                deck.volume = v;
                deck.apply_mixer(engine);
            }
            (A::Trim, Value::Absolute(v)) => {
                deck.trim = v;
                deck.apply_mixer(engine);
            }
            (A::StemPart(part), _) if pressed => deck.toggle_stem(usize::from(part), engine),
            (A::PartIsolator, _) if pressed => deck.toggle_part_isolator(engine),
            // Part Isolator: the EQ knobs set the vocal, instrument and drum levels.
            (A::PartLevel(part), Value::Absolute(v)) => {
                deck.isolator[usize::from(part.min(2))] = v;
                deck.apply_stems(engine);
            }
            (A::EqLow | A::EqMid | A::EqHigh, Value::Absolute(v)) if deck.part_isolator => {
                let part = match action {
                    A::EqHigh => 0,
                    A::EqMid => 1,
                    _ => 2,
                };
                deck.isolator[part] = v;
                deck.apply_stems(engine);
            }
            (A::EqLow | A::EqMid | A::EqHigh, Value::Absolute(v)) => {
                let band = match action {
                    A::EqLow => 0,
                    A::EqMid => 1,
                    _ => 2,
                };
                deck.eq[band] = v;
                deck.apply_mixer(engine);
            }
            (A::Filter, Value::Absolute(v)) => {
                let position = v * 2.0 - 1.0;
                deck.filter = if position.abs() < 0.03 { 0.0 } else { position };
                deck.apply_mixer(engine);
            }
            (A::HeadphoneCue, Value::Switched(on)) => {
                deck.headphone_cue = on;
                deck.apply_mixer(engine);
            }
            (A::HeadphoneCue, _) if pressed => {
                deck.headphone_cue = !deck.headphone_cue;
                deck.apply_mixer(engine);
            }
            (A::Slip, _) if pressed => deck.toggle_slip(engine),
            (A::KeyReset, _) if pressed => deck.set_key_shift(0, engine),
            (A::KeyUp, _) if pressed => deck.set_key_shift(deck.key_shift + 1, engine),
            (A::KeyDown, _) if pressed => deck.set_key_shift(deck.key_shift - 1, engine),
            (A::KeyShift(n), _) if pressed => deck.key_shift_pad(usize::from(n), engine),
            (A::BeatJumpRangeSixteenth, _) if pressed => deck.change_jump_range(1.0 / 16.0),
            (A::BeatJumpRangeSixteen, _) if pressed => deck.change_jump_range(16.0),
            (A::BeatLoopSizesHalf, _) if pressed => deck.change_loop_scale(0.5),
            (A::BeatLoopSizesDouble, _) if pressed => deck.change_loop_scale(2.0),
            (A::PadFxPageDown | A::PadFxPageUp, _) if pressed => deck.pad_fx_page ^= 1,
            (A::KeyShiftPageDown, _) if pressed => deck.key_shift_page(-1),
            (A::KeyShiftPageUp, _) if pressed => deck.key_shift_page(1),
            (A::Keyboard(n), _) if pressed => deck.keyboard_pad(usize::from(n), engine),
            (A::KeyboardDown, _) if pressed => deck.keyboard_page(-1),
            (A::KeyboardUp, _) if pressed => deck.keyboard_page(1),
            (A::ActiveLoop, _) if pressed => deck.toggle_active_loop(engine),
            (A::FaderStartPlay, _) if pressed => deck.fader_start(true, engine),
            (A::FaderStartCue, _) if pressed => deck.fader_start(false, engine),
            (A::SamplerPlay(n), _) if pressed => {
                engine.send(Command::SamplerPlay { slot: self.effects.sampler_slot(d, n) });
            }
            _ => {}
        }
    }

    /// Shift + sampler pad: stops the slot while it plays, otherwise loads the
    /// selected track into it.
    fn sampler_shift_pad(&mut self, d: usize, pad: u8) {
        let slot = self.effects.sampler_slot(d, pad);
        let Some(engine) = self.engine.as_mut() else { return };
        if engine.sampler_playing(slot) {
            engine.send(Command::SamplerStop { slot });
            return;
        }
        let Some(id) = self.selected else { return };
        let (path, title) = match self.source {
            Source::Collection => {
                let Some(track) = self.collection.track(id) else { return };
                (track.path.clone(), track.title.clone())
            }
            Source::Usb(_) => {
                let Some(library) = self.usb() else { return };
                let Some(track) = library.library.track(id) else { return };
                (library.resolve(&track.track.file_path), track.track.title.clone())
            }
            Source::Explorer => {
                let Some(file) = self.explorer.files_get(id) else { return };
                (file.path.clone(), file.title.clone())
            }
        };
        self.effects.load_into(slot, path);
        self.status = Some(fill(tr("Loading {} into sampler slot {}"), &[&data(title), &(slot + 1)]));
    }

    /// The BPM Beat FX follow: the master deck's, else the first playing deck's.
    fn fx_bpm(&self) -> f64 {
        let playing = |d: usize| self.engine.as_ref().is_some_and(|e| e.is_playing(d));
        self.master
            .into_iter()
            .chain((0..DECKS).filter(|&d| playing(d)))
            .find_map(|d| self.decks[d].current_bpm())
            .filter(|bpm| *bpm > 20.0)
            .unwrap_or(120.0)
    }

    /// Shifts the deck's key to match the master deck (or another loaded deck).
    fn key_sync(&mut self, d: usize) {
        let Some(engine) = self.engine.as_mut() else { return };
        if self.decks[d].key_synced {
            self.decks[d].set_key_shift(0, engine);
            return;
        }
        let other = self
            .master
            .filter(|&m| m != d)
            .or_else(|| (0..DECKS).find(|&o| o != d && engine.is_playing(o)))
            .or_else(|| (0..DECKS).find(|&o| o != d && self.decks[o].key().is_some()));
        let (Some(target), Some((own, minor))) =
            (other.and_then(|o| self.decks[o].heard_key()), self.decks[d].key())
        else {
            self.status = Some(tr("Key sync needs both tracks' keys"));
            return;
        };
        let deck = &mut self.decks[d];
        let tempo =
            if deck.key_lock { 0 } else { (12.0 * deck.tempo_ratio().log2()).round() as i32 };
        let shift = key_sync_shift(((own + tempo).rem_euclid(12), minor), target);
        deck.set_key_shift(shift, engine);
        deck.key_synced = true;
    }

    fn apply_global_event(&mut self, action: GlobalAction, value: Value) {
        match (action, value) {
            (GlobalAction::BrowseTurn, Value::Relative(steps)) => self.browse(steps),
            // Pressing the browse knob (rekordbox's Forward on most
            // controllers) opens or closes a folder, goes into a playlist, or
            // back out to the playlists.
            (GlobalAction::BrowseForward | GlobalAction::BrowsePress, Value::Pressed(true)) => {
                if self.focus == Focus::Playlists && self.toggle_selected_folder() {
                    self.reveal_playlist = true;
                    return;
                }
                self.focus = match self.focus {
                    Focus::Playlists => Focus::Tracks,
                    Focus::Tracks => Focus::Playlists,
                };
            }
            (GlobalAction::BrowseBack, Value::Pressed(true)) => self.focus = Focus::Playlists,
            (GlobalAction::BrowsePageUp, Value::Pressed(true)) => self.browse(-10),
            (GlobalAction::BrowsePageDown, Value::Pressed(true)) => self.browse(10),
            (GlobalAction::BrowseTop, Value::Pressed(true)) => self.browse(-100_000),
            (GlobalAction::BrowseBottom, Value::Pressed(true)) => self.browse(100_000),
            (GlobalAction::SwitchFocus, Value::Pressed(true)) => {
                self.focus = match self.focus {
                    Focus::Tracks => Focus::Playlists,
                    Focus::Playlists => Focus::Tracks,
                };
            }
            (GlobalAction::Zoom, Value::Relative(steps)) => {
                let (low, high) = (*ZOOM_SECONDS.start(), *ZOOM_SECONDS.end());
                let factor = 1.15f64.powi(-steps);
                self.seconds_visible = (self.seconds_visible * factor).clamp(low, high);
            }
            _ => {}
        }
        let Some(engine) = self.engine.as_mut() else { return };
        let pressed = matches!(value, Value::Pressed(true));
        let fx = &mut self.effects;
        match (action, value) {
            (GlobalAction::MasterCue, _) if pressed => fx.toggle_master_cue(engine),
            (GlobalAction::WheelScratch, _) if pressed => self.toggle_wheel_scratch(None),
            (GlobalAction::ColorFxOn, _) if pressed => fx.toggle_color(engine),
            (GlobalAction::ColorFxSelect, _) if pressed => fx.next_color(engine),
            (GlobalAction::FxDepth, Value::Absolute(v)) => fx.depth = v,
            (GlobalAction::FxOn, _) if pressed => fx.toggle_on(),
            (GlobalAction::FxRelease, _) if pressed => fx.toggle_release(),
            (GlobalAction::FxBeatDown, _) if pressed => fx.change_beat(-1),
            (GlobalAction::FxBeatUp, _) if pressed => fx.change_beat(1),
            (GlobalAction::FxAutoBeat, _) if pressed => fx.tapped_bpm = None,
            (GlobalAction::FxTap, _) if pressed => fx.tap(),
            (GlobalAction::FxType(n), _) if pressed => {
                fx.kind = BeatFxKind::ALL[usize::from(n) % BeatFxKind::ALL.len()];
            }
            (GlobalAction::FxTypeNext, _) if pressed => fx.step_kind(1, &self.config.prefs.beat_fx_cycle),
            (GlobalAction::FxTypePrev, _) if pressed => fx.step_kind(-1, &self.config.prefs.beat_fx_cycle),
            (GlobalAction::FxAssign(n), _) if pressed => {
                fx.target = match n {
                    0..=3 => FxTarget::Channel(usize::from(n)),
                    4 => FxTarget::Master,
                    _ => FxTarget::Sampler,
                };
            }
            (
                GlobalAction::CrossfaderStartPlayA
                | GlobalAction::CrossfaderStartPlayB
                | GlobalAction::CrossfaderStartCueA
                | GlobalAction::CrossfaderStartCueB,
                _,
            ) if pressed => self.crossfader_start(action, None),
            (GlobalAction::Crossfader, Value::Absolute(v)) => {
                self.crossfader = v * 2.0 - 1.0;
                engine.send(Command::SetCrossfader(self.crossfader));
            }
            (GlobalAction::MasterVolume, Value::Absolute(v)) => {
                self.master_volume = v;
                engine.send(Command::SetMasterVolume(v));
            }
            (GlobalAction::HeadphoneMix, Value::Absolute(v)) => {
                self.headphone_mix = v;
                engine.send(Command::SetHeadphoneMix(v));
            }
            (GlobalAction::HeadphoneVolume, Value::Absolute(v)) => {
                self.headphone_volume = v;
                engine.send(Command::SetHeadphoneVolume(v));
            }
            _ => {}
        }
    }

    /// The browse knob moves through playlists or tracks, whichever has focus.
    fn browse(&mut self, steps: i32) {
        // From where a range goes to, not from where it started.
        let from = self.range_end().or(self.selected_position);
        self.marked.clear();
        self.range = None;
        self.reveal_selected = true;
        self.reveal_playlist = true;
        let step = |current: Option<usize>, len: usize| -> Option<usize> {
            if len == 0 {
                return None;
            }
            Some(match current {
                Some(i) => (i as i64 + i64::from(steps)).clamp(0, len as i64 - 1) as usize,
                None => 0,
            })
        };
        match self.focus {
            Focus::Tracks => {
                let rows = self.visible_rows();
                // The selected row itself, or the first copy of the track.
                let current = self.selected.and_then(|s| {
                    rows.iter()
                        .position(|&(_, at)| Some(at) == from)
                        .or_else(|| rows.iter().position(|&(id, _)| id == s))
                });
                if let Some(next) = step(current, rows.len()) {
                    (self.selected, self.selected_position) =
                        (Some(rows[next].0), Some(rows[next].1));
                }
            }
            Focus::Playlists => {
                // The whole tree: the collection, then every export.
                let mut entries = self.tree_entries();
                let current = self.place_in_tree(&entries);
                if let Some(next) = step(current, entries.len()) {
                    // Only where the knob is lights up, not a row clicked before.
                    self.collection_view.picked.clear();
                    self.select_entry(entries.swap_remove(next));
                }
            }
        }
    }

    /// LED and meter values for the controller.
    fn feedback_values(&self) -> HashMap<Feedback, u8> {
        let mut values = HashMap::new();
        let Some(engine) = &self.engine else { return values };
        let on = |b: bool| if b { 127 } else { 0 };
        // Flashing LEDs: on for 250 ms, off for 250 ms.
        let flash = (self.started.elapsed().as_millis() / 250).is_multiple_of(2);
        for (d, deck) in self.decks.iter().enumerate() {
            let loaded = deck.track.is_some();
            let playing = engine.is_playing(d);
            let mut set = |what, value| {
                values.insert(Feedback::Deck(d, what), value);
            };
            set(DeckFeedback::Playing, on(playing));
            set(
                DeckFeedback::AtCue,
                on(loaded && !playing && (engine.position_secs(d) - deck.cue_point).abs() < AT_CUE),
            );
            for n in 0..HOT_CUES {
                let has = deck.track.as_ref().is_some_and(|t| t.hot_cues[n].is_some());
                set(DeckFeedback::HotCueSet(n as u8), on(has));
            }
            set(DeckFeedback::Sync, on(deck.sync));
            set(DeckFeedback::SyncMaster, on(self.master == Some(d)));
            set(DeckFeedback::Quantize, on(deck.quantize));
            for part in 0..rofloxbox_audio::PARTS {
                set(
                    DeckFeedback::StemOn(part as u8),
                    on(deck.has_part(part) && deck.stem_on[part]),
                );
            }
            set(DeckFeedback::PartIsolator, on(deck.part_isolator));
            set(DeckFeedback::Vinyl, on(deck.vinyl));
            set(DeckFeedback::WheelScratch, on(deck.wheel_scratch));
            // Slip flashes while normal playback runs on in the background.
            let slipping = deck.slip
                && playing
                && (deck.is_scratching() || deck.loop_active || deck.slip_held());
            set(DeckFeedback::Slip, on(deck.slip && (!slipping || flash)));
            set(DeckFeedback::QueueMode, on(deck.queue_mode));
            set(DeckFeedback::KeySync, on(deck.key_synced));
            for pad in 0..8u8 {
                let slot = self.effects.sampler_slot(d, pad);
                let lit = if engine.sampler_playing(slot) {
                    flash
                } else {
                    self.effects.samples[slot].is_some()
                };
                set(DeckFeedback::SamplerPlaying(pad), on(lit));
                let semis = i32::from(pad);
                set(DeckFeedback::PadLit(PadMode::BeatJump, pad), on(loaded));
                let looping = deck
                    .active_loop_beats()
                    .is_some_and(|b| (b - deck.pad_loop_beats(usize::from(pad))).abs() < 1e-6);
                set(
                    DeckFeedback::PadLit(PadMode::BeatLoop, pad),
                    on(loaded && (!looping || flash)),
                );
                let current = deck.key_shift == deck.key_shift_base + semis;
                set(
                    DeckFeedback::PadLit(PadMode::KeyShift, pad),
                    on(loaded && (!current || flash)),
                );
                let keyboard = match deck.keyboard_cue {
                    None => {
                        deck.track.as_ref().is_some_and(|t| t.hot_cues[usize::from(pad)].is_some())
                    }
                    Some(_) => deck.key_shift != deck.keyboard_base + semis || flash,
                };
                set(DeckFeedback::PadLit(PadMode::Keyboard, pad), on(loaded && keyboard));
            }
            for slot in 0..16u8 {
                let held = self.effects.pad == Some((d, slot));
                set(DeckFeedback::PadLit(PadMode::PadFx, slot), on(loaded && (!held || flash)));
            }
            for mode in PadMode::ALL {
                set(DeckFeedback::PadMode(mode), on(deck.pad_mode == mode));
            }
            set(DeckFeedback::KeyLock, on(deck.key_lock));
            set(DeckFeedback::LoopActive, on(deck.loop_active));
            set(DeckFeedback::HeadphoneCue, on(deck.headphone_cue));
            set(DeckFeedback::Loaded, on(loaded));
            set(DeckFeedback::Level, (engine.channel_peak(d).clamp(0.0, 1.0) * 127.0) as u8);
            set(DeckFeedback::HotCueGateMode, on(deck.hot_cue_gate));
            // Adjusting a loop end: its button flashes fast, the other's dark.
            let fast_flash = (self.started.elapsed().as_millis() / 100).is_multiple_of(2);
            let ends = [(LoopEdge::In, DeckFeedback::LoopIn), (LoopEdge::Out, DeckFeedback::LoopOut)];
            for (edge, what) in ends {
                let lit = match deck.loop_adjust {
                    Some((adjusting, _)) => adjusting == edge && fast_flash,
                    None => deck.loop_active,
                };
                set(what, on(lit));
            }
            let sides = [CrossfaderSide::A, CrossfaderSide::Thru, CrossfaderSide::B];
            for (n, side) in sides.into_iter().enumerate() {
                set(DeckFeedback::CrossfaderSide(n as u8), on(deck.side == side));
            }
            set(
                DeckFeedback::Selected,
                on(self.config.four() || self.active_decks[d % 2] == d),
            );
            set(DeckFeedback::KeyShifted, on(deck.key_shift != 0));
            set(DeckFeedback::PadFxPage, on(deck.pad_fx_page == 1));
            let narrowest = self.config.prefs.tempo_ranges.iter().min().copied();
            set(DeckFeedback::TempoRangeWide, on(narrowest.is_some_and(|n| deck.tempo_range > n)));
        }
        let scratch = self.decks.iter().all(|deck| deck.wheel_scratch);
        values.insert(Feedback::Global(GlobalFeedback::WheelScratch), on(scratch));
        let fx = &self.effects;
        values.insert(Feedback::Global(GlobalFeedback::FxOn), on(fx.on));
        values.insert(Feedback::Global(GlobalFeedback::FxRelease), on(fx.release));
        values.insert(Feedback::Global(GlobalFeedback::ColorFxOn), on(fx.color_on));
        values.insert(Feedback::Global(GlobalFeedback::MasterCue), on(fx.master_cue));
        values.insert(Feedback::Global(GlobalFeedback::FxBeat), fx.beat_indicator());
        for (n, kind) in BeatFxKind::ALL.into_iter().enumerate() {
            values.insert(Feedback::Global(GlobalFeedback::FxType(n as u8)), on(fx.kind == kind));
        }
        for n in 0..6u8 {
            let target = match n {
                0..=3 => FxTarget::Channel(usize::from(n)),
                4 => FxTarget::Master,
                _ => FxTarget::Sampler,
            };
            values.insert(Feedback::Global(GlobalFeedback::FxAssign(n)), on(fx.target == target));
        }
        values.insert(Feedback::Global(GlobalFeedback::FxTapped), on(fx.tapped_bpm.is_some()));
        values
    }
}

impl RofLoxBoxApp {
    /// Saves what is left and leaves.
    pub(super) fn quit(&mut self) -> ! {
        // A save into rekordbox still running is left to finish next time
        // (see `begin_quit`, which waits for it).
        if self.rekordbox_saving() {
            self.collection.set_rekordbox_unsaved(true);
        }
        let _ = self.collection.save();
        self.save_session(true);
        self.finish_recording();
        self.config.save();
        if !self.config.prefs.keep_stems {
            crate::stems::clear_cache();
        }
        if self.restart {
            self.save_restart_state();
            start_again();
        }
        exit_now();
    }

    /// Quits as closing the window does (rekordbox closed first, a save
    /// into it finished), then starts again: the session comes back.
    pub(super) fn restart(&mut self, ctx: &egui::Context) {
        self.restart = true;
        if self.rekordbox_blocks_quit() {
            self.ask_to_close_rekordbox();
        } else {
            self.begin_quit(ctx);
        }
    }
}

/// Starts this program again, with its arguments; one-run choices (the
/// drawing engine, closing by itself) are left out.
fn start_again() {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut command = std::process::Command::new(exe);
    command
        .args(std::env::args_os().skip(1))
        .env_remove("ROFLOXBOX_RENDERER")
        .env_remove("ROFLOXBOX_CLOSE_AFTER");
    match command.spawn() {
        // Windows lets a new program come to the front only when the one in
        // front allows it.
        #[cfg(windows)]
        Ok(child) => {
            use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
            // SAFETY: a plain call with a process id.
            unsafe {
                AllowSetForegroundWindow(child.id());
            }
        }
        #[cfg(not(windows))]
        Ok(_) => {}
        Err(err) => eprintln!("Starting again failed: {err}"),
    }
}

/// Ends the process now, everything being saved. On Windows without the
/// shutdown that runs every library's exit code: with the audio device's
/// and the MIDI ports' threads still running, that can hang ("Not
/// responding").
fn exit_now() -> ! {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: ends this process; nothing runs after it.
        unsafe {
            TerminateProcess(GetCurrentProcess(), 0);
        }
    }
    std::process::exit(0)
}

/// What is behind the decks and the mixer: seen between their panels.
fn decks_frame(ctx: &egui::Context, usual: egui::Frame) -> egui::Frame {
    if !crate::skin::on_black() {
        return usual;
    }
    usual.fill(crate::skin::gray(if ctx.style().visuals.dark_mode { 0 } else { 200 }))
}

impl eframe::App for RofLoxBoxApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frame_times.frame(frame.info().cpu_usage);
        self.apply_restart_state(ctx);
        let performing = self.mode == mix_editor::Mode::Performance;
        if performing {
            self.edit_view.stop_playing();
        }
        // Before anything is drawn, so focused widgets don't take the arrows.
        // Mixing keys only when performing; changing keys in Settings
        // works in EDIT mode too.
        self.mixing_keys(ctx, performing);
        self.poll_update(ctx);
        if performing {
            let side = if self.config.back_to_back { self.keys_library } else { 0 };
            self.in_library(side, |app| app.library_keys(ctx));
        }
        // winit's window teardown can trip an AppKit exception on recent macOS;
        // nothing needs cleaning up, so leave directly.
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.rekordbox_blocks_quit() {
                // Changes for rekordbox can't be saved while it is open.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.ask_to_close_rekordbox();
            } else {
                // Not closed yet: a save into rekordbox may run first.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.begin_quit(ctx);
            }
        }
        self.quit_waiting_for_rekordbox(ctx);
        self.quit_after_saving(ctx);
        if let Some(at) = self.close_at {
            if Instant::now() >= at {
                self.close_at = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(at - Instant::now());
            }
        }
        if let Some(engine) = self.engine.as_mut() {
            engine.next_frame();
            engine.collect_garbage();
            for deck in &mut self.decks {
                deck.poll(engine);
                if let Some(notice) = deck.notice.take() {
                    self.status = Some(notice);
                }
            }
        }
        self.sync_jog_resolution();
        let count = self.deck_count();
        if self.autoplay
            && let Some(engine) = self.engine.as_mut()
        {
            let decks = &mut self.decks[..count];
            if decks.iter().all(|d| d.track.is_some() && d.loading_title().is_none()) {
                for deck in decks {
                    deck.toggle_play(engine);
                }
                self.autoplay = false;
            }
        }
        for from in 0..self.controllers.len() {
            for event in self.controllers[from].poll() {
                self.apply_event(from, event, ctx);
            }
        }
        self.save_track_edits();
        self.track_history();
        self.poll_collection(ctx);
        self.poll_stems(ctx);
        self.each_library(|app| app.poll_explorer(ctx));
        self.poll_usb(ctx);
        self.poll_replay(ctx);
        self.check_controllers(ctx);
        self.follow_controller_views();
        self.save_session(false);
        self.finish_doubles();
        self.update_sync();
        let bpm = self.fx_bpm();
        if let Some(engine) = self.engine.as_mut() {
            self.effects.update(engine, bpm);
        }
        let values = self.feedback_values();
        // Decks adjusting a loop end take the jog through the app.
        let adjusting = self.decks.iter().enumerate().filter(|(_, d)| d.loop_adjust.is_some());
        let adjusting = adjusting.fold(0, |bits, (i, _)| bits | 1 << i);
        // So do decks the whole wheel scratches.
        let scratching = (0..DECKS)
            .filter(|&d| self.decks[self.shown_deck(d)].wheel_scratch)
            .fold(0, |bits, d| bits | 1 << d);
        let modes: Vec<PadMode> = self.decks.iter().map(|d| d.pad_mode).collect();
        let scratches = |dj: usize| {
            let own = DjDecks(self.config.dj_decks(dj));
            let mut decks = self.decks.iter().enumerate().filter(|(d, _)| own.has(*d));
            decks.all(|(_, deck)| deck.wheel_scratch)
        };
        let scratches = [0, 1].map(scratches);
        let back_to_back = self.config.back_to_back;
        for (controller, scratches) in self.controllers.iter_mut().zip(scratches) {
            controller.bypass_jog(adjusting | scratching);
            controller.send_feedback(
                |f| match f {
                    Feedback::Global(GlobalFeedback::WheelScratch) if back_to_back => {
                        if scratches { 127 } else { 0 }
                    }
                    _ => values.get(&f).copied().unwrap_or(0),
                },
                |deck| modes.get(deck).copied().unwrap_or_default(),
            );
        }

        let busy = self
            .engine
            .as_ref()
            .is_some_and(|e| (0..DECKS).any(|d| e.is_playing(d) || e.is_moving(d)))
            || self.decks.iter().any(|d| d.loading_title().is_some() || d.is_scratching());
        if busy {
            ctx.request_repaint();
        } else if self.controllers.iter().any(Controller::has_output) {
            // Keep meters and LEDs fresh at a low rate.
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        self.top_bar(ctx);
        let performing = self.mode == mix_editor::Mode::Performance;
        // EXPORT is always in rows.
        let in_rows = self.config.deck_rows || self.config.exporting().is_some();
        let on_top = !self.config.vertical_waveforms && !in_rows;
        if performing && self.config.show_waveforms && (on_top || self.config.show_waveform_settings) {
            egui::TopBottomPanel::top("waveforms").show_in(ctx, |ui| {
                if on_top {
                    self.waveforms(ui);
                }
                if self.config.show_waveform_settings {
                    self.waveform_toolbar(ui);
                }
            });
        }
        if performing && self.config.show_fx {
            egui::TopBottomPanel::top("fx").show_in(ctx, |ui| self.fx_panel(ui));
        }
        self.update_status();
        self.drag_hint(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::F12)) {
            self.show_diagnostics = !self.show_diagnostics;
        }
        if self.show_diagnostics {
            // Window and screen details, drawn as a panel (not a floating
            // layer) so it shows even when floating things do not.
            let info = ctx.input(|i| {
                let v = i.viewport();
                format!(
                    "viewport {:?} | content {:?} | points/pixel {:.2} (native {:?}) | monitor {:?} | outer {:?} | inner {:?} | fullscreen {:?} | maximized {:?} | focused {:?}",
                    i.viewport_rect(),
                    i.content_rect(),
                    i.pixels_per_point,
                    v.native_pixels_per_point,
                    v.monitor_size,
                    v.outer_rect,
                    v.inner_rect,
                    v.fullscreen,
                    v.maximized,
                    v.focused,
                )
            });
            let layers = ctx
                .memory(|m| m.layer_ids().filter(|l| l.order != egui::Order::Background).count());
            let bending: Vec<bool> =
                (0..DECKS).map(|d| self.engine.as_ref().is_some_and(|e| e.is_bending(d))).collect();
            let info = format!("{} | {info} | jog bending {bending:?}", self.frame_times.summary());
            egui::TopBottomPanel::bottom("diagnostics").show_in(ctx, |ui| {
                ui.label(
                    RichText::new(fill(tr("{} | floating layers {}"), &[&data(info), &layers])).small().monospace(),
                );
            });
        }
        self.status_bar(ctx);
        self.rekordbox_save_bar(ctx);
        // Decks in rows: as high as they are, and the library the rest.
        let rows = performing && in_rows;
        if rows {
            egui::TopBottomPanel::top("deck rows")
                .frame(decks_frame(ctx, egui::Frame::side_top_panel(&ctx.style())))
                .show_in(ctx, |ui| self.deck_rows(ui));
        }
        let mut filled = false;
        if performing && self.config.show_library {
            // In full screen macOS makes a new window a tab of the app's,
            // hiding the app: then the library stays in the main window.
            let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if self.config.library_detached && !fullscreen {
                self.library_window(ctx);
            } else if rows {
                egui::CentralPanel::default().show_in(ctx, |ui| self.library_halves(ui, ctx));
                filled = true;
            } else {
                egui::TopBottomPanel::bottom("library")
                    .resizable(true)
                    .default_height(if self.config.four() { 200.0 } else { 240.0 })
                    .min_height(100.0)
                    .show_in(ctx, |ui| {
                        // A panel grows to fit what is in it, undoing a drag
                        // that made it lower: so it only sees its own size,
                        // and what doesn't fit is cut off.
                        let rect = ui.available_rect_before_wrap();
                        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        self.library_halves(&mut (&mut inside).into(), ctx);
                        ui.allocate_rect(rect, Sense::hover());
                    });
            }
            self.each_library(|app| app.reveal_playlist = false);
        }
        if rows {
            if !filled {
                egui::CentralPanel::default().show_in(ctx, |_| ());
            }
        } else if performing {
            egui::CentralPanel::default()
                .frame(decks_frame(ctx, egui::Frame::central_panel(&ctx.style())))
                .show_in(ctx, |ui| self.central(ui));
        } else {
            egui::CentralPanel::default().show_in(ctx, |ui| self.edit_view(ui));
        }
        if self.show_controller {
            self.controller_window(ctx);
        }
        self.duplicate_dialog(ctx);
        self.delete_playlists_dialog(ctx);
        self.each_library(|app| app.add_folder_dialog(ctx));
        self.forget_tracks_dialog(ctx);
        self.own_sections_dialogs(ctx);
        self.cue_color_menu(ctx);
        self.convert_dialog(ctx);
        self.cleanup_dialog(ctx);
        self.edit_dialog(ctx);
        self.cue_templates_window(ctx);
        self.missing_files_window(ctx);
        if self.show_prefs {
            self.prefs_window(ctx);
        }
        // Test aid: move the window to "x,y" two seconds after start (to
        // try another monitor while running).
        if let Ok(target) = std::env::var("ROFLOXBOX_MOVE_TO")
            && self.started.elapsed() > Duration::from_secs(2)
            && !self.moved_window
            && let Some((x, y)) = target.split_once(',')
            && let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>())
        {
            self.moved_window = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
        }
        if !self.setup_open() && self.whats_new {
            // Tours wait until it is read.
            self.whats_new = crate::whats_new::window(ctx, &self.config.prefs.language, self.config.whats_new_seen);
            if !self.whats_new {
                self.config.whats_new_seen = crate::whats_new::newest();
                self.config.save();
            }
        } else if !self.setup_open() {
            self.start_tours_when_due();
            self.run_tour(ctx);
        } else {
            self.setup_page(ctx);
        }
        if std::env::var_os("ROFLOXBOX_TARGETS").is_some() {
            crate::tour::show_targets(ctx);
        }
        // Files from the file manager dropped where nothing took them go
        // into the collection.
        if let Some(files) = self.os_drag.unclaimed(ctx) {
            self.source = Source::Collection;
            self.add_music(files);
        }
        self.handle_screenshot(ctx);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.os_drag.feed(ctx, raw_input);
        if let Some(drag) = self.scripted_drag.as_mut()
            && !drag.feed(ctx, raw_input)
        {
            self.scripted_drag = None;
        }
    }
}

impl RofLoxBoxApp {
    /// Loads the tours and starts the first auto one not done yet.
    /// Test aid: `ROFLOXBOX_TOUR=id` or `id:step` (from 1) shows that one.
    fn load_tours(&mut self) {
        let (tours, errors) = crate::tour::load(&crate::config::data_dir().join("tours"));
        self.tours = tours;
        if !errors.is_empty() {
            self.status = Some(Text::join(errors, "; "));
        }
        if let Ok(forced) = std::env::var("ROFLOXBOX_TOUR") {
            let (id, step) = forced.split_once(':').unwrap_or((&forced, "1"));
            self.start_tour(id);
            if let Some(run) = &mut self.tour {
                run.step = step.parse::<usize>().unwrap_or(1).saturating_sub(1);
            }
            self.reveal_tour_step();
        } else if self.screenshot.is_none() {
            let done = &self.config.tours_done;
            let id = self.tours.iter().find(|t| t.auto && !done.contains(&t.id)).map(|t| t.id.clone());
            if let Some(id) = id {
                self.start_tour(&id);
            }
        }
    }

    /// Starts a tour whose moment has come (`start-when`), once: not while
    /// another runs, nor one finished or skipped before.
    fn start_tours_when_due(&mut self) {
        // Not in screenshots (test aid ROFLOXBOX_TRIGGER_TOURS lets them).
        let shooting = self.screenshot.is_some() && std::env::var_os("ROFLOXBOX_TRIGGER_TOURS").is_none();
        if self.tour.is_some() || shooting {
            return;
        }
        let due = self.tours.iter().find(|t| {
            !t.start_when.is_empty()
                && !self.config.tours_done.contains(&t.id)
                && t.start_when.iter().all(|c| self.tour_holds(*c))
        });
        if let Some(id) = due.map(|t| t.id.clone()) {
            self.start_tour(&id);
        }
    }

    fn start_tour(&mut self, id: &str) {
        self.tour = self
            .tours
            .iter()
            .position(|t| t.id == id)
            .map(|tour| crate::tour::Running { tour, step: 0 });
        self.reveal_tour_step();
    }

    /// Whether `c` holds now, for tour steps.
    fn tour_holds(&self, c: crate::tour::Condition) -> bool {
        use crate::tour::Condition;
        match c {
            Condition::Performance => self.mode == mix_editor::Mode::Performance,
            Condition::Edit => self.mode == mix_editor::Mode::Edit,
            Condition::PrefsOpen => self.show_prefs,
            Condition::PrefsClosed => !self.show_prefs,
            Condition::Recording => self.recording.is_some(),
            Condition::NotRecording => self.recording.is_none(),
            Condition::TwoDecks => !self.config.four(),
            Condition::FourDecks => self.config.four(),
            Condition::RekordboxWriteOn => self.config.prefs.rekordbox_write,
            Condition::RekordboxWriteOff => !self.config.prefs.rekordbox_write,
            Condition::ControllerConnected => self.controllers[0].port().is_some(),
            Condition::NoAudioOutput => self.engine.is_none(),
            Condition::MacOs => cfg!(target_os = "macos"),
            Condition::Windows => cfg!(windows),
            Condition::Linux => cfg!(target_os = "linux"),
            Condition::SessionOpen => self.edit_view.session_open(),
            Condition::NoSession => !self.edit_view.session_open(),
            Condition::HasMarkers => self.edit_view.has_markers(),
            Condition::PrefsTab(tab) => self.show_prefs && self.prefs_tab == tab,
            Condition::NotPrefsTab(tab) => !(self.show_prefs && self.prefs_tab == tab),
            Condition::SectionsShown | Condition::NoSectionsShown => {
                let shown = self.shown_decks().into_iter().any(|d| {
                    self.decks[d].track.as_ref().is_some_and(|t| !t.sections.is_empty())
                });
                shown == (c == Condition::SectionsShown)
            }
            Condition::QueueButtonShown => self
                .config
                .shown_layout()
                .is_shown(crate::layout::DeckElement::QueueMode),
            Condition::CueTemplatesOpen => self.cue_templates.is_open(),
            Condition::HasCueTemplates => !self.config.prefs.cue_templates.is_empty(),
        }
    }

    /// Brings up the part of the app the current tour step points at: its
    /// Settings page, EDIT, or the library.
    fn reveal_tour_step(&mut self) {
        // Revealing can make that step skip itself (its page now open):
        // then bring up the next one's too.
        let mut last = None;
        for _ in 0..4 {
            let Some(run) = self.tour else { return };
            let Some(target) = crate::tour::upcoming(&self.tours, run, |c| self.tour_holds(c))
            else {
                return;
            };
            if last == Some(target) {
                return;
            }
            last = Some(target);
            self.reveal(target);
        }
    }

    fn reveal(&mut self, target: crate::tour::Target) {
        use crate::tour::Target;
        let page = match target {
            Target::PrefsGeneral => Some(PrefsTab::General),
        Target::PrefsDeck => Some(PrefsTab::Deck),
            Target::PrefsMixer => Some(PrefsTab::Mixer),
            Target::PrefsKeyboard => Some(PrefsTab::Keyboard),
            Target::PrefsStems | Target::StemModels | Target::LiveStems => Some(PrefsTab::Stems),
            Target::StemPresets => {
                self.open_stem_presets = true;
                Some(PrefsTab::Stems)
            }
            Target::PrefsLibrary | Target::RekordboxWrite => Some(PrefsTab::Library),
            Target::PrefsAppearance => Some(PrefsTab::View),
            Target::PrefsAnalysis => Some(PrefsTab::Analysis),
            Target::PrefsEdit => Some(PrefsTab::Edit),
            Target::PrefsAudio => Some(PrefsTab::Audio),
            Target::PrefsWaveforms => Some(PrefsTab::Waveforms),
            _ => None,
        };
        if let Some(tab) = page {
            self.show_prefs = true;
            self.prefs_tab = tab;
        }
        match target {
            Target::EditOpen
            | Target::EditSave
            | Target::EditRender
            | Target::EditPlay
            | Target::EditMarkers
            | Target::EditTools
            | Target::EditUndo
            | Target::EditLanes
            | Target::EditRuler
            | Target::EditSnap => self.mode = mix_editor::Mode::Edit,
            Target::CueTemplatePreview
            | Target::CueTemplateRules
            | Target::CueTemplateOptions
            | Target::CueTemplateLearn
            | Target::CueTemplateSet => self.open_cue_templates(),
            Target::LibrarySearch => {
                self.mode = mix_editor::Mode::Performance;
                self.config.show_library = true;
            }
            _ => {}
        }
    }

    /// Shows the step of the tour going on; a finished tour is remembered.
    fn run_tour(&mut self, ctx: &egui::Context) {
        use crate::tour::{Condition, Outcome};
        let Some(mut run) = self.tour else { return };
        let holds = |c: Condition| self.tour_holds(c);
        match crate::tour::show(ctx, &self.tours, &mut run, holds, CUE_COLOR, WARN) {
            Outcome::Showing => self.tour = Some(run),
            Outcome::Next(open_prefs) => {
                if let Some(tab) = open_prefs {
                    self.show_prefs = true;
                    self.prefs_tab = tab;
                }
                self.tour = Some(run);
                self.reveal_tour_step();
            }
            Outcome::Finished => {
                self.tour = None;
                let id = &self.tours[run.tour].id;
                if !self.config.tours_done.contains(id) {
                    self.config.tours_done.push(id.clone());
                    self.config.save();
                }
            }
        }
    }

    /// A finished update check: in the log, and the top bar offers a newer
    /// release.
    fn poll_update(&mut self, ctx: &egui::Context) {
        if self.update.checking() {
            // Look again soon without waiting for input.
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        use crate::update::Outcome;
        let as_version = std::env::var("ROFLOXBOX_UPDATE_AS").ok();
        let line = match self.update.poll(as_version.as_deref().unwrap_or(crate::VERSION)) {
            Some(Outcome::Newer(r)) => (crate::lang::fill(tr("Update: {} is out (this is {})"), &[&data(&r.version), &keep!("{}", crate::VERSION)]), false),
            Some(Outcome::UpToDate(_)) => (crate::lang::fill(tr("Up to date ({})"), &[&keep!("{}", crate::VERSION)]), false),
            Some(Outcome::Failed(err)) => (crate::lang::fill(tr("Couldn't check for updates: {}"), &[&err]), false),
            None => return,
        };
        self.log(line.0, line.1);
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        let mut start = None;
        egui::TopBottomPanel::top("bar").show_in(ctx, |ui| {
            ui.horizontal(|ui| {
                // What comes and goes is at the end, so that nothing moves.
                let version = fill(tr("Version {}"), &[&keep!("{}", crate::VERSION)]);
                let name = RichText::new(keep!("{}", crate::APP_NAME)).heading();
                if let Some(release) = &self.update.offer {
                    let offer = fill(tr("Update {} available"), &[&data(&release.version)]);
                    let name = egui::Label::new(name.color(UPDATE)).sense(egui::Sense::click());
                    if ui.add(name).on_hover_text(offer).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(crate::update::DOWNLOAD_PAGE));
                    }
                } else {
                    ui.label(name).on_hover_text(version);
                }
                ui.separator();
                use mix_editor::Mode;
                ui.selectable_value(&mut self.mode, Mode::Performance, tr("PERFORMANCE"))
                    .on_hover_text(tr("Decks, mixer and library"))
                    .tour(Target::ModePerformance);
                ui.selectable_value(&mut self.mode, Mode::Edit, tr("EDIT"))
                    .on_hover_text(tr("Edit a recorded set"))
                    .tour(Target::ModeEdit);
                ui.separator();

                let mut chosen = None;
                let working = self.engine.as_ref().filter(|e| !e.is_lost());
                let device = working.map_or_else(|| tr("No audio"), |e| data(e.info().device.clone()));
                let silent = working.is_none();
                // Blinks while nothing can be heard, so that it gets opened.
                ui.scope(|ui| {
                    if silent {
                        let on = ui.input(|i| i.time) % 1.0 < 0.5;
                        let color = if on { Color32::from_rgb(200, 45, 35) } else { Color32::from_rgb(80, 25, 20) };
                        let widgets = &mut ui.visuals_mut().widgets;
                        for look in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.open] {
                            (look.bg_fill, look.weak_bg_fill) = (color, color);
                            look.bg_stroke = Stroke::new(1.0_f32, WARN);
                            look.fg_stroke.color = Color32::WHITE;
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                    let list = egui::ComboBox::from_id_salt("audio").width(150.0).truncate().worded(device).choices(ui, |ui| {
                        let names = Engine::output_devices();
                        if silent {
                            let what = if names.is_empty() {
                                tr("No sound output found. Connect one, then open this again.")
                            } else {
                                tr("There is no sound. Choose where it should play:")
                            };
                            ui.label(RichText::new(what).color(WARN));
                            if let Some(err) = &self.engine_error {
                                ui.label(RichText::new(err).small().weak());
                            }
                            ui.separator();
                        }
                        for name in names {
                            if ui.selectable_label(false, data(&name)).clicked() {
                                chosen = Some(name);
                            }
                        }
                    });
                    let response = list.response;
                    let response = if silent { response.on_hover_text(tr("No sound output works. Click to choose one.")) } else { response };
                    response.tour(Target::AudioDevice);
                });
                if let Some(name) = chosen {
                    self.start_engine(Some(name));
                }
                let format = match self.engine.as_ref().filter(|e| !e.is_lost()).map(Engine::info) {
                    Some(info) => fill(tr("{} Hz · {} ch"), &[&info.sample_rate, &info.channels]),
                    None => keep!("–"),
                };
                let size = vec2(112.0, ui.spacing().interact_size.y);
                ui.add_sized(size, egui::Label::new(format).truncate());
                ui.toggle_value(&mut self.show_prefs, tr("⚙ Settings")).tour(Target::Preferences);
                ui.toggle_value(&mut self.status_bar.log_open, tr("📜 Log"))
                    .on_hover_text(tr("All messages"))
                    .tour(Target::Log);
                ui.separator();
                self.record_button(ui);
                ui.separator();
                if let Some(mut decks) = self.config.exporting() {
                    self.export_switch(ui, &mut decks);
                } else {
                    let mut four = self.config.four_decks;
                    let two_decks = ui.selectable_value(&mut four, false, tr("2 decks"));
                    let four_decks = ui.selectable_value(&mut four, true, tr("4 decks"));
                    two_decks.union(four_decks).tour(Target::DeckCount);
                    if four != self.config.four_decks {
                        self.config.show_decks(four);
                        self.config.save();
                    }
                }
                ui.separator();
                self.layout_buttons(ui);
                ui.menu_button(tr("Tours"), |ui| {
                    for tour in &self.tours {
                        if ui.button(from_file(&tour.name)).clicked() {
                            start = Some(tour.id.clone());
                        }
                    }
                    ui.separator();
                    self.whats_new |= ui.button(tr("What's new")).clicked();
                });
                ui.separator();
                let mut stems = self.config.prefs.live_stems;
                if ui
                    .toggle_value(&mut stems, tr("STEMS"))
                    .on_hover_text(
                        tr("Stems on the decks. Off saves CPU"),
                    )
                    .tour(Target::Stems)
                    .changed()
                {
                    self.set_live_stems(stems);
                    self.config.save();
                }
                ui.separator();
                let label = if self.config.back_to_back {
                    let connected = self.controllers.iter().filter(|c| c.port().is_some()).count();
                    keep!("B2B {connected}/2")
                } else {
                    let port = self.controllers[0].port();
                    port.map_or_else(|| tr("🎛 Controller"), |p| keep!("🎛 {p}"))
                };
                ui.toggle_value(&mut self.show_controller, label).tour(Target::Controller);
                self.notices(ui);
            });
        });
        if let Some(id) = start {
            self.start_tour(&id);
        }
    }

    /// What is only there at times, at the end of the top bar.
    fn notices(&mut self, ui: &mut Ui) {
        let dropped = self.recording.as_ref().map_or(0, |r| r.dropped_frames());
        if dropped > 0 {
            ui.separator();
            ui.label(RichText::new(fill(tr("{} frames lost"), &[&dropped])).small().color(WARN))
                .on_hover_text(tr("Disk too slow; try another drive"));
        }
        if let Some(release) = self.update.offer.clone() {
            ui.separator();
            let open = ui
                .button(RichText::new(fill(tr("Update {} available"), &[&data(&release.version)])).color(UPDATE))
                .on_hover_text(fill(tr("This is {}. Opens the page with the downloads."), &[&keep!("{}", crate::VERSION)]));
            if open.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(crate::update::DOWNLOAD_PAGE));
            }
            if ui.small_button(keep!("×")).on_hover_text(tr("Hide until the next start")).clicked() {
                self.update.offer = None;
            }
        }
    }

    /// One button in two halves: what is on screen, and the presets of it.
    fn layout_buttons(&mut self, ui: &mut Ui) {
        use egui::containers::menu::{MenuButton, MenuConfig};
        let round = ui.visuals().widgets.inactive.corner_radius;
        let left = egui::CornerRadius { ne: 0, se: 0, ..round };
        let right = egui::CornerRadius { nw: 0, sw: 0, ..round };
        let half = |name: Text, corners| {
            let stays = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            MenuButton::from_button(egui::Button::new(name).corner_radius(corners)).config(stays)
        };
        let buttons = ui.horizontal(|ui| {
            // Their borders are one line between them.
            ui.spacing_mut().item_spacing.x = -1.0;
            half(tr("Layout"), left).menu(ui, |ui| self.view_menu(ui));
            let four = self.config.four_decks;
            half(tr("Layout presets"), right).menu(ui, |ui| self.layout_presets_menu(ui, four));
        });
        buttons.response.tour(crate::tour::Target::ViewMenu);
    }

    /// EXPORT's 1 or 2 decks, and the way back from it.
    fn export_switch(&mut self, ui: &mut Ui, decks: &mut u8) {
        ui.label(RichText::new(keep!("EXPORT")).strong());
        let one = ui.selectable_value(decks, 1, tr("1 deck"));
        let two = ui.selectable_value(decks, 2, tr("2 decks"));
        one.union(two).tour(crate::tour::Target::DeckCount);
        if *decks != self.config.export_decks {
            self.config.export_decks = *decks;
            self.config.save();
        }
        if ui.small_button(keep!("✖")).on_hover_text(tr("Back to the layout from before")).clicked() {
            self.config.leave_export();
            crate::widgets::apply_theme(ui.ctx(), &self.config.prefs);
            self.config.save();
        }
    }

    /// The Layout menu's contents: waveforms, what is shown, deck elements and
    /// layout, presets, screen arrangement. Also on Settings →
    /// Appearance, so both are the same.
    fn view_menu(&mut self, ui: &mut Ui) {
        let before = (
            (self.config.vertical_waveforms, self.config.deck_rows),
            (self.config.show_waveforms, self.config.show_waveform_settings),
            self.config.show_mixer,
            self.config.show_library,
            self.config.show_fx,
        );
        ui.label(RichText::new(tr("Waveforms")).small().weak());
        for (place, name) in [
            ((false, false), tr("Horizontal (top)")),
            ((true, false), tr("Vertical (between decks)")),
            ((false, true), tr("Beside each deck (decks in rows)")),
        ] {
            // In rows, the other setting only waits for columns again.
            let (vertical, rows) = (self.config.vertical_waveforms, self.config.deck_rows);
            // EXPORT has them beside the decks.
            let free = self.config.exporting().is_none();
            let radio = ui.add_enabled_ui(free, |ui| ui.radio((vertical && !rows, rows) == place, name)).inner;
            if radio.clicked() {
                (self.config.vertical_waveforms, self.config.deck_rows) = place;
            }
        }
        ui.separator();
        ui.checkbox(&mut self.config.show_waveforms, tr("Waveforms"));
        ui.add_enabled_ui(self.config.show_waveforms, |ui| {
            ui.checkbox(&mut self.config.show_waveform_settings, tr("Zoom and colors by the waveforms"));
        });
        let keep = ui.checkbox(&mut self.config.keep_overview, tr("Waveform in the decks keeps its height"));
        if keep.on_hover_text(tr("With little room, the buttons and pads get smaller first")).changed() {
            self.config.save();
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.config.show_mixer, tr("Mixer"));
            sticky_menu(ui, tr("parts"), |ui| {
                use crate::parts::{MixerPart, grouped_checkboxes};
                let hidden = &mut self.config.hidden_mixer_parts;
                if grouped_checkboxes(
                    ui,
                    &MixerPart::GROUPS,
                    MixerPart::label,
                    hidden,
                ) {
                    self.config.save();
                }
                ui.separator();
                let by_knobs = &mut self.config.meters_by_knobs;
                if ui.checkbox(by_knobs, tr("Level meters beside the knobs")).changed() {
                    self.config.save();
                }
            });
        });
        ui.checkbox(&mut self.config.show_library, tr("Library"));
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.config.show_fx, tr("FX and sampler"));
            sticky_menu(ui, tr("parts"), |ui| {
                use crate::parts::{FxPart, grouped_checkboxes};
                let hidden = &mut self.config.hidden_fx_parts;
                if grouped_checkboxes(ui, &FxPart::GROUPS, FxPart::label, hidden) {
                    self.config.save();
                }
            });
        });
        ui.separator();
        let four = self.config.four_decks;
        let exporting = self.config.exporting().is_some();
        let which = match four {
            _ if exporting => keep!("EXPORT"),
            true => keep!("4-deck"),
            false => keep!("2-deck"),
        };
        sticky_menu(ui, fill(tr("Deck elements ({} layout)"), &[&which]), |ui| {
            use crate::layout::DeckElement;
            let layout = self.config.shown_layout_mut();
            let all = || DeckElement::GROUPS.iter().flat_map(|(_, elements)| elements.iter().copied());
            let mut hidden: Vec<DeckElement> = all().filter(|e| !layout.is_shown(*e)).collect();
            let boxes = |ui: &mut Ui| {
                crate::parts::grouped_checkboxes(ui, &DeckElement::GROUPS, DeckElement::label, &mut hidden)
            };
            let mut changed = ScrollArea::vertical().show_in(ui, boxes).inner;
            for element in all() {
                if layout.is_shown(element) == hidden.contains(&element) {
                    layout.set_shown(element, !hidden.contains(&element));
                }
            }
            ui.separator();
            changed |= ui.checkbox(&mut layout.mirror, tr("Mirror the right deck")).changed();
            let gap = egui::Slider::new(&mut layout.gap, 0..=40).worded(tr("Space between sections"));
            changed |= ui.add(gap).changed();
            let play = crate::layout::Section::Play;
            let mut stacked = layout.stacked.contains(&play);
            if ui.checkbox(&mut stacked, tr("CUE over Play")).changed() {
                layout.stacked.retain(|s| *s != play);
                if stacked {
                    layout.stacked.push(play);
                }
                changed = true;
            }
            changed |= ui.checkbox(&mut layout.filled, tr("Buttons and pads fill the deck")).changed();
            changed |= ui.checkbox(&mut layout.platter, tr("Tempo as a white platter")).changed();
            if changed {
                self.config.save();
            }
        });
        if ui
            .checkbox(&mut self.editing_layout, tr("Edit deck layout (drag sections)"))
            .changed()
        {
            ui.close();
        }
        ui.menu_button(tr("Screen arrangement"), |ui| {
            for (name, layout) in crate::screen_layout::ScreenLayout::built_in() {
                let current = self.config.screen_layout == layout;
                if ui.selectable_label(current, name).clicked() {
                    self.config.screen_layout = layout;
                    self.config.save();
                    ui.close();
                }
            }
            ui.label(
                RichText::new(
                    tr("Or move them yourself: Edit layout, then drag their bars."),
                )
                .small()
                .weak(),
            );
        });
        ui.separator();
        if self.setup_again_button(ui) {
            ui.close();
            return;
        }
        let after = (
            (self.config.vertical_waveforms, self.config.deck_rows),
            (self.config.show_waveforms, self.config.show_waveform_settings),
            self.config.show_mixer,
            self.config.show_library,
            self.config.show_fx,
        );
        if before != after {
            self.config.save();
        }
    }

    /// Horizontal waveform strip: one row per deck, in mixer channel order.
    fn waveforms(&mut self, ui: &mut Ui) {
        let count = self.deck_count();
        let height = if count > 2 { 52.0 } else { 84.0 };
        for index in self.mixer_channels() {
            self.deck_waveform(ui, index, vec2(ui.available_width(), height), false);
        }
    }

    /// One deck's scrolling waveform; dragging it stops the deck and moves
    /// through the track, clicking jumps there.
    fn deck_waveform(&mut self, ui: &mut Ui, index: usize, size: egui::Vec2, vertical: bool) {
        // The zoom is real time: a deck playing faster shows more of its
        // track, so beats of synced decks line up across the whole width.
        let visible = self.seconds_visible * self.decks[index].tempo_ratio().max(0.05);
        let Some(engine) = self.engine.as_mut() else { return };
        let deck = &self.decks[index];
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        if self.config.prefs.scroll_zoom && response.hovered() {
            // Scrolling up (or pinching out) shows less, like a wheel notch
            // of the controller's zoom.
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            if scroll != 0.0 || pinch != 1.0 {
                let factor = 1.15f64.powf(-f64::from(scroll) / 50.0) / f64::from(pinch);
                let (low, high) = (*ZOOM_SECONDS.start(), *ZOOM_SECONDS.end());
                self.seconds_visible = (self.seconds_visible * factor).clamp(low, high);
            }
        }
        let painter = ui.painter_at(rect);
        let mut jump = None;
        let mut drag = None;
        match &deck.track {
            Some(track) => {
                let position = engine.display_position_secs(index);
                let hot_cues = hot_cue_marks(track);
                let (memory_cues, memory_loops) = track.memory_marks();
                let markers = Markers {
                    beats: &track.beats,
                    hot_cues: &hot_cues,
                    memory_cues: &memory_cues,
                    memory_loops: &memory_loops,
                    cue_point: deck.cue_point,
                    active_loop: deck.loop_region.map(|r| (r, deck.loop_active)),
                    grid_strength: self.config.grid_strength,
                    cue_size: self.config.cue_size,
                    slip: engine.slip_position_secs(index),
                    sections: &track.sections,
                    phrase_ticks: &track.phrase_ticks,
                };
                draw_detail(
                    &painter,
                    rect,
                    vertical,
                    &track.waveform,
                    position,
                    visible,
                    self.config.waveform_style,
                    self.config.waveform_drawing,
                    &self.config.prefs.waveform_look,
                    if self.config.prefs.eq_waveforms { deck.eq_gains() } else { [1.0; 3] },
                    &markers,
                );
                if response.dragged() {
                    // Dragging the music along: left moves forward horizontally;
                    // vertically, upcoming music is above, so down moves forward.
                    let delta = response.drag_delta();
                    let (moved, length) =
                        if vertical { (delta.y, rect.height()) } else { (-delta.x, rect.width()) };
                    drag = Some(f64::from(moved) / f64::from(length) * visible);
                }
                if response.clicked()
                    && let Some(pointer) = response.interact_pointer_pos()
                {
                    let seconds = detail_time(rect, vertical, pointer, position, visible);
                    jump = Some(seconds.clamp(0.0, track.duration));
                }
            }
            None => {
                painter.rect_filled(rect, 0.0, Color32::from_gray(12));
            }
        }
        let deck = &mut self.decks[index];
        if response.drag_started() {
            deck.grab_waveform(engine);
        }
        if let Some(seconds) = drag {
            deck.drag_waveform(seconds, engine);
        }
        if !response.dragged() {
            deck.release_waveform(engine);
        }
        if let Some(seconds) = jump {
            self.decks[index].seek(seconds, engine);
        }
        let position = engine.display_position_secs(index);
        self.waveform_handles(ui, rect, &response, index, vertical, position, visible);
        painter.write(
            rect.left_top() + vec2(6.0, 4.0),
            egui::Align2::LEFT_TOP,
            keep!("{}", index + 1),
            egui::FontId::proportional(14.0),
            crate::skin::deck(index),
        );
        self.deck_drop_target(ui, rect, ui.id().with(("waveform drop", index)), index);
    }

    fn waveform_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(tr("Zoom"));
            ui.add(
                Slider::new(&mut self.seconds_visible, ZOOM_SECONDS).logarithmic(true).unit(keep!(" s")),
            );
            ui.separator();
            let mut style = self.config.waveform_style;
            ui.selectable_value(&mut style, WaveformStyle::Rgb, tr("RGB"));
            ui.selectable_value(&mut style, WaveformStyle::ThreeBand, tr("3-Band"));
            if style != self.config.waveform_style {
                self.config.waveform_style = style;
                self.config.save();
            }
            if style == WaveformStyle::Rgb {
                let before = self.config.waveform_drawing;
                egui::ComboBox::from_id_salt("waveform drawing")
                    .worded(before.label())
                    .width(70.0)
                    .choices(ui, |ui| {
                        for drawing in crate::waveform::WaveformDrawing::ALL {
                            ui.selectable_value(&mut self.config.waveform_drawing, drawing, drawing.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        tr("How the RGB waveform is drawn (Simplest: rekordbox's own detail, the \
                         lightest); also in Settings → Waveforms"),
                    );
                if self.config.waveform_drawing != before {
                    self.config.save();
                    // The detail tracks are worked out in follows it.
                    self.apply_preferences();
                }
            }
            ui.separator();
            ui.label(tr("Grid"));
            let grid = ui
                .add(Slider::new(&mut self.config.grid_strength, 0.0..=1.5).show_value(false))
                .on_hover_text(tr("Beat grid brightness"));
            if grid.drag_stopped() || (grid.changed() && !grid.dragged()) {
                self.config.save();
            }
            ui.label(tr("Cues"));
            let cues = ui
                .add(Slider::new(&mut self.config.cue_size, 0.6..=2.5).show_value(false))
                .on_hover_text(tr("Size of the hot cue, memory cue and cue markers"));
            if cues.drag_stopped() || (cues.changed() && !cues.dragged()) {
                self.config.save();
            }
            if self.config.prefs.eq_waveforms {
                ui.label(RichText::new(tr("waveforms follow each channel's EQ")).small().weak());
            }
        });
    }

    /// While the layout is edited: what to do, and Done.
    fn editing_bar(&mut self, ui: &mut Ui) {
        if self.editing_layout {
            ui.horizontal(|ui| {
                ui.colored_label(
                    CUE_COLOR,
                    tr("Editing the layout: drag a section to an edge of another one, drag the lines between them to resize. Drag blocks by their bar."),
                );
                if ui.button(tr("Done")).clicked() {
                    self.editing_layout = false;
                }
            });
        }
    }

    /// The decks in rows, each with its waveform beside it; the mixer, when
    /// shown, at the right of them all.
    fn deck_rows(&mut self, ui: &mut Ui) {
        const GAP: f32 = 8.0;
        /// What the library keeps, however many decks there are.
        const LIBRARY: f32 = 160.0;
        self.editing_bar(ui);
        let mixer = if self.config.show_mixer { self.mixer_width() } else { 0.0 };
        let width = ui.available_width() - if mixer > 0.0 { mixer + GAP } else { 0.0 };
        let left = if self.config.show_library { LIBRARY } else { 0.0 };
        // (The panel's own height is only what it needed last time.)
        let most = (ui.ctx().available_rect().height() - left).max(LIBRARY);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let decks = ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = GAP;
                let decks = self.mixer_channels();
                let count = decks.len() as f32;
                for deck in decks {
                    self.deck_row(ui, deck, (most - GAP * (count - 1.0)) / count);
                }
            });
            if mixer > 0.0 {
                // Room for its knobs and faders, also beside a single low row.
                let height = decks.response.rect.height().max(350.0).min(most);
                ui.allocate_ui_with_layout(vec2(mixer, height), Layout::top_down(Align::Center), |ui| {
                    ui.set_width(mixer);
                    self.mixer_ui(ui);
                });
            }
        });
    }

    /// One deck's row: its controls, `most` high at most, and the waveform as
    /// high as they are.
    fn deck_row(&mut self, ui: &mut Ui, deck: usize, most: f32) {
        const CONTROLS: f32 = 640.0;
        let full = ui.available_width();
        // Beside the deck, unless it is in it.
        let inside = self.config.shown_layout().section_shown(crate::layout::Section::Waveform);
        let waveform = self.config.show_waveforms && !inside;
        let width = if waveform {
            (CONTROLS * self.config.prefs.button_scale as f32 / 100.0).min(full * 0.5)
        } else {
            full
        };
        let height = self.usual_deck_height(width).min(most);
        ui.horizontal_top(|ui| {
            self.framed_deck(ui, deck, vec2(width, height), false);
            if waveform {
                self.deck_waveform(ui, deck, vec2(ui.available_width(), height), false);
            }
        });
    }

    /// Decks, vertical waveforms and mixer side by side, leaving out hidden parts.
    fn central(&mut self, ui: &mut Ui) {
        use crate::screen_layout::ScreenBlock as B;
        self.editing_bar(ui);
        let vertical = self.config.vertical_waveforms && self.config.show_waveforms;
        let show_mixer = self.config.show_mixer;
        let shown = |b: B| match b {
            B::LeftWaves | B::RightWaves => vertical,
            B::Mixer => show_mixer,
            B::LeftDecks | B::RightDecks => true,
        };
        let columns: Vec<Vec<B>> = self
            .config
            .screen_layout
            .columns
            .iter()
            .map(|column| column.iter().copied().filter(|&b| shown(b)).collect::<Vec<B>>())
            .filter(|column| !column.is_empty())
            .collect();
        const GAP: f32 = 8.0;
        // Two decks leave room for wider ones.
        let wave_width = if self.config.four() { 112.0 } else { 84.0 };
        let mixer_width = self.mixer_width();
        // Columns without decks are as wide as their contents; deck columns
        // share what is left.
        let fixed = |column: &[B]| -> Option<f32> {
            if column.iter().any(|b| matches!(b, B::LeftDecks | B::RightDecks)) {
                return None;
            }
            let waves = column.iter().filter(|b| b.is_waves()).count() as f32;
            let waves_width = waves * wave_width + (waves - 1.0).max(0.0) * 4.0;
            let mixer = if column.contains(&B::Mixer) { mixer_width } else { 0.0 };
            Some(waves_width.max(mixer))
        };
        let fixed_total: f32 = columns.iter().filter_map(|c| fixed(c)).sum();
        let flexible = columns.iter().filter(|c| fixed(c).is_none()).count().max(1) as f32;
        // A margin so the last column is never clipped.
        let gaps = GAP * columns.len() as f32 + 16.0;
        let deck_width = ((ui.available_width() - fixed_total - gaps) / flexible).max(240.0);
        let height = ui.available_height();
        let editing = self.editing_layout;
        let mut moved = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for column in &columns {
                let width = fixed(column).unwrap_or(deck_width);
                ui.allocate_ui_with_layout(
                    vec2(width, height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = GAP;
                        self.screen_column(ui, column, width, height, editing, &mut moved);
                    },
                );
            }
        });
        if let Some((block, target, edge)) = moved {
            self.config.screen_layout.move_block(block, target, edge);
            self.config.save();
        }
    }

    /// One column of the main screen: its blocks stacked, waveform blocks
    /// next to each other sharing a row, the mixer at its own height.
    fn screen_column(
        &mut self,
        ui: &mut Ui,
        column: &[crate::screen_layout::ScreenBlock],
        width: f32,
        height: f32,
        editing: bool,
        moved: &mut Option<ScreenMove>,
    ) {
        use crate::screen_layout::ScreenBlock as B;
        const GAP: f32 = 8.0;
        let mut groups: Vec<Vec<B>> = Vec::new();
        for &block in column {
            match groups.last_mut() {
                Some(group) if block.is_waves() && group[0].is_waves() => group.push(block),
                _ => groups.push(vec![block]),
            }
        }
        let shared = groups.len() > 1;
        let gaps = GAP * (groups.len() as f32 - 1.0);
        // Sharing a column, the mixer takes what it needs and the rest share
        // what is left (at least a little for the waveforms).
        let mixer_height =
            if shared { (height - gaps - 150.0).clamp(200.0, 470.0) } else { height };
        let has_mixer = column.contains(&B::Mixer);
        let others = groups.iter().filter(|g| g[0] != B::Mixer).count().max(1) as f32;
        let rest = height - gaps - if has_mixer && shared { mixer_height } else { 0.0 };
        let each = rest / others;
        for group in groups {
            let h = if group[0] == B::Mixer { mixer_height } else { each };
            if group.len() == 1 {
                self.screen_block(ui, group[0], vec2(width, h), editing, moved);
                continue;
            }
            let block_width = (width - 4.0 * (group.len() as f32 - 1.0)) / group.len() as f32;
            ui.allocate_ui_with_layout(vec2(width, h), Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &block in &group {
                    self.screen_block(ui, block, vec2(block_width, h), editing, moved);
                }
            });
        }
    }

    /// Draws a block; while editing, with a bar to drag it by, and taking
    /// other blocks dropped on its edges.
    fn screen_block(
        &mut self,
        ui: &mut Ui,
        block: crate::screen_layout::ScreenBlock,
        size: egui::Vec2,
        editing: bool,
        moved: &mut Option<ScreenMove>,
    ) {
        use crate::screen_layout::{Edge, ScreenBlock as B};
        let channels = self.mixer_channels();
        let (left_waves, right_waves) = channels.split_at(channels.len() / 2);
        let (left_waves, right_waves) = (left_waves.to_vec(), right_waves.to_vec());
        let (left, right): (Vec<usize>, Vec<usize>) =
            if self.config.four() {
                (vec![0, 2], vec![1, 3])
            } else {
                (vec![self.active_decks[0]], vec![self.active_decks[1]])
            };
        let rect = ui
            .allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.set_width(size.x);
                let mut height = size.y;
                if editing {
                    const BAR: f32 = 22.0;
                    let id = egui::Id::new(("screen block", block));
                    ui.dnd_drag_source(id, block, |ui| {
                        egui::Frame::new()
                            .fill(crate::skin::gray(45))
                            .corner_radius(crate::skin::corner(3.0))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show_in(ui, |ui| {
                                ui.set_width(size.x - 12.0);
                                let text = RichText::new(fill(tr("{} (drag)"), &[&block.label()]));
                                ui.add(egui::Label::new(text.small()).truncate());
                            });
                    })
                    .response
                    .on_hover_text(tr("Drag to another block's edge"));
                    height -= BAR + ui.spacing().item_spacing.y;
                }
                match block {
                    B::LeftDecks => self.deck_column(ui, &left, size.x, height, false),
                    B::RightDecks => self.deck_column(ui, &right, size.x, height, true),
                    B::LeftWaves => self.wave_column(ui, &left_waves, size.x, height),
                    B::RightWaves => self.wave_column(ui, &right_waves, size.x, height),
                    B::Mixer => {
                        // A wider column (under the waveforms) stretches the mixer.
                        let width = size.x;
                        ui.allocate_ui_with_layout(
                            vec2(size.x, height),
                            Layout::top_down(Align::Center),
                            |ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(width, height),
                                    Layout::top_down(Align::Center),
                                    |ui| {
                                        ui.set_width(width);
                                        self.mixer_ui(ui);
                                    },
                                );
                            },
                        );
                    }
                }
            })
            .response
            .rect;
        if !editing || !egui::DragAndDrop::has_payload_of_type::<B>(ui.ctx()) {
            return;
        }
        let Some(pos) = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos())) else {
            return;
        };
        if !rect.contains(pos) {
            return;
        }
        // The nearest edge says where the dragged block goes.
        let distances = [
            (pos.x - rect.left(), Edge::Left),
            (rect.right() - pos.x, Edge::Right),
            (pos.y - rect.top(), Edge::Above),
            (rect.bottom() - pos.y, Edge::Below),
        ];
        let edge = distances.iter().min_by(|a, b| a.0.total_cmp(&b.0)).map_or(Edge::Right, |d| d.1);
        let stroke = Stroke::new(4.0_f32, crate::skin::accent());
        let painter = ui.painter();
        match edge {
            Edge::Left => painter.vline(rect.left(), rect.y_range(), stroke),
            Edge::Right => painter.vline(rect.right(), rect.y_range(), stroke),
            Edge::Above => painter.hline(rect.x_range(), rect.top(), stroke),
            Edge::Below => painter.hline(rect.x_range(), rect.bottom(), stroke),
        };
        if ui.input(|i| i.pointer.any_released())
            && let Some(dragged) = egui::DragAndDrop::take_payload::<B>(ui.ctx())
        {
            *moved = Some((*dragged, block, edge));
        }
    }

    /// What the mixer needs across for the parts shown.
    fn mixer_width(&self) -> f32 {
        use crate::parts::MixerPart as P;
        let hidden = &self.config.hidden_mixer_parts;
        let show = |part: P| !hidden.contains(&part);
        let channels = self.mixer_channels().len() as f32;
        let strips = channels * MIXER_STRIP + (channels - 1.0) * MIXER_SPACING;
        let master = if MIXER_MASTER_PARTS.iter().any(|&p| show(p)) {
            MIXER_MASTER + MIXER_SPACING
        } else {
            0.0
        };
        let crossfader = if show(P::Crossfader) { 150.0 } else { 0.0 };
        let order = if self.config.four() && show(P::ChannelOrder) { 180.0 } else { 0.0 };
        // The panel's margins on both sides, and a little air.
        (strips + master).max(crossfader).max(order) + 16.0
    }

    /// A column of decks, sharing its height; `mirror` for the right one (see
    /// [`RofLoxBoxApp::deck_ui`]).
    fn deck_column(&mut self, ui: &mut Ui, decks: &[usize], width: f32, height: f32, mirror: bool) {
        const GAP: f32 = 6.0;
        let count = decks.len() as f32;
        let size = vec2(width, (height - GAP * (count - 1.0)) / count);
        ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            for &deck in decks {
                self.framed_deck(ui, deck, size, mirror);
            }
        });
    }

    /// A deck's controls, `size` big, framed when a controller side drives it.
    fn framed_deck(&mut self, ui: &mut Ui, deck: usize, size: egui::Vec2, mirror: bool) {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        // With four decks, the one each controller side drives is framed.
        if self.config.four() && self.active_decks[deck % 2] == deck {
            let stroke = Stroke::new(2.0_f32, crate::skin::deck(deck));
            ui.painter().rect_stroke(rect, crate::skin::corner(4.0), stroke, egui::StrokeKind::Inside);
        }
        let inner = rect.shrink(deck_view::FRAME);
        let mut inside = ui.new_child(egui::UiBuilder::new().id_salt(("deck", deck)).max_rect(inner));
        self.deck_ui(&mut (&mut inside).into(), deck, mirror);
    }

    fn wave_column(&mut self, ui: &mut Ui, decks: &[usize], width: f32, height: f32) {
        ui.allocate_ui_with_layout(vec2(width, height), Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let each = (width - 4.0 * (decks.len() as f32 - 1.0)) / decks.len() as f32;
            for &deck in decks {
                self.deck_waveform(ui, deck, vec2(each, height), true);
            }
        });
    }

    /// Mixer channels left to right: the two decks shown (1 or 3, 2 or
    /// 4) with two; with four, the connected controller's order or the
    /// chosen default.
    fn mixer_channels(&self) -> Vec<usize> {
        if !self.config.four() {
            return self.shown_decks();
        }
        let order = self.config.channel_order;
        order.iter().map(|&ch| ch.clamp(1, DECKS) - 1).collect()
    }

    fn mixer_ui(&mut self, ui: &mut Ui) {
        use crate::parts::MixerPart as P;
        let hidden = self.config.hidden_mixer_parts.clone();
        let show = |part: P| !hidden.contains(&part); let has_crossfader = self.config.has_crossfader();
        // Up to five knobs are stacked per channel; they shrink when the
        // window is short so the fader and crossfader still fit.
        let knobs = [P::Trim, P::High, P::Mid, P::Low, P::Filter].into_iter().filter(|&p| show(p));
        let knobs = knobs.count() as f32;
        let by_knobs = self.config.meters_by_knobs && show(P::ChannelMeter) && knobs > 0.0;
        let room = ui.available_height() - 125.0 - 90.0;
        let channel_knob = (room / knobs.max(1.0) - 16.0).clamp(16.0, 24.0);
        const KNOB: f32 = 24.0;
        let channels = self.mixer_channels();
        let four = self.config.four();
        let current_order = self.config.channel_order;
        let mut new_order = None;
        // Each channel's column, to drop tracks on.
        let mut strips = Vec::new();
        let Some(engine) = self.engine.as_mut() else { return };
        // Faders take whatever height the knobs, buttons and crossfader leave.
        let fader_height =
            (ui.available_height() - knobs * (channel_knob + 16.0) - 125.0).clamp(60.0, 180.0);
        let panel = egui::Frame::new()
            .fill(if crate::skin::on_black() {
                ui.visuals().panel_fill
            } else if ui.visuals().dark_mode {
                crate::skin::tint(Color32::from_rgb(22, 22, 25))
            } else {
                crate::skin::gray(226)
            })
            .corner_radius(crate::skin::corner(6.0))
            .inner_margin(6.0);
        ui.with_layout(Layout::top_down(Align::Center), |ui| {
            panel.show_in(ui, |ui| {
                if four && show(P::ChannelOrder) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tr("Channel order")).small().weak());
                        for order in crate::config::CHANNEL_ORDERS {
                            let label = data(order.map(|c| c.to_string()).join(" "));
                            if ui
                                .selectable_label(
                                    current_order == order,
                                    RichText::new(label).small(),
                                )
                                .clicked()
                            {
                                new_order = Some(order);
                            }
                        }
                    });
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = vec2(MIXER_SPACING, 2.0);
                    // Channel strips share the room the master section leaves,
                    // so hidden parts leave no gap.
                    let master = if MIXER_MASTER_PARTS.iter().any(|&p| show(p)) {
                        MIXER_MASTER + MIXER_SPACING
                    } else {
                        0.0
                    };
                    let count = channels.len() as f32;
                    let strip = ((ui.available_width() - master - (count - 1.0) * MIXER_SPACING)
                        / count)
                        .max(MIXER_STRIP);
                    for &index in &channels {
                        let deck = &mut self.decks[index];
                        let column = ui.vertical(|ui| {
                            ui.set_width(strip);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(keep!("{}", index + 1))
                                        .strong()
                                        .color(crate::skin::deck(index)),
                                );
                                let mut changed = false;
                                let knobs_top = ui.cursor().top();
                                let [low, mid, high] = &mut deck.eq;
                                // One column per channel, top to bottom, like a DJ mixer.
                                if show(P::Trim) {
                                    changed |= knob(
                                        ui,
                                        &mut deck.trim,
                                        0.0..=1.0,
                                        0.5,
                                        keep!("TRIM"),
                                        true,
                                        channel_knob,
                                    )
                                    .changed();
                                }
                                // Part Isolator: the knobs are the parts' levels.
                                let isolating = deck.part_isolator;
                                let [vocal, inst, drums] = &mut deck.isolator;
                                let knobs = if isolating {
                                    [
                                        (P::High, vocal, keep!("VOCAL")),
                                        (P::Mid, inst, keep!("INST")),
                                        (P::Low, drums, keep!("DRUMS")),
                                    ]
                                } else {
                                    [
                                        (P::High, high, keep!("HI")),
                                        (P::Mid, mid, keep!("MID")),
                                        (P::Low, low, keep!("LOW")),
                                    ]
                                };
                                for (part, value, label) in knobs {
                                    if show(part) {
                                        changed |= knob(
                                            ui,
                                            value,
                                            0.0..=1.0,
                                            0.5,
                                            label,
                                            true,
                                            channel_knob,
                                        )
                                        .changed();
                                    }
                                }
                                if show(P::Filter) {
                                    changed |= knob(
                                        ui,
                                        &mut deck.filter,
                                        -1.0..=1.0,
                                        0.0,
                                        keep!("FILTER"),
                                        true,
                                        channel_knob,
                                    )
                                    .changed();
                                }
                                if by_knobs {
                                    // From the first knob to the last one's label.
                                    let size = vec2(6.0, ui.cursor().top() - knobs_top - 4.0);
                                    let left = ui.max_rect().center().x - channel_knob / 2.0 - 13.0;
                                    let place = egui::Rect::from_min_size(egui::pos2(left, knobs_top), size);
                                    let place = egui::UiBuilder::new().max_rect(place);
                                    let mut child = ui.new_child(place);
                                    meter(&mut (&mut child).into(), engine.deck_peak(index), size);
                                }
                                let cue_fill = if deck.headphone_cue {
                                    CUE_COLOR
                                } else {
                                    ui.visuals().widgets.inactive.bg_fill
                                };
                                let cue = egui::Button::new(RichText::new(tr("CUE")).small().strong())
                                    .fill(cue_fill)
                                    .min_size(vec2(44.0, 18.0));
                                if show(P::ChannelCue)
                                    && ui.add(cue).on_hover_text(tr("Headphone cue")).clicked()
                                {
                                    deck.headphone_cue = !deck.headphone_cue;
                                    changed = true;
                                }
                                let by_fader = show(P::ChannelMeter) && !by_knobs;
                                if show(P::Fader) || by_fader {
                                    ui.horizontal(|ui| {
                                        ui.add_space(10.0 + (strip - MIXER_STRIP) / 2.0);
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        if show(P::Fader) {
                                            changed |=
                                                fader(ui, &mut deck.volume, fader_height).changed();
                                        }
                                        if by_fader {
                                            let peak = engine.deck_peak(index);
                                            meter(ui, peak, vec2(6.0, fader_height));
                                        }
                                    });
                                }
                                if show(P::CrossfaderAssign) {
                                    ui.horizontal(|ui| {
                                        ui.add_space(4.0 + (strip - MIXER_STRIP) / 2.0);
                                        ui.spacing_mut().item_spacing.x = 1.0;
                                        for (side, label) in [
                                            (CrossfaderSide::A, keep!("A")),
                                            (CrossfaderSide::Thru, keep!("T")),
                                            (CrossfaderSide::B, keep!("B")),
                                        ] {
                                            let text = RichText::new(label).small();
                                            if ui
                                                .add_enabled(
                                                    has_crossfader,
                                                    egui::Button::selectable(deck.side == side, text),
                                                )
                                                .on_hover_text(tr("Crossfader assign"))
                                                .clicked()
                                            {
                                                deck.side = side;
                                                changed = true;
                                            }
                                        }
                                    });
                                }
                                if changed {
                                    deck.apply_mixer(engine);
                                    deck.apply_stems(engine);
                                }
                            });
                        });
                        strips.push((index, column.response.rect));
                    }
                    if !MIXER_MASTER_PARTS.iter().any(|&p| show(p)) {
                        return;
                    }
                    // A separator here would stretch to the full height and push the crossfader out.
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.set_width(MIXER_MASTER - 6.0);
                        ui.vertical_centered(|ui| {
                            if show(P::MasterLevel) || show(P::MasterMeter) {
                                ui.label(RichText::new(tr("MASTER")).small().strong());
                            }
                            if show(P::MasterLevel)
                                && knob(
                                    ui,
                                    &mut self.master_volume,
                                    0.0..=1.0,
                                    0.8,
                                    keep!("LEVEL"),
                                    false,
                                    KNOB + 4.0,
                                )
                                .changed()
                            {
                                engine.send(Command::SetMasterVolume(self.master_volume));
                            }
                            if show(P::MasterMeter) {
                                ui.horizontal(|ui| {
                                    ui.add_space(20.0);
                                    ui.spacing_mut().item_spacing.x = 3.0;
                                    let peak = engine.master_peak();
                                    meter(ui, peak, vec2(7.0, fader_height));
                                    meter(ui, peak, vec2(7.0, fader_height));
                                });
                            }
                            if !show(P::PhonesMix) && !show(P::PhonesLevel) {
                                return;
                            }
                            ui.label(RichText::new(tr("PHONES")).small().strong());
                            if engine.info().has_headphone_output() {
                                if show(P::PhonesMix)
                                    && knob(
                                        ui,
                                        &mut self.headphone_mix,
                                        0.0..=1.0,
                                        0.0,
                                        keep!("CUE/MST"),
                                        false,
                                        KNOB,
                                    )
                                    .changed()
                                {
                                    engine.send(Command::SetHeadphoneMix(self.headphone_mix));
                                }
                                if show(P::PhonesLevel)
                                    && knob(
                                        ui,
                                        &mut self.headphone_volume,
                                        0.0..=1.0,
                                        0.8,
                                        keep!("LEVEL"),
                                        false,
                                        KNOB,
                                    )
                                    .changed()
                                {
                                    engine.send(Command::SetHeadphoneVolume(self.headphone_volume));
                                }
                            } else {
                                ui.label(RichText::new(tr("needs a 4-channel output")).small().weak());
                            }
                        });
                    });
                });
                if !show(P::Crossfader) {
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(keep!("A")).small());
                    if !self.config.has_crossfader() {
                        let width = (ui.available_width() - 30.0).clamp(120.0, 220.0);
                        ui.add_enabled_ui(false, |ui| crossfader(ui, &mut 0.0, width))
                            .response
                            .on_hover_text(tr("Off: each DJ has both decks on one side of it"));
                    } else if self.config.back_to_back {
                        // One for each DJ, side by side.
                        let [a, b] = [0, 1].map(|dj| {
                            let [one, two] = self.config.dj_decks(dj).map(|d| d + 1);
                            fill(tr("Crossfader of decks {} and {}"), &[&one, &two])
                        });
                        let width = ((ui.available_width() - 70.0) / 2.0).clamp(60.0, 180.0);
                        if crossfader(ui, &mut self.crossfader, width)
                            .on_hover_text(a)
                            .changed()
                        {
                            engine.send(Command::SetCrossfader(self.crossfader));
                        }
                        ui.label(RichText::new(keep!("B")).small());
                        ui.label(RichText::new(keep!("A")).small());
                        // The engine hears of it with the next frame.
                        crossfader(ui, &mut self.second_crossfader, width)
                            .on_hover_text(b);
                    } else {
                        let width = (ui.available_width() - 30.0).clamp(120.0, 220.0);
                        if crossfader(ui, &mut self.crossfader, width).changed() {
                            engine.send(Command::SetCrossfader(self.crossfader));
                        }
                    }
                    ui.label(RichText::new(keep!("B")).small());
                });
            });
        });
        for (index, rect) in strips {
            self.deck_drop_target(ui, rect, ui.id().with(("mixer drop", index)), index);
        }
        // One order for the app, with or without a controller.
        if let Some(order) = new_order {
            self.set_channel_order(order);
        }
    }

    /// Beat FX, Color FX, Master Cue and the sampler, in one strip.
    fn fx_panel(&mut self, ui: &mut Ui) {
        let decks = self.deck_count();
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        use crate::parts::FxPart;
        let hidden = &self.config.hidden_fx_parts;
        let show = |part: FxPart| !hidden.contains(&part);
        let fx = &mut self.effects;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().slider_width = 64.0;
            let mut separate = false;
            if show(FxPart::BeatFx) {
                ui.label(RichText::new(tr("BEAT FX")).small().strong());
                egui::ComboBox::from_id_salt("beat fx")
                    .worded(fx.kind.label())
                    .width(92.0)
                    .choices(ui, |ui| {
                        for kind in BeatFxKind::ALL {
                            ui.selectable_value(&mut fx.kind, kind, kind.label());
                        }
                    });
                if ui.small_button(keep!("◀")).on_hover_text(tr("Shorter beat")).clicked() {
                    fx.change_beat(-1);
                }
                ui.label(RichText::new(keep!("{:>4}", fx.beat_label())).monospace());
                if ui.small_button(keep!("▶")).on_hover_text(tr("Longer beat")).clicked() {
                    fx.change_beat(1);
                }
                let tap = match fx.tapped_bpm {
                    Some(bpm) => format!("TAP {bpm:.0}"),
                    None => "TAP".to_owned(),
                };
                let response = toggle(ui, fx.tapped_bpm.is_some(), data(&tap)).on_hover_text(
                    tr("Tap tempo; right-click: follow master"),
                );
                if response.clicked() {
                    fx.tap();
                }
                if response.secondary_clicked() {
                    fx.tapped_bpm = None;
                }
                ui.add(
                    Slider::new(&mut fx.depth, 0.0..=1.0)
                        .show_value(false)
                        .text(RichText::new(tr("DEPTH")).small()),
                );
                let target_label = |t: FxTarget| match t {
                    FxTarget::Channel(d) => format!("CH{}", d + 1),
                    FxTarget::Master => "MASTER".to_owned(),
                    FxTarget::Sampler => "SAMPLER".to_owned(),
                };
                egui::ComboBox::from_id_salt("fx target")
                    .worded(data(target_label(fx.target)))
                    .width(70.0)
                    .choices(ui, |ui| {
                        for target in (0..decks)
                            .map(FxTarget::Channel)
                            .chain([FxTarget::Master, FxTarget::Sampler])
                        {
                            ui.selectable_value(&mut fx.target, target, data(target_label(target)));
                        }
                    });
                if toggle(ui, fx.on, tr("ON")).clicked() {
                    fx.toggle_on();
                }
                if toggle(ui, fx.release, tr("RELEASE"))
                    .on_hover_text(tr("Cut the source, let the echo ring"))
                    .clicked()
                {
                    fx.toggle_release();
                }
                ui.label(keep!("?")).on_hover_text(
                    Text::join((0..16).map(|s| crate::lang::fill(tr("Pad FX {}: {}"), &[&(s + 1), &fx.pad_slot(s).label()])), "\n"),
                );
                separate = true;
            }
            if show(FxPart::ColorFx) {
                if separate {
                    ui.separator();
                }
                ui.label(RichText::new(tr("COLOR FX")).small().strong());
                let mut color = fx.color;
                egui::ComboBox::from_id_salt("color fx")
                    .worded(color.label())
                    .width(72.0)
                    .choices(ui, |ui| {
                        for kind in ColorFxKind::ALL {
                            ui.selectable_value(&mut color, kind, kind.label());
                        }
                    });
                if color != fx.color {
                    fx.set_color(color, engine);
                }
                if toggle(ui, fx.color_on, tr("ON"))
                    .on_hover_text(tr("Color FX on the channel knobs"))
                    .clicked()
                {
                    fx.toggle_color(engine);
                }
                separate = true;
            }
            if show(FxPart::MasterCue) {
                if separate && !show(FxPart::ColorFx) {
                    ui.separator();
                }
                if toggle(ui, fx.master_cue, tr("MASTER CUE"))
                    .on_hover_text(tr("Master in headphones"))
                    .clicked()
                {
                    fx.toggle_master_cue(engine);
                }
                separate = true;
            }
            if show(FxPart::Sampler) {
                if separate {
                    ui.separator();
                }
                ui.label(RichText::new(tr("SAMPLER")).small().strong());
                ui.spacing_mut().item_spacing.x = 3.0;
                if ui.small_button(keep!("◀")).on_hover_text(tr("Previous bank")).clicked() {
                    fx.change_bank(-1);
                }
                ui.label(RichText::new(fill(tr("BANK {}"), &[&(fx.bank + 1)])).small().monospace());
                if ui.small_button(keep!("▶")).on_hover_text(tr("Next bank")).clicked() {
                    fx.change_bank(1);
                }
                let first = fx.bank * crate::effects::BANK_SLOTS;
                for slot in first..first + crate::effects::BANK_SLOTS {
                    let name = fx.samples[slot].as_ref().map(|s| s.name.clone());
                    let label = (slot - first + 1).to_string();
                    let playing = engine.sampler_playing(slot);
                    let response =
                        crate::widgets::lit_button_sized(ui, data(&label), playing, crate::skin::accent(), 11.0, 6.0)
                            .on_hover_text(
                                name.map_or_else(|| tr("Empty: add files to the samples folder"), data),
                            );
                    if response.clicked() {
                        engine.send(Command::SamplerPlay { slot });
                    }
                    if response.secondary_clicked() {
                        engine.send(Command::SamplerStop { slot });
                    }
                }
                if ui
                    .small_button(keep!("…"))
                    .on_hover_text(tr("Open the samples folder"))
                    .clicked()
                {
                    let dir = crate::config::samples_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    open_folder(&dir);
                }
            }
        });
    }

    /// The library in a window of its own; closing it puts the library
    /// back under the decks.
    fn library_window(&mut self, ctx: &egui::Context) {
        let builder = egui::ViewportBuilder::default()
            .with_title(tr("RofLoxBox — Library"))
            .with_inner_size([1100.0, 650.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("library"), builder, |ctx, class| {
            if class == egui::ViewportClass::Embedded {
                // No separate windows here: back under the decks.
                self.config.library_detached = false;
                return;
            }
            egui::CentralPanel::default().show_in(ctx, |ui| self.library_halves(ui, ctx));
            if ctx.input(|i| i.viewport().close_requested()) {
                self.config.library_detached = false;
                self.config.save();
            }
        });
    }

    fn library_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let focus_stroke =
            |focused: bool| if focused { Stroke::new(1.0_f32, crate::skin::accent()) } else { Stroke::NONE };
        let mut collection_load = None;
        // Half a library leaves the tracks more of its width.
        let sidebar = if self.config.back_to_back { 190.0 } else { 240.0 };
        ui.horizontal_top(|ui| {
            // The sidebar sits in a horizontal row; give it its own top-down layout.
            ui.allocate_ui_with_layout(
                vec2(sidebar, ui.available_height()),
                Layout::top_down(Align::Min),
                |ui| {
                    egui::Frame::new()
                        .stroke(focus_stroke(self.focus == Focus::Playlists))
                        .show_in(ui, |ui| self.library_sidebar(ui));
                },
            );
            ui.separator();
            ui.vertical(|ui| match self.source {
                Source::Collection => {
                    let stroke = focus_stroke(self.focus == Focus::Tracks);
                    collection_load = self.collection_tracks(ui, stroke);
                }
                Source::Usb(_) => self.usb_list(ui, ctx),
                Source::Explorer => {
                    let stroke = focus_stroke(self.focus == Focus::Tracks);
                    self.explorer_list(ui, stroke, ctx);
                }
            });
        });
        if let Some((id, deck)) = collection_load {
            self.selected = Some(id);
            self.load_from_collection(id, deck, ctx);
        }
    }

    /// The selected export's tracks: search, load buttons and the list.
    fn usb_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(library) = self.usb() else {
            ui.centered_and_justified(|ui| {
                ui.label(tr("Plug in a USB stick with a rekordbox export, or open an export folder."));
            });
            return;
        };
        let root = library.root.clone();
        // The stick's playlists, for "Add to playlist", and the one shown.
        let stick_playlists: Vec<(u32, String)> = library
            .playlists
            .iter()
            .filter(|r| r.track_ids.is_some())
            .map(|r| (r.id, r.name.clone()))
            .collect();
        let shown_playlist = library
            .playlist
            .and_then(|i| library.playlists.get(i))
            .filter(|r| r.track_ids.is_some())
            .map(|r| r.id);
        let mut usb_edit = None;
        let mut load: Option<(u32, usize)> = None;
        let mut double_clicked = None;
        let shown = self.library_decks();
        let rows = self.usb_rows();
        let loaded: Vec<Option<u32>> = self
            .decks
            .iter()
            .map(|d| d.track.as_ref().filter(|t| t.usb_root.as_ref() == Some(&root)).map(|t| t.id))
            .collect();
        let free = self.free_deck(&loaded);
        let focus_stroke =
            |focused: bool| if focused { Stroke::new(1.0_f32, crate::skin::accent()) } else { Stroke::NONE };
        ui.horizontal(|ui| {
            ui.label(keep!("🔍"));
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .worded(tr("Search title, artist, album, genre"))
                    .desired_width(320.0),
            )
            .tour(Target::LibrarySearch);
            if let Some(id) = self.selected {
                ui.separator();
                for &deck in &shown {
                    if ui.button(fill(tr("Load to deck {}"), &[&(deck + 1)])).clicked() {
                        load = Some((id, deck));
                    }
                }
            }
        });
        let options = TableOptions {
            selected: self.selected,
            selected_position: self.selected_position,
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
        let mut context_load = None;
        let output = egui::Frame::new()
            .stroke(focus_stroke(self.focus == Focus::Tracks))
            .show_in(ui, |ui| {
                track_table(
                    ui,
                    &rows,
                    &mut self.config.columns,
                    &mut self.config.sort,
                    &options,
                    &mut |ui, row| {
                        use library_tree::UsbEdit;
                        for &deck in &shown {
                            if ui.button(fill(tr("Load to deck {}"), &[&(deck + 1)])).clicked() {
                                context_load = Some((row.id, deck));
                                ui.close();
                            }
                        }
                        ui.separator();
                        let ids = group(row);
                        let many = if ids.len() > 1 {
                            crate::lang::fill(tr(" ({} tracks)"), &[&ids.len()])
                        } else {
                            data(String::new())
                        };
                        ui.menu_button(fill(tr("Add to playlist{}"), &[&many]), |ui| {
                            for (id, name) in &stick_playlists {
                                if ui.button(data(name)).clicked() {
                                    usb_edit = Some(UsbEdit::AddTracks(*id, ids.clone()));
                                    ui.close();
                                }
                            }
                        });
                        if let Some(playlist) = shown_playlist
                            && ui.button(tr("Remove from this playlist")).clicked()
                        {
                            usb_edit = Some(UsbEdit::RemoveEntry(playlist, row.position));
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
        if let Some(id) = output.double_clicked {
            double_clicked = Some(id);
        }
        if context_load.is_some() {
            load = context_load;
        }
        if let Some(edit) = usb_edit {
            self.edit_usb(&root, edit);
        }
        if let (Some(id), Some(deck)) = (double_clicked, free) {
            load = Some((id, deck));
        }
        if let Some((id, deck)) = load {
            self.selected = Some(id);
            self.load_selected(deck, ctx);
        }
    }

    /// The USB export's tracks for the list: playlist, search and sort applied.
    fn usb_rows(&self) -> Vec<Row> {
        let Some(library) = self.usb() else { return Vec::new() };
        let mut rows: Vec<Row> = library
            .numbered_tracks(library.playlist, &self.search)
            .into_iter()
            .map(|(position, t)| Row {
                id: t.track.id,
                entry: None,
                missing: false,
                position,
                title: t.track.title.clone(),
                artist: t.artist.clone().unwrap_or_default(),
                album: t.album.clone().unwrap_or_default(),
                genre: t.genre.clone().unwrap_or_default(),
                label: t.label.clone().unwrap_or_default(),
                bpm: Some(t.track.bpm()).filter(|b| *b > 0.0),
                key: t.key.as_deref().map(|k| display_key(k, self.config.prefs.key_notation).into()),
                duration: f64::from(t.track.duration_secs),
                year: Some(t.track.year).filter(|y| *y > 0),
                rating: t.track.rating.min(5),
                plays: u32::from(t.track.play_count),
                added: t.track.date_added.clone(),
                bitrate: Some(t.track.bitrate).filter(|b| *b > 0),
                comment: t.track.comment.clone(),
                artwork: t.artwork_path.as_deref().map(|p| {
                    crate::artwork::Cover::File(library.root.join(p.trim_start_matches('/')))
                }),
                preview: Some(crate::preview::Source {
                    audio: library.resolve(&t.track.file_path),
                    analysis: (!t.track.analyze_path.is_empty())
                        .then(|| library.resolve(&t.track.analyze_path)),
                }),
                cues: None,
                track_number: Some(t.track.track_number).filter(|n| *n > 0),
                disc_number: Some(u32::from(t.track.disc_number)).filter(|n| *n > 0),
                composer: t.composer.clone().unwrap_or_default(),
                remixer: t.remixer.clone().unwrap_or_default(),
                original_artist: t.original_artist.clone().unwrap_or_default(),
                mix_name: t.track.mix_name.clone(),
                color: t.track.color_id.filter(|c| (1..=8).contains(c)),
                path: library.resolve(&t.track.file_path),
                size: u64::from(t.track.file_size),
                sample_rate: Some(t.track.sample_rate).filter(|r| *r > 0),
                bit_depth: Some(u32::from(t.track.sample_depth)).filter(|d| *d > 0),
                release_date: t.track.release_date.clone(),
                message: t.track.message.clone(),
                hot_cues: None,
                last_played: String::new(),
            })
            .collect();
        sort_rows(&mut rows, self.config.sort);
        rows
    }

    /// A deck to load into by double-click: an empty one, else one not playing.
    fn free_deck(&self, loaded: &[Option<u32>]) -> Option<usize> {
        let shown = self.library_decks();
        shown.iter().copied().find(|&d| loaded[d].is_none() && self.decks[d].track.is_none()).or_else(|| {
            shown.iter().copied().find(|&d| !self.engine.as_ref().is_some_and(|e| e.is_playing(d)))
        })
    }

    fn prefs_window(&mut self, ctx: &egui::Context) {
        /// The height of every Settings page.
        const PREFS_PAGE_HEIGHT: f32 = 500.0;
        const BUFFERS: [u32; 8] = [32, 64, 128, 256, 512, 1024, 2048, 4096];
        let device = self.config.audio_device.clone();
        if self.audio_caps.as_ref().is_none_or(|(d, ..)| *d != device) {
            let (rates, buffers) = Engine::device_capabilities(device.as_deref());
            self.audio_caps = Some((device.clone(), rates, buffers));
        }
        let Some((_, rates, buffer_range)) = self.audio_caps.clone() else { return };
        let info = self.engine.as_ref().map(|e| e.info().clone());
        let rate = info.as_ref().map_or(48_000, |i| i.sample_rate);
        let mut open = self.show_prefs;
        let mut restart = false;
        let mut prefs_changed = false;
        let decks = self.deck_count();
        egui::Window::new(tr("Settings")).open(&mut open).default_width(560.0).show_in(ctx, |ui| {
                // Wrapped: every page's tab stays in sight in a narrow window.
                ui.horizontal_wrapped(|ui| {
                    for tab in PrefsTab::ALL {
                        ui.selectable_value(
                            &mut self.prefs_tab,
                            tab,
                            RichText::new(tab.label()).strong(),
                        )
                        .tour(Target::prefs_tab(tab));
                    }
                });
                ui.separator();
                // Every page gets the same height, so the window doesn't
                // jump when switching tabs; longer pages scroll.
                egui::ScrollArea::vertical()
                    .id_salt(("prefs page", self.prefs_tab))
                    .max_height(PREFS_PAGE_HEIGHT)
                    .min_scrolled_height(PREFS_PAGE_HEIGHT)
                    .auto_shrink([true, false])
                    .show_in(ui, |ui| {
                match self.prefs_tab {
                    PrefsTab::General => {
                        prefs_changed |= crate::prefs_view::general_prefs(ui, &mut self.config.prefs);
                        ui.separator();
                        self.setup_again_button(ui);
                        return;
                    }
                    PrefsTab::Deck => {
                        prefs_changed |= deck_prefs(ui, &mut self.config.prefs, decks);
                        return;
                    }
                    PrefsTab::Mixer => {
                        prefs_changed |= mixer_prefs(ui, &mut self.config.prefs);
                        return;
                    }
                    PrefsTab::Keyboard => {
                        prefs_changed |= self.keyboard.prefs_ui(ui, &mut self.config);
                        return;
                    }
                    PrefsTab::Stems => {
                        prefs_changed |= self.stems_prefs(ui);
                        return;
                    }
                    PrefsTab::Library => {
                        prefs_changed |= self.library_prefs(ui);
                        return;
                    }
                    PrefsTab::Analysis => {
                        prefs_changed |= analysis_prefs(ui, &mut self.config.prefs);
                        ui.separator();
                        if ui
                            .button(tr("Cue templates…"))
                            .on_hover_text(tr("Set a track's hot and memory cues by its sections and beat grid."))
                            .clicked()
                        {
                            self.open_cue_templates();
                        }
                        return;
                    }
                    PrefsTab::Edit => {
                        prefs_changed |= edit_prefs(ui, &mut self.config.prefs);
                        return;
                    }
                    PrefsTab::Waveforms => {
                        prefs_changed |= crate::prefs_view::waveform_prefs(
                            ui,
                            &mut self.config.prefs,
                            &mut self.config.waveform_drawing,
                        );
                        return;
                    }
                    PrefsTab::View => {
                        let mut restart = false;
                        prefs_changed |= view_prefs(ui, &mut self.config, &mut restart);
                        if restart {
                            // Saved first: the new start reads the choice.
                            self.config.save();
                            self.restart(ctx);
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new(tr("Updates")).strong());
                        ui.horizontal(|ui| {
                            prefs_changed |= ui
                                .checkbox(&mut self.config.prefs.check_updates, tr("Check for updates at start"))
                                .changed();
                            let checking = self.update.checking();
                            if ui.add_enabled(!checking, egui::Button::new(tr("Check now"))).clicked() {
                                self.update.start();
                            }
                            use crate::update::Outcome;
                            let text = match &self.update.outcome {
                                _ if checking => tr("Checking…"),
                                Some(Outcome::Newer(r)) => crate::lang::fill(tr("{} is out (this is {})"), &[&data(&r.version), &keep!("{}", crate::VERSION)]),
                                Some(Outcome::UpToDate(_)) => crate::lang::fill(tr("Up to date ({})"), &[&keep!("{}", crate::VERSION)]),
                                Some(Outcome::Failed(err)) => crate::lang::fill(tr("Couldn't check: {}"), &[&err]),
                                None => crate::lang::fill(tr("This is {}"), &[&keep!("{}", crate::VERSION)]),
                            };
                            ui.label(RichText::new(text).small().weak());
                        });
                        // The Layout menu too, so both are the same.
                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(RichText::new(tr("Layout")).strong());
                        ui.label(RichText::new(tr("As in the Layout menu.")).small().weak());
                        let four = self.config.four_decks;
                        sticky_menu(ui, tr("Layout presets"), |ui| self.layout_presets_menu(ui, four));
                        self.view_menu(ui);
                        return;
                    }
                    PrefsTab::Audio => {}
                }
                egui::Grid::new("audio settings").num_columns(2).spacing([12.0, 8.0]).show_in(ui, |ui| {
                ui.label(tr("Output"));
                let current = info.as_ref().map_or(tr("No audio"), |i| data(i.device.clone()));
                egui::ComboBox::from_id_salt("audio device").worded(current).width(240.0).choices(ui, |ui| {
                    for name in Engine::output_devices() {
                        if ui.selectable_label(device.as_deref() == Some(&name), data(&name)).clicked() {
                            self.config.audio_device = Some(name);
                            restart = true;
                        }
                    }
                });
                ui.end_row();

                ui.label(tr("Also play on")).on_hover_text(
                    tr("The master on a second output as well, like the computer's speakers while the \
                     controller is the output (a few hundredths of a second behind it)"),
                );
                let main = info.as_ref().map(|i| i.device.clone());
                let shown = self.config.mirror_device.clone().unwrap_or_else(|| tr("Off").into());
                let mut mirror = None;
                egui::ComboBox::from_id_salt("mirror device").worded(data(shown)).width(240.0).choices(ui, |ui| {
                    if ui.selectable_label(self.config.mirror_device.is_none(), tr("Off")).clicked() {
                        mirror = Some(None);
                    }
                    for name in Engine::output_devices().into_iter().filter(|n| Some(n) != main.as_ref()) {
                        let on = self.config.mirror_device.as_deref() == Some(&name);
                        if ui.selectable_label(on, data(&name)).clicked() {
                            mirror = Some(Some(name));
                        }
                    }
                });
                if let Some(device) = mirror {
                    self.config.mirror_device = device;
                    self.config.save();
                    self.start_mirror();
                }
                ui.end_row();

                ui.label(tr("Sample rate"));
                let label = |r: Option<u32>| r.map_or(tr("Device default"), |r| keep!("{:.1} kHz", f64::from(r) / 1000.0));
                egui::ComboBox::from_id_salt("sample rate").worded(label(self.config.sample_rate)).choices(ui, |ui| {
                    for option in std::iter::once(None).chain(rates.iter().copied().map(Some)) {
                        if ui.selectable_label(self.config.sample_rate == option, label(option)).clicked() {
                            self.config.sample_rate = option;
                            restart = true;
                        }
                    }
                });
                ui.end_row();

                ui.label(tr("Buffer size"));
                let label = |frames: Option<u32>| {
                    frames.map_or(tr("Device default"), |f| {
                        crate::lang::fill(tr("{} samples ({} ms)"), &[&f, &keep!("{:.1}", f64::from(f) * 1000.0 / f64::from(rate))])
                    })
                };
                egui::ComboBox::from_id_salt("buffer").worded(label(self.config.buffer_frames)).width(180.0).choices(ui, |ui| {
                    let fits = |f: &u32| buffer_range.is_none_or(|(min, max)| (min..=max).contains(f));
                    for option in std::iter::once(None).chain(BUFFERS.into_iter().filter(fits).map(Some)) {
                        if ui.selectable_label(self.config.buffer_frames == option, label(option)).clicked() {
                            self.config.buffer_frames = option;
                            restart = true;
                        }
                    }
                });
                ui.end_row();

                ui.label(tr("Quality"));
                ui.horizontal(|ui| {
                    let mut quality = self.config.audio_quality;
                    ui.selectable_value(&mut quality, AudioQuality::Standard, tr("Standard"))
                        .on_hover_text(tr("Least CPU"));
                    ui.selectable_value(&mut quality, AudioQuality::High, tr("High"))
                        .on_hover_text(tr("Cleaner highs"));
                    if quality != self.config.audio_quality {
                        self.config.audio_quality = quality;
                        self.config.save();
                        if let Some(engine) = self.engine.as_mut() {
                            engine.send(Command::SetQuality(quality.engine()));
                        }
                    }
                });
                ui.end_row();
            });
                self.recording_prefs(ui);
                ui.separator();
                if let Some(info) = &info {
                    let buffer =
                        info.latency_ms().map_or(tr("device default buffer"), |ms| {
                            crate::lang::fill(tr("{} samples = {} ms"), &[&info.buffer_frames.unwrap_or_default(), &keep!("{:.1}", ms)])
                        });
                    ui.label(fill(tr("Running: {} Hz · {} channels · {}"), &[&info.sample_rate, &info.channels, &buffer]));
                }
                ui.label(
                RichText::new(tr("Smaller is snappier; raise it if you hear crackles."))
                    .small()
                    .weak(),
            );
                    });
            },
        );
        // The setup page takes its place.
        self.show_prefs = open && !self.setup_open();
        if prefs_changed {
            crate::lang::set(&self.config.prefs.language);
            crate::widgets::apply_theme(ctx, &self.config.prefs);
            self.config.save();
            self.apply_preferences();
        }
        if restart {
            self.start_engine(self.config.audio_device.clone());
        }
    }

    /// The dead zone of each mapped fader and knob, the faders first.
    fn dead_zones(&mut self, ui: &mut egui::Ui) {
        use rofloxbox_control::{DeckAction as D, GlobalAction as G};
        let mapping = self.controllers[self.edited].mapping();
        let mut controls: Vec<(Action, u8)> = Action::all()
            .into_iter()
            .filter(|a| a.kind() == ActionKind::Absolute && mapping.binding_for(*a).is_some())
            .map(|a| (a, mapping.dead_zone(a)))
            .collect();
        controls.sort_by_key(|(action, _)| match action {
            Action::Deck(_, D::Volume) => 0,
            Action::Global(G::Crossfader) => 1,
            Action::Deck(_, D::TempoFader) => 2,
            _ => 3,
        });
        if controls.is_empty() {
            return;
        }
        ui.separator();
        let mut changed = None;
        ui.collapsing(tr("Fader dead zones"), |ui| {
            ui.label(RichText::new(tr("For a worn fader: this much at each end counts as all the way, and sudden jumps from there are ignored. Try 5 %; 0 is off.")).small().weak());
            ScrollArea::vertical().id_salt("dead zones").max_height(200.0).show_in(ui, |ui| {
                egui::Grid::new("dead zones").striped(true).num_columns(2).show_in(ui, |ui| {
                    for (action, mut percent) in controls {
                        ui.label(data(action.to_string()));
                        let slider =
                            egui::Slider::new(&mut percent, 0..=rofloxbox_control::MAX_DEAD_ZONE)
                                .unit(keep!(" %"));
                        if ui.add(slider).changed() {
                            changed = Some((action, percent));
                        }
                        ui.end_row();
                    }
                });
            });
        });
        if let Some((action, percent)) = changed {
            self.controllers[self.edited].set_dead_zone(action, percent);
        }
    }

    /// What each step of the controller's PAD MODE button chooses, a row
    /// for each of its lights.
    fn pad_steps(&mut self, ui: &mut egui::Ui) {
        use rofloxbox_control::numark::{PAD_STEPS, pad_step};
        ui.separator();
        ui.label(RichText::new(tr("PAD MODE button")).strong());
        ui.label(RichText::new(tr("What the pads do at each light. A mode already used changes places.")).small().weak());
        let mut chosen = None;
        egui::Grid::new("pad steps").num_columns(3).show_in(ui, |ui| {
            ui.label(keep!(""));
            ui.label(tr("Deck 1"));
            ui.label(tr("Deck 2"));
            ui.end_row();
            for (step, light) in PAD_STEPS.into_iter().enumerate() {
                ui.label(keep!("{light}"));
                for deck in 0..2 {
                    let now = pad_step(self.controllers[self.edited].mapping(), deck, step);
                    egui::ComboBox::from_id_salt(("pad step", deck, step))
                        .worded(now.map_or(keep!("—"), PadMode::label))
                        .choices(ui, |ui| {
                            for mode in PadMode::ALL {
                                if ui.selectable_label(now == Some(mode), mode.label()).clicked() {
                                    chosen = Some((deck, step, mode));
                                }
                            }
                        });
                }
                ui.end_row();
            }
        });
        if let Some((deck, step, mode)) = chosen {
            self.controllers[self.edited].set_pad_step(deck, step, mode);
        }
    }

    fn controller_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_controller;
        egui::Window::new(tr("Controller")).open(&mut open).default_width(560.0).show_in(ctx, |ui| {
            // All of it scrolls where the screen is too low for it.
            let tallest = (ctx.content_rect().height() - 90.0).max(200.0);
            let all = ScrollArea::vertical().id_salt("controller window").auto_shrink([false, true]);
            all.max_height(tallest).min_scrolled_height(tallest).show_in(ui, |ui| {
                self.controller_ports(ui, ctx);
                if let Some(err) = &self.controllers[self.edited].error {
                    ui.colored_label(WARN, err);
                }
                if self.controllers[self.edited].port().is_none() {
                    ui.label(tr("Connect the controller by USB, then pick its MIDI port above."));
                    return;
                }

                ui.separator();
                ui.label(RichText::new(tr("Automatic mapping")).strong());
                let extra = vec![crate::config::extra_mapping_dir()];
                // Built-in mappings first, then rekordbox's.
                let built_in = rofloxbox_control::built_in::models();
                let files = rekordbox::mapping_files_with(&extra);
                let names: Vec<Text> = built_in
                    .iter()
                    .map(|model| fill(tr("{} (built-in)"), &[&data(model.to_string())]))
                    .chain(files.iter().map(|(name, _)| data(name)))
                    .collect();
                let suggested = self.controllers[self.edited].port().and_then(|port| {
                    rekordbox::find_for_port_with(port, &extra)
                        .and_then(|(name, _)| files.iter().position(|(n, _)| *n == name))
                        .map(|i| built_in.len() + i)
                        .or_else(|| {
                            let mapping = rofloxbox_control::built_in::mapping_for(port)?;
                            built_in.iter().position(|model| {
                                rofloxbox_control::built_in::mapping_for(model)
                                    .is_some_and(|m| m.bindings == mapping.bindings)
                            })
                        })
                });
                let choice = self.import_choice.or(suggested).filter(|&i| i < names.len());
                ui.horizontal(|ui| {
                    let text = choice.map_or(tr("Choose controller…"), |i| names[i].clone());
                    egui::ComboBox::from_id_salt("import").worded(text).width(220.0).choices(ui, |ui| {
                        for (i, name) in names.iter().enumerate() {
                            if ui.selectable_label(choice == Some(i), name).clicked() {
                                self.import_choice = Some(i);
                            }
                        }
                    });
                    let Some(i) = choice else { return };
                    let use_it = ui
                        .button(tr("Use this mapping"))
                        .on_hover_text(tr("Replaces the current mapping"))
                        .clicked();
                    let add_missing =
                        ui.button(tr("Add missing only")).on_hover_text(tr("Add only what's missing")).clicked();
                    match built_in.get(i) {
                        Some(model) if use_it => self.controllers[self.edited].use_built_in(model),
                        Some(model) if add_missing => self.controllers[self.edited].add_missing_built_in(model),
                        Some(_) => {}
                        None => {
                            let path = &files[i - built_in.len()].1;
                            if use_it {
                                self.controllers[self.edited].import_from(path);
                            } else if add_missing {
                                self.controllers[self.edited].import_missing_from(path);
                            }
                        }
                    }
                });
                let hint = if files.is_empty() {
                    tr("Not in the list? Map its controls with Learn below.")
                } else {
                    tr("Built-in mappings, and those of your installed rekordbox.")
                };
                ui.label(RichText::new(hint).small().weak());
                ui.horizontal(|ui| {
                if ui
                    .button(tr("Import mapping file…"))
                    .on_hover_text(tr("Replaces the current mapping with an exported one (.toml) or a rekordbox .midi.csv"))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new().add_filter(tr("MIDI mapping"), &["toml", "csv"]).pick_file()
                {
                    self.controllers[self.edited].import_from(&path);
                }
                let any = !self.controllers[self.edited].mapping().bindings.is_empty();
                if ui
                    .add_enabled(any, egui::Button::new(tr("Export mapping…")))
                    .on_hover_text(tr("Saves your mapping to a file, with its Shift buttons, lights and dead zones: to keep it safe or use it on another computer"))
                    .clicked()
                {
                    // The port's name, without what a file name can't have.
                    let port = self.controllers[self.edited].port().unwrap_or_default();
                    let name = port.replace(|c: char| !(c.is_alphanumeric() || " -_".contains(c)), "_");
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(tr("Export MIDI mapping"))
                        .set_file_name(format!("{} mapping.toml", name.trim()))
                        .add_filter(tr("MIDI mapping"), &["toml"])
                        .save_file()
                    {
                        self.controllers[self.edited].export_to(&path);
                    }
                }
                if ui
                    .button(tr("Open mappings folder"))
                    .on_hover_text(tr("Drop .midi.csv files here to use them"))
                    .clicked()
                {
                    let dir = crate::config::extra_mapping_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    open_folder(&dir);
                }
            });
                if let Some(notice) = &self.controllers[self.edited].notice {
                    ui.label(RichText::new(notice).small());
                }

                if self.controllers[self.edited].port().is_some_and(rofloxbox_control::numark::has_pad_steps) {
                    self.pad_steps(ui);
                }
                self.dead_zones(ui);

                ui.separator();
                ui.horizontal(|ui| {
                let count = self.controllers[self.edited].mapping().shift_controls.len();
                ui.label(fill(tr("Shift buttons: {}"), &[&(if count == 0 { tr("none") } else { data(count.to_string()) })]))
                    .on_hover_text(tr("Shift functions apply while Shift is held"));
                if count > 0 {
                    let held = self.controllers[self.edited].shift_held();
                    ui.colored_label(if held { CUE_COLOR } else { ui.visuals().weak_text_color() }, if held { tr("Shift is on") } else { tr("Shift is off") });
                }
                if ui.small_button(tr("Learn Shift button")).clicked() {
                    self.controllers[self.edited].learn_shift();
                }
                if count > 0 && ui.small_button(tr("Clear")).clicked() {
                    self.controllers[self.edited].clear_shift_controls();
                }
            });
                match self.controllers[self.edited].learning() {
                    Some(action) => {
                        ui.horizontal(|ui| {
                        ui.colored_label(
                            CUE_COLOR,
                            fill(tr("Learning {}: move the control (hold Shift for a Shift combo)…"), &[&data(action.to_string())]),
                        );
                        if ui.button(tr("Cancel")).clicked() {
                            self.controllers[self.edited].cancel_learn();
                        }
                    });
                    }
                    None if self.controllers[self.edited].learning_shift() => {
                        ui.horizontal(|ui| {
                            ui.colored_label(CUE_COLOR, tr("Press the button to use as Shift…"));
                            if ui.button(tr("Cancel")).clicked() {
                                self.controllers[self.edited].cancel_learn();
                            }
                        });
                    }
                    None => {
                        ui.label(tr("Press Learn, then move a control. Hold Shift for a Shift combo."));
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(keep!("🔍"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.action_filter)
                            .worded(tr("Filter functions, e.g. deck1 or loop"))
                            .desired_width(260.0),
                    );
                    ui.label(fill(tr("{} controls, {} lights mapped"), &[&self.controllers[self.edited].mapping().bindings.len(), &self.controllers[self.edited].mapping().outputs.len()]));
                });
                let filter = self.action_filter.to_lowercase();
                ScrollArea::vertical().max_height(360.0).show_in(ui, |ui| {
                    egui::Grid::new("bindings").striped(true).num_columns(5).show_in(ui, |ui| {
                        for action in
                            Action::all().into_iter().filter(|a| a.to_string().contains(&filter))
                        {
                            ui.label(data(action.to_string()));
                            let bindings: Vec<_> = self.controllers[self.edited]
                                .mapping()
                                .bindings
                                .iter()
                                .filter(|b| b.action == action)
                                .cloned()
                                .collect();
                            if bindings.is_empty() {
                                ui.weak(keep!("—"));
                            } else {
                                let text: Vec<String> = bindings
                                    .iter()
                                    .map(|b| {
                                        let shift = if b.shift { "Shift + " } else { "" };
                                        format!(
                                            "{shift}{:?} ch{} #{:02X}",
                                            b.message, b.channel, b.number
                                        )
                                    })
                                    .collect();
                                ui.monospace(data(text.join(", ")));
                            }
                            ui.horizontal(|ui| {
                                if ui.small_button(tr("Learn")).clicked() {
                                    self.controllers[self.edited].learn(action);
                                }
                                if !bindings.is_empty()
                                    && ui
                                        .small_button(keep!("×"))
                                        .on_hover_text(tr("Remove the binding"))
                                        .clicked()
                                {
                                    self.controllers[self.edited].unbind(action);
                                }
                            });
                            if let (Some(b), ActionKind::Absolute) =
                                (bindings.first(), action.kind())
                            {
                                let mut invert = b.invert;
                                if ui.checkbox(&mut invert, tr("invert")).changed() {
                                    self.controllers[self.edited].set_inverted(action, invert);
                                }
                            } else {
                                ui.label(keep!(""));
                            }
                            if let Some(b) = bindings.first() {
                                let mut shift = b.shift;
                                if ui
                                    .checkbox(&mut shift, tr("Shift"))
                                    .on_hover_text(tr("While Shift is held"))
                                    .changed()
                                {
                                    self.controllers[self.edited].set_shifted(action, shift);
                                }
                            } else {
                                ui.label(keep!(""));
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.collapsing(tr("MIDI monitor"), |ui| {
                    let controller = &mut self.controllers[self.edited];
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut controller.log_paused, tr("Pause"));
                        if ui.button(tr("Clear")).clicked() {
                            controller.log.clear();
                        }
                        let copy = ui.button(tr("Copy all")).on_hover_text(tr("Oldest first, to paste elsewhere"));
                        if copy.clicked() {
                            let port = controller.port().map_or_else(|| tr("not connected"), |port| data(port.to_owned()));
                            let lines = controller.log.iter().rev().map(|line| line.text());
                            let all: Vec<Text> =
                                std::iter::once(fill(tr("MIDI from {}"), &[&port])).chain(lines).collect();
                            ui.ctx().copy_text(Text::join(all, "\n").into());
                        }
                        ui.label(RichText::new(fill(tr("{} messages, newest first"), &[&controller.log.len()])).small().weak());
                    });
                    let height = ui.text_style_height(&egui::TextStyle::Monospace);
                    ScrollArea::both().id_salt("midi monitor").max_height(220.0).rows_in(
                        ui,
                        height,
                        controller.log.len(),
                        |ui, rows| {
                            for line in controller.log.range(rows) {
                                ui.add(egui::Label::new(RichText::new(line.text()).monospace()).extend());
                            }
                        },
                    );
                });
            });
            },
        );
        self.show_controller = open;
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(shot) = self.screenshot.as_mut() else { return };
        let ready = !self.decks.iter().any(|d| d.is_settling());
        if ready && !shot.requested && Instant::now() >= shot.not_before {
            shot.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            if let Err(err) = save_png(&shot.path, &image) {
                eprintln!("screenshot: {err:#}");
            }
            self.finish_recording();
            std::process::exit(0);
        }
        ctx.request_repaint();
    }
}

/// Auto master's choice: the deck to pass MASTER to, if any. `gains` holds
/// each deck's gain in the mix while it plays (`None`: paused or empty);
/// `heard`: the master has been heard since it became master.
fn next_master(gains: &[Option<f32>], current: usize, heard: bool) -> Option<usize> {
    let left = gains.get(current).copied().flatten().is_none_or(|g| g <= OUT_OF_MIX);
    if !heard || !left {
        return None;
    }
    loudest_in_mix(gains, current)
}

/// The loudest deck clearly in the mix, other than `except` (the lower
/// number on a tie).
fn loudest_in_mix(gains: &[Option<f32>], except: usize) -> Option<usize> {
    gains
        .iter()
        .enumerate()
        .filter_map(|(d, g)| g.filter(|&g| d != except && g > IN_MIX).map(|g| (d, g)))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(d, _)| d)
}

/// A beat count as shown on jump buttons: 1/4, 1/2, 1, 2, ….
fn beats_label(beats: f64) -> Text {
    if beats >= 1.0 { keep!("{beats}") } else { keep!("1/{}", (1.0 / beats).round()) }
}

/// Hot cues of a track as waveform markers.
fn hot_cue_marks(track: &crate::deck::LoadedTrack) -> Vec<HotCueMark> {
    track
        .hot_cues
        .iter()
        .enumerate()
        .filter_map(|(i, cue)| cue.map(|c| (c.seconds, c.color, char::from(b'A' + i as u8))))
        .collect()
}

fn save_png(path: &std::path::Path, image: &egui::ColorImage) -> anyhow::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, image.size[0] as u32, image.size[1] as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let pixels: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(())
}

/// An output device with its sample rates and buffer size range.
type AudioCaps = (Option<String>, Vec<u32>, Option<(u32, u32)>);

/// What the ◀ ▶ buttons above the pads currently set.
fn pad_parameter_caption(deck: &Deck, fx: &Effects, shift: bool) -> Text {
    let beats = crate::effects::beat_label;
    match deck.pad_mode {
        PadMode::HotCue => keep!("MEMORY"),
        PadMode::Keyboard => keep!("{:+}…{:+}", deck.keyboard_base, deck.keyboard_base + 7),
        PadMode::KeyShift => keep!("{:+}…{:+}", deck.key_shift_base, deck.key_shift_base + 7),
        PadMode::PadFx => if deck.pad_fx_page == 0 { keep!("A–H") } else { keep!("I–P") },
        PadMode::BeatJump => crate::lang::fill(tr("{}…{} beats{}"), &[&beats(deck.jump_range), &(beats(8.0 * deck.jump_range)), &(if shift { keep!(" ×16") } else { keep!("") })]),
        PadMode::BeatLoop => {
            keep!("{}…{}", beats(deck.pad_loop_beats(0)), beats(deck.pad_loop_beats(7)))
        }
        PadMode::Sampler => keep!("BANK {}", fx.bank + 1),
        PadMode::Stems => keep!("—"),
    }
}

fn pad_mode_short(mode: PadMode) -> Text {
    match mode {
        PadMode::HotCue => keep!("CUE"),
        PadMode::Keyboard => keep!("KBD"),
        PadMode::Stems => keep!("STM"),
        PadMode::PadFx => keep!("FX"),
        PadMode::BeatJump => keep!("JUMP"),
        PadMode::BeatLoop => keep!("LOOP"),
        PadMode::Sampler => keep!("SMP"),
        PadMode::KeyShift => keep!("KEY"),
    }
}

/// How an on-screen pad looks in the deck's current pad mode.
struct PadFace {
    label: Text,
    fill: Color32,
    hover: Text,
}

fn pad_face(
    deck: &Deck,
    pad: usize,
    shift: bool,
    fx: &Effects,
    engine: &Engine,
    index: usize,
) -> PadFace {
    let idle = crate::skin::gray(40);
    let lit = |c: Color32| c.gamma_multiply(0.75);
    let face = |label: Text, fill: Color32, hover: Text| PadFace {
        label,
        fill,
        hover,
    };
    let track = deck.track.as_ref();
    match deck.pad_mode {
        PadMode::HotCue => {
            let hot = track.and_then(|t| t.hot_cues[pad]);
            let fill = hot.map_or(idle, |c| lit(c.color));
            face(
                data(char::from(b'A' + pad as u8)),
                fill,
                tr("Hot cue: set or jump; Shift / right-click deletes, Cmd/Ctrl-click sets the color"),
            )
        }
        PadMode::Keyboard if shift && pad >= 6 => face(
            if pad == 6 { keep!("◀ PAGE") } else { keep!("PAGE ▶") },
            idle,
            tr("Pitches of the pads down / up a page"),
        ),
        PadMode::Keyboard => match deck.keyboard_cue {
            None => {
                let hot = track.and_then(|t| t.hot_cues[pad]);
                face(
                    data(char::from(b'A' + pad as u8)),
                    hot.map_or(idle, |c| lit(c.color)),
                    tr("Pick the hot cue to play (an empty pad sets one here)"),
                )
            }
            Some(cue) => {
                let semis = deck.keyboard_base + pad as i32;
                let color = track.and_then(|t| t.hot_cues[cue]).map_or(crate::skin::accent(), |c| c.color);
                let fill =
                    if deck.key_shift == semis { color } else { lit(color).gamma_multiply(0.5) };
                face(
                    keep!("{semis:+}"),
                    fill,
                    tr("Play the hot cue at this pitch; Shift + 7 / 8 changes page"),
                )
            }
        },
        // The deck view draws its own STEMS pads; this is for anything else.
        PadMode::Stems => face(
            rofloxbox_control::stem_part(pad),
            idle,
            tr("Turn a stem part off or on"),
        ),
        PadMode::PadFx => {
            let slot = (pad + if shift { 8 } else { 0 } + 8 * usize::from(deck.pad_fx_page)) % 16;
            let held = fx.pad == Some((index, slot as u8));
            face(
                fx.pad_slot(slot).short(),
                if held { crate::skin::accent() } else { Color32::from_rgb(70, 45, 95) },
                crate::lang::fill(tr("Hold for {}; Shift for the second set"), &[&fx.pad_slot(slot).label()]),
            )
        }
        PadMode::BeatJump if shift && pad >= 6 => face(
            if pad == 6 { keep!("− BEATS") } else { keep!("+ BEATS") },
            idle,
            tr("Fewer / more beats on the jump pads"),
        ),
        PadMode::BeatJump => {
            let beats = BEAT_JUMPS[pad].abs() * deck.jump_range;
            let label = crate::effects::beat_label(beats);
            let label =
                if BEAT_JUMPS[pad] < 0.0 { keep!("◀ {label}") } else { keep!("{label} ▶") };
            face(
                label,
                Color32::from_rgb(40, 70, 100),
                tr("Jump by this many beats; Shift + 7 / 8 changes the amounts"),
            )
        }
        PadMode::BeatLoop => {
            let beats = deck.pad_loop_beats(pad);
            let active = deck.active_loop_beats().is_some_and(|b| (b - beats).abs() < 1e-6);
            face(
                crate::effects::beat_label(beats),
                if active { CUE_COLOR } else { Color32::from_rgb(90, 70, 30) },
                tr("Loop this many beats; press again to exit"),
            )
        }
        PadMode::Sampler => {
            let slot = fx.sampler_slot(index, pad as u8);
            let sample = fx.samples[slot].as_ref();
            let fill = if engine.sampler_playing(slot) {
                crate::skin::accent()
            } else if sample.is_some() {
                Color32::from_rgb(40, 90, 70)
            } else {
                idle
            };
            let hover = sample
                .map_or(tr("Empty: Shift / right-click loads the selected track"), |s| {
                    crate::lang::fill(tr("{}; Shift / right-click stops"), &[&data(&s.name)])
                });
            face(data((slot + 1).to_string()), fill, hover.clone())
        }
        PadMode::KeyShift if shift && pad >= 6 => face(
            if pad == 6 { keep!("◀ PAGE") } else { keep!("PAGE ▶") },
            idle,
            tr("Pitches of the pads down / up a page"),
        ),
        PadMode::KeyShift => {
            let semis = deck.key_shift_base + pad as i32;
            let fill = if deck.key_shift == semis { crate::skin::accent() } else { Color32::from_rgb(60, 50, 90) };
            face(
                keep!("{semis:+}"),
                fill,
                tr("Shift the key to this many semitones; Shift + 7 / 8 changes page"),
            )
        }
    }
}

/// A button lit while `on`.
/// A submenu that stays open while its contents are clicked (checkboxes,
/// text fields); clicking outside it closes it.
/// The decks EXPORT shows: the active ones, or only the one on side `one`,
/// and any other that is `playing`, so nothing is heard that isn't seen.
fn export_decks(active: [usize; 2], one: Option<usize>, playing: impl Fn(usize) -> bool) -> Vec<usize> {
    let chosen = |d: usize| match one {
        Some(side) => active[side] == d,
        None => active.contains(&d),
    };
    (0..DECKS).filter(|&d| chosen(d) || playing(d)).collect()
}

/// The button and menu of what a view preset brings along, or is brought
/// by: shortcuts, a skin and (one's own presets) a controller. Returns
/// whether that changed.
fn links_menu(
    ui: &mut Ui,
    config: &Config,
    links: &mut crate::presets::ViewLinks,
    mut controller: Option<&mut Option<crate::layout::ControllerLink>>,
    ports: &[String],
) -> bool {
    use crate::layout::ControllerLink;
    use crate::presets::SkinRef;
    let before = (links.clone(), controller.as_deref().cloned());
    let keys = links.keys.as_ref().map(|k| keep!("⌨ {}", k.label()));
    let skin = links.skin.as_ref().and_then(SkinRef::skin).map(|s| keep!("🎨 {}", s.name()));
    let port = controller.as_deref().and_then(Option::as_ref).map(|link| match link {
        ControllerLink::Any => tr("🎛 any"),
        ControllerLink::Port(port) => keep!("🎛 {port}"),
    });
    let linked: Vec<Text> = [keys, skin, port].into_iter().flatten().collect();
    let button = if linked.is_empty() {
        RichText::new(tr("Link…")).small().weak()
    } else {
        RichText::new(Text::join(linked, "  ")).small()
    };
    ui.menu_button(button, |ui| {
        ui.label(RichText::new(tr("This layout brings along")).small().weak());
        ui.menu_button(tr("⌨ Shortcuts"), |ui| {
            ui.radio_value(&mut links.keys, None, tr("Stay as they are"));
            for keys in config.prefs.all_keys() {
                let name = keys.label();
                ui.radio_value(&mut links.keys, Some(keys), name);
            }
        });
        ui.menu_button(tr("🎨 Skin"), |ui| {
            ui.radio_value(&mut links.skin, None, tr("Stays as it is"));
            for skin in crate::skin::Skin::ALL.into_iter().chain(crate::own_skins::list()) {
                ui.radio_value(&mut links.skin, SkinRef::of(skin), skin.name());
            }
        });
        if let Some(link) = controller.as_deref_mut() {
            ui.separator();
            ui.label(RichText::new(tr("Switch to this layout when…")).small().weak());
            ui.menu_button(tr("🎛 Controller"), |ui| {
                ui.radio_value(link, None, tr("No controller link"));
                ui.radio_value(link, Some(ControllerLink::Any), tr("Any controller connects"));
                for port in ports {
                    let name = fill(tr("{} connects"), &[&data(port)]);
                    ui.radio_value(link, Some(ControllerLink::Port(port.clone())), name);
                }
            });
        }
    })
    .response
    .on_hover_text(tr("Shortcuts and a skin that come with this layout, and go again with the next one"));
    before != (links.clone(), controller.as_deref().cloned())
}

/// A menu to link `link` (shortcuts or a skin) to view presets; returns
/// whether that changed.
pub(crate) fn linked_views(ui: &mut Ui, config: &mut Config, link: &crate::presets::Link) -> bool {
    let views = config.view_presets();
    let linked: Vec<Text> = views.iter().filter(|(_, _, l)| l.has(link)).map(|(_, name, _)| name.clone()).collect();
    let label = match linked.len() {
        0 => tr("Link to layouts…"),
        1..=2 => fill(tr("Comes with {}"), &[&Text::join(linked, ", ")]),
        count => fill(tr("Comes with {} layouts"), &[&count]),
    };
    let mut changed = None;
    sticky_menu(ui, label, |ui| {
        ui.label(RichText::new(tr("Switch to it with these layouts")).small().weak());
        for (view, name, mut links) in views {
            let mut on = links.has(link);
            if ui.checkbox(&mut on, name).changed() {
                links.set(link, on);
                changed = Some((view, links));
            }
        }
    });
    let Some((view, links)) = changed else { return false };
    config.set_links(view, links);
    true
}

/// Writes the view presets where the user picks; says how it went.
fn export_views(config: &Config) -> Text {
    let Some(path) = rfd::FileDialog::new()
        .set_title(tr("Export layout presets"))
        .set_file_name("RofLoxBox layout presets.json")
        .add_filter(tr("RofLoxBox presets"), &["json"])
        .save_file()
    else {
        return tr("Not exported");
    };
    match config.export_views(&path) {
        Ok(()) => fill(
            tr("Exported presets: {} (to {})"),
            &[&config.layout_presets.len(), &data(path.file_name().unwrap_or_default().to_string_lossy())],
        ),
        Err(err) => fill(tr("Not exported: {}"), &[&crate::lang::why(&err)]),
    }
}

fn sticky_menu<R>(ui: &mut Ui, label: Text, content: impl FnOnce(&mut Ui) -> R) {
    use egui::containers::menu::{MenuConfig, SubMenuButton};
    let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    SubMenuButton::new(label.widget_text()).config(config).menu(ui, content);
}

fn toggle(ui: &mut Ui, on: bool, label: Text) -> egui::Response {
    crate::widgets::lit_button(ui, label, on, crate::skin::accent())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_passes_to_the_loudest_deck_in_the_mix() {
        // Deck 0 is master and faded out; 1 plays full, 2 plays quietly, 3 is paused.
        let gains = [Some(0.0), Some(1.0), Some(0.5), None];
        assert_eq!(next_master(&gains, 0, true), Some(1));
        // Paused or ejected counts as out of the mix too.
        assert_eq!(next_master(&[None, Some(0.2)], 0, true), Some(1));
    }

    #[test]
    fn master_stays_while_heard_or_without_a_successor() {
        // Still audible (a fade in progress): no change.
        assert_eq!(next_master(&[Some(0.05), Some(1.0)], 0, true), None);
        // Out of the mix, but nobody else is clearly in it.
        assert_eq!(next_master(&[Some(0.0), Some(0.08), None], 0, true), None);
        // Chosen while silent (a track being prepared): kept until heard.
        assert_eq!(next_master(&[Some(0.0), Some(1.0)], 0, false), None);
    }

    #[test]
    fn ties_go_to_the_lower_deck() {
        assert_eq!(loudest_in_mix(&[None, Some(1.0), Some(1.0)], 0), Some(1));
        assert_eq!(loudest_in_mix(&[Some(1.0), Some(1.0)], 0), Some(1));
    }
}

#[cfg(test)]
mod export_tests {
    use super::export_decks;

    #[test]
    fn a_playing_deck_stays_until_it_stops() {
        assert_eq!(export_decks([0, 1], Some(0), |_| false), [0]);
        assert_eq!(export_decks([2, 1], Some(0), |_| false), [2]);
        assert_eq!(export_decks([0, 1], Some(0), |d| d == 3), [0, 3]);
        assert_eq!(export_decks([0, 1], None, |d| d == 1), [0, 1]);
    }
}
