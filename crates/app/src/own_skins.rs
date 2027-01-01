//! Skins people make themselves: each a small file in the `skins` folder
//! next to the settings. One put there by hand is found at the next start.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use anyhow::{Result, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::gui::Color32;
use crate::lang::{fill, keep, tr};
use crate::skin::{Colors, Skin};

/// The longest name a skin can have.
pub const NAME_CHARS: usize = 24;
/// How light a skin's grays can be, of what they are in Original.
pub const BRIGHTNESS: std::ops::RangeInclusive<f32> = 0.5..=1.2;
/// The newest kind of file this version can read.
const FILE_VERSION: u32 = 1;
/// White text has to be readable on lit buttons.
const LIGHTEST_ACCENT: f32 = 165.0;

/// A color, `"#1e90ff"` in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub [u8; 3]);

impl From<Color32> for Rgb {
    fn from(c: Color32) -> Self {
        Self([c.r(), c.g(), c.b()])
    }
}

impl From<Rgb> for Color32 {
    fn from(Rgb([r, g, b]): Rgb) -> Self {
        Self::from_rgb(r, g, b)
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let [r, g, b] = self.0;
        to.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}"))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii());
        let part = |d: &str, i: usize| u8::from_str_radix(&d[i..i + 2], 16).ok();
        digits
            .and_then(|d| Some(Self([part(d, 0)?, part(d, 2)?, part(d, 4)?])))
            .ok_or_else(|| serde::de::Error::custom(keep!("a color is written like #1e90ff")))
    }
}

/// A skin as it is in its file and in the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    rofloxbox_skin: u32,
    pub name: String,
    /// What the grays lean towards, how much (0–1), and how light they are.
    pub background: Rgb,
    pub strength: f32,
    pub brightness: f32,
    /// Lit buttons, and a knob's value.
    pub accent: Rgb,
    pub knob: Rgb,
    /// Selected rows, with the dark and the light theme.
    pub selected_dark: Rgb,
    pub selected_light: Rgb,
    pub decks: [Rgb; 4],
    /// Vocals, instruments, bass and drums.
    pub stems: [Rgb; 4],
    /// See [`Colors::on_black`] and [`Colors::one_color`].
    pub on_black: bool,
    pub one_color: bool,
}

/// How light a color looks, 0–255.
pub fn lightness(c: Color32) -> f32 {
    weighed([c.r(), c.g(), c.b()].map(f32::from))
}

