//! Shortcut presets, and what a view preset brings along when it is chosen:
//! its own shortcuts and skin. Leaving such a view brings back the ones from
//! before, unless they were changed by hand meanwhile.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::{BeforeExport, Config, Preferences};
use crate::lang::{Text, data, fill, keep, tr};
use crate::layout::{DeckLayout, LayoutPreset, ViewSettings};
use crate::own_skins::Look;
use crate::skin::Skin;

/// The longest name a shortcut preset can have.
pub const NAME_CHARS: usize = 24;
/// The newest kinds of files this version can read.
const KEYS_VERSION: u32 = 1;
const VIEWS_VERSION: u32 = 1;

/// The shortcuts that come with the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyBase {
    /// Mixing: a hand for each deck.
    #[default]
    Performance,
    /// Getting tracks ready: one hand, one deck.
    Export,
}

impl KeyBase {
    pub const ALL: [Self; 2] = [Self::Performance, Self::Export];

    pub fn label(self) -> Text {
        match self {
            Self::Performance => keep!("PERFORMANCE"),
            Self::Export => keep!("EXPORT"),
        }
    }

    pub fn about(self) -> Text {
        match self {
            Self::Performance => tr("For mixing: the left hand plays the left deck, the right hand the right one."),
            Self::Export => tr("For preparing tracks: Space plays, C is CUE, M sets a memory cue. With Alt/Option, the right deck."),
        }
    }
}

/// Which shortcuts: the app's, or some of one's own by their name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeysRef {
    App(KeyBase),
    Own(String),
}

impl Default for KeysRef {
    fn default() -> Self {
        Self::App(KeyBase::Performance)
    }
}

impl KeysRef {
    pub fn label(&self) -> Text {
        match self {
            Self::App(base) => base.label(),
            Self::Own(name) => data(name),
        }
    }
}

/// Shortcuts of one's own: what differs from the ones they started as.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPreset {
    pub name: String,
    #[serde(default)]
    pub base: KeyBase,
    /// Keys by function; empty takes the key away.
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
}

/// A skin to switch to: `*Neon` for the app's, else the name of its file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SkinRef(String);

impl SkinRef {
    pub fn of(skin: Skin) -> Option<Self> {
        match skin {
            Skin::Own(place) => crate::own_skins::file(place).map(Self),
            app => Some(Self(format!("*{app:?}"))),
        }
    }

    /// `None` when it was deleted.
    pub fn skin(&self) -> Option<Skin> {
        match self.0.strip_prefix('*') {
            Some(name) => Skin::ALL.into_iter().find(|s| format!("{s:?}") == name),
            None => crate::own_skins::by_file(&self.0),
        }
    }
}

/// What a view preset switches to besides the view.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewLinks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<KeysRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin: Option<SkinRef>,
}

impl ViewLinks {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn has(&self, link: &Link) -> bool {
        match link {
            Link::Keys(keys) => self.keys.as_ref() == Some(keys),
            Link::Skin(skin) => self.skin.as_ref() == Some(skin),
        }
    }

    /// Adds `link`, in place of one of its kind, or takes it away.
    pub fn set(&mut self, link: &Link, on: bool) {
        match link {
            Link::Keys(keys) => self.keys = on.then(|| keys.clone()),
            Link::Skin(skin) => self.skin = on.then(|| skin.clone()),
        }
    }
}

/// Something to link view presets to.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Keys(KeysRef),
    Skin(SkinRef),
}

/// What a view preset replaced, and with what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaced<T> {
    before: T,
    by: T,
}

/// Goes from `now` to what a view wants, or back to what was there before
/// the last one that wanted something.
fn switch<T: PartialEq + Clone>(now: &mut T, replaced: &mut Option<Replaced<T>>, wanted: Option<T>) {
    // Changed by hand since: that stays.
    let before = replaced.take().filter(|r| r.by == *now).map(|r| r.before);
    match wanted {
        Some(by) => {
            let before = before.unwrap_or_else(|| now.clone());
            *now = by.clone();
            *replaced = Some(Replaced { before, by });
        }
        None => {
            if let Some(before) = before {
                *now = before;
            }
        }
    }
}

/// The shortcuts and the skin in use, and what view presets replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linked {
    keys: KeysRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    skin: Option<SkinRef>,
    replaced: ReplacedByView,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplacedByView {
    #[serde(skip_serializing_if = "Option::is_none")]
    keys: Option<Replaced<KeysRef>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skin: Option<Replaced<SkinRef>>,
}

