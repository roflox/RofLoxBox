# RofLoxBox

A free DJ app for Windows, macOS and Linux: two or four decks, a full mixer
with effects, live stems, track sections you can play and queue, and a
library that is your rekordbox library. Two DJs can play back to back with a
controller each (very experimental). No subscriptions, accounts, telemetry
or ads.

<p align="center">
  <a href="https://github.com/roflox/RofLoxBox/releases/latest"><img src="docs/buttons/windows.svg" alt="Download for Windows" height="68"></a>
  <a href="https://github.com/roflox/RofLoxBox/releases/latest"><img src="docs/buttons/macos.svg" alt="Download for macOS" height="68"></a>
  <a href="https://github.com/roflox/RofLoxBox/releases/latest"><img src="docs/buttons/linux.svg" alt="Download for Linux" height="68"></a>
</p>
<p align="center">
  <a href="https://github.com/roflox/RofLoxBox/releases/latest"><img src="https://img.shields.io/github/v/release/roflox/RofLoxBox?label=latest%20version" alt="Latest version"></a><br>
  The buttons open the latest version's page, with the downloads on top.
  <a href="https://github.com/roflox/RofLoxBox/releases/latest">What's in it, and other files</a> ·
  <a href="https://github.com/roflox/RofLoxBox/releases">older versions</a>
</p>

- **Windows** may warn that the app is unknown, because it isn't signed:
  **More info → Run anyway**.
- **macOS**: drag the app into Applications, then right-click it → **Open**
  the first time.