fn weighed([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

impl Look {
    /// A copy of `colors`, to change.
    fn of(colors: &Colors, name: String) -> Self {
        let brightness = weighed(colors.tint);
        let most = colors.tint.into_iter().fold(0.01, f32::max);
        let [selected_dark, selected_light] = colors.selection.map(Rgb::from);
        Self {
            rofloxbox_skin: FILE_VERSION,
            name,
            background: Rgb(colors.tint.map(|t| (t / most * 255.0).round() as u8)),
            strength: 1.0,
            brightness,
            accent: colors.accent.into(),
            knob: colors.knob.into(),
            selected_dark,
            selected_light,
            decks: colors.decks.map(Rgb::from),
            stems: colors.stems.map(Rgb::from),
            on_black: colors.on_black,
            one_color: colors.one_color,
        }
    }

    /// Reads a skin file, whoever wrote it.
    fn read(text: &str) -> Result<Self> {
        let look: Self = match toml::from_str(text) {
            Ok(look) => look,
            Err(_) => bail!(tr("this is not a RofLoxBox skin")),
        };
        if look.rofloxbox_skin > FILE_VERSION {
            bail!(tr("it was made by a newer version of RofLoxBox"));
        }
        Ok(look.tidy())
    }

    /// With a name that can be shown and numbers that make sense.
    fn tidy(mut self) -> Self {
        let name: String = self.name.chars().filter(|c| !c.is_control()).collect();
        self.name = name.trim().chars().take(NAME_CHARS).collect();
        if self.name.is_empty() {
            self.name = tr("My skin").to_string();
        }
        let within = |v: f32, low: f32, high: f32| if v.is_nan() { 1.0 } else { v.clamp(low, high) };
        self.strength = within(self.strength, 0.0, 1.0);
        self.brightness = within(self.brightness, *BRIGHTNESS.start(), *BRIGHTNESS.end());
        self
    }

    /// The colors to draw with.
    fn colors(&self) -> Colors {
        let background = self.background.0.map(f32::from);
        let light = weighed(background);
        // Within limits, so that the grays stay apart and text readable.
        let tint = background.map(|part| {
            let lean = if light < 1.0 { 0.0 } else { (part / light - 1.0) * self.strength };
            (1.0 + lean).clamp(0.4, 2.2) * self.brightness
        });
        let accent = Color32::from(self.accent);
        let darker = (LIGHTEST_ACCENT / lightness(accent).max(1.0)).min(1.0);
        let accent = Rgb(self.accent.0.map(|part| (f32::from(part) * darker).round() as u8));
        Colors {
            tint,
            accent: accent.into(),
            knob: self.knob.into(),
            selection: [self.selected_dark.into(), self.selected_light.into()],
            decks: self.decks.map(Color32::from),
            stems: self.stems.map(Color32::from),
            on_black: self.on_black,
            one_color: self.one_color,
        }
    }
}

struct Own {
    /// Its file's name, without `.toml`; the settings remember it by this.
    file: String,
    look: Look,
    colors: Colors,
    /// Changed since it was written.
    unsaved: bool,
    /// Deleted; the ones after it keep their places.
    gone: bool,
}

impl Own {
    fn new(file: String, look: Look, unsaved: bool) -> Self {
        Self { file, colors: look.colors(), look, unsaved, gone: false }
    }
}

static OWN: LazyLock<RwLock<Vec<Own>>> = LazyLock::new(|| RwLock::new(load(folder().as_deref())));

/// Where the files are; none while testing.
fn folder() -> Option<PathBuf> {
    (!cfg!(test)).then(|| crate::config::data_dir().join("skins"))
}

fn load(folder: Option<&Path>) -> Vec<Own> {
    let Some(files) = folder.and_then(|f| std::fs::read_dir(f).ok()) else { return Vec::new() };
    let mut paths: Vec<PathBuf> = files.flatten().map(|f| f.path()).collect();
    paths.retain(|p| p.extension().is_some_and(|e| e == "toml"));
    paths.sort();
    let read = |path: PathBuf| {
        let look = Look::read(&std::fs::read_to_string(&path).ok()?).ok()?;
        Some(Own::new(path.file_stem()?.to_str()?.to_owned(), look, false))
    };
    paths.into_iter().filter_map(read).take(usize::from(Skin::MOST_OWN)).collect()
}

fn all() -> RwLockReadGuard<'static, Vec<Own>> {
    OWN.read().unwrap_or_else(PoisonError::into_inner)
}

fn all_mut() -> RwLockWriteGuard<'static, Vec<Own>> {
    OWN.write().unwrap_or_else(PoisonError::into_inner)
}

/// The skins there are, to choose from.
pub fn list() -> Vec<Skin> {
    let own = all();
    (0..).zip(own.iter()).filter(|(_, o)| !o.gone).map(|(i, _)| Skin::Own(i)).collect()
}

fn get<T>(place: u8, of: impl FnOnce(&Own) -> T) -> Option<T> {
    all().get(usize::from(place)).filter(|o| !o.gone).map(of)
}

pub fn colors(place: u8) -> Option<Colors> {
    get(place, |o| o.colors)
}

/// The skin in the editor; `None` for the ones that come with the app.
pub fn look(skin: Skin) -> Option<Look> {
    let Skin::Own(place) = skin else { return None };
    get(place, |o| o.look.clone())
}

