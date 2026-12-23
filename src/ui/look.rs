//! Настройки внешнего вида: язык, размер шрифта, цвет акцента.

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

    pub(super) fn look_cards(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let line = || div().px_3().py_3().flex().gap_2();
        vec![
            mac::section_title(tr("Размер шрифта", "Font size")).into_any_element(),
            mac::card(vec![line().children(sizes).into_any_element()]).into_any_element(),
            mac::section_title(tr("Цвет акцента", "Accent colour")).into_any_element(),
            mac::card(vec![line().children(accents).into_any_element()]).into_any_element(),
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
