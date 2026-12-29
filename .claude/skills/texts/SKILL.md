---
name: texts
description: How to write any text the app shows. Use before adding or changing a label, button, menu item, hover text, dialog, status message, error, tour or translation in this repo, and when the build says a text can't be translated or is missing in en.toml or cs.toml.
---

Read `docs/texts.md` and follow it. In short:

1. Make the text with `tr("…")`, or `fill(tr("… {}"), &[&value])`. Use `keep!("…")`
   only for what is the same in every language, and `data(…)` only for what the
   app doesn't say itself.
2. `ROFLOXBOX_WRITE_ENGLISH=1 cargo build -p rofloxbox-app`, then add the Czech to
   `crates/app/languages/cs.toml`.
3. `cargo build -p rofloxbox-app` has to pass. Don't get past it with `keep!`,
   by listing a text under `same` that Czech has words for, or by loosening
   `crates/app/build/texts.rs` or `crates/app/src/gui.rs`.
