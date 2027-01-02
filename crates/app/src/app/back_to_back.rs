//! Two DJs back to back: a controller for each, on two of the decks.

use rofloxbox_control::input_ports;

use super::RofLoxBoxApp;
use super::controller_pictures::{Setup, Sketch, faders, library_card, setup_card};
use super::hotplug::is_controller;
use crate::config::{CHANNEL_ORDERS, DeckSplit};
use crate::controller::{Controller, DjDecks};
use crate::gui as egui;
use crate::gui::{Choices as _, Worded as _};
use crate::lang::{Text, data, fill, keep, tr};

impl RofLoxBoxApp {
    /// The second DJ's controller, as last used.
    pub(super) fn second_port(&self) -> Option<String> {
        self.config.second_midi_port.clone().filter(|_| self.config.back_to_back)
    }

    /// Gives each controller its decks, and finds the second one if it is
    /// plugged in; at start-up and when back to back is turned on.
    pub(super) fn start_back_to_back(&mut self, ctx: &egui::Context) {
        self.share_decks();
        if !self.config.back_to_back || self.controllers[1].port().is_some() {
            return;
        }
        let only = std::env::var("ROFLOXBOX_PORT_FILTER").ok();
        let first = self.controllers[0].port().map(str::to_owned);
        let ports: Vec<String> = input_ports()
            .into_iter()
            .filter(|p| only.as_ref().is_none_or(|f| p.contains(f.as_str())))
            .filter(|p| first.as_ref() != Some(p))
            .collect();
        let port = self
            .second_port()
            .filter(|p| ports.contains(p))
            .or_else(|| ports.iter().find(|p| is_controller(p)).cloned());
        if let Some(port) = port {
            self.connect_controller(1, &port, ctx);
        }
    }

    /// Each controller on its DJ's two decks, or the only one on all.
    pub(super) fn share_decks(&mut self) {
        let config = &self.config;
        for (dj, controller) in self.controllers.iter_mut().enumerate() {
            controller.set_decks(config.back_to_back.then(|| DjDecks(config.dj_decks(dj))));
        }
    }

    fn set_back_to_back(&mut self, on: bool, ctx: &egui::Context) {
        if on {
            self.config.leave_export();
        }
        self.config.back_to_back = on;
        if on {
            self.config.four_before_back_to_back = self.config.four_decks;
            self.config.show_decks(true);
            self.start_back_to_back(ctx);
        } else {
            self.config.show_decks(self.config.four_before_back_to_back);
            self.controllers[1].close();
            self.controllers[1].forget_mapping();
            self.edit_controller(0);
            self.share_decks();
        }
        self.config.save();
    }

    /// The two controllers change places.
    fn swap_controllers(&mut self) {
        self.controllers.swap(0, 1);
        let config = &mut self.config;
        std::mem::swap(&mut config.midi_port, &mut config.second_midi_port);
        config.save();
        self.share_decks();
    }

    /// The Controller window shows this one's mapping.
    fn edit_controller(&mut self, slot: usize) {
        if self.edited != slot {
            self.controllers[self.edited].cancel_learn();
            self.edited = slot;
            self.import_choice = None;
        }
    }

    /// The mixer's four channels from left to right.
    pub(super) fn set_channel_order(&mut self, order: [usize; 4]) {
        self.config.channel_order = order;
        self.share_decks();
        self.config.save();
    }

    /// A controller as the pictures show it, with the channels on screen in
    /// `order`: its channel faders, and the decks they work for a DJ with
    /// `decks` (`None`: one DJ, on all).
    fn sketch(&self, slot: usize, order: [usize; 4], decks: Option<[usize; 2]>) -> Sketch {
        use rofloxbox_control::{Action, DeckAction};
        let mapping = self.controllers[slot].mapping();
        let has = |deck| {
            mapping.bindings.iter().any(|b| b.action == Action::Deck(deck, DeckAction::Volume))
        };
        // Two channels until a mapping says there are four.
        let physical: Vec<usize> = if has(2) || has(3) {
            let order = mapping.channel_order.unwrap_or(order);
            order.iter().map(|ch| ch.clamp(&1, &4) - 1).collect()
        } else {
            vec![0, 1]
        };
        let name = match decks {
            Some(_) => keep!("DJ {}", slot + 1),
            None => Text::EMPTY,
        };
        Sketch { name, faders: faders(&physical, decks) }
    }

