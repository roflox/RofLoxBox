# Working on RofLoxBox

- **Any text people see is a `Text`**: `tr("…")`, `fill(tr("… {}"), …)`,
  `keep!("CUE")`, `data(&title)`; never a plain string, and egui only through
  `crate::gui`. Read [docs/texts.md](docs/texts.md) before adding or changing a
  label, button, hover text, message or error. A new text also goes into
  `cs.toml`; the build stops without it.
- **Something people will notice goes into What's new**, in the same commit:
  a short line in `crates/app/whats-new/` (`en.toml` and `cs.toml`), at most 5
  for a release. How:
  [.claude/skills/whats-new/SKILL.md](.claude/skills/whats-new/SKILL.md).
- What the app does and how to build it: [README.md](README.md).
