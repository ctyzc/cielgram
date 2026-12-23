//! Галочки у своих сообщений, как в Telegram: одна — отправлено, две — прочитано.
//! Рисуются линиями, поэтому тонкие и ровные при любом размере шрифта.

use gpui_kit::*;

use crate::theme::c;

/// Высота и ширины рисунка в условных точках.
const HEIGHT: f32 = 10.0;
const ONE: f32 = 12.0;
const TWO: f32 = 16.5;

/// Ломаные одной и двух галочек. У второй короткий хвостик упирается в первую, как в Telegram.
fn strokes(read: bool) -> Vec<[(f32, f32); 3]> {
    let mut out = vec![[(1.0, 5.3), (4.0, 8.3), (11.0, 1.3)]];
    if read {
        out.push([(7.3, 7.4), (8.2, 8.3), (15.2, 1.3)]);
    }
    out
}

/// `sent` — цвет одной галочки, `seen` — двух. Поверх фото обе белые.
pub(super) fn ticks(read: bool, sent: u32, seen: u32) -> impl IntoElement {
    let color = if read { seen } else { sent };
    let width = if read { TWO } else { ONE };
    // Один пункт рисунка — 1/16 размера шрифта.
    let unit = 1.0 / 16.0;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let k = bounds.size.height / px(HEIGHT);
            for line in strokes(read) {
                let at = |(x, y): (f32, f32)| bounds.origin + point(px(x * k), px(y * k));
                let mut path = PathBuilder::stroke(px(1.15 * k));
                path.move_to(at(line[0]));
                path.line_to(at(line[1]));
                path.line_to(at(line[2]));
                if let Ok(path) = path.build() {
                    window.paint_path(path, c(color));
                }
            }
        },
    )
    .flex_none()
    .w(rems(width * unit))
    .h(rems(HEIGHT * unit))
}

#[cfg(test)]
mod tests {
    use super::{HEIGHT, ONE, TWO, strokes};

    #[test]
    fn one_tick_for_sent_two_for_read() {
        assert_eq!((strokes(false).len(), strokes(true).len()), (1, 2));
        for (read, width) in [(false, ONE), (true, TWO)] {
            assert!(strokes(read).iter().flatten().all(|(x, y)| (0.0..=width).contains(x) && (0.0..=HEIGHT).contains(y)));
        }
    }
}
