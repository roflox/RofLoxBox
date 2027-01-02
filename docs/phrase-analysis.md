# Phrase and section analysis

Goal: song-structure analysis on the level of djay Pro 6's TrackSense (beat → bar
→ phrase → section, labelled by musical function), built from our own code, while
exports stay fully compatible with rekordbox and CDJs.

## Model

- **Levels:** beat → bar → phrase (usually 4/8/16 bars) → section (1+ phrases) → song.
- **Labels** (same for every genre): Intro, Verse, Pre-Chorus, Chorus, Post-Chorus,
  Bridge, Instrumental, Break, Breakdown, Buildup, Drop, Groove, Outro.
- **Per section:** start/end bar, label, cluster id ("same as section N"),
  confidence, key, fill (beat where a fill-in starts).
- **Per track:** mood (High / Mid / Low), source (analysed / imported / edited).
  Re-analysis never replaces an edited structure.
- Stored in the collection. The rekordbox phrase section (`PSSI`) is produced from
  it on export, never the other way round. The exception is imported tracks, whose
  original `PSSI` bytes are kept until the sections are edited or re-analysed.

## Compatibility rules

1. Imported `PSSI` round-trips byte-for-byte: masking, unknown field, lighting bank.
2. Labels map down to `PSSI` kinds per mood.
   - High: Buildup → Up, Drop/Chorus → Chorus, Breakdown/Break → Down.
   - Mid/Low: verses numbered by cluster.
   - Variant flags (`k1`–`k3`, `b`, extra beats) follow the rules learned from
     the reference files.
3. Phrases are stored as beat numbers. When the grid is edited they are moved to
   the new grid by time.
4. Own-analysis tracks get `PSSI` too (masked, first phrase at beat 1, end beat set),
   on USB export and when saving into rekordbox's library.
5. Check whether `master.db` records that phrases were analysed, and set it if so.
6. Hardware checks (user): CDJ-3000 shows our phrases and its phrase lighting;
   rekordbox keeps them and doesn't re-analyse.

## Detection (DSP first; no copied models, no new ML crates)

1. **Bar features**, beat-synchronous on our grid:
   - band energies (bass/mid/high)
   - loudness and onset density
   - kick regularity
   - chroma and spectral shape
   - stem energies (vocals/drums/bass) when cached Demucs stems exist
2. **Phrases:** bar self-similarity matrix and checkerboard novelty at 4/8/16-bar
   scales. A dynamic-programming search picks boundaries with a prior for 8/16/32-bar
   lengths (4 and odd lengths allowed, with a penalty). Phrase alignment can also
   correct a downbeat.
3. **Sections:** cluster phrases by similarity, then merge neighbours that fall in
   the same cluster.
4. **Labels (rules):**
   - Chorus/Drop: most repeated loud cluster
   - Buildup: rising onset density and highs, falling bass, before a Drop
   - Breakdown: kick and bass gone
   - Verse: quieter repeated cluster with vocals
   - Bridge: a one-off section late in the track
   - Intro/Outro: thin first and last sections
   - Fill: onset burst in a phrase's last 1–2 bars
5. **Mood:** kick regularity and vocal presence. **Key per section:** chroma over
   each section.
6. **Later: our own small model** on the bar features, trained offline on the
   reference tracks plus edits made in the section editor. Inference is our own
   Rust code (no crate). It is adopted only if it beats the rules.

## Outside models (benchmark only, never bundled)

- **Offline in `.scratch/`:** All-In-One (Kim & Nam 2023; code MIT, weights'
  licence unstated) and Beat This! (CPJKU 2024; MIT code and weights). They are
  scored with `compare_phrases` next to our detector, and their output can be
  extra training data for our own model (vocal / Mid-mood tracks especially).
- **Optional external tool**, like stems: a user-installed command configured
  the way `models/*/model.toml` is, its JSON mapped onto our labels by our own
  code. Only if the scores show a clear gain. The built-in detector stays the
  default.
- Not madmom's models (CC BY-NC-SA). SongFormer: Linux/GPU only.

## Scoring (`examples/compare_phrases`)

Against the 304 tracks in rekordbox's share folder that have `PSSI`
(273 High, 27 Mid, 4 Low).
- Boundaries: hit rate at the exact beat and within ±1 bar.
- Labels: agreement over time, after mapping.
- Mood accuracy.
- Run on rekordbox's grid and on ours, so grid errors and phrase errors are
  separated.
- Results recorded in `analysis.md`.

## App

- Coloured, labelled sections on deck waveforms and the overview; a section meter
  ("Drop · bar 5/16").
- Jump to a section (quantised); previous/next section buttons and MIDI.
- Phrase Sync (line up bar-in-section with the other deck), ±1 bar nudge.
- Pre-trigger (play the chosen section when the current one or the loop ends),
  Pre-Align, and section chains.
