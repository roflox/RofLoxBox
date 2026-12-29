//! Labels take only `Text`s (`crates/lang`), so one that can't be translated
//! doesn't compile. This stops the build for what the compiler can't see:
//!
//! - ways around it: egui used other than through `gui.rs`, words of the app
//!   passed as `data`, errors and window titles made of plain strings;
//! - texts missing in `en.toml`, or in `cs.toml` without being under `same` in
//!   `not-translated.toml`;
//! - translations without the values of their text, or the words that stay.
//!
//! How to write texts: `docs/texts.md`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const GUIDE: &str = "see docs/texts.md";

/// The stem networks' arithmetic: its errors are faults of the app itself.
const ARITHMETIC: &[&str] = &["stems/demucs.rs", "stems/gpu.rs", "stems/mps.rs"];

/// The one file that uses egui itself.
const WRAPPER: &str = "gui.rs";

/// Ways to egui around the wrapper, and what to write instead.
const AROUND: &[(&str, &str)] = &[
    ("eframe::egui::", "crate::gui"),
    ("eframe::egui;", "crate::gui"),
    ("egui::widgets::", "crate::gui"),
    ("egui::Hyperlink", "a button"),
    ("egui::RadioButton", "ui.radio(…)"),
    ("egui::SelectableLabel", "ui.selectable_label(…)"),
    ("LayoutJob", "Text"),
    ("WidgetText", "Text"),
    (".show(ctx,", ".show_in(ctx, …)"),
    (".show(ui,", ".show_in(ui, …)"),
    (".show(|ui|", ".pop(…)"),
    (".show_ui(", ".choices(…)"),
    (".show_rows(", ".rows_in(…)"),
    (".show_viewport(", ".show_in(…)"),
    (".show_inside(", ".show_in(…)"),
    (".show_animated", ".show_in(…)"),
    (".show_unindented(", ".show_in(…)"),
    (".show_body_", ".show_in(…)"),
    (".show_header(", ".show_in(…)"),
    (".show_tooltip", ".on_hover_text(…)"),
    (".col(|", ".cell(…)"),
    ("painter.text(", ".write(…)"),
    ("painter().text(", ".write(…)"),
    (".layout_no_wrap(", ".one_line(…)"),
    (".layout_job(", ".one_line(…)"),
    (".debug_text(", ".write(…)"),
    (".hint_text(", ".worded(…)"),
    (".selected_text(", ".worded(…)"),
    (".suffix(", ".unit(…)"),
    (".prefix(", ".unit(…)"),
    (".link(", "a button"),
    (".hyperlink", "a button"),
    (".menu_image", ".menu_button(…)"),
    ("image_and_text(", "Button::new(…)"),
    (".allocate_ui(", ".allocate_ui_with_layout(…)"),
    (".allocate_new_ui(", ".scope_builder(…)"),
    (".allocate_ui_at_rect(", ".scope_builder(…)"),
    (".add_visible_ui(", ".add_enabled_ui(…)"),
    (".horizontal_centered(", ".horizontal(…)"),
    (".vertical_centered_justified(", ".vertical_centered(…)"),
    (".dnd_drop_zone", ".scope(…)"),
    (".on_disabled_hover_ui(", ".on_disabled_hover_text(…)"),
    (".on_hover_ui_at_pointer(", ".on_hover_ui(…)"),
];

/// Calls that take any string and show it (errors, the system's dialogs):
/// the words in them have to be made as a `Text`.
const PLAIN: &[&str] = &[
    "anyhow!", "bail!", "ensure!", "context", "with_context", "Err", "map_err", "ok_or", "ok_or_else",
    "add_filter", "copy_text", "set_description", "set_title", "with_title",
];

/// Calls within those whose texts nobody sees: file names, lookups.
const NOT_SHOWN: &[&str] = &[
    "arg", "args", "contains", "ends_with", "eprintln!", "expect", "get", "invalid_length", "join", "split_once", "starts_with",
    "strip_prefix", "trim_end_matches", "trim_start_matches", "with_extension", "Command::new", "Path::new",
];

/// The other crates with texts the app shows. Not `formats`: its errors are
/// places in broken files.
const CRATES: &[&str] = &["analysis", "audio", "control", "lang", "library"];

pub fn check() {
    println!("cargo:rerun-if-env-changed=ROFLOXBOX_WRITE_ENGLISH");
    let mut problems = Vec::new();
    look(&mut problems);
    for problem in problems {
        println!("cargo::error={}", problem.replace('\n', "\\n"));
    }
}

