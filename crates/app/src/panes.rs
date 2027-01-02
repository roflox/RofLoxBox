//! How a deck's sections share its space: rows and columns in each other,
//! down to single sections, like the panes of a code editor. Each pane has a
//! share of the room; how large a section can be is up to the section
//! ([`Needs`]), so a layout fits any window. Where there isn't enough room
//! for all of them, the least important sections are left out.

use serde::{Deserialize, Serialize};

use crate::gui::{Rect, pos2};
use crate::layout::Section;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    One(Section),
    /// Side by side.
    Row(Vec<Part>),
    /// One on the other.
    Column(Vec<Part>),
}

/// A pane and its share of the room beyond what each pane next to it needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub share: u16,
    /// How wide (in a row) or high (in a column) it was dragged, in points;
    /// as fits it otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u16>,
    pub pane: Pane,
}

/// The share of a pane nobody changed.
pub const SHARE: u16 = 1000;

/// An edge of a section (or of the whole deck) to put another one at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    /// The same edge on a deck drawn mirrored.
    pub fn mirrored(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            other => other,
        }
    }

    fn in_row(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    fn after(self) -> bool {
        matches!(self, Self::Right | Self::Bottom)
    }
}

/// How large sections are.
pub trait Needs {
    /// The narrowest and widest.
    fn width(&self, section: Section) -> (f32, f32);
    /// The lowest, the usual and the highest at this width.
    fn height(&self, section: Section, width: f32) -> [f32; 3];
    /// Left out before all others, and stays out when one of them has to go.
    fn goes_first(&self, _section: Section) -> bool {
        false
    }
    /// Takes room nobody else has use for, across or down.
    fn grows(&self, section: Section, across: bool) -> bool;
    /// All the room is used, also when nothing grows.
    fn fills(&self) -> bool {
        true
    }
}

/// Left out first to last when there is no room; those not listed stay: the
/// track and its waveform.
const LEFT_OUT: [Section; 11] = [
    Section::CueList,
    Section::Memory,
    Section::Key,
    Section::Jump,
    Section::Loop,
    Section::Fader,
    Section::Functions,
    Section::Transport,
    Section::Tempo,
    Section::Pads,
    Section::Play,
];

/// Where everything is.
#[derive(Debug, Default)]
pub struct Placed {
    pub sections: Vec<(Section, Rect)>,
    pub dividers: Vec<Divider>,
    /// Shown by the layout, but there is no room.
    pub left_out: Vec<Section>,
    /// Those in a pane dragged to a size: across, down.
    pub sized: Vec<(Section, bool)>,
}

/// The line between two panes, to drag.
#[derive(Debug, Clone)]
pub struct Divider {
    /// The row or column it is in, by the places on the way there.
    path: Vec<usize>,
    /// The panes before and after it, as drawn.
    between: [usize; 2],
    pub rect: Rect,
    /// Between panes side by side.
    pub upright: bool,
    /// The two panes.
    sides: [Side; 2],
    /// How many panes of the row or column take what is left, and what
    /// nobody takes.
    growers: usize,
    blank: f32,
    /// What comes before both would take a part of what one gives up.
    absorbs: bool,
    /// Something can still give way or take more.
    pub moves: bool,
    /// How long the row or column is.
    along: f32,
    /// The empty spaces of the row or column, as large as they are now.
    spaces: Vec<(usize, f32)>,
    /// The nearest ones before and after the line, which change with it.
    beside: [Option<usize>; 2],
}

/// A pane beside a line, as it is now.
#[derive(Debug, Clone, Copy)]
struct Side {
    size: f32,
    min: f32,
    max: f32,
    grows: bool,
}

/// An empty space gets at least this.
const LEAST_SPACE: f32 = 3.0;

/// The panes shown, each knowing its place in the whole tree.
#[derive(Clone)]
struct Node {
    share: f32,
    size: Option<f32>,
    path: Vec<usize>,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    One(Section),
    Row(Vec<Node>),
    Column(Vec<Node>),
}

impl Pane {
    /// Sections side by side, sharing alike.
    pub fn row(sections: impl IntoIterator<Item = Self>) -> Self {
        Self::Row(sections.into_iter().map(Part::from).collect())
    }

    pub fn column(sections: impl IntoIterator<Item = Self>) -> Self {
        Self::Column(sections.into_iter().map(Part::from).collect())
    }

    /// With this share (in percent of the usual one).
    pub fn at(self, percent: u16) -> Part {
        Part { share: SHARE / 100 * percent, size: None, pane: self }
    }

    pub fn is_empty(&self) -> bool {
        self.sections().is_empty()
    }