- Section loop; optional memory cues from sections.
- Section editor: drag boundaries (snap to bars), relabel, split, merge.

## Status

- 2026-12-07, step 1 done.
  - `PSSI` round-trips byte-for-byte on all 304 references
    (`cargo run -p rofloxbox-formats --example pssi_roundtrip -- list.txt`).
    Before: 6 of 304.
  - Two fixes. Newer files leave body bytes 2–7 and 12–13 unmasked; older
    files mask the whole body. Before the fix, the lighting bank of newer files
    was read as garbage. Some phrases keep a fill beat with the fill flag off.
  - USB export moves phrases onto an edited grid by time (`regrid_phrases`).
    Before, it kept the old beat numbers.

- 2026-12-08, step 2 done.
  - `structure::beat_features` / `bar_features`: one row per beat or bar
    (loudness, 5 band energies, onsets, kick, chroma, 12 timbre coefficients).
  - `examples/compare_phrases` scores against 177 reference tracks: the
    collection's tracks with `PSSI` whose audio is at hand. Most of the rest
    was deleted; pass a folder to find moved files by name. Run time is 23 s.
  - Reference: 161 High, 13 Mid, 3 Low. Phrase lengths are 8 bars 40%, 16 bars
    17%, 4 bars 17%. Starts are on a downbeat 80.5% of the time; of those, 74%
    are on 4-bar lines, 60% on 8-bar lines and 36% on 16-bar lines from the
    first downbeat.
  - Baselines (boundary every N bars from the first downbeat), F at the exact
    beat / within 1 bar: 8 bars 44.4 / 64.6, 16 bars 37.0 / 51.5. The
    detector has to beat 8 bars.
  - Features (AUC, phrase starts against other bars, on 4-bar lines):
    - all features: 0.72 with 2-bar windows, 0.68 with 4 and 0.62 with 8.
      Short windows work best because phrases are often 4 bars long.
    - strongest groups: sub/kick 0.76, loudness 0.74, timbre 0.73.
    - weakest groups: chroma, mids.

- 2026-12-08, step 3 (phrases) done; sections move into step 4, where
  labels need them.
  - `structure::PhraseInput` + `phrase_beats` work on the grid's bars.
  - Each bar gets a change score: 1-, 2- and 4-bar windows per feature group,
    plus repetition measures from a bar self-similarity matrix (checkerboard
    4/8, context 2/4).
  - A dynamic-programming search then places phrases. It uses phrase-length
    priors for the first, middle and last phrase (measured on 304 tracks) and
    bonuses for 4- and 16-bar lines. `PhraseSettings` is tuned with `--tune`
    on the even tracks; odd tracks score the same.
  - Held out (odd tracks), F exact / within 1 bar: 52.7 / 69.4. The 8-bar
    baseline gets 44.4 / 64.6. On tracks whose phrases follow the grid's
    downbeat: 64.3 / 69.8.
  - In every reference track the phrases sit either all on the grid's
    downbeat (229) or all on one other beat (75, mostly beat 4). Neither our
    change measures nor overriding the grid at any threshold predicts which:
    the grid alone is right for 79.7%, change peaks for 72.9%. Bars follow the
    grid. Open question: is the phrase analysis or the grid right in those
    tracks? Listen to a few.
  - Misses are mostly phrase lines inside a continuing section, which nothing
    in the sound marks: Chorus → Chorus found 68%, Up → Up 55%. Real changes
    are found well: Up → Chorus 83%, Chorus → Down 82%. Hand-tuning has
    plateaued here. Next gains: section labels (step 4), and the trained model
    (step 8) on the same features.

- 2026-12-08, step 4 (labels) done for High mood; mood left at High.
  - `structure::label_phrases` labels phrases Intro / Up / Chorus / Down /
    Outro by rules:
    - the first phrase is Intro, and the second too if quiet
    - the last phrase is Outro (every High reference track ends in exactly
      one)
    - in between, by energy: mostly loudness, then onsets, highs and sub
    - "right before a chorus" pushes toward Up, "right after a chorus"
      toward Down
    - `LabelSettings` is tuned on the even tracks.
  - Held out (odd tracks), share of beats labelled like the reference:
    - on the reference's own phrases: 80.5% (baseline Intro, Chorus…, Outro
      gets 57.8%)
    - on our phrases: 74.2% (baseline 54.1%)
  - Per label (rows: reference): Intro 93%, Chorus 94%, Up 67% (23% called
    Chorus), Down 46% (36% called Up). Down vs Up is the weak spot.
  - Mood: no track-level measurement (kick share, onsets, loudness spread,
    sub share) separates the 16 Mid/Low tracks from High, so mood stays High.
    Mid/Low labels (Verse, Bridge) need vocals (stems) and more examples.
    Moving on rather than guessing.
  - Sections: consecutive phrases with the same label form a section; no
    clustering yet.

