//! The app's texts in other languages. A language is one TOML file, named
//! by its code (`cs.toml`): the language's own name, and each English text
//! with its translation. Files in `crates/app/languages` are built in; ones
//! in the `languages` folder beside the settings are found at start (or with
//! Reload in Preferences), and win over a built-in one with the same name.
//! `en.toml` lists every text, to start a new language from. A text without a translation shows in English.
//!
//! ```toml
//! name = "Čeština"
//!
//! [text]
//! "Deck {}" = "Deck {}"
//! ```
//!
//! `{}` stands for a value; `{1}`, `{2}` … put them in another order.
//!
//! A text that changes with its number can have a section of its own, with a
//! translation for each kind of number (the first value in it) and one for
//! all `other`s:
//!
//! ```toml
//! [text."{} beats"]
//! 1 = "{} doba"
//! 2-4 = "{} doby"
//! other = "{} dob"
//! ```
//!
//! For texts with several numbers, `{1:track|tracks}` picks a word's form by
//! the first value, `{2:…}` by the second. `numbers` tells which numbers take each form but the last,
//! which is for all others. `*` looks at a number's last digits, `!` leaves
//! numbers out:
//!
//! ```toml
//! numbers = ["1"]                          # English: 1 | others
//! numbers = ["1", "2-4"]                   # Czech: 1 | 2 to 4 | others
//! numbers = ["*1 !*11", "*2-4 !*12-14"]    # Ukrainian: 1, 21 | 2, 23 | others
//! ```

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, RwLock};

use rofloxbox_lang::{BY_NUMBER, OTHER, THEN};
pub use rofloxbox_lang::{Msg, Text, data, file_error, fill, from_file, keep, msg, tr, why};

/// Built-in language files: (code, contents).
const BUILT_IN: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/languages.rs"));

/// The language the texts are written in.
pub const ENGLISH: &str = "en";
/// The language of a new installation.
pub const DEFAULT: &str = env!("ROFLOXBOX_LANGUAGE");

#[derive(serde::Deserialize)]
struct Language {
    name: String,
    /// Which numbers take each form of a word but the last.
    #[serde(default)]
    numbers: Vec<String>,
    #[serde(default, deserialize_with = "read_texts")]
    text: HashMap<String, String>,
}

impl Language {
    /// Takes the texts it has no translation for from `other`.
    fn fill_in(&mut self, other: Language) {
        if self.numbers.is_empty() {
            self.numbers = other.numbers;
        }
        for (text, translated) in other.text {
            let own = self.text.entry(text).or_default();
            if own.is_empty() {
                *own = translated;
            }
        }
    }
}

/// The texts of a file: each a translation, or a section of them by number.
fn read_texts<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> Result<HashMap<String, String>, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Text {
        One(String),
        ByNumber(BTreeMap<String, String>),
    }
    let texts: HashMap<String, Text> = serde::Deserialize::deserialize(from)?;
    let read = |(text, translated): (String, Text)| match translated {
        Text::One(translated) => Ok((text, translated)),
        Text::ByNumber(mut by_number) => {
            let other =
                by_number.remove(OTHER).filter(|_| text.contains('{')).ok_or_else(|| {
                    let why =
                        if text.contains('{') { "has no \"other\"" } else { "has no number in it" };
                    serde::de::Error::custom(format!("the section {text:?} {why}"))
                })?;
            by_number.retain(|_, translated| !translated.is_empty());
            // One still to be translated.
            if other.is_empty() {
                return Ok((text, other));
            }
            let all = by_number.into_iter().chain([(OTHER.to_owned(), other)]);
            Ok((text, all.map(|(n, t)| format!("{BY_NUMBER}{n}{THEN}{t}")).collect()))
        }
    };
    texts.into_iter().map(read).collect()
}

/// The languages there are, by code: the own name and where the file is.
/// Only the chosen one's texts are kept in memory.
static LANGUAGES: LazyLock<RwLock<BTreeMap<String, (String, Source)>>> =
    LazyLock::new(|| RwLock::new(find()));

/// The built-in languages and those in [`folder`].
fn find() -> BTreeMap<String, (String, Source)> {
    let mut languages = BTreeMap::new();
    let mut add = |code: &str, source: Source| {
        if let Some(language) = source.read(code) {
            languages.insert(code.to_owned(), (language.name, source));
        }
    };
    for (code, text) in BUILT_IN {
        add(code, Source::BuiltIn(text));
    }
    for file in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let path = file.path();
        if path.extension().is_some_and(|e| e == "toml")
            && let Some(code) = path.file_stem().and_then(|s| s.to_str())
        {
            add(code, Source::File(path.clone()));
        }
    }
    languages
}