    pub fn sections(&self) -> Vec<Section> {
        match self {
            Self::One(section) => vec![*section],
            Self::Row(parts) | Self::Column(parts) => {
                parts.iter().flat_map(|part| part.pane.sections()).collect()
            }
        }
    }

    /// Without `section`, and without what that leaves empty.
    pub fn remove(&mut self, section: Section) {
        self.keep(&mut |s| s != section);
    }

    /// Drops the sections `wanted` says no to; rows and columns of one, or in
    /// one of their own kind, are taken apart.
    pub fn keep(&mut self, wanted: &mut dyn FnMut(Section) -> bool) {
        let row = matches!(self, Self::Row(_));
        let (Self::Row(parts) | Self::Column(parts)) = self else { return };
        let mut kept: Vec<Part> = Vec::new();
        for mut part in std::mem::take(parts) {
            if let Self::One(section) = part.pane {
                if wanted(section) {
                    kept.push(part);
                }
                continue;
            }
            part.pane.keep(wanted);
            match part.pane {
                Self::Row(ref inner) | Self::Column(ref inner) if inner.is_empty() => {}
                Self::Row(inner) if row => kept.extend(within(inner, part.share)),
                Self::Column(inner) if !row => kept.extend(within(inner, part.share)),
                pane => kept.push(Part { share: part.share.max(1), size: part.size, pane }),
            }
        }
        if kept.len() == 1 {
            *self = kept.remove(0).pane;
        } else {
            *parts = kept;
        }
    }

    /// Puts `section` at an edge of `to`, taking half its share.
    pub fn insert(&mut self, section: Section, to: Section, edge: Edge) {
        if section == to {
            return;
        }
        self.remove(section);
        if !self.insert_at(section, to, edge) {
            self.insert_outside(section, Edge::Bottom);
        }
        self.tidy();
    }

    fn insert_at(&mut self, section: Section, to: Section, edge: Edge) -> bool {
        let row = matches!(self, Self::Row(_));
        match self {
            Self::One(own) if *own == to => {
                self.split(section, edge);
                true
            }
            Self::One(_) => false,
            Self::Row(parts) | Self::Column(parts) => {
                let at = parts.iter().position(|p| p.pane == Self::One(to));
                match at {
                    Some(at) if row == edge.in_row() => {
                        let half = (parts[at].share / 2).max(1);
                        parts[at].share = half;
                        parts[at].size = None;
                        let part = Part { share: half, size: None, pane: Self::One(section) };
                        parts.insert(at + usize::from(edge.after()), part);
                        true
                    }
                    _ => parts.iter_mut().any(|p| p.pane.insert_at(section, to, edge)),
                }
            }
        }
    }

    /// Puts `section` along an edge of all of it.
    pub fn insert_outside(&mut self, section: Section, edge: Edge) {
        self.remove(section);
        self.split(section, edge);
        self.tidy();
    }

    fn split(&mut self, section: Section, edge: Edge) {
        let own = std::mem::replace(self, Self::One(section));
        let mut parts = vec![Part::from(own), Part::from(Self::One(section))];
        if !edge.after() {
            parts.reverse();
        }
        *self = if edge.in_row() { Self::Row(parts) } else { Self::Column(parts) };
    }

    fn tidy(&mut self) {
        self.keep(&mut |_| true);
    }

    /// The parts of the row or column at the end of `path`.
    fn parts_at(&mut self, path: &[usize]) -> Option<&mut Vec<Part>> {
        let (Self::Row(parts) | Self::Column(parts)) = self else { return None };
        match path {
            [] => Some(parts),
            [first, rest @ ..] => parts.get_mut(*first)?.pane.parts_at(rest),
        }
    }

