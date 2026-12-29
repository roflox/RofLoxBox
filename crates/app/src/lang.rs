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
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, RwLock};

/// Built-in language files: (code, contents).
const BUILT_IN: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/languages.rs"));

/// The language the texts are written in.
pub const ENGLISH: &str = "en";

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

/// Starts each translation of a text that has one for each kind of number,
/// and stands between the numbers and the translation: such a text is kept
/// as one string, which [`fill`] takes apart.
const BY_NUMBER: char = '\u{1}';
const THEN: char = '\u{2}';
/// The numbers without a translation of their own.
const OTHER: &str = "other";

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

/// The translations of a text with the numbers each is for (`other` last);
/// just the text when it has only one.
fn by_number(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let all = text.strip_prefix(BY_NUMBER);
    all.unwrap_or(text).split(BY_NUMBER).map(|t| t.split_once(THEN).unwrap_or((OTHER, t)))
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
            .map_err(|err| crate::deck::note(format!("Language file {code}.toml: {err}")))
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

/// The chosen language with its code. Texts handed out live as long as the
/// app, so a language once shown stays in memory (about 0.2 MB each).
static CURRENT: RwLock<Option<&'static (String, Language)>> = RwLock::new(None);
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
        crate::deck::note(format!("Writing {}: {err}", dir.display()));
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
pub fn text_in(code: &str, text: &str) -> String {
    let language = LANGUAGES.read().ok().and_then(|l| l.get(code)?.1.read(code));
    let translated = language.and_then(|mut l| l.text.remove(text)).filter(|t| !t.is_empty());
    translated.unwrap_or_else(|| text.to_owned())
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
    if let Ok(mut current) = CURRENT.write() {
        *current = language;
    }
}

/// `text` in the chosen language.
pub fn tr(text: &str) -> &str {
    let language = CURRENT.read().ok().and_then(|l| *l);
    language.and_then(|l| l.1.text.get(text)).filter(|t| !t.is_empty()).map_or(text, String::as_str)
}

/// Marks a text translated where it is shown, for the list in `en.toml`.
pub const fn msg(text: &'static str) -> &'static str {
    text
}

/// Whether `number` is one of `numbers`: `1`, `2-4`, `*2-4` (ends in 2 to
/// 4), and not one of those after a `!`.
fn among(number: u64, numbers: &str) -> bool {
    let is = |part: &str| {
        let (range, number) = match part.strip_prefix('*') {
            Some(range) => {
                let digits = range.split('-').map(str::len).max().unwrap_or(1).min(9);
                (range, number % 10u64.pow(digits as u32))
            }
            None => (part, number),
        };
        let (from, to) = range.split_once('-').unwrap_or((range, range));
        from.parse().is_ok_and(|from: u64| from <= number)
            && to.parse().is_ok_and(|to: u64| number <= to)
    };
    numbers.split_whitespace().any(|p| !p.starts_with('!') && is(p))
        && !numbers.split_whitespace().filter_map(|p| p.strip_prefix('!')).any(is)
}

/// The one of `forms` (`track|tracks`) that goes with `value`.
fn form<'a>(forms: &'a str, value: &str, numbers: &[String]) -> &'a str {
    let last = forms.split('|').count() - 1;
    let which = value
        .parse()
        .ok()
        .and_then(|n| numbers.iter().position(|numbers| among(n, numbers)))
        .map_or(last, |i| i.min(last));
    forms.split('|').nth(which).unwrap_or_default()
}

/// Puts `values` into a translated text's `{}`s.
pub fn fill(text: &str, values: &[&dyn Display]) -> String {
    let language = CURRENT.read().ok().and_then(|l| *l);
    fill_with(text, values, language.map_or(&[], |l| l.1.numbers.as_slice()))
}

