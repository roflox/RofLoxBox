//! Controller input for RofLoxBox: MIDI ports, mappings from MIDI messages to
//! actions, and learning mappings by moving controls.

mod action;
pub mod built_in;
mod hercules;
mod learn;
mod mapping;
mod lights;
mod midi;
pub mod numark;
pub mod pioneer;
pub mod rekordbox;

pub use action::{
    Action, ActionKind, DECKS, DeckAction, DeckFeedback, Feedback, GlobalAction, GlobalFeedback,
    PadMode, STEM_PARTS, stem_part,
};
pub use learn::Learner;
pub use mapping::{
    Binding, ControlEvent, Encoding, MAX_DEAD_ZONE, Mapping, MessageType, Output, ShiftControl, Translator, Value,
};
pub use lights::Lights;
pub use midi::{
    FastPath, MidiInput, MidiMessage, MidiOutput, input_ports, output_ports, port_model,
};
