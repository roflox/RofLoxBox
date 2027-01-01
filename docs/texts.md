# Texts in the app

Every text the app shows (labels, buttons, hover texts, messages, errors) is a
`Text`. The widgets take nothing else, so `ui.label("Load")` doesn't compile:
it would show in English in every language.

| What it is | Write |
|---|---|
| Words of the app | `tr("Load")` |
| Words with values in them | `fill(tr("{} of {} tracks"), &[&done, &total])` |
| Words in a constant, shown later | `const NAME: Msg = msg("Load");`, then `NAME.tr()` |
| The same in every language: gear captions, units, symbols | `keep!("CUE")`, `keep!("{gain:.1} dB")` |
| Not the app's words: a title, a file name, a port | `data(&track.title)`, `path.display()` in `fill` |
| Why something failed | `why(&err)`, or `file_error(&err)` for an `io::Error` |
| An error people can see | `bail!(tr("no tracks to export"))` |
| An error that only a fault of the app can cause | `bail!(keep!("engine lock"))` |

They are in `crate::lang` in the app and in `rofloxbox_lang` in the other crates.

```rust
use crate::gui as egui;
use crate::lang::{data, fill, tr};

ui.button(tr("Export")).on_hover_text(tr("Copies the playlist to the stick"));
self.status = Some(fill(tr("Exported {}"), &[&data(&playlist.name)]));
```

## Rules

- **Whole sentences.** `fill(tr("Delete {}?"), …)`, not `tr("Delete") + …`:
  other languages order words differently.
- **The text itself goes in `tr("…")`**, not a variable, so the build finds it.
  For one of two: `if on { tr("Stop") } else { tr("Start") }`.
- **`keep!` is a decision, not a way out.** It is for what a DJ reads the same
  in any language (`CUE`, `BPM`, `dB`, `▶`). Anything with a verb is `tr`.
- **`data` never holds words from the code.** It doesn't take a `&str`, because
  that may be one; pass the `String` it comes from.
- **egui comes from `crate::gui`**, never from `eframe::egui`. There, a few
  calls have other names, since egui's own take any string:
  `.show(ctx, …)` → `.show_in(ctx, …)`, a popup's `.show(…)` → `.pop(…)`,
  `.show_ui(…)` → `.choices(…)`, `.show_rows(…)` → `.rows_in(…)`,
  `.col(…)` → `.cell(…)`, `painter.text(…)` → `.write(…)`,
  `.hint_text(…)` / `.selected_text(…)` / a slider's `.text(…)` → `.worded(…)`,
  `.suffix(…)` → `.unit(…)`. Something missing is added in
  `crates/app/src/gui.rs`, with a `Text` in place of the string.

## After adding a text

1. `ROFLOXBOX_WRITE_ENGLISH=1 cargo build -p rofloxbox-app` puts it in
   `crates/app/languages/en.toml`. That file is never edited by hand.
2. Add the Czech to `crates/app/languages/cs.toml`. If Czech keeps the English
   on purpose, list it under `same` in `crates/app/not-translated.toml`.
3. `cargo build -p rofloxbox-app`. It stops, with the file and line, for a text
   that is missing, a translation without its `{}` values, or a way around all
   this (`crates/app/build/texts.rs`).

The guided tours (`crates/app/tours/*.toml`) are texts too: the same steps.
What's new isn't: it has a file for each language, `crates/app/whats-new/`.
