//! Small pictures for the choices in the Controller window: which fader of
//! which controller works which one on screen, and whose half of the
//! library is whose. Sketches, not any one controller.

use crate::gui::epaint::CubicBezierShape;
use crate::gui::{
    Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, Write as _, pos2, vec2,
};
use crate::lang::{Text, keep};

/// A choice's card: the picture, with its name below.
const CARD: Vec2 = vec2(264.0, 196.0);
const NAME: f32 = 22.0;

/// What a card shows.
pub(super) struct Setup {
    /// The channels on screen, left to right (decks from 0).
    pub channels: Vec<usize>,
    /// The controllers, left to right.
    pub controllers: Vec<Sketch>,
    pub crossfader: bool,
}

/// A controller: its channel faders from left to right, each with the deck
/// it works (`None`: it does nothing).
pub(super) struct Sketch {
    pub name: Text,
    pub faders: Vec<Option<usize>>,
}

/// What a controller's channel faders work, in the order they are on it
/// (`physical`: its own channels from left to right, from 0): all their own
/// channel, or for one of two DJs the first two that DJ's `decks`.
pub(super) fn faders(physical: &[usize], decks: Option<[usize; 2]>) -> Vec<Option<usize>> {
    let works = |&channel: &usize| match decks {
        Some(decks) => decks.get(channel).copied(),
        None => Some(channel),
    };
    physical.iter().map(works).collect()
}

/// The colors a picture is drawn with.
struct Ink {
    face: Color32,
    body: Color32,
    line: Color32,
    weak: Color32,
}

/// A card to click, with its frame; the picture goes in the rect returned.
fn card(ui: &mut Ui, size: Vec2, name: &Text, chosen: bool) -> (Rect, Response, Ink) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let dark = ui.visuals().dark_mode;
    let shade = |on_dark, on_light| crate::skin::gray(if dark { on_dark } else { on_light });
    let ink = Ink {
        face: shade(20, 240),
        body: shade(44, 212),
        line: shade(95, 150),
        weak: shade(70, 185),
    };
    let edge = match (chosen, response.hovered()) {
        (true, _) => Stroke::new(2.5_f32, crate::skin::accent()),
        (false, true) => Stroke::new(1.5_f32, shade(140, 110)),
        _ => Stroke::new(1.0_f32, shade(60, 175)),
    };
    ui.painter().rect(rect.shrink(1.5), crate::skin::corner(5.0), ink.face, edge, StrokeKind::Middle);
    let color = if chosen { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
    ui.painter().write(
        pos2(rect.center().x, rect.bottom() - 6.0),
        Align2::CENTER_BOTTOM,
        name.clone(),
        FontId::proportional(13.0),
        color,
    );
    let mut inside = rect.shrink(9.0);
    inside.max.y = rect.bottom() - NAME;
    (inside, response.on_hover_cursor(CursorIcon::PointingHand), ink)
}

/// A fader: its slot with the cap, in the deck's color when it does
/// something.
fn fader(painter: &Painter, center: Pos2, height: f32, color: Color32, ink: &Ink) {
    let half = height / 2.0;
    let slot = [center - vec2(0.0, half), center + vec2(0.0, half)];
    painter.line_segment(slot, Stroke::new(1.5_f32, ink.line));
    let cap = Rect::from_center_size(center - vec2(0.0, half * 0.3), vec2(8.0, 4.0));
    painter.rect_filled(cap, 1.0, color);
}

fn number(painter: &Painter, at: Pos2, deck: usize, size: f32, color: Color32) {
    painter.write(at, Align2::CENTER_CENTER, keep!("{}", deck + 1), FontId::proportional(size), color);
}

