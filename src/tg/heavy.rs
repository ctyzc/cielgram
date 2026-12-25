//! Тяжёлый демо-набор для замеров (`CIEL_DEMO_HEAVY=1`): тысяча чатов и переписка на двадцать тысяч
//! сообщений с фото, альбомами, стикерами и опросами. Никуда ничего не отправляется.

use std::path::PathBuf;

use super::{Tx, demo_media, demo_msg, demo_photo, demo_photo_size, poll_media, polls};
use crate::model::{Chat, ChatKind, Event, Msg, Reaction, Span, SpanKind};

/// Номер большой переписки.
pub const BIG: i64 = 999;
const CHATS: i64 = 1000;
const MESSAGES: i32 = 20_000;

pub fn on() -> bool {
    std::env::var_os("CIEL_DEMO_HEAVY").is_some()
}

fn chat(id: i64, name: String, i: i64) -> Chat {
    Chat {
        id,
        name,
        last_text: format!("Последнее сообщение номер {i}: довольно длинное, чтобы занять обе строки списка чатов"),
        last_date: 1_790_000_000 - 700 * i,
        unread: if i % 7 == 0 { (i % 90) as i32 } else { 0 },
        kind: match i % 4 {
            0 => ChatKind::Group,
            1 => ChatKind::Channel,
            2 => ChatKind::Bot,
            _ => ChatKind::Contact,
        },
        last_out: false, read_outbox: 0,
        pinned: false,
        muted: i % 5 == 0,
        archived: false,
        unread_mark: false,
        top: 0,
        forum: false,
        username: String::new(),
    }
}

/// Чаты в начало и в конец обычного демо-списка.
pub fn add_chats(chats: &mut Vec<Chat>) {
    let mut big = chat(BIG, "Большая переписка".into(), 0);
    big.kind = ChatKind::Group;
    big.read_outbox = MESSAGES;
    chats.insert(0, big);
    chats.extend((1..CHATS).map(|i| chat(1000 + i, format!("Собеседник номер {i}"), i)));
}

fn history(polls: &mut polls::Demo) -> Vec<Msg> {
    let poll = poll_media(polls.poll(BIG, polls::DEMO_IDS[0]));
    let words = "плавность прокрутки большой переписки проверяется на длинных и коротких сообщениях разной высоты ".repeat(4);
    (1..=MESSAGES)
        .map(|i| {
            let mut m = Msg {
                outgoing: i % 3 == 0,
                sender: if i % 3 == 0 { String::new() } else { format!("Участник {}", i % 17) },
                text: words.chars().take(12 + (i as usize * 37) % 260).collect(),
                date: 1_790_000_000 - 90 * i64::from(MESSAGES - i),
                read: true,
                reply_to: (i % 11 == 0).then(|| i - 5),
                edited: i % 29 == 0,
                ..demo_msg(BIG, i)
            };
            if i % 13 == 0 {
                m.reactions = vec![Reaction { emoji: "👍".into(), count: 3, mine: false }];
            }
            if i % 9 == 0 {
                m.spans = vec![Span { range: 0..m.text.char_indices().nth(8).map_or(m.text.len(), |c| c.0), kind: SpanKind::Bold }];
            }
            // Альбомы по четыре, фото, стикеры и опросы вперемешку с текстом.
            if i % 100 >= 96 {
                m.group = Some(i64::from(i / 100) + 1);
                m.media = demo_media(11);
                m.text.clear();
                m.spans.clear();
                m.reply_to = None;
            } else if i % 15 == 0 {
                m.media = demo_media(11).map(|mut p| {
                    (p.w, p.h) = demo_photo_size(26 + i % 5);
                    p
                });
            } else if i % 37 == 0 {
                m.media = demo_media(27);
                m.text.clear();
                m.spans.clear();
            } else if i % 151 == 0 {
                m.media = Some(poll.clone());
                m.text.clear();
                m.spans.clear();
                m.reactions.clear();
            }
            m
        })
        .collect()
}

/// Переписка и картинки к ней: последние шестьсот сообщений приходят с готовыми превью.
pub async fn open(tx: &Tx, polls: &mut polls::Demo) {
    let msgs = history(polls);
    let photos: Vec<PathBuf> = (26..=30).filter_map(demo_photo).collect();
    let sticker = crate::sticker::demo().into_iter().next().map(|(_, p)| p);
    let ready: Vec<(i32, PathBuf)> = msgs
        .iter()
        .rev()
        .take(600)
        .filter_map(|m| {
            let media = m.media.as_ref()?;
            match media.kind {
                crate::model::MediaKind::Photo => photos.get(m.id as usize % photos.len().max(1)).cloned(),
                crate::model::MediaKind::Sticker => sticker.clone(),
                _ => None,
            }
            .map(|p| (m.id, p))
        })
        .collect();
    let _ = tx.send(Event::History { chat: BIG, msgs, older: false }).await;
    for (id, path) in ready {
        let _ = tx.send(Event::MediaReady { chat: BIG, id, path }).await;
    }
}

/// Аватарки первым тремстам чатам.
pub async fn avatars(tx: &Tx) {
    let files: Vec<PathBuf> = (0..12u8)
        .filter_map(|n| {
            let path = std::env::temp_dir().join(format!("cielgram-rs-demo-avatar-{n}.png"));
            let pic = image::RgbImage::from_fn(160, 160, |x, y| image::Rgb([n * 20, x as u8, y as u8]));
            pic.save(&path).ok().map(|()| path)
        })
        .collect();
    for i in 1..=300i64 {
        if let Some(path) = files.get(i as usize % files.len().max(1)) {
            let _ = tx.send(Event::Avatar { chat: 1000 + i, path: path.clone() }).await;
        }
    }
}
