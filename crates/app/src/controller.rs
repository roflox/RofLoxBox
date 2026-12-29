//! The connected controller: MIDI input and output, its mapping, learn mode
//! and LED feedback.

use crate::lang::{Text, data, fill, keep, tr};
use std::collections::{HashMap, VecDeque};
use std::path::Path;

use rofloxbox_control::{
    Action, ControlEvent, DeckAction, Encoding, Feedback, Learner, Lights, Mapping, MessageType,
    MidiInput, MidiMessage, PadMode, ShiftControl, Translator, Value,
};
use rofloxbox_control::{built_in, numark, pioneer, rekordbox};
use crate::gui as egui;

use crate::config::mapping_path;

/// Messages kept for the MIDI monitor.
const LOG_LINES: usize = 1000;

/// A message in the MIDI monitor.
pub struct LogLine {
    at: chrono::DateTime<chrono::Local>,
    message: MidiMessage,
    /// What it did: the functions and the values they got.
    did: Text,
}

impl LogLine {
    /// Numbered as in mappings: channels from 1, controls in hexadecimal.
    pub fn text(&self) -> Text {
        let message = match self.message {
            MidiMessage::NoteOn { channel, note, velocity } => {
                format!("Note ch{} #{note:02X} on {velocity}", channel + 1)
            }
            MidiMessage::NoteOff { channel, note } => {
                format!("Note ch{} #{note:02X} off", channel + 1)
            }
            MidiMessage::ControlChange { channel, control, value } => {
                format!("Cc ch{} #{control:02X} = {value}", channel + 1)
            }
            MidiMessage::PitchBend { channel, value } => {
                format!("PitchBend ch{} = {value}", channel + 1)
            }
        };
        keep!("{}  {message:<22}  {}", self.at.format("%H:%M:%S%.3f"), self.did)
    }
}

/// What events do, for the MIDI monitor.
fn describe(events: &[ControlEvent]) -> Text {
    if events.is_empty() {
        return tr("(not mapped)");
    }
    let one = |event: &ControlEvent| {
        let value = match event.value {
            Value::Pressed(true) => tr("pressed"),
            Value::Pressed(false) => tr("released"),
            Value::Switched(on) => if on { tr("on") } else { tr("off") }.clone(),
            Value::Absolute(v) => keep!("{:.1} %", v * 100.0),
            Value::Relative(steps) => keep!("{steps:+}"),
        };
        format!("{} {value}", event.action)
    };
    data(events.iter().map(one).collect::<Vec<_>>().join(", "))
}

#[derive(Default)]
pub struct Controller {
    input: Option<MidiInput>,
    output: Option<Lights>,
    translator: Translator,
    learner: Option<Learner>,
    /// The next button pressed becomes a Shift button.
    learning_shift: bool,
    /// Where jog wheel movement goes straight from the MIDI thread.
    jog: Option<std::sync::Arc<std::sync::Mutex<rofloxbox_audio::JogSender>>>,
    /// Decks (a bit each) whose jog goes through the app instead, for now
    /// (adjusting a loop end).
    jog_bypass: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// Last value sent per (status, number), so only changes are sent.
    sent: HashMap<(u8, u8), u8>,
    /// Lights of what was just used: they go before the others.
    touched: Vec<(u8, u8)>,
    /// The latest messages, the newest first.
    pub log: VecDeque<LogLine>,
    /// The MIDI monitor stands still.
    pub log_paused: bool,
    pub error: Option<Text>,
    pub notice: Option<Text>,
}

impl Controller {
    pub fn port(&self) -> Option<&str> {
        self.input.as_ref().map(MidiInput::port)
    }

    pub fn has_output(&self) -> bool {
        self.output.is_some()
    }

    pub fn mapping(&self) -> &Mapping {
        self.translator.mapping()
    }

