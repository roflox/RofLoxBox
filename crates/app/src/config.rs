//! Settings remembered between runs, in
//! `~/Library/Application Support/RofLoxBox/config.toml` (`%APPDATA%\RofLoxBox`
//! on Windows).

use crate::lang::{Text, keep, tr};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the setup page changes.
#[derive(Debug, Clone)]
pub struct SetupChoices {
    language: String,
    four_decks: bool,
    layouts: [crate::layout::DeckLayout; 2],
    presets_used: [String; 2],
    view: crate::layout::ViewSettings,
    skin: crate::skin::Skin,
    corners: crate::skin::Corners,
    rekordbox_write: bool,
    rekordbox_at_start: bool,
}

/// The view from before EXPORT, and the shortcuts and skin from before and
/// after switching to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeforeExport {
    pub view: crate::layout::ViewSettings,
    pub linked: [crate::presets::Linked; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub library_root: Option<PathBuf>,
    pub audio_device: Option<String>,
    /// The master played on this output too (the computer's speakers while
    /// the controller is the output); off when `None`.
    #[serde(default)]
    pub mirror_device: Option<String>,
    pub midi_port: Option<String>,
    /// Two DJs, a controller each: `midi_port` works the first one's decks,
    /// `second_midi_port` the second one's.
    #[serde(default)]
    pub back_to_back: bool,
    #[serde(default)]
    pub deck_split: DeckSplit,
    #[serde(default)]
    pub second_midi_port: Option<String>,
    /// The half of the library each DJ's controller works: 0 left, 1 right.
    #[serde(default = "default_library_sides")]
    pub library_sides: [usize; 2],
    /// Some settings are the other DJ's for the moment (see
    /// `app::two_libraries`): saving waits until they are back.
    #[serde(skip)]
    pub library_swapped: bool,
    #[serde(skip)]
    pub saved_while_swapped: std::cell::Cell<bool>,
    /// Four decks were shown before back to back turned them on.
    #[serde(default)]
    pub four_before_back_to_back: bool,
    #[serde(default)]
    pub four_decks: bool,
    #[serde(default)]
    pub waveform_style: crate::waveform::WaveformStyle,
    #[serde(default)]
    pub waveform_drawing: crate::waveform::WaveformDrawing,
    #[serde(default = "default_grid_strength")]
    pub grid_strength: f32,
    /// Size of the cue markers on the scrolling waveforms, 0.6 … 2.5.
    #[serde(default = "default_cue_size")]
    pub cue_size: f32,
    /// Mixer channel order in 4-deck mode when no controller says otherwise.
    #[serde(default = "default_channel_order")]
    pub channel_order: [usize; 4],
    /// Scrolling waveforms run top to bottom between decks and mixer.
    #[serde(default)]
    pub vertical_waveforms: bool,
    /// Each deck a low row, its waveform beside it, and the library under
    /// them (instead of deck columns).
    #[serde(default)]
    pub deck_rows: bool,
    #[serde(default = "yes")]
    pub show_waveform_settings: bool,
    /// The whole-track waveform in the decks keeps its height where there is
    /// little room.
    #[serde(default = "yes")]
    pub keep_overview: bool,
    #[serde(default = "yes")]
    pub show_waveforms: bool,
    #[serde(default = "yes")]
    pub show_mixer: bool,
    #[serde(default = "yes")]
    pub show_library: bool,
    /// The library in a window of its own (to put on another screen).
    #[serde(default)]
    pub library_detached: bool,
    #[serde(default = "yes")]
    pub show_fx: bool,
    /// The browser showed RofLoxBox's collection (rather than a USB export).
    #[serde(default = "yes")]
    pub use_collection: bool,
    /// Track list columns, left to right.
    #[serde(default = "crate::browser::TrackColumn::default_set")]
    pub columns: Vec<crate::browser::TrackColumn>,
    #[serde(default)]
    pub sort: Option<crate::browser::Sort>,
    /// The # column was added to saved column sets once (later removals stick).
    #[serde(default)]
    pub number_column_added: bool,
    /// The Preview column was added to saved column sets once.
    #[serde(default)]
    pub preview_column_added: bool,
    /// The setup page (language, view) was gone through, or the app was in
    /// use before there was one.
    #[serde(default)]
    pub setup_done: bool,
    /// While the setup page is open again: what it changes, as it was.
    #[serde(skip)]
    pub before_setup: Option<Box<SetupChoices>>,
    /// Tours (by id) finished or skipped; auto tours don't run again.
    #[serde(default)]
    pub tours_done: Vec<String>,
    /// The newest release whose news were shown (the <n> of 0.<n>.0).
    #[serde(default)]
    pub whats_new_seen: u32,
    #[serde(default)]
    pub prefs: Preferences,
    /// Collection folders shown open in the sidebar; the others are closed.
    #[serde(default)]
    pub open_folders: Vec<u32>,
    /// The play history's folder is open in the tree.
    #[serde(default)]
    pub history_open: bool,
    /// The collection's playlists by name instead of in their own order.
    #[serde(default)]
    pub playlists_by_name: bool,
    /// Where recordings go; `None`: Music/RofLoxBox Recordings.
    #[serde(default)]
    pub recordings_dir: Option<PathBuf>,
    /// Deck, mixer and FX settings as they were when RofLoxBox last ran.
    #[serde(default)]
    pub session: Session,
    /// The decks' sections and where they are, and the controls hidden, for
    /// two and for four decks. (Older layouts were saved under other names
    /// and are left behind.)
    #[serde(default, rename = "deck_sections_two")]
    pub layout_two: crate::layout::DeckLayout,
    #[serde(default = "crate::layout::DeckLayout::four_decks", rename = "deck_sections_four")]
    pub layout_four: crate::layout::DeckLayout,
    /// Four decks have been given the buttons two decks show: from when each
    /// had its own.
    #[serde(default)]
    pub buttons_shared: bool,
    /// Built-in layouts in use got the beat grid button they came without.
    #[serde(default)]
    pub grid_button_added: bool,
    /// The "Advanced" preset in use got the same buttons for two and four
    /// decks.
    #[serde(default)]
    pub advanced_renewed: bool,
    /// The layout presets chosen for two and for four decks (by
    /// [`crate::layout::LayoutPreset::key`]); empty: none known.
    #[serde(default)]
    pub presets_used: [String; 2],
    /// What changing the number of decks last put in `layout_two` and
    /// `layout_four`: while it is unchanged there, it is replaced again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given_two: Option<crate::layout::DeckLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given_four: Option<crate::layout::DeckLayout>,
    /// The EXPORT view is on, with 1 or 2 decks; 0: another view.
    #[serde(default)]
    pub export_decks: u8,
    /// Its layouts, for one deck and for two.
    #[serde(default = "export_layouts")]
    pub layout_export: [crate::layout::DeckLayout; 2],
    /// The view to go back to from it.
    #[serde(default)]
    pub before_export: Option<Box<BeforeExport>>,
    /// Where the decks, vertical waveforms and mixer go.
    #[serde(default)]
    pub screen_layout: crate::screen_layout::ScreenLayout,
    /// Mixer and FX strip parts not shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_mixer_parts: Vec<crate::parts::MixerPart>,
    #[serde(default)]
    pub meters_by_knobs: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_fx_parts: Vec<crate::parts::FxPart>,
    /// Deck layouts saved under a name.
    #[serde(default, skip_serializing_if = "Vec::is_empty", rename = "deck_section_presets")]
    pub layout_presets: Vec<crate::layout::LayoutPreset>,
    /// What the app's own view presets are linked to, where changed.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub app_view_links: std::collections::BTreeMap<String, crate::presets::ViewLinks>,
    /// The shortcuts and the skin from before a view preset brought its own.
    #[serde(default)]
    pub replaced_by_view: crate::presets::ReplacedByView,
    /// The view before a connected controller's preset took over: back when
    /// it disconnects (or at the next start without it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_before_controller: Option<crate::layout::SavedView>,
    /// Output sample rate; `None` uses the device's current rate.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Audio buffer size in frames; `None` uses the device's default.
    #[serde(default)]
    pub buffer_frames: Option<u32>,
    #[serde(default)]
    pub audio_quality: AudioQuality,
}

