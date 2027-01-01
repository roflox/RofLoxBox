---
name: whats-new
description: Keeps the app's "What's new" up to date, the short list people see once after an update. Use before committing a change people will notice (a feature, something renamed, moved or removed, a fix of something that bothered people), before publishing a release, when scripts/publish-release.sh says nothing is written, or when asked about what's new, a changelog or release notes.
---

The list is `crates/app/whats-new/en.toml`, and the same in Czech in `cs.toml`
beside it. The app shows it once after an update (and under Tours → What's
new). The release's notes start with the English one; they aren't translated.

1. **Is it worth a line?** Only if a DJ would notice. Not: refactoring, tests,
   build, docs, small fixes, anything never released.
2. **Which entry?** One `[[version]]` per release. `gh release list -L 1` tells
   the last one.
   - The top entry is newer than it: add to that one, and set its `number` to
     the version this commit becomes.
   - Otherwise: a new entry on top.
   - The number is the `<n>` of `scripts/version.sh` (`0.<n>.0-dev` before the
     commit).
3. **Write it short.** At most 5 items of 90 characters, one per line of the
   file. Full already? Join two, or drop the least interesting one: never
   raise the limit.
   - What people can do now, not how it was built: "Cue templates can color
     memory cues".
   - Something new ends with where it is: "…: Settings > Keyboard" (with `>`: the
     app's font has no arrow).
   - Names as they are on the buttons. No version, date, "we" or "improved".
   - Most interesting first.
4. **Czech:** the same entry, with the same number, in `cs.toml` (up to 120
   characters an item; names as the Czech app has them, see
   `crates/app/languages/cs.toml`). Without one, that release shows in English.
5. **Delete the oldest entry** when there are more than 6, in both files.
   `cargo build -p rofloxbox-app` checks all of this.
6. To see it: run the app with `ROFLOXBOX_SHOW_WHATS_NEW=1`.

Publishing stops when nothing is written since the last release. If there
really is nothing to tell: `scripts/publish-release.sh --nothing-new`.
