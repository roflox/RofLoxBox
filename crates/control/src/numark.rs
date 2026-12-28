//! Numark controllers known out of the box.
//!
//! The Party Mix' messages: deck controls on channels 1 and 2, pads on 5
//! and 6, the mixer's and the browser's on 16. Its four pads send the same
//! notes in every pad mode, so they are bound to "the pad" of the deck's
//! mode. One PAD MODE button steps through four modes, a note for each.

use crate::action::{Action, DeckAction as D, DeckFeedback, Feedback, GlobalAction as G, PadMode};
use crate::mapping::{Binding, Encoding, Mapping, MessageType, Output};

/// The controllers with a mapping here, as they are listed.
pub const MODELS: [&str; 1] = ["Numark Party Mix"];

/// Steps the Party Mix' wheels send for a turn.
const PARTY_MIX_JOG_STEPS: u32 = 340;

/// Asks a Party Mix where its faders and knobs are.
const PARTY_MIX_STATUS: [u8; 7] = [0xF0, 0x00, 0x01, 0x3F, 0x38, 0x48, 0xF7];

fn is_party_mix(port: &str) -> bool {
    let name: String =
        port.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
    name.contains("PARTYMIX")
}

/// The mapping for the controller on `port`, if it is one known here.
pub fn mapping_for(port: &str) -> Option<Mapping> {
    is_party_mix(port).then(|| party_mix().renamed(port))
}

/// The message asking the controller on `port` for its control positions.
pub fn status_request(port: &str) -> Option<Vec<u8>> {
    is_party_mix(port).then(|| PARTY_MIX_STATUS.to_vec())
}

/// The Party Mix' headphone buttons (decks' channels), which keep their own
/// on and off.
const HEADPHONE_SWITCH: u8 = 0x1B;

/// What the Party Mix' one PAD MODE button sends on the pads' channels, a
/// note for each mode it steps to. The controller shows the mode itself, and
/// a note sent back would change it: these get no lights.
const PAD_MODES: [u8; 4] = [0x00, 0x0B, 0x0E, 0x18];

/// The steps of the PAD MODE button as the controller labels their lights,
/// in the order of [`pad_step`]'s steps.
pub const PAD_STEPS: [&str; 4] = ["CUE", "LOOP", "SAMPLER", "EFFECT"];

/// What the steps choose unless they are given something else.
const PAD_STEP_MODES: [PadMode; 4] =
    [PadMode::HotCue, PadMode::BeatLoop, PadMode::Sampler, PadMode::PadFx];

/// Whether the controller on `port` has a PAD MODE button with steps to
/// choose modes for.
pub fn has_pad_steps(port: &str) -> bool {
    is_party_mix(port)
}

fn step_binding(deck: usize, step: usize, mode: PadMode) -> Binding {
    Binding {
        action: Action::Deck(deck, D::PadMode(mode)),
        message: MessageType::Note,
        channel: 5 + deck as u8,
        number: PAD_MODES[step],
        encoding: Encoding::Button,
        lsb: None,
        invert: false,
        shift: false,
    }
}

fn at_step(binding: &Binding, deck: usize, step: usize) -> bool {
    binding.message == MessageType::Note
        && binding.channel == 5 + deck as u8
        && binding.number == PAD_MODES[step]
        && !binding.shift
}

/// The pad mode a step of deck 0 or 1's PAD MODE button chooses.
pub fn pad_step(mapping: &Mapping, deck: usize, step: usize) -> Option<PadMode> {
    mapping.bindings.iter().filter(|b| at_step(b, deck, step)).find_map(|b| match b.action {
        Action::Deck(d, D::PadMode(mode)) if d == deck => Some(mode),
        _ => None,
    })
}

/// Gives a step another mode. A mode another step had changes places with
/// this one's, so every step keeps one.
pub fn set_pad_step(mapping: &mut Mapping, deck: usize, step: usize, mode: PadMode) {
    let before = pad_step(mapping, deck, step);
    let other = (0..PAD_MODES.len())
        .find(|&s| s != step && pad_step(mapping, deck, s) == Some(mode));
    let action = Action::Deck(deck, D::PadMode(mode));
    mapping.bindings.retain(|b| !at_step(b, deck, step) && b.action != action);
    mapping.bindings.push(step_binding(deck, step, mode));
    if let (Some(other), Some(before)) = (other, before) {
        mapping.bindings.push(step_binding(deck, other, before));
    }
    fill_pad_steps(mapping);
}

