//! Общие медиа демо-режима: всё выдуманное, файлы делаются на месте.

use std::collections::HashSet;

use super::{Tx, demo_photo, demo_video};
use crate::model::{Event, LinkPreview, MediaInfo, MediaKind, Msg};
use crate::shared::{PAGE, Reply, Request, Tab};

/// Номера демо-вложений: не пересекаются с номерами обычных демо-сообщений.
const BASE: i32 = 5000;

/// Сколько чего в каждой вкладке. В третьем чате пусты голосовые и ссылки, в четвёртом пусто всё.
fn counts(chat: i64) -> [i32; 5] {
    match chat {
        3 => [6, 2, 0, 1, 0],
        4 => [0; 5],
        _ => [75, 12, 9, 5, 7],
    }
}

fn msg(chat: i64, tab: Tab, n: i32) -> Msg {
    // Больший номер — более новое сообщение.
    let id = BASE + tab.index() as i32 * 1000 + counts(chat)[tab.index()] - n;
    let mk = |kind, label: &str, size, duration, w, h| Some(MediaInfo { kind, label: label.into(), size, w, h, duration, animated: false, poll: None, waveform: Vec::new(), round: false, unplayed: false });
    let media = match tab {
        Tab::Media if n % 7 == 2 => mk(MediaKind::Video, "", 48_000, 4, 320, 240),
        Tab::Media => mk(MediaKind::Photo, "", 240_000, 0, 1280, 960),
        Tab::Files => mk(MediaKind::File, &format!("документ-{}.pdf", n + 1), 120_000 + n as u64 * 91_000, 0, 0, 0),
        Tab::Links => None,
        Tab::Music => mk(MediaKind::Audio, &format!("Демо — тон 440 Гц №{}", n + 1), 96_000, 8, 0, 0),
        Tab::Voice => mk(MediaKind::Voice, "", 48_000, 5 + n, 0, 0),
    };
    let link = (tab == Tab::Links && n % 3 != 2).then(|| LinkPreview {
        url: format!("https://example.com/page/{n}"),
        site: "Example".into(),
        title: format!("Страница номер {} с длинным заголовком, который не влезает в одну строку", n + 1),
        description: "Короткое описание страницы.".into(),
        photo: false,
    });
    let text = if tab == Tab::Links { format!("Смотри https://example.com/page/{n}") } else { String::new() };
    let spans = match text.find("https://") {
        Some(at) => vec![crate::model::Span { range: at..text.len(), kind: crate::model::SpanKind::Link(text[at..].into()) }],
        None => Vec::new(),
    };
    Msg {
        id,
        chat_id: chat,
        outgoing: false,
        sender: "Анна".into(),
        text,
        date: 1_790_000_000 - i64::from(n) * 40_000,
        reply_to: None,
        edited: false,
        spans,
        reactions: Vec::new(),
        service: None,
        read: false,
        media,
        forwarded: None,
        deleted: false,
        history: Vec::new(), history_at: Vec::new(),
        link,
        group: None,
        topic: 0,
        sender_id: 0,
        views: 0,
        signature: String::new(),
        markup: Default::default(),
        thread: 0,
        replies: None, quote: None,
    }
}

/// Миниатюра демо-фото или ролика.
async fn preview(tx: &Tx, chat: i64, m: &Msg) {
    let path = match m.media.as_ref().map(|i| i.kind) {
        // Крупный снимок в отладочной сборке рисуется долго: готовый берётся с диска.
        Some(MediaKind::Photo) => {
            let n = 26 + m.id % 5;
            let ready = std::env::temp_dir().join(format!("cielgram-rs-demo-photo-{n}.png"));
            if ready.exists() { Some(ready) } else { demo_photo(n) }
        }
        Some(MediaKind::Video) => demo_video().and_then(|v| {
            let path = v.with_extension("png");
            crate::video::poster(&v, &path).ok().map(|_| path)
        }),
        _ => None,
    };
    if let Some(path) = path {
        let _ = tx.send(Event::MediaReady { chat, id: m.id, path }).await;
    }
}

pub async fn run(tx: &Tx, request: Request) {
    let reply = match request {
        Request::Counts { chat } => Reply::Counts { chat, counts: Ok(counts(chat)) },
        Request::Page { chat, tab, before } => {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let total = counts(chat)[tab.index()];
            let mut all = (0..total).map(|n| msg(chat, tab, n)).filter(|m| before == 0 || m.id < before).peekable();
            let msgs: Vec<Msg> = all.by_ref().take(PAGE).collect();
            let end = all.peek().is_none();
            let mut drawn = HashSet::new();
            for m in &msgs {
                // Одинаковые картинки рисуются один раз за запрос.
                if m.media.is_some() && drawn.insert(m.id) {
                    preview(tx, chat, m).await;
                }
            }
            Reply::Page { chat, tab, before, result: Ok((msgs, end)) }
        }
    };
    let _ = tx.send(Event::Shared(reply)).await;
}

/// Переход к демо-вложению: оно само и соседи, как кусок переписки. `false` — это не оно.
pub async fn around(tx: &Tx, chat: i64, id: i32) -> bool {
    if id < BASE {
        return false;
    }
    let Some(tab) = Tab::ALL.get(((id - BASE) / 1000) as usize).copied() else { return false };
    let mut msgs: Vec<Msg> = (0..counts(chat)[tab.index()]).map(|n| msg(chat, tab, n)).filter(|m| (m.id - id).abs() <= 6).collect();
    msgs.sort_by_key(|m| m.id);
    for m in &msgs {
        if m.media.is_some() {
            preview(tx, chat, m).await;
        }
    }
    let _ = tx.send(Event::Around { chat, msgs, target: id }).await;
    true
}

/// Скачивание демо-вложения. `false` — это не оно.
pub async fn download(tx: &Tx, chat: i64, id: i32) -> bool {
    if id < BASE {
        return false;
    }
    let path = match (id - BASE) / 1000 {
        0 => demo_video(),
        1 => {
            let _ = tx.send(Event::Progress { chat, id, percent: 37 }).await;
            None
        }
        3 | 4 => {
            let path = std::env::temp_dir().join(format!("ciel-demo-{id}.ogg"));
            std::fs::write(&path, crate::audio::demo_tone(8)).ok().map(|_| path)
        }
        _ => None,
    };
    if let Some(path) = path {
        let _ = tx.send(Event::Downloaded { chat, id, path }).await;
    }
    true
}