    /// Connects to a port and loads its saved mapping; without one, imports
    /// the controller's mapping from the local rekordbox installation, or
    /// takes the one built in.
    pub fn open(&mut self, port: &str, ctx: &egui::Context) {
        let ctx = ctx.clone();
        let input = match MidiInput::open(port, move || ctx.request_repaint()) {
            Ok(input) => input,
            Err(err) => {
                self.error = Some(crate::lang::why(&err));
                return;
            }
        };
        self.input = Some(input);
        // Closed first: Windows opens a port only once at a time.
        self.output = None;
        self.output = Lights::open(port).ok();
        self.sent.clear();
        self.error = None;
        match Mapping::load(&mapping_path(port)) {
            Ok(mut mapping) => {
                // Functions and lights RofLoxBox learned since the mapping
                // was made (stems pads, …); the existing controls stay.
                let known =
                    rekordbox::find_for_port_with(port, &[crate::config::extra_mapping_dir()])
                        .and_then(|(_, path)| rekordbox::import_file(&path).ok())
                        .map(|import| import.mapping)
                        .or_else(|| built_in::mapping_for(port));
                if let Some(known) = known
                    && mapping.add_new_functions(&known)
                    && let Err(err) = mapping.save(&mapping_path(port))
                {
                    self.error = Some(fill(tr("saving mapping: {}"), &[&crate::lang::why(&err)]));
                }
                numark::adapt(port, &mut mapping);
                self.translator.set_mapping(mapping);
            }
            Err(_) => {
                match rekordbox::find_for_port_with(port, &[crate::config::extra_mapping_dir()]) {
                    Some((_, path)) => self.import_from(&path),
                    None => match built_in::mapping_for(port) {
                        Some(mapping) => self.store(mapping),
                        None => self
                            .translator
                            .set_mapping(Mapping { name: port.to_owned(), ..Mapping::default() }),
                    },
                }
            }
        }
        // Start from where the faders and knobs physically are; the answers
        // arrive as ordinary control messages.
        let request = pioneer::status_request(port).or_else(|| built_in::status_request(port));
        if let (Some(output), Some(request)) = (self.output.as_ref(), request)
        {
            output.send(&request);
        }
        self.install_jog();
    }

    pub fn close(&mut self) {
        self.input = None;
        self.output = None;
        self.learner = None;
    }

    /// Writes the mapping, with its Shift buttons, lights and dead zones,
    /// into a file [`Self::import_from`] reads.
    pub fn export_to(&mut self, path: &Path) {
        let mapping = self.translator.mapping();
        match mapping.save(path) {
            Ok(()) => {
                self.error = None;
                self.notice = Some(fill(tr("Exported {} controls and {} lights to {}."), &[&mapping.bindings.len(), &mapping.outputs.len(), &path.display()]));
            }
            Err(err) => self.error = Some(fill(tr("Mapping not exported: {}"), &[&crate::lang::why(&err)])),
        }
    }

    /// Replaces the mapping with an exported one, dead zones and all.
    fn import_exported(&mut self, path: &Path) {
        match read_exported(path) {
            Ok(mapping) => {
                self.error = None;
                self.notice = Some(fill(tr("Imported {} controls and {} lights from {}."), &[&mapping.bindings.len(), &mapping.outputs.len(), &path.display()]));
                self.sent.clear();
                self.store(mapping);
            }
            Err(err) => self.error = Some(fill(tr("Mapping not imported: {}"), &[&crate::lang::why(&err)])),
        }
    }