/// A view preset: one of the app's by its id, or one's own by its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewId {
    App(&'static str),
    Own(usize),
}

/// `name`, or with a number after it if `taken`.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let numbered = (2..).map(|n| {
        let number = format!(" {n}");
        let short: String = name.chars().take(NAME_CHARS - number.len()).collect();
        format!("{}{number}", short.trim_end())
    });
    std::iter::once(name.to_owned()).chain(numbered).find(|n| !taken(n)).unwrap_or_default()
}

/// A name that can be shown, or `None` if nothing is left of it.
fn tidy_name(name: &str) -> Option<String> {
    let plain: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = plain.trim().chars().take(NAME_CHARS).collect();
    Some(name.trim_end().to_owned()).filter(|n| !n.is_empty())
}

impl Preferences {
    fn own_keys(&self, name: &str) -> Option<&KeyPreset> {
        self.key_presets.iter().find(|p| p.name == name)
    }

    /// Shortcuts to start from, and what differs.
    pub fn keys_of(&self, keys: &KeysRef) -> (KeyBase, &BTreeMap<String, String>) {
        static NONE: BTreeMap<String, String> = BTreeMap::new();
        match keys {
            KeysRef::App(base) => (*base, &NONE),
            KeysRef::Own(name) => {
                self.own_keys(name).map_or((KeyBase::Performance, &NONE), |p| (p.base, &p.keys))
            }
        }
    }

    pub fn keys_exist(&self, keys: &KeysRef) -> bool {
        match keys {
            KeysRef::App(_) => true,
            KeysRef::Own(name) => self.own_keys(name).is_some(),
        }
    }

    /// Every shortcut preset there is.
    pub fn all_keys(&self) -> Vec<KeysRef> {
        let own = self.key_presets.iter().map(|p| KeysRef::Own(p.name.clone()));
        KeyBase::ALL.into_iter().map(KeysRef::App).chain(own).collect()
    }

    /// Adds `preset`, under another name if its own is taken, and returns it.
    fn add_keys(&mut self, mut preset: KeyPreset) -> KeysRef {
        let name = tidy_name(&preset.name).unwrap_or_else(|| tr("My keys").into());
        preset.name = free_name(&name, |n| self.key_name_taken(n));
        self.key_presets.push(preset.clone());
        KeysRef::Own(preset.name)
    }

    fn key_name_taken(&self, name: &str) -> bool {
        let same = |other: &str| other.to_lowercase() == name.to_lowercase();
        KeyBase::ALL.iter().any(|b| same(&b.label())) || self.key_presets.iter().any(|p| same(&p.name))
    }

    /// A copy of the shortcuts in use, to change; it is used from now on.
    pub fn copy_keys(&mut self) {
        let (base, keys) = self.keys_of(&self.keys);
        let name = fill(tr("{} copy"), &[&self.keys.label()]);
        self.keys = self.add_keys(KeyPreset { name: name.into(), base, keys: keys.clone() });
    }

    /// A new preset with the app's keys of `base` and `keys` changed; it is
    /// used from now on.
    pub fn new_keys(&mut self, base: KeyBase, keys: BTreeMap<String, String>) {
        self.keys = self.add_keys(KeyPreset { name: tr("My keys").into(), base, keys });
    }

    /// The preset in use, to change a key in. The app's stay as they are:
    /// the change goes into a new one, and `true` comes back.
    pub fn keys_to_change(&mut self) -> (&mut KeyPreset, bool) {
        let own = match &self.keys {
            KeysRef::Own(name) => self.key_presets.iter().position(|p| p.name == *name),
            KeysRef::App(_) => None,
        };
        let new = own.is_none();
        let at = own.unwrap_or_else(|| {
            let base = self.keys_of(&self.keys).0;
            self.keys =
                self.add_keys(KeyPreset { name: tr("My keys").into(), base, keys: BTreeMap::new() });
            self.key_presets.len() - 1
        });
        (&mut self.key_presets[at], new)
    }

    /// Settings from before there were presets: the keys moved then become
    /// one.
    pub fn repair_keys(&mut self) {
        let moved = std::mem::take(&mut self.key_bindings);
        if !moved.is_empty() {
            self.keys =
                self.add_keys(KeyPreset { name: tr("My keys").into(), base: KeyBase::Performance, keys: moved });
        }
        if !self.keys_exist(&self.keys) {
            self.keys = KeysRef::default();
        }
    }
}

