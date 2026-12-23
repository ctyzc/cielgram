//! Истории: что о них знает окно, что оно просит у Telegram и порядок показа.
//!
//! Открыть историю значит сообщить автору, что её посмотрели. Поэтому отметка о просмотре —
//! отдельная просьба [`Request::Seen`]: загрузка файлов заранее её не содержит, а в режиме
//! призрака она не отправляется вовсе (см. [`may_report`]).

use std::path::PathBuf;

/// Сколько секунд показывается фото.
pub const PHOTO_SECONDS: f32 = 5.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Story {
    pub id: i32,
    pub date: i64,
    pub expires: i64,
    pub caption: String,
    pub video: bool,
    /// Наша реакция.
    pub reaction: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    /// Номер чата, как в списке.
    pub id: i64,
    pub name: String,
    pub avatar: Option<PathBuf>,
    /// Это свои истории.
    pub me: bool,
    /// Убраны из ряда: лежат в архиве.
    pub hidden: bool,
    /// По какую историю включительно просмотрено.
    pub read: i32,
    /// От старых к новым.
    pub stories: Vec<Story>,
}

impl Person {
    pub fn unseen(&self) -> bool {
        !self.me && self.stories.iter().any(|s| s.id > self.read)
    }

    /// С какой истории начинать: первая непросмотренная, а если все просмотрены — самая первая.
    pub fn start(&self) -> Option<i32> {
        self.stories.iter().find(|s| s.id > self.read).or_else(|| self.stories.first()).map(|s| s.id)
    }
}

/// Убирает истёкшие и расставляет людей: свои, потом с непросмотренными, внутри — свежие раньше.
pub fn arrange(people: &mut Vec<Person>, now: i64) {
    for p in people.iter_mut() {
        p.stories.retain(|s| s.expires > now);
        p.stories.sort_by_key(|s| s.id);
    }
    people.retain(|p| !p.stories.is_empty());
    people.sort_by_key(|p| (p.hidden, !p.me, !p.unseen(), std::cmp::Reverse(p.stories.last().map_or(0, |s| s.date))));
}

/// Соседняя история: внутри человека, дальше — у следующего или предыдущего. `None`: дальше некуда.
pub fn step(people: &[Person], (peer, id): (i64, i32), by: isize) -> Option<(i64, i32)> {
    let at = people.iter().position(|p| p.id == peer)?;
    let person = &people[at];
    let index = person.stories.iter().position(|s| s.id == id)?;
    if let Some(s) = index.checked_add_signed(by).and_then(|i| person.stories.get(i)) {
        return Some((peer, s.id));
    }
    // Из ряда в архив и обратно не переходим.
    let next = at.checked_add_signed(by).and_then(|i| people.get(i)).filter(|p| p.hidden == person.hidden)?;
    let id = if by > 0 { next.start()? } else { next.stories.last()?.id };
    Some((next.id, id))
}

/// Первая история соседнего человека.
pub fn step_person(people: &[Person], peer: i64, by: isize) -> Option<(i64, i32)> {
    let at = people.iter().position(|p| p.id == peer)?;
    let next = at.checked_add_signed(by).and_then(|i| people.get(i)).filter(|p| p.hidden == people[at].hidden)?;
    Some((next.id, next.start()?))
}

/// Что скачать, пока показывается эта история: она сама и следующая. Отметок о просмотре тут нет.
pub fn preload(people: &[Person], at: (i64, i32)) -> Vec<Request> {
    std::iter::once(at).chain(step(people, at, 1)).map(|(peer, id)| Request::Media { peer, id }).collect()
}

/// Можно ли сообщать Telegram, что историю посмотрели.
pub fn may_report(ghost: bool, own: bool) -> bool {
    !ghost && !own
}

/// Сколько часов история может быть видна. Всё, кроме 24, — только с Telegram Premium.
pub const HOURS: [u32; 4] = [6, 12, 24, 48];
/// Видео длиннее этого Telegram не берёт.
pub const MAX_SECONDS: u64 = 60;

/// Кому показать свою историю.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Audience {
    Everyone,
    /// По умолчанию: всем подряд — только по явному выбору.
    #[default]
    Contacts,
    CloseFriends,
    /// Только отмеченные люди.
    Selected,
}

/// Своя история до публикации.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub path: PathBuf,
    pub caption: String,
    pub audience: Audience,
    /// Номера людей для [`Audience::Selected`].
    pub users: Vec<i64>,
    pub hours: u32,
    /// Оставить в профиле после срока.
    pub pinned: bool,
    /// Запретить пересылку и снимки экрана.
    pub protect: bool,
}

impl Draft {
    pub fn new(path: PathBuf) -> Self {
        Self { path, caption: String::new(), audience: Audience::default(), users: Vec::new(), hours: 24, pinned: false, protect: false }
    }

    /// Видео ли это. `None` — такой файл в историю не годится.
    pub fn video(path: &std::path::Path) -> Option<bool> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "bmp" => Some(false),
            "mp4" | "mov" | "m4v" => Some(true),
            _ => None,
        }
    }
}