fn look(problems: &mut Vec<String>) {
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut translatable = tour_texts(app);
    for name in ["app"].iter().chain(CRATES) {
        let folder = app.join("..").join(name).join("src");
        for path in files(&folder, "rs") {
            let file = path.strip_prefix(&folder).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            let (found, code) = texts(&read(&path));
            let marked = |f: &&Found| matches!(f.calls.last().map(String::as_str), Some("tr" | "msg"));
            translatable.extend(found.iter().filter(marked).map(|f| f.text.clone()));
            // Where `tr` and its like are made.
            if *name == "lang" || file == "lang.rs" {
                continue;
            }
            let at = |line: usize, what: String| format!("crates/{name}/src/{file}:{line}: {what}; {GUIDE}");
            if !ARITHMETIC.contains(&file.as_str()) {
                problems.extend(found.iter().filter_map(|f| Some(at(f.line, wrong(f)?))));
            }
            problems.extend(not_literal(&code).map(|line| {
                at(line, "tr and msg take the text itself, in quotes, to be found for the language files".into())
            }));
            if *name == "app" && file != WRAPPER {
                for (line, text) in code.lines().enumerate() {
                    let around = AROUND.iter().filter(|(way, _)| text.contains(way));
                    problems.extend(around.map(|(way, instead)| {
                        at(line + 1, format!("{way} goes around the texts' check: use {instead}"))
                    }));
                }
            }
        }
    }

    let list = match read(&app.join("not-translated.toml")).parse::<toml::Table>() {
        Ok(list) => list,
        Err(e) => return problems.push(format!("not-translated.toml: {e}")),
    };
    let group = |name: &str| -> Vec<&str> {
        let texts = list.get(name).and_then(|g| g.get("texts")).and_then(|t| t.as_array());
        texts.into_iter().flatten().filter_map(|t| t.as_str()).collect()
    };

    let english_file = app.join("languages/en.toml");
    if std::env::var_os("ROFLOXBOX_WRITE_ENGLISH").is_some() {
        std::fs::write(&english_file, english(&translatable)).expect("writing en.toml");
    }
    let same: BTreeSet<&str> = group("same").into_iter().collect();
    for path in files(&app.join("languages"), "toml") {
        let code = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let language = match read(&path).parse::<toml::Table>() {
            Ok(language) => language,
            Err(e) => {
                problems.push(format!("{code}.toml: {e}"));
                continue;
            }
        };
        let translated = check_language(&code, &language, &translatable, &group("terms"), problems);
        let missing = translatable.iter().filter(|t| !translated.contains(t.as_str()));
        match code.as_str() {
            "en" => problems.extend(missing.map(|t| {
                format!("en.toml: no {t:?}; to add it: ROFLOXBOX_WRITE_ENGLISH=1 cargo build -p rofloxbox-app")
            })),
            "cs" => {
                let missing = missing.filter(|t| !same.contains(t.as_str()));
                problems.extend(missing.map(|t| {
                    format!("cs.toml: no {t:?} (if Czech keeps the English: under `same` in not-translated.toml)")
                }));
                let extra = same.iter().filter(|t| !translatable.contains(**t) || translated.contains(**t));
                problems.extend(extra.map(|t| {
                    format!("not-translated.toml: {t:?} is under `same`, but translated or no longer in the app")
                }));
            }
            _ => {}
        }
    }
}

/// What is wrong with a text, by the call it is in.
fn wrong(found: &Found) -> Option<String> {
    if !has_word(&found.text) {
        return None;
    }
    let calls: Vec<&str> = found.calls.iter().map(String::as_str).collect();
    let made = calls.iter().rposition(|c| matches!(*c, "tr" | "msg" | "keep!"));
    let inside = |of: &[&str]| calls.iter().rposition(|c| of.contains(c)).filter(|at| made.is_none_or(|m| m < *at));
    if inside(&["data"]).is_some() {
        return Some(format!("{:?} is the app's own words, not data: use tr(…), or keep!(…) to leave it English", found.text));
    }
    let shown = inside(PLAIN)?;
    if inside(NOT_SHOWN).is_some_and(|hidden| hidden > shown) {
        return None;
    }
    // The file endings of a dialog's filter.
    if calls[shown] == "add_filter" && shown + 1 < calls.len() {
        return None;
    }
    Some(format!("{:?} can't be translated: use tr(…), or keep!(…) to leave it English", found.text))
}

/// The lines with a `tr` or `msg` of something else than a text in quotes.
fn not_literal(code: &str) -> impl Iterator<Item = usize> {
    let calls = ["tr(", "msg("].into_iter().flat_map(move |call| code.match_indices(call).map(move |(at, _)| (at, call)));
    calls.filter_map(|(at, call)| {
        let before = &code[..at];
        let other = before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.')) || before.ends_with("fn ");
        let literal = code[at + call.len()..].trim_start().starts_with('"');
        (!other && !literal).then(|| before.matches('\n').count() + 1)
    })
}

