//! Комментарии под постами каналов: что окно просит у Telegram-части и что получает.
//!
//! Комментарии — это сообщения группы обсуждения, отвечающие на копию поста в ней. Всё, что
//! отправляется из окна комментариев, уходит в эту группу ответом внутри ветки, а не в канал.

use crate::model::{Chat, Msg};

/// Счётчик под постом канала.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Replies {
    pub count: i32,
    /// Есть комментарии новее прочитанных.
    pub unread: bool,
    /// Кто комментировал последним: до трёх номеров, 0 — пусто.
    #[serde(default)]
    pub repliers: [i64; 3],
}

impl Replies {
    pub fn label(self) -> String {
        if self.count <= 0 {
            return crate::lang::tr("Прокомментировать", "Leave a comment").into();
        }
        let (n, one) = (self.count, self.count % 10 == 1 && self.count % 100 != 11);
        let few = (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100));
        let ru = if one { "комментарий" } else if few { "комментария" } else { "комментариев" };
        let en = if n == 1 { "comment" } else { "comments" };
        tf!("{n} {}", "{n} {}", crate::lang::tr(ru, en))
    }
}

#[derive(Debug)]
pub enum Request {
    /// Открыть обсуждение поста. Повтор для уже открытого освежает его.
    /// `upto` — комментарий, до которого надо дочитать ветку (0 — хватит последних).
    Open { channel: i64, post: i32, upto: i32 },
    /// Комментарии старше `before_id` в ветке `root` группы `chat`.
    Older { chat: i64, root: i32, before_id: i32 },
}

#[derive(Debug)]
pub enum Reply {
    Opened(Box<Opened>),
    Older { chat: i64, root: i32, msgs: Vec<Msg> },
    Failed { channel: i64, post: i32, error: String },
}

#[derive(Debug)]
pub struct Opened {
    pub channel: i64,
    pub post: i32,
    /// Группа обсуждения.
    pub group: Chat,
    /// Копия поста в группе (у альбома — несколько сообщений).
    pub roots: Vec<i32>,
    /// Пост и последние комментарии, от старых к новым.
    pub msgs: Vec<Msg>,
    pub read_outbox: i32,
    /// Писать можно только после вступления в группу.
    pub must_join: bool,
    /// Писать в группу мне нельзя.
    pub readonly: bool,
}

/// Открытое обсуждение.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub channel: i64,
    pub post: i32,
    /// Чат группы обсуждения: сюда и только сюда отправляется всё из окна комментариев.
    pub chat: i64,
    roots: Vec<i32>,
}

impl Thread {
    /// `None`, если Telegram прислал обсуждение, в которое нельзя безопасно писать.
    pub fn new(channel: i64, post: i32, group: i64, mut roots: Vec<i32>) -> Option<Self> {
        roots.sort_unstable();
        (group != channel && roots.first().is_some_and(|r| *r > 0)).then_some(Self { channel, post, chat: group, roots })
    }

    /// Начало ветки: ответ на него и есть новый комментарий.
    pub fn root(&self) -> i32 {
        self.roots[0]
    }

    pub fn is_root(&self, id: i32) -> bool {
        self.roots.contains(&id)
    }

    pub fn shows(&self, m: &Msg) -> bool {
        m.chat_id == self.chat && (self.is_root(m.id) || self.roots.contains(&m.thread))
    }

    /// Ответ на сам пост — это просто комментарий: цитата над ним не нужна.
    pub fn tidy(&self, m: &mut Msg) {
        if m.reply_to.is_some_and(|r| self.is_root(r)) {
            m.reply_to = None;
        }
    }

    /// Самый старый из загруженных комментариев: от него просим более ранние.
    pub fn first_comment(&self, list: &[Msg]) -> Option<i32> {
        list.iter().map(|m| m.id).find(|id| !self.is_root(*id))
    }

    /// Вливает пришедшую страницу: пост остаётся сверху, комментарии идут по порядку без повторов.
    /// Возвращает, появилось ли что-то новое.
    pub fn merge(&self, list: &mut Vec<Msg>, page: Vec<Msg>) -> bool {
        let mut grew = false;
        for mut m in page {
            if !self.shows(&m) {
                continue;
            }
            self.tidy(&mut m);
            match list.binary_search_by_key(&m.id, |x| x.id) {
                Ok(at) => list[at] = m,
                Err(at) => {
                    list.insert(at, m);
                    grew = true;
                }
            }
        }
        grew
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(chat: i64, id: i32, thread: i32, reply_to: Option<i32>) -> Msg {
        Msg { chat_id: chat, thread, reply_to, ..Msg::blank(id) }
    }

    #[test]
    fn a_thread_never_points_at_the_channel() {
        assert!(Thread::new(-100, 7, -100, vec![5]).is_none(), "группа не может быть самим каналом");
        assert!(Thread::new(-100, 7, -200, vec![]).is_none(), "без начала ветки писать некуда");
        let t = Thread::new(-100, 7, -200, vec![12, 11]).unwrap();
        assert_eq!((t.chat, t.root()), (-200, 11));
    }

    #[test]
    fn only_the_thread_is_shown() {
        let t = Thread::new(-100, 7, -200, vec![11, 12]).unwrap();
        assert!(t.shows(&msg(-200, 11, 0, None)) && t.shows(&msg(-200, 20, 11, Some(11))));
        assert!(t.shows(&msg(-200, 21, 11, Some(20))));
        assert!(!t.shows(&msg(-200, 22, 0, None)), "обычное сообщение группы");
        assert!(!t.shows(&msg(-200, 23, 15, Some(15))), "чужая ветка");
        assert!(!t.shows(&msg(-300, 20, 11, Some(11))), "тот же номер в другом чате");
        let mut m = msg(-200, 20, 11, Some(11));
        t.tidy(&mut m);
        assert_eq!(m.reply_to, None);
        let mut m = msg(-200, 21, 11, Some(20));
        t.tidy(&mut m);
        assert_eq!(m.reply_to, Some(20));
    }

    #[test]
    fn older_pages_go_between_the_post_and_the_newer_comments() {
        let t = Thread::new(-100, 7, -200, vec![11]).unwrap();
        let mut list = vec![msg(-200, 11, 0, None), msg(-200, 40, 11, None)];
        assert_eq!(t.first_comment(&list), Some(40));
        assert!(t.merge(&mut list, vec![msg(-200, 30, 11, Some(11)), msg(-200, 31, 99, None)]));
        assert_eq!(list.iter().map(|m| m.id).collect::<Vec<_>>(), [11, 30, 40]);
        assert!(!t.merge(&mut list, vec![msg(-200, 30, 11, None)]), "повтор ничего не добавляет");
    }

    #[test]
    fn the_counter_is_worded() {
        if crate::settings::english() {
            return;
        }
        let label = |count| Replies { count, unread: false, repliers: [0; 3] }.label();
        assert_eq!(label(0), "Прокомментировать");
        assert_eq!(label(1), "1 комментарий");
        assert_eq!(label(3), "3 комментария");
        assert_eq!(label(11), "11 комментариев");
        assert_eq!(label(22), "22 комментария");
        assert_eq!(label(25), "25 комментариев");
    }
}