/// The name of its file, which the settings remember it by.
pub fn file(place: u8) -> Option<String> {
    get(place, |o| o.file.clone())
}

pub fn by_file(file: &str) -> Option<Skin> {
    if file.is_empty() {
        return None;
    }
    let own = all();
    (0..).zip(own.iter()).find(|(_, o)| !o.gone && o.file == file).map(|(i, _)| Skin::Own(i))
}

/// Changes a skin; it shows at once and is written by [`save`].
pub fn change(skin: Skin, look: Look) {
    let Skin::Own(place) = skin else { return };
    if let Some(own) = all_mut().get_mut(usize::from(place)) {
        own.colors = look.colors();
        own.look = look;
        own.unsaved = true;
    }
}

/// Adds a skin to the ones there are, in a file of its own.
pub fn add(look: Look) -> Result<Skin> {
    let look = look.tidy();
    let mut own = all_mut();
    let Some(place) = u8::try_from(own.len()).ok().filter(|&p| p < Skin::MOST_OWN) else {
        bail!(tr("there are too many skins"));
    };
    let taken = |name: &str| {
        own.iter().any(|o| o.file.eq_ignore_ascii_case(name))
            || folder().is_some_and(|f| f.join(format!("{name}.toml")).exists())
    };
    let file = file_name(&look.name, taken);
    write(&file, &look)?;
    own.push(Own::new(file, look, false));
    Ok(Skin::Own(place))
}

/// A copy of `skin`, to change.
pub fn copy(skin: Skin) -> Result<Skin> {
    let name = fill(tr("{} copy"), &[&skin.name()]);
    add(Look::of(&skin.colors(), name.to_string()))
}

pub fn import(path: &Path) -> Result<Skin> {
    add(Look::read(&String::from_utf8_lossy(&std::fs::read(path)?))?)
}

pub fn export(look: &Look, path: &Path) -> Result<()> {
    Ok(std::fs::write(path, toml::to_string_pretty(&look.clone().tidy())?)?)
}

/// Writes the skins changed since they were last.
pub fn save() -> Result<()> {
    if !all().iter().any(|o| o.unsaved && !o.gone) {
        return Ok(());
    }
    for own in all_mut().iter_mut().filter(|o| o.unsaved && !o.gone) {
        // Once: a full disk isn't tried again on every frame.
        own.unsaved = false;
        write(&own.file, &own.look.clone().tidy())?;
    }
    Ok(())
}

pub fn delete(skin: Skin) -> Result<()> {
    let Skin::Own(place) = skin else { return Ok(()) };
    if let (Some(folder), Some(file)) = (folder(), file(place)) {
        std::fs::remove_file(folder.join(format!("{file}.toml")))?;
    }
    if let Some(own) = all_mut().get_mut(usize::from(place)) {
        own.gone = true;
    }
    Ok(())
}

fn write(file: &str, look: &Look) -> Result<()> {
    let Some(folder) = folder() else { return Ok(()) };
    std::fs::create_dir_all(&folder)?;
    Ok(std::fs::write(folder.join(format!("{file}.toml")), toml::to_string_pretty(look)?)?)
}