/// Что окно просит у Telegram-части.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// Все активные истории.
    Fetch,
    /// Истории одного человека: у него что-то поменялось.
    Peer { peer: i64 },
    /// Скачать файл истории. Ничего не отмечает.
    Media { peer: i64, id: i32 },
    /// Историю показали на экране.
    Seen { peer: i64, id: i32 },
    React { peer: i64, id: i32, emoji: Option<String> },
    Reply { peer: i64, id: i32, text: String },
    /// Убрать человека из ряда или вернуть.
    Hide { peer: i64, hidden: bool },
    /// Опубликованные в профиле, старше истории `before` (0 — с самых новых).
    Posted { peer: i64, before: i32 },
    /// Маленькие картинки для профиля. Ничего не отмечает.
    Thumbs { peer: i64, ids: Vec<i32> },
    /// Историю из профиля показали на экране.
    Viewed { peer: i64, id: i32 },
    /// Опубликовать свою историю.
    Post(Draft),
    /// Удалить свою историю.
    Delete { id: i32 },
    /// Файл-пример: в демо системный выбор файлов не открывается.
    Sample { video: bool },
}

#[derive(Debug)]
pub enum Reply {
    All(Vec<Person>),
    /// Пустой список историй: у человека их не осталось.
    Peer(Person),
    Avatar { peer: i64, path: PathBuf },
    /// У человека что-то изменилось, подробности надо спросить.
    Changed { peer: i64 },
    Read { peer: i64, max_id: i32 },
    /// Файл готов. `story` — полное описание: в общем списке оно бывает без подписи.
    Ready { peer: i64, story: Story, path: PathBuf },
    Failed { peer: i64, id: i32, error: String },
    /// Ответ или реакция не ушли.
    Error(String),
    Sent { peer: i64 },
    /// Страница историй из профиля, от новых к старым. `total` — сколько их всего.
    Posted { peer: i64, before: i32, total: i32, stories: Vec<Story> },
    Thumb { peer: i64, id: i32, path: PathBuf },
    /// Свой номер.
    Own { peer: i64 },
    /// Файл-пример готов.
    Picked(PathBuf),
    Published,
    PublishFailed(String),
    Deleted { id: i32 },
}

#[cfg(test)]
mod tests {
    use super::{Draft, Person, Request, Story, arrange, may_report, preload, step, step_person};

    fn person(id: i64, read: i32, ids: &[i32]) -> Person {
        let stories = ids.iter().map(|&i| Story { id: i, date: i64::from(i), expires: 1000, ..Default::default() }).collect();
        Person { id, read, stories, ..Default::default() }
    }

    #[test]
    fn unseen_people_come_first_and_expired_stories_go_away() {
        let mut list = vec![person(1, 9, &[5, 9]), person(2, 0, &[3]), person(3, 0, &[7])];
        list.push(person(4, 0, &[1]));
        list[3].stories[0].expires = 10;
        arrange(&mut list, 100);
        assert_eq!(list.iter().map(|p| p.id).collect::<Vec<_>>(), [3, 2, 1]);
    }

    #[test]
    fn steps_cross_people() {
        let list = [person(1, 1, &[1, 2]), person(2, 0, &[3, 4])];
        assert_eq!(list[0].start(), Some(2));
        assert_eq!(step(&list, (1, 2), 1), Some((2, 3)));
        assert_eq!(step(&list, (2, 3), -1), Some((1, 2)));
        assert_eq!(step(&list, (2, 4), 1), None);
        assert_eq!(step(&list, (1, 1), -1), None);
        assert_eq!(step_person(&list, 1, 1), Some((2, 3)));
        assert_eq!(step_person(&list, 2, -1), Some((1, 2)));
    }

    #[test]
    fn hidden_people_are_a_separate_round() {
        let mut list = vec![person(1, 0, &[1]), person(2, 0, &[3]), person(3, 0, &[5])];
        list[2].hidden = true;
        arrange(&mut list, 100);
        assert_eq!(list.iter().map(|p| p.id).collect::<Vec<_>>(), [2, 1, 3]);
        assert_eq!(step(&list, (1, 1), 1), None);
        assert_eq!(step_person(&list, 3, -1), None);
    }

    #[test]
    fn preloading_never_marks_a_view() {
        let list = [person(1, 0, &[1]), person(2, 0, &[3])];
        assert_eq!(preload(&list, (1, 1)), [Request::Media { peer: 1, id: 1 }, Request::Media { peer: 2, id: 3 }]);
    }

    #[test]
    fn only_photos_and_videos_can_be_posted() {
        assert_eq!(Draft::video("a.JPG".as_ref()), Some(false));
        assert_eq!(Draft::video("a.mp4".as_ref()), Some(true));
        assert_eq!(Draft::video("a.gif".as_ref()), None);
        assert_eq!(Draft::video("a".as_ref()), None);
    }

    #[test]
    fn ghost_mode_reports_nothing() {
        assert!(!may_report(true, false));
        assert!(!may_report(false, true));
        assert!(may_report(false, false));
    }
}