/// A card with the screen on top, the controllers below it, and a line from
/// each fader to the one it moves.
pub(super) fn setup_card(ui: &mut Ui, setup: &Setup, name: &Text, chosen: bool) -> Response {
    let (area, response, ink) = card(ui, CARD, name, chosen);
    let painter = ui.painter();
    let round = crate::skin::corner(3.0);

    // The screen: decks at the sides, the mixer between them.
    let screen = Rect::from_min_size(area.min, vec2(area.width(), 72.0));
    painter.rect(screen, round, ink.body, Stroke::new(1.0_f32, ink.line), StrokeKind::Inside);
    let gap = 16.0;
    let mixer = vec2(gap * setup.channels.len() as f32 + 8.0, screen.height() - 8.0);
    let mixer = Rect::from_center_size(screen.center(), mixer);
    painter.rect_filled(mixer, round, ink.face);
    // Decks 1 and 3 are on the left, 2 and 4 on the right.
    let rows = setup.channels.len().div_ceil(2).max(1) as f32;
    for &deck in &setup.channels {
        let side = if deck % 2 == 0 {
            Rect::from_min_max(screen.min, pos2(mixer.left(), screen.bottom()))
        } else {
            Rect::from_min_max(pos2(mixer.right(), screen.top()), screen.max)
        };
        let side = side.shrink(4.0);
        let row = if rows > 1.0 { (deck / 2) as f32 } else { 0.0 };
        let height = side.height() / rows;
        let tile = Rect::from_min_size(side.min + vec2(0.0, row * height), vec2(side.width(), height));
        let tile = if rows > 1.0 { tile.shrink2(vec2(0.0, 1.5)) } else { tile };
        let color = crate::skin::deck(deck);
        let edge = Stroke::new(1.0_f32, color);
        painter.rect(tile, round, color.gamma_multiply(0.25), edge, StrokeKind::Inside);
        number(painter, tile.center(), deck, 15.0, color);
    }
    let on_screen = |deck: usize| {
        let place = setup.channels.iter().position(|&d| d == deck)?;
        let x = mixer.left() + 4.0 + gap * (place as f32 + 0.5);
        Some(pos2(x, mixer.center().y + 5.0))
    };
    for &deck in &setup.channels {
        let Some(at) = on_screen(deck) else { continue };
        let color = crate::skin::deck(deck);
        fader(painter, at, 36.0, color, &ink);
        number(painter, at - vec2(0.0, 27.0), deck, 10.0, color);
    }

    // The controllers.
    let count = setup.controllers.len().max(1) as f32;
    let width = ((area.width() - 10.0 * (count - 1.0)) / count).min(150.0);
    let all = width * count + 10.0 * (count - 1.0);
    let top = area.bottom() - 62.0;
    for (i, controller) in setup.controllers.iter().enumerate() {
        let left = area.center().x - all / 2.0 + i as f32 * (width + 10.0);
        let body = Rect::from_min_max(pos2(left, top), pos2(left + width, area.bottom()));
        painter.rect(body, round, ink.body, Stroke::new(1.0_f32, ink.line), StrokeKind::Inside);
        for side in [-1.0, 1.0] {
            let wheel = pos2(body.center().x + side * (body.width() / 2.0 - 19.0), body.top() + 24.0);
            painter.circle(wheel, 14.0, ink.face, Stroke::new(1.0_f32, ink.line));
        }
        painter.write(
            pos2(body.left() + 5.0, body.bottom() - 3.0),
            Align2::LEFT_BOTTOM,
            controller.name.clone(),
            FontId::proportional(10.0),
            ink.line,
        );
        let faders = controller.faders.len() as f32;
        // Four have to fit between the wheels too.
        let apart = if faders > 2.0 { 11.0 } else { 15.0 };
        for (n, works) in controller.faders.iter().enumerate() {
            let x = body.center().x + (n as f32 - (faders - 1.0) / 2.0) * apart;
            let at = pos2(x, body.top() + 24.0);
            let target = works.and_then(|deck| Some((deck, on_screen(deck)?)));
            let Some((deck, to)) = target else {
                fader(painter, at, 26.0, ink.weak, &ink);
                continue;
            };
            let color = crate::skin::deck(deck);
            fader(painter, at, 26.0, color, &ink);
            // Out of the top of this one, into the bottom of that one.
            let (from, to) = (at - vec2(0.0, 14.0), to + vec2(0.0, 20.0));
            let bend = vec2(0.0, (from.y - to.y) * 0.55);
            let points = [from, from - bend, to + bend, to];
            painter.add(Shape::CubicBezier(CubicBezierShape::from_points_stroke(
                points,
                false,
                Color32::TRANSPARENT,
                Stroke::new(1.5_f32, color),
            )));
            painter.circle_filled(to, 2.5, color);
        }
        crossfader(painter, pos2(body.center().x, body.bottom() - 11.0), setup.crossfader, &ink);
    }
    response
}