/// What the decks, mixer and FX were set to, restored at start-up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub decks: Vec<DeckSession>,
    pub crossfader: f32,
    /// The second DJ's, back to back.
    #[serde(default)]
    pub second_crossfader: f32,
    pub master_volume: Option<f32>,
    pub headphone_mix: f32,
    pub headphone_volume: Option<f32>,
    /// Seconds of waveform shown.
    pub zoom: Option<f64>,
    pub fx: FxSession,
}

/// Crossfader side of a channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    A,
    Thru,
    B,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckSession {
    pub side: Option<Side>,
    pub tempo_range: Option<crate::deck::TempoRange>,
    pub quantize: bool,
    pub vinyl: bool,
    pub key_lock: bool,
    pub slip: bool,
    /// Hot cues from pause play while held (GATE). Saved under a new name:
    /// it used to default to off.
    #[serde(rename = "hot_cue_hold")]
    pub hot_cue_gate: bool,
    pub pad_mode: rofloxbox_control::PadMode,
    pub jump_size: f64,
    pub jump_range: f64,
    pub loop_scale: f64,
    pub volume: f32,
    pub trim: f32,
    pub eq: [f32; 3],
    pub filter: f32,
    pub headphone_cue: bool,
}

impl Default for DeckSession {
    fn default() -> Self {
        Self {
            side: None,
            tempo_range: None,
            quantize: true,
            vinyl: true,
            key_lock: false,
            slip: false,
            hot_cue_gate: true,
            pad_mode: rofloxbox_control::PadMode::default(),
            jump_size: 4.0,
            jump_range: 1.0,
            loop_scale: 1.0,
            volume: 1.0,
            trim: 0.5,
            eq: [0.5; 3],
            filter: 0.0,
            headphone_cue: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FxSession {
    /// Index into `BeatFxKind::ALL`.
    pub kind: Option<usize>,
    pub beat: Option<usize>,
    pub depth: Option<f32>,
    /// `ch1`–`ch4`, `master` or `sampler`.
    pub target: Option<String>,
    /// Index into `ColorFxKind::ALL`.
    pub color: Option<usize>,
    pub color_on: Option<bool>,
}

/// What draws the window: chosen in Settings, used from the next start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrawEngine {
    /// Metal on a Mac, OpenGL elsewhere.
    #[default]
    Automatic,
    OpenGl,
    Vulkan,
    DirectX12,
    Metal,
}

impl DrawEngine {
    pub fn name(self) -> Text {
        match self {
            Self::Automatic => tr("Automatic"),
            Self::OpenGl => keep!("OpenGL"),
            Self::Vulkan => keep!("Vulkan"),
            Self::DirectX12 => keep!("DirectX 12"),
            Self::Metal => keep!("Metal"),
        }
    }

    /// The engines this system offers.
    pub fn choices() -> &'static [Self] {
        if cfg!(target_os = "macos") {
            &[Self::Automatic, Self::Metal, Self::OpenGl]
        } else if cfg!(windows) {
            &[Self::Automatic, Self::DirectX12, Self::Vulkan, Self::OpenGl]
        } else {
            &[Self::Automatic, Self::Vulkan, Self::OpenGl]
        }
    }

    /// The engine Automatic stands for here.
    pub fn resolved(self) -> Self {
        match self {
            Self::Automatic if cfg!(target_os = "macos") => Self::Metal,
            Self::Automatic => Self::OpenGl,
            other => other,
        }
    }

    /// From a name as `ROFLOXBOX_RENDERER` takes it.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.trim().to_lowercase().as_str() {
            "auto" | "automatic" => Self::Automatic,
            "opengl" | "gl" | "glow" => Self::OpenGl,
            "vulkan" => Self::Vulkan,
            "dx12" | "directx" | "directx12" => Self::DirectX12,
            "metal" => Self::Metal,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// Follows the system's light or dark appearance.
    System,
}

/// How decks and the mixer behave (Settings window), like rekordbox's
/// controller preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// How keys are written on the decks and in the lists.
    pub key_notation: crate::deck::KeyNotation,
    /// The track lists light up keys that mix with the master deck's. Its
    /// own key: the old `highlight_compatible_keys` was off by default, so
    /// renaming it turns it on once for everyone.
    #[serde(rename = "highlight_compatible_key")]
    pub highlight_compatible_keys: bool,
    /// EDIT: the view moves along with the playhead while playing.
    pub edit_follow_playhead: bool,
    /// EDIT: selections, the cursor and automation points land on beats.
    pub edit_quantize: bool,
    /// EDIT: how tall the decks' rows (their waveforms) are, in points.
    pub edit_track_row: f32,
    /// EDIT: EQ points can go above 0 dB without holding Option/Alt.
    pub edit_eq_boost: bool,
    /// Playlists and folders are deleted without asking first.
    pub delete_playlists_without_asking: bool,
    /// Converting tracks: what they were last converted to.
    pub convert_settings: crate::convert::Settings,
    /// Converted tracks replace their originals in the collection (`true`)
    /// or are added beside them (`false`); `None`: ask each time.
    pub convert_replace: Option<bool>,
    /// Where replaced originals go; `None`: Music/RofLoxBox Originals.
    pub originals_dir: Option<std::path::PathBuf>,
    /// EDIT: what deleting a deck's audio takes along without asking
    /// (`None`: ask each time).
    pub edit_delete: Option<rofloxbox_audio::DeleteOptions>,
    pub theme: Theme,
    /// One of the app's skins, and the file of one of the user's own used
    /// instead (empty: none); see [`Self::chosen_skin`].
    pub skin: crate::skin::Skin,
    pub own_skin: String,
    pub corners: crate::skin::Corners,
    /// What draws the window (from the next start).
    pub draw_engine: DrawEngine,
    /// Text size in percent of the normal size.
    pub text_scale: u32,
    /// The deck controls' size in percent (buttons, pads, the side column).
    pub button_scale: u32,
    /// The tempo display's (BPM ring's) size in percent.
    pub tempo_display_scale: u32,
    /// The stem separation model (its folder's name in `models/`).
    pub stem_model: String,
    /// Decks can play stems (separating, mixing parts); off, decks play
    /// tracks only, as before stems.
    pub live_stems: bool,
    /// Loaded tracks are separated for live stems.
    pub stems_on_load: bool,
    /// The Python Demucs is installed in, for its fast helper; found by
    /// itself when unset (a model's own `python` comes first).
    pub demucs_python: Option<PathBuf>,
    /// Separated stems stay on disk between runs (up to the cache's
    /// limit); off, they are deleted when the app quits.
    pub keep_stems: bool,
    /// Built-in stem models run on the GPU where there is one; off, on the
    /// processor.
    pub stems_gpu: bool,
    /// The most of the GPU (or processor) built-in models may use, in
    /// percent of the time: for stems of tracks on the decks, and when
    /// stems are made.
    pub stems_live_share: u8,
    pub stems_make_share: u8,
    /// Threads built-in models get on the processor.
    pub stems_threads: u8,
    /// The passphrase of rekordbox's library (`master.db`): fetched from
    /// pyrekordbox the first time, or entered.
    pub rekordbox_key: String,
    /// rekordbox's library, when not where rekordbox keeps it.
    pub rekordbox_db: Option<PathBuf>,
    /// rekordbox's library is read again at every start.
    pub rekordbox_at_start: bool,
    /// Changes made in RofLoxBox may be written into rekordbox's library
    /// (asked for, after a warning to back it up).
    pub rekordbox_write: bool,
    /// With writing allowed, changes go into rekordbox's library on their
    /// own, a moment after they're made.
    pub rekordbox_autosave: bool,
    /// Saves into rekordbox's library wait for rekordbox to close (it is
    /// looked for); off, they happen whether it runs or not.
    pub rekordbox_wait_closed: bool,
    /// Where tracks made from stems go; the default when unset.
    pub stems_folder: Option<PathBuf>,
    /// The app's language: the code of a language file (see `lang.rs`).
    pub language: String,
    /// The computer keyboard plays the decks.
    pub keyboard_mixing: bool,
    /// The shortcuts in use, and the ones of one's own (see `presets.rs`).
    pub keys: crate::presets::KeysRef,
    pub key_presets: Vec<crate::presets::KeyPreset>,
    /// Keys moved before there were presets; see [`Self::repair_keys`].
    #[serde(skip_serializing)]
    pub key_bindings: std::collections::BTreeMap<String, String>,
    /// How tracks without rekordbox's analysis are analysed.
    pub analysis: crate::deck::AnalysisMethod,
    /// Sections come from a track's analysis files when it has them, rather
    /// than RofLoxBox's own analysis. (Not under its old name, which every
    /// config has as off, the default then.)
    #[serde(rename = "sections_from_files")]
    pub file_sections: bool,
    /// The scrolling waveforms' gradients and colours.
    pub waveform_look: crate::waveform_look::WaveformLook,
    /// A loaded track without a beat grid or key gets them detected.
    pub analyze_on_load: bool,
    /// Eject/Load Lock: no loading onto, or ejecting, a playing deck. Off
    /// by default; its own key, as the old `load_lock` was on by default.
    #[serde(rename = "eject_load_lock")]
    pub load_lock: bool,
    /// Tracks play at their track gain (Auto Gain).
    pub auto_gain: bool,
    /// Seconds before the end of a playing track when its deck starts
    /// blinking; 0 is off.
    pub track_end_warning: u32,
    /// What the Pad FX pads do, A to P.
    pub pad_fx: Vec<crate::effects::PadFxSlot>,
    /// Where hot cues go by a track's sections.
    pub cue_templates: Vec<crate::cue_template::Template>,
    /// No jumping by clicking the small waveform (overview) of a playing
    /// deck. Its own key: the old `needle_lock` was on by default and also
    /// locked the big waveform.
    #[serde(rename = "overview_needle_lock")]
    pub needle_lock: bool,
    /// No calling memory cues on a playing deck.
    pub memory_call_lock: bool,
    /// CALL ◀ ▶ during loop playback halves / doubles the loop (Pioneer's
    /// way) instead of moving between memory cues and loops.
    pub call_resizes_loop: bool,
    /// GATE hot cues also stop on release while the deck is playing.
    pub gate_while_playing: bool,
    /// Most memory cues and loops a track may have (rekordbox's 10); 0 is
    /// no limit.
    pub memory_points_limit: u32,
    /// A loaded track starts at its earliest memory or hot cue.
    pub start_at_first_cue: bool,
    /// Loading a track that plays on another deck picks it up there, in time.
    pub instant_doubles: bool,
    /// MASTER passes to another playing deck when the master leaves the mix
    /// (paused, ejected, or faded out with its channel fader or crossfader).
    pub auto_master: bool,
    /// The tempo ranges TEMPO RANGE steps through and the decks offer, in
    /// order (at least one).
    pub tempo_ranges: Vec<crate::deck::TempoRange>,
    /// Auto Cue per deck: the cue goes to the first sound louder than the level.
    pub auto_cue: [bool; 4],
    pub auto_cue_level_db: f32,
    /// Vinyl Speed Adjust, seconds: starting up, and stopping (brake).
    pub vinyl_start: f32,
    pub vinyl_brake: f32,
    /// Jog wheel scratch speed, 1.0 = one turn moves 1.8 s.
    pub scratch_sensitivity: f32,
    /// Jog pitch bend strength.
    pub bend_sensitivity: f32,
    pub crossfader_curve: CrossfaderCurveSetting,
    pub fader_curve: FaderCurveSetting,
    /// Isolator: the EQ knobs cut fully; EQ: down to −26 dB.
    pub isolator: bool,
    /// Waveforms shrink the bands the EQ turns down.
    pub eq_waveforms: bool,
    /// Scrolling (or pinching) over a scrolling waveform zooms it.
    pub scroll_zoom: bool,
    /// Look for a newer release when the app starts.
    pub check_updates: bool,
    /// How far scrolling over a knob turns it: 1.0 turns it fully in about
    /// 4 wheel notches' worth (200 points); 0 doesn't turn knobs.
    pub knob_scroll: f32,
    /// EQ mode: low shelf, mid peak and high shelf in Hz.
    pub eq_low_hz: f32,
    pub eq_mid_hz: f32,
    pub eq_high_hz: f32,
    /// Isolator mode: low/mid and mid/high split points in Hz.
    pub iso_low_hz: f32,
    pub iso_high_hz: f32,
    pub limiter: bool,
    /// The Beat FX a controller's next / previous buttons step through.
    pub beat_fx_cycle: Vec<rofloxbox_audio::BeatFxKind>,
}