/// Checks the translations of one language; returns the texts it has.
fn check_language<'a>(
    code: &str,
    language: &'a toml::Table,
    translatable: &BTreeSet<String>,
    terms: &[&str],
    problems: &mut Vec<String>,
) -> BTreeSet<&'a str> {
    let mut problem = |what: String| problems.push(format!("{code}.toml: {what}"));
    if language.get("name").and_then(|n| n.as_str()).is_none_or(str::is_empty) {
        problem("no name".into());
    }
    let forms = language.get("numbers").and_then(|n| n.as_array()).map_or(0, Vec::len) + 1;
    let mut has = BTreeSet::new();
    for (text, translated) in language.get("text").and_then(|t| t.as_table()).into_iter().flatten() {
        if !translatable.contains(text) {
            problem(format!("{text:?} is not a text of the app"));
        }
        // One, or one for each number.
        let all: Vec<&str> = match translated {
            toml::Value::Table(by_number) => by_number.values().filter_map(|t| t.as_str()).collect(),
            one => one.as_str().into_iter().collect(),
        };
        let values = values(text).0;
        for translated in all.iter().filter(|t| !t.is_empty()) {
            has.insert(text.as_str());
            let (shown, words) = self::values(translated);
            if shown != values {
                problem(format!("{translated:?} has other values than {text:?}"));
            }
            for (value, count) in words {
                if !values.contains(&value) {
                    problem(format!("no value {value} for the words in {translated:?}"));
                }
                if count != forms {
                    problem(format!("{count} forms of a word instead of {forms} in {translated:?}"));
                }
            }
            for term in terms.iter().filter(|t| has_term(text, t) && !translated.contains(**t)) {
                problem(format!("{term:?} stays English, but is not in {translated:?}"));
            }
        }
    }
    has
}

/// The values shown in a text (`{}`, `{2}`), and those that pick a word
/// (`{1:track|tracks}`) with how many words there are.
fn values(text: &str) -> (BTreeSet<String>, Vec<(String, usize)>) {
    let (mut shown, mut words, mut next) = (BTreeSet::new(), Vec::new(), 0);
    for part in text.split('{').skip(1).filter_map(|p| Some(p.split_once('}')?.0)) {
        if let Some((value, forms)) = part.split_once(':') {
            words.push((value.to_owned(), forms.split('|').count()));
        } else if part.is_empty() {
            next += 1;
            shown.insert(next.to_string());
        } else {
            shown.insert(part.to_owned());
        }
    }
    (shown, words)
}

/// Whether `term` is in `text` as a word of its own.
fn has_term(text: &str, term: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.match_indices(term)
        .any(|(at, _)| !word(text[..at].chars().next_back()) && !word(text[at + term.len()..].chars().next()))
}

/// The texts of the guided tours, as `tour.rs` looks them up.
fn tour_texts(app: &Path) -> BTreeSet<String> {
    let mut texts = BTreeSet::new();
    for path in files(&app.join("tours"), "toml") {
        // One that can't be read: `check_tours` tells.
        let Ok(tour) = read(&path).parse::<toml::Table>() else { continue };
        let text = |of: &toml::Value| of.as_str().map(str::to_owned);
        texts.extend(tour.get("name").and_then(text));
        for step in tour.get("step").and_then(|s| s.as_array()).into_iter().flatten() {
            texts.extend(step.get("title").and_then(text));
            texts.extend(step.get("warn").and_then(|w| Some(w.as_str()?.trim().to_owned())));
            texts.extend(step.get("action").and_then(|a| a.get("label")).and_then(text));
            let paragraphs = step.get("text").and_then(|t| t.as_str()).unwrap_or_default().split("\n\n");
            texts.extend(paragraphs.map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned));
        }
    }
    texts
}

/// The files with that extension in a folder and the folders in it.
fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let (mut found, mut left) = (Vec::new(), vec![dir.to_owned()]);
    while let Some(path) = left.pop() {
        if path.is_dir() {
            left.extend(std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
        } else if path.extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// With `\n` line ends, also where git makes them `\r\n`.
fn read(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.replace("\r\n", "\n")
}

/// `en.toml` as it should be: every text, as itself.
fn english(texts: &BTreeSet<String>) -> String {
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
         # Made by: ROFLOXBOX_WRITE_ENGLISH=1 cargo build -p rofloxbox-app\n\n\
         name = \"English\"\n\n[text]\n",
    );
    for text in texts {
        let text = basic(text);
        file.push_str(&format!("{text} = {text}\n"));
    }
    file
}

/// A TOML basic string, on one line (as keys need).
fn basic(text: &str) -> String {
    let quoted = toml::Value::String(text.to_owned()).to_string();
    if quoted.starts_with('"') && !quoted.starts_with("\"\"\"") {
        return quoted;
    }
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

/// A text in the source, and the calls it is in, innermost last.
struct Found {
    line: usize,
    text: String,
    calls: Vec<String>,
}

/// The name before the bracket at the end of `before` (`fill`, `Id::new`,
/// `format!`); empty when there is none.
fn call(before: &str) -> String {
    let before = before.trim_end();
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | ':' | '!'))
        .last()
        .map_or(before.len(), |(i, _)| i);
    let parts: Vec<&str> = before[start..].split("::").collect();
    match parts[..] {
        [.., of, last @ ("new" | "from")] => format!("{of}::{last}"),
        // `ui.data(…)`, not our `data(…)`.
        ["data"] if before[..start].ends_with('.') => String::new(),
        [.., last] => last.to_owned(),
        [] => String::new(),
    }
}

