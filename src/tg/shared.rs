//! Общие медиа чата: счётчики по вкладкам и страницы поиска с фильтром.

use std::collections::HashMap;

use grammers_client::{Client, tl};
use grammers_session::types::PeerRef;

use super::{Tx, previews, to_msg};
use crate::lang::tr;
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
                Some(peer) => counts(client, *peer).await.map_err(|e| e.to_string()),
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

async fn counts(client: &Client, peer: PeerRef) -> anyhow::Result<[i32; 5]> {
    let request = tl::functions::messages::GetSearchCounters {
        peer: peer.into(),
        saved_peer_id: None,
        top_msg_id: None,
        filters: Tab::ALL.into_iter().map(filter).collect(),
    };
    let found = client.invoke(&request).await?;
    let mut out = [0; 5];
    for tl::enums::messages::SearchCounter::Counter(c) in found {
        if let Some(tab) = Tab::ALL.into_iter().find(|t| filter(*t) == c.filter) {
            out[tab.index()] = c.count;
        }
    }
    Ok(out)
}

async fn page(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, tab: Tab, before: i32) -> anyhow::Result<(Vec<crate::model::Msg>, bool)> {
    let mut it = client.search_messages(peer).filter(filter(tab)).offset_id(before).limit(PAGE);
    let mut msgs = Vec::new();
    while let Some(m) = it.next().await? {
        // Миниатюры нужны только сетке и карточкам ссылок.
        if matches!(tab, Tab::Media | Tab::Files | Tab::Links) {
            if let Some(p) = previews() {
                p.want(client, tx, chat, &m);
            }
        }
        msgs.push(to_msg(&m));
    }
    let end = msgs.len() < PAGE;
    Ok((msgs, end))
}
