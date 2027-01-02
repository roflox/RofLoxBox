//! Which deck controls are shown, and where: sections in panes that share
//! the deck's space ([`crate::panes`]). Saved in the config; edited from the
//! View menu and by dragging in layout-editing mode.

use crate::lang::{Msg, Text, keep, msg, tr};
use crate::panes::{Edge, Pane, Part};
use crate::parts::MixerPart;
use crate::presets::{KeyBase, KeysRef, Linked, ViewLinks};
use serde::{Deserialize, Serialize};

/// A section of a deck's controls: drawn and moved as one; its controls can
/// be hidden one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Section {
    /// The bar with the deck's name, the title and its times.
    Track,
    Overview,
    /// CUE and Play: side by side or one on the other, as fits.
    Play,
    Transport,
    /// SHIFT, GATE and GRID.
    Functions,
    Loop,
    Jump,
    Memory,
    Pads,
    /// The BPM in its ring.
    Tempo,
    /// The tempo fader, with its range and nudge.
    Fader,
    Key,
    /// The deck's own scrolling waveform.
    Waveform,
    /// Its memory cues or hot cues, one under the other.
    CueList,
    /// Nothing: room left between others (which one, and how much of its row
    /// or column, in thousandths).
    Space(u8, u16),
}

impl Section {
    pub const ALL: [Section; 14] = [
        Self::Track,
        Self::Overview,
        Self::Play,
        Self::Transport,
        Self::Functions,
        Self::Loop,
        Self::Jump,
        Self::Memory,
        Self::Pads,
        Self::Tempo,
        Self::Fader,
        Self::Key,
        Self::Waveform,
        Self::CueList,
    ];

    /// In a layout only once put there: others have it in neither.
    pub fn is_added(self) -> bool {
        matches!(self, Self::Waveform | Self::CueList)
    }

    /// The name on its panel ("" for none).
    pub fn title(self) -> Text {
        match self {
            Self::Loop => keep!("LOOP"),
            Self::Jump => keep!("BEAT JUMP"),
            Self::Memory => keep!("MEMORY"),
            Self::Key => keep!("KEY"),
            _ => keep!(""),
        }
    }

    /// Its name in menus.
    pub fn label(self) -> Text {
        match self {
            Self::Track => tr("Track info"),
            Self::Overview => tr("Overview waveform"),
            Self::Play => tr("CUE / Play"),
            Self::Transport => tr("Transport"),
            Self::Functions => keep!("SHIFT / GATE / GRID"),
            Self::Loop => tr("Loop"),
            Self::Jump => tr("Beat jump"),
            Self::Memory => tr("Memory"),
            Self::Pads => tr("Pads"),
            Self::Tempo => tr("Tempo"),
            Self::Fader => tr("Tempo fader"),
            Self::Key => tr("Key"),
            Self::Waveform => tr("Waveform"),
            Self::CueList => tr("Cue list"),
            Self::Space(..) => tr("Empty space"),
        }
    }

    pub fn elements(self) -> &'static [DeckElement] {
        use DeckElement as E;
        match self {
            Self::Track => &[E::Header, E::Title, E::Info],
            Self::Overview => &[E::Overview, E::SectionLabels],
            Self::Play => &[E::Cue, E::Play],
            Self::Transport => &[
                E::Sync,
                E::Master,
                E::Quantize,
                E::MasterTempo,
                E::Vinyl,
                E::Slip,
                E::QueueMode,
            ],
            Self::Functions => &[E::PadShift, E::Gate, E::GridEdit],
            Self::Loop => &[E::LoopInOut, E::LoopResize, E::BeatLoops],
            Self::Jump => &[E::BeatJump],
            Self::Memory => &[E::MemoryCall, E::MemorySet],
            Self::Pads => &[E::PadModes, E::Pads],
            Self::Tempo => &[E::TempoDisplay],
            Self::Fader => &[E::TempoFader, E::TempoRange, E::TempoReset, E::Nudge],
            Self::Key => &[E::KeyShift, E::KeySyncTap],
            Self::Waveform => &[E::Waveform],
            Self::CueList => &[E::CueList],
            Self::Space(..) => &[],
        }
    }
}

/// One piece of a deck's controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeckElement {
    Header,
    Title,
    Info,
    Overview,
    SectionLabels,
    Cue,
    Play,
    Sync,
    Master,
    Quantize,
    Vinyl,
    Slip,
    QueueMode,
    LoopInOut,
    LoopResize,
    BeatLoops,
    BeatJump,
    Gate,
    MemoryCall,
    MemorySet,
    PadModes,
    PadShift,
    Pads,
    TempoRange,
    MasterTempo,
    KeyShift,
    KeySyncTap,
    TempoFader,
    /// The BPM in big in a ring (like rekordbox's jog), with − + for tiny
    /// tempo steps.
    TempoDisplay,
    TempoReset,
    Nudge,
    GridEdit,
    Waveform,
    CueList,
}

impl DeckElement {
    #[cfg(test)]
    pub const ALL: [DeckElement; 34] = [
        Self::Header,
        Self::Title,
        Self::Info,
        Self::Overview,
        Self::SectionLabels,
        Self::Cue,
        Self::Play,
        Self::Sync,
        Self::Master,
        Self::Quantize,
        Self::Vinyl,
        Self::Slip,
        Self::QueueMode,
        Self::LoopInOut,
        Self::LoopResize,
        Self::BeatLoops,
        Self::BeatJump,
        Self::Gate,
        Self::MemoryCall,
        Self::MemorySet,
        Self::PadModes,
        Self::PadShift,
        Self::Pads,
        Self::TempoRange,
        Self::MasterTempo,
        Self::KeyShift,
        Self::KeySyncTap,
        Self::TempoFader,
        Self::TempoDisplay,
        Self::TempoReset,
        Self::Nudge,
        Self::GridEdit,
        Self::Waveform,
        Self::CueList,
    ];