    /// Replaces the mapping with an exported one (`.toml`), or one converted
    /// from a rekordbox mapping file.
    pub fn import_from(&mut self, path: &Path) {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("toml")) {
            return self.import_exported(path);
        }
        match rekordbox::import_file(path) {
            Ok(mut import) => {
                // A chosen channel order belongs to the controller, not the import.
                import.mapping.channel_order = self.translator.mapping().channel_order;
                // So do its worn faders.
                import.mapping.dead_zones = self.translator.mapping().dead_zones.clone();
                self.notice = Some(fill(tr("Imported {} controls and {} lights from rekordbox's {} mapping. Not available in RofLoxBox yet: {}."), &[&import.mapping.bindings.len(), &import.mapping.outputs.len(), &data(&import.mapping.name), &summarize(&import.unsupported)]));
                self.sent.clear();
                self.store(import.mapping);
            }
            Err(err) => self.error = Some(fill(tr("importing {}: {}"), &[&path.display(), &crate::lang::why(&err)])),
        }
    }

    /// Replaces the mapping with the one built in for `model`, whatever the
    /// port is called.
    pub fn use_built_in(&mut self, model: &str) {
        let Some(mut mapping) = built_in::mapping_for(model) else { return };
        if let Some(port) = self.port() {
            mapping.name = port.to_owned();
        }
        mapping.channel_order = self.translator.mapping().channel_order;
        mapping.dead_zones = self.translator.mapping().dead_zones.clone();
        self.notice = Some(fill(tr("Using the built-in {} mapping: {} controls and {} lights."), &[&data(model.to_owned()), &mapping.bindings.len(), &mapping.outputs.len()]));
        self.sent.clear();
        self.store(mapping);
    }

    /// Gives a step of a deck's PAD MODE button another pad mode.
    pub fn set_pad_step(&mut self, deck: usize, step: usize, mode: PadMode) {
        let mut mapping = self.translator.mapping().clone();
        numark::set_pad_step(&mut mapping, deck, step, mode);
        self.store(mapping);
    }

    /// Adds only what the built-in mapping for `model` has and the current
    /// one lacks.
    pub fn add_missing_built_in(&mut self, model: &str) {
        let Some(built_in) = built_in::mapping_for(model) else { return };
        let mut mapping = self.translator.mapping().clone();
        let (bindings, lights) = mapping.add_missing(&built_in);
        self.notice = Some(fill(tr("Added {} controls and {} lights from the built-in {} mapping; your existing mapping was kept."), &[&bindings, &lights, &data(model.to_owned())]));
        self.sent.clear();
        self.store(mapping);
    }

    /// Adds only what the rekordbox mapping has and the current one lacks;
    /// everything mapped already stays as it is.
    pub fn import_missing_from(&mut self, path: &Path) {
        match rekordbox::import_file(path) {
            Ok(import) => {
                let mut mapping = self.translator.mapping().clone();
                let (bindings, lights) = mapping.add_missing(&import.mapping);
                self.notice = Some(if bindings + lights == 0 {
                    fill(tr("Nothing missing: everything in rekordbox's {} mapping is mapped already."), &[&data(&import.mapping.name)])
                } else {
                    fill(tr("Added {} controls and {} lights from rekordbox's {} mapping; your existing mapping was kept."), &[&bindings, &lights, &data(&import.mapping.name)])
                });
                self.sent.clear();
                self.store(mapping);
            }
            Err(err) => self.error = Some(fill(tr("importing {}: {}"), &[&path.display(), &crate::lang::why(&err)])),
        }
    }

    pub fn learning(&self) -> Option<Action> {
        self.learner.as_ref().map(Learner::action)
    }

    pub fn learn(&mut self, action: Action) {
        self.learner = Some(Learner::new(action));
        self.install_jog();
    }

    pub fn cancel_learn(&mut self) {
        self.learner = None;
        self.learning_shift = false;
        self.install_jog();
    }

    pub fn shift_held(&self) -> bool {
        self.translator.shift_held()
    }

    pub fn learning_shift(&self) -> bool {
        self.learning_shift
    }

    /// The next button pressed on the controller becomes a Shift button.
    pub fn learn_shift(&mut self) {
        self.learner = None;
        self.learning_shift = true;
        self.install_jog();
    }

    pub fn clear_shift_controls(&mut self) {
        let mut mapping = self.translator.mapping().clone();
        mapping.shift_controls.clear();
        self.store(mapping);
    }

    /// Makes an action's binding apply with Shift held (or without).
    pub fn set_shifted(&mut self, action: Action, shift: bool) {
        // Moved to the other layer, with their lights.
        let mut mapping = self.translator.mapping().clone();
        let moved: Vec<_> =
            mapping.bindings.iter().filter(|b| b.action == action).cloned().collect();
        mapping.unbind(action);
        for binding in moved {
            mapping.bind(rofloxbox_control::Binding { shift, ..binding });
        }
        self.store(mapping);
    }

    pub fn unbind(&mut self, action: Action) {
        let mut mapping = self.translator.mapping().clone();
        mapping.unbind(action);
        self.store(mapping);
    }

    pub fn set_inverted(&mut self, action: Action, invert: bool) {
        let mut mapping = self.translator.mapping().clone();
        for binding in mapping.bindings.iter_mut().filter(|b| b.action == action) {
            binding.invert = invert;
        }
        self.store(mapping);
    }

    pub fn set_dead_zone(&mut self, action: Action, percent: u8) {
        let mut mapping = self.translator.mapping().clone();
        mapping.set_dead_zone(action, percent);
        self.store(mapping);
    }

    fn store(&mut self, mut mapping: Mapping) {
        if let Some(port) = self.port() {
            numark::adapt(port, &mut mapping);
        }
        // Lights nothing shows any more go dark.
        let status = |message: MessageType, channel: u8| match message {
            MessageType::Note => Some(0x90 | (channel.saturating_sub(1) & 0x0f)),
            MessageType::Cc => Some(0xb0 | (channel.saturating_sub(1) & 0x0f)),
            MessageType::PitchBend => None,
        };
        let kept: std::collections::HashSet<(u8, u8)> = mapping
            .outputs
            .iter()
            .filter_map(|o| Some((status(o.message, o.channel)?, o.number)))
            .collect();
        let dark: Vec<(u8, u8)> = self.sent.keys().filter(|k| !kept.contains(k)).copied().collect();
        for key in dark {
            self.sent.remove(&key);
            if let Some(output) = self.output.as_ref() {
                output.send(&[key.0, key.1, 0]);
            }
        }
        if let Some(port) = self.port()
            && let Err(err) = mapping.save(&mapping_path(port))
        {
            self.error = Some(fill(tr("saving mapping: {}"), &[&crate::lang::why(&err)]));
        }
        self.translator.set_mapping(mapping);
        self.install_jog();
    }

    /// Jog movement of these decks (a bit each) goes through the app as
    /// control events rather than straight to the engine.
    pub fn bypass_jog(&self, decks: u8) {
        self.jog_bypass.store(decks, std::sync::atomic::Ordering::Relaxed);
    }

    /// Jog movement goes to this engine from now on.
    pub fn set_jog_sender(&mut self, sender: Option<rofloxbox_audio::JogSender>) {
        self.jog = sender.map(|s| std::sync::Arc::new(std::sync::Mutex::new(s)));
        self.install_jog();
    }

    /// Routes the jog wheels' pitch-bend controls straight from the MIDI
    /// thread to the audio engine, so the bend reacts at audio speed
    /// rather than once per screen refresh. Off while learning.
    fn install_jog(&mut self) {
        let Some(input) = self.input.as_ref() else { return };
        let sender = self.jog.clone().filter(|_| self.learner.is_none() && !self.learning_shift);
        let Some(sender) = sender else {
            input.set_fast_path(None);
            return;
        };
        // (channel 0–15, controller, deck, encoding) of every jog bend control.
        let jogs: Vec<(u8, u8, usize, Encoding)> = self
            .translator
            .mapping()
            .bindings
            .iter()
            .filter_map(|b| match b.action {
                Action::Deck(deck, DeckAction::JogTurn)
                    if b.message == MessageType::Cc
                        && !b.shift
                        && matches!(
                            b.encoding,
                            Encoding::RelativeOffset64 | Encoding::RelativeTwos
                        ) =>
                {
                    Some((b.channel.saturating_sub(1), b.number, deck, b.encoding))
                }
                _ => None,
            })
            .collect();
        if jogs.is_empty() {
            input.set_fast_path(None);
            return;
        }
        let bypass = self.jog_bypass.clone();
        input.set_fast_path(Some(Box::new(move |message| {
            let MidiMessage::ControlChange { channel, control, value } = *message else {
                return false;
            };
            let Some(&(_, _, deck, encoding)) =
                jogs.iter().find(|(c, n, ..)| *c == channel && *n == control)
            else {
                return false;
            };
            if bypass.load(std::sync::atomic::Ordering::Relaxed) & (1 << deck) != 0 {
                return false;
            }
            let steps = match encoding {
                Encoding::RelativeOffset64 => i32::from(value) - 64,
                _ if value < 64 => i32::from(value),
                _ => i32::from(value) - 128,
            };
            if let Ok(mut sender) = sender.lock() {
                sender.send(deck, steps);
            }
            true
        })));
    }

    /// Puts a message in the MIDI monitor.
    fn note_message(&mut self, message: MidiMessage, did: Text) {
        if !self.log_paused {
            self.log.push_front(LogLine { at: chrono::Local::now(), message, did });
            self.log.truncate(LOG_LINES);
        }
    }

    /// Forgets the lights `message` may have changed on the controller, so
    /// that they are sent again; `did` is what it does here. A pressed button
    /// may change any (a pad with Shift darkens, expecting its hot cue
    /// deleted); a turned knob or touched jog wheel only its own.
    fn lights_to_resend(&mut self, message: MidiMessage, did: &[ControlEvent]) {
        let jog = !did.is_empty()
            && did.iter().all(|e| matches!(e.action, Action::Deck(_, DeckAction::JogTouch)));
        let own = match message {
            MidiMessage::NoteOn { channel, note, .. } | MidiMessage::NoteOff { channel, note } => {
                if !jog {
                    self.sent.clear();
                }
                (0x90 | (channel & 0x0f), note)
            }
            MidiMessage::ControlChange { channel, control, .. } => {
                (0xb0 | (channel & 0x0f), control)
            }
            MidiMessage::PitchBend { .. } => return,
        };
        self.sent.remove(&own);
        if !self.touched.contains(&own) {
            self.touched.push(own);
        }
    }

    /// Reads pending MIDI messages. While learning, a finished binding is
    /// saved; otherwise messages become control events.
    pub fn poll(&mut self) -> Vec<ControlEvent> {
        let messages: Vec<MidiMessage> =
            self.input.as_ref().map(|i| i.messages().collect()).unwrap_or_default();
        let mut events = Vec::new();
        for message in messages {
            if self.learning_shift {
                self.note_message(message, tr("(learning Shift)"));
                let control = match message {
                    MidiMessage::NoteOn { channel, note, .. } => Some(ShiftControl {
                        message: MessageType::Note,
                        channel: channel + 1,
                        number: note,
                    }),
                    MidiMessage::ControlChange { channel, control, value } if value > 0 => {
                        Some(ShiftControl {
                            message: MessageType::Cc,
                            channel: channel + 1,
                            number: control,
                        })
                    }
                    _ => None,
                };
                if let Some(control) = control {
                    self.learning_shift = false;
                    let mut mapping = self.translator.mapping().clone();
                    if !mapping.shift_controls.contains(&control) {
                        mapping.shift_controls.push(control);
                    }
                    self.store(mapping);
                }
                continue;
            }
            if self.learner.is_some() {
                self.note_message(message, tr("(learning)"));
            }
            if let Some(learner) = self.learner.as_mut() {
                // Holding Shift while learning records a Shift combination.
                if self.translator.observe_shift(&message) {
                    continue;
                }
                if let Some(mut binding) = learner.feed(message) {
                    self.learner = None;
                    binding.shift = self.translator.shift_held();
                    let mut mapping = self.translator.mapping().clone();
                    mapping.bind(binding);
                    self.store(mapping);
                }
                continue;
            }
            let did = self.translator.translate(message);
            self.lights_to_resend(message, &did);
            let shift = match message {
                MidiMessage::NoteOn { channel, note, .. } | MidiMessage::NoteOff { channel, note } => {
                    self.translator.shift_button(MessageType::Note, channel + 1, note)
                }
                MidiMessage::ControlChange { channel, control, .. } => {
                    self.translator.shift_button(MessageType::Cc, channel + 1, control)
                }
                MidiMessage::PitchBend { .. } => None,
            };
            let text = match shift {
                Some(true) => tr("Shift on"),
                Some(false) => tr("Shift off"),
                None => describe(&did),
            };
            self.note_message(message, text);
            events.extend(did);
        }
        events
    }

    /// Sends LED and meter state; `value` gives 0–127 per feedback item.
    /// Each light shows what its button does now: with Shift held, the
    /// Shift function; in the deck's pad mode, that mode's.
    pub fn send_feedback(
        &mut self,
        value: impl Fn(Feedback) -> u8,
        pad_mode: impl Fn(usize) -> PadMode,
    ) {
        let shift_lights = self.port().is_some_and(numark::has_pad_steps);
        let colors = self.port().and_then(built_in::light_colors);
        let touched = std::mem::take(&mut self.touched);
        let Some(output) = self.output.as_ref() else { return };
        let shift = self.translator.shift_held();
        let lights = self.translator.mapping().lights(shift, pad_mode);
        for ((message, channel, number), shows) in lights {
            let status = match message {
                MessageType::Note => 0x90,
                MessageType::Cc => 0xb0,
                MessageType::PitchBend => continue,
            } | (channel.saturating_sub(1) & 0x0f);
            let mut v = shows.map_or(0, |f| value(f).min(127));
            // A lit button made Shift shows that instead.
            if shift_lights
                && let Some(held) = self.translator.shift_button(message, channel, number)
            {
                v = if held { 127 } else { 0 };
            }
            if v > 0
                && let Some(color) = colors.and_then(|color| color(message, channel, number))
            {
                v = color;
            }
            if self.sent.get(&(status, number)) != Some(&v) {
                self.sent.insert((status, number), v);
                // A switch's light going dark also switches it off: that
                // takes a real note off.
                let switch_off = v == 0
                    && message == MessageType::Note
                    && self.translator.mapping().is_switch(message, channel, number);
                let light = if switch_off { status & 0x8f } else { status };
                let message = [light, number, v];
                if touched.contains(&(status, number)) {
                    output.send_first(&message);
                } else {
                    output.send(&message);
                }
            }
        }
    }
}

