//! Придуманные истории для CIEL_DEMO_STORIES=1. Никуда ничего не отправляется.

use std::path::PathBuf;

use super::{Tx, demo_photo, demo_video};
use crate::model::{Chat, ChatKind, Event};
use crate::stories::{Person, Reply, Request, Story};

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
            read_outbox: 0,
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
    ]
}

pub async fn run(tx: &Tx, request: Request) {
    let send = |r: Reply| tx.send(Event::Stories(r));
    match request {
        Request::Fetch => {
            let _ = send(Reply::All(people())).await;
        }
        Request::Media { peer, id } => {
            let Some(story) = people().into_iter().find(|p| p.id == peer).and_then(|p| p.stories.into_iter().find(|s| s.id == id)) else { return };
            let path: Option<PathBuf> = if story.video { demo_video() } else { demo_photo(if id % 2 == 0 { 30 } else { 27 }) };
            if let Some(path) = path {
                let _ = send(Reply::Ready { peer, story, path }).await;
            }
        }
        Request::Reply { peer, .. } => {
            let _ = send(Reply::Sent { peer }).await;
        }
        _ => {}
    }
}
