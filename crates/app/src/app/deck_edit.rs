//! Changing a deck's layout by hand: sections dragged to an edge of another
//! one (or of the whole deck), the lines between them dragged, and a strip
//! on top with what isn't shown.

use super::deck_view::section_name;
use crate::gui::{
    self as egui, Color32, CursorIcon, DragAndDrop, FontId, Id, Rect, Sense, Stroke, StrokeKind, Ui,
    Write as _, pos2, vec2,
};
use crate::lang::{Text, fill, tr};
use crate::layout::{DeckLayout, Place, Section};
use crate::panes::{Edge, Pane, Placed};

/// What was changed.
pub(super) enum Change {
    Move(Section, Place),
    Hide(Section),
    /// A line dragged; kept for good once let go.
    Resize(Pane, bool),
}

/// The strip of sections to drag in, and where to drag one to hide it.
pub(super) struct Strip {
    chips: Vec<(Section, bool, Rect)>,
    hide: Rect,
    pub height: f32,
}

const CHIP: f32 = 20.0;
/// This close to the deck's own edge, a section goes along all of it.
const OUTSIDE: f32 = 12.0;

fn font() -> FontId {
    FontId::proportional(11.0)
}

impl Strip {
    /// For the sections not shown and those there is no room for.
    pub fn new(ui: &Ui, layout: &DeckLayout, left_out: &[Section], area: Rect) -> Self {
        let mut at = area.min;
        let mut next = |text: Text| {
            let width = ui.painter().one_line(text, font(), Color32::WHITE).size().x + 14.0;
            if at.x + width > area.right() && at.x > area.left() {
                at = pos2(area.left(), at.y + CHIP + 4.0);
            }
            let rect = Rect::from_min_size(at, vec2(width, CHIP));
            at.x += width + 4.0;
            rect
        };
        let hide = next(tr("Drag here to hide"));
        let hidden = Section::ALL.into_iter().filter(|s| !layout.section_shown(*s));
        let chips = std::iter::once((layout.new_space(), false))
            .chain(hidden.map(|s| (s, false)))
            .chain(left_out.iter().map(|s| (*s, true)))
            .map(|(section, no_room)| (section, no_room, next(section_name(section))))
            .collect();
        let height = at.y + CHIP + 6.0 - area.top();
        Self { chips, hide, height }
    }
}

/// The edge of `rect` nearest to `at`.
fn nearest_edge(rect: Rect, at: egui::Pos2) -> Edge {
    let (x, y) = ((at.x - rect.left()) / rect.width(), (at.y - rect.top()) / rect.height());
    let edges = [(x, Edge::Left), (1.0 - x, Edge::Right), (y, Edge::Top), (1.0 - y, Edge::Bottom)];
    edges.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map_or(Edge::Bottom, |e| e.1)
}

/// The part of `rect` along `edge`.
fn along(rect: Rect, edge: Edge, part: f32) -> Rect {
    let (w, h) = (rect.width() * part, rect.height() * part);
    match edge {
        Edge::Left => rect.with_max_x(rect.left() + w),
        Edge::Right => rect.with_min_x(rect.right() - w),
        Edge::Top => rect.with_max_y(rect.top() + h),
        Edge::Bottom => rect.with_min_y(rect.bottom() - h),
    }
}

/// Where a section let go at `at` lands, and the place to light up.
fn landing(at: egui::Pos2, dragged: Section, area: Rect, placed: &Placed) -> Option<(Place, Rect)> {
    if !area.contains(at) {
        return None;
    }
    let near = [
        (at.x - area.left(), Edge::Left),
        (area.right() - at.x, Edge::Right),
        (at.y - area.top(), Edge::Top),
        (area.bottom() - at.y, Edge::Bottom),
    ];
    if let Some((_, edge)) = near.into_iter().find(|(distance, _)| *distance < OUTSIDE) {
        return Some((Place::Outside(edge), along(area, edge, 0.2)));
    }
    let distance = |rect: &Rect| rect.distance_sq_to_pos(at);
    let (section, rect) =
        placed.sections.iter().min_by(|a, b| distance(&a.1).total_cmp(&distance(&b.1)))?;
    if *section == dragged {
        return None;
    }
    let edge = nearest_edge(*rect, at);
    Some((Place::By(*section, edge), along(*rect, edge, 0.5)))
}

