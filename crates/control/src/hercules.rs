//! Hercules controllers known out of the box.
//!
//! The DJControl Inpulse 500's messages: the mixer's middle and the browser
//! on channel 1, the decks on 2 and 3, the pads on 7 and 8. With SHIFT held
//! the controller itself sends most controls three channels up, and the pads
//! eight notes up. Its pads send other notes in each of their eight modes,
//! and it lights the mode buttons itself.

use crate::action::{Action, DeckAction as D, DeckFeedback as F, Feedback, GlobalAction as G, PadMode};
use crate::mapping::{Binding, Encoding, Mapping, MessageType, Output, ShiftControl};

/// The controllers with a mapping here, as they are listed.
pub const MODELS: [&str; 1] = ["Hercules DJControl Inpulse 500"];

/// Steps the wheels send for a turn.
const JOG_STEPS: u32 = 720;

/// Asks the controller where its faders and knobs are.
const STATUS: [u8; 3] = [0xB0, 0x7F, 0x7F];

/// What the pads do in the controller's modes 1–8, sixteen notes each.
/// SLICER has the stems, which the controller has no button for.
const PAD_MODES: [PadMode; 8] = [
    PadMode::HotCue,
    PadMode::BeatLoop,
    PadMode::Stems,
    PadMode::Sampler,
    PadMode::Keyboard,
    PadMode::KeyShift,
    PadMode::PadFx,
    PadMode::BeatJump,
];

/// The first mode button's note; the others follow.
const MODE_BUTTONS: u8 = 0x0F;

/// A deck's channel, its channel with SHIFT, and its pads'.
fn channels(deck: usize) -> (u8, u8, u8) {
    let side = deck as u8;
    (2 + side, 5 + side, 7 + side)
}

fn is_inpulse_500(port: &str) -> bool {
    let name: String =
        port.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
    name.contains("INPULSE500")
}

/// The mapping for the controller on `port`, if it is one known here.
pub fn mapping_for(port: &str) -> Option<Mapping> {
    is_inpulse_500(port).then(|| inpulse_500().renamed(port))
}

/// The message asking the controller on `port` for its control positions.
pub fn status_request(port: &str) -> Option<Vec<u8>> {
    is_inpulse_500(port).then(|| STATUS.to_vec())
}

/// The colours of the lights on `port`, if it has any.
pub fn light_colors(port: &str) -> Option<fn(MessageType, u8, u8) -> Option<u8>> {
    is_inpulse_500(port).then_some(pad_color as _)
}

/// The value lighting a pad in its mode's colour; other lights have none.
fn pad_color(message: MessageType, channel: u8, number: u8) -> Option<u8> {
    const RED: u8 = 0x60;
    const ORANGE: u8 = 0x74;
    const YELLOW: u8 = 0x7C;
    const GREEN: u8 = 0x1C;
    const CYAN: u8 = 0x1F;
    const BLUE: u8 = 0x03;
    const PURPLE: u8 = 0x42;
    const PINK: u8 = 0x63;
    if message != MessageType::Note || !(7..=8).contains(&channel) {
        return None;
    }
    Some(match PAD_MODES.get(usize::from(number / 16))? {
        PadMode::HotCue => GREEN,
        PadMode::BeatLoop => ORANGE,
        // Vocals, instruments, bass, drums, as on the screen.
        PadMode::Stems => [YELLOW, GREEN, BLUE, RED][usize::from(number % 4)],
        PadMode::Sampler => PURPLE,
        PadMode::Keyboard => YELLOW,
        PadMode::KeyShift => BLUE,
        PadMode::PadFx => PINK,
        PadMode::BeatJump => CYAN,
    })
}