/// Steps left with nothing (their mode was learned onto another) get their
/// usual mode, or the first usual one no step has.
fn fill_pad_steps(mapping: &mut Mapping) {
    for deck in 0..2 {
        for step in 0..PAD_MODES.len() {
            if mapping.bindings.iter().any(|b| at_step(b, deck, step)) {
                continue;
            }
            let free = |mode: &PadMode| {
                let action = Action::Deck(deck, D::PadMode(*mode));
                mapping.bindings.iter().all(|b| b.action != action)
            };
            let usual = std::iter::once(PAD_STEP_MODES[step]).chain(PAD_STEP_MODES).find(free);
            if let Some(mode) = usual {
                mapping.bindings.push(step_binding(deck, step, mode));
            }
        }
    }
}

/// Puts a mapping for the controller on `port` right where the controller is
/// special, however its controls came to be mapped (learned, or saved by an
/// earlier version): buttons that keep their own state, and notes that must
/// not be lit.
pub fn adapt(port: &str, mapping: &mut Mapping) {
    if !is_party_mix(port) {
        return;
    }
    for binding in &mut mapping.bindings {
        if binding.message == MessageType::Note
            && (1..=2).contains(&binding.channel)
            && binding.number == HEADPHONE_SWITCH
            && binding.encoding == Encoding::Button
        {
            binding.encoding = Encoding::Switch;
        }
    }
    mapping.outputs.retain(|o| {
        !(o.message == MessageType::Note
            && (5..=6).contains(&o.channel)
            && PAD_MODES.contains(&o.number))
    });
    fill_pad_steps(mapping);
}

