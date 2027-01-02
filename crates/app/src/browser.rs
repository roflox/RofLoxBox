//! The track list shared by the collection and USB browsers: columns the
//! user can choose, sorting by clicking a header, ratings.

use crate::gui::{Cell as _};
use crate::lang::{Msg, Text, data, fill, keep, msg, tr};
use std::cmp::Ordering;

use crate::gui::{self as egui, Color32, RichText, Sense, Ui, vec2};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};

use crate::deck::parse_key;
use crate::library::format_time;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackColumn {
    /// Position in the playlist (or collection).
    Number,
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Bpm,
    Key,
    Time,
    Year,
    Rating,
    Plays,
    Added,
    Bitrate,
    Comment,
    /// The whole waveform, small, with the cues.
    Preview,
    TrackNumber,
    DiscNumber,
    Composer,
    Remixer,
    OriginalArtist,
    MixName,
    /// rekordbox's colour label.
    Color,
    FileType,
    FileName,
    /// The folder the file is in.
    Location,
    Size,
    SampleRate,
    BitDepth,
    ReleaseDate,
    Message,
    /// How many hot cues it has.
    HotCues,
    LastPlayed,
}

impl TrackColumn {
    /// In the order the column menu lists them.
    pub const ALL: [TrackColumn; 33] = [
        Self::Number,
        Self::Preview,
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Genre,
        Self::Comment,
        Self::Size,
        Self::DiscNumber,
        Self::TrackNumber,
        Self::Bpm,
        Self::Rating,
        Self::Composer,
        Self::Time,
        Self::FileType,
        Self::Year,
        Self::MixName,
        Self::Remixer,
        Self::Label,
        Self::OriginalArtist,
        Self::Key,
        Self::ReleaseDate,
        Self::SampleRate,
        Self::Bitrate,
        Self::BitDepth,
        Self::FileName,
        Self::Location,
        Self::Added,
        Self::HotCues,
        Self::Message,
        Self::Color,
        Self::Plays,
        Self::LastPlayed,
    ];

    pub fn default_set() -> Vec<TrackColumn> {
        vec![
            Self::Number,
            Self::Title,
            Self::Preview,
            Self::Artist,
            Self::Bpm,
            Self::Key,
            Self::Time,
            Self::Genre,
            Self::Rating,
        ]
    }

    fn label(self) -> Text {
        match self {
            Self::Number => keep!("#"),
            Self::Title => tr("Title"),
            Self::Artist => tr("Artist"),
            Self::Album => tr("Album"),
            Self::Genre => tr("Genre"),
            Self::Label => tr("Label"),
            Self::Bpm => keep!("BPM"),
            Self::Key => tr("Key"),
            Self::Time => tr("Time"),
            Self::Year => tr("Year"),
            Self::Rating => tr("Rating"),
            Self::Plays => tr("Plays"),
            Self::Added => tr("Added"),
            Self::Bitrate => tr("Bitrate"),
            Self::Comment => tr("Comment"),
            Self::Preview => tr("Preview"),
            Self::TrackNumber => tr("Track number"),
            Self::DiscNumber => tr("Disc number"),
            Self::Composer => tr("Composer"),
            Self::Remixer => tr("Remixer"),
            Self::OriginalArtist => tr("Original artist"),
            Self::MixName => tr("Mix name"),
            Self::Color => tr("Color"),
            Self::FileType => tr("File type"),
            Self::FileName => tr("File name"),
            Self::Location => tr("Location"),
            Self::Size => tr("Size"),
            Self::SampleRate => tr("Sample rate"),
            Self::BitDepth => tr("Bit depth"),
            Self::ReleaseDate => tr("Release date"),
            Self::Message => tr("Message"),
            Self::HotCues => tr("Hot cues"),
            Self::LastPlayed => tr("Last played"),
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Number => 40.0,
            Self::Title => 240.0,
            Self::Artist | Self::Album | Self::Comment => 170.0,
            Self::Genre | Self::Label => 110.0,
            Self::Rating => 74.0,
            Self::Added => 84.0,
            Self::Bpm | Self::Time | Self::Bitrate => 58.0,
            Self::Key | Self::Year | Self::Plays => 46.0,
            Self::Preview => 160.0,
            Self::Composer | Self::Remixer | Self::OriginalArtist | Self::MixName => 140.0,
            Self::FileName | Self::Message => 170.0,
            Self::Location => 220.0,
            Self::ReleaseDate | Self::LastPlayed => 84.0,
            Self::Color | Self::Size | Self::SampleRate => 70.0,
            Self::TrackNumber | Self::DiscNumber | Self::FileType | Self::BitDepth => 58.0,
            Self::HotCues => 58.0,
        }
    }