- 2026-12-08, duplicates removed. 62 of the 177 scored tracks were the same
  track twice (another file), so they could sit in both halves of the tuning
  split. 115 unique tracks now. Honest held-out figures (tuned on the new even
  half, scored on the odd half):
  - phrase starts F exact / within 1 bar: 48.8 / 68.0 (8-bar baseline
    43.4 / 64.2)
  - labels 79.6% on the reference's phrases, 72.9% on ours
  - defaults kept; they score the same.
- All scores measure agreement with rekordbox, which isn't ground truth:
  - 75 tracks have phrases off its own grid's downbeat
  - in 16 tracks most phrases are odd lengths (7, 10, 13 bars)
  - `compare_phrases --list=N` prints the tracks we disagree with most, as
    side-by-side timelines to listen to. Next: a small hand-marked ground
    truth, to score both sides.

- 2026-12-09, steps 5 and 6 (first version).
  - Decks show sections: a coloured strip along the scrolling waveform's edge,
    names where the kind changes, a faint line at each phrase start, a meter
    at the playhead ("Drop 5/8"), and a strip along the top of the overview.
  - Where sections come from: the analysis file's phrases (on the grid stored
    with them), otherwise our detector on the track's grid. Sections set by
    hand win over both.
  - Labels: Intro, Build-up, Drop, Break, Outro. Files of vocal tracks add
    Verse n, Chorus and Bridge.
  - Editing, on the strip:
    - right-click a section: set its kind, split it at the bar, join it with
      the one before, or go back to the analysis
    - drag where a section starts; it snaps to downbeats
    - edits are saved in the collection (`Track::sections`, start + name).
  - The search fixes found by looking at real tracks:
    - beats before the first full bar with sound (a pickup or a silent bar)
      belong to the first phrase, and phrase lines count from that bar
    - before, a silent first bar became a 1-bar intro.
  - `compare_phrases` scores tracks with sections set by hand: ours and the
    file's, by the share of time with the same kind and where the kind
    changes (within a bar). This is the ground truth for tuning from now on.

- 2026-12-09, after comparing with djay Pro 6 on real tracks. The user's verdict:
  djay's sections are "flawless", rekordbox's phrases poor. What counts is where
  sections start and end, not their names.
  - Decks now show sections: runs of phrases of one kind merged into one block
    with a label. The phrase lines inside are notches, and the meter counts
    the bars to the next section ("Drop −12"). Edits and drag handles work on
    sections. Section edges, hot cues and memory cues all drag the same way
    (`app/waveform_handles.rs`): a beat at a time, freely with Shift; a click
    jumps to them. Right-clicking anywhere on the waveform opens the menu for
    the section under the pointer.
  - Phrases from files that aren't on a downbeat move to the deck grid's next
    downbeat. On 72 drops in tracks with off-grid phrases, the drop lands on
    that downbeat 42% of the time and on the file's line 11%. Example: YASUKI,
    ICONS – Feel The Bass, where every file phrase is on beat 4.
  - Ground truth from here on: the user's hand-set sections. rekordbox's
    phrases are only a rough reference.

- 2027-01-02, rules per style, the first for drum & bass
  (`structure::Style`, by tempo: 158–182 BPM). Measured on 42 tracks with
  sections corrected by hand and the 87 djay references
  (`compare_sections refs.tsv --save=FILE`, later `--against=FILE`;
  `PLAIN=1` leaves the rules out).
  - Before the first drop: the end of a long intro is a build-up, and the
    first of two build-ups is a verse. Same kind 79.4 → 82.4% of time
    (references 78.1 → 79.2%), build-ups found 32 → 44 of 82; drops the same.
    17 tracks better, 5 worse (references 27 and 8).
  - Tried and dropped: tuning all settings on these tracks (fewer drops found
    on the held-out half), and a bonus for 8- and 16-bar lines, meant for
    tracks found 1–2 bars off (more tracks worse than better at every
    strength).
  - House needs its own corrected tracks before it gets rules.

## Order of work

1. `PSSI` round-trip test on all references; move phrases when the grid is edited. ✅
2. Bar features and `compare_phrases`. ✅
3. Phrases and sections; boundary scores. ✅ (phrases; sections go with labels)
4. Labels and mood; label scores. ✅ (High-mood labels; mood and Mid/Low later)
5. Waveform sections, meter, jumping. ✅ (no jumping yet)
6. Section editor (also collects training data). ✅ (first version)
7. Phrase Sync, pre-trigger, section loops.
8. Trained model, if it beats the rules.
9. Tempo-change grids; key per section.
