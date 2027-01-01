//! Parts of the mixer and the FX strip that can be hidden one by one or a
//! group at a time (Layout menu). Saved in the config as the hidden ones.

use crate::lang::{Msg, Text, keep, msg, tr};
use serde::{Deserialize, Serialize};

/// A piece of the on-screen mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MixerPart {
    Trim,
    High,
    Mid,
    Low,
    Filter,
    ChannelCue,
    Fader,
    ChannelMeter,
    CrossfaderAssign,
    MasterLevel,
    MasterMeter,
    PhonesMix,
    PhonesLevel,
    Crossfader,
    ChannelOrder,
}

impl MixerPart {
    /// Groups for the Layout menu: (name, parts).
    pub const GROUPS: [(Msg, &'static [MixerPart]); 4] = [
        (
            msg("Channels"),
            &[
                Self::Trim,
                Self::High,
                Self::Mid,
                Self::Low,
                Self::Filter,
                Self::ChannelCue,
                Self::Fader,
                Self::ChannelMeter,
                Self::CrossfaderAssign,
            ],
        ),
        (msg("Master"), &[Self::MasterLevel, Self::MasterMeter]),
        (msg("Headphones"), &[Self::PhonesMix, Self::PhonesLevel]),
        (msg("Crossfader"), &[Self::Crossfader, Self::ChannelOrder]),
    ];

    pub fn label(self) -> Text {
        match self {
            Self::Trim => keep!("TRIM"),
            Self::High => keep!("HI"),
            Self::Mid => keep!("MID"),
            Self::Low => keep!("LOW"),
            Self::Filter => keep!("FILTER"),
            Self::ChannelCue => tr("CUE (headphones)"),
            Self::Fader => tr("Channel fader"),
            Self::ChannelMeter => tr("Channel level meter"),
            Self::CrossfaderAssign => tr("Crossfader assign A / T / B"),
            Self::MasterLevel => tr("Master level"),
            Self::MasterMeter => tr("Master level meter"),
            Self::PhonesMix => tr("Phones CUE/MASTER mix"),
            Self::PhonesLevel => tr("Phones level"),
            Self::Crossfader => tr("Crossfader"),
            Self::ChannelOrder => tr("Channel order (4 decks)"),
        }
    }
}

/// A section of the FX and sampler strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FxPart {
    BeatFx,
    ColorFx,
    MasterCue,
    Sampler,
}

impl FxPart {
    pub const GROUPS: [(Msg, &'static [FxPart]); 1] =
        [(msg("FX and sampler"), &[Self::BeatFx, Self::ColorFx, Self::MasterCue, Self::Sampler])];

    pub fn label(self) -> Text {
        match self {
            Self::BeatFx => tr("Beat FX"),
            Self::ColorFx => tr("Color FX"),
            Self::MasterCue => keep!("MASTER CUE"),
            Self::Sampler => tr("Sampler"),
        }
    }
}

/// Checkboxes for grouped parts: a group's box switches all of its parts
/// (half-ticked when only some are shown), each part has its own below it.
/// `hidden` lists what is not shown. Returns whether anything changed.
pub fn grouped_checkboxes<T: Copy + PartialEq>(
    ui: &mut crate::gui::Ui,
    groups: &[(Msg, &[T])],
    label: impl Fn(T) -> Text,
    hidden: &mut Vec<T>,
) -> bool {
    let mut changed = false;
    for &(name, parts) in groups {
        let shown = parts.iter().filter(|p| !hidden.contains(p)).count();
        let mut all = shown == parts.len();
        let some = shown > 0 && !all;
        let group =
            crate::gui::Checkbox::new(&mut all, crate::gui::RichText::new(name.tr()).strong())
                .indeterminate(some);
        if ui.add(group).clicked() {
            hidden.retain(|h| !parts.contains(h));
            if !all {
                hidden.extend_from_slice(parts);
            }
            changed = true;
        }
        ui.indent(name.id(), |ui| {
            for &part in parts {
                let mut on = !hidden.contains(&part);
                if ui.checkbox(&mut on, label(part)).changed() {
                    hidden.retain(|h| *h != part);
                    if !on {
                        hidden.push(part);
                    }
                    changed = true;
                }
            }
        });
    }
    changed
}
