//! Mixing from the computer keyboard, with the keys of rekordbox's
//! "Performance 1" preset: left hand for the left deck, right hand for the
//! right one; or with one hand, for getting tracks ready (EXPORT). Keys go
//! by position, so the layout is the same on any keyboard; in 4-deck mode
//! they follow the side's active deck. Settings can move them, in presets
//! (`presets.rs`); only the changes are saved, so defaults stay here.

use crate::lang::{Msg, Text, data, fill, keep, msg, tr};
use std::collections::{BTreeMap, HashMap};

use rofloxbox_audio::Command;
use rofloxbox_control::{DeckAction, GlobalAction, Value};
use crate::gui::{self as egui, Event, Key, Modifiers};

use super::RofLoxBoxApp;
use crate::config::Preferences;
use crate::prefs_view::PrefsTab;
use crate::presets::KeyBase;

mod view;

/// A tempo key's move, as a share of the original tempo.
const TEMPO_STEP: f64 = 0.001;
/// Jog steps per frame while a pitch bend key is held, as the on-screen nudge.
const BEND_STEPS: i32 = 3;
/// The width of the scrolling waveforms when zoom is reset.
pub(super) const DEFAULT_SECONDS_VISIBLE: f64 = 8.0;

/// The modifiers a binding asks for; others do not trigger it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mods {
    shift: bool,
    /// Cmd on macOS, Ctrl elsewhere.
    command: bool,
    /// The Ctrl key on macOS; elsewhere that is `command`.
    control: bool,
    alt: bool,
}

impl Mods {
    const PLAIN: Self = Self { shift: false, command: false, control: false, alt: false };
    const SHIFT: Self = Self { shift: true, ..Self::PLAIN };
    const COMMAND: Self = Self { command: true, ..Self::PLAIN };
    const SHIFT_COMMAND: Self = Self { shift: true, command: true, ..Self::PLAIN };
    const CONTROL: Self = Self { control: true, ..Self::PLAIN };

    fn of(modifiers: Modifiers) -> Self {
        Self {
            shift: modifiers.shift,
            command: modifiers.command,
            control: modifiers.ctrl && !modifiers.command,
            alt: modifiers.alt,
        }
    }

