//! Поиск людей, групп и каналов по всему Telegram, переход по открытой ссылке и вступление.

use grammers_client::{Client, tl};
use grammers_session::types::{PeerAuth, PeerId, PeerRef};

use super::{Refs, Tx};
use crate::{
    find::Found,
    lang::tr,
    model::{Chat, ChatKind, Cmd, Event},
};

fn peer_id(p: &tl::enums::Peer) -> PeerId {
    match p {
        tl::enums::Peer::User(x) => PeerId::user_unchecked(x.user_id),
        tl::enums::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
        tl::enums::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
    }
}

/// Строка списка для найденного и ключ доступа к нему. `None` — в ответе нет самого участника.
fn describe(peer: &tl::enums::Peer, users: &[tl::enums::User], chats: &[tl::enums::Chat]) -> Option<(Found, PeerRef)> {
    let pid = peer_id(peer);
    let id = pid.bot_api_dialog_id_unchecked();
    let mut chat = super::live::saved_chat(id);
    let mut readonly = false;
    let (hash, outside) = match peer {
        tl::enums::Peer::User(x) => {
            let u = users.iter().find_map(|u| match u {
                tl::enums::User::User(u) if u.id == x.user_id => Some(u),
                _ => None,
            })?;
            if !u.is_self {
                chat.name = [u.first_name.as_deref(), u.last_name.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                chat.kind = if u.bot { ChatKind::Bot } else if u.contact { ChatKind::Contact } else { ChatKind::NonContact };
            }
            chat.username = u.username.clone().unwrap_or_default();
            (u.access_hash.unwrap_or(0), false)
        }
        _ => chats.iter().inspect(|c| {
            let same = match c {
                tl::enums::Chat::Channel(c) => pid == PeerId::channel_unchecked(c.id),
                tl::enums::Chat::Chat(c) => pid == PeerId::chat_unchecked(c.id),
                _ => false,
            };
            readonly |= same && !super::rights::can_write(c);
        }).find_map(|c| match c {
            tl::enums::Chat::Channel(c) if pid == PeerId::channel_unchecked(c.id) => {
                chat.name = c.title.clone();
                chat.kind = if c.broadcast { ChatKind::Channel } else { ChatKind::Group };
                chat.username = c.username.clone().unwrap_or_default();
                chat.forum = c.forum;
                Some((c.access_hash.unwrap_or(0), c.left))
            }
            tl::enums::Chat::Chat(c) if pid == PeerId::chat_unchecked(c.id) => {
                chat.name = c.title.clone();
                chat.kind = ChatKind::Group;
                Some((0, false))
            }
            _ => None,
        })?,
    };
    Some((Found { chat, outside, readonly }, PeerRef { id: pid, auth: PeerAuth::from_hash(hash) }))
}

fn remember(refs: &Refs, (found, peer): (Found, PeerRef)) -> Found {
    if let Ok(mut r) = refs.lock() {
        r.entry(found.chat.id).or_insert(peer);
    }
    found
}

/// Группа обсуждения из ответа Telegram: запись для окна и ключ доступа в общих адресах.
pub(super) fn discussion(refs: &Refs, peer: &tl::enums::Peer, chats: &[tl::enums::Chat]) -> Option<Found> {
    matches!(peer, tl::enums::Peer::Channel(_)).then(|| describe(peer, &[], chats)).flatten().map(|f| remember(refs, f))
}

async fn search(client: &Client, refs: &Refs, query: &str) -> anyhow::Result<Vec<Found>> {
    let request = tl::functions::contacts::Search { broadcasts: false, bots: false, q: query.to_string(), limit: 20 };
    let tl::enums::contacts::Found::Found(all) = client.invoke(&request).await?;
    let mut out: Vec<Found> = Vec::new();
    for peer in all.my_results.iter().chain(&all.results) {
        if let Some(found) = describe(peer, &all.users, &all.chats) {
            if !out.iter().any(|f| f.chat.id == found.0.chat.id) {
                out.push(remember(refs, found));
            }
        }
    }
    Ok(out)
}

async fn run_one(client: &Client, tx: &Tx, refs: &Refs, cmd: Cmd) -> anyhow::Result<()> {
    match cmd {
        Cmd::Find { query } => {
            let list = search(client, refs, &query).await?;
            let _ = tx.send(Event::Found { query, list }).await;
        }
        Cmd::OpenLink { username, msg } => {
            let missing = || anyhow::anyhow!(tf!("@{username} не найден", "@{username} not found"));
            let request = tl::functions::contacts::ResolveUsername { username: username.clone(), referer: None };
            let tl::enums::contacts::ResolvedPeer::Peer(all) = client.invoke(&request).await.map_err(|e| {
                if e.to_string().contains("USERNAME_") { missing() } else { e.into() }
            })?;
            let found = remember(refs, describe(&all.peer, &all.users, &all.chats).ok_or_else(missing)?);
            let _ = tx.send(Event::Open { found: Box::new(found), msg }).await;
        }
        Cmd::Join { chat } => {
            let peer = refs.lock().ok().and_then(|r| r.get(&chat).copied()).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            client.invoke(&tl::functions::channels::JoinChannel { channel: peer.into() }).await.map_err(|e| {
                if e.to_string().contains("INVITE_REQUEST_SENT") {
                    anyhow::anyhow!(tr("Заявка на вступление отправлена", "The request to join was sent"))
                } else {
                    e.into()
                }
            })?;
            let _ = tx.send(Event::Joined { chat }).await;
        }
        _ => {}
    }
    Ok(())
}

/// Выполняет команду поиска; `true` — список чатов изменился.
pub(super) async fn run(client: Client, tx: Tx, refs: Refs, cmd: Cmd) -> bool {
    let joining = matches!(cmd, Cmd::Join { .. });
    // Поиск идёт по мере набора: его отказ (например, «слишком часто») строкой ошибки не мешает.
    let quiet = matches!(cmd, Cmd::Find { .. });
    match run_one(&client, &tx, &refs, cmd).await {
        Ok(()) => joining,
        Err(e) => {
            if !quiet {
                let _ = tx.send(Event::Error(format!("{e}"))).await;
            }
            false
        }
    }
}

/// Придуманные ответы для демо: канал, где меня нет, и человек не из списка.
pub(super) fn demo(query: &str) -> Vec<Found> {
    let chat = |id, name: &str, kind, username: &str| Chat { id, name: name.into(), username: username.into(), kind, ..super::live::saved_chat(id) };
    let all = [
        Found { chat: chat(-1_000_000_000_200, "Канал о ciel", ChatKind::Channel, "ciel_news"), outside: true, readonly: true },
        Found { chat: chat(201, "Ciel Иванов", ChatKind::NonContact, "ciel_ivanov"), outside: false, readonly: false },
    ];
    all.into_iter().filter(|f| f.chat.username.contains(query) || f.chat.name.to_lowercase().contains(query)).collect()
}
