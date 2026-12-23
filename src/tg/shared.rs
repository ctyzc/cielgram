//! Общие медиа чата: счётчики по вкладкам и страницы поиска с фильтром.

use std::collections::HashMap;

use grammers_client::{Client, tl};
use grammers_session::types::PeerRef;

use super::{Tx, migrated, previews, to_msg};
use crate::lang::tr;
use crate::migrated::{is_old, real};
use crate::model::Event;
use crate::shared::{PAGE, Reply, Request, Tab};

fn filter(tab: Tab) -> tl::enums::MessagesFilter {
    use tl::enums::MessagesFilter as F;
    match tab {
        Tab::Media => F::InputMessagesFilterPhotoVideo,
        Tab::Files => F::InputMessagesFilterDocument,
        Tab::Links => F::InputMessagesFilterUrl,
        Tab::Music => F::InputMessagesFilterMusic,
        Tab::Voice => F::InputMessagesFilterVoice,
    }
}

pub async fn run(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, request: Request) {
    let missing = || tr("чат не найден", "chat not found").to_string();
    let reply = match request {
        Request::Counts { chat } => {
            let counts = match refs.get(&chat) {
                Some(peer) => counts(client, chat, *peer).await.map_err(|e| e.to_string()),
                None => Err(missing()),
            };
            Reply::Counts { chat, counts }
        }
        Request::Page { chat, tab, before } => {
            let result = match refs.get(&chat) {
                Some(peer) => page(client, tx, *peer, chat, tab, before).await.map_err(|e| e.to_string()),
                None => Err(missing()),
            };
            Reply::Page { chat, tab, before, result }
        }
    };
    let _ = tx.send(Event::Shared(reply)).await;
}

async fn counts(client: &Client, chat: i64, peer: PeerRef) -> anyhow::Result<[i32; 5]> {
    let request = tl::functions::messages::GetSearchCounters {
        peer: peer.into(),
        saved_peer_id: None,
        top_msg_id: None,
        filters: Tab::ALL.into_iter().map(filter).collect(),
    };
    let mut found = client.invoke(&request).await?;
    // Вместе со старой группой; не вышло узнать — считаем без неё.
    if let Ok(Some(old)) = migrated::old(client, chat, peer).await {
        let request = tl::functions::messages::GetSearchCounters { peer: migrated::peer_of(old)?.into(), ..request };
        found.extend(client.invoke(&request).await.unwrap_or_default());
    }
    let mut out = [0; 5];
    for tl::enums::messages::SearchCounter::Counter(c) in found {
        if let Some(tab) = Tab::ALL.into_iter().find(|t| filter(*t) == c.filter) {
            out[tab.index()] += c.count;
        }
    }
    Ok(out)
}

async fn search(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, tab: Tab, offset: i32, limit: usize, msgs: &mut Vec<crate::model::Msg>) -> anyhow::Result<()> {
    let mut it = client.search_messages(peer).filter(filter(tab)).offset_id(offset).limit(limit);
    while let Some(m) = it.next().await? {
        // Миниатюры нужны только сетке и карточкам ссылок.
        if matches!(tab, Tab::Media | Tab::Files | Tab::Links) {
            if let Some(p) = previews() {
                p.want(client, tx, chat, &m);
            }
        }
        msgs.push(to_msg(&m));
    }
    Ok(())
}

async fn page(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, tab: Tab, before: i32) -> anyhow::Result<(Vec<crate::model::Msg>, bool)> {
    let mut msgs = Vec::new();
    if !is_old(before) {
        search(client, tx, peer, chat, tab, before, PAGE, &mut msgs).await?;
    }
    // Кончилось в супергруппе — дальше группа, из которой она получилась.
    if msgs.len() < PAGE {
        let offset = if is_old(before) { real(before) } else { 0 };
        let limit = PAGE - msgs.len();
        let joined = async {
            let Some(old) = migrated::old(client, chat, peer).await? else { return Ok(()) };
            search(client, tx, migrated::peer_of(old)?, chat, tab, offset, limit, &mut msgs).await
        };
        let joined: anyhow::Result<()> = joined.await;
        if let Err(e) = joined {
            if msgs.is_empty() {
                return Err(e);
            }
            // Покажем что есть; следующий запрос скажет об отказе.
            return Ok((msgs, false));
        }
    }
    let end = msgs.len() < PAGE;
    Ok((msgs, end))
}