    /// Moves a divider by `delta` points.
    pub fn drag(&mut self, divider: &Divider, delta: f32) {
        let [a, b] = divider.between;
        let Some(parts) = self.parts_at(&divider.path) else { return };
        if a.max(b) >= parts.len() {
            return;
        }
        // Beside an empty space, that is what changes; what stands loose
        // between two of them moves.
        if divider.beside.iter().any(Option::is_some) {
            for &(i, size) in &divider.spaces {
                let change = match divider.beside {
                    [Some(before), _] if before == i => delta,
                    [_, Some(after)] if after == i => -delta,
                    _ => 0.0,
                };
                if let Some(Part { pane: Self::One(Section::Space(_, part)), .. }) = parts.get_mut(i) {
                    let new = (size + change) / divider.along.max(1.0) * 1000.0;
                    *part = new.round().clamp(5.0, 900.0) as u16;
                }
            }
            return;
        }
        let [first, second] = divider.sides;
        let (new_first, new_second) = (first.size + delta, second.size - delta);
        let free = first.size - first.min + second.size - second.min;
        let within = |side: Side, new: f32| side.size < side.max - 0.1 && new <= side.max;
        let within = within(first, new_first) && within(second, new_second);
        if within && free >= 1.0 && parts[a].size.is_none() && parts[b].size.is_none() {
            // Both take more or less of the room they share.
            let both = f32::from(parts[a].share) + f32::from(parts[b].share);
            // Fine enough to follow the pointer.
            let scale = if both < 2000.0 { 2000.0 / both } else { 1.0 };
            for part in parts.iter_mut() {
                part.share = (f32::from(part.share) * scale).round().clamp(1.0, 60_000.0) as u16;
            }
            let both = both * scale;
            let share = (both * (new_first - first.min) / free).round().clamp(1.0, both - 1.0);
            parts[a].share = share as u16;
            parts[b].share = (both - share).clamp(1.0, 60_000.0) as u16;
            return;
        }
        let mut set = |i: usize, size: f32| parts[i].size = Some(size.round().clamp(1.0, 5000.0) as u16);
        // The only one that takes what is left goes on doing so; the other
        // gets the size it is dragged to.
        let rest = |side: Side, new: f32| side.grows && divider.growers == 1 && new <= side.max && new >= side.min;
        if rest(first, new_first) && new_second >= second.min {
            set(b, new_second);
        } else if rest(second, new_second) && new_first >= first.min {
            set(a, new_first);
        } else {
            // The one further out leads (on a mirrored deck, the right one).
            // The other is pushed along where there is room, or gives way.
            let sides = [(a, new_first, first.min), (b, new_second, second.min)];
            let [lead, other] = if a < b { sides } else { [sides[1], sides[0]] };
            set(lead.0, lead.1.max(lead.2));
            if divider.absorbs && divider.blank < 1.0 && other.1 >= other.2 {
                set(other.0, other.1);
            }
        }
    }

    /// Lets the panes beside a divider be as large as they usually are.
    pub fn reset(&mut self, divider: &Divider) {
        let Some(parts) = self.parts_at(&divider.path) else { return };
        for i in divider.between {
            if let Some(part) = parts.get_mut(i) {
                (part.share, part.size) = (SHARE, None);
                if let Self::One(Section::Space(_, part)) = &mut part.pane {
                    *part = 150;
                }
            }
        }
    }

    fn node(&self, share: u16, path: Vec<usize>, shown: &dyn Fn(Section) -> bool) -> Option<Node> {
        let children = |parts: &[Part]| -> Vec<Node> {
            let child = |(i, part): (usize, &Part)| {
                let mut path = path.clone();
                path.push(i);
                let node = part.pane.node(part.share, path, shown)?;
                Some(Node { size: part.size.map(f32::from), ..node })
            };
            parts.iter().enumerate().filter_map(child).collect()
        };
        let kind = match self {
            Self::One(section) => shown(*section).then_some(Kind::One(*section))?,
            Self::Row(parts) => Kind::Row(Some(children(parts)).filter(|c| !c.is_empty())?),
            Self::Column(parts) => Kind::Column(Some(children(parts)).filter(|c| !c.is_empty())?),
        };
        // A space gets its size before the others share the rest.
        let share = space(&kind).map_or(f32::from(share.max(1)), |part| 1e7 * part);
        Some(Node { share, size: None, path, kind })
    }

    /// Gives every section `shown` its place in `rect`, `gap` between them;
    /// `mirror`: left for right.
    pub fn place(
        &self,
        rect: Rect,
        gap: f32,
        mirror: bool,
        needs: &dyn Needs,
        shown: &dyn Fn(Section) -> bool,
    ) -> Placed {
        let mut placed = Placed::default();
        let solver = Solver { gap, mirror, needs };
        let without = |out: &[Section]| self.node(SHARE, Vec::new(), &|s| shown(s) && !out.contains(&s));
        let fits = |node: &Option<Node>| {
            node.as_ref().is_none_or(|node| {
                solver.width(node).0 <= rect.width() + 0.5
                    && solver.height(node, rect.width())[0] <= rect.height() + 0.5
            })
        };
        let mut node = without(&[]);
        // The least important ones go until the rest fits; then those come
        // back that weren't in the way.
        let mut out: Vec<Section> = Vec::new();
        let (first, rest): (Vec<_>, Vec<_>) = LEFT_OUT.into_iter().partition(|s| needs.goes_first(*s));
        for section in first.into_iter().chain(rest) {
            if fits(&node) {
                break;
            }
            out.push(section);
            node = without(&out);
        }
        for section in out.clone().into_iter().rev().filter(|s| !needs.goes_first(*s)) {
            let less: Vec<Section> = out.iter().copied().filter(|s| *s != section).collect();
            let more = without(&less);
            if fits(&more) {
                (out, node) = (less, more);
            }
        }
        if let Some(node) = &node {
            solver.place(node, rect, false, &mut placed);
        }
        let sections = self.sections();
        placed.left_out = out.into_iter().filter(|s| shown(*s) && sections.contains(s)).collect();
        placed
    }

