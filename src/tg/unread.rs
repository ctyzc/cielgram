//! Место, до которого прочитано: окно переписки вокруг него, следующие порции и отметка.

use std::collections::HashMap;

use grammers_client::{Client, session::types::PeerRef, tl};

use super::{Refs, Tx, previews, to_msg};
use crate::model::{Event, Msg};

/// Сколько сообщений берём за раз.
pub(super) const PAGE: i32 = 40;
/// Из них прочитанных — над чертой «Непрочитанные».
const BEFORE: i32 = 10;

/// Сообщения по правилам `messages.getHistory`: с номерами меньше `offset_id`,
/// сдвинутые на `add_offset` в сторону новых. От старых к новым.
async fn window(client: &Client, tx: &Tx, chat: i64, peer: PeerRef, offset_id: i32, add_offset: i32) -> anyhow::Result<Vec<Msg>> {
    let found = client
        .invoke(&tl::functions::messages::GetHistory { peer: peer.into(), offset_id, offset_date: 0, add_offset, limit: PAGE, max_id: 0, min_id: 0, hash: 0 })
        .await?;
    let raw = match found {
        tl::enums::messages::Messages::Messages(m) => m.messages,
        tl::enums::messages::Messages::Slice(m) => m.messages,
        tl::enums::messages::Messages::ChannelMessages(m) => m.messages,
        tl::enums::messages::Messages::NotModified(_) => Vec::new(),
    };
    let ids: Vec<i32> = raw.iter().map(tl::enums::Message::id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut msgs = Vec::new();
    for m in client.get_messages_by_id(peer, &ids).await?.into_iter().flatten() {
        if let Some(p) = previews() {
            p.want(client, tx, chat, &m);
        }
        msgs.push(to_msg(&m));
    }
    msgs.sort_by_key(|m| m.id);
    Ok(msgs)
}

/// Окно вокруг отметки: немного прочитанного и начало непрочитанного.
async fn around(client: &Client, tx: &Tx, refs: &Refs, chat: i64, mark: i32) -> anyhow::Result<()> {
    let Some(peer) = refs.lock().ok().and_then(|r| r.get(&chat).copied()) else { return Ok(()) };
    let msgs = window(client, tx, chat, peer, mark.saturating_add(1), BEFORE - PAGE).await?;
    // Новых пришло меньше, чем просили: это конец переписки.
    let end = msgs.iter().filter(|m| m.id > mark).count() < (PAGE - BEFORE) as usize;
    let _ = tx.send(Event::UnreadAt { chat, msgs, mark, end }).await;
    Ok(())
}

async fn newer(client: &Client, tx: &Tx, refs: &Refs, chat: i64, after: i32) -> anyhow::Result<()> {
    let Some(peer) = refs.lock().ok().and_then(|r| r.get(&chat).copied()) else { return Ok(()) };
    let mut msgs = window(client, tx, chat, peer, after.saturating_add(1), -PAGE).await?;
    msgs.retain(|m| m.id > after);
    let end = msgs.len() < PAGE as usize;
    let _ = tx.send(Event::Newer { chat, after, msgs, end }).await;
    Ok(())
}

pub(super) async fn run_around(client: Client, tx: Tx, refs: Refs, chat: i64, mark: i32) {
    if let Err(e) = around(&client, &tx, &refs, chat, mark).await {
        let _ = tx.send(Event::Error(format!("{e}"))).await;
    }
}

pub(super) async fn run_newer(client: Client, tx: Tx, refs: Refs, chat: i64, after: i32) {
    if let Err(e) = newer(&client, &tx, &refs, chat, after).await {
        let _ = tx.send(Event::Error(format!("{e}"))).await;
    }
}

/// Прочитано до `max_id`. В режиме призрака ничего не уходит.
pub(super) async fn read_up_to(client: &Client, refs: &HashMap<i64, PeerRef>, chat: i64, max_id: i32) -> anyhow::Result<()> {
    if crate::settings::ghost() || crate::migrated::is_old(max_id) {
        return Ok(());
    }
    let Some(peer) = refs.get(&chat).copied() else { return Ok(()) };
    if peer.id.kind() == grammers_client::session::types::PeerKind::Channel {
        client.invoke(&tl::functions::channels::ReadHistory { channel: peer.into(), max_id }).await?;
    } else {
        client.invoke(&tl::functions::messages::ReadHistory { peer: peer.into(), max_id }).await?;
    }
    Ok(())
}

/// Демо с CIEL_DEMO_UNREAD: переписка первого чата длиной 200 сообщений.
pub(super) mod demo {
    use super::*;

    pub const LAST: i32 = 200;

    /// Сколько непрочитанных просили.
    pub fn count() -> Option<i32> {
        std::env::var("CIEL_DEMO_UNREAD").ok()?.parse().ok()
    }

    pub fn msgs(from: i32, to: i32) -> Vec<Msg> {
        (from.max(1)..=to.min(LAST))
            .map(|i| Msg { text: format!("Сообщение номер {i}"), date: 1_790_000_000 - 60 * i64::from(LAST - i), ..Msg::blank(i) })
            .collect()
    }

    pub async fn around(tx: &Tx, chat: i64, mark: i32) {
        let msgs = msgs(mark - BEFORE + 1, mark + PAGE - BEFORE);
        let _ = tx.send(Event::UnreadAt { chat, msgs, mark, end: mark + PAGE - BEFORE >= LAST }).await;
    }

    pub async fn newer(tx: &Tx, chat: i64, after: i32) {
        let msgs = msgs(after + 1, after + PAGE);
        let _ = tx.send(Event::Newer { chat, after, msgs, end: after + PAGE >= LAST }).await;
    }
}
