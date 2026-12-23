//! Общие медиа чата для профиля: вкладки, что окно просит и что получает, и списки с подгрузкой.

use std::collections::HashMap;

use crate::model::{MediaInfo, Msg};

/// Сколько сообщений приходит за один запрос.
pub const PAGE: usize = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    /// Фото и видео.
    #[default]
    Media,
    Files,
    Links,
    Music,
    Voice,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Media, Tab::Files, Tab::Links, Tab::Music, Tab::Voice];

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug)]
pub enum Request {
    /// Сколько всего сообщений в каждой вкладке: пустые не показываются.
    Counts { chat: i64 },
    /// Сообщения вкладки старше `before` (0 — самые новые).
    Page { chat: i64, tab: Tab, before: i32 },
}

#[derive(Debug)]
pub enum Reply {
    Counts { chat: i64, counts: Result<[i32; 5], String> },
    /// Сообщения от новых к старым; `end` — дальше ничего нет.
    Page { chat: i64, tab: Tab, before: i32, result: Result<(Vec<Msg>, bool), String> },
}

/// Одна вкладка: сообщения от новых к старым.
#[derive(Debug, Default)]
pub struct List {
    pub items: Vec<Msg>,
    /// Идёт запрос старше этого номера.
    pub loading: Option<i32>,
    pub end: bool,
    pub error: Option<String>,
}

impl List {
    /// Что запросить следующим; `None` — запрос уже идёт, всё загружено или была ошибка.
    pub fn next(&mut self) -> Option<i32> {
        if self.loading.is_some() || self.end || self.error.is_some() {
            return None;
        }
        let before = self.items.last().map_or(0, |m| m.id);
        self.loading = Some(before);
        Some(before)
    }

    /// Принимает ответ. Ответ на запрос, которого уже не ждём, не берётся.
    pub fn take(&mut self, before: i32, result: Result<(Vec<Msg>, bool), String>) -> bool {
        if self.loading != Some(before) {
            return false;
        }
        self.loading = None;
        match result {
            Ok((msgs, end)) => {
                let had = self.items.len();
                for m in msgs {
                    if !self.items.iter().any(|x| x.id == m.id) {
                        self.items.push(m);
                    }
                }
                // Ничего нового не пришло: иначе один и тот же запрос шёл бы без конца.
                self.end = end || self.items.len() == had;
            }
            Err(e) => self.error = Some(e),
        }
        true
    }
}

/// Что известно об открытом профиле.
#[derive(Debug, Default)]
pub struct Shared {
    /// Чей профиль загружен.
    pub chat: i64,
    /// Профиль закрывали: при следующем открытии списки перечитываются.
    stale: bool,
    pub tab: Tab,
    pub counts: Option<Result<[i32; 5], String>>,
    pub lists: [List; 5],
    /// Вложения всех виденных сообщений: докачка может закончиться после ухода из профиля.
    seen: HashMap<(i64, i32), MediaInfo>,
}

impl Shared {
    /// Открыт профиль чата. `true` — надо спросить, что в нём есть.
    pub fn open(&mut self, chat: i64) -> bool {
        if self.chat == chat && !self.stale {
            return false;
        }
        if self.chat != chat {
            self.tab = Tab::default();
        }
        self.chat = chat;
        self.stale = false;
        self.counts = None;
        self.lists = Default::default();
        true
    }

    /// Профиль не на экране. Списки пока остаются: по ним листает открытый просмотр.
    pub fn close(&mut self) {
        self.stale = true;
    }

    pub fn is_open(&self, chat: i64) -> bool {
        self.chat == chat && !self.stale
    }

