//! Shows texts in the chosen language, for all of the app's crates. The
//! languages themselves (their files, and which is chosen) are the app's;
//! without one, as in the command-line tool, texts stay English.
//!
//! An error someone can do something about, or should know of, has its text
//! in `tr` too: `bail!(tr("the session is empty"))`,
//! `.with_context(|| fill(tr("opening {}"), &[&path.display()]))`. The app
//! shows it with [`why`]. The build looks after both (`app/build/texts.rs`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Display;
use std::io::ErrorKind;
use std::sync::RwLock;

/// The chosen language's texts.
#[derive(Clone, Copy)]
struct Chosen {
    texts: &'static HashMap<String, String>,
    numbers: &'static [String],
}

static CHOSEN: RwLock<Option<Chosen>> = RwLock::new(None);

/// Shows texts by `texts` from now on (English to translation), with the
/// numbers that take each form of a word but the last; `None`: in English.
pub fn choose(language: Option<(&'static HashMap<String, String>, &'static [String])>) {
    if let Ok(mut chosen) = CHOSEN.write() {
        *chosen = language.map(|(texts, numbers)| Chosen { texts, numbers });
    }
}

/// Starts each translation of a text that has one for each kind of number,
/// and stands between the numbers and the translation: such a text is kept
/// as one string, which [`fill`] takes apart.
pub const BY_NUMBER: char = '\u{1}';
pub const THEN: char = '\u{2}';
/// The numbers without a translation of their own.
pub const OTHER: &str = "other";

/// The translations of a text with the numbers each is for (`other` last);
/// just the text when it has only one.
fn by_number(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let all = text.strip_prefix(BY_NUMBER);
    all.unwrap_or(text).split(BY_NUMBER).map(|t| t.split_once(THEN).unwrap_or((OTHER, t)))
}

/// A text for the screen. The app's labels, buttons and messages take
/// nothing else (`app/src/gui.rs`), and there are only these ways to make
/// one, so a text nobody can translate doesn't compile:
///
/// - [`tr`], [`Msg::tr`] and [`fill`]: in the chosen language;
/// - [`keep!`](crate::keep): stays as it is in every language, on purpose
///   (`CUE`, `dB`);
/// - [`data`]: not the app's own words, like a track's title or a path;
/// - [`why`] and [`file_error`]: why something failed.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Text(Cow<'static, str>);

impl Text {
    pub const EMPTY: Self = Self(Cow::Borrowed(""));

    /// For [`keep!`](crate::keep).
    #[doc(hidden)]
    pub fn kept(text: std::fmt::Arguments<'_>) -> Self {
        // Borrowed when there are no values in it.
        Self(text.as_str().map_or_else(|| text.to_string().into(), Cow::Borrowed))
    }

    /// One after another, with `between` (a dash, a line end) in between.
    pub fn join(texts: impl IntoIterator<Item = Self>, between: &str) -> Self {
        Self(texts.into_iter().map(|t| t.0).collect::<Vec<_>>().join(between).into())
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.0.into_owned()
    }
}

impl From<&Self> for Text {
    fn from(text: &Self) -> Self {
        text.clone()
    }
}

impl From<Text> for anyhow::Error {
    fn from(text: Text) -> Self {
        Self::msg(text)
    }
}

impl std::ops::AddAssign for Text {
    fn add_assign(&mut self, more: Self) {
        self.0.to_mut().push_str(&more);
    }
}

impl std::ops::Add for Text {
    type Output = Self;
    fn add(mut self, more: Self) -> Self {
        self += more;
        self
    }
}

/// A text that stays as it is in every language: `keep!("CUE")`, or with
/// values like `format!`: `keep!("{:.1} dB", gain)`.
#[macro_export]
macro_rules! keep {
    ($text:literal $($value:tt)*) => {
        $crate::Text::kept(format_args!($text $($value)*))
    };
}

/// What [`data`] takes.
#[diagnostic::on_unimplemented(
    message = "`data` doesn't take a `{Self}`",
    label = "this could be words written in the code, which would show in English in every language",
    note = "words of the app: tr(\"…\") or keep!(\"CUE\"); data: pass the `String` it comes from; see docs/texts.md"
)]
pub trait Data: Display {}

macro_rules! data_types {
    ($($t:ty)*) => {$(impl Data for $t {})*};
}
data_types! {
    String std::path::Display<'_> char bool Cow<'_, str> std::io::Error
    u8 u16 u32 u64 usize i8 i16 i32 i64 isize f32 f64
}
impl<T: Data + ?Sized> Data for &T {}

/// Not the app's own words: a title, a name someone gave, a path, a number.
///
/// A `&str` could be words written in the code, so it isn't taken: those go
/// through [`tr`] or [`keep!`](crate::keep). One that really is data is
/// passed as a `String`.
pub fn data(text: impl Data) -> Text {
    Text(text.to_string().into())
}

/// `text` in the chosen language. The build takes the texts for the
/// language files from the source, so it has to be written right here; one
/// kept somewhere first is a [`Msg`].
pub fn tr(text: &'static str) -> Text {
    let texts = CHOSEN.read().ok().and_then(|c| *c);
    let translated = texts.and_then(|c| c.texts.get(text)).filter(|t| !t.is_empty());
    Text(Cow::Borrowed(translated.map_or(text, String::as_str)))
}

/// A text translated where it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Msg(&'static str);

impl Msg {
    /// In the chosen language.
    pub fn tr(self) -> Text {
        tr(self.0)
    }

