//! Перевод под сообщением и выбор языка в настройках.

use crate::lang::tr;
use gpui_kit::*;

use super::{Cielgram, mac};
use crate::{
    model::{Cmd, Msg},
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

    /// Карточка «Переводить на»: список с галочкой у выбранного.
    pub(super) fn language_setting(&self, cx: &mut Context<Self>) -> AnyElement {
        let chosen = crate::settings::language();
        let rows = LANGUAGES.iter().enumerate().map(|(i, (code, name))| {
            let code = *code;
            mac::check_row(("lang", i), name, chosen == code)
                .on_click(cx.listener(move |_, _, _, cx| {
                    crate::settings::set_language(code);
                    crate::settings::save();
                    cx.notify();
                }))
                .into_any_element()
        });
        mac::card(rows.collect()).into_any_element()
    }
}