    /// Groups for the Layout menu, as the decks' sections: (name, elements).
    pub const GROUPS: [(Msg, &'static [DeckElement]); 14] = [
        (msg("Track info"), &[Self::Header, Self::Title, Self::Info]),
        (msg("Overview waveform"), &[Self::Overview, Self::SectionLabels]),
        (msg("CUE / Play"), &[Self::Cue, Self::Play]),
        (
            msg("Transport"),
            &[
                Self::Sync,
                Self::Master,
                Self::Quantize,
                Self::MasterTempo,
                Self::Vinyl,
                Self::Slip,
                Self::QueueMode,
            ],
        ),
        (msg("Loop"), &[Self::LoopInOut, Self::LoopResize, Self::BeatLoops]),
        (msg("Beat jump"), &[Self::BeatJump]),
        (msg("Memory"), &[Self::MemoryCall, Self::MemorySet]),
        (msg("SHIFT / GATE / GRID"), &[Self::PadShift, Self::Gate, Self::GridEdit]),
        (msg("Pads"), &[Self::PadModes, Self::Pads]),
        (msg("Tempo"), &[Self::TempoDisplay]),
        (
            msg("Tempo fader"),
            &[Self::TempoFader, Self::TempoRange, Self::TempoReset, Self::Nudge],
        ),
        (msg("Key"), &[Self::KeyShift, Self::KeySyncTap]),
        (msg("Waveform"), &[Self::Waveform]),
        (msg("Cue list"), &[Self::CueList]),
    ];

    pub fn label(self) -> Text {
        match self {
            Self::Header => tr("Deck name"),
            Self::Title => tr("Title and artist"),
            Self::Info => tr("BPM, key and time"),
            Self::Overview => tr("Overview waveform"),
            Self::SectionLabels => tr("Section labels under it"),
            Self::Cue => keep!("CUE"),
            Self::Play => tr("Play/pause"),
            Self::Sync => keep!("SYNC"),
            Self::Master => keep!("MASTER"),
            Self::Quantize => tr("Quantize (Q)"),
            Self::Vinyl => keep!("VINYL"),
            Self::Slip => keep!("SLIP"),
            Self::QueueMode => tr("CUE NEXT (SHIFT + hot cue queues it)"),
            Self::LoopInOut => tr("Loop IN / OUT / RELOOP"),
            Self::LoopResize => tr("Loop ½ / ×2"),
            Self::BeatLoops => tr("Beat loops 1 4 8 16"),
            Self::BeatJump => tr("Beat jump ◀ − + ▶"),
            Self::Gate => keep!("GATE"),
            Self::MemoryCall => keep!("◀ MEMORY ▶"),
            Self::MemorySet => tr("Memory SET / DELETE"),
            Self::PadModes => tr("Pad modes"),
            Self::PadShift => tr("Pad SHIFT"),
            Self::Pads => tr("Performance pads"),
            Self::TempoRange => tr("Tempo range"),
            Self::MasterTempo => tr("Master Tempo (MT)"),
            Self::KeyShift => tr("Key shift − +"),
            Self::KeySyncTap => tr("KEY sync and TAP"),
            Self::TempoFader => tr("Tempo fader"),
            Self::TempoDisplay => tr("BPM with − +"),
            Self::TempoReset => tr("Tempo reset"),
            Self::Nudge => tr("Nudge − +"),
            Self::GridEdit => tr("Beat grid edit"),
            Self::Waveform => tr("Waveform"),
            Self::CueList => tr("Cue list"),
        }
    }
}

/// Where a moved section goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// At an edge of another section.
    By(Section, Edge),
    /// Along an edge of the whole deck.
    Outside(Edge),
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde passes a reference")]
fn is_yes(value: &bool) -> bool {
    *value
}

fn usual_gap() -> u8 {
    6
}

/// Panes of a layout saved without any: [`DeckLayout::repair`] makes them.
fn no_panes() -> Pane {
    Pane::Column(Vec::new())
}

/// Where a deck's sections are, and the controls not shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckLayout {
    /// Controls not shown; a section with none shown takes no room.
    pub hidden: Vec<DeckElement>,
    /// Master Tempo (MT) is with the transport buttons. Layouts saved while
    /// it was in the tempo panel show it there once (see [`Self::repair`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mt_in_transport: bool,
    /// The right deck is drawn left for right.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub mirror: bool,
    /// The tempo as a white platter with a hand that turns.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub platter: bool,
    /// Buttons and pads fill the deck, instead of being at their own size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub filled: bool,
    /// Sections with their controls one on the other: CUE over Play.
    /// SHIFT, GATE and GRID: as wide as what is above them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stacked: Vec<Section>,
    /// Room between sections, in points.
    #[serde(default = "usual_gap")]
    pub gap: u8,
    #[serde(default = "no_panes")]
    pub panes: Pane,
    /// Where sections were in layouts saved before there were panes: rows,
    /// the column beside them, and the line under the deck's name.
    #[serde(default, skip_serializing, rename = "main")]
    old_rows: Vec<Vec<Section>>,
    #[serde(default, skip_serializing, rename = "side")]
    old_side: Vec<Section>,
    #[serde(default, skip_serializing, rename = "header")]
    old_header: Vec<Section>,
    #[serde(default = "yes", skip_serializing, rename = "overview_wide")]
    old_overview_wide: bool,
}

/// The controller does the loops, memory cues and key, so the screen keeps
/// what it shows best.
impl Default for DeckLayout {
    fn default() -> Self {
        use DeckElement as E;
        Self {
            hidden: vec![
                E::LoopInOut,
                E::LoopResize,
                E::BeatLoops,
                E::BeatJump,
                E::MemoryCall,
                E::MemorySet,
                E::PadShift,
                E::KeyShift,
                E::KeySyncTap,
                // The ring has the range and − +, and CUE and Play stay in
                // view under it.
                E::TempoFader,
                E::TempoRange,
                E::TempoReset,
                E::Nudge,
            ],
            ..Self::everything()
        }
    }
}

/// A view saved under a name (Layout presets): the deck elements and,
/// for presets saved since view presets exist, the rest of the view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutPreset {
    pub name: String,
    pub layout: DeckLayout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewSettings>,
    /// Switched to when a controller connects (the view before comes back
    /// when it disconnects).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<ControllerLink>,
    /// The shortcuts and the skin it brings.
    #[serde(default, skip_serializing_if = "ViewLinks::is_empty")]
    pub links: ViewLinks,
    /// What the settings remember the app's own by; empty for other ones.
    #[serde(skip)]
    pub id: &'static str,
}