/// The id of the app's EXPORT view.
pub const EXPORT_VIEW: &str = "export";

impl Config {
    /// Every view preset: which, its name and what it is linked to.
    pub fn view_presets(&self) -> Vec<(ViewId, Text, ViewLinks)> {
        let app = LayoutPreset::built_in(self.four_decks);
        let app = app.iter().map(|p| (ViewId::App(p.id), data(&p.name), self.links_of(p)));
        let own = self.layout_presets.iter().enumerate();
        app.chain(own.map(|(i, p)| (ViewId::Own(i), data(&p.name), p.links.clone()))).collect()
    }

    /// What a view preset is linked to; the app's can be linked too.
    pub fn links_of(&self, preset: &LayoutPreset) -> ViewLinks {
        self.app_view_links.get(preset.id).unwrap_or(&preset.links).clone()
    }

    pub fn set_links(&mut self, view: ViewId, links: ViewLinks) {
        match view {
            ViewId::App(id) => {
                self.app_view_links.insert(id.to_owned(), links);
            }
            ViewId::Own(i) => {
                if let Some(preset) = self.layout_presets.get_mut(i) {
                    preset.links = links;
                }
            }
        }
    }

    /// Changes every link, in the view presets and to go back to.
    fn change_links(&mut self, change: impl Fn(&mut ViewLinks)) {
        for (view, _, mut links) in self.view_presets() {
            let before = links.clone();
            change(&mut links);
            if links != before {
                self.set_links(view, links);
            }
        }
    }

    /// Chooses a view preset, with what it is linked to.
    pub fn use_view(&mut self, preset: LayoutPreset, four: bool) {
        let links = self.links_of(&preset);
        let before = (self.view(), self.linked());
        // EXPORT has layouts of its own: the others are there afterwards.
        match preset.view.as_ref().map_or(self.export_decks, |v| v.export_decks) {
            0 => {
                self.presets_used[usize::from(four)] = preset.key();
                *self.deck_layout_mut(four) = preset.layout;
            }
            _ if preset.id == EXPORT_VIEW => self.layout_export = [1, 2].map(DeckLayout::prepare),
            decks => self.layout_export[usize::from(decks.min(2)) - 1] = preset.layout,
        }
        if let Some(view) = preset.view {
            self.set_view(view);
        }
        let keys = links.keys.filter(|k| self.prefs.keys_exist(k));
        switch(&mut self.prefs.keys, &mut self.replaced_by_view.keys, keys);
        let skin = links.skin.filter(|s| s.skin().is_some());
        self.switch_skin(|now, replaced| switch(now, replaced, skin));
        if before.0.export_decks == 0 && self.export_decks > 0 {
            let linked = [before.1, self.linked()];
            self.before_export = Some(Box::new(BeforeExport { view: before.0, linked }));
        }
    }

    /// Two or four decks, in the layout used until now and always with the
    /// same buttons. An arrangement made by hand for that many decks stays.
    pub fn show_decks(&mut self, four: bool) {
        if std::mem::replace(&mut self.four_decks, four) == four {
            return;
        }
        let (to, there) = (LayoutPreset::built_in(four), self.deck_layout(four));
        let given = if four { &self.given_four } else { &self.given_two };
        let own = self.layout_presets.iter();
        let unchanged = to.iter().chain(own).map(|p| &p.layout).chain(given).any(|l| l.same_as(there));
        let now = self.deck_layout(!four).clone();
        // A preset can be a little different for that many decks.
        let same = LayoutPreset::built_in(!four).iter().position(|p| p.layout.same_as(&now));
        let layout = same.map_or(now, |i| to[i].layout.clone());
        self.presets_used[usize::from(four)] = self.presets_used[usize::from(!four)].clone();
        if !unchanged {
            self.deck_layout_mut(four).show_same_as(&layout);
            return;
        }
        *(if four { &mut self.given_four } else { &mut self.given_two }) = Some(layout.clone());
        *self.deck_layout_mut(four) = layout;
    }