impl Preferences {
    pub fn eq_settings(&self) -> rofloxbox_audio::EqSettings {
        rofloxbox_audio::EqSettings {
            isolator: self.isolator,
            low_hz: self.eq_low_hz,
            mid_hz: self.eq_mid_hz,
            high_hz: self.eq_high_hz,
            split_low_hz: self.iso_low_hz,
            split_high_hz: self.iso_high_hz,
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            load_lock: false,
            auto_gain: true,
            track_end_warning: 30,
            pad_fx: crate::effects::PadFxSlot::defaults(),
            cue_templates: crate::cue_template::Template::defaults(),
            needle_lock: false,
            memory_call_lock: true,
            key_notation: Default::default(),
            highlight_compatible_keys: true,
            edit_follow_playhead: false,
            edit_quantize: true,
            edit_track_row: 96.0,
            edit_eq_boost: false,
            delete_playlists_without_asking: false,
            convert_settings: crate::convert::Settings::default(),
            convert_replace: None,
            originals_dir: None,
            beat_fx_cycle: rofloxbox_audio::BeatFxKind::ALL.to_vec(),
            edit_delete: None,
            theme: Theme::Dark,
            skin: crate::skin::Skin::default(),
            own_skin: String::new(),
            corners: crate::skin::Corners::default(),
            draw_engine: DrawEngine::Automatic,
            text_scale: 100,
            button_scale: 100,
            tempo_display_scale: 100,
            stem_model: String::new(),
            stems_folder: None,
            live_stems: true,
            stems_on_load: true,
            demucs_python: None,
            keep_stems: false,
            stems_gpu: true,
            stems_live_share: 30,
            stems_make_share: 100,
            stems_threads: 2,
            rekordbox_key: String::new(),
            rekordbox_db: None,
            rekordbox_at_start: true,
            rekordbox_write: false,
            rekordbox_autosave: true,
            rekordbox_wait_closed: false,
            language: crate::lang::DEFAULT.into(),
            keyboard_mixing: true,
            keys: Default::default(),
            key_presets: Vec::new(),
            key_bindings: Default::default(),
            analysis: Default::default(),
            file_sections: true,
            waveform_look: Default::default(),
            analyze_on_load: true,
            call_resizes_loop: false,
            gate_while_playing: false,
            memory_points_limit: crate::deck::REKORDBOX_MEMORY_POINTS,
            start_at_first_cue: true,
            auto_master: true,
            tempo_ranges: crate::deck::TempoRange::DEFAULTS.to_vec(),
            instant_doubles: false,
            auto_cue: [false; 4],
            auto_cue_level_db: -60.0,
            vinyl_start: 0.0,
            vinyl_brake: 0.0,
            scratch_sensitivity: 1.0,
            bend_sensitivity: 1.0,
            crossfader_curve: CrossfaderCurveSetting::Standard,
            fader_curve: FaderCurveSetting::Standard,
            isolator: true,
            eq_waveforms: true,
            scroll_zoom: true,
            check_updates: true,
            knob_scroll: 1.0,
            eq_low_hz: 70.0,
            eq_mid_hz: 1_000.0,
            eq_high_hz: 13_000.0,
            iso_low_hz: 250.0,
            iso_high_hz: 4_000.0,
            limiter: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CrossfaderCurveSetting {
    Smooth,
    #[default]
    Standard,
    Sharp,
}

impl CrossfaderCurveSetting {
    pub const ALL: [Self; 3] = [Self::Smooth, Self::Standard, Self::Sharp];

    pub fn label(self) -> Text {
        match self {
            Self::Smooth => tr("Smooth (long blend)"),
            Self::Standard => tr("Standard"),
            Self::Sharp => tr("Sharp (scratch)"),
        }
    }

    pub fn engine(self) -> rofloxbox_audio::CrossfaderCurve {
        match self {
            Self::Smooth => rofloxbox_audio::CrossfaderCurve::Smooth,
            Self::Standard => rofloxbox_audio::CrossfaderCurve::Standard,
            Self::Sharp => rofloxbox_audio::CrossfaderCurve::Sharp,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FaderCurveSetting {
    Slow,
    #[default]
    Standard,
    Fast,
}

impl FaderCurveSetting {
    pub const ALL: [Self; 3] = [Self::Slow, Self::Standard, Self::Fast];

    pub fn label(self) -> Text {
        match self {
            Self::Slow => tr("Slow rise"),
            Self::Standard => tr("Standard"),
            Self::Fast => tr("Fast rise"),
        }
    }

    pub fn engine(self) -> rofloxbox_audio::FaderCurve {
        match self {
            Self::Slow => rofloxbox_audio::FaderCurve::Slow,
            Self::Standard => rofloxbox_audio::FaderCurve::Standard,
            Self::Fast => rofloxbox_audio::FaderCurve::Fast,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioQuality {
    Standard,
    #[default]
    High,
}

impl AudioQuality {
    pub fn engine(self) -> rofloxbox_audio::Quality {
        match self {
            Self::Standard => rofloxbox_audio::Quality::Standard,
            Self::High => rofloxbox_audio::Quality::High,
        }
    }
}

fn yes() -> bool {
    true
}

/// [`crate::skin::Skin::Classic`] in `own_skin`; no file is called that.
const CLASSIC_SKIN: &str = "*classic";

impl Preferences {
    pub fn chosen_skin(&self) -> crate::skin::Skin {
        if self.own_skin == CLASSIC_SKIN {
            return crate::skin::Skin::Classic;
        }
        crate::own_skins::by_file(&self.own_skin).unwrap_or(self.skin)
    }

    pub fn choose_skin(&mut self, skin: crate::skin::Skin) {
        use crate::skin::Skin;
        match skin {
            Skin::Own(place) => self.own_skin = crate::own_skins::file(place).unwrap_or_default(),
            Skin::Classic => self.own_skin = CLASSIC_SKIN.to_owned(),
            _ => {
                self.skin = skin;
                self.own_skin.clear();
            }
        }
    }
}

/// Which decks each of two DJs has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeckSplit {
    /// 1 and 2 (the top ones), 3 and 4.
    #[default]
    Rows,
    /// 1 and 3 (the left ones), 2 and 4. Both of a DJ's decks are then on
    /// one side of the crossfader, which is off.
    Columns,
}

impl DeckSplit {
    /// The decks of DJ `dj` (0 or 1).
    pub fn decks(self, dj: usize) -> [usize; 2] {
        match self {
            Self::Rows => [2 * dj, 2 * dj + 1],
            Self::Columns => [dj, dj + 2],
        }
    }

    /// The same, as their channels are from left to right in `order`.
    pub fn decks_in(self, order: [usize; 4], dj: usize) -> [usize; 2] {
        let mut decks = self.decks(dj);
        decks.sort_by_key(|&deck| order.iter().position(|&ch| ch == deck + 1));
        decks
    }

    pub fn has_crossfaders(self) -> bool {
        self == Self::Rows
    }
}

fn default_library_sides() -> [usize; 2] {
    [0, 1]
}

/// As mixers with four channels have them: each deck's channel on its side.
fn default_channel_order() -> [usize; 4] {
    [3, 1, 2, 4]
}

/// The orders of four channels to choose from: as the decks are on screen,
/// and by number.
pub const CHANNEL_ORDERS: [[usize; 4]; 2] = [[3, 1, 2, 4], [1, 2, 3, 4]];

fn default_grid_strength() -> f32 {
    1.0
}

fn default_cue_size() -> f32 {
    1.4
}

impl Config {
    /// Whose deck it is: the first DJ's (0; everything with one DJ) or the
    /// second's (1).
    pub fn dj_of(&self, deck: usize) -> usize {
        usize::from(self.back_to_back && self.deck_split.decks(1).contains(&deck))
    }

    /// The decks of DJ `dj` (0 or 1), as their channels are on screen from
    /// left to right: the controller's left side works the left one, so its
    /// faders move the way the ones on screen do.
    pub fn dj_decks(&self, dj: usize) -> [usize; 2] {
        self.deck_split.decks_in(self.channel_order, dj)
    }

    /// Whether the crossfader works, as it does unless two DJs split the
    /// decks across it.
    pub fn has_crossfader(&self) -> bool {
        !self.back_to_back || self.deck_split.has_crossfaders()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            library_root: None,
            audio_device: None,
            mirror_device: None,
            midi_port: None,
            back_to_back: false,
            deck_split: DeckSplit::default(),
            second_midi_port: None,
            library_sides: default_library_sides(),
            library_swapped: false,
            saved_while_swapped: Default::default(),
            four_before_back_to_back: false,
            four_decks: false,
            waveform_style: crate::waveform::WaveformStyle::default(),
            waveform_drawing: crate::waveform::WaveformDrawing::default(),
            grid_strength: default_grid_strength(),
            cue_size: default_cue_size(),
            channel_order: default_channel_order(),
            vertical_waveforms: false,
            deck_rows: false,
            show_waveform_settings: false,
            keep_overview: true,
            show_waveforms: true,
            show_mixer: true,
            show_library: true,
            library_detached: false,
            show_fx: false,
            use_collection: true,
            columns: crate::browser::TrackColumn::default_set(),
            sort: None,
            number_column_added: true,
            preview_column_added: true,
            setup_done: false,
            before_setup: None,
            tours_done: Vec::new(),
            whats_new_seen: crate::whats_new::newest(),
            prefs: Preferences::default(),
            recordings_dir: None,
            open_folders: Vec::new(),
            history_open: false,
            playlists_by_name: false,
            session: Session::default(),
            layout_two: crate::layout::DeckLayout::simple(),
            layout_four: crate::layout::DeckLayout::simple(),
            buttons_shared: true,
            grid_button_added: true,
            advanced_renewed: true,
            presets_used: ["simple", "simple"].map(str::to_owned),
            given_two: None,
            given_four: None,
            export_decks: 0,
            layout_export: export_layouts(),
            before_export: None,
            layout_presets: Vec::new(),
            app_view_links: Default::default(),
            replaced_by_view: Default::default(),
            view_before_controller: None,
            hidden_mixer_parts: Vec::new(),
            meters_by_knobs: false,
            hidden_fx_parts: Vec::new(),
            screen_layout: Default::default(),
            sample_rate: None,
            buffer_frames: None,
            audio_quality: AudioQuality::default(),
        }
    }
}

fn export_layouts() -> [crate::layout::DeckLayout; 2] {
    [1, 2].map(crate::layout::DeckLayout::prepare)
}

pub fn data_dir() -> PathBuf {
    rofloxbox_library::data_dir()
}

/// Extra rekordbox `.midi.csv` mapping files (for example from rekordbox 6),
/// used for controllers the installed rekordbox has no mapping for.
pub fn extra_mapping_dir() -> PathBuf {
    data_dir().join("rekordbox-mappings")
}

/// Audio files for the sampler slots (the first eight, by name).
pub fn samples_dir() -> PathBuf {
    data_dir().join("samples")
}

/// Where the mapping for a MIDI port is stored.
pub fn mapping_path(port: &str) -> PathBuf {
    let file: String =
        port.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    data_dir().join("mappings").join(format!("{file}.toml"))
}

impl Config {
    fn read(text: &str) -> Option<Self> {
        let mut config: Self = toml::from_str(text).ok()?;
        // Settings from before the setup page: not a first start.
        let asks = text.lines().any(|l| l.starts_with("setup_done"));
        config.setup_done |= !asks;
        Some(config)
    }

    pub fn load() -> Self {
        let mut config = std::fs::read_to_string(data_dir().join("config.toml"))
            .ok()
            .and_then(|text| Self::read(&text))
            .unwrap_or_default();
        if !config.preview_column_added {
            config.preview_column_added = true;
            let preview = crate::browser::TrackColumn::Preview;
            if !config.columns.contains(&preview) {
                let at = config
                    .columns
                    .iter()
                    .position(|c| *c == crate::browser::TrackColumn::Title)
                    .map_or(config.columns.len(), |i| i + 1);
                config.columns.insert(at, preview);
            }
        }
        if !config.number_column_added {
            config.number_column_added = true;
            if !config.columns.contains(&crate::browser::TrackColumn::Number) {
                config.columns.insert(0, crate::browser::TrackColumn::Number);
            }
        }
        config.layout_two.repair();
        config.layout_four.repair();
        if !std::mem::replace(&mut config.grid_button_added, true) {
            config.layout_two.add_grid_button(false);
            config.layout_four.add_grid_button(true);
        }
        config.share_buttons();
        if !std::mem::replace(&mut config.advanced_renewed, true) {
            config.layout_two.renew_advanced();
            config.layout_four.renew_advanced();
        }
        // (Saved before the waveform had a place in them.)
        if !config.layout_export.iter().all(|l| l.has(crate::layout::Section::Waveform)) {
            config.layout_export = export_layouts();
        }
        config.layout_export.iter_mut().for_each(crate::layout::DeckLayout::repair);
        config.screen_layout.repair();
        config.prefs.repair_keys();
        config
    }

    /// Once: four decks show every button that two decks do.
    fn share_buttons(&mut self) {
        if !std::mem::replace(&mut self.buttons_shared, true) {
            let hidden = self.layout_four.hidden.clone();
            let both: Vec<_> = hidden.iter().copied().filter(|e| !self.layout_two.is_shown(*e)).collect();
            self.layout_four.follow_buttons(&hidden, &both);
        }
    }

    /// The Layout menu's settings besides the deck elements.
    pub fn view(&self) -> crate::layout::ViewSettings {
        crate::layout::ViewSettings {
            vertical_waveforms: self.vertical_waveforms,
            deck_rows: self.deck_rows,
            export_decks: self.export_decks,
            show_waveform_settings: self.show_waveform_settings,
            show_waveforms: self.show_waveforms,
            show_mixer: self.show_mixer,
            show_library: self.show_library,
            show_fx: self.show_fx,
            screen_layout: self.screen_layout.clone(),
            hidden_mixer_parts: self.hidden_mixer_parts.clone(),
            meters_by_knobs: self.meters_by_knobs,
            hidden_fx_parts: self.hidden_fx_parts.clone(),
        }
    }

    pub fn set_view(&mut self, view: crate::layout::ViewSettings) {
        self.vertical_waveforms = view.vertical_waveforms;
        self.deck_rows = view.deck_rows;
        self.export_decks = view.export_decks.min(2);
        self.show_waveform_settings = view.show_waveform_settings;
        self.show_waveforms = view.show_waveforms;
        self.show_mixer = view.show_mixer;
        self.show_library = view.show_library;
        self.show_fx = view.show_fx;
        self.screen_layout = view.screen_layout;
        self.screen_layout.repair();
        self.hidden_mixer_parts = view.hidden_mixer_parts;
        self.meters_by_knobs = view.meters_by_knobs;
        self.hidden_fx_parts = view.hidden_fx_parts;
    }

    /// How many decks the EXPORT view shows; `None` in any other view. (Two
    /// DJs have their four decks.)
    pub fn exporting(&self) -> Option<u8> {
        (self.export_decks > 0 && !self.back_to_back).then_some(self.export_decks.min(2))
    }

    /// Four decks are on screen.
    pub fn four(&self) -> bool {
        self.four_decks && self.exporting().is_none()
    }

    /// The layout of the decks on screen.
    pub fn shown_layout(&self) -> &crate::layout::DeckLayout {
        match self.exporting() {
            Some(decks) => &self.layout_export[usize::from(decks) - 1],
            None => self.deck_layout(self.four_decks),
        }
    }

    pub fn shown_layout_mut(&mut self) -> &mut crate::layout::DeckLayout {
        match self.exporting() {
            Some(decks) => &mut self.layout_export[usize::from(decks) - 1],
            None => self.deck_layout_mut(self.four_decks),
        }
    }

    pub fn deck_layout(&self, four: bool) -> &crate::layout::DeckLayout {
        if four { &self.layout_four } else { &self.layout_two }
    }

    pub fn deck_layout_mut(&mut self, four: bool) -> &mut crate::layout::DeckLayout {
        if four { &mut self.layout_four } else { &mut self.layout_two }
    }

    /// The setup page opens again: it can be cancelled.
    pub fn begin_setup(&mut self) {
        self.before_setup = Some(Box::new(SetupChoices {
            language: self.prefs.language.clone(),
            four_decks: self.four_decks,
            layouts: [self.layout_two.clone(), self.layout_four.clone()],
            presets_used: self.presets_used.clone(),
            view: self.view(),
            skin: self.prefs.chosen_skin(),
            corners: self.prefs.corners,
            rekordbox_write: self.prefs.rekordbox_write,
            rekordbox_at_start: self.prefs.rekordbox_at_start,
        }));
    }

    /// Puts back what the setup page changed since [`Self::begin_setup`].
    pub fn cancel_setup(&mut self) {
        let Some(before) = self.before_setup.take() else { return };
        self.prefs.language = before.language;
        self.four_decks = before.four_decks;
        [self.layout_two, self.layout_four] = before.layouts;
        self.presets_used = before.presets_used;
        self.set_view(before.view);
        self.prefs.choose_skin(before.skin);
        self.prefs.corners = before.corners;
        self.prefs.rekordbox_write = before.rekordbox_write;
        self.prefs.rekordbox_at_start = before.rekordbox_at_start;
    }

    pub fn save(&self) {
        if self.library_swapped {
            self.saved_while_swapped.set(true);
            return;
        }
        // The setup page's choices are kept only once it is finished.
        if self.before_setup.is_some() {
            let mut kept = self.clone();
            kept.cancel_setup();
            kept.save();
            return;
        }
        // Screenshot runs (a developer aid) must not change the user's settings.
        if std::env::var_os("ROFLOXBOX_SCREENSHOT").is_some() {
            return;
        }
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(text) = toml::to_string_pretty(self) {
            let _ = std::fs::write(dir.join("config.toml"), text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{DeckLayout, LayoutPreset};

    #[test]
    fn a_djs_faders_are_in_the_order_on_screen() {
        let mut config = Config { deck_split: DeckSplit::Columns, ..Config::default() };
        config.channel_order = [1, 2, 3, 4];
        assert_eq!([0, 1].map(|dj| config.dj_decks(dj)), [[0, 2], [1, 3]]);
        config.channel_order = [3, 1, 2, 4];
        assert_eq!([0, 1].map(|dj| config.dj_decks(dj)), [[2, 0], [1, 3]]);
        config.deck_split = DeckSplit::Rows;
        assert_eq!([0, 1].map(|dj| config.dj_decks(dj)), [[0, 1], [2, 3]]);
    }

    #[test]
    fn moved_keys_are_saved_and_read_back() {
        let mut config = Config::default();
        let keys = &mut config.prefs.keys_to_change().0.keys;
        keys.insert("left Cue".into(), "Shift+Z".into());
        keys.insert("Reset zoom".into(), String::new());
        let read: Config = toml::from_str(&toml::to_string_pretty(&config).unwrap()).unwrap();
        assert_eq!(read.prefs, config.prefs);
    }

    /// The setup page comes at the first start, again if that one was left
    /// halfway, and not for those who had the app before.
    #[test]
    fn setup_comes_once() {
        let mut config = Config::default();
        assert!(!config.setup_done);
        let again = |c: &Config| Config::read(&toml::to_string_pretty(c).unwrap()).unwrap();
        assert!(!again(&config).setup_done);
        config.setup_done = true;
        assert!(again(&config).setup_done);
        let old = toml::to_string_pretty(&Config::default()).unwrap();
        let old = old.replace("setup_done = false\n", "");
        assert!(Config::read(&old).unwrap().setup_done);
    }

    /// A new user has the first built-in preset; settings from before the
    /// simple view keep all they showed.
    #[test]
    fn setup_again_can_be_cancelled() {
        let mut config = Config { setup_done: true, ..Config::default() };
        config.layout_two.hidden.clear();
        config.show_fx = true;
        let before = toml::to_string(&config).unwrap();
        config.begin_setup();
        config.prefs.language = "cs".to_owned();
        config.four_decks = !config.four_decks;
        config.layout_two = crate::layout::DeckLayout::simple();
        config.show_fx = false;
        config.deck_rows = true;
        config.prefs.skin = crate::skin::Skin::Neon;
        config.prefs.corners = crate::skin::Corners::Round;
        config.prefs.rekordbox_write = true;
        config.prefs.rekordbox_at_start = false;
        assert_ne!(toml::to_string(&config).unwrap(), before);
        config.cancel_setup();
        assert_eq!(toml::to_string(&config).unwrap(), before);
        assert!(config.before_setup.is_none());
    }

    /// Every config so far says the files' sections aren't used, which was
    /// only the default: they are now, until switched off.
    #[test]
    fn sections_in_the_files_are_used_from_now_on() {
        let old: Config = toml::from_str("[prefs]\nfile_sections = false").unwrap();
        assert!(old.prefs.file_sections);
        let mut config = Config::default();
        config.prefs.file_sections = false;
        let read: Config = toml::from_str(&toml::to_string_pretty(&config).unwrap()).unwrap();
        assert!(!read.prefs.file_sections);
    }

    /// Saved with a button only two decks show: four get it too, once, and
    /// keep what else they show and hide.
    #[test]
    fn four_decks_get_the_buttons_of_two_once() {
        use crate::layout::DeckElement as E;
        let mut config = Config::default();
        config.layout_four.set_shown(E::QueueMode, false);
        config.layout_two.set_shown(E::BeatLoops, true);
        config.layout_four.set_shown(E::Gate, true);
        let text = toml::to_string(&config).unwrap().replace("buttons_shared = true\n", "");
        let mut old = Config::read(&text).unwrap();
        old.share_buttons();
        let four = &old.layout_four;
        assert!(four.is_shown(E::QueueMode) && four.is_shown(E::Gate));
        assert!(!four.is_shown(E::Slip) && !four.is_shown(E::BeatLoops));
        old.layout_four.set_shown(E::QueueMode, false);
        let mut again = Config::read(&toml::to_string(&old).unwrap()).unwrap();
        again.share_buttons();
        assert!(!again.layout_four.is_shown(E::QueueMode));
    }

    #[test]
    fn starts_simple_and_changes_nobody() {
        for four in [false, true] {
            let first = LayoutPreset::built_in(four).remove(0);
            let config = Config::default();
            assert_eq!(*config.deck_layout(four), first.layout);
            assert!(config.view().matches(&first.view.unwrap()));
        }
        let old: Config = toml::from_str("").unwrap();
        assert!(old.show_fx && old.show_waveform_settings);
        assert_eq!(old.layout_two, DeckLayout::default());
    }

    #[test]
    fn layout_presets_are_saved_and_read_back() {
        use crate::layout::ViewSettings;
        let mut config = Config::default();
        let view = ViewSettings {
            vertical_waveforms: true,
            show_mixer: false,
            hidden_fx_parts: vec![crate::parts::FxPart::Sampler],
            ..ViewSettings::default()
        };
        config.layout_presets.push(LayoutPreset {
            name: "Club".into(),
            layout: DeckLayout::everything(),
            view: Some(view.clone()),
            controller: Some(crate::layout::ControllerLink::Port("DDJ-GRV6".into())),
            links: Default::default(),
            id: "",
        });
        let text = toml::to_string_pretty(&config).unwrap();
        let read: Config = toml::from_str(&text).unwrap();
        assert_eq!(read.layout_presets, config.layout_presets);
        assert_eq!(read.layout_two, config.layout_two);
        // Applying the view and reading it back gives the same view.
        let mut applied = Config::default();
        applied.set_view(view.clone());
        assert!(applied.view().matches(&view));
        // Presets from before the grid are left behind.
        let old = "[[layout_presets]]\nname = \"Old\"\n[layout_presets.layout]\nmain = []\nside = []\nhidden = []\n";
        let read: Config = toml::from_str(old).unwrap();
        assert!(read.layout_presets.is_empty());
    }
}