fn fill_with(text: &str, values: &[&dyn Display], numbers: &[String]) -> String {
    let number = values.first().and_then(|v| v.to_string().parse().ok());
    let text = by_number(text)
        .find(|(numbers, _)| *numbers == OTHER || number.is_some_and(|n| among(n, numbers)))
        .map_or(text, |(_, text)| text);
    let mut out = String::with_capacity(text.len() + 16);
    let (mut rest, mut next) = (text, 0);
    while let Some(open) = rest.find('{') {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = after.find('}') else {
            rest = after;
            break;
        };
        let (index, forms) = match after[1..close].split_once(':') {
            Some((index, forms)) => (index, Some(forms)),
            None => (&after[1..close], None),
        };
        let index = if index.is_empty() {
            next += 1;
            Some(next - 1)
        } else {
            index.parse::<usize>().ok().and_then(|n| n.checked_sub(1))
        };
        match (index.and_then(|i| values.get(i)), forms) {
            (Some(value), None) => out.push_str(&value.to_string()),
            (Some(value), Some(forms)) => out.push_str(form(forms, &value.to_string(), numbers)),
            (None, _) => out.push_str(&after[..=close]),
        }
        rest = &after[close + 1..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// The string literal `source` starts with, unescaped.
    fn literal(source: &str) -> Option<String> {
        let mut chars = source.trim_start().strip_prefix('"')?.chars().peekable();
        let mut text = String::new();
        loop {
            match chars.next()? {
                '"' => return Some(text),
                '\\' => match chars.next()? {
                    '\n' => while chars.next_if(|c| c.is_whitespace()).is_some() {},
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    other => text.push(other),
                },
                c => text.push(c),
            }
        }
    }

    /// Every text marked in the app's source with `tr("…")` or `msg("…")`.
    fn texts() -> BTreeSet<String> {
        fn walk(dir: &Path, found: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && !path.ends_with("src/lang.rs")
                {
                    let source = std::fs::read_to_string(&path).unwrap();
                    for call in ["tr(", "msg("] {
                        for (at, _) in source.match_indices(call) {
                            let word =
                                source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                            if !word && let Some(text) = literal(&source[at + call.len()..]) {
                                found.insert(text);
                            }
                        }
                    }
                }
            }
        }
        let mut found = BTreeSet::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        found.extend(crate::tour::texts());
        found
    }

    fn quoted(text: &str) -> String {
        toml::Value::String(text.to_owned()).to_string()
    }

    /// `en.toml` as it should be: every text, as itself.
    fn english() -> String {
        let mut file = String::from(
            "# Every text of the app. To add a language, save a copy of this file named by its code (de.toml, pl.toml, …),\n\
             # put the language's own name below and translate the right-hand sides. {} stands\n\
             # for a value; {1}, {2}, … put them in another order. Lines left out show in English.\n\
             # A text that changes with its number: take its line out, and at the end of the file\n\
             # give it a section of its own, with quotes around numbers that have a * or !:\n\
             #   [text.\"{} beats\"]\n\
             #   1 = \"{} doba\"\n\
             #   2-4 = \"{} doby\"\n\
             #   other = \"{} dob\"\n\
             # In texts with several numbers, {1:track|tracks} picks a word by the first value,\n\
             # {2:track|tracks} by the second. For that, a line under the name tells which numbers take each form but the last, e.g.\n\
             # numbers = [\"1\"] (English), [\"1\", \"2-4\"] (Czech: 1 | 2 to 4 | others) or\n\
             # [\"*1 !*11\", \"*2-4 !*12-14\"] (Ukrainian; * = the number ends in, ! = but not).\n\
             # Made by: cargo test -p rofloxbox-app write_english -- --ignored\n\n\
             name = \"English\"\n\n[text]\n",
        );
        for text in texts() {
            let text = basic(&text);
            file.push_str(&format!("{text} = {text}\n"));
        }
        file
    }

    /// A TOML basic string, on one line (as keys need).
    fn basic(text: &str) -> String {
        let quoted = quoted(text);
        if quoted.starts_with('"') && !quoted.starts_with("\"\"\"") {
            return quoted;
        }
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    }

    #[test]
    #[ignore = "writes languages/en.toml"]
    fn write_english() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("languages/en.toml");
        std::fs::write(path, english()).unwrap();
    }

    /// `en.toml` lists what the app shows; the others translate only texts
    /// it has, with the same values in them.
    #[test]
    fn language_files_fit_the_app() {
        let texts = texts();
        // The values shown, and how many forms each word has.
        let parts = |text: &str| {
            let (mut shown, mut forms, mut next) = (BTreeSet::new(), Vec::new(), 0);
            for part in text.split('{').skip(1).filter_map(|p| Some(p.split_once('}')?.0)) {
                if let Some((value, words)) = part.split_once(':') {
                    forms.push((value.parse::<usize>().unwrap(), words.split('|').count()));
                } else if part.is_empty() {
                    next += 1;
                    shown.insert(next);
                } else {
                    shown.insert(part.parse().unwrap());
                }
            }
            (shown, forms)
        };
        for (code, file) in BUILT_IN {
            let language: Language = toml::from_str(file).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert!(!language.name.is_empty(), "{code} has no name");
            for (text, translated) in &language.text {
                assert!(texts.contains(text), "{code}.toml has a text the app doesn't: {text:?}");
                let values = parts(text).0;
                for (_, translated) in by_number(translated) {
                    let (shown, forms) = parts(translated);
                    assert_eq!(values, shown, "{code}.toml: values in {translated:?}");
                    for (value, count) in forms {
                        assert!(
                            values.contains(&value),
                            "{code}.toml: no value {value} in {translated:?}"
                        );
                        assert_eq!(
                            count,
                            language.numbers.len() + 1,
                            "{code}.toml: forms in {translated:?}"
                        );
                    }
                }
            }
            if *code == ENGLISH {
                let missing: Vec<_> =
                    texts.iter().filter(|t| !language.text.contains_key(*t)).collect();
                assert!(missing.is_empty(), "run write_english (see en.toml); missing {missing:?}");
            }
        }
    }

    #[test]
    fn values_go_where_the_language_puts_them() {
        assert_eq!(fill("{} of {} tracks", &[&3, &10]), "3 of 10 tracks");
        assert_eq!(fill("z {2} hotovo {1}", &[&3, &10]), "z 10 hotovo 3");
        assert_eq!(fill("100 % {", &[]), "100 % {");
        assert_eq!(fill("{} {9}", &[&"{}"]), "{} {9}");
    }

    #[test]
    fn words_follow_their_number() {
        let czech = ["1", "2-4"].map(str::to_owned);
        let tracks = |n: &dyn Display| fill_with("{1} {1:skladba|skladby|skladeb}", &[n], &czech);
        assert_eq!(tracks(&1), "1 skladba");
        assert_eq!(tracks(&3), "3 skladby");
        for n in [0, 5, 11, 21, 22, 104] {
            assert_eq!(tracks(&n), format!("{n} skladeb"));
        }
        assert_eq!(tracks(&"many"), "many skladeb");
        // Each word goes by its own number.
        assert_eq!(fill_with("{1:a|b|c} {2:a|b|c}", &[&5, &1], &czech), "c a");

        let ukrainian = ["*1 !*11", "*2-4 !*12-14"].map(str::to_owned);
        let form = |n: u64| form("one|few|many", &n.to_string(), &ukrainian);
        for (n, expected) in [
            (1, "one"),
            (21, "one"),
            (101, "one"),
            (3, "few"),
            (24, "few"),
            (0, "many"),
            (11, "many"),
            (12, "many"),
            (111, "many"),
            (114, "many"),
            (25, "many"),
        ] {
            assert_eq!(form(n), expected, "{n}");
        }
    }

    #[test]
    fn a_text_can_have_a_section_by_number() {
        let read = |text: &str| toml::from_str::<Language>(&format!("name = \"x\"\n{text}"));
        let language = read(
            "[text]\n\"Deck {}\" = \"Dek {}\"\n\
             [text.\"{} of {} beats\"]\n1 = \"{} doba z {}\"\n2-4 = \"{} doby z {}\"\n\
             \"*7 !17\" = \"seven\"\nother = \"{2}: {1} dob\"\n",
        )
        .unwrap();
        let beats = |n: &dyn Display| fill_with(&language.text["{} of {} beats"], &[n, &9], &[]);
        assert_eq!(beats(&1), "1 doba z 9");
        assert_eq!(beats(&3), "3 doby z 9");
        assert_eq!(beats(&27), "seven");
        assert_eq!(beats(&17), "9: 17 dob");
        assert_eq!(beats(&"1/2"), "9: 1/2 dob");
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
