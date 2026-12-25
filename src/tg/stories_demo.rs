//! Придуманные истории для CIEL_DEMO_STORIES=1. Никуда ничего не отправляется.

use std::{path::PathBuf, sync::Mutex};

use super::{Tx, demo_photo, demo_video};
use crate::model::{Chat, ChatKind, Event};
use crate::stories::{Draft, Person, Reply, Request, Story};

/// Свой номер в демо.
const OWN: i64 = 900;

/// Опубликованные за этот запуск — вместе с файлами.
static MINE: Mutex<Vec<(Story, PathBuf)>> = Mutex::new(Vec::new());

fn mine() -> Vec<(Story, PathBuf)> {
    MINE.lock().map(|m| m.clone()).unwrap_or_default()
}

fn me() -> Person {
    Person { id: OWN, name: "Я".into(), me: true, stories: mine().into_iter().map(|(s, _)| s).collect(), ..Default::default() }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Ещё чатов, чтобы список прокручивался.
pub fn chats() -> Vec<Chat> {
    (0..12)
        .map(|i| Chat {
            id: 200 + i,
            name: format!("Знакомый {}", i + 1),
            last_text: "Демо".into(),
            last_date: 1_789_000_000 - i,
            unread: 0,
            kind: ChatKind::Contact,
            last_out: false, read_outbox: 0,
            username: String::new(),
            pinned: false,
            muted: false,
            archived: false,
            unread_mark: false,
            forum: false,
            top: 0,
        })
        .collect()
}

fn people() -> Vec<Person> {
    let story = |id: i32, age: i64, video: bool, caption: &str| Story {
        id,
        date: now() - age,
        expires: now() + 86400 - age,
        caption: caption.into(),
        video,
        reaction: None,
    };
    let person = |id, name: &str, read, stories| Person { id, name: name.into(), read, stories, ..Default::default() };
    vec![
        person(1, "Анна", 0, vec![story(11, 7200, false, "Закат с балкона"), story(12, 3600, true, ""), story(13, 600, false, "")]),
        person(3, "Мама", 0, vec![story(30, 5000, false, "Пирог готов, приезжайте. Очень длинная подпись, чтобы проверить, как она переносится на вторую строку и не выезжает за края окна.")]),
        person(4, "ciel dev", 41, vec![story(41, 9000, false, "Уже просмотрено")]),
        person(200, "Знакомый 1", 0, vec![story(50, 100, false, "")]),
        person(201, "Знакомый 2", 0, vec![story(60, 200, false, "")]),
        person(202, "Знакомый 3", 0, vec![story(70, 300, false, "")]),
        Person { hidden: true, ..person(5, "Саша", 0, vec![story(80, 400, false, "Скрытая история")]) },
    ]
}

/// Опубликованные в профиле: давно истёкшие, от новых к старым.
fn posted(peer: i64) -> Vec<Story> {
    if peer != 1 {
        return Vec::new();
    }
    (0..7)
        .map(|i| {
            let date = now() - 86400 * (3 + i64::from(i) * 9);
            Story { id: 9 - i, date, expires: date + 86400, caption: format!("Из профиля, № {}", i + 1), video: i == 1, reaction: None }
        })
        .collect()
}

pub async fn run(tx: &Tx, request: Request) {
    let send = |r: Reply| tx.send(Event::Stories(r));
    match request {
        Request::Fetch => {
            let _ = send(Reply::Own { peer: OWN }).await;
            let _ = send(Reply::All(std::iter::once(me()).chain(people()).collect())).await;
        }
        Request::Sample { video } => {
            if let Some(path) = if video { demo_video() } else { demo_photo(27) } {
                let _ = send(Reply::Picked(path)).await;
            }
        }
        Request::Post(draft) => {
            // Видно, что окно ждёт.
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            if let Ok(mut m) = MINE.lock() {
                let id = 1000 + m.last().map_or(0, |(s, _)| s.id - 999);
                let video = Draft::video(&draft.path) == Some(true);
                let story = Story { id, date: now(), expires: now() + i64::from(draft.hours) * 3600, caption: draft.caption, video, reaction: None };
                m.push((story, draft.path));
            }
            let _ = send(Reply::Published).await;
            let _ = send(Reply::Peer(me())).await;
        }
        Request::Delete { id } => {
            if let Ok(mut m) = MINE.lock() {
                m.retain(|(s, _)| s.id != id);
            }
            let _ = send(Reply::Deleted { id }).await;
        }
        Request::Media { peer, id } if peer == OWN => {
            if let Some((story, path)) = mine().into_iter().find(|(s, _)| s.id == id) {
                let _ = send(Reply::Ready { peer, story, path }).await;
            }
        }
        Request::Media { peer, id } => {
            let active = people().into_iter().filter(|p| p.id == peer).flat_map(|p| p.stories);
            let Some(story) = active.chain(posted(peer)).find(|s| s.id == id) else { return };
            let path: Option<PathBuf> = if story.video { demo_video() } else { demo_photo(if id % 2 == 0 { 30 } else { 27 }) };
            if let Some(path) = path {
                let _ = send(Reply::Ready { peer, story, path }).await;
            }
        }
        Request::Posted { peer, before } => {
            let all = posted(peer);
            let total = all.len() as i32;
            let stories = all.into_iter().filter(|s| before == 0 || s.id < before).take(4).collect();
            let _ = send(Reply::Posted { peer, before, total, stories }).await;
        }
        Request::Thumbs { peer, ids } => {
            for id in ids {
                if let Some(path) = demo_photo(if id % 2 == 0 { 30 } else { 27 }) {
                    let _ = send(Reply::Thumb { peer, id, path }).await;
                }
            }
        }
        Request::Reply { peer, .. } => {
            let _ = send(Reply::Sent { peer }).await;
        }
        _ => {}
    }
}