fn party_mix() -> Mapping {
    use Encoding::{Absolute7, Button, RelativeTwos, Switch};
    use MessageType::{Cc, Note};
    let mut mapping =
        Mapping { jog_resolution: Some(PARTY_MIX_JOG_STEPS), ..Mapping::default() };
    let mut add = |action, message, channel, number, encoding| {
        mapping.bindings.push(Binding {
            action,
            message,
            channel,
            number,
            encoding,
            lsb: None,
            invert: false,
            shift: false,
        });
    };
    for deck in 0..2usize {
        let side = deck as u8;
        let (channel, pads) = (1 + side, 5 + side);
        for (action, note) in
            [(D::PlayPause, 0x00), (D::Cue, 0x01), (D::Sync, 0x02), (D::WheelScratch, 0x07)]
        {
            add(Action::Deck(deck, action), Note, channel, note, Button);
        }
        add(Action::Deck(deck, D::HeadphoneCue), Note, channel, HEADPHONE_SWITCH, Switch);
        for (action, control) in [
            (D::TempoFader, 0x09),
            (D::Trim, 0x17),
            (D::EqHigh, 0x18),
            (D::EqLow, 0x19),
            (D::Volume, 0x1C),
        ] {
            add(Action::Deck(deck, action), Cc, channel, control, Absolute7);
        }
        add(Action::Deck(deck, D::JogTurn), Cc, channel, 0x06, RelativeTwos);
        add(Action::Deck(deck, D::Load), Note, 16, 0x02 + side, Button);
        for (mode, note) in PAD_STEP_MODES.into_iter().zip(PAD_MODES) {
            add(Action::Deck(deck, D::PadMode(mode)), Note, pads, note, Button);
        }
        for pad in 0..4 {
            add(Action::Deck(deck, D::Pad(pad)), Note, pads, 0x14 + pad, Button);
        }
    }
    for (action, control) in [
        (G::Crossfader, 0x08),
        (G::MasterVolume, 0x0A),
        (G::HeadphoneVolume, 0x0C),
        (G::HeadphoneMix, 0x0D),
    ] {
        add(Action::Global(action), Cc, 16, control, Absolute7);
    }
    add(Action::Global(G::BrowseTurn), Cc, 16, 0x00, RelativeTwos);
    add(Action::Global(G::BrowsePress), Note, 16, 0x00, Button);

    for deck in 0..2usize {
        let (channel, pads) = (1 + deck as u8, 5 + deck as u8);
        let mut light = |feedback, channel, number| {
            mapping.outputs.push(Output {
                feedback: Feedback::Deck(deck, feedback),
                message: Note,
                channel,
                number,
                shift: false,
                mode: None,
            });
        };
        light(DeckFeedback::Playing, channel, 0x00);
        light(DeckFeedback::AtCue, channel, 0x01);
        light(DeckFeedback::Sync, channel, 0x02);
        light(DeckFeedback::WheelScratch, channel, 0x07);
        light(DeckFeedback::HeadphoneCue, channel, HEADPHONE_SWITCH);
        // Each pad's light shows the pad of the mode the deck is in.
        for pad in 0..4 {
            for feedback in [
                DeckFeedback::HotCueSet(pad),
                DeckFeedback::PadLit(PadMode::BeatLoop, pad),
                DeckFeedback::SamplerPlaying(pad),
                DeckFeedback::PadLit(PadMode::PadFx, pad),
                // Modes the PAD MODE button can be given instead.
                DeckFeedback::PadLit(PadMode::BeatJump, pad),
                DeckFeedback::PadLit(PadMode::Keyboard, pad),
                DeckFeedback::PadLit(PadMode::KeyShift, pad),
                DeckFeedback::StemOn(pad),
            ] {
                light(feedback, pads, 0x14 + pad);
            }
        }
    }
    mapping.offered = mapping.bindings.iter().map(|b| b.action.to_string()).collect();
    mapping
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{Translator, Value};
    use crate::midi::MidiMessage as M;

    #[test]
    fn found_by_its_port_name() {
        assert!(MODELS.iter().all(|m| mapping_for(m).is_some()));
        for port in ["Party Mix", "Numark PartyMix", "Numark Party Mix MIDI 1"] {
            assert_eq!(mapping_for(port).unwrap().name, port);
            assert!(status_request(port).is_some());
        }
        assert!(mapping_for("DDJ-GRV6").is_none() && status_request("DDJ-GRV6").is_none());
    }

    #[test]
    fn controls_do_what_they_say() {
        let mut midi = Translator::new(mapping_for("Party Mix").unwrap());
        let mut one = |message| {
            let events = midi.translate(message);
            assert_eq!(events.len(), 1, "{message:?}");
            (events[0].action, events[0].value)
        };
        let down = Value::Pressed(true);
        let on = |channel, note| M::NoteOn { channel, note, velocity: 127 };
        let cc = |channel, control, value| M::ControlChange { channel, control, value };
        assert_eq!(one(on(0, 0x00)), (Action::Deck(0, D::PlayPause), down));
        assert_eq!(one(on(1, 0x01)), (Action::Deck(1, D::Cue), down));
        assert_eq!(
            one(M::NoteOff { channel: 1, note: 0x01 }),
            (Action::Deck(1, D::Cue), Value::Pressed(false))
        );
        assert_eq!(one(on(1, 0x07)), (Action::Deck(1, D::WheelScratch), down));
        assert_eq!(one(on(15, 0x03)), (Action::Deck(1, D::Load), down));
        assert_eq!(one(on(4, 0x0B)), (Action::Deck(0, D::PadMode(PadMode::BeatLoop)), down));
        assert_eq!(one(on(5, 0x17)), (Action::Deck(1, D::Pad(3)), down));
        assert_eq!(one(cc(0, 0x06, 127)), (Action::Deck(0, D::JogTurn), Value::Relative(-1)));
        assert_eq!(one(cc(15, 0x00, 1)), (Action::Global(G::BrowseTurn), Value::Relative(1)));
        // The tempo fader's middle is exactly the track's tempo.
        assert_eq!(one(cc(0, 0x09, 64)), (Action::Deck(0, D::TempoFader), Value::Absolute(0.5)));
    }

    /// The headphone buttons say on and off, one press each; mappings saved
    /// with them as plain buttons are put right, other controllers' left.
    #[test]
    fn headphone_buttons_are_switches() {
        let built_in = mapping_for("Party Mix").unwrap();
        let mut saved = built_in.clone();
        for binding in saved.bindings.iter_mut().filter(|b| b.encoding == Encoding::Switch) {
            binding.encoding = Encoding::Button;
        }
        let plain = saved.clone();
        adapt("DDJ-GRV6", &mut saved);
        assert_eq!(saved, plain);
        adapt("Party Mix", &mut saved);
        assert_eq!(saved, built_in);
        let mut midi = Translator::new(saved);
        let cue = Action::Deck(1, D::HeadphoneCue);
        for _ in 0..2 {
            let on = midi.translate(M::NoteOn { channel: 1, note: 0x1B, velocity: 127 });
            assert_eq!((on[0].action, on[0].value), (cue, Value::Switched(true)));
            let off = midi.translate(M::NoteOff { channel: 1, note: 0x1B });
            assert_eq!((off[0].action, off[0].value), (cue, Value::Switched(false)));
        }
    }

    /// Another mode learned onto a step of PAD MODE: the step chooses it, the
    /// other steps stay, nothing is sent back to them, and its pads light.
    #[test]
    fn a_pad_mode_can_be_replaced() {
        let mut mapping = mapping_for("Party Mix").unwrap();
        let jump = Action::Deck(0, D::PadMode(PadMode::BeatJump));
        mapping.bind(Binding {
            action: jump,
            message: MessageType::Note,
            channel: 5,
            number: 0x0E,
            encoding: Encoding::Button,
            lsb: None,
            invert: false,
            shift: false,
        });
        let sent_back = |m: &Mapping| {
            m.outputs.iter().filter(|o| o.channel == 5 && PAD_MODES.contains(&o.number)).count()
        };
        assert_eq!(sent_back(&mapping), 1, "learning gives the step a light");
        adapt("Party Mix", &mut mapping);
        assert_eq!(sent_back(&mapping), 0);
        let pad = mapping
            .lights(false, |_| PadMode::BeatJump)
            .into_iter()
            .find(|(at, _)| *at == (MessageType::Note, 5, 0x14));
        let lit = Feedback::Deck(0, DeckFeedback::PadLit(PadMode::BeatJump, 0));
        assert_eq!(pad.unwrap().1, Some(lit));
        let mut midi = Translator::new(mapping);
        let mut step = |note| midi.translate(M::NoteOn { channel: 4, note, velocity: 127 })[0].action;
        assert_eq!(step(0x00), Action::Deck(0, D::PadMode(PadMode::HotCue)));
        assert_eq!(step(0x0B), Action::Deck(0, D::PadMode(PadMode::BeatLoop)));
        assert_eq!(step(0x0E), jump);
        assert_eq!(step(0x18), Action::Deck(0, D::PadMode(PadMode::PadFx)));
    }

    /// Every step always has a mode: chosen ones change places, and one
    /// emptied by learning is filled again.
    #[test]
    fn pad_steps_never_run_empty() {
        let steps = |m: &Mapping, deck| [0, 1, 2, 3].map(|s| pad_step(m, deck, s).unwrap());
        let mut mapping = mapping_for("Party Mix").unwrap();
        assert_eq!(steps(&mapping, 0), PAD_STEP_MODES);
        set_pad_step(&mut mapping, 0, 2, PadMode::BeatJump);
        use PadMode::{BeatJump, BeatLoop, HotCue, PadFx, Sampler, Stems};
        assert_eq!(steps(&mapping, 0), [HotCue, BeatLoop, BeatJump, PadFx]);
        assert_eq!(steps(&mapping, 1), PAD_STEP_MODES, "the other deck stays");
        set_pad_step(&mut mapping, 0, 0, PadFx);
        assert_eq!(steps(&mapping, 0), [PadFx, BeatLoop, BeatJump, HotCue]);
        set_pad_step(&mut mapping, 0, 3, Stems);
        set_pad_step(&mut mapping, 0, 3, Stems);
        assert_eq!(steps(&mapping, 0), [PadFx, BeatLoop, BeatJump, Stems]);

        // Jump learned onto EFFECT, then onto SAMPLER: EFFECT was left empty.
        let mut mapping = mapping_for("Party Mix").unwrap();
        mapping.bind(step_binding(0, 3, BeatJump));
        mapping.bind(step_binding(0, 2, BeatJump));
        assert_eq!(pad_step(&mapping, 0, 3), None);
        adapt("Party Mix", &mut mapping);
        let modes = steps(&mapping, 0);
        assert_eq!(modes, [HotCue, BeatLoop, BeatJump, PadFx]);
        assert!(!modes.contains(&Sampler));
        let before = mapping.clone();
        adapt("Party Mix", &mut mapping);
        assert_eq!(mapping, before);
    }

    /// One SCRATCH button for both decks, the other as Shift: each does only
    /// that, also after the mapping is loaded again.
    #[test]
    fn one_scratch_button_can_be_shift() {
        let built_in = mapping_for("Party Mix").unwrap();
        let mut mapping = built_in.clone();
        let both = Action::Global(G::WheelScratch);
        let scratch = built_in.binding_for(Action::Deck(0, D::WheelScratch)).unwrap().clone();
        mapping.bind(Binding { action: both, ..scratch });
        let shift = crate::ShiftControl { message: MessageType::Note, channel: 2, number: 0x07 };
        mapping.shift_controls.push(shift);
        mapping.bind(Binding {
            action: Action::Global(G::MasterCue),
            shift: true,
            ..built_in.binding_for(Action::Deck(0, D::Sync)).unwrap().clone()
        });
        mapping.add_new_functions(&built_in);
        adapt("Party Mix", &mut mapping);
        let lights = mapping.lights(false, |_| PadMode::HotCue);
        let light = lights.iter().find(|(at, _)| *at == (MessageType::Note, 1, 0x07));
        assert_eq!(light.unwrap().1, both.feedback());

        let mut midi = Translator::new(mapping);
        let on = |channel, note| M::NoteOn { channel, note, velocity: 127 };
        let does = |events: Vec<crate::ControlEvent>| -> Vec<Action> {
            events.into_iter().map(|e| e.action).collect()
        };
        assert_eq!(does(midi.translate(on(0, 0x07))), [both]);
        assert_eq!(does(midi.translate(on(0, 0x02))), [Action::Deck(0, D::Sync)]);
        assert!(midi.translate(on(1, 0x07)).is_empty(), "Shift itself does nothing");
        assert_eq!(does(midi.translate(on(0, 0x02))), [Action::Global(G::MasterCue)]);
        midi.translate(M::NoteOff { channel: 1, note: 0x07 });
        assert_eq!(does(midi.translate(on(0, 0x02))), [Action::Deck(0, D::Sync)]);
        // A button that only tells of presses: each turns Shift on or off.
        for held in [true, false, true, false] {
            midi.translate(on(1, 0x07));
            assert_eq!(midi.shift_button(MessageType::Note, 2, 0x07), Some(held));
        }
        assert_eq!(does(midi.translate(on(0, 0x02))), [Action::Deck(0, D::Sync)]);
    }

    /// No control does two things, and it reads back as it was written.
    #[test]
    fn mapping_is_sound() {
        let mapping = mapping_for("Party Mix").unwrap();
        for (i, a) in mapping.bindings.iter().enumerate() {
            for b in &mapping.bindings[i + 1..] {
                assert_ne!(
                    (a.message, a.channel, a.number),
                    (b.message, b.channel, b.number),
                    "{} and {}",
                    a.action,
                    b.action
                );
            }
        }
        let text = toml::to_string_pretty(&mapping).unwrap();
        assert_eq!(toml::from_str::<Mapping>(&text).unwrap(), mapping);
    }

    #[test]
    fn pad_lights_follow_the_mode() {
        let mapping = mapping_for("Party Mix").unwrap();
        let first = |mode| {
            let lights = mapping.lights(false, |_| mode);
            lights.into_iter().find(|(at, _)| *at == (MessageType::Note, 5, 0x14)).unwrap().1
        };
        let deck1 = |f| Some(Feedback::Deck(0, f));
        assert_eq!(first(PadMode::HotCue), deck1(DeckFeedback::HotCueSet(0)));
        assert_eq!(first(PadMode::Sampler), deck1(DeckFeedback::SamplerPlaying(0)));
        assert_eq!(
            first(PadMode::BeatLoop),
            deck1(DeckFeedback::PadLit(PadMode::BeatLoop, 0))
        );
    }
}
