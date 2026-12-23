//! Перевод сообщений самим Telegram: только по клику, текст в другие службы не уходит.

use crate::lang::tr;
use std::collections::HashMap;

/// Языки, на которые можно переводить: код для Telegram и название.
pub const LANGUAGES: [(&str, &str); 8] = [
    ("ru", "Русский"),
    ("en", "English"),
    ("sr", "Српски"),
    ("uk", "Українська"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("zh", "中文"),
];

/// Незнакомый код (например из испорченного файла настроек) заменяется русским.
pub fn known(code: &str) -> &'static str {
    LANGUAGES.iter().find(|(c, _)| *c == code).map_or("ru", |(c, _)| c)
}

/// Отказ Telegram простыми словами.
pub fn explain(error: &str) -> String {
    let known = [
        ("PREMIUM_ACCOUNT_REQUIRED", tr("Telegram переводит такое только с подпиской Premium", "Telegram translates this only with Premium")),
        ("TRANSLATIONS_DISABLED", tr("В этом чате перевод отключён", "Translation is turned off in this chat")),
        ("TO_LANG_INVALID", tr("Telegram не переводит на этот язык", "Telegram cannot translate into this language")),
        ("QUOTA_EXCEEDED", tr("Лимит переводов Telegram исчерпан, попробуйте позже", "Telegram translation limit reached, try later")),
        ("FLOOD_WAIT", tr("Telegram просит подождать: слишком много запросов", "Telegram asks to wait: too many requests")),
    ];
    known
        .iter()
        .find(|(code, _)| error.contains(code))
        .map_or_else(|| tf!("Telegram не перевёл: {error}", "Telegram did not translate: {error}"), |(_, text)| text.to_string())
}

#[derive(Debug, PartialEq)]
pub enum State {
    Waiting,
    Done(String),
    Refused(String),
}

/// Переводы за этот запуск. Перевод относится к тексту, который был на момент клика.
#[derive(Default)]
pub struct Translations(HashMap<(i64, i32), (String, State)>);

impl Translations {
    pub fn get(&self, chat: i64, id: i32, text: &str) -> Option<&State> {
        self.0.get(&(chat, id)).filter(|(source, _)| source == text).map(|(_, state)| state)
    }

    /// Клик по пункту меню: прячет показанный перевод или просит новый (`true`).
    pub fn click(&mut self, chat: i64, id: i32, text: &str) -> bool {
        if matches!(self.get(chat, id, text), Some(State::Waiting | State::Done(_))) {
            self.0.remove(&(chat, id));
            false
        } else {
            self.0.insert((chat, id), (text.to_string(), State::Waiting));
            true
        }
    }

    /// Ответ Telegram. Пришедший после того, как перевод спрятали, отбрасывается.
    pub fn answer(&mut self, chat: i64, id: i32, result: Result<String, String>) {
        if let Some((_, state @ State::Waiting)) = self.0.get_mut(&(chat, id)) {
            *state = match result {
                Ok(text) => State::Done(text),
                Err(error) => State::Refused(error),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{State, Translations, explain, known};

    #[test]
    fn a_translation_follows_its_text_and_can_be_hidden() {
        let mut t = Translations::default();
        assert!(t.click(1, 2, "hello"));
        t.answer(1, 2, Ok("привет".into()));
        assert_eq!(t.get(1, 2, "hello"), Some(&State::Done("привет".into())));
        // Сообщение изменили: старый перевод к нему не относится.
        assert_eq!(t.get(1, 2, "hello!"), None);
        assert!(!t.click(1, 2, "hello"));
        t.answer(1, 2, Ok("поздно".into()));
        assert_eq!(t.get(1, 2, "hello"), None);
    }

    #[test]
    fn a_refusal_is_shown_and_may_be_retried() {
        let mut t = Translations::default();
        t.click(1, 2, "hello");
        t.answer(1, 2, Err(explain("rpc error 403: PREMIUM_ACCOUNT_REQUIRED")));
        assert!(matches!(t.get(1, 2, "hello"), Some(State::Refused(e)) if e.contains("Premium")));
        assert!(t.click(1, 2, "hello"));
        assert!(explain("SOMETHING_NEW").contains("SOMETHING_NEW"));
        assert_eq!((known("de"), known("xx")), ("de", "ru"));
    }
}
