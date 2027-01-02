//! Noticing controllers being plugged in and out while the app runs.

use crate::lang::{data, fill, tr};
use std::time::{Duration, Instant};

use rofloxbox_control::input_ports;
use crate::gui as egui;

use super::RofLoxBoxApp;
use super::back_to_back::place_for;
use crate::config::mapping_path;

/// How often the MIDI ports are listed.
const CHECK_EVERY: Duration = Duration::from_secs(2);

/// Ports that look like DJ controllers come first when several appear.
fn looks_like_controller(port: &str) -> bool {
    ["GRV", "DDJ", "AlphaTheta", "Pioneer", "XDJ", "DJM", "CDJ"].iter().any(|k| port.contains(k))
}

/// The order new ports are connected in, lowest first: those, then other
/// controllers with a built-in mapping, then the rest.
fn port_rank(port: &str) -> u8 {
    if looks_like_controller(port) {
        0
    } else if rofloxbox_control::built_in::mapping_for(port).is_some() {
        1
    } else {
        2
    }
}

/// Surely a DJ controller, not some other MIDI device.
pub(super) fn is_controller(port: &str) -> bool {
    port_rank(port) < 2
}

#[derive(Default)]
pub struct Hotplug {
    /// Ports present at the last check.
    known: Vec<String>,
    checked: Option<Instant>,
    /// Ports the user disconnected by hand: not reconnected until they are
    /// unplugged and plugged in again.
    declined: Vec<String>,
    /// The controller connected at the last frame (`None` before the first).
    seen: Option<Option<String>>,
}

impl RofLoxBoxApp {
    /// Connects a controller: quietly if it has a saved mapping, otherwise
    /// (a new controller) with the Controller window open to check it.
    /// `slot` is the DJ it is for, 0 unless two play back to back.
    pub(super) fn connect_controller(&mut self, slot: usize, port: &str, ctx: &egui::Context) {
        let known = mapping_path(port).is_file();
        self.controllers[slot].open(port, ctx);
        if self.controllers[slot].port().is_none() {
            return;
        }
        let remembered = match slot {
            0 => &mut self.config.midi_port,
            _ => &mut self.config.second_midi_port,
        };
        *remembered = Some(port.to_owned());
        self.config.save();
        if known {
            self.note_controller(slot, port, true);
        } else {
            self.show_controller = true;
            self.status = Some(fill(tr("New controller: {} — check its mapping in the Controller window"), &[&data(port.to_owned())]));
        }
    }

    /// The user disconnected the controller by hand.
    pub(super) fn decline_controller(&mut self, slot: usize) {
        self.hotplug.declined.extend(self.controllers[slot].port().map(str::to_owned));
        self.controllers[slot].close();
    }

    /// Notices controllers being plugged in or out; call every frame.
    pub(super) fn check_controllers(&mut self, ctx: &egui::Context) {
        if std::env::var_os("ROFLOXBOX_MIDI_PORT").is_some() {
            return; // tests pick their port
        }
        // Test aid: only ports whose name contains this count.
        let only = std::env::var("ROFLOXBOX_PORT_FILTER").ok();
        if self.hotplug.checked.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
            return;
        }
        self.hotplug.checked = Some(Instant::now());
        ctx.request_repaint_after(CHECK_EVERY);
        let ports: Vec<String> = input_ports()
            .into_iter()
            .filter(|p| only.as_ref().is_none_or(|f| p.contains(f.as_str())))
            .collect();
        for slot in 0..self.controllers.len() {
            if let Some(port) = self.controllers[slot].port().map(str::to_owned)
                && !ports.contains(&port)
            {
                self.controllers[slot].close();
                self.note_controller(slot, &port, false);
            }
        }
        self.hotplug.declined.retain(|d| ports.contains(d));
        let mut new: Vec<String> = ports
            .iter()
            .filter(|p| {
                !self.hotplug.known.contains(p) && !self.hotplug.declined.contains(p)
            })
            .cloned()
            .collect();
        new.sort_by_key(|p| port_rank(p));
        self.hotplug.known = ports;
        for port in new {
            let config = &self.config;
            let remembered = [config.midi_port.as_deref(), config.second_midi_port.as_deref()];
            let place = place_for(&port, config.back_to_back, &self.controllers, remembered);
            if let Some(slot) = place {
                self.connect_controller(slot, &port, ctx);
            } else if !config.back_to_back
                && is_controller(&port)
                && !self.controllers.iter().any(|c| c.port() == Some(port.as_str()))
            {
                self.status = Some(fill(tr("Second controller: {}. To play with both, pick B2B in the Controller window."), &[&data(port)]));
            }
        }
    }

    /// A controller connecting switches to the view preset linked to it; it
    /// disconnecting brings the view before back.
    pub(super) fn follow_controller_views(&mut self) {
        if self.config.back_to_back {
            return; // the view for two DJs stays
        }
        let port = self.controllers[0].port().map(str::to_owned);
        if self.hotplug.seen.as_ref() == Some(&port) {
            return;
        }
        self.hotplug.seen = Some(port.clone());
        let four = self.config.four_decks;
        match port {
            Some(port) => {
                let Some(preset) =
                    crate::layout::preset_for_controller(&self.config.layout_presets, &port).cloned()
                else {
                    return;
                };
                let config = &self.config;
                let mut before = config.view_before_controller.clone().unwrap_or_else(|| {
                    let linked = [config.linked(), config.linked()];
                    let layout = config.deck_layout(four).clone();
                    let preset = config.presets_used[usize::from(four)].clone();
                    crate::layout::SavedView { four, layout, view: config.view(), preset, linked }
                });
                self.status = Some(fill(tr("{}: layout “{}”"), &[&data(port.clone()), &data(&preset.name)]));
                self.config.use_view(preset, four);
                before.linked[1] = self.config.linked();
                self.config.view_before_controller = Some(before);
            }
            None => {
                let Some(saved) = self.config.view_before_controller.take() else { return };
                self.config.presets_used[usize::from(saved.four)] = saved.preset;
                *self.config.deck_layout_mut(saved.four) = saved.layout;
                self.config.set_view(saved.view);
                let [before, after] = saved.linked;
                self.config.go_back(before, &after);
            }
        }
        self.config.save();
    }

    /// Remembers the ports present at start-up, so only later ones count as
    /// newly plugged in.
    pub(super) fn note_ports(&mut self, ports: Vec<String>) {
        self.hotplug.known = ports;
        self.hotplug.checked = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::port_rank;

    #[test]
    fn other_controllers_never_come_before_the_first_ones() {
        let mut ports = ["IAC Driver", "DJControl Inpulse 500", "DDJ-GRV6", "XDJ-RX3"];
        ports.sort_by_key(|p| port_rank(p));
        assert_eq!(ports, ["DDJ-GRV6", "XDJ-RX3", "DJControl Inpulse 500", "IAC Driver"]);
    }
}
