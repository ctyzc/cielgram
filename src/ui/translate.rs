//! Перевод под сообщением и выбор языка в настройках.

use crate::lang::tr;
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::Cielgram;
use crate::{
    model::{Cmd, Msg},
    theme::{self, c},
    translate::{LANGUAGES, State, Translations},
};

/// То, что рисуется под текстом: перевод, если его просили, и карточка ссылки.
pub(super) fn under(translations: &Translations, m: &Msg, card: Option<AnyElement>) -> Option<AnyElement> {
    let Some(state) = translations.get(m.chat_id, m.id, &m.text) else { return card };
    let block = div().mt_1().pt_1().border_t_1().border_color(hsla(0., 0., 0.5, 0.4));
    let block = match state {
        State::Waiting => block.text_sm().opacity(0.6).child(tr("Перевожу…", "Translating…")),
        State::Done(text) => block.child(text.clone()),
        State::Refused(why) => block.text_sm().opacity(0.6).child(why.clone()),
    };
    Some(div().child(block).children(card).into_any_element())
}

impl Cielgram {
    /// Подпись пункта меню для этого сообщения.
    pub(super) fn translate_label(&self, m: &Msg) -> &'static str {
        match self.translations.borrow().get(m.chat_id, m.id, &m.text) {
            Some(State::Waiting | State::Done(_)) => tr("Скрыть перевод", "Hide translation"),
            _ => tr("Перевести", "Translate"),
        }
    }

    pub(super) fn translate_click(&mut self, chat: i64, id: i32, text: &str, cx: &mut Context<Self>) {
        if self.translations.borrow_mut().click(chat, id, text) {
            let lang = crate::settings::language();
            let _ = self.tg.cmds.send(Cmd::Translate { chat, id, lang });
        }
        self.refresh_list(false, false, cx);
    }

    pub(super) fn translated(&mut self, chat: i64, id: i32, result: Result<String, String>, cx: &mut Context<Self>) {
        self.translations.borrow_mut().answer(chat, id, result);
        if self.selected == Some(chat) {
            self.refresh_list(false, false, cx);
        }
    }

    pub(super) fn language_setting(&self, cx: &mut Context<Self>) -> Div {
        let chosen = crate::settings::language();
        let pills = LANGUAGES.iter().enumerate().map(|(i, (code, name))| {
            let code = *code;
            div()
                .id(("lang", i))
                .px_2()
                .py_1()
                .rounded(px(theme::R_BUTTON))
                .text_sm()
                .cursor_pointer()
                .text_color(c(theme::FG))
                .when(chosen == code, |d| d.bg(c(theme::DIALOG_ACTIVE)))
                .child(*name)
                .on_click(cx.listener(move |_, _, _, cx| {
                    crate::settings::set_language(code);
                    crate::settings::save();
                    cx.notify();
                }))
        });
        div()
            .px_3()
            .py_2()
            .child(div().text_color(c(theme::FG)).child(tr("Переводить на", "Translate into")))
            .child(div().flex().flex_wrap().gap_1().children(pills.collect::<Vec<_>>()))
    }
}
