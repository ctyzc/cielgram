//! Поиск сообщений по всем чатам. Место, до которого дошли, хранит сам перебор grammers.

use grammers_client::{Client, client::GlobalSearchIter, peer::Peer};

use super::{Refs, Tx, name_of, to_msg};
use crate::{
    model::{ChatKind, Event},
    msg_search::{Hit, PAGE},
};

static LAST: tokio::sync::Mutex<Option<(String, GlobalSearchIter)>> = tokio::sync::Mutex::const_new(None);

/// Перебор держит клиента прошлого аккаунта: следующий поиск начинаем заново.
pub(super) fn reset() {
    // Прежний поток уже остановлен, замок свободен.
    if let Ok(mut last) = LAST.try_lock() {
        *last = None;
    }
}

async fn page(client: &Client, refs: &Refs, query: &str, more: bool) -> anyhow::Result<(Vec<Hit>, bool)> {
    let mut last = LAST.lock().await;
    if !more || last.as_ref().is_none_or(|(q, _)| q != query) {
        *last = Some((query.to_string(), client.search_all_messages().query(query)));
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
                chat.forum = matches!(peer, Peer::Group(g) if matches!(&g.raw, grammers_client::tl::enums::Chat::Channel(c) if c.forum));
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

pub(super) async fn run(client: &Client, tx: &Tx, refs: &Refs, query: String, more: bool) {
    let result = page(client, refs, &query, more).await.map_err(|e| e.to_string());
    let _ = tx.send(Event::SearchedAll { query, result }).await;
}

/// Придуманные ответы: демо-сообщения первых четырёх чатов, в которых есть запрос.
pub(super) fn demo(query: &str, from: usize) -> (Vec<Hit>, bool) {
    let names = ["Анна", "Рабочий чат", "Мама", "ciel dev"];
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