    /// Whether `section`, or a pane it is in, was given a size.
    pub fn is_sized(&self, section: Section) -> bool {
        match self {
            Self::One(_) => false,
            Self::Row(parts) | Self::Column(parts) => parts.iter().any(|part| {
                part.pane.sections().contains(&section) && (part.size.is_some() || part.pane.is_sized(section))
            }),
        }
    }

    /// How high it usually is at this width.
    pub fn usual_height(&self, width: f32, gap: f32, needs: &dyn Needs, shown: &dyn Fn(Section) -> bool) -> f32 {
        let solver = Solver { gap, mirror: false, needs };
        self.node(SHARE, Vec::new(), shown).map_or(0.0, |node| solver.height(&node, width)[1])
    }
}

/// Parts of a row that joins the row it is in: they share what it had.
fn within(parts: Vec<Part>, share: u16) -> impl Iterator<Item = Part> {
    let all: u32 = parts.iter().map(|p| u32::from(p.share)).sum::<u32>().max(1);
    parts.into_iter().map(move |part| {
        let share = u32::from(part.share) * u32::from(share) / all;
        Part { share: share.clamp(1, 60_000) as u16, size: part.size, pane: part.pane }
    })
}

impl From<Pane> for Part {
    fn from(pane: Pane) -> Self {
        Self { share: SHARE, size: None, pane }
    }
}

impl From<Section> for Pane {
    fn from(section: Section) -> Self {
        Self::One(section)
    }
}

struct Solver<'a> {
    gap: f32,
    mirror: bool,
    needs: &'a dyn Needs,
}

/// Notes the sections of a pane that was dragged to its size.
fn note_sized(node: &Node, across: bool, placed: &mut Placed) {
    fn all(node: &Node, out: &mut Vec<Section>) {
        match &node.kind {
            Kind::One(section) => out.push(*section),
            Kind::Row(children) | Kind::Column(children) => children.iter().for_each(|c| all(c, out)),
        }
    }
    if node.size.is_some() {
        let mut sections = Vec::new();
        all(node, &mut sections);
        placed.sized.extend(sections.into_iter().map(|s| (s, across)));
    }
}

/// How much of its row or column an empty space takes.
fn space(kind: &Kind) -> Option<f32> {
    match kind {
        Kind::One(Section::Space(_, part)) => Some(f32::from(*part) / 1000.0),
        _ => None,
    }
}

/// How much longer a row or column is for the spaces in it: in all, and at
/// the least.
fn stretched(children: &[Node]) -> (f32, f32) {
    let spaces: Vec<f32> = children.iter().filter_map(|c| space(&c.kind)).collect();
    let part = spaces.iter().sum::<f32>().min(0.9);
    (1.0 / (1.0 - part), LEAST_SPACE * spaces.len() as f32)
}

