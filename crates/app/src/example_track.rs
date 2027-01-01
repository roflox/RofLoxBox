//! The track the setup page shows on the decks: made here, so that a view
//! can be judged with something loaded before there is any music.

use crate::deck::{HOT_CUES, HotCue, LoadedTrack, straight_beats};
use crate::sections::{Section, SectionKind};
use crate::waveform::WaveformData;
use rofloxbox_audio::{Depth, TrackAudio};
use std::f32::consts::TAU;

/// Enough for a waveform with all three bands.
const RATE: u32 = 22_050;
/// Its sections and their lengths in bars.
const PARTS: [(SectionKind, usize); 7] = [
    (SectionKind::Intro, 16),
    (SectionKind::BuildUp, 8),
    (SectionKind::Drop, 32),
    (SectionKind::Break, 16),
    (SectionKind::BuildUp, 8),
    (SectionKind::Drop, 32),
    (SectionKind::Outro, 16),
];
/// The parts with a hot cue, and its color.
const CUES: [(usize, [u8; 3]); 4] =
    [(0, [48, 90, 255]), (2, [230, 40, 40]), (3, [16, 177, 118]), (5, [224, 100, 27])];

/// Example track `n` with its audio.
pub fn make(n: usize) -> (LoadedTrack, TrackAudio) {
    let (bpm, key, root) = if n % 2 == 0 { (128.0, "8A", 55.0) } else { (126.0, "9A", 41.2) };
    let bar = 4.0 * 60.0 / bpm;
    let mut start = 0.0;
    let sections: Vec<Section> = PARTS
        .iter()
        .map(|&(kind, bars)| {
            let section = Section { start, end: start + bars as f64 * bar, kind };
            start = section.end;
            section
        })
        .collect();
    let audio = TrackAudio::with_depth(RATE, sound(&sections, bpm, root), Depth::Int16);
    let duration = audio.duration_secs();
    let mut hot_cues = [None; HOT_CUES];
    for (slot, (part, [r, g, b])) in hot_cues.iter_mut().zip(CUES) {
        let color = crate::gui::Color32::from_rgb(r, g, b);
        *slot = Some(HotCue { seconds: sections[part].start, color });
    }
    let track = LoadedTrack {
        id: 0,
        path: std::path::PathBuf::new(),
        from_collection: false,
        usb_root: None,
        // Where the deck stands once it is loaded: well into the first drop,
        // with music on both sides of the needle.
        first_sound: Some(sections[2].start + 8.0 * bar),
        active_loop: None,
        title: crate::lang::fill(crate::lang::tr("Example track {}"), &[&(n + 1)]).into(),
        artist: "RofLoxBox".into(),
        key: Some(key.into()),
        bpm,
        duration,
        waveform: WaveformData::default(),
        beats: straight_beats(0.0, 1, bpm, duration),
        hot_cues,
        memory_cues: Vec::new(),
        memory_loops: Vec::new(),
        memory_colors: Vec::new(),
        loop_beats: Vec::new(),
        analysis_path: None,
        gain_db: 0.0,
        sections: sections.clone(),
        sections_edited: false,
        phrase_ticks: Vec::new(),
        analysed_sections: sections,
    };
    (track, audio)
}

/// Kick, clap, hats, bass and a pad, as each section has them (stereo).
fn sound(sections: &[Section], bpm: f64, root: f32) -> Vec<f32> {
    let beat = 60.0 / bpm;
    let mut noise = 0x2545_f491_u32;
    let mut out = Vec::new();
    for section in sections {
        let (kick, drums, bass, pad) = match section.kind {
            SectionKind::Intro | SectionKind::Outro => (0.8, 0.5, 0.0, 0.1),
            SectionKind::BuildUp => (0.0, 0.0, 0.0, 0.2),
            SectionKind::Break => (0.0, 0.0, 0.1, 0.25),
            _ => (0.9, 1.0, 0.22, 0.12),
        };
        let from = (section.start * f64::from(RATE)) as usize;
        let to = (section.end * f64::from(RATE)) as usize;
        for i in from..to {
            let time = i as f64 / f64::from(RATE);
            let at = time / beat;
            // Seconds since the beat, and since the eighth between beats.
            let since = (at.fract() * beat) as f32;
            let since_off = ((at + 0.5).fract() * beat) as f32;
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let hiss = noise as f32 / u32::MAX as f32 * 2.0 - 1.0;
            // The phase starts again every two bars, to stay exact.
            let t = (time % (8.0 * beat)) as f32;
            let mut v = kick * (-since * 14.0).exp() * (TAU * (50.0 * since - 3.0 * (-since * 40.0).exp())).sin();
            v += drums * 0.5 * hiss * (-since_off * 45.0).exp();
            if at as usize % 2 == 1 {
                v += drums * 0.55 * hiss * (-since * 22.0).exp();
            }
            // The bass gives way to the kick.
            v += bass * (since / 0.12).min(1.0) * (TAU * root * t).sin();
            let chord = [4.0, 4.76, 6.0].map(|m| (TAU * root * m * t).sin());
            v += pad * chord.iter().sum::<f32>() / 1.5;
            if section.kind == SectionKind::BuildUp {
                // A roll that rises to the drop, twice as fast at its end.
                let rise = ((time - section.start) / (section.end - section.start)) as f32;
                let hits = if rise < 0.5 { 2.0 } else { 4.0 };
                let since = ((at * hits).fract() * beat / hits) as f32;
                v += 0.7 * rise * hiss * (-since * 25.0).exp();
            }
            let v = (v * 0.8).clamp(-1.0, 1.0);
            out.extend([v, v]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Complete, so that loading it looks for nothing more, and on its grid.
    #[test]
    fn is_ready_to_show() {
        let (track, audio) = make(0);
        assert!((audio.duration_secs() - 240.0).abs() < 0.1);
        assert!(track.key.is_some() && !track.beats.is_empty() && !track.analysed_sections.is_empty());
        assert!(crate::sections::on_beats(&track.sections, &track.beats));
        assert_eq!(track.hot_cues.iter().flatten().count(), CUES.len());
        assert!((0..audio.len()).any(|i| audio.sample(i).abs() > 0.5));
    }
}