    /// The preset on screen (its [`LayoutPreset::key`]), and whether
    /// something in it was changed since.
    pub fn preset_in_use(&self) -> Option<(String, bool)> {
        let (exporting, view) = (self.exporting(), self.view());
        let chosen = match exporting {
            Some(_) => EXPORT_VIEW,
            None => &self.presets_used[usize::from(self.four_decks)],
        };
        let fits = |preset: &LayoutPreset| {
            let layout = match exporting {
                Some(decks) if preset.id == EXPORT_VIEW => &DeckLayout::prepare(decks),
                _ => &preset.layout,
            };
            // EXPORT is the same one with one deck or two.
            let same_view = |v: &ViewSettings| {
                let decks = if preset.id == EXPORT_VIEW { exporting.unwrap_or(1) } else { v.export_decks };
                ViewSettings { export_decks: decks, ..v.clone() }.matches(&view)
            };
            layout.same_as(self.shown_layout()) && preset.view.as_ref().is_none_or(same_view)
        };
        let mut all = LayoutPreset::built_in(self.four_decks);
        all.extend(self.layout_presets.iter().cloned());
        // Of two that are the same, the one chosen.
        all.sort_by_key(|p| p.key() != chosen);
        let fitting = all.iter().find(|p| fits(p)).map(|p| (p.key(), false));
        // None known, as in older settings: the one the decks are from.
        let from = || {
            let chosen = all.first().filter(|p| p.key() == chosen);
            chosen.or_else(|| all.iter().find(|p| p.layout.same_as(self.shown_layout())))
        };
        fitting.or_else(|| from().map(|p| (p.key(), true)))
    }

    /// From EXPORT back to the view before it, with its shortcuts and skin.
    pub fn leave_export(&mut self) {
        if self.export_decks == 0 {
            return;
        }
        match self.before_export.take() {
            Some(before) => {
                let BeforeExport { view, linked: [was, after] } = *before;
                self.set_view(view);
                self.go_back(was, &after);
            }
            None => self.set_view(Config::default().view()),
        }
        self.export_decks = 0;
    }

    fn switch_skin(&mut self, change: impl FnOnce(&mut SkinRef, &mut Option<Replaced<SkinRef>>)) {
        let Some(mut now) = SkinRef::of(self.prefs.chosen_skin()) else { return };
        change(&mut now, &mut self.replaced_by_view.skin);
        if let Some(skin) = now.skin()
            && skin != self.prefs.chosen_skin()
        {
            self.prefs.choose_skin(skin);
        }
    }

    pub fn linked(&self) -> Linked {
        Linked {
            keys: self.prefs.keys.clone(),
            skin: SkinRef::of(self.prefs.chosen_skin()),
            replaced: self.replaced_by_view.clone(),
        }
    }

    /// Back to the shortcuts and skin from `before` a controller's view took
    /// over, where they are still as they were `after` that.
    pub fn go_back(&mut self, before: Linked, after: &Linked) {
        if self.prefs.keys == after.keys && self.prefs.keys_exist(&before.keys) {
            self.prefs.keys = before.keys;
        }
        if SkinRef::of(self.prefs.chosen_skin()) == after.skin
            && let Some(skin) = before.skin.and_then(|s| s.skin())
        {
            self.prefs.choose_skin(skin);
        }
        self.replaced_by_view = before.replaced;
    }

    /// Gives the shortcut preset `old` another name; its links follow. Not
    /// if there is one of that name.
    pub fn rename_keys(&mut self, old: &str, new: &str) -> bool {
        let Some(new) = tidy_name(new) else { return false };
        let only_case = new.to_lowercase() == old.to_lowercase();
        if new == old || (!only_case && self.prefs.key_name_taken(&new)) {
            return false;
        }
        let Some(preset) = self.prefs.key_presets.iter_mut().find(|p| p.name == old) else { return false };
        preset.name.clone_from(&new);
        let (old, new) = (KeysRef::Own(old.to_owned()), KeysRef::Own(new));
        let rename = |keys: &mut KeysRef| {
            if *keys == old {
                *keys = new.clone();
            }
        };
        rename(&mut self.prefs.keys);
        if let Some(r) = &mut self.replaced_by_view.keys {
            rename(&mut r.before);
            rename(&mut r.by);
        }
        self.change_links(|links| links.keys.iter_mut().for_each(rename));
        true
    }

    /// Deletes a shortcut preset and the links to it.
    pub fn delete_keys(&mut self, name: &str) {
        let gone = KeysRef::Own(name.to_owned());
        let base = self.prefs.keys_of(&gone).0;
        self.prefs.key_presets.retain(|p| p.name != name);
        if self.prefs.keys == gone {
            self.prefs.keys = KeysRef::App(base);
        }
        if self.replaced_by_view.keys.as_ref().is_some_and(|r| r.before == gone || r.by == gone) {
            self.replaced_by_view.keys = None;
        }
        let link = Link::Keys(gone);
        self.change_links(|links| {
            if links.has(&link) {
                links.set(&link, false);
            }
        });
    }
}

