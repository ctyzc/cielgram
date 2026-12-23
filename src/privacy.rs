//! Режим стримера: на этом компьютере прячутся имена, номера, аватарки и превью сообщений,
//! а окно не попадает в захват экрана. Сами данные не меняются — только то, что нарисовано.

use crate::lang::tr;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::model::{Chat, ChatInfo, ChatKind, Msg};

pub fn on() -> bool {
    crate::settings::streamer()
}


fn number(id: i64) -> u64 {
    id.unsigned_abs() % 1000
}

/// Замена имени чата: вид и номер, чтобы чаты всё же различались.
fn chat_alias(id: i64, kind: ChatKind) -> String {
    let what = match kind {
        ChatKind::Contact | ChatKind::NonContact => tr("Контакт", "Contact"),
        ChatKind::Bot => tr("Бот", "Bot"),
        ChatKind::Group => tr("Группа", "Group"),
        ChatKind::Channel => tr("Канал", "Channel"),
    };
    format!("{what} {}", number(id))
}

pub fn chat_name(hide: bool, chat: &Chat) -> String {
    if hide { chat_alias(chat.id, chat.kind) } else { chat.name.clone() }
}

/// Чат для списка: без имени и без текста последнего сообщения.
pub fn chat(hide: bool, chat: &Chat) -> Chat {
    let mut out = chat.clone();
    if hide {
        out.name = chat_alias(chat.id, chat.kind);
        out.username.clear();
        if !out.last_text.is_empty() {
            out.last_text = tr("Сообщение скрыто", "Message hidden").into();
        }
    }
    out
}

pub fn person(hide: bool, id: i64, name: &str) -> String {
    if hide { tf!("Участник {}", "Member {}", number(id)) } else { name.to_string() }
}

/// Имена внутри сообщения: автор, откуда переслано, служебные строки.
pub fn message(hide: bool, m: &mut Msg) {
    if !hide {
        return;
    }
    m.sender.clear();
    m.markup = None;
    if m.forwarded.is_some() {
        m.forwarded = Some(String::new());
    }
    if m.service.is_some() {
        m.service = Some(tr("Служебное сообщение", "Service message").into());
    }
}

/// Кусок чужого сообщения вне самой переписки: цитата, закреплённое.
pub fn preview(hide: bool, text: String) -> String {
    if hide { tr("Сообщение скрыто", "Message hidden").into() } else { text }
}

pub fn notification(hide: bool, name: String, body: String) -> (String, String) {
    if hide { ("ciel".into(), tr("Новое сообщение", "New message").into()) } else { (name, body) }
}

pub fn info(hide: bool, info: &ChatInfo) -> ChatInfo {
    let mut out = info.clone();
    if hide {
        for field in [&mut out.username, &mut out.phone, &mut out.about] {
            if !field.is_empty() {
                *field = tr("скрыто", "hidden").into();
            }
        }
        // Имя пользователя рисуется с «@»: проще не показывать строку совсем.
        out.username.clear();
        out.list = (1..=out.list.len()).map(|i| tf!("Участник {i}", "Member {i}")).collect();
    }
    out
}

/// Просит Windows не отдавать окно в захват экрана, когда режим включён. Зовётся при каждой
/// отрисовке: пока окна ещё нет, попытка повторится. `false` — Windows отказала.
pub fn apply_capture() -> bool {
    // 0 — ещё не выставлено, 1 — окно видно захвату, 2 — спрятано.
    static APPLIED: AtomicU8 = AtomicU8::new(0);
    // Для снимков демо-режима окно можно оставить видимым.
    let demo = std::env::var_os("CIEL_DEMO").is_some() && std::env::var_os("CIEL_DEMO_CAPTURE").is_some();
    let hide = on() && !demo;
    let want = if hide { 2 } else { 1 };
    let applied = APPLIED.load(Ordering::Relaxed);
    // Обычный запуск без режима стримера окно не трогает.
    if applied == want || (applied == 0 && !hide) {
        return true;
    }
    let done = crate::tray::set_capture_hidden(hide);
    if done {
        APPLIED.store(want, Ordering::Relaxed);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::{chat, info, message, notification};
    use crate::model::{Chat, ChatInfo, ChatKind, Msg};

    fn sample() -> Chat {
        Chat {
            id: -1001234,
            name: "Анна Петрова".into(),
            last_text: "встретимся в семь".into(),
            last_date: 0,
            unread: 2,
            kind: ChatKind::Contact,
            read_outbox: 0,
            username: "anna".into(),
            pinned: false,
            muted: false,
            archived: false,
            unread_mark: false, forum: false, top: 0,
        }
    }

    #[test]
    fn nothing_personal_is_left_when_on() {
        let c = chat(true, &sample());
        assert_eq!((c.name.as_str(), c.last_text.as_str(), c.username.as_str()), ("Контакт 234", "Сообщение скрыто", ""));
        assert_eq!(c.unread, 2);
        let i = info(true, &ChatInfo { username: "anna".into(), phone: "+7 900".into(), about: "о себе".into(), members: 2, list: vec!["Анна".into()] });
        assert!(!format!("{i:?}").contains("Анна") && !i.phone.contains('7') && i.username.is_empty() && i.members == 2);
        assert_eq!(notification(true, "Анна".into(), "привет".into()).1, "Новое сообщение");
    }

    #[test]
    fn everything_stays_when_off() {
        assert_eq!(chat(false, &sample()), sample());
        let mut m: Msg = serde_json::from_str(
            r#"{"id":1,"chat_id":1,"outgoing":false,"sender":"Анна","text":"x","date":0,"reply_to":null,"edited":false,"spans":[],"reactions":[],"service":"Анна создала группу","forwarded":"Борис"}"#,
        )
        .unwrap();
        let before = m.clone();
        message(false, &mut m);
        assert_eq!(m, before);
        message(true, &mut m);
        assert_eq!((m.sender.as_str(), m.forwarded.as_deref(), m.text.as_str()), ("", Some(""), "x"));
        assert!(!m.service.unwrap().contains("Анна"));
    }
}