/// The texts of `source` outside comments, attributes and tests, and its
/// code without all of those (texts are left as `""`), line by line.
fn texts(source: &str) -> (Vec<Found>, String) {
    let bytes = source.as_bytes();
    let (mut found, mut open, mut i) = (Vec::new(), Vec::new(), 0);
    let (mut line, mut code) = (1, String::new());
    while i < bytes.len() {
        let rest = &source[i..];
        let skip = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if ["mod ", "pub mod ", "pub(crate) mod "].iter().any(|m| rest.strip_prefix("#[cfg(test)]\n").is_some_and(|r| r.starts_with(m))) {
            // The module, or just its declaration.
            let body = rest.find(" {\n").filter(|b| rest.find(";\n").is_none_or(|semi| *b < semi));
            body.map_or(1, |_| rest.find("\n}\n").map_or(rest.len(), |end| end + 2))
        } else if rest.starts_with("#[") {
            rest.find(']').unwrap_or(rest.len())
        } else if let Some(hashes) = raw(source, i) {
            let end = format!("\"{}", "#".repeat(hashes));
            let start = 2 + hashes;
            start + rest[start..].find(&end).unwrap_or(0) + end.len()
        } else if let Some(after) = rest.strip_prefix('\'') {
            // A character, not a lifetime.
            let mut chars = after.char_indices();
            match chars.next() {
                Some((_, '\\')) => rest[3..].find('\'').map_or(1, |e| e + 4),
                Some((_, c)) if after[c.len_utf8()..].starts_with('\'') => 2 + c.len_utf8(),
                _ => 1,
            }
        } else if rest.starts_with('"') {
            let mut end = 1;
            while bytes[i + end] != b'"' {
                end += if bytes[i + end] == b'\\' { 2 } else { 1 };
            }
            if !source[..i].ends_with('b') {
                let mut text = String::new();
                let mut parts = rest[1..end].split("\\\n");
                text.push_str(parts.next().unwrap_or_default());
                parts.for_each(|p| text.push_str(p.trim_start()));
                found.push(Found { line, text: unescaped(&text), calls: open.clone() });
            }
            end + 1
        } else {
            match bytes[i] {
                b'(' | b'[' => open.push(call(&source[..i])),
                // What a closure does is apart from the call it is given to;
                // an `if` or `match` is for it.
                b'{' if source[..i].trim_end().ends_with('|') => open.push("{".to_owned()),
                b'{' => open.push(String::new()),
                b')' | b']' | b'}' => drop(open.pop()),
                _ => {}
            }
            rest.chars().next().map_or(1, char::len_utf8)
        };
        let lines = rest[..skip].matches('\n').count();
        match bytes[i] {
            b'"' => code.push_str("\"\""),
            _ if skip == rest.chars().next().map_or(1, char::len_utf8) => code.push_str(&rest[..skip]),
            _ => {}
        }
        if skip > 1 {
            code.push_str(&"\n".repeat(lines));
        }
        line += lines;
        i += skip;
    }
    (found, code)
}

/// The `#`s of a raw string starting at `i`.
fn raw(source: &str, i: usize) -> Option<usize> {
    let rest = source[i..].strip_prefix('r')?;
    let hashes = rest.len() - rest.trim_start_matches('#').len();
    let word = source[..i].ends_with(|c: char| (c.is_alphanumeric() && c != 'b') || c == '_');
    (!word && rest[hashes..].starts_with('"')).then_some(hashes)
}

/// What a text in the source stands for.
fn unescaped(text: &str) -> String {
    let (mut out, mut chars) = (String::new(), text.chars());
    while let Some(c) = chars.next() {
        match (c, if c == '\\' { chars.next() } else { None }) {
            (_, Some('n')) => out.push('\n'),
            (_, Some('t')) => out.push('\t'),
            (_, Some('r')) => out.push('\r'),
            (_, Some('u')) => {
                let code: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
            }
            (_, Some(other)) => out.push(other),
            (c, None) => out.push(c),
        }
    }
    out
}

/// Whether there is a word in it, besides the names of values.
fn has_word(text: &str) -> bool {
    let mut words = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            c if depth == 0 => words.push(c),
            _ => {}
        }
    }
    words.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().count() > 1)
}
