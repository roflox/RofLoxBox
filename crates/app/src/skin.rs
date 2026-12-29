//! Skins: the app's colors (Settings → View), each in a dark and a light
//! version. How round the corners are is chosen apart from the colors.
//!
//! Grays drawn anywhere go through [`gray`], corners through [`corner`],
//! what is lit through [`accent`] and a deck's color through [`deck`], so
//! they follow the skin. Colors with a meaning on DJ gear (CUE orange, PLAY
//! green, warnings, hot cues) are the same in all of them.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

use crate::gui::Color32;
use crate::lang::{Msg, msg};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skin {
    #[default]
    Original,
    Midnight,
    Neon,
    Ember,
    Forest,
    Carbon,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corners {
    Square,
    #[default]
    Soft,
    Round,
}

struct Colors {
    name: Msg,
    /// What red, green and blue of a dark gray are multiplied by; lighter
    /// ones get less of it.
    tint: [f32; 3],
    /// Lit buttons, focus.
    accent: Color32,
    /// A knob's value.
    knob: Color32,
    /// Selected rows, on dark and on light.
    selection: [Color32; 2],
    decks: [Color32; 4],
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

static ORIGINAL: Colors = Colors {
    name: msg("Original"),
    tint: [1.0; 3],
    accent: rgb(60, 120, 220),
    knob: rgb(90, 170, 255),
    selection: [rgb(28, 88, 168), rgb(120, 170, 240)],
    decks: [rgb(60, 140, 255), rgb(255, 150, 40), rgb(80, 210, 160), rgb(230, 90, 200)],
};
static MIDNIGHT: Colors = Colors {
    name: msg("Midnight"),
    tint: [0.55, 0.85, 1.75],
    accent: rgb(0, 145, 200),
    knob: rgb(80, 210, 255),
    selection: [rgb(10, 85, 130), rgb(130, 205, 235)],
    decks: [rgb(70, 190, 255), rgb(255, 170, 70), rgb(90, 225, 190), rgb(170, 130, 255)],
};
static NEON: Colors = Colors {
    name: msg("Neon"),
    tint: [1.15, 0.7, 1.7],
    accent: rgb(215, 40, 165),
    knob: rgb(255, 90, 210),
    selection: [rgb(120, 25, 110), rgb(240, 160, 220)],
    decks: [rgb(0, 220, 255), rgb(255, 60, 180), rgb(180, 255, 60), rgb(160, 100, 255)],
};
static EMBER: Colors = Colors {
    name: msg("Ember"),
    tint: [1.5, 0.95, 0.7],
    accent: rgb(210, 85, 40),
    knob: rgb(255, 145, 80),
    selection: [rgb(130, 55, 28), rgb(245, 180, 145)],
    decks: [rgb(255, 140, 50), rgb(90, 180, 230), rgb(245, 90, 80), rgb(240, 205, 90)],
};
static FOREST: Colors = Colors {
    name: msg("Forest"),
    tint: [0.75, 1.25, 0.85],
    accent: rgb(95, 150, 45),
    knob: rgb(165, 220, 90),
    selection: [rgb(50, 95, 35), rgb(175, 215, 140)],
    decks: [rgb(140, 210, 80), rgb(240, 180, 70), rgb(70, 195, 185), rgb(215, 130, 170)],
};
static CARBON: Colors = Colors {
    name: msg("Carbon"),
    tint: [0.62, 0.62, 0.65],
    accent: rgb(205, 35, 45),
    knob: rgb(240, 80, 80),
    selection: [rgb(110, 25, 30), rgb(240, 165, 165)],
    decks: [rgb(90, 165, 230), rgb(240, 170, 60), rgb(175, 180, 190), rgb(200, 120, 220)],
};

impl Skin {
    pub const ALL: [Self; 6] =
        [Self::Original, Self::Midnight, Self::Neon, Self::Ember, Self::Forest, Self::Carbon];

    fn colors(self) -> &'static Colors {
        match self {
            Self::Original => &ORIGINAL,
            Self::Midnight => &MIDNIGHT,
            Self::Neon => &NEON,
            Self::Ember => &EMBER,
            Self::Forest => &FOREST,
            Self::Carbon => &CARBON,
        }
    }

    pub fn name(self) -> crate::lang::Text {
        self.colors().name.tr()
    }

    pub fn accent(self) -> Color32 {
        self.colors().accent
    }

    /// A knob's value.
    pub fn knob(self) -> Color32 {
        self.colors().knob
    }

    pub fn selection(self, dark: bool) -> Color32 {
        self.colors().selection[usize::from(!dark)]
    }

    pub fn deck(self, deck: usize) -> Color32 {
        let decks = &self.colors().decks;
        decks[deck % decks.len()]
    }

    /// A gray (or nearly) as this skin has it.
    pub fn tint(self, color: Color32) -> Color32 {
        let tint = self.colors().tint;
        let light = color.r().max(color.g()).max(color.b());
        let much = (1.0 - f32::from(light) / 255.0).max(0.1);
        let part = |v: u8, by: f32| (f32::from(v) * (1.0 + (by - 1.0) * much)).round() as u8;
        Color32::from_rgb(
            part(color.r(), tint[0]),
            part(color.g(), tint[1]),
            part(color.b(), tint[2]),
        )
    }
}

impl Corners {
    /// A corner's radius, from the one it has in [`Corners::Soft`].
    fn radius(self, soft: f32) -> f32 {
        match self {
            Self::Square => 0.0,
            Self::Soft => soft,
            Self::Round => soft * 2.5,
        }
    }
}

/// The skin and corners in use.
static SKIN: AtomicU8 = AtomicU8::new(Skin::Original as u8);
static CORNERS: AtomicU8 = AtomicU8::new(Corners::Soft as u8);

pub fn set(skin: Skin, corners: Corners) {
    SKIN.store(skin as u8, Ordering::Relaxed);
    CORNERS.store(corners as u8, Ordering::Relaxed);
}

pub fn now() -> Skin {
    Skin::ALL[usize::from(SKIN.load(Ordering::Relaxed))]
}

fn corners() -> Corners {
    [Corners::Square, Corners::Soft, Corners::Round][usize::from(CORNERS.load(Ordering::Relaxed))]
}

pub fn square() -> bool {
    corners() == Corners::Square
}

/// The radius of a corner that is `soft` with soft corners.
pub fn corner(soft: f32) -> f32 {
    corners().radius(soft)
}

pub fn gray(level: u8) -> Color32 {
    now().tint(Color32::from_gray(level))
}

pub fn tint(color: Color32) -> Color32 {
    now().tint(color)
}

pub fn accent() -> Color32 {
    now().accent()
}

pub fn knob() -> Color32 {
    now().knob()
}

pub fn deck(deck: usize) -> Color32 {
    now().deck(deck)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_and_soft_change_nothing() {
        for level in 0..=255 {
            let gray = Color32::from_gray(level);
            assert_eq!(Skin::Original.tint(gray), gray);
        }
        assert_eq!(Corners::Soft.radius(3.0), 3.0);
    }

    #[test]
    fn skins_are_found_by_their_number() {
        for (i, skin) in Skin::ALL.into_iter().enumerate() {
            assert_eq!(skin as usize, i);
        }
    }

    /// Text and buttons stay readable: a skin colors the grays without
    /// bringing any two closer than half of what they were apart.
    #[test]
    fn grays_stay_apart() {
        let light = |c: Color32| {
            0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b())
        };
        for skin in Skin::ALL {
            for (back, front) in [(20_u8, 195_u8), (32, 195), (20, 60), (236, 40), (222, 40)] {
                let [a, b] = [back, front].map(|v| light(skin.tint(Color32::from_gray(v))));
                let was = f32::from(front) - f32::from(back);
                assert!((b - a) / was > 0.5, "{skin:?}: {back} and {front}");
            }
        }
    }
}
