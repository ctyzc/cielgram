//! Экран входа по QR-коду.

use crate::lang::tr;
use gpui_kit::*;

use super::Cielgram;
use crate::model::{Cmd, QrMatrix};
use crate::theme::{self, c};

/// Сторона одной клетки кода.
const CELL: f32 = 7.0;

/// Отрезки тёмных клеток в строке: начало и длина. Так на экране меньше прямоугольников.
fn runs(row: &[bool]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (x, _) in row.iter().enumerate().filter(|(_, dark)| **dark) {
        match out.last_mut() {
            Some((start, len)) if *start + *len == x => *len += 1,
            _ => out.push((x, 1)),
        }
    }
    out
}

fn picture(code: &QrMatrix) -> Div {
    // Белое поле вокруг в четыре клетки: без него сканер код не находит.
    let side = px((code.side + 8) as f32 * CELL);
    let dark = code.dark.chunks(code.side).enumerate().flat_map(|(y, row)| {
        runs(row).into_iter().map(move |(x, len)| {
            div()
                .absolute()
                .left(px((x + 4) as f32 * CELL))
                .top(px((y + 4) as f32 * CELL))
                .w(px(len as f32 * CELL))
                .h(px(CELL))
                .bg(c(0x000000))
        })
    });
    div().relative().size(side).flex_none().rounded(px(theme::R_BOX)).bg(c(0xffffff)).children(dark)
}

impl Cielgram {
    pub(super) fn qr_view(&self, code: &QrMatrix, cx: &mut Context<Self>) -> Div {
        let picture = match code.side {
            0 => div().h(px(200.)).flex().items_center().text_color(c(theme::SUB)).child(tr("Получаем код…", "Getting the code…")),
            _ => picture(code),
        };
        div().size_full().flex().items_center().justify_center().child(
            div()
                .w(px(400.))
                .p_6()
                .gap_4()
                .flex()
                .flex_col()
                .items_center()
                .rounded(px(theme::R_PANEL))
                .bg(c(theme::PANEL))
                .child(div().text_xl().text_color(c(theme::FG)).child(tr("Вход по QR-коду", "Sign in with a QR code")))
                .child(picture)
                .child(div().text_sm().text_color(c(theme::SUB)).child(
                    tr("Откройте Telegram на телефоне: Настройки → Устройства → Подключить устройство, и наведите камеру на код.", "Open Telegram on your phone: Settings → Devices → Link a device, and point the camera at the code."),
                ))
                .children(self.error.as_deref().map(|e| div().text_sm().text_color(c(theme::RED)).child(super::friendly_error(e))))
                .child(self.pill("qr-cancel", tr("Войти по номеру телефона", "Sign in with a phone number"), cx, |this, _, _| {
                    let _ = this.tg.cmds.send(Cmd::QrCancel);
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn neighbouring_cells_join_into_one_run() {
        assert_eq!(runs(&[true, true, false, true, false, true, true, true]), [(0, 2), (3, 1), (5, 3)]);
        assert!(runs(&[false, false]).is_empty());
    }
}