impl Solver<'_> {
    fn gaps(&self, children: &[Node]) -> f32 {
        self.gap * (children.len() as f32 - 1.0)
    }

    /// The width of a pane in a row: as dragged, if it was.
    fn in_row(&self, node: &Node) -> (f32, f32) {
        let (min, max) = self.width(node);
        (min, node.size.map_or(max, |size| size.max(min)))
    }

    /// The height of a pane in a column.
    fn in_column(&self, node: &Node, width: f32) -> [f32; 3] {
        let [min, usual, max] = self.height(node, width);
        match node.size.map(|size| size.max(min)) {
            Some(size) => [min, size, size],
            None => [min, usual, max],
        }
    }

    fn width(&self, node: &Node) -> (f32, f32) {
        match &node.kind {
            Kind::One(section) => self.needs.width(*section),
            Kind::Row(children) => {
                let gaps = self.gaps(children);
                let of = children.iter().filter(|c| space(&c.kind).is_none()).map(|c| self.in_row(c));
                let (min, max) = of.fold((gaps, gaps), |sum, w| (sum.0 + w.0, sum.1 + w.1));
                let (by, least) = stretched(children);
                (min + least, max * by)
            }
            // (A space is as wide or high as asked only along its row or column.)
            Kind::Column(children) => children
                .iter()
                .filter(|c| space(&c.kind).is_none())
                .map(|c| self.width(c))
                .fold((0.0, 0.0), |most: (f32, f32), w| (most.0.max(w.0), most.1.max(w.1))),
        }
    }

    fn widths(&self, children: &[Node], width: f32) -> Vec<f32> {
        let rooms = self.across(children, width);
        share_out(width - self.gaps(children), &rooms, true, self.needs.fills())
    }

    fn across(&self, children: &[Node], width: f32) -> Vec<Room> {
        children
            .iter()
            .map(|c| {
                if let Some(part) = space(&c.kind) {
                    return Room::space(c.share, width * part);
                }
                let (min, max) = self.in_row(c);
                Room::of(c, min, max, self.grows(c, true))
            })
            .collect()
    }

    fn height(&self, node: &Node, width: f32) -> [f32; 3] {
        match &node.kind {
            Kind::One(section) => self.needs.height(*section, width),
            Kind::Row(children) => children
                .iter()
                .zip(self.widths(children, width))
                .filter(|(c, _)| space(&c.kind).is_none())
                .map(|(c, w)| self.height(c, w))
                .fold([0.0; 3], |most, h| std::array::from_fn(|i| f32::max(most[i], h[i]))),
            Kind::Column(children) => {
                let of = children.iter().filter(|c| space(&c.kind).is_none());
                let [min, usual, max] = of
                    .map(|c| self.in_column(c, width))
                    .fold([self.gaps(children); 3], |sum, h| std::array::from_fn(|i| sum[i] + h[i]));
                let (by, least) = stretched(children);
                [min + least, usual * by, max * by]
            }
        }
    }

    fn grows(&self, node: &Node, across: bool) -> bool {
        match &node.kind {
            Kind::One(Section::Space(..)) => false,
            Kind::One(section) => self.needs.grows(*section, across),
            Kind::Row(children) | Kind::Column(children) => children.iter().any(|c| self.grows(c, across)),
        }
    }

    /// `all`: the whole height is used, as something beside it is as high.
    fn place(&self, node: &Node, rect: Rect, all: bool, placed: &mut Placed) {
        match &node.kind {
            Kind::One(section) => placed.sections.push((*section, rect)),
            Kind::Row(children) => {
                let sizes = self.widths(children, rect.width());
                let rooms = self.across(children, rect.width());
                let mut order: Vec<usize> = (0..children.len()).collect();
                if self.mirror {
                    order.reverse();
                }
                // Room left over is on the outside, mirrored too.
                let used = sizes.iter().sum::<f32>() + self.gaps(children);
                let mut x = rect.left() + if self.mirror { (rect.width() - used).max(0.0) } else { 0.0 };
                for (k, &i) in order.iter().enumerate() {
                    let cell = Rect::from_min_max(
                        pos2(x, rect.top()),
                        pos2(x + sizes[i], rect.bottom()),
                    );
                    note_sized(&children[i], true, placed);
                    self.place(&children[i], cell, true, placed);
                    x += sizes[i];
                    if let Some(&next) = order.get(k + 1) {
                        let line = Rect::from_min_max(
                            pos2(x, rect.top()),
                            pos2(x + self.gap, rect.bottom()),
                        );
                        self.divide(node, children, (i, next), &order, (&sizes, &rooms), rect.width(), line, placed);
                    }
                    x += self.gap;
                }
            }
            Kind::Column(children) => {
                let each: Vec<Room> = children
                    .iter()
                    .map(|c| {
                        if let Some(part) = space(&c.kind) {
                            return Room::space(c.share, rect.height() * part);
                        }
                        let [min, _, max] = self.in_column(c, rect.width());
                        Room::of(c, min, max, self.grows(c, false))
                    })
                    .collect();
                let sizes = share_out(rect.height() - self.gaps(children), &each, all, self.needs.fills());
                let order: Vec<usize> = (0..children.len()).collect();
                let mut y = rect.top();
                for (i, child) in children.iter().enumerate() {
                    let cell = Rect::from_min_max(
                        pos2(rect.left(), y),
                        pos2(rect.right(), y + sizes[i]),
                    );
                    note_sized(child, false, placed);
                    self.place(child, cell, all || child.size.is_some(), placed);
                    y += sizes[i];
                    if i + 1 < children.len() {
                        let line = Rect::from_min_max(
                            pos2(rect.left(), y),
                            pos2(rect.right(), y + self.gap),
                        );
                        self.divide(node, children, (i, i + 1), &order, (&sizes, &each), rect.height(), line, placed);
                    }
                    y += self.gap;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn divide(
        &self,
        node: &Node,
        children: &[Node],
        (a, b): (usize, usize),
        order: &[usize],
        (sizes, rooms): (&[f32], &[Room]),
        along: f32,
        rect: Rect,
        placed: &mut Placed,
    ) {
        let upright = matches!(node.kind, Kind::Row(_));
        let used = sizes.iter().sum::<f32>() + self.gaps(children);
        let slack: f32 = sizes.iter().zip(rooms).map(|(size, room)| (size - room.min).max(0.0)).sum();
        let side = |i: usize| {
            let Room { min, max, grows, .. } = rooms[i];
            Side { size: sizes[i], min, max, grows }
        };
        let last = |n: &Node| n.path.last().copied().unwrap_or(0);
        let is_space = |i: usize| space(&children[i].kind).is_some();
        // Nothing else takes what is left: the spaces do.
        let loose = !children.iter().any(|c| self.grows(c, upright));
        let at = order.iter().position(|&i| i == b).unwrap_or(0);
        let mut beside = [None, None];
        if is_space(a) || is_space(b) {
            let (before, after) = order.split_at(at);
            beside = [before.iter().rev().find(|&&i| is_space(i)), after.iter().find(|&&i| is_space(i))]
                .map(|i| i.copied());
            if !loose || beside.iter().any(Option::is_none) {
                beside = [Some(a).filter(|&i| is_space(i)), Some(b).filter(|&i| is_space(i))];
            }
        }
        let spaces = (0..children.len()).filter(|&i| is_space(i));
        placed.dividers.push(Divider {
            along,
            sides: [side(a), side(b)],
            growers: rooms.iter().filter(|r| r.grows).count(),
            blank: along - used,
            absorbs: rooms[..a.min(b)].iter().any(|r| !r.space && !r.sized),
            moves: slack + along - used > 1.0,
            spaces: spaces.map(|i| (last(&children[i]), sizes[i])).collect(),
            beside: beside.map(|i| i.map(|i| last(&children[i]))),
            path: node.path.clone(),
            between: [last(&children[a]), last(&children[b])],
            rect,
            upright,
        });
    }
}

struct Room {
    share: f32,
    min: f32,
    max: f32,
    grows: bool,
    space: bool,
    /// Dragged to its size.
    sized: bool,
}

impl Room {
    fn of(node: &Node, min: f32, max: f32, grows: bool) -> Self {
        let sized = node.size.is_some();
        let share = if sized { 1e7 } else { node.share };
        Self { share, min, max, grows: grows && !sized, space: false, sized }
    }

    fn space(share: f32, size: f32) -> Self {
        Self { share, min: LEAST_SPACE, max: size.max(LEAST_SPACE), grows: false, space: true, sized: false }
    }
}

/// Shares `room` out: to each what it needs, the rest by their shares, none
/// more than its most. What nobody has use for goes to the ones that grow
/// (`all`), or stays free.
fn share_out(room: f32, each: &[Room], all: bool, fills: bool) -> Vec<f32> {
    let least: f32 = each.iter().map(|r| r.min).sum();
    if least >= room {
        // Too tight: all a little less than they need.
        let part = (room / least.max(1.0)).max(0.0);
        return each.iter().map(|r| r.min * part).collect();
    }
    let mut sizes: Vec<f32> = each.iter().map(|r| r.min).collect();
    let mut open: Vec<usize> = (0..each.len()).collect();
    let mut free = room - least;
    while free > 0.01 && !open.is_empty() {
        let shares: f32 = open.iter().map(|&i| each[i].share).sum();
        let full: Vec<usize> = open
            .iter()
            .copied()
            .filter(|&i| each[i].min + free * each[i].share / shares > each[i].max)
            .collect();
        if full.is_empty() {
            for &i in &open {
                sizes[i] = each[i].min + free * each[i].share / shares;
            }
            return sizes;
        }
        for i in full {
            sizes[i] = each[i].max.max(each[i].min);
            free -= sizes[i] - each[i].min;
            open.retain(|&o| o != i);
        }
    }
    let mut growing: Vec<usize> = (0..each.len()).filter(|&i| each[i].grows).collect();
    // Two spaces or more share it, so that what is between them stays there;
    // a single one keeps the size it was given.
    let spaces: Vec<usize> = (0..each.len()).filter(|&i| each[i].space).collect();
    if growing.is_empty() && spaces.len() > 1 {
        growing = spaces;
    }
    if growing.is_empty() && fills {
        growing = (0..each.len()).filter(|&i| !each[i].space && !each[i].sized).collect();
    }
    if all && free > 0.01 && !growing.is_empty() {
        let shares: f32 = growing.iter().map(|&i| each[i].share).sum();
        for i in growing {
            sizes[i] += free * each[i].share / shares;
        }
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::vec2;
    use Section as S;

    struct Plain;

    impl Needs for Plain {
        fn width(&self, section: Section) -> (f32, f32) {
            if section == S::Fader { (15.0, 40.0) } else { (100.0, f32::INFINITY) }
        }
        fn height(&self, section: Section, _: f32) -> [f32; 3] {
            if section == S::Track { [20.0, 40.0, 40.0] } else { [50.0, 80.0, 200.0] }
        }
        fn grows(&self, section: Section, _: bool) -> bool {
            !matches!(section, S::Fader | S::Track)
        }
    }

    fn deck() -> Pane {
        Pane::column([
            S::Track.into(),
            Pane::row([S::Fader.into(), S::Pads.into(), S::Tempo.into()]),
            Pane::row([S::Loop.into(), S::Memory.into()]),
        ])
    }

    fn place(pane: &Pane, width: f32, height: f32, mirror: bool) -> Placed {
        let rect = Rect::from_min_size(pos2(5.0, 5.0), vec2(width, height));
        pane.place(rect, 8.0, mirror, &Plain, &|_| true)
    }

    fn at(placed: &Placed, section: Section) -> Rect {
        placed.sections.iter().find(|(s, _)| *s == section).unwrap().1
    }

    /// In any window: nothing overlaps, nothing sticks out, and what is not
    /// drawn is said to be left out.
    #[test]
    fn fits_any_size() {
        let mut pane = deck();
        pane.insert(S::Jump, S::Pads, Edge::Bottom);
        pane.insert_outside(S::Key, Edge::Left);
        for width in (120..1500).step_by(37) {
            for height in (60..900).step_by(41) {
                let placed = place(&pane, width as f32, height as f32, width % 2 == 0);
                let whole = Rect::from_min_size(pos2(5.0, 5.0), vec2(width as f32, height as f32));
                assert_eq!(placed.sections.len() + placed.left_out.len(), 8);
                for (i, (a, rect)) in placed.sections.iter().enumerate() {
                    assert!(whole.expand(0.1).contains_rect(*rect), "{a:?} in {width}x{height}");
                    for (b, other) in &placed.sections[i + 1..] {
                        let both = rect.shrink(0.1).intersect(other.shrink(0.1));
                        assert!(!both.is_positive(), "{a:?} on {b:?} in {width}x{height}");
                    }
                }
            }
        }
    }

    /// Every line that shows a grip follows the pointer both ways, whatever
    /// is beside it, also past a section's usual size.
    #[test]
    fn every_line_moves() {
        let height = |d: &Divider| if d.upright { d.rect.left() } else { d.rect.top() };
        for mirror in [false, true] {
            for n in 0..place(&deck(), 700.0, 600.0, mirror).dividers.len() {
                for delta in [-2.0, 2.0] {
                    let mut pane = deck();
                    let start = place(&pane, 700.0, 600.0, mirror).dividers[n].clone();
                    assert!(start.moves);
                    for _ in 0..4 {
                        let line = place(&pane, 700.0, 600.0, mirror).dividers[n].clone();
                        pane.drag(&line, delta);
                    }
                    let end = place(&pane, 700.0, 600.0, mirror).dividers[n].clone();
                    let moved = height(&end) - height(&start);
                    assert!((moved - 4.0 * delta).abs() < 1.5, "line {n} by {moved}, not {delta} x 4");
                    pane.reset(&end);
                    let back = height(&place(&pane, 700.0, 600.0, mirror).dividers[n]);
                    assert!((back - height(&start)).abs() < 1.0);
                }
            }
        }
    }

    /// What stands between two empty spaces stays in the middle in any
    /// window, and moves with their lines.
    #[test]
    fn spaces_keep_apart() {
        let row = |a, b| {
            let one = |s: S| Part::from(Pane::from(s));
            Pane::Row(vec![one(S::Space(0, a)), one(S::Fader), one(S::Space(1, b))])
        };
        for mirror in [false, true] {
            let mut pane = row(200, 200);
            for width in [200.0, 500.0, 900.0] {
                let fader = at(&place(&pane, width, 200.0, mirror), S::Fader);
                assert!((fader.center().x - 5.0 - width / 2.0).abs() < 0.1);
            }
            for _ in 0..3 {
                let before = place(&pane, 500.0, 200.0, mirror);
                let fader = at(&before, S::Fader);
                pane.drag(&before.dividers[1], 30.0);
                let moved = at(&place(&pane, 500.0, 200.0, mirror), S::Fader);
                assert!((moved.left() - fader.left() - 30.0).abs() < 1.5);
                assert!((moved.width() - fader.width()).abs() < 0.1);
            }
            let text = toml::to_string(&pane).unwrap();
            assert_eq!(toml::from_str::<Pane>(&text).unwrap(), pane);
        }
        // A single one is as large as asked, and its line changes it.
        let mut pane = Pane::row([S::Space(0, 100).into(), S::Fader.into()]);
        let before = place(&pane, 500.0, 200.0, false);
        assert!((at(&before, S::Fader).left() - 5.0 - 58.0).abs() < 0.5);
        pane.drag(&before.dividers[0], 30.0);
        let fader = at(&place(&pane, 500.0, 200.0, false), S::Fader);
        assert!((fader.left() - 5.0 - 88.0).abs() < 1.0);
        // Down too, beside one that takes the rest.
        let mut pane = deck();
        pane.insert(S::Space(0, 100), S::Track, Edge::Bottom);
        let placed = place(&pane, 700.0, 500.0, false);
        assert!((at(&placed, S::Space(0, 100)).height() - 50.0).abs() < 0.5);
    }

    #[test]
    fn a_row_is_filled_and_mirrored() {
        let left = place(&deck(), 600.0, 400.0, false);
        let right = place(&deck(), 600.0, 400.0, true);
        assert_eq!(at(&left, S::Fader).left(), 5.0);
        assert_eq!(at(&left, S::Fader).width(), 40.0);
        assert!((at(&left, S::Tempo).right() - 605.0).abs() < 0.1);
        assert!((at(&right, S::Fader).right() - 605.0).abs() < 0.1);
        assert_eq!(at(&right, S::Tempo).left(), 5.0);
        assert_eq!(at(&left, S::Track).height(), 40.0);
    }

    #[test]
    fn the_least_important_go_first() {
        // Room for the track, the pads and one more row no longer.
        let placed = place(&deck(), 600.0, 100.0, false);
        assert_eq!(placed.left_out, [S::Memory, S::Loop]);
        assert!(placed.sections.iter().any(|(s, _)| *s == S::Pads));
        assert!(!placed.sections.iter().any(|(s, _)| *s == S::Loop));
    }

    /// The line goes where the pointer does, also on a mirrored deck.
    #[test]
    fn dividers_follow_the_pointer() {
        for mirror in [false, true] {
            let mut pane = deck();
            for _ in 0..3 {
                let placed = place(&pane, 600.0, 400.0, mirror);
                let (pads, tempo) = (at(&placed, S::Pads), at(&placed, S::Tempo));
                let line = placed.dividers.iter().find(|d| {
                    d.upright && d.rect.left() >= pads.right().min(tempo.right()) - 0.1
                        && d.rect.right() <= pads.left().max(tempo.left()) + 0.1
                });
                let line = line.unwrap().clone();
                pane.drag(&line, 25.0);
                let after = place(&pane, 600.0, 400.0, mirror);
                let moved = after.dividers.iter().find(|d| d.path == line.path && d.between == line.between);
                assert!((moved.unwrap().rect.left() - line.rect.left() - 25.0).abs() < 1.0);
            }
        }
    }

    #[test]
    fn sections_move() {
        let mut pane = deck();
        pane.insert(S::Memory, S::Pads, Edge::Bottom);
        // The row it left has only LOOP: no row any more.
        assert_eq!(
            pane,
            Pane::Column(vec![
                Pane::One(S::Track).into(),
                Pane::Row(vec![
                    Pane::One(S::Fader).into(),
                    Pane::Column(vec![Pane::One(S::Pads).into(), Pane::One(S::Memory).into()]).into(),
                    Pane::One(S::Tempo).into(),
                ])
                .into(),
                Pane::One(S::Loop).into(),
            ])
        );
        let all = pane.sections().len();
        pane.insert(S::Loop, S::Loop, Edge::Left);
        pane.insert(S::Tempo, S::Fader, Edge::Left);
        pane.insert_outside(S::Track, Edge::Bottom);
        assert_eq!(pane.sections().len(), all);
        assert_eq!(pane.sections().last(), Some(&S::Track));
        let text = toml::to_string(&pane).unwrap();
        assert_eq!(toml::from_str::<Pane>(&text).unwrap(), pane);
    }
}