/// The view before a controller's preset took over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedView {
    pub four: bool,
    pub layout: DeckLayout,
    pub view: ViewSettings,
    /// The preset it was from (see [`LayoutPreset::key`]).
    #[serde(default)]
    pub preset: String,
    /// The shortcuts and the skin then, and the ones the preset brought.
    #[serde(default)]
    pub linked: [Linked; 2],
}

/// Which controllers switch to a view preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControllerLink {
    Any,
    /// This MIDI port only.
    Port(String),
}

impl ControllerLink {
    /// How well it fits `port`: 2 its own port, 1 any controller.
    pub fn fits(&self, port: &str) -> Option<u8> {
        match self {
            Self::Port(p) if p == port => Some(2),
            Self::Port(_) => None,
            Self::Any => Some(1),
        }
    }
}

/// The preset for a controller that just connected on `port`: one linked
/// to that port before one linked to any controller.
pub fn preset_for_controller<'a>(presets: &'a [LayoutPreset], port: &str) -> Option<&'a LayoutPreset> {
    presets
        .iter()
        .filter_map(|p| Some((p.controller.as_ref()?.fits(port)?, p)))
        .max_by_key(|(fit, _)| *fit)
        .map(|(_, p)| p)
}

/// Everything in the Layout menu besides the deck elements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewSettings {
    pub vertical_waveforms: bool,
    pub deck_rows: bool,
    /// The EXPORT view with this many decks, 1 or 2; 0: not that view.
    pub export_decks: u8,
    /// Zoom, colors, grid and cue size in a line by the waveforms.
    pub show_waveform_settings: bool,
    pub show_waveforms: bool,
    pub show_mixer: bool,
    pub show_library: bool,
    pub show_fx: bool,
    pub screen_layout: crate::screen_layout::ScreenLayout,
    pub hidden_mixer_parts: Vec<crate::parts::MixerPart>,
    /// A channel's level meter is beside its knobs, not its fader.
    pub meters_by_knobs: bool,
    pub hidden_fx_parts: Vec<crate::parts::FxPart>,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            vertical_waveforms: false,
            deck_rows: false,
            export_decks: 0,
            show_waveform_settings: true,
            show_waveforms: true,
            show_mixer: true,
            show_library: true,
            show_fx: true,
            screen_layout: Default::default(),
            hidden_mixer_parts: Vec::new(),
            meters_by_knobs: false,
            hidden_fx_parts: Vec::new(),
        }
    }
}

impl ViewSettings {
    /// The same view (hidden parts in any order).
    pub fn matches(&self, other: &Self) -> bool {
        fn same<T: PartialEq>(a: &[T], b: &[T]) -> bool {
            a.len() == b.len() && a.iter().all(|x| b.contains(x))
        }
        let plain = |v: &Self| {
            (
                v.vertical_waveforms,
                v.deck_rows,
                v.export_decks > 0,
                v.show_waveform_settings,
                v.show_waveforms,
                v.show_mixer,
                v.show_library,
                v.show_fx,
                v.screen_layout.clone(),
                v.meters_by_knobs,
            )
        };
        plain(self) == plain(other)
            && same(&self.hidden_mixer_parts, &other.hidden_mixer_parts)
            && same(&self.hidden_fx_parts, &other.hidden_fx_parts)
    }
}

impl LayoutPreset {
    /// Presets that come with the app, for the deck count (`four`); the
    /// first is what a new user starts with. Four decks never show a control
    /// that two don't.
    pub fn built_in(four: bool) -> Vec<LayoutPreset> {
        let advanced = DeckLayout::advanced();
        let preset = |name: &str, layout, view| LayoutPreset {
            name: name.to_owned(),
            layout,
            view: Some(view),
            controller: None,
            links: ViewLinks::default(),
            id: "",
        };
        let mut presets = vec![
            preset(
                &tr("Simple"),
                DeckLayout::simple(),
                ViewSettings {
                    show_fx: false,
                    show_waveform_settings: false,
                    ..ViewSettings::default()
                },
            ),
            preset(
                &tr("Serato style: Stack"),
                DeckLayout::row(four),
                ViewSettings {
                    deck_rows: true,
                    show_mixer: false,
                    show_fx: false,
                    show_waveform_settings: false,
                    ..ViewSettings::default()
                },
            ),
            preset(
                &tr("Serato style: Vertical"),
                DeckLayout::platter(),
                ViewSettings {
                    vertical_waveforms: true,
                    show_mixer: false,
                    ..ViewSettings::default()
                },
            ),
            preset(
                &tr("rekordbox-like"),
                DeckLayout::classic(),
                ViewSettings {
                    show_waveform_settings: false,
                    // Only the channels and the crossfader.
                    hidden_mixer_parts: vec![
                        MixerPart::MasterLevel,
                        MixerPart::MasterMeter,
                        MixerPart::PhonesMix,
                        MixerPart::PhonesLevel,
                    ],
                    meters_by_knobs: true,
                    ..ViewSettings::default()
                },
            ),
            preset(
                &tr("Vertical with ring"),
                DeckLayout::ring(),
                ViewSettings {
                    vertical_waveforms: true,
                    show_mixer: false,
                    ..ViewSettings::default()
                },
            ),
            preset(
                &tr("Advanced"),
                advanced.clone(),
                ViewSettings { show_fx: false, ..ViewSettings::default() },
            ),
            // The controller is the mixer: waveforms between the decks, no
            // mixer on screen.
            preset(
                &tr("Vertical, mixer on the controller"),
                advanced,
                ViewSettings {
                    vertical_waveforms: true,
                    show_mixer: false,
                    ..ViewSettings::default()
                },
            ),
            preset(&tr("Everything"), DeckLayout::everything(), ViewSettings::default()),
            // Two controllers do the rest, the master too.
            preset(
                &keep!("B2B"),
                DeckLayout::back_to_back(),
                ViewSettings {
                    show_fx: false,
                    show_waveform_settings: false,
                    hidden_mixer_parts: vec![
                        MixerPart::MasterLevel,
                        MixerPart::MasterMeter,
                        MixerPart::PhonesMix,
                        MixerPart::PhonesLevel,
                    ],
                    ..ViewSettings::default()
                },
            ),
            LayoutPreset {
                links: ViewLinks { keys: Some(KeysRef::App(KeyBase::Export)), skin: None },
                ..preset(
                    &keep!("EXPORT"),
                    DeckLayout::prepare(1),
                    ViewSettings {
                        deck_rows: true,
                        export_decks: 1,
                        show_mixer: false,
                        show_fx: false,
                        show_waveform_settings: false,
                        ..ViewSettings::default()
                    },
                )
            },
        ];
        const IDS: [&str; 10] = [
            "simple", "stack", "platters", "classic", "ring", "advanced", "upright", "everything", "b2b", "export",
        ];
        for (preset, id) in presets.iter_mut().zip(IDS) {
            preset.id = id;
        }
        presets
    }

