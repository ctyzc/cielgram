//! Меню сообщения открывается рядом с пузырём и не закрывает его: у чужого справа, у своего слева.

use std::{cell::RefCell, collections::HashMap};

use gpui_kit::*;

/// Зазор между пузырём и меню и отступ от краёв окна.
const GAP: f32 = 8.;

thread_local! {
    /// Где пузыри оказались на экране: номер сообщения, его границы и очередь отрисовки.
    static BUBBLES: RefCell<(u64, HashMap<i32, (u64, Bounds<Pixels>)>)> = RefCell::default();
}

/// Запоминает границы нарисованного пузыря.
pub(super) fn record(id: i32, bounds: Bounds<Pixels>) {
    BUBBLES.with_borrow_mut(|(turn, map)| {
        *turn += 1;
        map.insert(id, (*turn, bounds));
    });
}

/// Пузырь сообщения, по которому нажали в точке `at`. У альбома нажимают по плитке с другим
/// номером, поэтому тогда берётся последний нарисованный пузырь под курсором.
pub(super) fn find(id: i32, at: Point<Pixels>) -> Option<Bounds<Pixels>> {
    BUBBLES.with_borrow(|(_, map)| {
        map.get(&id)
            .filter(|(_, b)| b.contains(&at))
            .or_else(|| map.values().filter(|(_, b)| b.contains(&at)).max_by_key(|(turn, _)| *turn))
            .map(|(_, b)| *b)
    })
}

/// Где поставить меню: угол, его точка и к какому краю прижимать то, что внутри.
#[derive(Debug, PartialEq)]
pub(super) struct Place {
    pub corner: Anchor,
    pub at: Point<Pixels>,
    /// Прижимать ряд реакций и список к правому краю.
    pub right: bool,
}

/// `size` — сколько займёт меню вместе с реакциями, `view` — окно.
/// Сбоку со «своей» стороны, иначе под или над сообщением, иначе с другой стороны.
pub(super) fn place(bubble: Option<Bounds<Pixels>>, outgoing: bool, cursor: Point<Pixels>, size: Size<Pixels>, view: Size<Pixels>) -> Place {
    let at_cursor = Place { corner: Anchor::TopLeft, at: cursor, right: false };
    let Some(bubble) = bubble else { return at_cursor };
    let gap = px(GAP);
    let left = Place { corner: Anchor::TopRight, at: point(bubble.left() - gap, bubble.top()), right: true };
    let right = Place { corner: Anchor::TopLeft, at: point(bubble.right() + gap, bubble.top()), right: false };
    let fits_left = bubble.left() - gap - size.width >= gap;
    let fits_right = bubble.right() + gap + size.width + gap <= view.width;
    let (own, other, fits_own, fits_other) = if outgoing { (left, right, fits_left, fits_right) } else { (right, left, fits_right, fits_left) };
    if fits_own {
        return own;
    }
    // Широкое сообщение или узкое окно: под ним или над ним, по тому же краю пузыря.
    let x = if outgoing { bubble.right() } else { bubble.left() };
    if bubble.bottom() + gap + size.height + gap <= view.height {
        let corner = if outgoing { Anchor::TopRight } else { Anchor::TopLeft };
        return Place { corner, at: point(x, bubble.bottom() + gap), right: outgoing };
    }
    if bubble.top() - gap - size.height >= gap {
        let corner = if outgoing { Anchor::BottomRight } else { Anchor::BottomLeft };
        return Place { corner, at: point(x, bubble.top() - gap), right: outgoing };
    }
    // Сообщение на весь экран: остаётся другая сторона, а если и там тесно — у курсора.
    if fits_other { other } else { at_cursor }
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{Place, place};
    use gpui_kit::{Anchor, Bounds, Pixels, Size, point, px, size};

    fn bubble(x: f32, y: f32, w: f32, h: f32) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(point(px(x), px(y)), size(px(w), px(h))))
    }

    fn run(b: Option<Bounds<Pixels>>, outgoing: bool) -> Place {
        let view: Size<Pixels> = size(px(1060.), px(720.));
        place(b, outgoing, point(px(500.), px(300.)), size(px(318.), px(400.)), view)
    }

    #[test]
    fn incoming_opens_to_the_right_and_outgoing_to_the_left() {
        assert_eq!(run(bubble(420., 100., 120., 40.), false), Place { corner: Anchor::TopLeft, at: point(px(548.), px(100.)), right: false });
        assert_eq!(run(bubble(900., 100., 120., 40.), true), Place { corner: Anchor::TopRight, at: point(px(892.), px(100.)), right: true });
    }

    #[test]
    fn a_wide_message_gets_the_menu_below_or_above() {
        assert_eq!(run(bubble(420., 100., 520., 60.), false), Place { corner: Anchor::TopLeft, at: point(px(420.), px(168.)), right: false });
        assert_eq!(run(bubble(420., 600., 520., 60.), false), Place { corner: Anchor::BottomLeft, at: point(px(420.), px(592.)), right: false });
    }

    #[test]
    fn a_message_as_tall_as_the_window_uses_the_other_side() {
        assert_eq!(run(bubble(420., 0., 520., 720.), false), Place { corner: Anchor::TopRight, at: point(px(412.), px(0.)), right: true });
        assert_eq!(run(bubble(100., 0., 900., 720.), false), Place { corner: Anchor::TopLeft, at: point(px(500.), px(300.)), right: false });
    }

    #[test]
    fn an_unknown_bubble_keeps_the_menu_at_the_cursor() {
        assert_eq!(run(None, false).at, point(px(500.), px(300.)));
    }
}
