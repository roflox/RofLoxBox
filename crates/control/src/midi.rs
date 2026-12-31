//! MIDI input ports.

use rofloxbox_lang::{data, fill, tr};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Result, anyhow};

/// A channel voice message (channel 0–15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiMessage {
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
    },
    ControlChange {
        channel: u8,
        control: u8,
        value: u8,
    },
    /// 14-bit value, 8192 = center.
    PitchBend {
        channel: u8,
        value: u16,
    },
}

impl MidiMessage {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let (&status, data) = bytes.split_first()?;
        let channel = status & 0x0f;
        let d0 = data.first().copied().unwrap_or(0) & 0x7f;
        let d1 = data.get(1).copied().unwrap_or(0) & 0x7f;
        Some(match status & 0xf0 {
            0x90 if d1 > 0 => MidiMessage::NoteOn { channel, note: d0, velocity: d1 },
            0x90 | 0x80 => MidiMessage::NoteOff { channel, note: d0 },
            0xb0 => MidiMessage::ControlChange { channel, control: d0, value: d1 },
            0xe0 => MidiMessage::PitchBend { channel, value: u16::from(d1) << 7 | u16::from(d0) },
            _ => return None,
        })
    }
}

/// Names of the MIDI input ports present now. Two controllers of one model
/// call themselves the same: the second is "… #2", for as long as it stays
/// plugged in.
pub fn input_ports() -> Vec<String> {
    let Ok(input) = midir::MidiInput::new("RofLoxBox") else { return Vec::new() };
    named_inputs(&input).into_iter().map(|(_, name)| name).collect()
}

/// The input ports with their names, each name once.
fn named_inputs(input: &midir::MidiInput) -> Vec<(midir::MidiInputPort, String)> {
    /// The names given, by port id.
    static GIVEN: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let ports: Vec<_> = input
        .ports()
        .into_iter()
        .filter_map(|port| input.port_name(&port).ok().map(|name| (port, name)))
        .collect();
    let present: Vec<(String, String)> =
        ports.iter().map(|(port, name)| (port.id(), name.clone())).collect();
    let names = {
        let mut given = GIVEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *given = distinct(&present, &given);
        given.iter().map(|(_, name)| name.clone()).collect::<Vec<_>>()
    };
    ports.into_iter().zip(names).map(|((port, _), name)| (port, name)).collect()
}

/// A name of its own for each of `present` (port id, name); one that had a
/// name in `given` keeps it, whatever was unplugged beside it.
fn distinct(present: &[(String, String)], given: &[(String, String)]) -> Vec<(String, String)> {
    let mut names: Vec<Option<String>> = Vec::with_capacity(present.len());
    for (id, name) in present {
        let kept = given
            .iter()
            .find(|(i, n)| i == id && port_model(n) == port_model(name))
            .map(|(_, n)| n.clone())
            .filter(|n| !names.contains(&Some(n.clone())));
        names.push(kept);
    }
    for (i, (_, name)) in present.iter().enumerate() {
        if names[i].is_none() {
            let numbered = (2..).map(|n| format!("{name}{NUMBER}{n}"));
            names[i] = std::iter::once(name.clone())
                .chain(numbered)
                .find(|n| !names.contains(&Some(n.clone())));
        }
    }
    present.iter().zip(names).map(|((id, _), n)| (id.clone(), n.unwrap_or_default())).collect()
}

/// Before the number of a second port of the same name.
const NUMBER: &str = " #";

