//! Which deck controls are shown, and where: rows in the main area of a
//! deck and a column beside it. Saved in the config; edited from the View
//! menu and by dragging in layout-editing mode.

use crate::lang::{msg, tr};
use serde::{Deserialize, Serialize};

/// A section of a deck's controls: drawn as one panel, moved as one in
/// the layout editor; its controls can be hidden one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Section {
    /// Name, title, info, overview: not in a panel.
    Track,
    /// CUE and Play: side by side, or one on the other ([`DeckLayout::stacked`]).
    Play,
    Transport,
    /// SHIFT, GATE and GRID (next to the transport by default).
    Functions,
    Loop,
    Jump,
    Memory,
    Pads,
    Tempo,
    Key,
}

impl Section {
    pub const ALL: [Section; 10] = [
        Self::Track,
        Self::Play,
        Self::Transport,
        Self::Functions,
        Self::Loop,
        Self::Jump,
        Self::Memory,
        Self::Pads,
        Self::Tempo,
        Self::Key,
    ];

    /// The name on its panel ("" for none).
    pub fn title(self) -> &'static str {
        match self {
            Self::Track | Self::Play | Self::Transport | Self::Functions | Self::Pads => "",
            Self::Loop => "LOOP",
            Self::Jump => "BEAT JUMP",
            Self::Memory => "MEMORY",
            Self::Tempo => "TEMPO",
            Self::Key => "KEY",
        }
    }

    /// Its name in menus.
    pub fn label(self) -> &'static str {
        match self {
            Self::Track => tr("Track info"),
            Self::Play => tr("CUE / Play"),
            Self::Transport => tr("Transport"),
            Self::Functions => "SHIFT / GATE / GRID",
            Self::Loop => tr("Loop"),
            Self::Jump => tr("Beat jump"),
            Self::Memory => tr("Memory"),
            Self::Pads => tr("Pads"),
            Self::Tempo => tr("Tempo"),
            Self::Key => tr("Key"),
        }
    }

    /// Its controls, line by line, as they are arranged in it.
    pub fn lines(self) -> &'static [&'static [DeckElement]] {
        use DeckElement as E;
        match self {
            Self::Track => &[&[E::Header], &[E::Title], &[E::Info], &[E::Overview]],
            Self::Play => &[&[E::Cue, E::Play]],
            Self::Transport => &[&[
                E::Sync,
                E::Master,
                E::Quantize,
                E::MasterTempo,
                E::Vinyl,
                E::Slip,
                E::QueueMode,
            ]],
            Self::Loop => &[&[E::LoopInOut, E::LoopResize, E::BeatLoops]],
            Self::Jump => &[&[E::BeatJump]],
            Self::Memory => &[&[E::MemoryCall, E::MemorySet]],
            Self::Functions => &[&[E::PadShift, E::Gate, E::GridEdit]],
            Self::Pads => &[&[E::PadModes], &[E::Pads]],
            Self::Tempo => &[
                &[E::TempoDisplay],
                &[E::TempoRange],
                &[E::TempoFader],
                &[E::TempoReset],
                &[E::Nudge],
            ],
            Self::Key => &[&[E::KeyShift], &[E::KeySyncTap]],
        }
    }

    /// A column of buttons as wide as the side column, wherever it is.
    pub fn narrow(self) -> bool {
        matches!(self, Self::Tempo | Self::Key)
    }

    /// Whether it can go in the track info's top line, by EJECT (a row of
    /// small buttons).
    pub fn fits_header(self) -> bool {
        matches!(self, Self::Transport | Self::Functions)
    }

    /// Whether its size can be changed (its edges while editing the
    /// layout): not the track info, which is text and the overview.
    pub fn resizable(self) -> bool {
        self != Self::Track
    }

    /// Whether it is round buttons (CUE, Play): sized the same both ways,
    /// by its corner rather than its edges.
    pub fn round(self) -> bool {
        self == Self::Play
    }

    /// Whether it can be drawn one on the other instead of side by side.
    pub fn can_stack(self) -> bool {
        self == Self::Play
    }

    pub fn elements(self) -> impl Iterator<Item = DeckElement> {
        self.lines().iter().flat_map(|line| line.iter().copied())
    }
}