- **Linux**: the download is for ARM64. On an Intel or AMD computer,
  [build it yourself](#building-and-running).

**Coming from rekordbox?** [Back up your library first](#disclaimer-back-up-your-rekordbox-library-first).

![Two decks playing, with colored hot cues, sections and the library](docs/screenshots/performance.png)

**Contents:** [Layouts and skins](#layouts-and-skins) ·
[Decks](#decks) · [Sections](#sections) · [Mixer and effects](#mixer-and-effects) ·
[Stems](#stems) · [Library](#library) · [Layout editing](#layout-editing) ·
[Controllers](#controllers-and-keyboard) · [B2B](#back-to-back-b2b-very-experimental) ·
[Recording and EDIT](#recording-and-edit-mode-work-in-progress) ·
[Building](#building-and-running) ·
[Feature requests](#feature-requests-and-bugs)

## Disclaimer: back up your rekordbox library first

RofLoxBox can read and **change rekordbox's own library** (`master.db`, its
playlist list and its analysis files). Before you use it with your rekordbox
library, and above all before you turn on **Settings → Library → Write
changes back to rekordbox**, make a backup of the library in rekordbox:
**File → Library → Backup Library**, and keep it somewhere safe.

- Use it at your own risk. It comes with no warranty: a bug could damage or
  lose your library, cues, beat grids or playlists.
- RofLoxBox saves into the library even while rekordbox runs; rekordbox may
  not show the changes until it restarts. Turn on **Wait for rekordbox to
  close** (under the same setting) to save only once it's closed.
- RofLoxBox keeps a copy of the library from before each save, in
  `rekordbox-backups` next to its settings
  (`~/Library/Application Support/RofLoxBox/` on macOS,
  `%APPDATA%\RofLoxBox\` on Windows). That is a safety net, not a
  replacement for your own backup.
- RofLoxBox is not made, endorsed or supported by AlphaTheta or Pioneer DJ;
  rekordbox is their trademark. Don't ask them for help with a library
  RofLoxBox changed.

## Features

**Tours** in the top bar walks you through the main features step by step:
the first start, sections and queuing, cues by sections, stems, EDIT and
controllers. **Tours → What's new** has what the last versions brought; it also
shows once after an update.

### Layouts and skins

Pick a ready-made layout, for two or four decks, and make it yours from there.
The first start shows each one with example tracks loaded; later they are
under **Layout presets** in the top bar, with a check mark by the one in use.
Changing between two and four decks keeps the layout and always the same
buttons; sections you moved for that many decks stay where you put them.

Coming from rekordbox? The layout **rekordbox-like** puts things where you are
used to them, and the skin of the same name has the colors to go with it.

![Choosing a layout and colors at the first start](docs/screenshots/setup.png)
*The first start: a layout, colors and corners*

| Serato style: Vertical | Serato style: Stack |
| --- | --- |
| ![Upright waveforms between two platters](docs/screenshots/serato-vertical.png) | ![Decks in rows with their waveforms beside them, and a big library](docs/screenshots/serato-stack.png) |

![Four decks with every control](docs/screenshots/four-decks.png)
*Everything, with four decks*

**EXPORT** is the layout for getting tracks ready: one deck across the window,
its waveform with hot cues, memory cues and loops under it, a cue list beside
it, and a big library. The switch in the top bar shows a second deck, and ✖
goes back to the layout from before. A deck that is playing stays in view until
it stops.

![One deck across the window with its waveform, hot cues, loops and cue list, over a big library](docs/screenshots/export.png)

**Layouts bring their shortcuts and skin:** in Layout presets, **Link…** beside
a layout picks the shortcuts and the skin that come with it; the next one
brings the ones from before back. EXPORT comes with the EXPORT shortcuts.

Seven **skins**, each with square, slightly rounded or round corners, dark or
light (**Settings → View**):

![Neon, Midnight, Ember, Forest, Carbon, and Original in light](docs/screenshots/skins.jpg)
*Neon, Midnight, Ember; Forest, Carbon, and Original in light*

**Your own skin:** in **Settings → View**, pick a skin to start from, click
**Make my own…** and choose its colors; the app changes as you pick. **Export**
saves it as a file for others, **Import a skin…** adds one you got.

### Decks

- Two or four decks with scrolling and overview waveforms (rekordbox's RGB
  look, or CDJ-style 3-band), beat grids, hot cues, memory cues and loops.
  **Settings → View → Waveforms → High** draws the deck waveforms four
  times finer than rekordbox's analysis.
- CUE / PLAY, SYNC with a master deck, quantize, slip, vinyl mode, beat
  loops and loop resizing, beat jump, GATE (hot cues play only while held)
  and **Beat grid edit** for fixing a grid by hand.
- Tempo fader with selectable ranges, **MT** (Master Tempo: the key stays
  when the tempo changes), key shift, key sync and TAP BPM.
- Pads: hot cues, Pad FX, Beat Loop, Beat Jump, Sampler, Key Shift, Keyboard and
  Stems modes, as on rekordbox-compatible controllers.
- Drag a running waveform to scrub: the deck stops under the mouse and plays
  on from there when you let go. Zoom from half a second to a minute.
- The track overview runs across the whole deck, at its top, and keeps its
  height and its section labels when the library is made higher: the rest
  gives way first (with a controller connected, CUE and Play before all
  others). **Layout** has switches for both.

### Sections

![Waveforms and overviews with their sections and hot cues](docs/screenshots/sections.png)

- Every track is split into **sections** (intro, build-up, drop, break,
  outro), shown on the waveforms and as labels under the overview. They
  are worked out in the background, once per track, from its beat grid.
  Drum & bass (by tempo, about 158–182 BPM) has its own rules: a build-up
  before the first drop, and a verse before that.
- **Click** a section to play from its start. **Shift-click** queues it:
  when the section playing ends, the deck jumps there, right on the beat.
  Queue several to play them in that order; a number shows how often a
  section is queued, and Shift+Option-click (Shift+Alt) takes one off.
- **CUE NEXT mode** (a deck button, Shift+4 / Shift+9 on the keyboard, or a
  mapped controller button): SHIFT + a hot cue queues that cue instead of
  deleting it.
- **Fix a section** by dragging its edge on the waveform: it snaps to the
  beat, Shift places it freely. Right-click to rename, split or join
  sections. **Fake drop** is only ever set this way; it is saved to
  rekordbox and USB as a drop. Hot cues and memory cues drag the same way.
- **Hot cue colors:** right-click a hot cue's flag on the waveform, or
  Cmd/Ctrl-click its pad. Cue templates have colors for hot and memory cues too.
  They are rekordbox's colors, so they stay the same there.
- Sections go into the analysis files when saving into rekordbox's library
  and exporting to USB, as phrases for rekordbox and CDJs. rekordbox shows
  phrases only for tracks in its own library, not for ones opened from a stick.
  Sections already in a track's analysis files, on a USB stick too, are used
  as they are; **Settings → Analysis → Sections** can have RofLoxBox work
  them out for every track instead; sections you set by
  hand always win.
- Sections follow the beat grid: fix a track's grid and they are worked out
  again on the new one. Sections set by hand move with the bar lines they
  are on (right-click a section → **All sections to the nearest bar** does it
  for ones left beside them), and the app asks whether to use the newly
  analyzed ones instead. It also asks when a track is loaded whose
  sections set by hand don't start on beats.
- **Cues by template**: a template says where hot cues go by a track's
  sections, like C at the start of the first drop, B 64 beats before it and
  A 128. Right-click tracks → **Cues by template** to set them (it can be
  undone), or to learn a template from tracks that have their cues. **Edit
  templates…** opens the window to make them: click a section to put a cue
  there, drag the cue to move it. Memory cues too, also one at every section
  or before every drop (**Add memory cue**, *every*, *Any section*). A
  Build/Drop leading into a drop can count as part of it.

  ![The cue template window, with six hot cues and a memory cue placed by sections, each with its color](docs/screenshots/cue-templates.png)

### Mixer and effects

- EQ (or isolator), trim with automatic track gain, faders and crossfader
  with selectable curves, master and headphone cue, a master limiter.
- **Color FX** on every channel: Filter, Space, Dub Echo, Crush, Noise and
  Pitch. Played live, the channel knob drives the type selected on the
  mixer; the filter glides, so fast moves and switches don't click.
- **Beat FX**: 14 beat-synced effects (Delay, Echo, Reverb, Roll, Flanger,
  Phaser, Trans, Filter, …) on a channel, the master or the sampler, with
  TAP and Release FX. The depth knob is wet/dry: 0% leaves the sound alone,
  50% is half each, 100% is only the effect.
- An 8-slot sampler playing the first eight audio files in the `samples`
  folder next to the settings.

### Stems

- **Live stems**: loaded tracks are separated in the background, the part
  around the playhead first (instantly when done before). VOCAL, INST, BASS
  and DRUMS switch parts off; ISO turns the EQ knobs into vocal, instrument
  and drum levels. With every part on, the deck plays the original exactly.
  Load the same track on a second deck and it shares the separation already
  running.
- **Make** (right-click a track): an acapella, an instrumental, the track
  without drums or one stem alone, as a new 24-bit WAV that keeps the
  original's cues, loops, beat grid and key.
- Any separation model works: Settings → Stems takes a folder with a
  `model.toml` naming its stems and the command that separates a track;
  Demucs and audio-separator come as presets.

### Library

- **Your rekordbox library is the library**: RofLoxBox shows rekordbox's
  `master.db` as it is, with its tracks, playlists, beat grids, cues and
  ratings, and follows the changes made in rekordbox; a track deleted
  there is gone here too. With no rekordbox library on the computer,
  RofLoxBox makes a new one where rekordbox keeps it. An XML export can be
  imported as well.
- Add folders or files (or drop them on the window, or straight into a
  playlist), make playlists and folders, drag tracks onto playlists, edit
  tags, ratings and colours.
- Select several tracks with Shift + up or down (Page Up/Down, Home and End
  too), Shift-click, or Cmd/Ctrl-click for single ones.
- Tracks played for 30 seconds with the channel fader up are green in the
  lists until the app closes, and go into the day's playlist under HISTORY.
- **Saving into rekordbox** (off until you turn it on; read the disclaimer
  above first): changes made in RofLoxBox, deletions and sections
  included, go into rekordbox's library and analysis files. If rekordbox
  changed the library meanwhile, it is read again first and both sides'
  changes are kept. What rekordbox has no place for (track gain, history,
  where stem tracks came from) stays in RofLoxBox's own
  `rofloxbox-data.json` next to its settings.
- **USB / SD exports**: play straight from a rekordbox export, or export
  playlists to a stick for CDJs and XDJs. `export.pdb`, `exportExt.pdb`, the
  analysis files and the settings files are written byte-identical to
  rekordbox's.
- **Edits on a stick**: sections, cues and the beat grid changed on a track
  loaded straight from a stick are saved into its analysis files there, a
  second after the last change. The files from before stay beside them as
  `.rofloxbox-backup`. The stick's OneLibrary isn't changed.
- The track lists show each track's cover and a **Preview** column: the
  whole waveform with its hot cues and memory cues. Columns can be chosen,
  moved and sorted.
- BPM, beat grid, key and sections are worked out when tracks are added,
  and on load for tracks that have none.
- Tracks whose files are gone (moved, deleted, or on a drive that isn't
  connected) get a ⚠ in the lists, and **Missing files** under *All tracks*
  shows them together. **Find or remove missing files…** there (or **Find
  the missing file…** in a track's menu) searches a folder or drive for
  them by name and size, or takes a file chosen by hand and finds the
  others that moved with it. Relocated tracks keep their cues, grid and
  playlists; the ones not wanted can be removed from the collection.

### Layout editing

The screen is yours to arrange, all from the **Layout** menu:

- **Waveforms** horizontal at the top, vertical between the decks, or beside each deck (decks in rows); show
  or hide the waveforms, the mixer, the library and the FX strip, and pick
  which parts of the mixer and FX strip appear.
- **Deck elements**: tick which controls each deck shows (separately for
  the 2-deck and 4-deck layouts, except for the on/off buttons like SLIP).
- **Edit deck layout (drag sections)**:
  - Drag a section to an edge of another one, or of the whole deck: what
    lights up is where it lands. The right deck mirrors the left.
  - Drag the lines between sections to resize them; double-click for the usual
    size.
  - The strip on top has the hidden sections, to drag in, and a place to drag
    one to hide it. Sections a small deck has no room for are orange there.
  - **Empty space** in the strip goes between sections like one: what is
    between two of them stays there with room around it, in any window.
  - Drag the decks, the waveforms or the mixer by their bar onto an edge of
    another block to rearrange the whole screen (or pick one under **Screen
    arrangement**).

  ![Editing the layout: outlined sections, lines to drag and the strip on top](docs/screenshots/layout.png)
- At the bottom of **Deck elements**: the space between sections, CUE over
  Play, buttons that fill the deck, mirroring the right deck, and the tempo as
  a white platter instead of the ring.
- **Layout presets**, the other half of that button: save the current layout
  under a name and switch between them in one click. **Export presets…** writes
  them to a file, with the shortcuts and skins they are linked to, and
  **Import presets…** reads them back, to keep them safe or take them to
  another computer.
- **Settings → View**: dark, light, or following the system; a **skin**
  (Original, Midnight, Neon, Ember, Forest, Carbon, rekordbox-like or your
  own), with square, slightly
  rounded or round **corners** in any of them; and the text size in percent.
- The first start asks for the **language**, then for the layout, showing each
  one with example tracks loaded, and the skin; then it explains **stems** and offers to
  download them; last comes your music: a rekordbox library on the computer is
  used right away (saving back into it is off until you tick it: make a backup
  first), and a Serato library or a rekordbox export file can be imported. **Run setup again…** in **Settings → General**
  or the Layout menu brings it back, and can be cancelled. Later the language is under **Settings → General**. English or Czech so far. **Open
  languages folder** puts a copy of each in `built-in` there. To change one,
  copy its file up into the languages folder, edit it and click **Reload**
  (the guided tours' texts are in it too; nothing needs building);
  only the lines you change need to stay in it. To add one, do the same with
  `en.toml`, named by the language's code (`de.toml`); the top of the file
  explains numbers and word forms. Files in `crates/app/languages` are built
  into the app.
  A text that can't be translated doesn't compile, and one missing in
  `en.toml` or `cs.toml` stops the build: [docs/texts.md](docs/texts.md) tells
  how to write one.

### Controllers and keyboard

- Pioneer DJ / AlphaTheta controllers (built around the DDJ-GRV6) work out
  of the box and report their fader and knob positions when they connect,
  so the software starts where the hardware is.
- The Numark Party Mix has a built-in mapping. Its SCRATCH button switches
  the wheel between bending the tempo and scratching.
- So has the Hercules DJControl Inpulse 500 (not tried on a real one yet).
  The AUTOLOOP knob sets a four-beat loop and changes its length, SLICER
  has the stems, and FX 1–4 are the Beat FX: on, next, beats − and +.
- Any MIDI controller can be mapped: open **Controller**, pick its port,
  press **Learn** next to a function and move the control. Mappings are
  saved in `mappings/` next to the settings.
- The computer keyboard mixes too, with the keys of rekordbox's
  Performance 1 preset (`Z`/`N` play, `A`/`H` cue, `Q`/`Y` sync, `1`–`4` /
  `6`–`9` hot cues, …). Settings → Keyboard shows them on a picture of
  the keyboard and moves them; search there by function, or type a key to
  see what it does.
- **Shortcut presets:** PERFORMANCE (above), EXPORT for getting tracks ready
  with one hand (`Space` plays, `C` cue, `M` sets a memory cue, `1`–`8` hot
  cues, `I`/`O` loop in and out, arrows jump; with Alt/Option on the right
  deck), and your own: **New preset** starts one from either, from a copy of
  yours, or without any keys. Changing a key of the app's presets starts one
  too. They can be exported and imported as files.

  <img src="docs/screenshots/shortcuts.png" alt="The Keyboard settings: shortcut presets, and a picture of the keyboard with what each key does" width="570">

- **Cue list:** memory cues or hot cues one under the other, to go to, recolor
  and delete. In the EXPORT layout, and for any other layout under **Layout →
  Deck elements**.

### Back to back (B2B): very experimental

> **B2B is very experimental.** It is new and has hardly been used with two
> real controllers: lights, faders or the sound may misbehave. Try it at
> home with your own two controllers first, not at a gig.

Two DJs, two controllers, one computer: each DJ has two of the four decks.
Plug in the second controller, open **Controller** and pick **B2B**. The
pictures show which fader on which controller moves which one on screen.

<p align="center"><img src="docs/screenshots/b2b.png" alt="The Controller window: pictures of one controller or two, how the decks are split, and each DJ's half of the library" width="500"></p>

- The layout preset **B2B** is for this: like Simple, without what the
  controllers have (CUE, Play, pads, the beat grid button, the mixer's master section).
- **Channel order** of the mixer, 3 1 2 4 or 1 2 3 4: the first choice there,
  and also right above the mixer.
- **Split the decks** top / bottom (1+2 and 3+4, a crossfader for each DJ)
  or left / right (1+3 and 2+4, crossfader off).
- **The library is in two halves**, each with its own playlist, search and
  selected track. A controller's browse knob and LOAD buttons work the half
  chosen for it.
- **Each controller keeps its own mapping.** Of one with four channels, only
  the first two are used.
- **Shared for now:** the effects, the headphone output, and the master and
  headphone knobs, which are the first DJ's.

### Recording and EDIT mode (work in progress)

> **EDIT mode is a work in progress.** It is new and not yet tested much in
> real use: expect rough edges and changes, and keep your original
> recordings (edits are saved as new files and never change them).

**REC** records the master to a folder of its own in `Music/RofLoxBox
Recordings`; when you stop it, a window asks for its name (Esc keeps the
date and time): the 24-bit WAV, a `.session` file with everything that was
played (the tracks, every knob, fader, button and jog movement, sync, beat
grids) and the stems the decks used. Settings → Audio → **Replay a
session…** plays a session through the mixer again, and it comes out
identical to the recording, sample for sample.

![EDIT mode: a recorded mix of two decks with its automation lanes](docs/screenshots/edit.png)

**EDIT** in the top bar turns the app into a little DAW for a recorded set.
Open a session:

- **Decks**: each deck shows what it played, its waveform bright where it
  reached the mix, with the beat grid. Every time a deck played (PLAY, or CUE
  held) is a box of its own: click one to select it (Delete cuts it out,
  dragging moves it), or right-click it to cut out just that play, e.g. a
  CUE preview that was heard. Drag a clip (by its title or its body) to
  move it, as in a DAW; ⌥-drag slides its audio inside instead, to fix a
  beatmatch (half a beat or more snaps to whole beats; a blue triangle
  marks each slide, right-click it to take it back). Drag its edges to
  shrink it or make it longer (the track plays on, over whatever the deck
  did there, up to the next thing heard), double-click to split it into
  two clips, and delete a stretch from its middle to leave two clips. A
  clip deleted whole is gone from the session (undo brings it back). A hot
  cue pressed while playing starts a new clip. Hot and memory cues are
  marked on the clips; nudges show as amber (faster) or blue (slower) bars
  along a clip's foot: right-click one, or **Remove nudges** for a
  selection, to take them out and keep the track in step.
  **Cmd/Ctrl-click** picks more: plays, pieces, or whole clips by their
  title strip, on any deck (again to let go of one). Dragging any of them
  moves them all together; Delete and Cmd/Ctrl+E act on all.
- **Lanes**: a lane of automation for each knob and fader: volume, trim, EQ,
  tempo, crossfader, master, and an **intensity** lane for every Color FX
  type on every deck (Filter, Space, Dub Echo, Crush, Noise, Pitch). The
  types are separate, so you can add a Space on deck 2 for eight bars
  afterwards, alongside the filter you played, even if you never touched
  Space live. Press **+** under a deck (or the mixer, or Effects) to show
  more lanes. Double-click to add a point (or, on a point, to type its value: the
  BPM for tempo, dB for EQ and trim, percent otherwise), drag to move it,
  right-click to delete it; points step, run in lines or ease in curves; select a stretch
  to flatten or ramp it, or right-click it to **reset it to the original**
  recording.
- **Effects**: a Color FX row shows where each deck's Color FX were on.
  The Beat FX play as blocks: right-click or double-click an empty spot in
  their row to open **Add Beat FX** (type, beat, what it is on, length,
  depth), drag a block or its edges to move or stretch it, and right-click
  it to change its type, beat (1/16 … 32), target, Release FX or depth, or
  remove it (or click it and press **Delete**). A block's name shows its
  settings, e.g. `ECHO 1/4 · MST`; each change of type, beat, target or
  Release FX is a block of its own. To change only part of an effect,
  select that part with **Select** and right-click it: another beat or type
  there makes it a new block. The line inside a
  block is its depth (wet/dry), with a handle at each edge: drag them up
  or down (start at 90% and end at 30%, say). Double-click to add points
  between (Step, Line or Smooth, as chosen in the toolbar), drag those up,
  down and along, right-click one to delete it. The depth goes along when
  the block is moved or stretched.
- **Tools**: **Normal** (key `1`) moves and edits; **Select** (key `2`)
  drags a stretch over a deck's clips, the Beat FX or a lane, and
  **Delete** cuts it out of the clips, takes the effects off through it, or
  takes a lane's points out and joins its sides in a straight line. Deleting
  a single point (right-click) also leaves a straight line, not a step. **Cmd + E** (Ctrl + E on Windows and Linux) splits the clips at both edges of the
  selection instead, so the selected part becomes a piece of its own.
  With **Normal**, drag the selected part to move just it: it is cut out
  and laid over whatever plays at its new place on that deck, leaving
  silence where it was. Dragging or clicking anything else lets go of the
  selection. The keys can be changed in Settings → Keyboard →
  EDIT mode.
- **Play** (Space) listens to the edited set from the cursor (click the
  ruler to place it); edits are heard as you make them. **Bass clashes**
  marks where two decks' low end plays together.
  With **Select**, drag along the ruler to mark a range; **Render range**
  then plays only that part into the WAV (click the ruler to let go of it).
  Its sides can be dragged on the ruler with either tool. Undo, Redo and History keep
  the last 100 changes; **Save edit…** writes a new session and **Render**
  plays it into a new WAV.

## Building and running

See [PLAN.md](PLAN.md) for scope, ground rules and roadmap.

```sh
cargo run --release -p rofloxbox-app   # the app
cargo test
```

The `rofloxbox` command-line tool reads and rewrites Pioneer formats:

```sh
cargo run -- pdb info      /Volumes/USB/PIONEER/rekordbox/export.pdb
cargo run -- pdb tracks    /Volumes/USB/PIONEER/rekordbox/export.pdb
cargo run -- pdb playlists /Volumes/USB/PIONEER/rekordbox/export.pdb
cargo run -- pdb tags      /Volumes/USB/PIONEER/rekordbox/exportExt.pdb
cargo run -- anlz          /Volumes/USB/PIONEER/USBANLZ/P016/0000875E/ANLZ0000.EXT
cargo run -- settings      /Volumes/USB/PIONEER/MYSETTING.DAT
cargo run -- usb rewrite   /Volumes/USB /Volumes/OTHER_USB   # rewrite an export with RofLoxBox's writers
```

Settings, mappings, caches and backups live in
`~/Library/Application Support/RofLoxBox/` on macOS and `%APPDATA%\RofLoxBox\`
on Windows.

### Installers

Each script leaves its results in `target/dist/`:

- `scripts/build-macos.sh [--universal]` (on a Mac): `RofLoxBox.app`, a
  `.dmg` to drag it into Applications, and a `.zip`. `--universal` also
  runs on Intel Macs (`rustup target add x86_64-apple-darwin`).
- `scripts/build-windows.sh` (on macOS or Linux): a self-contained 64-bit
  Windows 10/11 `RofLoxBox.exe` in a `.zip` and, with NSIS
  (`brew install makensis`), a `-setup.exe` installer. Needs
  `cargo install cargo-xwin`, `rustup target add x86_64-pc-windows-msvc` and
  `brew install innoextract` (it unpacks a ready-built OpenSSL for Windows,
  downloaded once and checked against its published hash).
- `scripts/build-linux.sh` (on Linux, with `libasound2-dev`): a `.tar.gz`
  and, with `appimagetool`, an AppImage.

Every commit that changes the app is a new version, `0.<n>.0`
(`scripts/version.sh`; shown in the window title). Commits that only change
documentation or repository settings (the paths in
`scripts/not-the-app.txt`: Markdown files, `docs/`, `LICENSE`,
`.gitignore`, `.github/`, `rustfmt.toml`, `clippy.toml`) keep the version,
so they can be pushed without a new release. A build with uncommitted
changes to the app is marked as the version they will become:
`0.<n + 1>.0-dev`. `.github/workflows/release.yml` builds all three on
GitHub's machines when started by hand (Actions → Release → Run workflow)
and publishes them as the release `v0.<n>.0`, with their SHA-256 sums.
`scripts/publish-release.sh` uploads the builds of the pushed commit
(`v0.<n>.0`) from `target/dist/` yourself. Both start the release's
notes with a download button for each system (`scripts/release-notes.sh`);
the buttons on top of this page open the latest release. With `--dev` it publishes the
`-dev` builds (uncommitted changes included) as a pre-release, and
`--draft` keeps either hidden until you publish it. Needs the GitHub CLI
(`brew install gh && gh auth login`) and the commit pushed.

Signing needs your own certificates; without them the builds are unsigned
(macOS ad hoc: open it once with right-click → Open; Windows SmartScreen
warns once). The scripts read `MACOS_SIGN_IDENTITY` and
`MACOS_NOTARY_PROFILE` (Apple Developer ID and notarization) and
`WINDOWS_SIGN_PFX` / `WINDOWS_SIGN_PASSWORD`; the workflow reads the
repository secrets listed at its top. Linux packages are not signed.

The icon is `packaging/icon.svg`; `packaging/make-icons.sh` renders the
`.icns`, `.ico` and `.png` files in `packaging/icons/` from it.

## Crates

- `crates/formats` (`rofloxbox-formats`): Pioneer on-disk formats
- `crates/cli` (`rofloxbox`): command-line tool
- `crates/library` (`rofloxbox-library`): RofLoxBox's own collection
  (`collection.json`), folder scanning and tag reading (`lofty`)
- `crates/audio` (`rofloxbox-audio`): decoding and the real-time mixer
- `crates/control` (`rofloxbox-control`): MIDI input, mappings, learn mode
- `crates/app` (`rofloxbox-app`): the desktop application

## Feature requests and bugs

Pull requests are not accepted. If you want a feature, or something doesn't
work, please [open an issue](https://github.com/RofLox/RofLoxBox/issues) and
describe it there.

## Support me

[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-ffdd00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/roflox)