/// What the port calls itself, without the number [`input_ports`] gave it.
pub fn port_model(port: &str) -> &str {
    match port.rsplit_once(NUMBER) {
        Some((name, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => port,
    }
}

/// An open MIDI input. Messages arrive on [`MidiInput::messages`]; `wake`
/// runs after each message so a UI can redraw immediately.
/// Runs on the MIDI thread for every message before the UI sees it;
/// returning `true` takes the message (the UI never gets it). Used for jog
/// wheels, which must not wait for the next screen refresh.
pub type FastPath = Box<dyn FnMut(&MidiMessage) -> bool + Send>;

pub struct MidiInput {
    port: String,
    fast: std::sync::Arc<std::sync::Mutex<Option<FastPath>>>,
    messages: Receiver<MidiMessage>,
    _connection: midir::MidiInputConnection<Sender<MidiMessage>>,
}

impl MidiInput {
    pub fn open(port_name: &str, wake: impl Fn() + Send + 'static) -> Result<Self> {
        let mut input = midir::MidiInput::new("RofLoxBox")?;
        input.ignore(midir::Ignore::All);
        let port = named_inputs(&input)
            .into_iter()
            .find_map(|(port, name)| (name == port_name).then_some(port))
            .ok_or_else(|| anyhow!(fill(tr("MIDI port {} not found"), &[&data(port_name.to_owned())])))?;
        let (tx, messages) = channel();
        let fast: std::sync::Arc<std::sync::Mutex<Option<FastPath>>> = Default::default();
        let hook = fast.clone();
        let connection = input
            .connect(
                &port,
                "rofloxbox-in",
                move |_, bytes, tx: &mut Sender<MidiMessage>| {
                    if let Some(message) = MidiMessage::parse(bytes) {
                        let taken = hook
                            .lock()
                            .ok()
                            .and_then(|mut f| f.as_mut().map(|f| f(&message)))
                            .unwrap_or(false);
                        if !taken {
                            let _ = tx.send(message);
                            wake();
                        }
                    }
                },
                tx,
            )
            .map_err(|err| anyhow!(fill(tr("connecting to {}: {}"), &[&data(port_name.to_owned()), &data(err.to_string())])))?;
        Ok(Self { port: port_name.to_owned(), fast, messages, _connection: connection })
    }

    /// Installs (or with `None` removes) the [`FastPath`].
    pub fn set_fast_path(&self, fast: Option<FastPath>) {
        if let Ok(mut slot) = self.fast.lock() {
            *slot = fast;
        }
    }

    pub fn port(&self) -> &str {
        &self.port
    }

    pub fn messages(&self) -> impl Iterator<Item = MidiMessage> + '_ {
        self.messages.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_of_a_model_keep_their_names() {
        let port = |id: &str| (id.to_owned(), "DDJ-400".to_owned());
        let names = |all: &[(String, String)]| all.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>();
        let both = distinct(&[port("a"), port("b")], &[]);
        assert_eq!(names(&both), ["DDJ-400", "DDJ-400 #2"]);
        // The first unplugged: the second is still the second.
        let left = distinct(&[port("b")], &both);
        assert_eq!(names(&left), ["DDJ-400 #2"]);
        // Plugged in again, listed the other way round.
        assert_eq!(names(&distinct(&[port("b"), port("a")], &left)), ["DDJ-400 #2", "DDJ-400"]);
        assert_eq!(port_model("DDJ-400 #2"), "DDJ-400");
        assert_eq!(port_model("Mix #1 Pro"), "Mix #1 Pro");
    }

    #[test]
    fn parses_messages() {
        assert_eq!(
            MidiMessage::parse(&[0x91, 0x0b, 0x7f]),
            Some(MidiMessage::NoteOn { channel: 1, note: 0x0b, velocity: 0x7f })
        );
        assert_eq!(
            MidiMessage::parse(&[0x90, 0x0b, 0x00]),
            Some(MidiMessage::NoteOff { channel: 0, note: 0x0b })
        );
        assert_eq!(
            MidiMessage::parse(&[0xb6, 0x1f, 0x40]),
            Some(MidiMessage::ControlChange { channel: 6, control: 0x1f, value: 0x40 })
        );
        assert_eq!(
            MidiMessage::parse(&[0xe0, 0x00, 0x40]),
            Some(MidiMessage::PitchBend { channel: 0, value: 8192 })
        );
        assert_eq!(MidiMessage::parse(&[0xf8]), None);
    }
}

/// Names of the MIDI output ports present now.
pub fn output_ports() -> Vec<String> {
    let Ok(output) = midir::MidiOutput::new("RofLoxBox") else { return Vec::new() };
    output.ports().iter().filter_map(|port| output.port_name(port).ok()).collect()
}

/// An open MIDI output, for LEDs and meters.
pub struct MidiOutput {
    connection: midir::MidiOutputConnection,
}

impl MidiOutput {
    /// Opens the output port with `name`, or failing that, the first one
    /// whose name contains it (inputs and outputs are often named alike).
    /// Of two alike, the one as far down the list as the input called `name`.
    pub fn open(name: &str) -> Result<Self> {
        let output = midir::MidiOutput::new("RofLoxBox")?;
        let ports = output.ports();
        let model = port_model(name);
        let nth = midir::MidiInput::new("RofLoxBox").map_or(0, |input| {
            named_inputs(&input)
                .iter()
                .filter(|(_, n)| port_model(n) == model)
                .position(|(_, n)| n == name)
                .unwrap_or(0)
        });
        let find = |matches: &dyn Fn(&str) -> bool| {
            let mut alike =
                ports.iter().filter(|p| output.port_name(p).is_ok_and(|n| matches(&n)));
            let first = alike.next()?;
            if nth == 0 { Some(first) } else { alike.nth(nth - 1) }
        };
        let port = find(&|n| n == model)
            .or_else(|| find(&|n| n.contains(model) || model.contains(n)))
            .ok_or_else(|| anyhow!(fill(tr("no MIDI output for {}"), &[&data(name.to_owned())])))?
            .clone();
        let connection = output
            .connect(&port, "rofloxbox-out")
            .map_err(|err| anyhow!(fill(tr("connecting to {}: {}"), &[&data(name.to_owned()), &data(err.to_string())])))?;
        Ok(Self { connection })
    }

    pub fn send(&mut self, bytes: &[u8]) {
        let _ = self.connection.send(bytes);
    }
}