/// One piece of a deck's controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeckElement {
    Header,
    Title,
    Info,
    Overview,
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
}

impl DeckElement {
    #[cfg(test)]
    pub const ALL: [DeckElement; 31] = [
        Self::Header,
        Self::Title,
        Self::Info,
        Self::Overview,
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
    ];

    /// Groups for the View menu, as the decks' sections: (name, elements).
    pub const GROUPS: [(&'static str, &'static [DeckElement]); 10] = [
        (msg("Track info"), &[Self::Header, Self::Title, Self::Info, Self::Overview]),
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
        ("SHIFT / GATE / GRID", &[Self::PadShift, Self::Gate, Self::GridEdit]),
        (msg("Pads"), &[Self::PadModes, Self::Pads]),
        (
            msg("Tempo"),
            &[
                Self::TempoDisplay,
                Self::TempoRange,
                Self::TempoFader,
                Self::TempoReset,
                Self::Nudge,
            ],
        ),
        (msg("Key"), &[Self::KeyShift, Self::KeySyncTap]),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Header => tr("Deck name"),
            Self::Title => tr("Title and artist"),
            Self::Info => tr("BPM, key and time"),
            Self::Overview => tr("Overview waveform"),
            Self::Cue => "CUE",
            Self::Play => tr("Play/pause"),
            Self::Sync => "SYNC",
            Self::Master => "MASTER",
            Self::Quantize => tr("Quantize (Q)"),
            Self::Vinyl => "VINYL",
            Self::Slip => "SLIP",
            Self::QueueMode => tr("QUEUE (SHIFT + hot cue queues it)"),
            Self::LoopInOut => tr("Loop IN / OUT / RELOOP"),
            Self::LoopResize => tr("Loop ½ / ×2"),
            Self::BeatLoops => tr("Beat loops 1 4 8 16"),
            Self::BeatJump => tr("Beat jump ◀ − + ▶"),
            Self::Gate => "GATE",
            Self::MemoryCall => "◀ MEMORY ▶",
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
        }
    }
}

/// Where a moved section goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In front of (or, with `after`, behind) another section.
    Next { to: Section, after: bool },
    /// At the end of a main-area row.
    RowEnd(usize),
    /// On a new row at the bottom of the main area.
    NewRow,
    /// At the bottom of the side column.
    SideEnd,
    /// In the track info's top line, by EJECT (only sections that
    /// [`Section::fits_header`]).
    Header,
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde passes a reference")]
fn is_yes(value: &bool) -> bool {
    *value
}

/// Where a deck's sections are, and the controls not shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckLayout {
    /// Rows of the main area, top to bottom: sections side by side.
    pub main: Vec<Vec<Section>>,
    /// The column beside it (tempo and key by default).
    pub side: Vec<Section>,
    /// On a line of their own under the deck's name, above the title
    /// (transport and SHIFT / GATE / GRID by default; layouts saved before
    /// take them there too).
    pub header: Vec<Section>,
    /// That line's buttons against its right side (else its left; mirrored
    /// on a right deck).
    pub header_right: bool,
    /// Sections drawn wider or narrower, taller or shorter (percent across,
    /// percent down; 100 when not listed), set by dragging their right or
    /// bottom edge while editing the layout.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stretch: Vec<(Section, u16, u16)>,
    /// Controls not shown; a section with none shown is not drawn.
    pub hidden: Vec<DeckElement>,
    /// Sections drawn one on the other (CUE over Play) rather than side by
    /// side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stacked: Vec<Section>,
    /// The overview waveform (with its section labels) on a line of its own
    /// on top of the deck, as wide as the whole deck, side column included
    /// (the default, also for layouts saved before it could be chosen).
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub overview_wide: bool,
    /// Master Tempo (MT) is with the transport buttons. Layouts saved while
    /// it was in the tempo panel show it there once (see [`Self::repair`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mt_in_transport: bool,
}