    /// What the settings remember it by; an own one goes by its name.
    pub fn key(&self) -> String {
        if self.id.is_empty() { format!("own:{}", self.name) } else { self.id.to_owned() }
    }

    /// As one of people's own.
    #[cfg(test)]
    pub fn own(self) -> Self {
        Self { id: "", ..self }
    }
}

impl LayoutPreset {
    /// The built-in presets the setup page offers, each with what it is like.
    pub fn choices(four: bool) -> Vec<(LayoutPreset, Text)> {
        let about = [
            Some(tr("What you need to mix, and nothing more.")),
            Some(tr("Decks in rows, each with its waveform beside it, and a big library. The mixer is your controller.")),
            Some(tr("Upright waveforms between two platters. The mixer is your controller.")),
            Some(tr("Effects above the decks, a mixer between the decks, and the pads, loops, CUE, Play and the BPM ring in one row.")),
            Some(tr("Upright waveforms between the decks, with the BPM ring beside the pads.")),
            Some(tr("Adds waveform settings and more deck buttons.")),
            None,
            Some(tr("Every control there is, with effects, the sampler, loops and memory cues.")),
            None,
            None,
        ];
        let offered = Self::built_in(four).into_iter().zip(about);
        offered.filter_map(|(preset, about)| Some((preset, about?))).collect()
    }
}

impl DeckLayout {
    /// Every control shown: the track, the tempo and CUE and Play beside it by
    /// the mixer, and the rest under it.
    pub fn everything() -> Self {
        use Section as S;
        Self::of_rows(
            vec![vec![S::Track], vec![S::Loop], vec![S::Jump, S::Memory], vec![S::Pads]],
            vec![S::Tempo, S::Play, S::Key],
        )
    }

    /// Every control: the overview on top, then rows with a column by the
    /// mixer, the transport under the track.
    fn of_rows(rows: Vec<Vec<Section>>, side: Vec<Section>) -> Self {
        let mut panes = from_rows(rows, side, Vec::new(), true);
        panes.keep(&mut |_| true);
        Self {
            panes,
            hidden: Vec::new(),
            mt_in_transport: true,
            mirror: true,
            platter: false,
            filled: false,
            gap: usual_gap(),
            stacked: Vec::new(),
            old_rows: Vec::new(),
            old_side: Vec::new(),
            old_header: Vec::new(),
            old_overview_wide: true,
        }
    }

    /// The "Advanced" preset: the usual deck with loops and beat jump.
    pub fn advanced() -> Self {
        let mut layout = Self::default();
        for section in [Section::Loop, Section::Jump] {
            layout.set_section_shown(section, true);
        }
        layout
    }

    /// The same layout (hidden and stacked ones in any order).
    pub fn same_as(&self, other: &Self) -> bool {
        fn sorted<T: std::fmt::Debug + Clone>(list: &[T]) -> Vec<T> {
            let mut list = list.to_vec();
            list.sort_by_cached_key(|x| format!("{x:?}"));
            list
        }
        let plain = |layout: &Self| Self {
            hidden: sorted(&layout.hidden),
            stacked: sorted(&layout.stacked),
            ..layout.clone()
        };
        plain(self) == plain(other)
    }

    /// Takes the "Advanced" preset as it is now, if this is the one from when
    /// two and four decks had different buttons, unchanged.
    pub fn renew_advanced(&mut self) {
        let mut four = Self::four_decks();
        let before = four.clone();
        for element in [DeckElement::TempoRange, DeckElement::TempoReset, DeckElement::Nudge] {
            four.set_shown(element, false);
        }
        if [Self::default(), before, four].iter().any(|old| self.same_as(old)) {
            *self = Self::advanced();
        }
    }

    /// Four decks in settings that don't say: every control on screen.
    pub fn four_decks() -> Self {
        let mut layout = Self::everything();
        // − + by the BPM instead, as rekordbox has.
        layout.set_shown(DeckElement::TempoFader, false);
        layout
    }

    /// What it takes to mix: the track, the pads, and by the mixer the
    /// tempo and CUE and Play.
    pub fn simple() -> Self {
        use {DeckElement as E, Section as S};
        let rows = vec![vec![S::Track], vec![S::Pads], vec![S::Loop, S::Jump], vec![S::Memory]];
        let mut layout = Self {
            hidden: Self::default().hidden,
            ..Self::of_rows(rows, vec![S::Tempo, S::Play, S::Key])
        };
        for element in [E::Slip, E::Vinyl, E::Gate] {
            layout.set_shown(element, false);
        }
        layout
    }

    /// [`Self::simple`] without what each DJ's own controller has: CUE and
    /// Play, the pads and the beat grid button.
    fn back_to_back() -> Self {
        use DeckElement as E;
        let mut layout = Self::simple();
        for element in [E::Cue, E::Play, E::PadModes, E::Pads, E::GridEdit] {
            layout.set_shown(element, false);
        }
        layout
    }

