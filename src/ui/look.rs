//! Настройки внешнего вида: язык, размер шрифта, цвет акцента. Шрифт и акцент показаны в «Кастомизации».

use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{Cielgram, mac};
use crate::{
    lang::tr,
    settings,
    theme::{self, c},
};

impl Cielgram {
    pub(super) fn interface_language(&self, cx: &mut Context<Self>) -> AnyElement {
        let languages: Vec<_> = [(false, "Русский"), (true, "English")]
            .into_iter()
            .enumerate()
            .map(|(i, (english, name))| {
                pill(("ui-lang", i), name.to_string(), settings::english() == english).on_click(cx.listener(move |_, _, _, cx| {
                    settings::set_english(english);
                    settings::save();
                    cx.notify();
                }))
            })
            .collect();
        div()
            .px_3()
            .py_2()
            .child(div().child(tr("Язык интерфейса", "Interface language")))
            .child(div().flex().gap_1().children(languages))
            .child(div().text_xs().text_color(c(theme::SUB)).child(tr(
                "Часть надписей сменится после перезапуска.",
                "Some labels change after a restart.",
            )))
            .into_any_element()
    }

    /// Строки карточки: размер шрифта и цвет акцента.
    pub(super) fn text_rows(&self, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let sizes: Vec<_> = settings::FONT_SIZES
            .into_iter()
            .enumerate()
            .map(|(i, size)| {
                let chosen = settings::font_size() == f32::from(size);
                pill(("font", i), size.to_string(), chosen).on_click(cx.listener(move |this, _, window, cx| {
                    settings::set_font_size(size);
                    settings::save();
                    crate::apply_font(cx);
                    window.refresh();
                    // Высоты сообщений изменились.
                    this.refresh_list(false, false, cx);
                    cx.notify();
                }))
            })
            .collect();
        let accents: Vec<_> = theme::ACCENTS
            .into_iter()
            .enumerate()
            .map(|(i, (color, ..))| {
                div()
                    .id(("accent", i))
                    .size(px(24.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(c(color))
                    .border_2()
                    .border_color(c(if usize::from(settings::accent()) == i { 0x7ab3ff } else { theme::PANEL }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        settings::set_accent(i as u8);
                        settings::save();
                        this.refresh_list(false, false, cx);
                        cx.notify();
                    }))
            })
            .collect();
        let row = |title: &str, line: Div| div().px_3().py_2().child(div().child(title.to_string())).child(line).into_any_element();
        [
            row(tr("Размер шрифта", "Font size"), div().flex().flex_wrap().gap_1().children(sizes)),
            row(tr("Цвет акцента", "Accent colour"), div().flex().flex_wrap().gap_2().pt_1().children(accents)),
        ]
    }
}

/// Кнопка выбора одного из вариантов.
fn pill(id: (&'static str, usize), label: String, chosen: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded(px(theme::R_BUTTON))
        .text_sm()
        .cursor_pointer()
        .text_color(c(theme::FG))
        .when(chosen, |d| d.bg(c(theme::DIALOG_ACTIVE)))
        .child(label)
}