/// A name for a skin's file that works on every system and isn't `taken`.
pub fn file_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let plain: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    // "Skin" in front: Windows has no files called CON or NUL.
    let base = format!("Skin {}", plain.trim()).trim_end().to_owned();
    let numbered = (2..).map(|n| format!("{base} {n}"));
    std::iter::once(base.clone()).chain(numbered).find(|n| !taken(n)).unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neon() -> Look {
        Look::of(&Skin::Neon.colors(), "Mine".into())
    }

    #[test]
    fn a_copy_looks_the_same() {
        for skin in Skin::ALL {
            let (theirs, ours) = (skin.colors(), Look::of(&skin.colors(), String::new()).colors());
            for (a, b) in theirs.tint.into_iter().zip(ours.tint) {
                assert!((a - b).abs() < 0.02, "{skin:?}: {a} and {b}");
            }
            assert_eq!((theirs.accent, theirs.knob), (ours.accent, ours.knob), "{skin:?}");
            assert_eq!((theirs.decks, theirs.selection), (ours.decks, ours.selection));
            assert_eq!(theirs.stems, ours.stems);
            assert_eq!((theirs.on_black, theirs.one_color), (ours.on_black, ours.one_color));
        }
    }

    #[test]
    fn exported_skins_are_read_back() {
        let text = toml::to_string_pretty(&neon()).unwrap();
        assert!(text.contains("accent = \"#d728a5\""), "{text}");
        assert_eq!(Look::read(&text).unwrap(), neon());
    }

    #[test]
    fn other_files_are_refused_and_odd_values_put_right() {
        assert!(Look::read("four_decks = true").is_err());
        assert!(Look::read("\u{fffd}PNG").is_err());
        let text = toml::to_string_pretty(&neon()).unwrap();
        assert!(Look::read(&text.replace("#d728a5", "#d7é8a")).is_err());
        assert!(Look::read(&text.replace("rofloxbox_skin = 1", "rofloxbox_skin = 2")).is_err());
        let odd = Look { name: "\n  ".into(), strength: f32::NAN, brightness: 90.0, ..neon() };
        let odd = Look::read(&toml::to_string_pretty(&odd).unwrap()).unwrap();
        assert!(!odd.name.is_empty());
        assert_eq!((odd.strength, odd.brightness), (1.0, 1.2));
    }

    /// Whatever color is picked, text stays readable.
    #[test]
    fn any_background_keeps_the_grays_apart() {
        for n in 0..27 {
            let part = |i: u32| [0, 128, 255][(n / 3usize.pow(i)) % 3];
            let background = Rgb([part(0), part(1), part(2)]);
            for brightness in [0.5, 1.2] {
                let colors = Look { background, brightness, ..neon() }.colors();
                let gray = |v| lightness(crate::skin::tinted(colors.tint, Color32::from_gray(v)));
                for (back, front) in [(20, 195), (32, 195), (236, 40), (222, 40)] {
                    let apart = (gray(front) - gray(back)).abs();
                    assert!(apart > 90.0, "{background:?} {brightness}: {back} and {front}: {apart}");
                }
            }
        }
        let white = Look { accent: Rgb([255; 3]), ..neon() }.colors();
        assert!(lightness(white.accent) < 170.0);
    }

    #[test]
    fn file_names_work_everywhere() {
        assert_eq!(file_name("Ňon: 1/2?", |_| false), "Skin Ňon 12");
        assert_eq!(file_name("../..", |_| false), "Skin");
        assert_eq!(file_name("Ember", |n| n == "Skin Ember"), "Skin Ember 2");
    }

    #[test]
    fn own_skins_are_chosen_changed_and_deleted() {
        let mut prefs = crate::config::Preferences::default();
        let own = copy(Skin::Ember).unwrap();
        prefs.choose_skin(own);
        assert_eq!(prefs.chosen_skin(), own);
        // Older versions of the app read one of theirs.
        assert!(toml::to_string(&prefs).unwrap().contains("skin = \"Original\""));
        let mut classic = prefs.clone();
        classic.choose_skin(Skin::Classic);
        assert_eq!(classic.chosen_skin(), Skin::Classic);
        assert!(toml::to_string(&classic).unwrap().contains("skin = \"Original\""));
        let mut edited = look(own).unwrap();
        edited.knob = Rgb([1, 2, 3]);
        change(own, edited);
        assert_eq!(own.knob(), Color32::from_rgb(1, 2, 3));
        delete(own).unwrap();
        assert!(look(own).is_none() && !list().contains(&own));
        assert_eq!(prefs.chosen_skin(), Skin::Original);
    }
}
