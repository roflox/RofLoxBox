# Working on RofLoxBox

- **Any text people see is a `Text`**: `tr("…")`, `fill(tr("… {}"), …)`,
  `keep!("CUE")`, `data(&title)`; never a plain string, and egui only through
  `crate::gui`. Read [docs/texts.md](docs/texts.md) before adding or changing a
  label, button, hover text, message or error. A new text also goes into
  `cs.toml`; the build stops without it.
- What the app does and how to build it: [README.md](README.md).