fn inpulse_500() -> Mapping {
    use Encoding::{Absolute7, Absolute14, Button, RelativeTwos};
    use MessageType::{Cc, Note};
    let mut mapping = Mapping { jog_resolution: Some(JOG_STEPS), ..Mapping::default() };
    let mut add = |action, message, channel, number, encoding| {
        mapping.bindings.push(Binding {
            action,
            message,
            channel,
            number,
            encoding,
            // The fine half of a knob or fader is 32 controllers up.
            lsb: (encoding == Absolute14).then_some(number + 0x20),
            invert: false,
            shift: false,
        });
    };
    for deck in 0..2usize {
        let (channel, shifted, pads) = channels(deck);
        for (action, note) in [
            (D::Slip, 0x01),
            (D::Quantize, 0x02),
            (D::Vinyl, 0x03),
            (D::Sync, 0x05),
            (D::Cue, 0x06),
            (D::PlayPause, 0x07),
            (D::JogTouch, 0x08),
            (D::LoopIn, 0x09),
            (D::LoopOut, 0x0A),
            (D::HeadphoneCue, 0x0C),
            (D::Load, 0x0D),
            (D::AutoLoop, 0x2C),
        ] {
            add(Action::Deck(deck, action), Note, channel, note, Button);
        }
        for (action, note) in [
            (D::KeyLock, 0x02),
            (D::TempoRangeCycle, 0x03),
            (D::KeySync, 0x05),
            (D::JumpToStart, 0x06),
            // SHIFT pressed with a hand on the wheel: letting go comes here.
            (D::JogTouch, 0x08),
            (D::LoopResizeHalf, 0x09),
            (D::LoopResizeDouble, 0x0A),
            (D::ReloopExit, 0x2C),
        ] {
            add(Action::Deck(deck, action), Note, shifted, note, Button);
        }
        for (action, control) in
            [(D::EqLow, 0x02), (D::EqMid, 0x03), (D::EqHigh, 0x04), (D::Trim, 0x05)]
        {
            add(Action::Deck(deck, action), Cc, channel, control, Absolute14);
        }
        add(Action::Deck(deck, D::Filter), Cc, channel, 0x01, Absolute7);
        // The faders work with SHIFT held too.
        for channel in [channel, shifted] {
            add(Action::Deck(deck, D::Volume), Cc, channel, 0x00, Absolute14);
            add(Action::Deck(deck, D::TempoFader), Cc, channel, 0x08, Absolute14);
        }
        add(Action::Deck(deck, D::JogTurn), Cc, channel, 0x09, RelativeTwos);
        add(Action::Deck(deck, D::JogScratch), Cc, channel, 0x0A, RelativeTwos);
        for control in [0x09, 0x0A] {
            add(Action::Deck(deck, D::JogSearch), Cc, shifted, control, RelativeTwos);
        }
        add(Action::Deck(deck, D::LoopSizeTurn), Cc, channel, 0x0E, RelativeTwos);
        for (i, mode) in (0u8..).zip(PAD_MODES) {
            add(Action::Deck(deck, D::PadMode(mode)), Note, channel, MODE_BUTTONS + i, Button);
            for (pad, shift) in (0..8).flat_map(|pad| [(pad, false), (pad, true)]) {
                let Some(action) = mode.pad_action(pad, shift) else { continue };
                let note = 16 * i + pad + if shift { 8 } else { 0 };
                add(Action::Deck(deck, action), Note, pads, note, Button);
            }
        }
    }
    add(Action::Global(G::Crossfader), Cc, 1, 0x00, Absolute7);
    add(Action::Global(G::BrowseTurn), Cc, 1, 0x01, RelativeTwos);
    add(Action::Global(G::BrowsePress), Note, 1, 0x00, Button);
    // With SHIFT.
    add(Action::Global(G::Zoom), Cc, 4, 0x01, RelativeTwos);
    add(Action::Global(G::SwitchFocus), Note, 4, 0x00, Button);
    // FILTER / FX 1–4: the Beat FX, which have no other controls.
    for (note, action) in (0x14..).zip([G::FxOn, G::FxTypeNext, G::FxBeatDown, G::FxBeatUp]) {
        add(Action::Global(action), Note, 1, note, Button);
    }

    // Every button's own light shows its function; the mode buttons' are the
    // controller's, and LOAD has none.
    let mut light = |feedback, message, channel, number| {
        mapping.outputs.push(Output {
            feedback,
            message,
            channel,
            number,
            shift: false,
            mode: None,
        });
    };
    for binding in &mapping.bindings {
        let own = matches!(binding.action, Action::Deck(_, D::PadMode(_) | D::Load));
        if binding.message == Note
            && !own
            && let Some(feedback) = binding.action.feedback()
        {
            light(feedback, Note, binding.channel, binding.number);
        }
    }
    for deck in 0..2usize {
        let (channel, shifted, _) = channels(deck);
        // PLAY stays lit with SHIFT held, and so does the deck's number.
        light(Feedback::Deck(deck, F::Playing), Note, shifted, 0x07);
        light(Feedback::Deck(deck, F::Playing), Note, channel, 0x30);
        light(Feedback::Deck(deck, F::Level), Cc, channel, 0x40);
    }
    // SHIFT itself. What it changes comes on channels of its own, so the
    // built-in functions don't need it; ones the user maps with it do.
    mapping.shift_controls = (0..2)
        .map(|deck| ShiftControl { message: Note, channel: channels(deck).0, number: 0x04 })
        .collect();
    mapping.offered = mapping.bindings.iter().map(|b| b.action.to_string()).collect();
    mapping
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{Translator, Value};
    use crate::midi::MidiMessage as M;

    const PORT: &str = "DJControl Inpulse 500";

    #[test]
    fn found_by_its_port_name() {
        for port in [PORT, MODELS[0], "DJControl Inpulse 500 MIDI 1"] {
            assert_eq!(mapping_for(port).unwrap().name, port);
            assert!(status_request(port).is_some() && light_colors(port).is_some());
        }
        for port in ["DJControl Inpulse 300", "Numark Party Mix", "DDJ-GRV6"] {
            assert!(mapping_for(port).is_none() && status_request(port).is_none());
            assert!(light_colors(port).is_none());
        }
    }

    #[test]
    fn controls_do_what_they_say() {
        let mut midi = Translator::new(mapping_for(PORT).unwrap());
        let mut one = |message| {
            let events = midi.translate(message);
            assert_eq!(events.len(), 1, "{message:?}");
            (events[0].action, events[0].value)
        };
        let down = Value::Pressed(true);
        let on = |channel, note| M::NoteOn { channel, note, velocity: 127 };
        let cc = |channel, control, value| M::ControlChange { channel, control, value };
        assert_eq!(one(on(1, 0x07)), (Action::Deck(0, D::PlayPause), down));
        assert_eq!(one(on(2, 0x06)), (Action::Deck(1, D::Cue), down));
        assert_eq!(one(on(4, 0x06)), (Action::Deck(0, D::JumpToStart), down));
        assert_eq!(one(on(6, 0x02)), (Action::Deck(0, D::HotCue(2)), down));
        assert_eq!(one(on(7, 0x0A)), (Action::Deck(1, D::HotCueDelete(2)), down));
        assert_eq!(one(on(6, 0x6F)), (Action::Deck(0, D::PadFx(15)), down));
        assert_eq!(one(on(7, 0x77)), (Action::Deck(1, D::BeatJump(7)), down));
        let mode = D::PadMode(PadMode::Sampler);
        assert_eq!(one(on(1, 0x12)), (Action::Deck(0, mode), down));
        assert_eq!(one(cc(1, 0x09, 127)), (Action::Deck(0, D::JogTurn), Value::Relative(-1)));
        assert_eq!(one(cc(2, 0x0A, 2)), (Action::Deck(1, D::JogScratch), Value::Relative(2)));
        assert_eq!(one(cc(1, 0x0E, 1)), (Action::Deck(0, D::LoopSizeTurn), Value::Relative(1)));
        assert_eq!(one(cc(0, 0x01, 127)), (Action::Global(G::BrowseTurn), Value::Relative(-1)));
        // The middle is exactly the track's tempo, the ends all the way;
        // with SHIFT held as well.
        for channel in [1, 4] {
            let tempo = |v| (Action::Deck(0, D::TempoFader), Value::Absolute(v));
            assert_eq!(one(cc(channel, 0x08, 64)), tempo(0.5));
            one(cc(channel, 0x08, 127));
            assert_eq!(one(cc(channel, 0x28, 127)), tempo(1.0));
        }
    }

    /// Both SHIFT buttons are known as such, and the functions the controller
    /// sends elsewhere with SHIFT still work while one is held.
    #[test]
    fn shift_is_a_shift_button() {
        let mut midi = Translator::new(mapping_for(PORT).unwrap());
        for (channel, deck) in [(1, 0), (2, 1)] {
            assert!(midi.translate(M::NoteOn { channel, note: 0x04, velocity: 127 }).is_empty());
            assert!(midi.shift_held());
            let cue = M::NoteOn { channel: channel + 3, note: 0x06, velocity: 127 };
            assert_eq!(midi.translate(cue)[0].action, Action::Deck(deck, D::JumpToStart));
            midi.translate(M::NoteOff { channel, note: 0x04 });
            assert!(!midi.shift_held());
        }
    }

    /// No control does two things, and it reads back as it was written.
    #[test]
    fn mapping_is_sound() {
        let mapping = mapping_for(PORT).unwrap();
        for (i, a) in mapping.bindings.iter().enumerate() {
            for b in &mapping.bindings[i + 1..] {
                let at = |b: &Binding| (b.message, b.channel, b.number);
                assert_ne!(at(a), at(b), "{} and {}", a.action, b.action);
                assert!(a.lsb.is_none() || (b.message, b.channel, Some(b.number)) != (a.message, a.channel, a.lsb));
            }
        }
        for (i, a) in mapping.outputs.iter().enumerate() {
            for b in &mapping.outputs[i + 1..] {
                assert_ne!((a.message, a.channel, a.number), (b.message, b.channel, b.number));
            }
        }
        let text = toml::to_string_pretty(&mapping).unwrap();
        assert_eq!(toml::from_str::<Mapping>(&text).unwrap(), mapping);
    }

    #[test]
    fn lights_answer_the_right_buttons() {
        let mapping = mapping_for(PORT).unwrap();
        let lights = mapping.lights(false, |_| PadMode::HotCue);
        let shows = |channel, note| {
            lights.iter().find(|(at, _)| *at == (MessageType::Note, channel, note)).and_then(|l| l.1)
        };
        assert_eq!(shows(2, 0x07), Some(Feedback::Deck(0, F::Playing)));
        assert_eq!(shows(8, 0x03), Some(Feedback::Deck(1, F::HotCueSet(3))));
        // Pads of the other modes keep their lights ready.
        assert_eq!(shows(7, 0x31), Some(Feedback::Deck(0, F::SamplerPlaying(1))));
        // Nothing is sent back to the mode buttons.
        assert!((0..8).all(|i| shows(2, MODE_BUTTONS + i).is_none()));
        // Pads are lit in colour, the other lights plainly.
        let colors = light_colors(PORT).unwrap();
        assert_eq!(colors(MessageType::Note, 8, 0x03), Some(0x1C));
        assert_eq!(colors(MessageType::Note, 7, 0x23), Some(0x60), "the drums");
        assert_eq!(colors(MessageType::Note, 2, 0x07), None);
        assert_eq!(colors(MessageType::Cc, 7, 0x03), None);
    }
}