/// The layout's handles over a deck drawn in `area`.
pub(super) fn edit(
    ui: &mut Ui,
    index: usize,
    area: Rect,
    strip: &Strip,
    layout: &DeckLayout,
    placed: &Placed,
    mirror: bool,
) -> Option<Change> {
    let mut change = None;
    let accent = crate::skin::accent();
    let line = Stroke::new(1.0_f32, crate::skin::gray(110));
    let grab = |ui: &mut Ui, section: Section, rect: Rect, id: Id| {
        let response = ui
            .interact(rect, id, Sense::click_and_drag())
            .on_hover_and_drag_cursor(CursorIcon::Grab)
            .on_hover_text(fill(tr("{} — drag to move"), &[&section.label()]));
        if response.drag_started() {
            response.dnd_set_drag_payload(section);
        }
        response.hovered()
    };
    for (section, no_room, rect) in &strip.chips {
        let id = Id::new(("deck chip", index, section));
        let hot = grab(ui, *section, *rect, id);
        let painter = ui.painter();
        painter.rect(*rect, crate::skin::corner(4.0), crate::skin::gray(if hot { 70 } else { 40 }), line, StrokeKind::Inside);
        let color = if *no_room { super::WARN } else { ui.visuals().text_color() };
        painter.write(rect.center(), egui::Align2::CENTER_CENTER, section_name(*section), font(), color);
        if *no_room && hot {
            ui.interact(*rect, id.with("why"), Sense::hover())
                .on_hover_text(tr("No room for it in this deck: make the deck bigger, or hide something else"));
        }
    }
    for (section, rect) in &placed.sections {
        let hot = grab(ui, *section, *rect, Id::new(("deck section", index, section)));
        let stroke = if hot { Stroke::new(1.5_f32, accent) } else { line };
        ui.painter().rect_stroke(*rect, crate::skin::corner(6.0), stroke, StrokeKind::Inside);
        if matches!(section, Section::Space(..)) {
            ui.painter().rect_filled(*rect, crate::skin::corner(6.0), accent.gamma_multiply(0.15));
        }
    }
    let dragged = DragAndDrop::payload::<Section>(ui.ctx());
    for (n, divider) in placed.dividers.iter().enumerate().filter(|(_, d)| d.moves && dragged.is_none()) {
        let cursor =
            if divider.upright { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical };
        let response = ui
            .interact(divider.rect.expand(3.0), Id::new(("deck divider", index, n)), Sense::click_and_drag())
            .on_hover_and_drag_cursor(cursor)
            .on_hover_text(tr("Drag to resize; double-click: the usual size"));
        let hot = response.hovered() || response.dragged();
        let (center, half) = (divider.rect.center(), if divider.upright { vec2(0.0, 12.0) } else { vec2(12.0, 0.0) });
        let color = if hot { accent } else { crate::skin::gray(130) };
        ui.painter().line_segment([center - half, center + half], Stroke::new(3.0_f32, color));
        if hot {
            ui.painter().rect_filled(divider.rect, 0.0, accent.gamma_multiply(0.35));
        }
        let delta = response.drag_delta();
        let delta = if divider.upright { delta.x } else { delta.y };
        if delta != 0.0 || response.drag_stopped() || response.double_clicked() {
            let mut panes = layout.panes.clone();
            if response.double_clicked() {
                panes.reset(divider);
            } else if delta != 0.0 {
                panes.drag(divider, delta);
            }
            change = Some(Change::Resize(panes, response.drag_stopped() || response.double_clicked()));
        }
    }

    let pointer = ui.input(|i| i.pointer.interact_pos());
    let over_hide = dragged.is_some() && pointer.is_some_and(|at| strip.hide.contains(at));
    let color = if over_hide { accent } else { crate::skin::gray(120) };
    ui.painter().rect_stroke(strip.hide, crate::skin::corner(4.0), Stroke::new(1.0_f32, color), StrokeKind::Inside);
    ui.painter().write(strip.hide.center(), egui::Align2::CENTER_CENTER, tr("Drag here to hide"), font(), color);
    let (Some(section), Some(at)) = (dragged.map(|s| *s), pointer) else { return change };
    let landing = landing(at, section, area, placed);
    if let Some((_, rect)) = landing {
        ui.painter().rect(
            rect,
            crate::skin::corner(6.0),
            accent.gamma_multiply(0.3),
            Stroke::new(2.0_f32, accent),
            StrokeKind::Inside,
        );
    }
    if over_hide || landing.is_some() {
        // Its name by the pointer.
        let layer = egui::LayerId::new(egui::Order::Tooltip, Id::new("dragged section"));
        let painter = ui.ctx().layer_painter(layer);
        let name = painter.one_line(section_name(section), FontId::proportional(13.0), Color32::WHITE);
        let plate = Rect::from_min_size(at + vec2(14.0, 10.0), name.size() + vec2(12.0, 6.0));
        painter.rect_filled(plate, crate::skin::corner(4.0), Color32::from_black_alpha(220));
        painter.galley(plate.min + vec2(6.0, 3.0), name, Color32::WHITE);
    }
    if ui.input(|i| i.pointer.any_released()) && (over_hide || landing.is_some()) {
        DragAndDrop::clear_payload(ui.ctx());
        if over_hide {
            return Some(Change::Hide(section));
        }
        // Left is right on a mirrored deck.
        let turned = |edge: Edge| if mirror { edge.mirrored() } else { edge };
        return landing.map(|(place, _)| {
            let place = match place {
                Place::By(to, edge) => Place::By(to, turned(edge)),
                Place::Outside(edge) => Place::Outside(turned(edge)),
            };
            Change::Move(section, place)
        });
    }
    change
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lands_at_the_nearest_edge() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 200.0));
        let left = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0));
        let right = left.translate(vec2(200.0, 0.0));
        let placed = Placed {
            sections: vec![(Section::Pads, left), (Section::Tempo, right)],
            ..Placed::default()
        };
        let at = |x, y| landing(pos2(x, y), Section::Pads, area, &placed).map(|l| l.0);
        assert_eq!(at(230.0, 100.0), Some(Place::By(Section::Tempo, Edge::Left)));
        assert_eq!(at(300.0, 170.0), Some(Place::By(Section::Tempo, Edge::Bottom)));
        assert_eq!(at(395.0, 100.0), Some(Place::Outside(Edge::Right)));
        // On itself, or off the deck: nowhere.
        assert_eq!(at(100.0, 100.0), None);
        assert_eq!(at(500.0, 100.0), None);
    }
}