    pub fn accept(&mut self, reply: Reply) {
        match reply {
            Reply::Counts { chat, counts } if chat == self.chat => self.counts = Some(counts),
            Reply::Page { chat, tab, before, result } if chat == self.chat => {
                let list = &mut self.lists[tab.index()];
                if list.take(before, result) {
                    for m in &list.items {
                        if let Some(info) = &m.media {
                            self.seen.insert((chat, m.id), info.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Вкладки, в которых что-то есть.
    pub fn tabs(&self) -> Vec<Tab> {
        match &self.counts {
            Some(Ok(n)) => Tab::ALL.into_iter().filter(|t| n[t.index()] > 0).collect(),
            _ => Vec::new(),
        }
    }

    /// Выбранная вкладка или первая непустая.
    pub fn current(&self) -> Option<Tab> {
        let tabs = self.tabs();
        tabs.contains(&self.tab).then_some(self.tab).or_else(|| tabs.first().copied())
    }

    pub fn list(&self) -> Option<&List> {
        Some(&self.lists[self.current()?.index()])
    }

    pub fn media(&self, key: (i64, i32)) -> Option<&MediaInfo> {
        self.seen.get(&key)
    }

    /// Удалённые сообщения уходят из списков. `chat` неизвестен у обычных чатов.
    pub fn remove(&mut self, chat: Option<i64>, ids: &[i32]) {
        let mine = match chat {
            Some(c) => c == self.chat,
            None => self.chat > -1_000_000_000_000,
        };
        if mine {
            for list in &mut self.lists {
                list.items.retain(|m| !ids.contains(&m.id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i32) -> Msg {
        serde_json::from_str(&format!(
            r#"{{"id":{id},"chat_id":5,"outgoing":false,"sender":"","text":"","date":0,"reply_to":null,"edited":false,"spans":[],"reactions":[],"service":null}}"#
        ))
        .unwrap()
    }

    #[test]
    fn pages_follow_each_other_and_stop_at_the_end() {
        let mut l = List::default();
        assert_eq!(l.next(), Some(0));
        assert_eq!(l.next(), None, "запрос уже идёт");
        assert!(l.take(0, Ok((vec![msg(9), msg(7)], false))));
        assert_eq!(l.next(), Some(7));
        assert!(!l.take(0, Ok((vec![msg(1)], true))), "чужой ответ");
        assert!(l.take(7, Ok((vec![msg(7), msg(3)], true))));
        assert_eq!(l.items.iter().map(|m| m.id).collect::<Vec<_>>(), [9, 7, 3]);
        assert_eq!(l.next(), None);
    }

    #[test]
    fn a_page_with_nothing_new_ends_the_list() {
        let mut l = List::default();
        l.next();
        l.take(0, Ok((vec![msg(4)], false)));
        l.next();
        l.take(4, Ok((vec![msg(4)], false)));
        assert!(l.end);
    }

    #[test]
    fn empty_tabs_are_hidden_and_reopening_reloads() {
        let mut s = Shared::default();
        assert!(s.open(5));
        assert!(!s.open(5));
        assert_eq!(s.current(), None);
        s.accept(Reply::Counts { chat: 5, counts: Ok([0, 2, 0, 0, 1]) });
        assert_eq!(s.tabs(), [Tab::Files, Tab::Voice]);
        assert_eq!(s.current(), Some(Tab::Files));
        s.tab = Tab::Voice;
        assert_eq!(s.current(), Some(Tab::Voice));
        s.close();
        assert!(!s.is_open(5));
        assert!(s.open(5) && s.counts.is_none() && s.tab == Tab::Voice);
        assert!(s.open(6) && s.tab == Tab::Media);
        s.accept(Reply::Counts { chat: 5, counts: Ok([1; 5]) });
        assert!(s.counts.is_none(), "ответ про другой чат");
    }

    #[test]
    fn deleted_messages_leave_the_lists() {
        let mut s = Shared::default();
        s.open(5);
        s.lists[0].next();
        s.accept(Reply::Page { chat: 5, tab: Tab::Media, before: 0, result: Ok((vec![msg(2), msg(1)], true)) });
        s.remove(Some(6), &[2]);
        assert_eq!(s.lists[0].items.len(), 2);
        s.remove(None, &[2]);
        assert_eq!(s.lists[0].items.len(), 1);
    }
}