enum Source {
    BuiltIn(&'static str),
    File(PathBuf),
}

impl Source {
    /// Reads the language; one that can't be read is told in the log.
    fn read(&self, code: &str) -> Option<Language> {
        let text = match self {
            Self::BuiltIn(text) => Ok((*text).to_owned()),
            Self::File(path) => std::fs::read_to_string(path),
        };
        let read = text
            .map_err(|e| e.to_string())
            .and_then(|text| toml::from_str(&text).map_err(|e| e.to_string()));
        let mut language: Language = read
            .map_err(|err| crate::deck::note(keep!("Language file {code}.toml: {err}")))
            .ok()?;
        // What an own version of a built-in language leaves out is as built
        // in, so it can be a few lines, or from an older version of the app.
        if let Self::File(_) = self
            && let Some((_, text)) = BUILT_IN.iter().find(|(built_in, _)| *built_in == code)
            && let Ok(built_in) = toml::from_str(text)
        {
            language.fill_in(built_in);
        }
        Some(language)
    }
}

/// The languages shown so far, with their codes. Texts handed out live as long as the
/// app, so a language once shown stays in memory (about 0.2 MB each).
static SHOWN: Mutex<Vec<&'static (String, Language)>> = Mutex::new(Vec::new());

/// Where language files can be added.
pub fn folder() -> PathBuf {
    crate::config::data_dir().join("languages")
}

/// Puts copies of the built-in languages into `built-in` in [`folder`], to
/// change one or start another from: this version's, so made anew each time.
/// They aren't read from there; one copied into [`folder`] itself is.
pub fn write_built_in() {
    let dir = folder().join("built-in");
    let write = || {
        std::fs::create_dir_all(&dir)?;
        BUILT_IN
            .iter()
            .try_for_each(|(code, text)| std::fs::write(dir.join(format!("{code}.toml")), text))
    };
    if let Err(err) = write() {
        crate::deck::note(keep!("Writing {}: {err}", dir.display()));
    }
}

/// The languages there are: (code, own name), English first.
pub fn all() -> Vec<(String, String)> {
    let Ok(languages) = LANGUAGES.read() else { return Vec::new() };
    let mut all: Vec<_> =
        languages.iter().map(|(code, (name, _))| (code.clone(), name.clone())).collect();
    all.sort_by_key(|(code, _)| code != ENGLISH);
    all
}

/// `text` in the language with `code`, whichever is chosen.
pub fn text_in(code: &str, text: Msg) -> Text {
    let language = LANGUAGES.read().ok().and_then(|l| l.get(code)?.1.read(code));
    let translated = language.and_then(|mut l| l.text.remove(text.id())).filter(|t| !t.is_empty());
    translated.map_or_else(|| keep!("{}", text.id()), data)
}

/// Looks for language files again, and reads the one with `code` anew.
pub fn reload(code: &str) {
    if let Ok(mut languages) = LANGUAGES.write() {
        *languages = find();
    }
    if let Ok(mut shown) = SHOWN.lock() {
        shown.clear();
    }
    set(code);
}

/// Shows the app in the language with `code` from now on (English when
/// there is no such file).
pub fn set(code: &str) {
    let Ok(mut shown) = SHOWN.lock() else { return };
    let language = shown.iter().find(|l| l.0 == code).copied().or_else(|| {
        let language = LANGUAGES.read().ok()?.get(code)?.1.read(code)?;
        let language: &'static _ = Box::leak(Box::new((code.to_owned(), language)));
        shown.push(language);
        Some(language)
    });
    rofloxbox_lang::choose(language.map(|l| (&l.1.text, l.1.numbers.as_slice())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rofloxbox_lang::fill_with;

    #[test]
    fn a_text_can_have_a_section_by_number() {
        let read = |text: &str| toml::from_str::<Language>(&format!("name = \"x\"\n{text}"));
        let language = read(
            "[text]\n\"Deck {}\" = \"Dek {}\"\n\
             [text.\"{} of {} beats\"]\n1 = \"{} doba z {}\"\n2-4 = \"{} doby z {}\"\n\
             \"*7 !17\" = \"seven\"\nother = \"{2}: {1} dob\"\n",
        )
        .unwrap();
        let beats = |n: &dyn rofloxbox_lang::Value| fill_with(&language.text["{} of {} beats"], &[n, &9], &[]);
        assert_eq!(beats(&1), "1 doba z 9");
        assert_eq!(beats(&3), "3 doby z 9");
        assert_eq!(beats(&27), "seven");
        assert_eq!(beats(&17), "9: 17 dob");
        assert_eq!(beats(&keep!("1/2")), "9: 1/2 dob");
        assert_eq!(fill_with(&language.text["Deck {}"], &[&1], &[]), "Dek 1");

        // Not translated yet: English. Unusable ones are refused, and say why.
        assert_eq!(
            read("[text.\"{} beats\"]\n1 = \"\"\nother = \"\"").unwrap().text["{} beats"],
            ""
        );
        let error = |text: &str| read(text).err().unwrap().to_string();
        assert!(error("[text.\"{} beats\"]\n1 = \"a\"").contains("no \"other\""));
        assert!(error("[text.Deck]\nother = \"a\"").contains("no number"));
    }

    #[test]
    fn an_own_version_of_a_language_can_be_a_few_lines() {
        let file = std::env::temp_dir().join(format!("cs-{}.toml", std::process::id()));
        std::fs::write(
            &file,
            "name = \"Moje\"\n[text]\n\"Break\" = \"Brejk\"\n\"Chorus\" = \"\"\n",
        )
        .unwrap();
        let own = Source::File(file.clone()).read("cs").unwrap();
        let new = Source::File(file.clone()).read("xx").unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!((own.name.as_str(), own.text["Break"].as_str()), ("Moje", "Brejk"));
        assert_eq!(own.text["Chorus"], "Refrén");
        assert_eq!(own.numbers, ["1", "2-4"]);
        assert_eq!(new.text.len(), 2);
    }
}