/// A short, readable list of unsupported rekordbox functions.
fn summarize(names: &[String]) -> Text {
    let mut groups: Vec<Text> = Vec::new();
    for name in names {
        // Checked in this order: stem functions also contain "FX".
        let group = if name.contains("Part") || name.contains("Stems") {
            tr("stems")
        } else if name.starts_with("Drum") {
            tr("drum swap/roll")
        } else if name.contains("Panel") || name.starts_with("Area") || name.contains("Window") {
            tr("screen panels")
        } else if name.contains("Sampler") {
            tr("sampler extras")
        } else if name.starts_with("FX") || name.starts_with("CFX") {
            tr("beat FX extras")
        } else if name.contains("Keyboard") || name.contains("KeyShift") || name.starts_with("Key")
        {
            tr("key functions")
        } else if name.starts_with("Browse")
            || name.contains("Preview")
            || name.contains("Related")
            || name.contains("TagList")
            || name == "Discover"
        {
            tr("browser extras")
        } else if name.starts_with("Deck") || name.starts_with("DualDeck") || name == "Shift" {
            tr("deck select (handled by the controller)")
        } else {
            tr("other")
        };
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    if groups.is_empty() { tr("nothing") } else { Text::join(groups, ", ") }
}

/// An exported mapping. Some other `.toml` isn't taken for an empty one,
/// which would clear the controller's.
fn read_exported(path: &Path) -> anyhow::Result<Mapping> {
    let mapping = Mapping::load(path)?;
    anyhow::ensure!(!mapping.bindings.is_empty(), fill(tr("no controls in {}"), &[&path.display()]));
    Ok(mapping)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touching_the_jog_wheel_resends_no_lights() {
        let mapping = built_in::mapping_for("Party Mix").unwrap();
        let note_of = |wanted: DeckAction| {
            let is = |b: &&rofloxbox_control::Binding| {
                b.message == MessageType::Note && !b.shift && b.action == Action::Deck(0, wanted)
            };
            mapping.bindings.iter().find(is).map(|b| (b.channel - 1, b.number))
        };
        let play = note_of(DeckAction::PlayPause).unwrap();
        // One with a touch-sensitive wheel, on a note nothing else has.
        let jog = (play.0, 0x7e);
        let mut with_jog = mapping.clone();
        let mut touch = with_jog.bindings.iter().find(|b| b.message == MessageType::Note).unwrap().clone();
        (touch.channel, touch.number, touch.shift) = (jog.0 + 1, jog.1, false);
        touch.action = Action::Deck(0, DeckAction::JogTouch);
        with_jog.bindings.push(touch);
        let mut controller = Controller::default();
        controller.translator.set_mapping(with_jog);
        let mut left_after = |(channel, note): (u8, u8), down: bool| {
            controller.sent = [((0x90, 1), 127), ((0x90, 2), 0), ((0x90 | jog.0, jog.1), 127)].into();
            let message = if down {
                MidiMessage::NoteOn { channel, note, velocity: 127 }
            } else {
                MidiMessage::NoteOff { channel, note }
            };
            let did = controller.translator.translate(message);
            controller.lights_to_resend(message, &did);
            controller.sent.len()
        };
        assert_eq!((left_after(jog, true), left_after(jog, false)), (2, 2), "all but its own");
        assert_eq!((left_after(play, true), left_after(play, false)), (0, 0), "a button: all again");
    }

    #[test]
    fn an_exported_mapping_comes_back_whole() {
        let file = std::env::temp_dir().join(format!("mapping-{}.toml", std::process::id()));
        let mut mapping = built_in::mapping_for("Party Mix").unwrap();
        let fader = mapping.bindings.iter().find(|b| b.message == MessageType::Cc).unwrap().action;
        mapping.set_dead_zone(fader, 5);
        let mut controller = Controller::default();
        controller.translator.set_mapping(mapping.clone());
        controller.export_to(&file);
        assert_eq!(controller.error, None);
        assert_eq!(read_exported(&file).unwrap(), mapping);

        // Into another one, with nothing connected: nothing is saved.
        let mut other = Controller::default();
        other.import_from(&file);
        assert_eq!((other.error.clone(), other.mapping()), (None, &mapping));

        // A file that isn't a mapping leaves the mapping alone.
        for text in ["name = \"Čeština\"\n[text]\n", "not toml"] {
            std::fs::write(&file, text).unwrap();
            other.import_from(&file);
            assert!(other.error.is_some());
            assert_eq!(other.mapping(), &mapping);
        }
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn monitor_lines_say_what_a_message_did() {
        let mut translator = Translator::new(built_in::mapping_for("Party Mix").unwrap());
        let mut line = |message| {
            let did = describe(&translator.translate(message));
            let text = LogLine { at: chrono::Local::now(), message, did }.text();
            text.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")
        };
        let fader = MidiMessage::ControlChange { channel: 0, control: 0x1c, value: 64 };
        assert_eq!(line(fader), "Cc ch1 #1C = 64 deck1.volume 50.0 %");
        let play = MidiMessage::NoteOn { channel: 1, note: 0, velocity: 127 };
        assert_eq!(line(play), "Note ch2 #00 on 127 deck2.play_pause pressed");
        let unknown = MidiMessage::NoteOff { channel: 9, note: 0x7f };
        assert_eq!(line(unknown), "Note ch10 #7F off (not mapped)");
    }
}