    /// The English, for ids and settings.
    pub const fn id(self) -> &'static str {
        self.0
    }
}

/// Marks a text translated where it is shown.
pub const fn msg(text: &'static str) -> Msg {
    Msg(text)
}

/// The app's own text that is in a file, like those of the guided tours.
pub fn from_file(text: &str) -> Text {
    let texts = CHOSEN.read().ok().and_then(|c| *c);
    let translated = texts.and_then(|c| c.texts.get(text)).filter(|t| !t.is_empty());
    translated.map_or_else(|| Text(text.to_owned().into()), |t| Text(Cow::Borrowed(t)))
}

/// What can stand in a text: numbers, other [`Text`]s, paths. Not a plain
/// string: it could be a word nobody translated.
#[diagnostic::on_unimplemented(
    message = "a value in a text can't be a `{Self}`",
    label = "a plain string would show in English in every language",
    note = "use tr(\"…\"), fill(tr(\"… {{}}\"), …), keep!(\"CUE\") or data(…): see docs/texts.md"
)]
pub trait Value {
    fn show(&self) -> String;
}

macro_rules! values {
    ($($t:ty)*) => {$(
        impl Value for $t {
            fn show(&self) -> String {
                self.to_string()
            }
        }
    )*};
}
values!(u8 u16 u32 u64 usize i8 i16 i32 i64 isize f32 f64 char Text std::path::Display<'_>);

impl<T: Value + ?Sized> Value for &T {
    fn show(&self) -> String {
        (**self).show()
    }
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
pub fn fill(text: Text, values: &[&dyn Value]) -> Text {
    let numbers = CHOSEN.read().ok().and_then(|c| *c).map_or(&[][..], |c| c.numbers);
    Text(fill_with(&text, values, numbers).into())
}

/// [`fill`] with the numbers that take each form of a word but the last.
pub fn fill_with(text: &str, values: &[&dyn Value], numbers: &[String]) -> String {
    let number = values.first().and_then(|v| v.show().parse().ok());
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
            (Some(value), None) => out.push_str(&value.show()),
            (Some(value), Some(forms)) => out.push_str(form(forms, &value.show(), numbers)),
            (None, _) => out.push_str(&after[..=close]),
        }
        rest = &after[close + 1..];
    }
    out + rest
}

/// Why something failed, for the screen: the error and what caused it.
pub fn why(err: &anyhow::Error) -> Text {
    let mut causes: Vec<String> = err
        .chain()
        .map(|cause| cause.downcast_ref::<std::io::Error>().map_or_else(|| cause.to_string(), |e| file_error(e).into()))
        .collect();
    // Told by one part of the app and again by the next ("opening …").
    causes.dedup();
    data(causes.join(": "))
}

/// Why the system refused something with a file; its own words are English
/// (or in the language of Windows).
pub fn file_error(err: &std::io::Error) -> Text {
    // One made by a library, with a text of its own.
    if err.get_ref().is_some() {
        return data(err);
    }
    match err.kind() {
        ErrorKind::NotFound => tr("the file or folder is not there"),
        ErrorKind::PermissionDenied => tr("not allowed: no permission, or another program has it open"),
        ErrorKind::StorageFull => tr("the disk is full"),
        ErrorKind::ReadOnlyFilesystem => tr("the disk can only be read, not written to"),
        ErrorKind::AlreadyExists => tr("it is there already"),
        ErrorKind::ResourceBusy => tr("another program is using it"),
        ErrorKind::UnexpectedEof => tr("the file ends too early"),
        ErrorKind::TimedOut => tr("it took too long to answer"),
        _ => data(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_texts_take_values() {
        let gain = 1.25;
        assert_eq!(keep!("CUE"), "CUE");
        assert_eq!(keep!("{gain:.1} dB"), "1.2 dB");
        assert_eq!(keep!("{:+}", 3), "+3");
    }

    #[test]
    fn values_go_where_the_language_puts_them() {
        assert_eq!(fill_with("{} of {} tracks", &[&3, &10], &[]), "3 of 10 tracks");
        assert_eq!(fill_with("z {2} hotovo {1}", &[&3, &10], &[]), "z 10 hotovo 3");
        assert_eq!(fill_with("100 % {", &[], &[]), "100 % {");
        assert_eq!(fill_with("{} {9}", &[&keep!("{{}}")], &[]), "{} {9}");
    }

    #[test]
    fn words_follow_their_number() {
        let czech = ["1", "2-4"].map(str::to_owned);
        let tracks = |n: &dyn Value| fill_with("{1} {1:skladba|skladby|skladeb}", &[n], &czech);
        assert_eq!(tracks(&1), "1 skladba");
        assert_eq!(tracks(&3), "3 skladby");
        for n in [0, 5, 11, 21, 22, 104] {
            assert_eq!(tracks(&n), format!("{n} skladeb"));
        }
        assert_eq!(tracks(&keep!("many")), "many skladeb");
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
    fn errors_tell_their_causes() {
        use anyhow::Context;
        let missing = std::fs::read("no such file").context("opening it").unwrap_err();
        assert_eq!(&*why(&missing), "opening it: the file or folder is not there");
        assert_eq!(&*why(&missing.context("opening it")), "opening it: the file or folder is not there");
        let own = std::io::Error::new(ErrorKind::NotFound, "no such stem");
        assert_eq!(&*why(&own.into()), "no such stem");
    }
}
