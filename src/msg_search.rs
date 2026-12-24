//! Поиск сообщений по всем чатам из строки над списком: что найдено и что догружать.

use crate::model::{Chat, Msg};

/// Короче — совпадений слишком много, и толку от них нет.
pub const MIN_QUERY: usize = 2;

/// Сколько сообщений приходит за один раз.
pub const PAGE: usize = 20;

/// Запрос из строки поиска. `None` — искать в сообщениях нечего.
pub fn query(typed: &str) -> Option<String> {
    let q = typed.trim().to_lowercase();
    (q.chars().count() >= MIN_QUERY).then_some(q)
}

/// Найденное сообщение и чат, в котором оно лежит (его может не быть в списке).
#[derive(Clone, Debug)]
pub struct Hit {
    pub chat: Chat,
    pub msg: Msg,
    /// Писать туда нельзя (чужой канал).
    pub readonly: bool,
}

/// Результаты текущего запроса.
#[derive(Debug, Default)]
pub struct Hits {
    pub query: String,
    pub items: Vec<Hit>,
    pub loading: bool,
    pub end: bool,
    pub error: Option<String>,
}

impl Hits {
    pub fn new(query: String) -> Self {
        Self { query, loading: true, ..Self::default() }
    }

    /// Пора ли просить следующую порцию; если да, она считается запрошенной.
    pub fn more(&mut self) -> bool {
        if self.loading || self.end || self.error.is_some() {
            return false;
        }
        self.loading = true;
        true
    }

    /// Принимает порцию. Ответ на другой запрос не берётся.
    pub fn take(&mut self, query: &str, result: Result<(Vec<Hit>, bool), String>) -> bool {
        if self.query != query || !self.loading {
            return false;
        }
        self.loading = false;
        match result {
            Ok((hits, end)) => {
                let had = self.items.len();
                for h in hits {
                    if !self.items.iter().any(|x| x.chat.id == h.chat.id && x.msg.id == h.msg.id) {
                        self.items.push(h);
                    }
                }
                // Ничего нового: иначе один и тот же запрос шёл бы без конца.
                self.end = end || self.items.len() == had;
            }
            Err(e) => self.error = Some(e),
        }
        true
    }

    pub fn remove(&mut self, chat: Option<i64>, ids: &[i32]) {
        self.items.retain(|h| {
            let same = chat.map_or(h.chat.id > -1_000_000_000_000, |c| c == h.chat.id);
            !(same && ids.contains(&h.msg.id))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(chat: i64, id: i32) -> Hit {
        Hit { chat: Chat { id: chat, name: String::new(), last_text: String::new(), last_date: 0, unread: 0, kind: crate::model::ChatKind::Contact, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top: 0 }, msg: Msg { chat_id: chat, ..Msg::blank(id) }, readonly: false }
    }

    #[test]
    fn short_queries_are_not_sent() {
        assert_eq!(query("  Да "), Some("да".into()));
        assert_eq!(query(" я "), None);
    }

    #[test]
    fn pages_add_up_until_the_end() {
        let mut h = Hits::new("кот".into());
        assert!(!h.more(), "первая порция уже в пути");
        assert!(!h.take("пёс", Ok((vec![hit(1, 1)], true))), "чужой ответ");
        assert!(h.take("кот", Ok((vec![hit(1, 5), hit(2, 5)], false))));
        assert!(h.more());
        assert!(h.take("кот", Ok((vec![hit(2, 5), hit(1, 2)], false))));
        assert_eq!(h.items.len(), 3);
        assert!(h.more());
        h.take("кот", Ok((vec![hit(1, 2)], false)));
        assert!(h.end && !h.more());
    }

    #[test]
    fn deleted_messages_leave() {
        let mut h = Hits::new("кот".into());
        h.take("кот", Ok((vec![hit(1, 5), hit(-1_000_000_000_007, 5)], true)));
        h.remove(None, &[5]);
        assert_eq!(h.items.len(), 1);
        h.remove(Some(-1_000_000_000_007), &[5]);
        assert!(h.items.is_empty());
    }
}