    /// Clicking the header sorts by it.
    fn sortable(self) -> bool {
        self != Self::Preview
    }

    /// Numbers start with the highest when first clicked, text with A.
    fn starts_descending(self) -> bool {
        matches!(
            self,
            Self::Rating | Self::Plays | Self::Added | Self::Size | Self::HotCues | Self::LastPlayed
        )
    }
}

/// How the list is sorted; no sort keeps the playlist's own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub column: TrackColumn,
    pub descending: bool,
}

/// One track as the list shows it.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: u32,
    /// Position in the playlist shown (a track can be in it more than once).
    pub entry: Option<usize>,
    /// Position in the list as stored (the playlist, or the collection), for
    /// the # column.
    pub position: usize,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub duration: f64,
    pub year: Option<u16>,
    /// 0–5 stars.
    pub rating: u8,
    pub plays: u32,
    /// `YYYY-MM-DD`, so text order is date order.
    pub added: String,
    /// kbit/s.
    pub bitrate: Option<u32>,
    pub comment: String,
    /// Where its cover picture is, if it has one.
    pub artwork: Option<crate::artwork::Cover>,
    /// Where its preview waveform comes from, and its cues when the list
    /// has its own (else the analysis's are shown).
    pub preview: Option<crate::preview::Source>,
    pub cues: Option<Vec<crate::preview::Mark>>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub composer: String,
    pub remixer: String,
    pub original_artist: String,
    pub mix_name: String,
    /// rekordbox's colour label, 1–8.
    pub color: Option<u8>,
    /// The audio file.
    pub path: std::path::PathBuf,
    /// The file isn't there.
    pub missing: bool,
    /// Bytes; 0 when not known.
    pub size: u64,
    /// Hz.
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u32>,
    pub release_date: String,
    pub message: String,
    pub hot_cues: Option<usize>,
    /// `YYYY-MM-DD`.
    pub last_played: String,
}

/// rekordbox's colour labels, 1–8.
pub const COLOR_NAMES: [Msg; 8] =
    [
    msg("Pink"),
    msg("Red"),
    msg("Orange"),
    msg("Yellow"),
    msg("Green"),
    msg("Aqua"),
    msg("Blue"),
    msg("Purple"),
];