    /// A platter by the waveforms, the tempo fader outside, the pads between
    /// them with loops and beat jump under them.
    fn platter() -> Self {
        use {DeckElement as E, Section as S};
        let jump = Pane::Column(vec![Pane::One(S::Jump).at(200), Pane::One(S::Functions).at(100)]);
        let middle = Pane::Column(vec![
            Pane::One(S::Pads).at(200),
            Pane::row([S::Loop.into(), jump]).at(100),
            Pane::row([S::Memory.into(), S::Key.into()]).at(50),
        ]);
        let platter = Pane::Column(vec![
            Pane::Row(vec![Pane::One(S::Transport).at(100), Pane::One(S::Play).at(70)]).at(40),
            Pane::One(S::Tempo).at(300),
        ]);
        Self {
            panes: Pane::column([
                S::Track.into(),
                S::Overview.into(),
                Pane::Row(vec![Pane::One(S::Fader).at(40), middle.at(130), platter.at(120)]),
            ]),
            hidden: vec![
                E::LoopResize,
                E::MemoryCall,
                E::MemorySet,
                E::PadShift,
                E::Gate,
                E::KeyShift,
                E::KeySyncTap,
                E::Vinyl,
                E::QueueMode,
                E::TempoReset,
                E::Nudge,
            ],
            platter: true,
            filled: true,
            ..Self::everything()
        }
    }

    /// The tempo ring as the platter, CUE over Play on its left and the pads
    /// on its right; loops and beat jump under them.
    fn ring() -> Self {
        use {DeckElement as E, Section as S};
        let rows = vec![
            vec![S::Track],
            vec![S::Play, S::Tempo, S::Pads],
            vec![S::Loop, S::Jump],
            vec![S::Memory],
        ];
        Self {
            hidden: vec![
                E::LoopResize,
                E::MemoryCall,
                E::MemorySet,
                E::PadShift,
                E::KeyShift,
                E::KeySyncTap,
                E::TempoRange,
                E::TempoFader,
                E::TempoReset,
                E::Nudge,
            ],
            stacked: vec![S::Play],
            ..Self::of_rows(rows, vec![S::Key])
        }
    }

    /// The track with the sync buttons beside it, the overview under them,
    /// then in one row, towards the mixer: pads, loops over beat jump over
    /// GRID, CUE over Play, and the ring.
    fn classic() -> Self {
        use {DeckElement as E, Section as S};
        let loops = Pane::column([S::Loop.into(), S::Jump.into(), S::Functions.into()]);
        Self {
            panes: Pane::column([
                Pane::Row(vec![Pane::One(S::Track).at(300), Pane::One(S::Transport).at(100)]),
                S::Overview.into(),
                Pane::Row(vec![
                    Pane::One(S::Pads).at(300),
                    loops.at(100),
                    Pane::One(S::Play).at(60),
                    Pane::One(S::Tempo).at(120),
                ]),
                Pane::row([S::Memory.into(), S::Key.into(), S::Fader.into()]),
            ]),
            hidden: vec![
                E::LoopInOut,
                E::MemoryCall,
                E::MemorySet,
                E::PadShift,
                E::Gate,
                E::KeyShift,
                E::KeySyncTap,
                E::Vinyl,
                E::QueueMode,
                E::TempoRange,
                E::TempoFader,
                E::TempoReset,
                E::Nudge,
            ],
            stacked: vec![S::Play, S::Functions],
            ..Self::everything()
        }
    }

    /// As low as it gets, for decks in rows: the track, and a line with CUE,
    /// Play, loops and beat jump. Four rows go without the overview, so that
    /// the library keeps some room.
    fn row(four: bool) -> Self {
        use {DeckElement as E, Section as S};
        let sized = |section: S, size| Part { size: Some(size), ..Pane::One(section).at(100) };
        let line = Pane::Row(vec![sized(S::Play, 100), Pane::One(S::Loop).at(100), Pane::One(S::Jump).at(100)]);
        let more = Pane::row([S::Memory.into(), S::Key.into()]);
        let mut layout = Self {
            panes: Pane::Column(vec![
                Pane::One(S::Overview).at(100),
                sized(S::Track, 46),
                Pane::row([S::Transport.into(), S::Functions.into()]).at(100),
                line.at(100),
                Pane::row([S::Pads.into(), S::Fader.into(), S::Tempo.into()]).at(100),
                more.at(100),
            ]),
            hidden: vec![
                E::LoopInOut,
                E::LoopResize,
                E::MemoryCall,
                E::MemorySet,
                E::PadShift,
                E::PadModes,
                E::Pads,
                E::KeyShift,
                E::KeySyncTap,
                E::TempoDisplay,
                E::TempoRange,
                E::TempoFader,
                E::TempoReset,
                E::Nudge,
            ],
            ..Self::everything()
        };
        if four {
            layout.set_shown(E::Overview, false);
        }
        layout
    }

    /// For getting tracks ready, over a big library: beat jump, CUE and Play
    /// at the left; the waveform with a line of hot cues, memory cues and
    /// loops under it; the cue list at the right. Two decks are lower.
    pub fn prepare(decks: u8) -> Self {
        use {DeckElement as E, Section as S};
        let high = |pane: Pane, size| Part { size: Some(size), ..pane.at(100) };
        let (waveform, overview) = if decks == 1 { (190, 56) } else { (96, 40) };
        let line = Pane::row([S::Pads, S::Memory, S::Loop, S::Transport, S::Functions].map(Pane::from));
        let rest = Pane::row([S::Key, S::Fader, S::Tempo].map(Pane::from));
        let middle = Pane::Column(vec![
            high(S::Track.into(), 46),
            high(S::Waveform.into(), waveform),
            high(S::Overview.into(), overview),
            high(line, 50),
            rest.at(100),
        ]);
        Self {
            panes: Pane::row([Pane::column([S::Jump.into(), S::Play.into()]), middle, S::CueList.into()]),
            stacked: vec![S::Play, S::Jump],
            hidden: vec![
                E::PadModes,
                E::PadShift,
                E::Gate,
                E::Sync,
                E::Master,
                E::MasterTempo,
                E::Vinyl,
                E::Slip,
                E::QueueMode,
                E::KeyShift,
                E::KeySyncTap,
                E::TempoDisplay,
                E::TempoRange,
                E::TempoFader,
                E::TempoReset,
                E::Nudge,
            ],
            ..Self::everything()
        }
    }