    /// What two controllers work with the decks split like `split` and the
    /// channels in `order`.
    fn split_setup(&self, split: DeckSplit, order: [usize; 4]) -> Setup {
        let sketch = |slot| self.sketch(slot, order, Some(split.decks_in(order, slot)));
        Setup {
            channels: order.map(|ch| ch.clamp(1, 4) - 1).to_vec(),
            controllers: vec![sketch(0), sketch(1)],
            crossfader: split.has_crossfaders(),
        }
    }

    /// What the only controller works, with two or `four` channels in `order`.
    fn single_setup(&self, four: bool, order: [usize; 4]) -> Setup {
        let channels = if four { order.map(|ch| ch.clamp(1, 4) - 1).to_vec() } else { vec![0, 1] };
        Setup { channels, controllers: vec![self.sketch(0, order, None)], crossfader: true }
    }

    /// One controller, or two DJs back to back.
    fn mode_choice(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let on = self.config.back_to_back;
        let four = if on { self.config.four_before_back_to_back } else { self.config.four_decks };
        let single = self.single_setup(four, self.config.channel_order);
        let both = self.split_setup(self.config.deck_split, self.config.channel_order);
        let mut wanted = on;
        ui.label(tr("Controllers"));
        ui.horizontal(|ui| {
            if setup_card(ui, &single, &tr("Single: one controller"), !on)
                .on_hover_text(tr("One DJ, one controller for all decks"))
                .clicked()
            {
                wanted = false;
            }
            if setup_card(ui, &both, &tr("B2B: two controllers"), on)
                .on_hover_text(tr("Two DJs: a controller for each, working two of the four decks. The master and headphone knobs of the first one count."))
                .clicked()
            {
                wanted = true;
            }
        });
        if wanted != on {
            self.set_back_to_back(wanted, ctx);
        }
    }