impl Row {
    fn text(&self, column: TrackColumn) -> String {
        let number = |n: Option<u32>| n.map_or_else(String::new, |n| n.to_string());
        match column {
            TrackColumn::Number => (self.position + 1).to_string(),
            TrackColumn::Title => self.title.clone(),
            TrackColumn::Artist => self.artist.clone(),
            TrackColumn::Album => self.album.clone(),
            TrackColumn::Genre => self.genre.clone(),
            TrackColumn::Label => self.label.clone(),
            TrackColumn::Bpm => self.bpm.map_or_else(String::new, |bpm| crate::deck::format_bpm(bpm).into()),
            TrackColumn::Key => self.key.clone().unwrap_or_default(),
            TrackColumn::Time => format_time(self.duration).into(),
            TrackColumn::Year => self.year.map_or_else(String::new, |y| y.to_string()),
            TrackColumn::Rating => String::new(),
            TrackColumn::Plays => self.plays.to_string(),
            TrackColumn::Added => self.added.clone(),
            TrackColumn::Bitrate => self.bitrate.map_or_else(String::new, |b| b.to_string()),
            TrackColumn::Comment => self.comment.clone(),
            TrackColumn::Preview => String::new(),
            TrackColumn::TrackNumber => number(self.track_number),
            TrackColumn::DiscNumber => number(self.disc_number),
            TrackColumn::Composer => self.composer.clone(),
            TrackColumn::Remixer => self.remixer.clone(),
            TrackColumn::OriginalArtist => self.original_artist.clone(),
            TrackColumn::MixName => self.mix_name.clone(),
            TrackColumn::Color => self
                .color
                .and_then(|c| COLOR_NAMES.get(usize::from(c).checked_sub(1)?))
                .map_or_else(String::new, |name| name.tr().clone().into()),
            TrackColumn::FileType => self
                .path
                .extension()
                .map_or_else(String::new, |e| e.to_string_lossy().to_uppercase()),
            TrackColumn::FileName => self
                .path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            TrackColumn::Location => {
                self.path.parent().map_or_else(String::new, |p| p.display().to_string())
            }
            TrackColumn::Size if self.size == 0 => String::new(),
            TrackColumn::Size => format!("{:.1} MB", self.size as f64 / 1_000_000.0),
            TrackColumn::SampleRate => self
                .sample_rate
                .map_or_else(String::new, |r| format!("{:.1} kHz", f64::from(r) / 1000.0)),
            TrackColumn::BitDepth => number(self.bit_depth),
            TrackColumn::ReleaseDate => self.release_date.clone(),
            TrackColumn::Message => self.message.clone(),
            TrackColumn::HotCues => self.hot_cues.map_or_else(String::new, |n| n.to_string()),
            TrackColumn::LastPlayed => self.last_played.clone(),
        }
    }

    fn compare(&self, other: &Row, column: TrackColumn) -> Ordering {
        let text = |a: &str, b: &str| {
            // Empty values go last; letters compare without case.
            match (a.is_empty(), b.is_empty()) {
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                _ => a.to_lowercase().cmp(&b.to_lowercase()),
            }
        };
        let number = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        match column {
            TrackColumn::Number => self.position.cmp(&other.position),
            TrackColumn::Bpm => number(self.bpm, other.bpm),
            TrackColumn::Key => number(self.camelot(), other.camelot()),
            TrackColumn::Time => self.duration.total_cmp(&other.duration),
            TrackColumn::Year => number(self.year.map(f64::from), other.year.map(f64::from)),
            TrackColumn::Rating => self.rating.cmp(&other.rating),
            TrackColumn::Plays => self.plays.cmp(&other.plays),
            TrackColumn::Bitrate => {
                number(self.bitrate.map(f64::from), other.bitrate.map(f64::from))
            }
            TrackColumn::TrackNumber => {
                number(self.track_number.map(f64::from), other.track_number.map(f64::from))
            }
            TrackColumn::DiscNumber => {
                number(self.disc_number.map(f64::from), other.disc_number.map(f64::from))
            }
            TrackColumn::SampleRate => {
                number(self.sample_rate.map(f64::from), other.sample_rate.map(f64::from))
            }
            TrackColumn::BitDepth => {
                number(self.bit_depth.map(f64::from), other.bit_depth.map(f64::from))
            }
            TrackColumn::Color => number(self.color.map(f64::from), other.color.map(f64::from)),
            TrackColumn::Size => {
                let size = |r: &Row| (r.size > 0).then_some(r.size as f64);
                number(size(self), size(other))
            }
            TrackColumn::HotCues => {
                number(self.hot_cues.map(|n| n as f64), other.hot_cues.map(|n| n as f64))
            }
            _ => text(&self.text(column), &other.text(column)),
        }
    }

    /// Camelot wheel position (1A, 1B, 2A … 12B), so keys that mix well
    /// sort next to each other.
    fn camelot(&self) -> Option<f64> {
        let (pitch, minor) = parse_key(self.key.as_deref()?)?;
        // 8A = A minor (9), 8B = C major (0); each number is a fifth up.
        let base = if minor { 9 } else { 0 };
        let number = ((pitch - base) * 7).rem_euclid(12) + 8;
        let number = (number - 1) % 12 + 1;
        Some(f64::from(number) * 2.0 + if minor { 0.0 } else { 1.0 })
    }
}