    /// Shows and hides the same controls as `other`.
    pub fn show_same_as(&mut self, other: &Self) {
        for element in DeckElement::GROUPS.iter().flat_map(|(_, elements)| elements.iter().copied()) {
            if self.is_shown(element) != other.is_shown(element) {
                self.set_shown(element, other.is_shown(element));
            }
        }
    }

    /// Shows and hides the same deck buttons (the on/off ones) as `other`
    /// does now, where that differs from what it did `before`.
    pub fn follow_buttons(&mut self, before: &[DeckElement], other: &[DeckElement]) {
        for section in [Section::Transport, Section::Functions] {
            for element in section.elements() {
                let hidden = other.contains(element);
                if hidden != before.contains(element) {
                    self.set_shown(*element, !hidden);
                }
            }
        }
    }

    pub fn is_shown(&self, element: DeckElement) -> bool {
        let there = match element {
            DeckElement::Waveform => self.has(Section::Waveform),
            DeckElement::CueList => self.has(Section::CueList),
            _ => true,
        };
        there && !self.hidden.contains(&element)
    }

    /// Whether `section` has a place, also if it is hidden there.
    pub fn has(&self, section: Section) -> bool {
        self.panes.sections().contains(&section)
    }

    pub fn set_shown(&mut self, element: DeckElement, shown: bool) {
        self.hidden.retain(|e| *e != element);
        if !shown {
            self.hidden.push(element);
        }
        let new = Section::ALL.into_iter().find(|s| s.is_added() && s.elements().contains(&element));
        if let Some(section) = new.filter(|s| shown && !self.has(*s)) {
            let edge = if section == Section::Waveform { Edge::Top } else { Edge::Bottom };
            self.panes.insert_outside(section, edge);
        }
    }

    /// Shows the beat grid button if this is one of the built-in layouts that
    /// came without it once, unchanged. (Simple came without CUE NEXT too.)
    pub fn add_grid_button(&mut self, four: bool) {
        use DeckElement as E;
        let without = |layout: &Self| {
            // The button's place is new in some.
            let mut old = layout.clone();
            old.panes.remove(Section::Functions);
            old.stacked.retain(|s| *s != Section::Functions);
            old.hidden.clear();
            old
        };
        let now = without(self);
        let built_in = LayoutPreset::built_in(four).into_iter().find(|preset| {
            let added: &[E] = match preset.id {
                "simple" => &[E::GridEdit, E::QueueMode],
                "platters" | "classic" => &[E::GridEdit],
                _ => return false,
            };
            let hidden = [&preset.layout.hidden, added].concat();
            hidden.len() == self.hidden.len()
                && hidden.iter().all(|e| self.hidden.contains(e))
                && without(&preset.layout) == now
        });
        if let Some(preset) = built_in {
            *self = preset.layout;
        }
    }

    /// Whether any of a section's controls is shown.
    pub fn section_shown(&self, section: Section) -> bool {
        // The labels are only there with the waveform.
        if section == Section::Overview {
            return self.is_shown(DeckElement::Overview);
        }
        matches!(section, Section::Space(..)) || section.elements().iter().any(|e| self.is_shown(*e))
    }

    /// Makes the panes of a layout saved before there were any, drops
    /// duplicates, and puts back sections a saved layout lacks.
    pub fn repair(&mut self) {
        // MT moved from the tempo panel to the transport buttons: shown in
        // its new place, whether or not it was hidden in the old one.
        if !self.mt_in_transport {
            self.set_shown(DeckElement::MasterTempo, true);
            self.mt_in_transport = true;
        }
        let rows = std::mem::take(&mut self.old_rows);
        let side = std::mem::take(&mut self.old_side);
        let header = std::mem::take(&mut self.old_header);
        let wide = std::mem::replace(&mut self.old_overview_wide, true);
        if self.panes.is_empty() {
            self.panes = if rows.iter().all(Vec::is_empty) {
                Self::everything().panes
            } else {
                from_rows(rows, side, header, wide)
            };
        }
        let mut seen = Vec::new();
        self.panes.keep(&mut |section| {
            let new = !seen.contains(&section);
            seen.push(section);
            new
        });
        for section in Section::ALL.into_iter().filter(|s| !s.is_added() && !seen.contains(s)) {
            self.panes.insert_outside(section, Edge::Bottom);
        }
    }

    /// Moves a section, showing it if it was hidden.
    pub fn move_to(&mut self, section: Section, place: Place) {
        match place {
            Place::By(to, edge) => self.panes.insert(section, to, edge),
            Place::Outside(edge) => self.panes.insert_outside(section, edge),
        }
        if !self.section_shown(section) {
            self.set_section_shown(section, true);
        }
    }

    /// An empty space to put somewhere.
    pub fn new_space(&self) -> Section {
        let used = self.panes.sections();
        let free = (0..u8::MAX).find(|id| !used.iter().any(|s| matches!(s, Section::Space(i, _) if i == id)));
        Section::Space(free.unwrap_or(u8::MAX), 150)
    }

    /// Hides (or shows again) all of a section's controls.
    pub fn set_section_shown(&mut self, section: Section, shown: bool) {
        if matches!(section, Section::Space(..)) && !shown {
            self.panes.remove(section);
        }
        for &element in section.elements() {
            self.set_shown(element, shown);
        }
    }
}