    /// One controller or two, and which are connected.
    pub(super) fn controller_ports(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Always there, so that the choices below stay in place.
        self.channel_order_choice(ui);
        ui.add_space(4.0);
        self.mode_choice(ui, ctx);
        ui.add_space(4.0);
        if !self.config.back_to_back {
            ui.horizontal(|ui| self.port_row(ui, 0, ctx));
            return;
        }
        self.deck_split_choice(ui);
        ui.add_space(4.0);
        for slot in 0..2 {
            let [one, two] = self.config.dj_decks(slot).map(|d| d + 1);
            let name = fill(tr("DJ {}: decks {} and {}"), &[&(slot + 1), &one, &two]);
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    let row = ui.selectable_label(self.edited == slot, name);
                    if row.on_hover_text(tr("Shows this controller's mapping below")).clicked() {
                        self.edit_controller(slot);
                    }
                    self.port_row(ui, slot, ctx);
                });
                self.library_side_choice(ui, slot);
            });
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Swap decks")).clicked() {
                self.swap_controllers();
            }
            ui.weak(tr("Which is which? The dot lights up when you touch a controller."));
        });
    }

    /// Who has which decks.
    fn deck_split_choice(&mut self, ui: &mut egui::Ui) {
        let mut split = self.config.deck_split;
        ui.label(tr("Split the decks:"));
        ui.horizontal(|ui| {
            for (choice, name, hover) in [
                (DeckSplit::Rows, tr("Top / bottom (1+2, 3+4)"), tr("Each DJ has a crossfader of their own")),
                (
                    DeckSplit::Columns,
                    tr("Left / right (1+3, 2+4)"),
                    tr("The crossfader is off: each DJ has both decks on one side of it"),
                ),
            ] {
                let setup = self.split_setup(choice, self.config.channel_order);
                if setup_card(ui, &setup, &name, split == choice).on_hover_text(hover).clicked() {
                    split = choice;
                }
            }
        });
        if split != self.config.deck_split {
            self.config.deck_split = split;
            self.share_decks();
            self.config.save();
        }
    }

    /// How the mixer's channels are in a row; also above the mixer itself.
    fn channel_order_choice(&mut self, ui: &mut egui::Ui) {
        let now = self.config.channel_order;
        let mut wanted = now;
        ui.label(tr("Channel order (4 decks)"));
        ui.horizontal(|ui| {
            let about = [
                (tr("3 1 2 4 (as the decks are)"), tr("Left decks on the left, right decks on the right")),
                (tr("1 2 3 4 (by number)"), tr("Decks 1 and 2 on the left, 3 and 4 on the right")),
            ];
            for (order, (name, hover)) in CHANNEL_ORDERS.into_iter().zip(about) {
                let setup = if self.config.back_to_back {
                    self.split_setup(self.config.deck_split, order)
                } else {
                    self.single_setup(true, order)
                };
                if setup_card(ui, &setup, &name, now == order).on_hover_text(hover).clicked() {
                    wanted = order;
                }
            }
        });
        if wanted != now {
            self.set_channel_order(wanted);
        }
    }

    /// The half of the library a DJ's controller browses and loads from.
    fn library_side_choice(&mut self, ui: &mut egui::Ui, slot: usize) {
        let before = self.library_of(slot);
        let mut side = before;
        ui.horizontal(|ui| {
            for (half, name) in [tr("Library: left"), tr("Library: right")].into_iter().enumerate() {
                if library_card(ui, half, &name, side == half)
                    .on_hover_text(tr("The half its browse knob and LOAD buttons work"))
                    .clicked()
                {
                    side = half;
                }
            }
        });
        if side != before {
            self.config.library_sides[slot] = side;
            self.config.save();
        }
    }

    /// One controller's port, chosen from those present.
    fn port_row(&mut self, ui: &mut egui::Ui, slot: usize, ctx: &egui::Context) {
        let controller = &self.controllers[slot];
        let connected = controller.port().is_some();
        let current = controller.port().unwrap_or(&tr("Not connected")).to_owned();
        let lit = if controller.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            super::CUE_COLOR
        } else {
            ui.visuals().weak_text_color().gamma_multiply(0.4)
        };
        let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.0, lit);
        let mut chosen = None;
        egui::ComboBox::from_id_salt(("midi", slot)).worded(data(current)).width(260.0).choices(
            ui,
            |ui| {
                for port in input_ports() {
                    if ui.selectable_label(false, data(&port)).clicked() {
                        chosen = Some(port);
                    }
                }
            },
        );
        if let Some(port) = chosen {
            if self.controllers[1 - slot].port() == Some(port.as_str()) {
                // The other DJ's: the two change places.
                self.swap_controllers();
            } else {
                self.connect_controller(slot, &port, ctx);
            }
            return;
        }
        if connected {
            if ui.button(tr("Disconnect")).clicked() {
                self.decline_controller(slot);
            }
            ui.label(if self.controllers[slot].has_output() {
                tr("LEDs: on")
            } else {
                tr("LEDs: no output port")
            });
        }
    }

    /// What a controller coming or going is called in messages.
    pub(super) fn note_controller(&mut self, slot: usize, port: &str, connected: bool) {
        let port = data(port.to_owned());
        self.status = Some(match (self.config.back_to_back, connected) {
            (false, true) => fill(tr("Controller connected: {}"), &[&port]),
            (false, false) => fill(tr("Controller disconnected: {}"), &[&port]),
            (true, true) => fill(tr("DJ {}'s controller connected: {}"), &[&(slot + 1), &port]),
            (true, false) => fill(tr("DJ {}'s controller disconnected: {}"), &[&(slot + 1), &port]),
        });
    }
}

/// Where a port just plugged in goes: back to the DJ who had it, else to one
/// without a controller. `remembered` are the ports last used.
pub(super) fn place_for(
    port: &str,
    back_to_back: bool,
    controllers: &[Controller; 2],
    remembered: [Option<&str>; 2],
) -> Option<usize> {
    place(port, back_to_back, [0, 1].map(|i| controllers[i].port().is_none()), remembered)
}

fn place(
    port: &str,
    back_to_back: bool,
    free: [bool; 2],
    remembered: [Option<&str>; 2],
) -> Option<usize> {
    if !back_to_back {
        return free[0].then_some(0);
    }
    if let Some(slot) = remembered.iter().position(|r| *r == Some(port)) {
        return free[slot].then_some(slot);
    }
    free.iter().position(|&f| f).filter(|_| is_controller(port))
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn a_controller_plugged_in_again_goes_back_to_its_dj() {
        let last = [Some("DDJ-400"), Some("DDJ-400 #2")];
        assert_eq!(place("DDJ-400 #2", true, [true, true], last), Some(1));
        assert_eq!(place("DDJ-400", true, [true, false], last), Some(0));
        assert_eq!(place("DDJ-FLX4", true, [false, true], last), Some(1), "a new one");
        assert_eq!(place("IAC Driver", true, [true, true], last), None, "not a controller");
        assert_eq!(place("DDJ-FLX4", true, [false, false], last), None);
        assert_eq!(place("IAC Driver", false, [true, true], last), Some(0), "as with one DJ");
        assert_eq!(place("DDJ-400", false, [false, true], last), None);
    }
}
