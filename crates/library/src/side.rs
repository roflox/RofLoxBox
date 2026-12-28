//! RofLoxBox's own data about the library, kept beside it: what rekordbox's
//! library (the library itself) has no place for. Everything is by file,
//! so it outlives the cache of rekordbox's library and its track ids.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::collection::{EditedField, SectionMark, Track};

/// The side store's file, beside the library cache.
pub const SIDE_FILE: &str = "rofloxbox-data.json";

/// RofLoxBox's own data.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct SideStore {
    /// Per track, by file.
    #[serde(default)]
    pub tracks: BTreeMap<PathBuf, TrackExtras>,
    /// The play history: one list per day, in order.
    #[serde(default)]
    pub history: Vec<HistoryList>,
    /// Folders scanned for new files.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
}

/// What RofLoxBox keeps about one track.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackExtras {
    /// Sections set by hand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SectionMark>,
    /// Sections RofLoxBox's analysis found, by that analysis' version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub analysed: Vec<SectionMark>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub analysed_version: u32,
    /// Track gain in dB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f32>,
    /// Text fields changed in RofLoxBox (rescans leave them alone).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited: Vec<EditedField>,
    /// Made from another track's stems.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<DerivedFrom>,
    /// The file rekordbox still has for the track, after a converted file
    /// replaced it (until the next save moves rekordbox's entry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekordbox_path: Option<PathBuf>,
    /// Memory cues and loops beyond the ones rekordbox keeps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_memory: Vec<crate::Cue>,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde passes a reference")]
fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A track made from another one's stems, by the original's file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DerivedFrom {
    pub original: PathBuf,
    pub stems: Vec<String>,
    pub model: String,
}

/// One list of the play history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryList {
    pub name: String,
    pub tracks: Vec<PathBuf>,
}

impl TrackExtras {
    pub fn is_empty(&self) -> bool {
        self == &TrackExtras::default()
    }

    /// What `track` holds of RofLoxBox's own; `file_of` gives a track id's
    /// file.
    pub fn of(track: &Track, file_of: impl Fn(u32) -> Option<PathBuf>) -> Self {
        Self {
            sections: track.sections.clone(),
            analysed: track.analysed_sections.clone(),
            analysed_version: track.analysed_version,
            gain_db: track.gain_db,
            edited: track.edited.clone(),
            derived: track.derived.as_ref().and_then(|d| {
                Some(DerivedFrom {
                    original: file_of(d.original)?,
                    stems: d.stems.clone(),
                    model: d.model.clone(),
                })
            }),
            rekordbox_path: track.rekordbox_path.clone(),
            more_memory: crate::collection::cues_beyond_rekordbox(&track.cues),
        }
    }

    /// Puts this onto `track`; `id_of` gives a file's track id.
    pub fn apply(&self, track: &mut Track, id_of: impl Fn(&Path) -> Option<u32>) {
        track.sections = self.sections.clone();
        track.analysed_sections = self.analysed.clone();
        track.analysed_version = self.analysed_version;
        track.gain_db = self.gain_db;
        track.edited = self.edited.clone();
        track.derived = self.derived.as_ref().and_then(|d| {
            Some(crate::collection::Derived {
                original: id_of(&d.original)?,
                stems: d.stems.clone(),
                model: d.model.clone(),
            })
        });
        track.rekordbox_path = self.rekordbox_path.clone();
        crate::collection::add_memory(&mut track.cues, &self.more_memory);
    }
}

impl Track {
    /// Clears what only RofLoxBox keeps (it goes into the side store).
    pub(crate) fn clear_extras(&mut self) {
        TrackExtras::default().apply(self, |_| None);
    }
}
