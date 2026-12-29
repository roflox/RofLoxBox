//! A controller's lights, sent from a thread of their own: the controller
//! can take a millisecond or more for each, which the screen must not wait
//! for.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

use anyhow::Result;

use crate::midi::MidiOutput;

/// The way to a controller's lights. Dropping it closes the port; what is
/// still waiting is left out.
pub struct Lights {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Vec<u8>>,
    closed: bool,
}

impl Lights {
    /// Opens the output port called `name` (see [`MidiOutput::open`]).
    pub fn open(name: &str) -> Result<Self> {
        let mut output = MidiOutput::open(name)?;
        Self::start(move |message| output.send(message))
    }

    fn start(mut send: impl FnMut(&[u8]) + Send + 'static) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let thread = std::thread::Builder::new().name("lights".into()).spawn({
            let shared = shared.clone();
            move || {
                while let Some(message) = shared.next() {
                    send(&message);
                }
            }
        })?;
        Ok(Self { shared, thread: Some(thread) })
    }

    /// Sends a message after those waiting. A light still waiting takes the
    /// new state in its place.
    pub fn send(&self, message: &[u8]) {
        self.shared.change(|queue| match queue.position(message) {
            Some(i) => queue.waiting[i] = message.to_vec(),
            None => queue.waiting.push_back(message.to_vec()),
        });
    }

    /// Sends a light's state before all that is waiting.
    pub fn send_first(&self, message: &[u8]) {
        self.shared.change(|queue| {
            if let Some(i) = queue.position(message) {
                queue.waiting.remove(i);
            }
            queue.waiting.push_front(message.to_vec());
        });
    }
}

impl Drop for Lights {
    /// Returns once the port is closed: Windows opens one only once at a
    /// time.
    fn drop(&mut self) {
        self.shared.change(|queue| queue.closed = true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut Queue)) {
        change(&mut self.lock());
        self.changed.notify_one();
    }

    /// Waits for the next message to send; `None` once closed.
    fn next(&self) -> Option<Vec<u8>> {
        let idle = |queue: &mut Queue| queue.waiting.is_empty() && !queue.closed;
        let mut queue =
            self.changed.wait_while(self.lock(), idle).unwrap_or_else(|e| e.into_inner());
        if queue.closed { None } else { queue.waiting.pop_front() }
    }
}

impl Queue {
    /// Where the light `message` is for is waiting.
    fn position(&self, message: &[u8]) -> Option<usize> {
        let light = light(message)?;
        self.waiting.iter().position(|m| self::light(m) == Some(light))
    }
}

/// The light a message is for (status, number); `None` for others, which
/// are all sent. A note off is for the same light as a note on.
fn light(message: &[u8]) -> Option<(u8, u8)> {
    match *message {
        [status, number, _] => match status & 0xf0 {
            0x80 | 0x90 => Some((0x90 | (status & 0x0f), number)),
            0xb0 => Some((status, number)),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    const SOON: Duration = Duration::from_secs(5);

    /// Lights on a controller that takes each message only when let: what
    /// it got, and the way to let it take one.
    fn slow_controller() -> (Lights, Receiver<Vec<u8>>, Sender<()>) {
        let (got, received) = channel();
        let (allow, allowed) = channel();
        let lights = Lights::start(move |message| {
            let _ = got.send(message.to_vec());
            let _ = allowed.recv();
        });
        (lights.unwrap(), received, allow)
    }

    /// Sends `first`, which the controller is then busy with.
    fn busy(lights: &Lights, received: &Receiver<Vec<u8>>, first: &[u8]) {
        lights.send(first);
        assert_eq!(received.recv_timeout(SOON).unwrap(), first);
    }

    #[test]
    fn a_waiting_light_ends_up_in_its_newest_state() {
        let (lights, received, allow) = slow_controller();
        busy(&lights, &received, &[0xf0, 1, 0xf7]);
        lights.send(&[0x90, 5, 127]);
        lights.send(&[0xb0, 5, 64]);
        // Off (a real note off) and on again: on, and only once.
        lights.send(&[0x80, 5, 0]);
        lights.send(&[0x90, 5, 127]);
        // Another channel's light, and messages that are no light.
        lights.send(&[0x91, 5, 1]);
        lights.send(&[0xf0, 2, 0xf7]);
        lights.send(&[0xf0, 2, 0xf7]);
        // The button just pressed goes first, in its new state only.
        lights.send(&[0x90, 9, 0]);
        lights.send_first(&[0x90, 9, 127]);
        let expected: [&[u8]; 6] = [
            &[0x90, 9, 127],
            &[0x90, 5, 127],
            &[0xb0, 5, 64],
            &[0x91, 5, 1],
            &[0xf0, 2, 0xf7],
            &[0xf0, 2, 0xf7],
        ];
        for message in expected {
            allow.send(()).unwrap();
            assert_eq!(received.recv_timeout(SOON).unwrap(), message);
        }
        allow.send(()).unwrap();
        assert!(received.recv_timeout(Duration::from_millis(50)).is_err(), "nothing more");
    }

    #[test]
    fn closing_leaves_out_what_waits() {
        let (lights, received, allow) = slow_controller();
        busy(&lights, &received, &[0x90, 1, 127]);
        lights.send(&[0x90, 2, 127]);
        // Closed while it is busy: it finishes that one, and the port with it.
        lights.shared.change(|queue| queue.closed = true);
        allow.send(()).unwrap();
        drop(lights);
        assert!(received.recv().is_err(), "the port is closed");
    }
}