/// The panes of a layout of rows with a column beside them.
/// (`wide`: the overview across all of it, on top).
fn from_rows(rows: Vec<Vec<Section>>, side: Vec<Section>, header: Vec<Section>, wide: bool) -> Pane {
    use Section as S;
    // The overview was in the track's section, the fader in the tempo's.
    let one = |section| match section {
        S::Track if !wide => Pane::column([S::Track.into(), S::Overview.into()]),
        S::Tempo => Pane::row([S::Fader.into(), S::Tempo.into()]),
        other => Pane::One(other),
    };
    // Saved before the line under the name was: its buttons were in rows.
    let header = if header.is_empty() { vec![S::Transport, S::Functions] } else { header };
    let rows = rows.into_iter().map(|row| row.into_iter().filter(|s| !header.contains(s)).collect());
    let rows: Vec<Vec<S>> = rows.filter(|row: &Vec<S>| !row.is_empty()).collect();
    let (top, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.contains(&S::Track));
    let row = |row: Vec<S>| Pane::row(row.into_iter().map(one));
    // The transport has the most buttons.
    let share = |s: &S| if *s == S::Transport { 250 } else { 100 };
    let header = Pane::Row(header.iter().map(|s| Pane::One(*s).at(share(s))).collect());
    let main = Pane::column(std::iter::once(header).chain(rest.into_iter().map(row)));
    // The tempo stands beside the title too, not only beside the buttons.
    let main = Pane::column(top.into_iter().map(row).chain([main]));
    let body = if side.is_empty() {
        main
    } else {
        Pane::Row(vec![main.at(250), Pane::column(side.into_iter().map(one)).at(60)])
    };
    if wide { Pane::column([S::Overview.into(), body]) } else { body }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cue list can be added to any layout; ones without it stay as they
    /// are.
    #[test]
    fn the_cue_list_is_there_once_added() {
        let mut layout = DeckLayout::simple();
        layout.repair();
        assert_eq!(layout, DeckLayout::simple());
        assert!(!layout.is_shown(DeckElement::CueList));
        layout.set_shown(DeckElement::CueList, true);
        assert!(layout.section_shown(Section::CueList));
        layout.set_shown(DeckElement::CueList, false);
        assert!(!layout.section_shown(Section::CueList) && layout.has(Section::CueList));
        let export = DeckLayout::prepare(1);
        assert!(export.is_shown(DeckElement::CueList) && export.is_shown(DeckElement::Waveform));
    }

    #[test]
    fn simple_has_cue_next_and_the_beat_grid() {
        let simple = DeckLayout::simple();
        assert!(simple.is_shown(DeckElement::QueueMode) && simple.is_shown(DeckElement::GridEdit));
    }

    /// A button switched on or off is so with 2 and with 4 decks; the rest
    /// of the other layout stays.
    #[test]
    fn buttons_are_switched_in_both_layouts() {
        use DeckElement as E;
        let (mut two, mut four) = (DeckLayout::simple(), DeckLayout::simple());
        two.set_shown(E::QueueMode, false);
        four.set_shown(E::QueueMode, false);
        four.set_shown(E::Vinyl, true);
        let before = two.hidden.clone();
        two.set_shown(E::QueueMode, true);
        two.set_shown(E::Sync, false);
        two.set_shown(E::BeatLoops, true);
        four.follow_buttons(&before, &two.hidden);
        assert!(four.is_shown(E::QueueMode) && !four.is_shown(E::Sync));
        assert!(four.is_shown(E::Vinyl) && !four.is_shown(E::Slip), "not touched");
        assert!(!four.is_shown(E::BeatLoops), "four decks have less room for these");
    }

    /// MT, hidden while it was in the tempo panel, shows with the transport
    /// buttons once; hidden there later, it stays hidden.
    #[test]
    fn master_tempo_moves_to_the_transport_buttons() {
        let mut old: DeckLayout = toml::from_str("hidden = [\"MasterTempo\"]").unwrap();
        old.repair();
        assert!(old.is_shown(DeckElement::MasterTempo) && old.mt_in_transport);
        assert!(Section::Transport.elements().contains(&DeckElement::MasterTempo));
        old.set_shown(DeckElement::MasterTempo, false);
        let mut again: DeckLayout = toml::from_str(&toml::to_string(&old).unwrap()).unwrap();
        again.repair();
        assert!(!again.is_shown(DeckElement::MasterTempo));
    }

    #[test]
    fn controller_presets_prefer_their_own_port() {
        let preset = |name: &str, controller| LayoutPreset {
            name: name.into(),
            layout: DeckLayout::default(),
            view: None,
            controller,
            links: ViewLinks::default(),
            id: "",
        };
        let presets = vec![
            preset("plain", None),
            preset("any", Some(ControllerLink::Any)),
            preset("grv6", Some(ControllerLink::Port("DDJ-GRV6".into()))),
        ];
        assert_eq!(preset_for_controller(&presets, "DDJ-GRV6").unwrap().name, "grv6");
        assert_eq!(preset_for_controller(&presets, "Other").unwrap().name, "any");
        assert!(preset_for_controller(&presets[..1], "DDJ-GRV6").is_none());
    }

    /// The Layout menu's groups are the decks' sections.
    #[test]
    fn groups_are_sections() {
        for (_, elements) in DeckElement::GROUPS {
            let section = Section::ALL.into_iter().find(|s| s.elements().contains(&elements[0]));
            let own: Vec<DeckElement> = section.unwrap().elements().to_vec();
            assert!(elements.iter().all(|e| own.contains(e)) && own.len() == elements.len(), "{elements:?}");
        }
    }

    #[test]
    fn groups_hold_every_element_once() {
        let grouped: Vec<DeckElement> =
            DeckElement::GROUPS.iter().flat_map(|(_, e)| e.iter().copied()).collect();
        assert_eq!(grouped.len(), DeckElement::ALL.len());
        assert!(DeckElement::ALL.iter().all(|e| grouped.contains(e)));
    }

    #[test]
    fn four_decks_show_everything() {
        let four = DeckLayout::four_decks();
        let extra = [DeckElement::TempoFader, DeckElement::Waveform, DeckElement::CueList];
        assert!(DeckElement::ALL.iter().all(|e| extra.contains(e) != four.is_shown(*e)));
        assert!(!DeckLayout::default().is_shown(DeckElement::MemoryCall));
    }

    #[test]
    fn sections_hold_every_element_once() {
        let all: Vec<DeckElement> = Section::ALL.iter().flat_map(|s| s.elements().iter().copied()).collect();
        assert_eq!(all.len(), DeckElement::ALL.len());
        assert!(DeckElement::ALL.iter().all(|e| all.contains(e)));
    }

    #[test]
    fn default_has_every_section_once() {
        let mut layout = DeckLayout::default();
        let before = layout.clone();
        layout.repair();
        assert_eq!(layout, before);
    }

    #[test]
    fn moving_sections() {
        use Section as S;
        let mut layout = DeckLayout::simple();
        assert!(!layout.section_shown(S::Loop));
        layout.move_to(S::Loop, Place::By(S::Pads, Edge::Top));
        assert!(layout.section_shown(S::Loop));
        let order = layout.panes.sections();
        let at = |s| order.iter().position(|o| *o == s).unwrap();
        assert_eq!(at(S::Loop) + 1, at(S::Pads));
        layout.move_to(S::Jump, Place::Outside(Edge::Bottom));
        assert_eq!(layout.panes.sections().last(), Some(&S::Jump));
        assert_eq!(layout.panes.sections().len(), S::ALL.iter().filter(|s| !s.is_added()).count());
        layout.move_to(S::CueList, Place::By(S::Pads, Edge::Right));
        assert!(layout.section_shown(S::CueList));
        layout.set_section_shown(S::Pads, false);
        assert!(!layout.section_shown(S::Pads));
    }

    #[test]
    fn repair_puts_back_missing_sections() {
        use Section as S;
        let mut layout = DeckLayout {
            panes: Pane::row([S::Loop.into(), S::Loop.into()]),
            ..DeckLayout::everything()
        };
        layout.repair();
        let mut all = layout.panes.sections();
        assert_eq!(all[0], S::Loop);
        all.sort_by_key(|s| S::ALL.iter().position(|o| o == s));
        assert!(all.iter().eq(S::ALL.iter().filter(|s| !s.is_added())));
    }

    /// Layouts saved as rows with a column beside them keep their order.
    #[test]
    fn old_layouts_become_panes() {
        use Section as S;
        let saved = r#"{"main":[["Track"],["Loop"],["Jump","Memory"],["Pads"]],"side":["Tempo","Play","Key"],"header":["Transport","Functions"],"header_right":true,"stretch":[["Pads",120,100]],"hidden":["Slip"]}"#;
        let mut layout: DeckLayout = serde_json::from_str(saved).unwrap();
        layout.repair();
        assert_eq!(
            layout.panes.sections(),
            [
                S::Overview,
                S::Track,
                S::Transport,
                S::Functions,
                S::Loop,
                S::Jump,
                S::Memory,
                S::Pads,
                S::Fader,
                S::Tempo,
                S::Play,
                S::Key
            ]
        );
        assert!(!layout.is_shown(DeckElement::Slip));
        let mut again: DeckLayout = toml::from_str(&toml::to_string(&layout).unwrap()).unwrap();
        again.repair();
        assert_eq!(again, layout);
        // Hardly anything saved: the usual one.
        let mut bare: DeckLayout = toml::from_str("hidden = []").unwrap();
        bare.repair();
        assert_eq!(bare.panes, DeckLayout::everything().panes);
    }

    #[test]
    fn four_decks_never_show_more_than_two() {
        for (two, four) in LayoutPreset::built_in(false).iter().zip(LayoutPreset::built_in(true)) {
            for (_, elements) in DeckElement::GROUPS {
                for e in elements.iter().filter(|e| four.layout.is_shown(**e)) {
                    assert!(two.layout.is_shown(*e), "{}: {e:?}", two.name);
                }
            }
        }
    }

    #[test]
    fn every_built_in_layout_has_the_beat_grid_button() {
        for four in [false, true] {
            for preset in LayoutPreset::built_in(four).iter().filter(|p| p.id != "b2b") {
                assert!(preset.layout.is_shown(DeckElement::GridEdit), "{}", preset.name);
            }
        }
        assert!(DeckLayout::prepare(2).is_shown(DeckElement::GridEdit));
    }

    /// Those in use from before they had it get it, but not where people
    /// changed something, or hid it in one that always had it.
    #[test]
    fn built_in_layouts_in_use_get_the_beat_grid_button() {
        use {DeckElement as E, Section as S};
        let mut platter = DeckLayout::platter();
        let middle = Pane::Column(vec![
            Pane::One(S::Pads).at(200),
            Pane::row([S::Loop.into(), S::Jump.into()]).at(100),
            Pane::row([S::Functions.into(), S::Memory.into(), S::Key.into()]).at(50),
        ]);
        let wheel = Pane::Column(vec![
            Pane::Row(vec![Pane::One(S::Transport).at(100), Pane::One(S::Play).at(70)]).at(40),
            Pane::One(S::Tempo).at(300),
        ]);
        platter.panes = Pane::column([
            S::Track.into(),
            S::Overview.into(),
            Pane::Row(vec![Pane::One(S::Fader).at(40), middle.at(130), wheel.at(120)]),
        ]);
        let mut classic = DeckLayout::classic();
        classic.panes = Pane::column([
            Pane::Row(vec![Pane::One(S::Track).at(300), Pane::One(S::Transport).at(100)]),
            S::Overview.into(),
            Pane::Row(vec![
                Pane::One(S::Pads).at(300),
                Pane::column([S::Loop.into(), S::Jump.into()]).at(100),
                Pane::One(S::Play).at(60),
                Pane::One(S::Tempo).at(120),
            ]),
            Pane::row([S::Functions.into(), S::Memory.into(), S::Key.into(), S::Fader.into()]),
        ]);
        classic.stacked = vec![S::Play];
        for (mut old, new) in [(platter, DeckLayout::platter()), (classic, DeckLayout::classic())] {
            old.set_shown(E::GridEdit, false);
            let mut own = old.clone();
            own.set_shown(E::Pads, false);
            old.add_grid_button(false);
            own.add_grid_button(false);
            assert_eq!(old, new);
            assert!(!own.is_shown(E::GridEdit));
        }
        let mut simple = DeckLayout::simple();
        simple.set_shown(E::GridEdit, false);
        simple.add_grid_button(false);
        assert!(!simple.is_shown(E::GridEdit));
        // As it came at first.
        simple.set_shown(E::QueueMode, false);
        simple.add_grid_button(false);
        assert_eq!(simple, DeckLayout::simple());
    }

    /// A built-in preset is a whole layout: loading it from the config
    /// changes nothing, so the menu still shows it as the one chosen.
    #[test]
    fn built_in_presets_need_no_repair() {
        for preset in [false, true].into_iter().flat_map(LayoutPreset::built_in) {
            let mut repaired = preset.layout.clone();
            repaired.repair();
            assert_eq!(repaired, preset.layout, "{}", preset.name);
        }
    }
}