/// A shortcut preset as a file.
#[derive(Serialize, Deserialize)]
struct KeysFile {
    rofloxbox_shortcuts: u32,
    #[serde(flatten)]
    preset: KeyPreset,
}

fn keys_text(preset: KeyPreset) -> Result<String> {
    Ok(toml::to_string_pretty(&KeysFile { rofloxbox_shortcuts: KEYS_VERSION, preset })?)
}

fn read_keys(text: &str) -> Result<KeyPreset> {
    let file: KeysFile = match toml::from_str(text) {
        Ok(file) => file,
        Err(_) => bail!(tr("these are not RofLoxBox shortcuts")),
    };
    if file.rofloxbox_shortcuts > KEYS_VERSION {
        bail!(tr("it was made by a newer version of RofLoxBox"));
    }
    Ok(file.preset)
}

impl Preferences {
    pub fn export_keys(&self, path: &Path) -> Result<()> {
        let (base, keys) = self.keys_of(&self.keys);
        let preset = KeyPreset { name: self.keys.label().into(), base, keys: keys.clone() };
        Ok(std::fs::write(path, keys_text(preset)?)?)
    }

    /// Adds the shortcuts in a file, and uses them.
    pub fn import_keys(&mut self, path: &Path) -> Result<()> {
        let preset = read_keys(&String::from_utf8_lossy(&std::fs::read(path)?))?;
        self.keys = self.add_keys(preset);
        Ok(())
    }
}

/// A file of view presets, with the shortcuts and skins they are linked to.
#[derive(Serialize, Deserialize)]
struct ViewsFile {
    rofloxbox_view_presets: u32,
    presets: Vec<LayoutPreset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shortcuts: Vec<KeyPreset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skins: Vec<SharedSkin>,
}

#[derive(Serialize, Deserialize)]
struct SharedSkin {
    /// The links' name for it.
    file: SkinRef,
    look: Look,
}

impl Config {
    fn views_text(&self) -> Result<String> {
        let links = || self.layout_presets.iter().map(|p| &p.links);
        let mut shortcuts: Vec<KeyPreset> = Vec::new();
        for name in links().filter_map(|l| match &l.keys {
            Some(KeysRef::Own(name)) => Some(name),
            _ => None,
        }) {
            if let Some(preset) = self.prefs.own_keys(name).filter(|p| !shortcuts.contains(p)) {
                shortcuts.push(preset.clone());
            }
        }
        let mut skins: Vec<SharedSkin> = Vec::new();
        for file in links().filter_map(|l| l.skin.as_ref()) {
            if let Some(look) = file.skin().and_then(crate::own_skins::look)
                && skins.iter().all(|s| s.file != *file)
            {
                skins.push(SharedSkin { file: file.clone(), look });
            }
        }
        let presets = self.layout_presets.clone();
        let file = ViewsFile { rofloxbox_view_presets: VIEWS_VERSION, presets, shortcuts, skins };
        Ok(serde_json::to_string_pretty(&file)?)
    }

    pub fn export_views(&self, path: &Path) -> Result<()> {
        Ok(std::fs::write(path, self.views_text()?)?)
    }

    /// Adds the view presets in a file, in place of ones with their names;
    /// returns how many.
    pub fn import_views(&mut self, path: &Path) -> Result<usize> {
        self.take_views(&std::fs::read_to_string(path)?)
    }

