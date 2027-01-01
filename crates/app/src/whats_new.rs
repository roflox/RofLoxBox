//! What's new: a few lines for each release, in a file for each language
//! (`whats-new/en.toml`, `cs.toml`), shown once after an update and any time
//! from the Tours menu.

use std::sync::LazyLock;

use serde::Deserialize;

use crate::gui::{self as egui, Align2, RichText, Show as _, ShowOn as _, vec2};
use crate::lang::{ENGLISH, data, fill, keep, tr};

/// More than this at once (releases were skipped) goes under "Earlier".
const AT_ONCE: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    /// The <n> of 0.<n>.0.
    number: u32,
    items: Vec<String>,
}

#[derive(Deserialize)]
struct File {
    version: Vec<Release>,
}

/// The files: (language, contents).
const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/whats-new.rs"));

/// Newest first, in English. (The build has checked the files.)
static RELEASES: LazyLock<Vec<Release>> = LazyLock::new(|| read(ENGLISH));

fn read(language: &str) -> Vec<Release> {
    let file = FILES.iter().find(|(code, _)| *code == language);
    file.and_then(|(_, text)| toml::from_str::<File>(text).ok()).map(|f| f.version).unwrap_or_default()
}

/// The items of a release, in `own` language where they are in its file.
fn items<'a>(release: &'a Release, own: &'a [Release]) -> &'a [String] {
    &own.iter().find(|r| r.number == release.number).unwrap_or(release).items
}

/// The newest release there is something to tell about.
pub fn newest() -> u32 {
    RELEASES.first().map_or(0, |r| r.number)
}

/// How many of `releases` to show at first to someone who knows them up to
/// `seen`: the newest always, older ones while they are new and few.
fn shown(releases: &[Release], seen: u32) -> usize {
    let mut items = 0;
    let fits = releases.iter().enumerate().take_while(|(i, r)| {
        items += r.items.len();
        *i == 0 || (r.number > seen && items <= AT_ONCE)
    });
    fits.count()
}

/// The window in `language`; `seen` is the newest release known already.
/// Returns whether it stays open.
pub fn window(ctx: &egui::Context, language: &str, seen: u32) -> bool {
    let own = read(language);
    let (mut open, mut done) = (true, false);
    let (new, earlier) = RELEASES.split_at(shown(&RELEASES, seen));
    let list = |ui: &mut egui::Ui, releases: &[Release], numbers: bool| {
        for release in releases {
            if numbers {
                ui.label(RichText::new(keep!("0.{}.0", release.number)).small().weak());
            }
            for item in items(release, &own) {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(keep!("•")).color(crate::skin::accent()));
                    ui.add(egui::Label::new(data(item)).wrap());
                });
            }
            ui.add_space(4.0);
        }
    };
    let version = keep!("0.{}.0", newest());
    egui::Window::new(fill(tr("What's new in {}"), &[&version]))
        .id(egui::Id::new("whats new"))
        .open(&mut open)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .collapsible(false)
        .resizable(false)
        .default_width(440.0)
        .show_in(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            list(ui, new, new.len() > 1);
            if !earlier.is_empty() {
                egui::CollapsingHeader::new(tr("Earlier")).show_in(ui, |ui| list(ui, earlier, true));
            }
            ui.vertical_centered(|ui| done = ui.button(tr("Got it")).clicked());
        });
    open && !done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_new_is_shown_at_first() {
        let release = |number, items| Release { number, items: vec![String::new(); items] };
        let releases = [release(60, 3), release(58, 4), release(55, 5)];
        assert_eq!(shown(&releases, 58), 1);
        assert_eq!(shown(&releases, 55), 2);
        assert_eq!(shown(&releases, 0), 2, "not too many at once");
        assert_eq!(shown(&releases, 60), 1, "from the menu, the newest");
        assert_eq!(shown(&[], 0), 0);
    }

    #[test]
    fn other_languages_fall_back_to_english() {
        assert!(newest() > 0 && !read("cs").is_empty() && read("xx").is_empty());
        let release = |number, item: &str| Release { number, items: vec![item.to_owned()] };
        let own = [release(55, "česky")];
        assert_eq!(items(&release(55, "English"), &own), ["česky"]);
        assert_eq!(items(&release(56, "English"), &own), ["English"]);
    }

    /// People who had the app before are told once; new ones have nothing
    /// to compare with.
    #[test]
    fn only_updates_are_told_about() {
        use crate::config::Config;
        assert_eq!(Config::default().whats_new_seen, newest());
        assert_eq!(toml::from_str::<Config>("").unwrap().whats_new_seen, 0);
    }
}