/// The "Default" preset: the controller does the transport, loops, memory
/// cues and key, so the screen keeps what it shows best.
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
                E::TempoFader,
            ],
            ..Self::everything()
        }
    }
}

/// A view saved under a name (View → View presets): the deck elements and,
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
}

/// The view before a controller's preset took over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedView {
    pub four: bool,
    pub layout: DeckLayout,
    pub view: ViewSettings,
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

/// Everything in the View menu besides the deck elements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewSettings {
    pub vertical_waveforms: bool,
    pub show_waveforms: bool,
    pub show_mixer: bool,
    pub show_library: bool,
    pub show_fx: bool,
    pub screen_layout: crate::screen_layout::ScreenLayout,
    pub hidden_mixer_parts: Vec<crate::parts::MixerPart>,
    pub hidden_fx_parts: Vec<crate::parts::FxPart>,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            vertical_waveforms: false,
            show_waveforms: true,
            show_mixer: true,
            show_library: true,
            show_fx: true,
            screen_layout: Default::default(),
            hidden_mixer_parts: Vec::new(),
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
                v.show_waveforms,
                v.show_mixer,
                v.show_library,
                v.show_fx,
                v.screen_layout.clone(),
            )
        };
        plain(self) == plain(other)
            && same(&self.hidden_mixer_parts, &other.hidden_mixer_parts)
            && same(&self.hidden_fx_parts, &other.hidden_fx_parts)
    }
}

impl LayoutPreset {
    /// Presets that come with the app; "Default" is the one for the deck
    /// count (`four`).
    pub fn built_in(four: bool) -> Vec<LayoutPreset> {
        let default = if four { DeckLayout::four_decks() } else { DeckLayout::default() };
        let preset = |name: &str, layout, view| LayoutPreset {
            name: name.to_owned(),
            layout,
            view: Some(view),
            controller: None,
        };
        vec![
            preset(tr("Default"), default.clone(), ViewSettings::default()),
            preset(tr("Everything"), DeckLayout::everything(), ViewSettings::default()),
            // The controller is the mixer: waveforms between the decks, no
            // mixer on screen.
            preset(
                tr("Vertical, mixer on the controller"),
                default,
                ViewSettings {
                    vertical_waveforms: true,
                    show_mixer: false,
                    ..ViewSettings::default()
                },
            ),
        ]
    }
}

impl DeckLayout {
    /// Every control shown.
    pub fn everything() -> Self {
        use Section as S;
        Self {
            main: vec![
                vec![S::Track],
                vec![S::Play],
                vec![S::Loop],
                vec![S::Jump, S::Memory],
                vec![S::Pads],
            ],
            side: vec![S::Tempo, S::Key],
            header: vec![S::Transport, S::Functions],
            header_right: true,
            stretch: Vec::new(),
            hidden: Vec::new(),
            stacked: Vec::new(),
            overview_wide: true,
            mt_in_transport: true,
        }
    }

    /// The four-deck default: every control on screen (loops, beat jump,
    /// the pads' ◀ ▶, key, tempo fader…), since four decks are more than a
    /// two-deck controller has buttons for.
    pub fn four_decks() -> Self {
        let mut layout = Self::everything();
        // − + by the BPM instead, as rekordbox has.
        layout.set_shown(DeckElement::TempoFader, false);
        layout
    }

    pub fn is_shown(&self, element: DeckElement) -> bool {
        !self.hidden.contains(&element)
    }

    pub fn set_shown(&mut self, element: DeckElement, shown: bool) {
        self.hidden.retain(|e| *e != element);
        if !shown {
            self.hidden.push(element);
        }
    }