    fn take_views(&mut self, text: &str) -> Result<usize> {
        let file: ViewsFile = match serde_json::from_str(text) {
            Ok(file) => file,
            Err(err) => bail!(fill(tr("not a RofLoxBox presets file ({})"), &[&data(err.to_string())])),
        };
        // What the links in the file are called here.
        let keys: Vec<(String, KeysRef)> = file
            .shortcuts
            .into_iter()
            .map(|preset| {
                let name = preset.name.clone();
                let there = self.prefs.own_keys(&name) == Some(&preset);
                (name.clone(), if there { KeysRef::Own(name) } else { self.prefs.add_keys(preset) })
            })
            .collect();
        let mut skins = Vec::new();
        for SharedSkin { file, look } in file.skins {
            let there = file.skin().and_then(crate::own_skins::look).is_some_and(|l| l == look);
            let here = if there { Some(file.clone()) } else { SkinRef::of(crate::own_skins::add(look)?) };
            skins.push((file, here));
        }
        let count = file.presets.len();
        for mut preset in file.presets {
            preset.layout.repair();
            if let Some(KeysRef::Own(name)) = &preset.links.keys {
                preset.links.keys = keys.iter().find(|(n, _)| n == name).map(|(_, here)| here.clone());
            }
            if let Some(skin) = preset.links.skin.take() {
                let brought = skins.iter().find(|(file, _)| *file == skin).map(|(_, here)| here.clone());
                // One of the app's isn't in the file.
                preset.links.skin = brought.unwrap_or_else(|| Some(skin).filter(|s| s.0.starts_with('*')));
            }
            self.layout_presets.retain(|p| p.name != preset.name);
            self.layout_presets.push(preset);
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::DeckElement;

    fn view(name: &str, links: ViewLinks) -> LayoutPreset {
        LayoutPreset { name: name.into(), links, ..LayoutPreset::built_in(false).remove(0) }.own()
    }

    fn keys(name: &str) -> KeysRef {
        KeysRef::Own(name.into())
    }

    fn with_keys(name: &str) -> Config {
        let mut config = Config::default();
        let changed = BTreeMap::from([("left Cue".to_owned(), "X".to_owned())]);
        config.prefs.add_keys(KeyPreset { name: name.into(), base: KeyBase::Export, keys: changed });
        config
    }

    fn named(config: &Config, name: &str) -> LayoutPreset {
        LayoutPreset::built_in(false).into_iter().chain(config.layout_presets.clone()).find(|p| p.name == name).unwrap()
    }

    /// The EXPORT view comes with its shortcuts, and the ones from before
    /// come back after it, through other linked views too.
    /// EXPORT has one deck, or two; the decks from before, their layout,
    /// shortcuts and skin are back after it.
    #[test]
    fn export_has_its_own_decks() {
        let mut config = Config { four_decks: true, ..Config::default() };
        config.layout_four.set_shown(crate::layout::DeckElement::Vinyl, true);
        config.prefs.copy_keys();
        let club = config.prefs.keys.clone();
        let (four, view) = (config.layout_four.clone(), config.view());
        let export = LayoutPreset::built_in(true).into_iter().find(|p| p.id == EXPORT_VIEW).unwrap();
        config.use_view(export, true);
        assert_eq!((config.exporting(), config.four()), (Some(1), false));
        let one = config.shown_layout().clone();
        config.export_decks = 2;
        assert_ne!(*config.shown_layout(), one);
        config.shown_layout_mut().gap = 20;
        config.back_to_back = true;
        assert!(config.four(), "two DJs keep their decks");
        config.back_to_back = false;
        config.leave_export();
        assert!(config.four() && config.view() == view && *config.shown_layout() == four);
        assert_eq!(config.prefs.keys, club);
    }

    #[test]
    fn the_number_of_decks_keeps_the_preset() {
        let preset = |id: &str, four| LayoutPreset::built_in(four).into_iter().find(|p| p.id == id).unwrap();
        let mut config = Config::default();
        config.use_view(preset("classic", true), true);
        config.use_view(preset("advanced", false), false);
        config.show_decks(true);
        assert!(config.layout_four.same_as(&preset("advanced", true).layout));
        assert_eq!(config.preset_in_use(), Some(("advanced".into(), false)));
        // One that differs a little for four.
        config.show_decks(false);
        config.use_view(preset("stack", false), false);
        config.show_decks(true);
        assert!(config.layout_four.same_as(&preset("stack", true).layout));
        // Changed for two: four follow, with every later change.
        config.show_decks(false);
        for element in [DeckElement::Title, DeckElement::Slip] {
            config.layout_two.set_shown(element, false);
            assert_eq!(config.preset_in_use(), Some(("stack".into(), true)));
            let two = config.layout_two.clone();
            config.show_decks(true);
            assert!(config.layout_four.same_as(&two), "{element:?}");
            config.show_decks(false);
            assert!(config.layout_two.same_as(&two), "{element:?}");
        }
        // Changed for both: each keeps its arrangement, with the same buttons,
        // also in the saved settings.
        config.show_decks(true);
        config.layout_four.gap = 20;
        let panes = config.layout_four.panes.clone();
        let mut config: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        config.show_decks(false);
        assert_ne!(config.layout_two.gap, 20);
        config.use_view(preset("simple", false), false);
        config.show_decks(true);
        assert_eq!((config.layout_four.gap, &config.layout_four.panes), (20, &panes));
        for element in DeckElement::GROUPS.iter().flat_map(|(_, elements)| elements.iter()) {
            assert_eq!(config.layout_four.is_shown(*element), config.layout_two.is_shown(*element), "{element:?}");
        }
        assert_eq!(config.preset_in_use(), Some(("simple".into(), true)));
    }

    #[test]
    fn the_preset_in_use_is_known() {
        let mut config = Config::default();
        assert_eq!(config.preset_in_use(), Some(("simple".into(), false)));
        // Hidden and shown again: as it was.
        for shown in [false, true] {
            config.layout_two.set_shown(DeckElement::Title, shown);
            assert_eq!(config.preset_in_use(), Some(("simple".into(), !shown)));
        }
        // One's own with the same layout: the one chosen.
        config.layout_presets.push(view("Club", ViewLinks::default()));
        config.use_view(named(&config, "Club"), false);
        assert_eq!(config.preset_in_use(), Some(("own:Club".into(), false)));
        config.use_view(named(&config, "EXPORT"), false);
        for decks in [1, 2] {
            config.export_decks = decks;
            assert_eq!(config.preset_in_use(), Some((EXPORT_VIEW.into(), false)));
        }
        config.leave_export();
        config.layout_presets.clear();
        config.show_mixer = false;
        assert_eq!(config.preset_in_use(), Some(("simple".into(), true)), "the one chosen is gone");
        config.layout_two.gap = 20;
        assert_eq!(config.preset_in_use(), None);
    }

    #[test]
    fn a_view_brings_its_shortcuts_and_skin() {
        let mut config = with_keys("Mine");
        config.prefs.keys = keys("Mine");
        config.prefs.choose_skin(Skin::Ember);
        let neon = SkinRef::of(Skin::Neon);
        config.layout_presets.push(view("Club", ViewLinks { keys: None, skin: neon }));
        let (export, club, simple) =
            (named(&config, "EXPORT"), named(&config, "Club"), LayoutPreset::built_in(false).remove(0));
        config.use_view(export.clone(), false);
        assert_eq!((&config.prefs.keys, config.prefs.chosen_skin()), (&KeysRef::App(KeyBase::Export), Skin::Ember));
        config.use_view(export.clone(), false);
        config.use_view(club, false);
        assert_eq!((&config.prefs.keys, config.prefs.chosen_skin()), (&keys("Mine"), Skin::Neon));
        config.use_view(simple.clone(), false);
        assert_eq!((&config.prefs.keys, config.prefs.chosen_skin()), (&keys("Mine"), Skin::Ember));
        // Picked by hand while in the view: that stays.
        config.use_view(export.clone(), false);
        config.prefs.keys = KeysRef::default();
        config.use_view(simple, false);
        assert_eq!(config.prefs.keys, KeysRef::default());
        // The app's views can be unlinked.
        config.set_links(ViewId::App(export.id), ViewLinks::default());
        let text = toml::to_string_pretty(&config).unwrap();
        let mut read: Config = toml::from_str(&text).unwrap();
        assert!(read.links_of(&export).is_empty());
        read.use_view(export, false);
        assert_eq!(read.prefs.keys, KeysRef::default());
    }

    #[test]
    fn a_controllers_view_goes_again() {
        let mut config = with_keys("Mine");
        let export = named(&config, "EXPORT");
        let before = config.linked();
        config.use_view(export.clone(), false);
        let after = config.linked();
        config.go_back(before.clone(), &after);
        assert_eq!(config.linked(), before);
        config.use_view(export, false);
        config.prefs.keys = keys("Mine");
        config.go_back(before, &after);
        assert_eq!(config.prefs.keys, keys("Mine"));
    }

    #[test]
    fn links_follow_a_rename_and_go_with_a_deleted_preset() {
        let mut config = with_keys("Mine");
        config.prefs.keys = keys("Mine");
        let links = ViewLinks { keys: Some(keys("Mine")), skin: SkinRef::of(Skin::Neon) };
        config.layout_presets.push(view("Club", links.clone()));
        config.set_links(ViewId::App("simple"), links);
        assert!(!config.rename_keys("Mine", "export"), "taken by the app's");
        assert!(!config.rename_keys("Mine", "  "));
        assert!(config.rename_keys("Mine", " Yours "));
        assert_eq!((&config.prefs.keys, config.layout_presets[0].links.keys.as_ref()), (&keys("Yours"), Some(&keys("Yours"))));
        assert_eq!(config.app_view_links["simple"].keys, Some(keys("Yours")));
        config.delete_keys("Yours");
        assert_eq!(config.prefs.keys, KeysRef::App(KeyBase::Export));
        for links in [&config.layout_presets[0].links, &config.app_view_links["simple"]] {
            assert_eq!((&links.keys, &links.skin), (&None, &SkinRef::of(Skin::Neon)));
        }
        let export = named(&config, "EXPORT");
        assert_eq!(config.links_of(&export).keys, Some(KeysRef::App(KeyBase::Export)), "others stay");
    }

    /// The app's shortcuts don't change: what is changed goes into a copy.
    #[test]
    fn changing_the_apps_keys_makes_ones_own() {
        let mut config = Config::default();
        config.prefs.keys = KeysRef::App(KeyBase::Export);
        let (preset, new) = config.prefs.keys_to_change();
        assert_eq!((preset.base, new), (KeyBase::Export, true));
        assert!(!config.prefs.keys_to_change().1);
        config.prefs.copy_keys();
        config.prefs.copy_keys();
        assert_eq!(config.prefs.key_presets.len(), 3);
        let names: Vec<_> = config.prefs.key_presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["My keys", "My keys copy", "My keys copy copy"]);
        config.prefs.add_keys(KeyPreset { name: "my KEYS".into(), ..KeyPreset::default() });
        assert_eq!(config.prefs.key_presets[3].name, "my KEYS 2");
        let long = "x".repeat(40);
        for _ in 0..2 {
            config.prefs.add_keys(KeyPreset { name: long.clone(), ..KeyPreset::default() });
        }
        assert!(config.prefs.key_presets.iter().all(|p| p.name.chars().count() <= NAME_CHARS));
    }

    #[test]
    fn keys_moved_before_there_were_presets_are_kept() {
        let mut old: Config = toml::from_str("[prefs.key_bindings]\n\"left Cue\" = \"C\"").unwrap();
        old.prefs.repair_keys();
        assert_eq!(old.prefs.keys, keys("My keys"));
        assert_eq!(old.prefs.keys_of(&old.prefs.keys).1["left Cue"], "C");
        let mut read: Config = toml::from_str(&toml::to_string_pretty(&old).unwrap()).unwrap();
        read.prefs.repair_keys();
        assert_eq!((&read.prefs.keys, &read.prefs.key_presets), (&old.prefs.keys, &old.prefs.key_presets));
        read.prefs.key_presets.clear();
        read.prefs.repair_keys();
        assert_eq!(read.prefs.keys, KeysRef::default());
    }

    #[test]
    fn shortcut_files_are_read_back() {
        let preset = with_keys("Mine").prefs.key_presets.remove(0);
        let text = keys_text(preset.clone()).unwrap();
        assert!(text.contains("base = \"export\"") && text.contains("\"left Cue\" = \"X\""), "{text}");
        assert_eq!(read_keys(&text).unwrap(), preset);
        assert!(read_keys("four_decks = true").is_err());
        assert!(read_keys(&text.replace("shortcuts = 1", "shortcuts = 2")).is_err());
    }

    /// Exported views take their shortcuts and skins with them; where there
    /// are others of that name, they get another.
    #[test]
    fn exported_views_bring_what_they_are_linked_to() {
        let mut config = with_keys("Mine");
        let skin = crate::own_skins::copy(Skin::Carbon).unwrap();
        let skin = SkinRef::of(skin);
        config.layout_presets.push(view("Club", ViewLinks { keys: Some(keys("Mine")), skin: skin.clone() }));
        let app = ViewLinks { keys: Some(KeysRef::App(KeyBase::Export)), skin: SkinRef::of(Skin::Neon) };
        config.layout_presets.push(view("Home", app.clone()));
        let text = config.views_text().unwrap();
        // Back where it came from: nothing twice.
        assert_eq!(config.take_views(&text).unwrap(), 2);
        assert_eq!((config.prefs.key_presets.len(), config.layout_presets.len()), (1, 2));
        assert_eq!(config.layout_presets[0].links.skin, skin);
        // Elsewhere.
        let mut other = Config::default();
        other.prefs.add_keys(KeyPreset { name: "Mine".into(), ..KeyPreset::default() });
        other.take_views(&text).unwrap();
        assert_eq!(other.layout_presets[0].links.keys, Some(keys("Mine 2")));
        assert_eq!(other.prefs.keys_of(&keys("Mine 2")).1["left Cue"], "X");
        assert_eq!(other.layout_presets[1].links, app);
        assert!(other.take_views("{}").is_err());
    }
}