/// Sorts rows in place (stable, so equal rows keep the playlist order).
pub fn sort_rows(rows: &mut [Row], sort: Option<Sort>) {
    let Some(sort) = sort else { return };
    rows.sort_by(|a, b| {
        let order = a.compare(b, sort.column);
        if sort.descending { order.reverse() } else { order }
    });
}

/// Tracks being dragged out of a list: onto a playlist or a deck.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackDrag {
    /// Collection tracks, by id.
    Collection(Vec<u32>),
    /// Audio files (from the explorer).
    Files(Vec<std::path::PathBuf>),
    /// Tracks of an opened export (its root), by id.
    Usb(std::path::PathBuf, Vec<u32>),
}

/// What happened in the list this frame.
#[derive(Default)]
pub struct TableOutput {
    /// (track, position in the list).
    pub clicked: Option<(u32, usize)>,
    /// The keys held for that click (Shift, Cmd/Ctrl).
    pub modifiers: egui::Modifiers,
    /// A row started being dragged.
    pub drag_started: Option<(u32, usize)>,
    pub double_clicked: Option<u32>,
    /// (track, stars) set by clicking the rating.
    pub rated: Option<(u32, u8)>,
    /// Dragged playlist entries were dropped in front of the entry at this
    /// position (past the last: at the end).
    pub moved_before: Option<usize>,
    /// What was dropped there: entries of the list itself (moved), or
    /// tracks or files from elsewhere (put in there).
    pub dropped: Option<std::sync::Arc<TrackDrag>>,
    /// The sort or the shown columns changed (worth saving).
    pub layout_changed: bool,
}

pub struct TableOptions<'a> {
    pub selected: Option<u32>,
    /// The selected row's position, for duplicates (`None`: first copy).
    pub selected_position: Option<usize>,
    /// The row to scroll to instead of the selected one: where a selected
    /// range goes to.
    pub reveal_position: Option<usize>,
    /// Scroll so the selected row is visible (after the controller moved it).
    pub reveal_selected: bool,
    /// Track loaded on each deck, for the `[1]` markers.
    pub loaded: &'a [Option<u32>],
    /// Files played since the app started; their rows are green.
    pub played: &'a std::collections::HashSet<std::path::PathBuf>,
    /// Rows can be dragged; the list sets what they carry when
    /// [`TableOutput::drag_started`] says so.
    pub draggable: bool,
    /// Tracks selected together with `selected` (Cmd/Shift-click, select
    /// all); when not empty, these are the highlighted ones.
    /// The rows selected besides the current one, by position (copies of
    /// a track in a playlist apart).
    pub marked: &'a std::collections::HashSet<usize>,
    pub editable_rating: bool,
    /// Playlist entries being dragged can be dropped between rows: shown
    /// in playlist order, or reversed (`Some(true)`).
    pub reorder: Option<bool>,
    /// Keys that mix with this one (the master deck's) are lit up.
    pub compatible_with: Option<(i32, bool)>,
}

