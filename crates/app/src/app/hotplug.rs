//! Noticing controllers being plugged in and out while the app runs.

use crate::lang::{data, fill, tr};
use std::time::{Duration, Instant};

use rofloxbox_control::input_ports;
use crate::gui as egui;

use super::RofLoxBoxApp;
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

#[derive(Default)]
pub struct Hotplug {
    /// Ports present at the last check.
    known: Vec<String>,
    checked: Option<Instant>,
    /// A port the user disconnected by hand: not reconnected until it is
    /// unplugged and plugged in again.
    declined: Option<String>,
    /// The controller connected at the last frame (`None` before the first).
    seen: Option<Option<String>>,
}

impl RofLoxBoxApp {
    /// Connects a controller: quietly if it has a saved mapping, otherwise
    /// (a new controller) with the Controller window open to check it.
    pub(super) fn connect_controller(&mut self, port: &str, ctx: &egui::Context) {
        let known = mapping_path(port).is_file();
        self.controller.open(port, ctx);
        if self.controller.port().is_none() {
            return;
        }
        self.config.midi_port = Some(port.to_owned());
        self.config.save();
        if known {
            self.status = Some(fill(tr("Controller connected: {}"), &[&data(port.to_owned())]));
        } else {
            self.show_controller = true;
            self.status = Some(fill(tr("New controller: {} — check its mapping in the Controller window"), &[&data(port.to_owned())]));
        }
    }

    /// The user disconnected the controller by hand.
    pub(super) fn decline_controller(&mut self) {
        self.hotplug.declined = self.controller.port().map(str::to_owned);
        self.controller.close();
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
        if let Some(port) = self.controller.port().map(str::to_owned)
            && !ports.contains(&port)
        {
            self.controller.close();
            self.status = Some(fill(tr("Controller disconnected: {}"), &[&data(port.clone())]));
        }
        if self.hotplug.declined.as_ref().is_some_and(|d| !ports.contains(d)) {
            self.hotplug.declined = None;
        }
        let mut new: Vec<String> = ports
            .iter()
            .filter(|p| {
                !self.hotplug.known.contains(p) && self.hotplug.declined.as_ref() != Some(*p)
            })
            .cloned()
            .collect();
        new.sort_by_key(|p| port_rank(p));
        self.hotplug.known = ports;
        if self.controller.port().is_none()
            && let Some(port) = new.first().cloned()
        {
            self.connect_controller(&port, ctx);
        }
    }

    /// A controller connecting switches to the view preset linked to it; it
    /// disconnecting brings the view before back.
    pub(super) fn follow_controller_views(&mut self) {
        let port = self.controller.port().map(str::to_owned);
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
                if self.config.view_before_controller.is_none() {
                    self.config.view_before_controller = Some(crate::layout::SavedView {
                        four,
                        layout: self.config.deck_layout(four).clone(),
                        view: self.config.view(),
                    });
                }
                *self.config.deck_layout_mut(four) = preset.layout;
                if let Some(view) = preset.view {
                    self.config.set_view(view);
                }
                self.status = Some(fill(tr("{}: view “{}”"), &[&data(port.clone()), &data(&preset.name)]));
            }
            None => {
                let Some(saved) = self.config.view_before_controller.take() else { return };
                *self.config.deck_layout_mut(saved.four) = saved.layout;
                self.config.set_view(saved.view);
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