    /// Whether any of a section's controls is shown.
    pub fn section_shown(&self, section: Section) -> bool {
        section.elements().any(|e| self.is_shown(e))
    }

    /// Drops duplicates and empty rows, and puts back sections a saved
    /// layout lacks (where the full layout has them).
    pub fn repair(&mut self) {
        // MT moved from the tempo panel to the transport buttons: shown in
        // its new place, whether or not it was hidden in the old one.
        if !self.mt_in_transport {
            self.set_shown(DeckElement::MasterTempo, true);
            self.mt_in_transport = true;
        }
        let mut seen = Vec::new();
        self.header.retain(|s| {
            let new = s.fits_header() && !seen.contains(s);
            seen.push(*s);
            new
        });
        for row in &mut self.main {
            row.retain(|s| {
                let new = !seen.contains(s);
                seen.push(*s);
                new
            });
        }
        self.side.retain(|s| {
            let new = !seen.contains(s);
            seen.push(*s);
            new
        });
        self.main.retain(|row| !row.is_empty());
        let everything = Self::everything();
        for section in Section::ALL.into_iter().filter(|s| !seen.contains(s)) {
            if everything.header.contains(&section) {
                self.header.push(section);
                continue;
            }
            if everything.side.contains(&section) {
                self.side.push(section);
                continue;
            }
            // Next to a neighbour it has in the full layout, else on a row
            // of its own.
            let row = everything.main.iter().find(|row| row.contains(&section));
            let placed = row.and_then(|row| {
                let at = row.iter().position(|s| *s == section)?;
                row.iter().enumerate().filter(|(i, _)| *i != at).find_map(|(i, neighbour)| {
                    let r = self.main.iter().position(|r| r.contains(neighbour))?;
                    let k = self.main[r].iter().position(|s| s == neighbour)?;
                    Some((r, if i < at { k + 1 } else { k }))
                })
            });
            match placed {
                Some((r, k)) => self.main[r].insert(k, section),
                None => self.main.push(vec![section]),
            }
        }
    }

    fn remove(&mut self, section: Section) {
        for row in &mut self.main {
            row.retain(|s| *s != section);
        }
        self.side.retain(|s| *s != section);
        self.header.retain(|s| *s != section);
    }

    /// Moves a section.
    pub fn move_to(&mut self, section: Section, place: Place) {
        if matches!(place, Place::Next { to, .. } if to == section)
            || place == Place::Header && !section.fits_header()
        {
            return;
        }
        // Emptied rows are dropped only at the end, so row numbers hold.
        self.remove(section);
        match place {
            Place::Next { to, after } => {
                let offset = usize::from(after);
                if let Some(row) = self.main.iter_mut().find(|r| r.contains(&to)) {
                    let at = row.iter().position(|s| *s == to).unwrap_or(0) + offset;
                    row.insert(at, section);
                } else if let Some(at) = self.side.iter().position(|s| *s == to) {
                    self.side.insert(at + offset, section);
                } else if let Some(at) = self.header.iter().position(|s| *s == to) {
                    // Only what fits there; others go on a row of their own.
                    if section.fits_header() {
                        self.header.insert(at + offset, section);
                    } else {
                        self.main.push(vec![section]);
                    }
                } else {
                    self.main.push(vec![section]);
                }
            }
            Place::RowEnd(row) if row < self.main.len() => self.main[row].push(section),
            Place::RowEnd(_) | Place::NewRow => self.main.push(vec![section]),
            Place::SideEnd => self.side.push(section),
            Place::Header => self.header.push(section),
        }
        self.main.retain(|row| !row.is_empty());
    }

    /// A section's size across and down (1.0 as usual).
    pub fn size(&self, section: Section) -> (f32, f32) {
        self.stretch
            .iter()
            .find(|s| s.0 == section)
            .map_or((1.0, 1.0), |s| (f32::from(s.1) / 100.0, f32::from(s.2) / 100.0))
    }