/// The track list. `context` fills a row's right-click menu.
pub fn track_table(
    ui: &mut Ui,
    rows: &[Row],
    columns: &mut Vec<TrackColumn>,
    sort: &mut Option<Sort>,
    options: &TableOptions<'_>,
    context: &mut dyn FnMut(&mut Ui, &Row),
) -> TableOutput {
    let mut output = TableOutput::default();
    if columns.is_empty() {
        columns.push(TrackColumn::Title);
    }
    let shown = columns.clone();
    // Where they don't all fit (half a library), the wide ones are narrower
    // at first, so that the BPM and key stay in sight; dragging their edges
    // still works.
    const WIDE: f32 = 90.0;
    let gap = ui.spacing().item_spacing.x;
    let (wide, short): (Vec<f32>, Vec<f32>) =
        shown.iter().map(|c| c.width()).partition(|&width| width > WIDE);
    let room = ui.available_width() - 40.0 - gap * shown.len() as f32 - short.iter().sum::<f32>();
    let fit = (room / wide.iter().sum::<f32>().max(1.0)).clamp(0.45, 1.0);
    let initial = |column: &TrackColumn| {
        let width = column.width();
        if width > WIDE { width * fit } else { width }
    };
    let mut table = TableBuilder::new(ui)
        .striped(true)
        .sense(if options.draggable { Sense::click_and_drag() } else { Sense::click() })
        .resizable(true)
        // Scrolls in a low library too (egui's own minimum is 200).
        .min_scrolled_height(40.0)
        // The covers, before the columns (not sorted, not moved).
        .column(Column::exact(20.0).resizable(false));
    for (i, column) in shown.iter().enumerate() {
        table = table.column(if i == 0 {
            Column::initial(initial(column)).at_least(column.width().min(120.0)).clip(true)
        } else if i == shown.len() - 1 {
            Column::remainder().at_least(column.width().min(60.0)).clip(true)
        } else {
            Column::initial(initial(column)).at_least(30.0).clip(true)
        });
    }
    // The selected row; with duplicates, the copy at the selected position.
    let selected_row = options.selected.and_then(|s| {
        rows.iter()
            .position(|r| r.id == s && Some(r.position) == options.selected_position)
            .or_else(|| rows.iter().position(|r| r.id == s))
    });
    let reveal_row = options
        .reveal_position
        .and_then(|at| rows.iter().position(|r| r.position == at))
        .or(selected_row);
    if let Some(row) = reveal_row.filter(|_| options.reveal_selected) {
        table = table.scroll_to_row(row, None);
    }
    table
        .header(20.0, |mut header| {
            header.cell(|_| {});
            for &column in &shown {
                header.cell(|ui| {
                    let direction = sort.filter(|s| s.column == column).map(|s| s.descending);
                    let response = ui
                        .horizontal(|ui| {
                            let label = ui.add(
                                egui::Label::new(RichText::new(column.label()).strong())
                                    .sense(Sense::click_and_drag()),
                            );
                            if let Some(descending) = direction {
                                sort_arrow(ui, descending);
                            }
                            label
                        })
                        .inner
                        .on_hover_text(if column.sortable() {
                            tr("Click: sort. Drag: move. Right-click: columns.")
                        } else {
                            tr("Drag: move. Right-click: columns.")
                        });
                    // Dragging a header onto another moves it there (in front
                    // of it, or behind it on its right half).
                    response.dnd_set_drag_payload(column);
                    let cell = ui.max_rect();
                    let target = ui.interact(cell, ui.id().with(("column drop", column)), Sense::hover());
                    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
                    let after = pointer.is_some_and(|p| p.x > cell.center().x);
                    if target.dnd_hover_payload::<TrackColumn>().is_some_and(|d| *d != column) {
                        let x = if after { cell.right() } else { cell.left() };
                        ui.painter().vline(x, cell.y_range(), egui::Stroke::new(2.0_f32, ui.visuals().selection.bg_fill));
                    }
                    if let Some(dragged) = crate::widgets::dropped::<TrackColumn>(&target)
                        && *dragged != column
                    {
                        columns.retain(|c| c != &*dragged);
                        let at = columns.iter().position(|c| *c == column).map_or(columns.len(), |i| i + usize::from(after));
                        columns.insert(at, *dragged);
                        output.layout_changed = true;
                    }
                    if response.clicked() && column.sortable() {
                        // Unsorted → first direction → reversed → unsorted.
                        *sort = match *sort {
                            Some(s) if s.column == column && s.descending != column.starts_descending() => None,
                            Some(s) if s.column == column => Some(Sort { column, descending: !s.descending }),
                            _ => Some(Sort { column, descending: column.starts_descending() }),
                        };
                        output.layout_changed = true;
                    }
                    response.context_menu(|ui| {
                        ui.label(RichText::new(tr("Columns")).small().weak());
                        for candidate in TrackColumn::ALL {
                            let mut on = columns.contains(&candidate);
                            if ui.checkbox(&mut on, candidate.label()).changed() {
                                if on {
                                    columns.push(candidate);
                                } else if columns.len() > 1 {
                                    columns.retain(|c| *c != candidate);
                                }
                                output.layout_changed = true;
                            }
                        }
                        if ui.button(tr("Reset columns")).clicked() {
                            *columns = TrackColumn::default_set();
                            output.layout_changed = true;
                            ui.close();
                        }
                    });
                });
            }
        })
        .body(|mut body| {
            crate::widgets::scroll_while_dragging(&body.ui_mut().into());
            body.rows(20.0, rows.len(), |mut table_row| {
                let row = &rows[table_row.index()];
                let highlighted = if options.marked.is_empty() {
                    selected_row == Some(table_row.index())
                } else {
                    options.marked.contains(&row.position)
                };
                table_row.set_selected(highlighted);
                let played = options.played.contains(row.path.as_path());
                table_row.cell(|ui| {
                    let texture = row
                        .artwork
                        .as_ref()
                        .and_then(|cover| crate::artwork::thumbnail_texture(ui.ctx(), cover));
                    if let Some(texture) = texture {
                        ui.add(
                            egui::Image::new(&texture)
                                .fit_to_exact_size(vec2(18.0, 18.0))
                                .corner_radius(crate::skin::corner(2.0)),
                        );
                    }
                });
                for &column in &shown {
                    table_row.cell(|ui| {
                        if played {
                            ui.visuals_mut().override_text_color = Some(played_color(ui.visuals().dark_mode));
                        }
                        if column == TrackColumn::Preview {
                            let rect = ui.max_rect().shrink2(vec2(1.0, 2.0));
                            let preview = row
                                .preview
                                .as_ref()
                                .and_then(|source| crate::preview::get(ui.ctx(), source));
                            if let Some(preview) = preview {
                                let cues = row.cues.as_deref().unwrap_or(&preview.cues);
                                crate::preview::draw(
                                    &ui.painter_at(rect),
                                    rect,
                                    &preview,
                                    cues,
                                    row.duration,
                                );
                            }
                            return;
                        }
                        if column == TrackColumn::Rating {
                            if let Some(stars) = rating(ui, row.rating, options.editable_rating) {
                                output.rated = Some((row.id, stars));
                            }
                            return;
                        }
                        let mut text = row.text(column);
                        if column == TrackColumn::Title {
                            let marker: String = (0..options.loaded.len())
                                .filter(|&d| options.loaded[d] == Some(row.id))
                                .map(|d| format!("[{}] ", d + 1))
                                .collect();
                            text = marker + &text;
                            if row.missing {
                                ui.add(
                                    egui::Label::new(RichText::new(keep!("⚠ {text}")).weak())
                                        .truncate(),
                                )
                                .on_hover_text(fill(
                                    tr("The file is missing: {}"),
                                    &[&row.path.display()],
                                ));
                                return;
                            }
                        }
                        let compatible = column == TrackColumn::Key
                            && options.compatible_with.is_some_and(|with| {
                                row.key.as_deref().and_then(parse_key).is_some_and(|key| {
                                    crate::deck::compatible_keys(key, with)
                                })
                            });
                        if compatible {
                            let green = Color32::from_rgb(70, 200, 110);
                            ui.painter().rect_filled(
                                ui.max_rect().shrink2(vec2(0.0, 1.0)),
                                crate::skin::corner(3.0),
                                green.gamma_multiply(0.25),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(data(text)).color(green).strong())
                                    .truncate(),
                            );
                        } else {
                            ui.add(egui::Label::new(data(text)).truncate());
                        }
                    });
                }
                let response = table_row.response();
                if let (Some(reversed), Some(entry)) = (options.reorder, row.entry) {
                    // The upper half of a row drops in front of it.
                    let upper = response
                        .ctx
                        .pointer_hover_pos()
                        .is_some_and(|p| p.y < response.rect.center().y);
                    if response.dnd_hover_payload::<TrackDrag>().is_some() {
                        let y = if upper { response.rect.top() } else { response.rect.bottom() };
                        let color = response.ctx.style().visuals.selection.bg_fill;
                        response.ctx.layer_painter(response.layer_id).hline(
                            response.rect.x_range(),
                            y,
                            egui::Stroke::new(2.0_f32, color),
                        );
                    }
                    if let Some(drag) = crate::widgets::dropped::<TrackDrag>(&response.clone().into()) {
                        output.moved_before =
                            Some(if upper != reversed { entry } else { entry + 1 });
                        output.dropped = Some(drag);
                    }
                }
                if options.draggable && response.drag_started() {
                    output.drag_started = Some((row.id, row.position));
                }
                if response.clicked() {
                    output.clicked = Some((row.id, row.position));
                    output.modifiers = response.ctx.input(|i| i.modifiers);
                }
                if response.double_clicked() {
                    output.double_clicked = Some(row.id);
                }
                response.context_menu(|ui| context(&mut ui.into(), row));
            });
        });
    output
}