    /// Set modifiers with the names given for shift, command, control, alt.
    fn names(self, names: [&'static str; 4]) -> Vec<&'static str> {
        let set = [self.shift, self.command, self.control, self.alt];
        names.into_iter().zip(set).filter_map(|(name, on)| on.then_some(name)).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Combo {
    key: Key,
    mods: Mods,
}

impl Combo {
    /// As shown in Settings.
    fn label(self) -> Text {
        let (command, alt) =
            if cfg!(target_os = "macos") { ("Cmd", "Option") } else { ("Ctrl", "Alt") };
        let mut parts = self.mods.names(["Shift", command, "Ctrl", alt]);
        parts.push(self.key.symbol_or_name());
        data(parts.join(" + "))
    }

    /// As saved in the config.
    fn stored(self) -> String {
        let mut parts = self.mods.names(["Shift", "Command", "Control", "Alt"]);
        parts.push(self.key.name());
        parts.join("+")
    }

    fn parse(text: &str) -> Option<Self> {
        let (key, names) =
            text.rsplit('+').collect::<Vec<_>>().split_first().map(|(k, n)| (*k, n.to_vec()))?;
        let mut mods = Mods::PLAIN;
        for name in names {
            match name {
                "Shift" => mods.shift = true,
                "Command" => mods.command = true,
                "Control" => mods.control = true,
                "Alt" => mods.alt = true,
                _ => return None,
            }
        }
        Some(Self { key: Key::from_name(key)?, mods })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyAction {
    Deck(DeckAction),
    /// Held: bends the tempo up or down.
    Bend(i32),
    /// Moves the tempo up or down a step; repeats while held.
    Tempo(i32),
    /// Sampler pad: stops the slot.
    SamplerStop(u8),
    /// Repeats while held.
    Zoom(i32),
    ZoomReset,
    Record,
    /// Marks this moment of the recording.
    Marker,
    /// EDIT mode: 0 Normal tool, 1 Select tool, 2 split at the selection.
    Edit(u8),
    /// Jumps by this many eighths of a beat (back when negative).
    Jump(i32),
    /// Halves (false) or doubles (true) the beat jump size.
    JumpSize(bool),
    /// A loop of this many eighths of a beat.
    BeatLoop(i32),
}

impl KeyAction {
    fn repeats(self) -> bool {
        matches!(self, Self::Tempo(_) | Self::Zoom(_))
    }
}

#[derive(Debug, Clone)]
struct Binding {
    /// None when taken off its key.
    combo: Option<Combo>,
    /// Left or right deck; none for what is not a deck's.
    side: Option<usize>,
    action: KeyAction,
    /// What it does, in English (it is in its id); `{}` stands for `value`.
    name: Msg,
    value: String,
    /// The heading it is listed under.
    section: Msg,
}

impl Binding {
    /// Names it in the config.
    fn id(&self) -> String {
        let name = match self.name.id() {
            // Its name when keys were first saved.
            "CUE NEXT mode" => "Queue mode".to_owned(),
            name => name.replace("{}", &self.value),
        };
        match self.side {
            Some(0) => format!("left {name}"),
            Some(_) => format!("right {name}"),
            None if self.section == EDIT_MODE => format!("{EDIT}{name}"),
            None => name,
        }
    }

    /// What it does, as shown.
    fn label(&self) -> Text {
        fill(self.name.tr(), &[&data(&self.value)])
    }

    /// Names it to the user.
    fn title(&self) -> Text {
        match self.side {
            Some(0) => fill(tr("{} (left)"), &[&self.label()]),
            Some(_) => fill(tr("{} (right)"), &[&self.label()]),
            None if self.section == EDIT_MODE => keep!("{EDIT}{}", self.label()),
            None => self.label(),
        }
    }

    /// Whether a search finds it: one character is a key (with any
    /// modifiers), more are words of its name or heading, or a key as shown
    /// ("shift + t").
    fn found(&self, search: &str) -> bool {
        // The minus key and names have a real minus sign.
        let plain = |text: &str| text.to_lowercase().replace('−', "-");
        let search = plain(search.trim());
        if search.is_empty() {
            return true;
        }
        if search.chars().count() == 1 {
            return self.combo.is_some_and(|c| plain(c.key.symbol_or_name()) == search);
        }
        // In English too, whatever the language.
        let names = [&*self.label(), &*self.section.tr(), &self.id(), self.section.id()];
        let names = plain(&names.join(" "));
        let keys = |text: &str| plain(text).replace(' ', "");
        search.split_whitespace().all(|word| names.contains(word))
            || self.combo.is_some_and(|c| keys(&c.label()).contains(&keys(&search)))
    }
}

/// The keys of one hand.
struct Hand {
    play: Key,
    cue: Key,
    sync: Key,
    master_tempo: Key,
    /// With Shift: queue mode (by Master Tempo's key).
    queue_mode: Key,
    bend_down: Key,
    bend_up: Key,
    jump_back: Key,
    jump_forward: Key,
    memory_prev: Key,
    memory_next: Key,
    loop_in: Key,
    loop_out: Key,
    reloop: Key,
    load: Key,
    vinyl: (Mods, Key),
    hot_cues: [Key; 4],
    beat_loops: [Key; 5],
    sampler: [Key; 4],
}

const LEFT: Hand = Hand {
    play: Key::Z,
    cue: Key::A,
    sync: Key::Q,
    master_tempo: Key::Num5,
    queue_mode: Key::Num4,
    bend_down: Key::W,
    bend_up: Key::E,
    jump_back: Key::R,
    jump_forward: Key::T,
    memory_prev: Key::R,
    memory_next: Key::T,
    loop_in: Key::D,
    loop_out: Key::F,
    reloop: Key::G,
    load: Key::ArrowLeft,
    vinyl: (Mods::COMMAND, Key::V),
    hot_cues: [Key::Num1, Key::Num2, Key::Num3, Key::Num4],
    beat_loops: [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5],
    sampler: [Key::X, Key::C, Key::V, Key::B],
};

const RIGHT: Hand = Hand {
    play: Key::N,
    cue: Key::H,
    sync: Key::Y,
    master_tempo: Key::Num0,
    queue_mode: Key::Num9,
    bend_down: Key::U,
    bend_up: Key::I,
    jump_back: Key::O,
    jump_forward: Key::P,
    memory_prev: Key::O,
    memory_next: Key::P,
    loop_in: Key::K,
    loop_out: Key::L,
    reloop: Key::Semicolon,
    load: Key::ArrowRight,
    vinyl: (Mods::CONTROL, Key::V),
    hot_cues: [Key::Num6, Key::Num7, Key::Num8, Key::Num9],
    beat_loops: [Key::Num6, Key::Num7, Key::Num8, Key::Num9, Key::Num0],
    sampler: [Key::M, Key::Comma, Key::Period, Key::Slash],
};

/// The beat jump lengths with keys of their own (none by default), in
/// eighths of a beat: 1/8 … 64, as far as the jump size goes.
const JUMP_EIGHTHS: [i32; 10] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512];
/// The beat loops with keys, in eighths of a beat: ¼ … 32.
const LOOP_EIGHTHS: [i32; 8] = [2, 4, 8, 16, 32, 64, 128, 256];

/// Beats from eighths of a beat, as shown ("1/8", "½", "4").
fn eighths_label(eighths: i32) -> String {
    match eighths {
        4 => "½".to_owned(),
        _ => crate::effects::beat_label(f64::from(eighths) / 8.0).into(),
    }
}

fn hand_bindings(side: usize, hand: &Hand, out: &mut Vec<Binding>) {
    use DeckAction as D;
    use KeyAction::{Bend, Deck, SamplerStop, Tempo};
    const PLAIN: Mods = Mods::PLAIN;
    const SHIFT: Mods = Mods::SHIFT;
    const COMMAND: Mods = Mods::COMMAND;
    let key = |mods, key| Some(Combo { key, mods });
    let mut section: Msg;
    let mut add = |section, combo: Option<Combo>, action, name, value: String| {
        out.push(Binding { combo, side: Some(side), action, name, value, section });
    };
    // Playback.
    for (combo, action, label) in [
        (key(PLAIN, hand.play), Deck(D::PlayPause), msg("Play/Pause")),
        (key(PLAIN, hand.cue), Deck(D::Cue), msg("Cue")),
        (key(SHIFT, hand.cue), Deck(D::JumpToStart), msg("Back to the start")),
        (key(PLAIN, hand.sync), Deck(D::Sync), msg("Beat Sync")),
        (key(SHIFT, hand.sync), Deck(D::SyncMaster), msg("Beat Sync Master")),
        (key(SHIFT, hand.master_tempo), Deck(D::KeyLock), msg("Master Tempo")),
        (key(PLAIN, hand.bend_down), Bend(-1), msg("Pitch bend −")),
        (key(PLAIN, hand.bend_up), Bend(1), msg("Pitch bend +")),
        (key(SHIFT, hand.bend_down), Tempo(-1), msg("Tempo − 0.1%")),
        (key(SHIFT, hand.bend_up), Tempo(1), msg("Tempo + 0.1%")),
        (None, Deck(D::TempoRangeCycle), msg("Tempo range")),
        (key(SHIFT, hand.load), Deck(D::Load), msg("Load selected track")),
        (key(hand.vinyl.0, hand.vinyl.1), Deck(D::Vinyl), msg("Vinyl mode")),
        (None, Deck(D::Slip), msg("Slip")),
        (key(SHIFT, hand.queue_mode), Deck(D::QueueMode), msg("CUE NEXT mode")),
        (None, Deck(D::Quantize), msg("Quantize")),
        (None, Deck(D::TapBpm), msg("Tap BPM")),
    ] {
        add(msg("Playback"), combo, action, label, String::new());
    }
    // Hot cues A–H: the first four on keys.
    section = msg("Hot cues");
    for n in 0..8u8 {
        let name = char::from(b'A' + n);
        let hand_key = hand.hot_cues.get(usize::from(n)).copied();
        add(section, hand_key.and_then(|k| key(PLAIN, k)), Deck(D::HotCue(n)), msg("Hot cue {}"), name.to_string());
    }
    for n in 0..8u8 {
        let name = char::from(b'A' + n);
        let hand_key = hand.hot_cues.get(usize::from(n)).copied();
        let combo = hand_key.and_then(|k| key(Mods::SHIFT_COMMAND, k));
        add(section, combo, Deck(D::HotCueDelete(n)), msg("Clear hot cue {}"), name.to_string());
    }
    for n in 0..8u8 {
        let name = char::from(b'A' + n);
        add(section, None, Deck(D::HotCueGate(n)), msg("Hot cue {} (held)"), name.to_string());
    }
    add(section, None, Deck(D::HotCueGateMode), msg("Hot cue gate on/off"), String::new());
    // Memory cues.
    for (combo, action, label) in [
        (key(PLAIN, hand.memory_prev), Deck(D::MemoryPrev), msg("Previous memory cue")),
        (key(PLAIN, hand.memory_next), Deck(D::MemoryNext), msg("Next memory cue")),
        (key(SHIFT, hand.memory_next), Deck(D::MemorySet), msg("Set memory cue")),
        (key(SHIFT, hand.memory_prev), Deck(D::MemoryDelete), msg("Delete memory cue")),
    ] {
        add(msg("Memory cues"), combo, action, label, String::new());
    }
    // Loops: each beat loop length, ½ … 8 on keys.
    section = msg("Loops");
    for (combo, action, label) in [
        (key(PLAIN, hand.loop_in), Deck(D::LoopIn), msg("Loop In")),
        (key(PLAIN, hand.loop_out), Deck(D::LoopOut), msg("Loop Out")),
        (key(PLAIN, hand.reloop), Deck(D::ReloopExit), msg("Reloop/Exit")),
        (key(SHIFT, hand.loop_in), Deck(D::LoopResizeHalf), msg("Loop ½")),
        (key(SHIFT, hand.reloop), Deck(D::LoopResizeDouble), msg("Loop ×2")),
        (key(SHIFT, hand.loop_out), Deck(D::AutoLoop), msg("4-beat loop on/off")),
        (None, Deck(D::ActiveLoop), msg("Active loop on/off")),
        (None, Deck(D::LoopMoveBack), msg("Move loop back")),
        (None, Deck(D::LoopMoveForward), msg("Move loop forward")),
    ] {
        add(section, combo, action, label, String::new());
    }
    for (i, eighths) in LOOP_EIGHTHS.into_iter().enumerate() {
        // ½ … 8 (the 2nd to 6th) are on the beat-loop keys.
        let combo = i.checked_sub(1).and_then(|k| hand.beat_loops.get(k)).and_then(|&k| key(COMMAND, k));
        add(section, combo, KeyAction::BeatLoop(eighths), msg("{} beat loop"), eighths_label(eighths));
    }
    // Beat jump: by the jump size, the size itself, and every length.
    section = msg("Beat jump");
    for (combo, action, label) in [
        (key(COMMAND, hand.jump_back), Deck(D::BeatJumpBack), msg("Beat jump back")),
        (key(COMMAND, hand.jump_forward), Deck(D::BeatJumpForward), msg("Beat jump forward")),
        (None, KeyAction::JumpSize(false), msg("Jump size ½")),
        (None, KeyAction::JumpSize(true), msg("Jump size ×2")),
    ] {
        add(section, combo, action, label, String::new());
    }
    for eighths in JUMP_EIGHTHS {
        let beats = eighths_label(eighths);
        let (back, forward) = if eighths == 8 {
            (msg("Jump back {} beat"), msg("Jump forward {} beat"))
        } else {
            (msg("Jump back {} beats"), msg("Jump forward {} beats"))
        };
        add(section, None, KeyAction::Jump(-eighths), back, beats.clone());
        add(section, None, KeyAction::Jump(eighths), forward, beats);
    }
    // Stems.
    section = msg("Stems");
    for (part, name) in rofloxbox_control::STEM_PARTS.iter().enumerate() {
        add(section, None, Deck(D::StemPart(part as u8)), msg("{} on/off"), name.to_string());
    }
    add(section, None, Deck(D::PartIsolator), msg("Part Isolator"), String::new());
    // Pad FX, held.
    section = msg("Pad FX");
    for n in 0..16u8 {
        let name = char::from(b'A' + n);
        add(section, None, Deck(D::PadFx(n)), msg("Pad FX {} (held)"), name.to_string());
    }
    // Sampler: pads 1–4 on keys.
    section = msg("Sampler");
    for n in 0..8u8 {
        let combo = hand.sampler.get(usize::from(n)).and_then(|&k| key(PLAIN, k));
        add(section, combo, Deck(D::SamplerPlay(n)), msg("Sampler pad {}"), (n + 1).to_string());
    }
    for n in 0..8u8 {
        let combo = hand.sampler.get(usize::from(n)).and_then(|&k| key(SHIFT, k));
        add(section, combo, SamplerStop(n), msg("Stop sampler pad {}"), (n + 1).to_string());
    }
    // Key.
    for (action, label) in [
        (D::KeySync, msg("Key Sync")),
        (D::KeyUp, msg("Key +1")),
        (D::KeyDown, msg("Key −1")),
        (D::KeyReset, msg("Key reset")),
    ] {
        add(msg("Key"), None, Deck(action), label, String::new());
    }
    // The deck's channel.
    for (action, label) in [
        (D::HeadphoneCue, msg("Headphone cue")),
        (D::CrossfaderAssignA, msg("Crossfader A")),
        (D::CrossfaderAssignThru, msg("Crossfader THRU")),
        (D::CrossfaderAssignB, msg("Crossfader B")),
    ] {
        add(msg("Channel"), None, Deck(action), label, String::new());
    }
}

fn bindings() -> Vec<Binding> {
    let mut all = Vec::new();
    hand_bindings(0, &LEFT, &mut all);
    hand_bindings(1, &RIGHT, &mut all);
    let global = [
        (Mods::PLAIN, Key::Equals, KeyAction::Zoom(1), msg("Zoom in")),
        (Mods::PLAIN, Key::Minus, KeyAction::Zoom(-1), msg("Zoom out")),
        (Mods::SHIFT, Key::Equals, KeyAction::ZoomReset, msg("Reset zoom")),
        (Mods::COMMAND, Key::Enter, KeyAction::Record, msg("Start/stop recording")),
        (Mods::SHIFT, Key::Enter, KeyAction::Marker, msg("Add recording marker")),
    ];
    for (mods, key, action, label) in global {
        let combo = Some(Combo { key, mods });
        let section = msg("View and recording");
        all.push(Binding { combo, side: None, action, name: label, value: String::new(), section });
    }
    all
}

/// The EXPORT keys: what, and its key on the left deck. The right deck has
/// them with Alt too.
const EXPORT: [(KeyAction, Mods, Key); 34] = {
    use DeckAction as D;
    use KeyAction::{Deck, JumpSize};
    const PLAIN: Mods = Mods::PLAIN;
    const SHIFT: Mods = Mods::SHIFT;
    [
        (Deck(D::PlayPause), PLAIN, Key::Space),
        (Deck(D::Cue), PLAIN, Key::C),
        (Deck(D::JumpToStart), SHIFT, Key::C),
        (Deck(D::Load), PLAIN, Key::Enter),
        (Deck(D::MemorySet), PLAIN, Key::M),
        (Deck(D::MemoryDelete), SHIFT, Key::M),
        (Deck(D::MemoryPrev), PLAIN, Key::Comma),
        (Deck(D::MemoryNext), PLAIN, Key::Period),
        (Deck(D::HotCue(0)), PLAIN, Key::Num1),
        (Deck(D::HotCue(1)), PLAIN, Key::Num2),
        (Deck(D::HotCue(2)), PLAIN, Key::Num3),
        (Deck(D::HotCue(3)), PLAIN, Key::Num4),
        (Deck(D::HotCue(4)), PLAIN, Key::Num5),
        (Deck(D::HotCue(5)), PLAIN, Key::Num6),
        (Deck(D::HotCue(6)), PLAIN, Key::Num7),
        (Deck(D::HotCue(7)), PLAIN, Key::Num8),
        (Deck(D::HotCueDelete(0)), SHIFT, Key::Num1),
        (Deck(D::HotCueDelete(1)), SHIFT, Key::Num2),
        (Deck(D::HotCueDelete(2)), SHIFT, Key::Num3),
        (Deck(D::HotCueDelete(3)), SHIFT, Key::Num4),
        (Deck(D::HotCueDelete(4)), SHIFT, Key::Num5),
        (Deck(D::HotCueDelete(5)), SHIFT, Key::Num6),
        (Deck(D::HotCueDelete(6)), SHIFT, Key::Num7),
        (Deck(D::HotCueDelete(7)), SHIFT, Key::Num8),
        (Deck(D::LoopIn), PLAIN, Key::I),
        (Deck(D::LoopOut), PLAIN, Key::O),
        (Deck(D::ReloopExit), PLAIN, Key::P),
        (Deck(D::AutoLoop), PLAIN, Key::L),
        (Deck(D::LoopResizeHalf), PLAIN, Key::OpenBracket),
        (Deck(D::LoopResizeDouble), PLAIN, Key::CloseBracket),
        (Deck(D::BeatJumpBack), PLAIN, Key::ArrowLeft),
        (Deck(D::BeatJumpForward), PLAIN, Key::ArrowRight),
        (JumpSize(false), SHIFT, Key::ArrowLeft),
        (JumpSize(true), SHIFT, Key::ArrowRight),
    ]
};

/// The functions with the keys of `base`.
fn bindings_of(base: KeyBase) -> Vec<Binding> {
    let mut all = bindings();
    if base == KeyBase::Export {
        for binding in &mut all {
            let Some(side) = binding.side else { continue };
            let found = EXPORT.iter().find(|(action, ..)| *action == binding.action);
            binding.combo = found.map(|&(_, mods, key)| Combo { key, mods: Mods { alt: side == 1, ..mods } });
        }
    }
    all
}

/// EDIT mode's keys: apart from the mixing keys (they never both apply),
/// so the same keys can be used.
const EDIT: &str = "EDIT: ";
const EDIT_MODE: Msg = msg("EDIT mode");

fn edit_bindings() -> Vec<Binding> {
    // Cmd + E on a Mac, Ctrl + E elsewhere.
    let ctrl = Mods::COMMAND;
    [
        (Mods::PLAIN, Key::Num1, 0, msg("Normal tool")),
        (Mods::PLAIN, Key::Num2, 1, msg("Select tool")),
        (ctrl, Key::E, 2, msg("Split clips at the selection")),
    ]
    .into_iter()
    .map(|(mods, key, edit, label)| Binding {
        combo: Some(Combo { key, mods }),
        side: None,
        action: KeyAction::Edit(edit),
        name: label,
        value: String::new(),
        section: EDIT_MODE,
    })
    .collect()
}

/// The defaults of the list `id` is in.
fn defaults_for(base: KeyBase, id: &str) -> Vec<Binding> {
    if id.starts_with(EDIT) { edit_bindings() } else { bindings_of(base) }
}

/// The keys of `base` with the user's changes (an empty one takes the key
/// away).
fn effective(base: KeyBase, changes: &BTreeMap<String, String>) -> Vec<Binding> {
    with_changes(bindings_of(base), changes)
}

fn effective_edit(changes: &BTreeMap<String, String>) -> Vec<Binding> {
    with_changes(edit_bindings(), changes)
}

fn with_changes(mut all: Vec<Binding>, changes: &BTreeMap<String, String>) -> Vec<Binding> {
    for binding in &mut all {
        match changes.get(&binding.id()).map(String::as_str) {
            Some("") => binding.combo = None,
            Some(text) => binding.combo = Combo::parse(text).or(binding.combo),
            None => {}
        }
    }
    all
}

/// The changes that take every key away.
fn no_keys() -> BTreeMap<String, String> {
    let all = bindings().into_iter().chain(edit_bindings());
    all.map(|binding| (binding.id(), String::new())).collect()
}

/// Puts binding `id` on `combo`. Whatever had that key loses it, so a key
/// does one thing; returns its name. Changes back to a default are dropped.
fn assign(
    base: KeyBase,
    changes: &mut BTreeMap<String, String>,
    id: &str,
    combo: Option<Combo>,
) -> Option<Text> {
    let taken = with_changes(defaults_for(base, id), changes)
        .into_iter()
        .find(|b| combo.is_some() && b.combo == combo && b.id() != id);
    if let Some(taken) = &taken {
        changes.insert(taken.id(), String::new());
    }
    changes.insert(id.to_owned(), combo.map(Combo::stored).unwrap_or_default());
    for default in bindings_of(base).into_iter().chain(edit_bindings()) {
        let text = default.combo.map(Combo::stored).unwrap_or_default();
        if changes.get(&default.id()) == Some(&text) {
            changes.remove(&default.id());
        }
    }
    taken.map(|b| b.title())
}

/// Rows of the key list: a function, on the left deck or for no deck, with
/// its right deck twin.
fn rows(all: &[Binding]) -> Vec<(&Binding, Option<&Binding>)> {
    all.iter()
        .filter(|b| b.side != Some(1))
        .map(|b| (b, all.iter().find(|r| r.side == Some(1) && (r.name, &r.value) == (b.name, &b.value))))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Press(usize, KeyAction),
    Release(usize, KeyAction),
    /// A binding got a new key, or lost it.
    Assign(String, Option<Combo>),
}

/// Which keys are down, so each press gets its release.
pub(super) struct KeyboardMixer {
    bindings: Vec<Binding>,
    /// EDIT mode's keys.
    edit: Vec<Binding>,
    held: HashMap<Key, (usize, KeyAction)>,
    /// The binding waiting for its new key.
    capturing: Option<String>,
    /// The shortcuts the bindings are made of.
    base: KeyBase,
    changes: BTreeMap<String, String>,
    /// What the list in Settings is searched for.
    search: String,
    page: view::Page,
}

impl KeyboardMixer {
    pub(super) fn new(prefs: &Preferences) -> Self {
        let (base, changes) = prefs.keys_of(&prefs.keys);
        Self {
            bindings: effective(base, changes),
            edit: effective_edit(changes),
            base,
            changes: changes.clone(),
            held: HashMap::new(),
            capturing: None,
            search: String::new(),
            page: view::Page::default(),
        }
    }

    /// The EDIT mode tool whose key was pressed (not while typing).
    pub(super) fn edit_tool(&self, ctx: &egui::Context) -> Option<u8> {
        if ctx.wants_keyboard_input() || self.capturing.is_some() {
            return None;
        }
        ctx.input(|i| {
            i.events.iter().find_map(|event| match *event {
                Event::Key { key, physical_key, pressed: true, repeat: false, modifiers } => {
                    let combo =
                        Combo { key: physical_key.unwrap_or(key), mods: Mods::of(modifiers) };
                    self.edit.iter().find(|b| b.combo == Some(combo)).and_then(|b| match b.action {
                        KeyAction::Edit(edit) => Some(edit),
                        _ => None,
                    })
                }
                _ => None,
            })
        })
    }

    /// The EDIT mode tools' keys, as shown ("" for none).
    pub(super) fn tool_labels(&self) -> [Text; 2] {
        std::array::from_fn(|i| {
            self.edit.get(i).and_then(|b| b.combo).map(Combo::label).unwrap_or_default()
        })
    }

    /// Takes the mixing keys out of `events` (the rest stay for the UI).
    /// `live` is off for new presses while typing or disabled; releases
    /// always count, and leaving the window lets go of everything, as its
    /// key releases go elsewhere. `decks` are the left and right deck.
    fn read(&mut self, events: &mut Vec<Event>, live: bool, decks: [usize; 2]) -> Vec<Step> {
        let mut steps = Vec::new();
        events.retain(|event| match *event {
            Event::WindowFocused(false) => {
                self.capturing = None;
                steps.extend(self.held.drain().map(|(_, (d, a))| Step::Release(d, a)));
                true
            }
            Event::Key { key, physical_key, pressed, repeat, modifiers } => {
                let key = physical_key.unwrap_or(key);
                if !pressed {
                    let Some((d, action)) = self.held.remove(&key) else { return true };
                    steps.push(Step::Release(d, action));
                    return false;
                }
                let combo = Combo { key, mods: Mods::of(modifiers) };
                if self.capturing.is_some() {
                    if !repeat && let Some(id) = self.capturing.take() {
                        match key {
                            Key::Escape => {}
                            Key::Delete | Key::Backspace => steps.push(Step::Assign(id, None)),
                            _ => steps.push(Step::Assign(id, Some(combo))),
                        }
                    }
                    return false;
                }
                let binding = self.bindings.iter().find(|b| live && b.combo == Some(combo));
                let Some(binding) = binding else { return true };
                let deck = binding.side.map_or(0, |side| decks[side]);
                if repeat {
                    if binding.action.repeats() {
                        steps.push(Step::Press(deck, binding.action));
                    }
                    return false;
                }
                // macOS sends no release for keys let go while Cmd is down.
                if let Some((d, action)) = self.held.insert(key, (deck, binding.action)) {
                    steps.push(Step::Release(d, action));
                }
                steps.push(Step::Press(deck, binding.action));
                false
            }
            _ => true,
        });
        steps
    }
}

impl RofLoxBoxApp {
    /// Mixing keys, before the library's so that Shift + arrows load tracks.
    pub(super) fn mixing_keys(&mut self, ctx: &egui::Context, performing: bool) {
        if !self.show_prefs || self.prefs_tab != PrefsTab::Keyboard {
            self.keyboard.capturing = None;
        }
        self.keyboard.follow(&self.config.prefs);
        let live = performing && self.config.prefs.keyboard_mixing && !ctx.wants_keyboard_input();
        // The active deck on each side (the one shown, with two decks).
        let decks = match self.config.exporting() {
            // EXPORT's one deck has both hands' keys.
            Some(1) => [self.active_decks[self.export_side]; 2],
            _ => self.active_decks,
        };
        let steps = ctx.input_mut(|i| self.keyboard.read(&mut i.events, live, decks));
        for step in steps {
            match step {
                Step::Press(d, action) => self.key_pressed(d, action, ctx),
                Step::Release(d, KeyAction::Deck(action)) => {
                    self.apply_deck_event(d, action, Value::Pressed(false), ctx);
                }
                Step::Release(..) => {}
                Step::Assign(id, combo) => {
                    let (preset, new) = self.config.prefs.keys_to_change();
                    let taken = assign(preset.base, &mut preset.keys, &id, combo);
                    if new {
                        self.status = Some(fill(tr("Your changes are in new shortcuts: {}"), &[&data(&preset.name)]));
                    }
                    if let Some(taken) = taken {
                        self.status = Some(fill(tr("{} no longer has a key"), &[&taken]));
                    }
                    self.keyboard.follow(&self.config.prefs);
                    self.config.save();
                }
            }
        }
        let Some(engine) = self.engine.as_mut() else { return };
        for &(d, action) in self.keyboard.held.values() {
            if let KeyAction::Bend(direction) = action {
                self.decks[d].jog(direction * BEND_STEPS, engine);
                ctx.request_repaint();
            }
        }
    }

    fn key_pressed(&mut self, d: usize, action: KeyAction, ctx: &egui::Context) {
        match action {
            KeyAction::Deck(action) => {
                self.apply_deck_event(d, action, Value::Pressed(true), ctx);
            }
            KeyAction::Bend(_) => {}
            KeyAction::Tempo(direction) => {
                let Some(engine) = self.engine.as_mut() else { return };
                let deck = &mut self.decks[d];
                let step = TEMPO_STEP / deck.tempo_range.fraction();
                deck.set_tempo_fader(deck.tempo_fader + direction as f32 * step as f32, engine);
            }
            KeyAction::SamplerStop(pad) => {
                let slot = self.effects.sampler_slot(d, pad);
                if let Some(engine) = self.engine.as_mut()
                    && engine.sampler_playing(slot)
                {
                    engine.send(Command::SamplerStop { slot });
                }
            }
            KeyAction::Zoom(steps) => {
                self.apply_global_event(GlobalAction::Zoom, Value::Relative(steps));
            }
            KeyAction::ZoomReset => self.seconds_visible = DEFAULT_SECONDS_VISIBLE,
            KeyAction::Record => self.toggle_recording(),
            KeyAction::Marker => self.add_marker(),
            // EDIT mode reads its own keys.
            KeyAction::Edit(_) => {}
            KeyAction::Jump(eighths) => {
                let Some(engine) = self.engine.as_mut() else { return };
                self.decks[d].beat_jump(f64::from(eighths) / 8.0, engine);
            }
            KeyAction::JumpSize(up) => self.decks[d].change_jump_size(if up { 2.0 } else { 0.5 }),
            KeyAction::BeatLoop(eighths) => {
                let Some(engine) = self.engine.as_mut() else { return };
                self.decks[d].beat_loop(f64::from(eighths) / 8.0, engine);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changed keys are saved by these: the same in every version and
    /// language.
    /// A new preset can start without any keys, and gets them one by one.
    #[test]
    fn a_preset_can_start_empty() {
        let mut prefs = Preferences::default();
        prefs.new_keys(KeyBase::Performance, no_keys());
        prefs.new_keys(KeyBase::Export, BTreeMap::new());
        assert_eq!(prefs.key_presets.len(), 2);
        assert_eq!(prefs.keys_of(&prefs.keys).0, KeyBase::Export);
        let mut keys = prefs.key_presets[0].keys.clone();
        let with_key = |keys: &_| {
            let all = effective(KeyBase::Performance, keys).into_iter().chain(effective_edit(keys));
            all.filter(|b| b.combo.is_some()).count()
        };
        assert_eq!(with_key(&keys), 0);
        let first = bindings().into_iter().find(|b| b.combo.is_some()).unwrap();
        assign(KeyBase::Performance, &mut keys, &first.id(), first.combo);
        assert_eq!(with_key(&keys), 1);
    }

    #[test]
    fn ids_stay() {
        let ids: Vec<String> = bindings().iter().chain(&edit_bindings()).map(Binding::id).collect();
        for id in [
            "left Play/Pause",
            "left Queue mode",
            "right Hot cue A",
            "left Clear hot cue H",
            "left ½ beat loop",
            "left Jump back 1 beat",
            "right Jump forward 1/8 beats",
            "left VOCAL on/off",
            "left Pad FX P (held)",
            "right Stop sampler pad 8",
            "left Key −1",
            "Zoom in",
            "EDIT: Split clips at the selection",
        ] {
            assert!(ids.iter().any(|i| i == id), "{id}");
        }
    }

    fn key(key: Key, physical: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: Some(physical), pressed, repeat: false, modifiers }
    }

    fn press(k: Key) -> Event {
        key(k, k, true, Modifiers::NONE)
    }

    fn release(k: Key) -> Event {
        key(k, k, false, Modifiers::NONE)
    }

    fn read(mixer: &mut KeyboardMixer, events: Vec<Event>) -> (Vec<Step>, Vec<Event>) {
        let mut events = events;
        let steps = mixer.read(&mut events, true, [0, 1]);
        (steps, events)
    }

    const CUE: KeyAction = KeyAction::Deck(DeckAction::Cue);

    /// EDIT mode's keys are their own: giving one a mixing key takes
    /// nothing away from mixing.
    #[test]
    fn edit_keys_are_apart_from_mixing_keys() {
        let mut changes = BTreeMap::new();
        let hot_cue = Combo { key: Key::Num1, mods: Mods::PLAIN };
        assert!(effective(KeyBase::Performance, &changes).iter().any(|b| b.combo == Some(hot_cue)));
        let taken = assign(KeyBase::Performance, &mut changes, "EDIT: Select tool", Some(hot_cue));
        // Only the Normal tool (also on 1) lost it.
        assert_eq!(taken.as_deref(), Some("EDIT: Normal tool"));
        assert!(effective(KeyBase::Performance, &changes).iter().any(|b| b.combo == Some(hot_cue)));
        assert_eq!(effective_edit(&changes)[1].combo, Some(hot_cue));
    }

    #[test]
    fn no_two_bindings_share_a_key() {
        for all in KeyBase::ALL.map(bindings_of) {
            for (i, a) in all.iter().enumerate() {
                let same = all[..i].iter().find(|b| a.combo.is_some() && b.combo == a.combo);
                assert!(same.is_none(), "{} and {:?}", a.label(), same.map(|b| b.label()));
            }
        }
    }

    /// Every beat jump length and the other pad functions are listed, off
    /// their keys at first; the old keys keep their names in the config.
    #[test]
    fn everything_is_listed() {
        let all = bindings();
        let left = |label: &str| all.iter().find(|b| b.side == Some(0) && b.label() == label);
        for label in ["Jump back 1/8 beats", "Jump forward 1 beat", "Jump forward 64 beats", "Jump size ×2", "VOCAL on/off", "Pad FX P (held)", "Hot cue H", "32 beat loop"] {
            assert_eq!(left(label).map(|b| b.combo), Some(None), "{label}");
        }
        for label in ["½ beat loop", "8 beat loop", "Hot cue D", "Beat jump back"] {
            assert!(left(label).is_some_and(|b| b.combo.is_some()), "{label}");
        }
    }

    #[test]
    fn functions_are_found_by_name_and_key() {
        let all = bindings();
        let found = |search: &str| -> Vec<String> {
            all.iter().filter(|b| b.found(search)).map(|b| b.title().into()).collect()
        };
        assert_eq!(found("").len(), all.len());
        // One character: what is on that key.
        assert_eq!(found("m"), ["Sampler pad 1 (right)", "Stop sampler pad 1 (right)"]);
        assert_eq!(found(" C "), ["Sampler pad 2 (left)", "Stop sampler pad 2 (left)"]);
        assert_eq!(found("-"), ["Zoom out"]);
        // Words in any order, with the heading's.
        assert_eq!(found("cue set memory"), ["Set memory cue (left)", "Set memory cue (right)"]);
        assert_eq!(found("bend -"), ["Pitch bend − (left)", "Pitch bend − (right)"]);
        assert!(found("playback").contains(&"Cue (left)".to_owned()));
        // A key as shown, spaces or not.
        assert_eq!(found("shift+t"), ["Set memory cue (left)"]);
        assert_eq!(found("Shift + T"), ["Set memory cue (left)"]);
        assert_eq!(found("nonsense"), [""; 0]);
    }

    /// EXPORT: each of its keys does something, on both decks; what is no
    /// deck's keeps its key.
    #[test]
    fn export_keys_are_for_one_hand() {
        let all = bindings_of(KeyBase::Export);
        let on = |key, mods| all.iter().find(|b| b.combo == Some(Combo { key, mods })).map(|b| b.title().to_string());
        let alt = Mods { alt: true, ..Mods::PLAIN };
        assert_eq!(on(Key::Space, Mods::PLAIN).as_deref(), Some("Play/Pause (left)"));
        assert_eq!(on(Key::C, Mods::PLAIN).as_deref(), Some("Cue (left)"));
        assert_eq!(on(Key::M, alt).as_deref(), Some("Set memory cue (right)"));
        assert_eq!(on(Key::A, Mods::PLAIN), None);
        assert_eq!(on(Key::Equals, Mods::PLAIN).as_deref(), Some("Zoom in"));
        assert_eq!(all.iter().filter(|b| b.side.is_some() && b.combo.is_some()).count(), 2 * EXPORT.len());
        for combo in all.iter().filter_map(|b| b.combo) {
            assert_eq!(Combo::parse(&combo.stored()), Some(combo));
        }
    }

    #[test]
    fn hands_mirror_each_other() {
        let all = bindings();
        let left = all.iter().filter(|b| b.side == Some(0)).count();
        assert_eq!(left, rows(&all).iter().filter(|(_, right)| right.is_some()).count());
    }

    #[test]
    fn a_held_key_is_released_once() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        let (steps, rest) = read(&mut mixer, vec![press(Key::A)]);
        assert_eq!(steps, [Step::Press(0, CUE)]);
        assert!(rest.is_empty());
        let (steps, _) = read(&mut mixer, vec![release(Key::A), release(Key::A)]);
        assert_eq!(steps, [Step::Release(0, CUE)]);
    }

    #[test]
    fn right_hand_goes_to_the_right_deck() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        let mut events = vec![press(Key::H)];
        assert_eq!(mixer.read(&mut events, true, [2, 3]), [Step::Press(3, CUE)]);
    }

    #[test]
    fn modifiers_must_match_exactly() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        let shift = key(Key::A, Key::A, true, Modifiers::SHIFT);
        let (steps, _) = read(&mut mixer, vec![shift]);
        assert_eq!(steps, [Step::Press(0, KeyAction::Deck(DeckAction::JumpToStart))]);
        // Cmd+A is the library's select all.
        let (steps, rest) = read(&mut mixer, vec![key(Key::A, Key::A, true, Modifiers::COMMAND)]);
        assert!(steps.is_empty());
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn keys_go_by_position() {
        // Y on a QWERTZ keyboard sits where Z does on QWERTY.
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        let (steps, _) = read(&mut mixer, vec![key(Key::Y, Key::Z, true, Modifiers::NONE)]);
        assert_eq!(steps, [Step::Press(0, KeyAction::Deck(DeckAction::PlayPause))]);
    }

    #[test]
    fn repeats_only_count_for_stepping_keys() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        let repeat = |k| Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: true,
            modifiers: Modifiers::NONE,
        };
        let (steps, rest) = read(&mut mixer, vec![press(Key::Z), repeat(Key::Z)]);
        assert_eq!(steps.len(), 1);
        assert!(rest.is_empty());
        let (steps, _) = read(&mut mixer, vec![press(Key::Equals), repeat(Key::Equals)]);
        assert_eq!(steps.len(), 2);
    }

    #[test]
    fn typing_keeps_its_keys_but_releases_still_land() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        read(&mut mixer, vec![press(Key::A)]);
        let mut events = vec![press(Key::Z), release(Key::A)];
        let steps = mixer.read(&mut events, false, [0, 1]);
        assert_eq!(steps, [Step::Release(0, CUE)]);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn leaving_the_window_lets_go() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        read(&mut mixer, vec![press(Key::A)]);
        let (steps, _) = read(&mut mixer, vec![Event::WindowFocused(false)]);
        assert_eq!(steps, [Step::Release(0, CUE)]);
        assert!(mixer.held.is_empty());
    }

    #[test]
    fn combos_survive_the_config() {
        for binding in bindings() {
            let Some(combo) = binding.combo else { continue };
            assert_eq!(Combo::parse(&combo.stored()), Some(combo), "{}", binding.label());
        }
        let all = Combo { key: Key::K, mods: Mods { alt: true, control: true, ..Mods::SHIFT } };
        assert_eq!(Combo::parse(&all.stored()), Some(all));
        assert_eq!(Combo::parse("Nonsense+K"), None);
        assert_eq!(Combo::parse("NoSuchKey"), None);
    }

    fn id_of(label: &str) -> String {
        bindings().iter().find(|b| b.label() == label).unwrap().id()
    }

    #[test]
    fn capture_sets_the_next_key_without_playing_it() {
        let mut changes = BTreeMap::new();
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        mixer.capturing = Some(id_of("Cue"));
        // Z is Play/Pause, and it must not start the deck.
        let shift_z = key(Key::Z, Key::Z, true, Modifiers::SHIFT);
        let (steps, rest) = read(&mut mixer, vec![shift_z]);
        assert!(rest.is_empty());
        let [Step::Assign(id, combo)] = &steps[..] else { panic!("{steps:?}") };
        assert_eq!(assign(KeyBase::Performance, &mut changes, id, *combo), None);
        mixer.bindings = effective(KeyBase::Performance, &changes);
        let (steps, _) = read(&mut mixer, vec![press(Key::A)]);
        assert!(steps.is_empty());
        let shift_z = key(Key::Z, Key::Z, true, Modifiers::SHIFT);
        assert_eq!(read(&mut mixer, vec![shift_z]).0, [Step::Press(0, CUE)]);
    }

    #[test]
    fn capture_cancels_and_clears() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        mixer.capturing = Some(id_of("Cue"));
        assert!(read(&mut mixer, vec![press(Key::Escape)]).0.is_empty());
        assert_eq!(mixer.capturing, None);
        mixer.capturing = Some(id_of("Cue"));
        let (steps, _) = read(&mut mixer, vec![press(Key::Delete)]);
        assert_eq!(steps, [Step::Assign(id_of("Cue"), None)]);
    }

    #[test]
    fn a_taken_key_moves_and_defaults_are_not_kept() {
        let mut changes = BTreeMap::new();
        let z = Combo { key: Key::Z, mods: Mods::PLAIN };
        let a = Combo { key: Key::A, mods: Mods::PLAIN };
        assert_eq!(
            assign(KeyBase::Performance, &mut changes, &id_of("Cue"), Some(z)).as_deref(),
            Some("Play/Pause (left)")
        );
        let all = effective(KeyBase::Performance, &changes);
        let of = |label| all.iter().find(|b| b.label() == label && b.side == Some(0)).unwrap();
        assert_eq!(of("Play/Pause").combo, None);
        assert_eq!(of("Cue").combo, Some(z));
        // Back where they started, nothing is left to save.
        assign(KeyBase::Performance, &mut changes, &id_of("Cue"), Some(a));
        assign(KeyBase::Performance, &mut changes, &id_of("Play/Pause"), Some(z));
        assert!(changes.is_empty(), "{changes:?}");
    }

    #[test]
    fn a_bad_saved_key_falls_back_to_the_default() {
        let changes = BTreeMap::from([(id_of("Cue"), "Nonsense".to_owned())]);
        let all = effective(KeyBase::Performance, &changes);
        assert_eq!(all[1].combo, Some(Combo { key: Key::A, mods: Mods::PLAIN }));
    }

    #[test]
    fn a_lost_release_is_made_up_for() {
        let mut mixer = KeyboardMixer::new(&Preferences::default());
        read(&mut mixer, vec![press(Key::A)]);
        let (steps, _) = read(&mut mixer, vec![press(Key::A)]);
        assert_eq!(steps, [Step::Release(0, CUE), Step::Press(0, CUE)]);
    }
}