/// The crossfader of a controller, crossed out when it does nothing.
fn crossfader(painter: &Painter, center: Pos2, works: bool, ink: &Ink) {
    let along = vec2(15.0, 0.0);
    let color = if works { ink.line } else { ink.weak };
    painter.line_segment([center - along, center + along], Stroke::new(1.5_f32, color));
    painter.rect_filled(Rect::from_center_size(center, vec2(4.0, 8.0)), 1.0, color);
    if !works {
        let red = Stroke::new(1.5_f32, super::WARN);
        painter.line_segment([center + vec2(-7.0, -6.0), center + vec2(7.0, 6.0)], red);
        painter.line_segment([center + vec2(-7.0, 6.0), center + vec2(7.0, -6.0)], red);
    }
}

/// A card with the library's halves below the decks, one of them lit.
pub(super) fn library_card(ui: &mut Ui, half: usize, name: &Text, chosen: bool) -> Response {
    let (area, response, ink) = card(ui, vec2(112.0, 74.0), name, chosen);
    let painter = ui.painter();
    let round = crate::skin::corner(2.0);
    painter.rect(area, round, ink.body, Stroke::new(1.0_f32, ink.line), StrokeKind::Inside);
    let inside = area.shrink(3.0);
    let decks = Rect::from_min_size(inside.min, vec2(inside.width(), 13.0));
    painter.rect_filled(decks, round, ink.face);
    let width = (inside.width() - 3.0) / 2.0;
    for n in 0..2 {
        let left = inside.left() + n as f32 * (width + 3.0);
        let list = Rect::from_min_max(pos2(left, decks.bottom() + 3.0), pos2(left + width, inside.bottom()));
        let (fill, line) =
            if n == half { (crate::skin::accent(), Color32::WHITE) } else { (ink.face, ink.weak) };
        painter.rect_filled(list, round, fill);
        for row in 0..3 {
            let y = list.top() + 5.0 + row as f32 * 5.0;
            if y < list.bottom() - 1.0 {
                let ends = [pos2(list.left() + 4.0, y), pos2(list.right() - 4.0, y)];
                painter.line_segment(ends, Stroke::new(1.0_f32, line.gamma_multiply(0.8)));
            }
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::faders;

    #[test]
    fn faders_work_the_decks_they_do_on_the_controller() {
        // One DJ: each its own channel, in the controller's order.
        assert_eq!(faders(&[0, 1], None), [Some(0), Some(1)]);
        assert_eq!(faders(&[2, 0, 1, 3], None), [Some(2), Some(0), Some(1), Some(3)]);
        // Two DJs: the second on decks 3 and 4, or 2 and 4.
        assert_eq!(faders(&[0, 1], Some([2, 3])), [Some(2), Some(3)]);
        assert_eq!(faders(&[0, 1], Some([1, 3])), [Some(1), Some(3)]);
        // Of four channels only the first two do anything.
        assert_eq!(faders(&[2, 0, 1, 3], Some([0, 1])), [None, Some(0), Some(1), None]);
    }
}
