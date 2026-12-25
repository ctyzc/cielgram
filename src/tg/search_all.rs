//! Поиск сообщений по всем чатам. Место, до которого дошли, хранит сам перебор grammers.

use grammers_client::{Client, client::GlobalSearchIter, peer::Peer, tl};

use super::{Refs, Tx, name_of, to_msg};
use crate::{
    model::{ChatKind, Event},
    msg_search::{Hit, Kind, PAGE},
};

static LAST: tokio::sync::Mutex<Option<((String, Kind), GlobalSearchIter)>> = tokio::sync::Mutex::const_new(None);

/// Перебор держит клиента прошлого аккаунта: следующий поиск начинаем заново.
pub(super) fn reset() {
    // Прежний поток уже остановлен, замок свободен.
    if let Ok(mut last) = LAST.try_lock() {
        *last = None;
    }
}

/// Отбор на стороне Telegram для вкладки поиска.
fn filter(kind: Kind) -> tl::enums::MessagesFilter {
    use tl::enums::MessagesFilter as F;
    match kind {
        Kind::Messages => F::InputMessagesFilterEmpty,
        Kind::Photos => F::InputMessagesFilterPhotos,
        Kind::Videos => F::InputMessagesFilterVideo,
        Kind::Links => F::InputMessagesFilterUrl,
        Kind::Music => F::InputMessagesFilterMusic,
    }
}

async fn page(client: &Client, refs: &Refs, query: &str, kind: Kind, more: bool) -> anyhow::Result<(Vec<Hit>, bool)> {
    let mut last = LAST.lock().await;
    if !more || last.as_ref().is_none_or(|((q, k), _)| q != query || *k != kind) {
        *last = Some(((query.to_string(), kind), client.search_all_messages().query(query).filter(filter(kind))));
    }
    let Some((_, it)) = last.as_mut() else { return Ok((Vec::new(), true)) };
    let mut out = Vec::new();
    while out.len() < PAGE {
        let Some(m) = it.next().await? else { return Ok((out, true)) };
        let msg = to_msg(&m);
        let mut chat = super::live::saved_chat(msg.chat_id);
        let mut readonly = false;
        if let Some(peer) = m.peer() {
            // У «Избранного» своё имя, его не заменяем своим.
            if !matches!(peer, Peer::User(u) if u.is_self()) {
                chat.name = name_of(peer);
                chat.kind = match peer {
                    Peer::User(u) if u.is_bot() => ChatKind::Bot,
                    Peer::User(u) if u.contact() => ChatKind::Contact,
                    Peer::User(_) => ChatKind::NonContact,
                    Peer::Channel(_) => ChatKind::Channel,
                    _ => ChatKind::Group,
                };
                chat.forum = matches!(peer, Peer::Group(g) if matches!(&g.raw, tl::enums::Chat::Channel(c) if c.forum));
                chat.username = peer.username().unwrap_or_default().to_string();
                readonly = matches!(peer, Peer::Channel(c) if !c.raw.creator && c.raw.admin_rights.is_none());
            }
        }
        if let Some(peer) = m.peer_ref().await.ok().flatten() {
            if let Ok(mut r) = refs.lock() {
                r.entry(msg.chat_id).or_insert(peer);
            }
        }
        out.push(Hit { chat, msg, readonly });
    }
    Ok((out, false))
}

pub(super) async fn run(client: &Client, tx: &Tx, refs: &Refs, query: String, kind: Kind, more: bool) {
    let result = page(client, refs, &query, kind, more).await.map_err(|e| e.to_string());
    let _ = tx.send(Event::SearchedAll { query, kind, result }).await;
}

/// Придуманные ответы: демо-сообщения первых четырёх чатов, в которых есть запрос.
pub(super) fn demo(query: &str, kind: Kind, from: usize) -> (Vec<Hit>, bool) {
    let names = ["Анна", "Рабочий чат", "Мама", "ciel dev"];
    if kind != Kind::Messages {
        let text = match kind {
            Kind::Photos => "Фото с прогулки",
            Kind::Videos => "Видео с дачи",
            Kind::Links => "https://example.com/page",
            _ => "Песня — Исполнитель",
        };
        let hits = (1..=3)
            .filter(|_| from == 0 && text.to_lowercase().contains(query))
            .map(|i| Hit {
                readonly: false,
                chat: crate::model::Chat { name: names[i - 1].into(), ..super::live::saved_chat(i as i64) },
                msg: crate::model::Msg { chat_id: i as i64, text: text.into(), date: 1_790_000_000 - 3600 * i as i64, ..crate::model::Msg::blank(100 + i as i32) },
            })
            .collect();
        return (hits, true);
    }
    let all: Vec<(i64, i32, String)> = (1..=30)
        .rev()
        .flat_map(|i| (1..=4).map(move |chat: i64| (chat, i)))
        .filter(|(_, i)| *i != 12)
        .map(|(chat, i)| {
            let text = if i % 3 == 0 { format!("Ответ номер {i}") } else { format!("Привет! Сообщение {i}: проверяем перенос длинной строки на русском языке в пузыре.") };
            (chat, i, text)
        })
        .filter(|(_, _, text)| text.to_lowercase().contains(query))
        .collect();
    let end = from + PAGE >= all.len();
    let hits = all
        .into_iter()
        .skip(from)
        .take(PAGE)
        .map(|(id, i, text)| Hit {
            readonly: false,
            chat: crate::model::Chat { name: names[(id - 1) as usize].into(), ..super::live::saved_chat(id) },
            msg: crate::model::Msg { chat_id: id, text, outgoing: i % 3 == 0, date: 1_790_000_000 - 60 * i64::from(31 - i), ..crate::model::Msg::blank(i) },
        })
        .collect();
    (hits, end)
}
