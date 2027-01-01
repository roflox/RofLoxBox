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
use crate::lang::{Msg, data, msg};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skin {
    #[default]
    Original,
    Midnight,
    Neon,
    Ember,
    Forest,
    Carbon,
    /// Skipped too: older versions would take the settings for broken.
    #[serde(skip)]
    Classic,
    /// One people made, by its place in [`crate::own_skins`]. The settings
    /// keep it apart (`own_skin`), so older versions can still read them.
    #[serde(skip)]
    Own(u8),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corners {
    Square,
    #[default]
    Soft,
    Round,
}

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    /// What red, green and blue of a dark gray are multiplied by; lighter
    /// ones get less of it.
    pub tint: [f32; 3],
    /// Lit buttons, focus.
    pub accent: Color32,
    /// A knob's value.
    pub knob: Color32,
    /// Selected rows, on dark and on light.
    pub selection: [Color32; 2],
    pub decks: [Color32; 4],
    /// Vocals, instruments, bass and drums.
    pub stems: [Color32; 4],
    /// Panels without outlines, on black (or a darker gray, on light).
    pub on_black: bool,
    /// Tempo rings and every lit button have the accent's color, instead of
    /// the deck's, red for Q and orange for loops.
    pub one_color: bool,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// What most skins have in common.
const PLAIN: Colors = Colors {
    tint: [1.0; 3],
    accent: Color32::WHITE,
    knob: Color32::WHITE,
    selection: [Color32::WHITE; 2],
    decks: [Color32::WHITE; 4],
    stems: [rgb(235, 200, 60), rgb(90, 200, 120), rgb(70, 150, 235), rgb(225, 90, 70)],
    on_black: false,
    one_color: false,
};
static ORIGINAL: Colors = Colors {
    tint: [1.0; 3],
    accent: rgb(60, 120, 220),
    knob: rgb(90, 170, 255),
    selection: [rgb(28, 88, 168), rgb(120, 170, 240)],
    decks: [rgb(60, 140, 255), rgb(255, 150, 40), rgb(80, 210, 160), rgb(230, 90, 200)],
    ..PLAIN
};
static MIDNIGHT: Colors = Colors {
    tint: [0.55, 0.85, 1.75],
    accent: rgb(0, 145, 200),
    knob: rgb(80, 210, 255),
    selection: [rgb(10, 85, 130), rgb(130, 205, 235)],
    decks: [rgb(70, 190, 255), rgb(255, 170, 70), rgb(90, 225, 190), rgb(170, 130, 255)],
    ..PLAIN
};
static NEON: Colors = Colors {
    tint: [1.15, 0.7, 1.7],
    accent: rgb(215, 40, 165),
    knob: rgb(255, 90, 210),
    selection: [rgb(120, 25, 110), rgb(240, 160, 220)],
    decks: [rgb(0, 220, 255), rgb(255, 60, 180), rgb(180, 255, 60), rgb(160, 100, 255)],
    ..PLAIN
};
static EMBER: Colors = Colors {
    tint: [1.5, 0.95, 0.7],
    accent: rgb(210, 85, 40),
    knob: rgb(255, 145, 80),
    selection: [rgb(130, 55, 28), rgb(245, 180, 145)],
    decks: [rgb(255, 140, 50), rgb(90, 180, 230), rgb(245, 90, 80), rgb(240, 205, 90)],
    ..PLAIN
};
static FOREST: Colors = Colors {
    tint: [0.75, 1.25, 0.85],
    accent: rgb(95, 150, 45),
    knob: rgb(165, 220, 90),
    selection: [rgb(50, 95, 35), rgb(175, 215, 140)],
    decks: [rgb(140, 210, 80), rgb(240, 180, 70), rgb(70, 195, 185), rgb(215, 130, 170)],
    ..PLAIN
};
static CARBON: Colors = Colors {
    tint: [0.62, 0.62, 0.65],
    accent: rgb(205, 35, 45),
    knob: rgb(240, 80, 80),
    selection: [rgb(110, 25, 30), rgb(240, 165, 165)],
    decks: [rgb(90, 165, 230), rgb(240, 170, 60), rgb(175, 180, 190), rgb(200, 120, 220)],
    ..PLAIN
};
static CLASSIC: Colors = Colors {
    tint: [1.0; 3],
    accent: rgb(19, 115, 235),
    knob: rgb(2, 125, 225),
    selection: [rgb(18, 80, 160), rgb(125, 180, 245)],
    decks: [rgb(19, 115, 235), rgb(255, 150, 40), rgb(80, 210, 160), rgb(230, 90, 200)],
    stems: [rgb(0, 218, 13), rgb(218, 28, 1), rgb(235, 200, 60), rgb(70, 85, 255)],
    on_black: true,
    one_color: true,
};

impl Skin {
    pub const ALL: [Self; 7] = [
        Self::Original,
        Self::Midnight,
        Self::Neon,
        Self::Ember,
        Self::Forest,
        Self::Carbon,
        Self::Classic,
    ];

    /// The most skins of their own people can have.
    pub const MOST_OWN: u8 = 200;

    pub fn colors(self) -> Colors {
        *match self {
            Self::Own(place) => {
                return crate::own_skins::colors(place).unwrap_or(ORIGINAL);
            }
            Self::Original => &ORIGINAL,
            Self::Midnight => &MIDNIGHT,
            Self::Neon => &NEON,
            Self::Ember => &EMBER,
            Self::Forest => &FOREST,
            Self::Carbon => &CARBON,
            Self::Classic => &CLASSIC,
        }
    }

    pub fn name(self) -> crate::lang::Text {
        const NAMES: [Msg; 7] = [
            msg("Original"),
            msg("Midnight"),
            msg("Neon"),
            msg("Ember"),
            msg("Forest"),
            msg("Carbon"),
            msg("rekordbox-like"),
        ];
        match self {
            Self::Own(_) => data(crate::own_skins::look(self).map_or_else(String::new, |l| l.name)),
            built_in => NAMES[usize::from(built_in.number())].tr(),
        }
    }

    /// Its number: those of the app, then people's own.
    fn number(self) -> u8 {
        let place = |(i, _): (usize, &Self)| i as u8;
        match self {
            Self::Own(own) => Self::ALL.len() as u8 + own,
            _ => Self::ALL.iter().enumerate().find(|(_, s)| **s == self).map_or(0, place),
        }
    }

    fn numbered(number: u8) -> Self {
        let own = || Self::Own(number - Self::ALL.len() as u8);
        Self::ALL.get(usize::from(number)).copied().unwrap_or_else(own)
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
        let decks = self.colors().decks;
        decks[deck % decks.len()]
    }

    /// A gray (or nearly) as this skin has it.
    pub fn tint(self, color: Color32) -> Color32 {
        tinted(self.colors().tint, color)
    }
}

/// `color`, a gray or nearly, in a skin's `tint`.
pub fn tinted(tint: [f32; 3], color: Color32) -> Color32 {
    let light = color.r().max(color.g()).max(color.b());
    let much = (1.0 - f32::from(light) / 255.0).max(0.1);
    let part = |v: u8, by: f32| (f32::from(v) * (1.0 + (by - 1.0) * much)).round() as u8;
    Color32::from_rgb(
        part(color.r(), tint[0]),
        part(color.g(), tint[1]),
        part(color.b(), tint[2]),
    )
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
static SKIN: AtomicU8 = AtomicU8::new(0);
static CORNERS: AtomicU8 = AtomicU8::new(Corners::Soft as u8);

pub fn set(skin: Skin, corners: Corners) {
    SKIN.store(skin.number(), Ordering::Relaxed);
    CORNERS.store(corners as u8, Ordering::Relaxed);
}

pub fn now() -> Skin {
    Skin::numbered(SKIN.load(Ordering::Relaxed))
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

pub fn stem(part: usize) -> Color32 {
    let stems = now().colors().stems;
    stems[part % stems.len()]
}

pub fn on_black() -> bool {
    now().colors().on_black
}

/// What is lit in `color`, unless the skin has one color for all.
pub fn lit(color: Color32) -> Color32 {
    let colors = now().colors();
    if colors.one_color { colors.accent } else { color }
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
            assert_eq!(usize::from(skin.number()), i);
            assert_eq!(Skin::numbered(skin.number()), skin);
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