/// The text of tracks already played.
fn played_color(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(95, 205, 120) } else { Color32::from_rgb(20, 125, 50) }
}

/// A small triangle pointing down (descending) or up.
fn sort_arrow(ui: &mut Ui, descending: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
    let (top, bottom) = (rect.top() + 1.5, rect.bottom() - 1.5);
    let (left, right, middle) = (rect.left() + 0.5, rect.right() - 0.5, rect.center().x);
    let points = if descending {
        vec![egui::pos2(left, top), egui::pos2(right, top), egui::pos2(middle, bottom)]
    } else {
        vec![egui::pos2(left, bottom), egui::pos2(right, bottom), egui::pos2(middle, top)]
    };
    let color = ui.visuals().strong_text_color();
    ui.painter().add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
}

/// Five dots, filled up to the rating; returns a new rating when clicked
/// (clicking the current one clears it).
fn rating(ui: &mut Ui, stars: u8, editable: bool) -> Option<u8> {
    let size = vec2(64.0, 14.0);
    let sense = if editable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter_at(rect);
    let step = rect.width() / 5.0;
    let hover = response
        .hover_pos()
        .filter(|_| editable)
        .map(|p| ((p.x - rect.left()) / step).floor() as u8 + 1);
    for i in 0..5u8 {
        let center = egui::pos2(rect.left() + step * (f32::from(i) + 0.5), rect.center().y);
        let lit = hover.map_or(i < stars, |h| i < h);
        let color = if lit { Color32::from_rgb(240, 190, 60) } else { Color32::from_gray(70) };
        if lit {
            painter.circle_filled(center, 4.0, color);
        } else {
            painter.circle_stroke(center, 3.5, egui::Stroke::new(1.0_f32, color));
        }
    }
    if response.clicked() {
        let clicked = hover.unwrap_or(0).min(5);
        return Some(if clicked == stars { 0 } else { clicked });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u32, title: &str, bpm: Option<f64>, key: &str) -> Row {
        Row { id, title: title.into(), bpm, key: Some(key.into()), ..Row::default() }
    }

    #[test]
    fn sorts_by_column_and_direction() {
        let mut rows = vec![
            row(1, "beta", Some(128.0), "Am"),
            row(2, "Alpha", None, "C"),
            row(3, "gamma", Some(120.0), "Em"),
        ];
        let ids = |rows: &[Row]| rows.iter().map(|r| r.id).collect::<Vec<_>>();
        sort_rows(&mut rows, Some(Sort { column: TrackColumn::Title, descending: false }));
        assert_eq!(ids(&rows), [2, 1, 3], "case-insensitive");
        sort_rows(&mut rows, Some(Sort { column: TrackColumn::Bpm, descending: false }));
        assert_eq!(ids(&rows), [3, 1, 2], "missing BPM last");
        // Camelot: Am = 8A, C = 8B, Em = 9A.
        sort_rows(&mut rows, Some(Sort { column: TrackColumn::Key, descending: false }));
        assert_eq!(ids(&rows), [1, 2, 3]);
        sort_rows(&mut rows, Some(Sort { column: TrackColumn::Key, descending: true }));
        assert_eq!(ids(&rows), [3, 2, 1]);
    }

    #[test]
    fn camelot_numbers() {
        let c = |k: &str| row(0, "", None, k).camelot().unwrap();
        assert_eq!(c("Am"), 16.0); // 8A
        assert_eq!(c("C"), 17.0); // 8B
        assert_eq!(c("Abm"), 2.0); // 1A
        assert_eq!(c("B"), 3.0); // 1B
        assert_eq!(c("Dbm"), 24.0); // 12A
    }

    /// Drags the first of five playlist rows (pressed at `from`, released at
    /// `to`, in points from the top) through a headless frame loop; returns
    /// where the table says the entry goes.
    fn drag_rows(from: f32, to: f32, reorder: Option<bool>) -> Option<usize> {
        let ctx = egui::Context::default();
        let rows: Vec<Row> = (0..5)
            .map(|i| Row { id: i, entry: Some(i as usize), position: i as usize, ..Row::default() })
            .collect();
        let marked = std::collections::HashSet::new();
        let x = 60.0;
        let mut steps: Vec<Vec<egui::Event>> = vec![
            vec![egui::Event::PointerMoved(egui::pos2(x, from))],
            vec![egui::Event::PointerButton {
                pos: egui::pos2(x, from),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        ];
        for i in 1..=10 {
            let y = from + (to - from) * i as f32 / 10.0;
            steps.push(vec![egui::Event::PointerMoved(egui::pos2(x, y))]);
        }
        steps.push(vec![egui::Event::PointerButton {
            pos: egui::pos2(x, to),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        steps.push(Vec::new());
        let mut moved = None;
        for (i, events) in steps.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                time: Some(i as f64 * 0.1),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                use crate::gui::ShowOn as _;
                egui::CentralPanel::default().show_in(ctx, |ui| {
                    let options = TableOptions {
                        selected: None,
                        selected_position: None,
                        reveal_position: None,
                        reveal_selected: false,
                        loaded: &[],
                        played: &Default::default(),
                        draggable: true,
                        marked: &marked,
                        editable_rating: false,
                        reorder,
                        compatible_with: None,
                    };
                    let mut columns = vec![TrackColumn::Number, TrackColumn::Title];
                    let output =
                        track_table(ui, &rows, &mut columns, &mut None, &options, &mut |_, _| {});
                    if let Some((id, _)) = output.drag_started {
                        egui::DragAndDrop::set_payload(ctx, TrackDrag::Collection(vec![id]));
                    }
                    moved = moved.or(output.moved_before);
                });
            });
        }
        moved
    }

    #[test]
    fn rows_dropped_between_others_say_where() {
        // Rows are 24 points apart below the header: row 0's middle is at
        // 48, row 3's at 120.
        let (row0, row3) = (48.0, 120.0);
        assert_eq!(drag_rows(row0, row3 - 6.0, Some(false)), Some(3), "upper half: in front");
        assert_eq!(drag_rows(row0, row3 + 6.0, Some(false)), Some(4), "lower half: after");
        assert_eq!(drag_rows(row0, row3 - 6.0, Some(true)), Some(4), "reversed list");
        assert_eq!(drag_rows(row0, row3 - 6.0, None), None, "not in playlist order");
    }

    #[test]
    fn number_column_restores_list_order() {
        let mut rows: Vec<Row> = [(2, "c"), (0, "b"), (1, "a")]
            .map(|(position, title)| Row { position, title: title.into(), ..Row::default() })
            .into();
        sort_rows(&mut rows, Some(Sort { column: TrackColumn::Number, descending: false }));
        assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]);
        assert_eq!(rows[0].text(TrackColumn::Number), "1");
    }
}