    /// Sets a section's size across and down (each 0.5–2.0; 1.0 both ways
    /// forgets it).
    pub fn set_size(&mut self, section: Section, (x, y): (f32, f32)) {
        self.stretch.retain(|s| s.0 != section);
        let percent = |v: f32| (v.clamp(0.5, 2.0) * 100.0).round() as u16;
        let (x, y) = (percent(x), percent(y));
        if (x, y) != (100, 100) {
            self.stretch.push((section, x, y));
        }
    }

    pub fn is_stacked(&self, section: Section) -> bool {
        self.stacked.contains(&section)
    }

    pub fn set_stacked(&mut self, section: Section, stacked: bool) {
        self.stacked.retain(|s| *s != section);
        if stacked {
            self.stacked.push(section);
        }
    }

    /// Hides (or shows again) all of a section's controls.
    pub fn set_section_shown(&mut self, section: Section, shown: bool) {
        for element in section.elements() {
            self.set_shown(element, shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The overview goes across the top of the deck unless turned off, also
    /// in layouts saved before that could be chosen; turned off, it stays.
    /// MT, hidden while it was in the tempo panel, shows with the transport
    /// buttons once; hidden there later, it stays hidden.
    #[test]
    fn master_tempo_moves_to_the_transport_buttons() {
        let mut old: DeckLayout = toml::from_str("hidden = [\"MasterTempo\"]").unwrap();
        old.repair();
        assert!(old.is_shown(DeckElement::MasterTempo) && old.mt_in_transport);
        assert!(Section::Transport.lines()[0].contains(&DeckElement::MasterTempo));
        old.set_shown(DeckElement::MasterTempo, false);
        let mut again: DeckLayout = toml::from_str(&toml::to_string(&old).unwrap()).unwrap();
        again.repair();
        assert!(!again.is_shown(DeckElement::MasterTempo));
    }

    #[test]
    fn the_overview_is_wide_unless_turned_off() {
        assert!(DeckLayout::default().overview_wide && DeckLayout::four_decks().overview_wide);
        let saved_before: DeckLayout = toml::from_str("header_right = true").unwrap();
        assert!(saved_before.overview_wide);
        let off = DeckLayout { overview_wide: false, ..DeckLayout::default() };
        let back: DeckLayout = toml::from_str(&toml::to_string(&off).unwrap()).unwrap();
        assert!(!back.overview_wide);
        let on = toml::to_string(&DeckLayout::default()).unwrap();
        assert!(!on.contains("overview_wide"), "the default isn't written");
    }

    #[test]
    fn controller_presets_prefer_their_own_port() {
        let preset = |name: &str, controller| LayoutPreset {
            name: name.into(),
            layout: DeckLayout::default(),
            view: None,
            controller,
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

    /// The View menu's groups are the decks' sections.
    #[test]
    fn groups_are_sections() {
        for (_, elements) in DeckElement::GROUPS {
            let section = Section::ALL.into_iter().find(|s| s.elements().any(|e| e == elements[0]));
            let own: Vec<DeckElement> = section.unwrap().elements().collect();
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
    fn four_deck_default_shows_everything() {
        let four = DeckLayout::four_decks();
        assert!(DeckElement::ALL.iter().all(|e| *e == DeckElement::TempoFader || four.is_shown(*e)));
        assert!(!DeckLayout::default().is_shown(DeckElement::MemoryCall));
        let default = |four| LayoutPreset::built_in(four).remove(0).layout;
        assert_eq!(default(true), four);
        assert_eq!(default(false), DeckLayout::default());
    }

    #[test]
    fn sections_hold_every_element_once() {
        let all: Vec<DeckElement> = Section::ALL.iter().flat_map(|s| s.elements()).collect();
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
        let mut layout = DeckLayout::everything();
        layout.move_to(S::Memory, Place::Next { to: S::Loop, after: true });
        assert_eq!(layout.main[2], vec![S::Loop, S::Memory]);
        assert_eq!(layout.main[3], vec![S::Jump]);
        layout.move_to(S::Tempo, Place::NewRow);
        assert_eq!(layout.main.last().unwrap(), &vec![S::Tempo]);
        assert_eq!(layout.side, vec![S::Key]);
        // A row left empty goes.
        layout.move_to(S::Jump, Place::SideEnd);
        assert!(!layout.main.iter().any(|r| r.is_empty()));
        assert_eq!(layout.side.last(), Some(&S::Jump));
        layout.set_section_shown(S::Pads, false);
        assert!(!layout.section_shown(S::Pads));
    }

    #[test]
    fn repair_puts_back_missing_sections() {
        use Section as S;
        let mut layout = DeckLayout {
            main: vec![vec![S::Loop, S::Loop]],
            side: vec![],
            header: vec![],
            header_right: true,
            stretch: vec![],
            hidden: vec![],
            stacked: vec![],
            overview_wide: true,
            mt_in_transport: true,
        };
        layout.repair();
        assert_eq!(layout.main[0], vec![S::Loop]);
        let all: usize =
            layout.main.iter().map(Vec::len).sum::<usize>() + layout.side.len() + layout.header.len();
        assert_eq!(all, Section::ALL.len());
        assert!(layout.side.contains(&S::Tempo));
        // One the full layout has by another goes back next to it.
        let mut layout = DeckLayout::everything();
        layout.remove(S::Memory);
        layout.repair();
        assert_eq!(layout.main[3], vec![S::Jump, S::Memory]);
    }

    /// Transport and SHIFT / GATE / GRID go by EJECT by default (layouts
    /// saved before too); only they can go there, and they can leave.
    #[test]
    fn the_header_takes_the_transport() {
        use Section as S;
        assert_eq!(DeckLayout::default().header, vec![S::Transport, S::Functions]);
        // Saved before the header was: theirs come off the rows.
        let saved = r#"{"main":[["Track"],["Play","Transport","Functions"],["Loop"],["Jump","Memory"],["Pads"]],"side":["Tempo","Key"],"hidden":[]}"#;
        let mut layout: DeckLayout = serde_json::from_str(saved).unwrap();
        layout.repair();
        assert_eq!(layout.header, vec![S::Transport, S::Functions]);
        assert_eq!(layout.main[1], vec![S::Play]);
        // Nothing else goes there.
        layout.move_to(S::Loop, Place::Header);
        assert!(!layout.header.contains(&S::Loop));
        layout.move_to(S::Loop, Place::Next { to: S::Transport, after: true });
        assert!(!layout.header.contains(&S::Loop));
        // Moved away, and back.
        layout.move_to(S::Transport, Place::NewRow);
        assert_eq!(layout.header, vec![S::Functions]);
        assert_eq!(layout.main.last().unwrap(), &vec![S::Transport]);
        layout.move_to(S::Transport, Place::Header);
        assert_eq!(layout.header, vec![S::Functions, S::Transport]);
        // Saved moved away, it stays away.
        layout.move_to(S::Functions, Place::SideEnd);
        let mut again: DeckLayout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        again.repair();
        assert_eq!(again.header, vec![S::Transport]);
    }

    /// A section's size: kept in percent, within 50–200 %, 100 % forgotten.
    #[test]
    fn section_sizes() {
        use Section as S;
        let mut layout = DeckLayout::default();
        assert_eq!(layout.size(S::Pads), (1.0, 1.0));
        layout.set_size(S::Pads, (1.25, 1.0));
        layout.set_size(S::Tempo, (9.0, 0.1));
        assert_eq!(layout.size(S::Pads), (1.25, 1.0));
        assert_eq!(layout.size(S::Tempo), (2.0, 0.5));
        layout.set_size(S::Pads, (1.0, 1.0));
        assert_eq!(layout.stretch, vec![(S::Tempo, 200, 50)]);
        let again: DeckLayout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(again.size(S::Tempo), (2.0, 0.5));
    }
}
