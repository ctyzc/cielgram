//! Фото авторов в группах и то, что есть только у постов канала: просмотры и подпись.

use std::{collections::HashSet, sync::Arc};

use grammers_client::{Client, message::Message, peer::Peer, tl};
use grammers_session::{Session as _, storages::SqliteSession, types::PeerId};

use super::{Tx, data, fetch_photo};
use crate::model::Event;

/// Сессия открытого аккаунта.
static SESSION: std::sync::Mutex<Option<Arc<SqliteSession>>> = std::sync::Mutex::new(None);
/// Комментаторы, чьи имена уже спрошены.
static NAMED: std::sync::LazyLock<std::sync::Mutex<HashSet<i64>>> = std::sync::LazyLock::new(Default::default);

/// Сессия хранит ключи доступа встреченных людей: по ним берутся фото комментаторов.
pub(super) fn remember_session(session: Arc<SqliteSession>) {
    if let Ok(mut s) = SESSION.lock() {
        *s = Some(session);
    }
}

pub(super) fn peer_id(peer: &tl::enums::Peer) -> PeerId {
    match peer {
        tl::enums::Peer::User(x) => PeerId::user_unchecked(x.user_id),
        tl::enums::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
        tl::enums::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
    }
}

/// Кружки у комментариев: имя и фото последних комментаторов поста.
pub(super) fn want_repliers(client: &Client, tx: &Tx, m: &Message) {
    let tl::enums::Message::Message(raw) = &m.raw else { return };
    let Some(tl::enums::MessageReplies::Replies(r)) = &raw.replies else { return };
    let Some(session) = SESSION.lock().ok().and_then(|s| s.clone()) else { return };
    let Some(dir) = data().map(|d| d.join("avatars")) else { return };
    for peer in r.recent_repliers.iter().flatten().take(3) {
        let peer = peer_id(peer);
        let id = peer.bot_api_dialog_id_unchecked();
        if !NAMED.lock().is_ok_and(|mut a| a.insert(id)) {
            continue;
        }
        let path = dir.join(format!("{id}.jpg"));
        let (client, tx, session) = (client.clone(), tx.clone(), Arc::clone(&session));
        tokio::spawn(async move {
            let Ok(permit) = GATE.acquire().await else { return };
            let Ok(Some(known)) = session.peer_ref(peer).await else { return };
            let Ok(found) = client.resolve_peer(known).await else { return };
            let _ = tx.send(Event::Face { id, name: found.name().unwrap_or_default().to_string() }).await;
            if std::fs::metadata(&path).is_ok_and(|f| f.len() > 0) {
                let _ = tx.send(Event::Avatar { chat: id, path }).await;
                return;
            }
            drop(permit);
            match fetch_photo(&client, &found, &path, &GATE, Default::default()).await {
                Ok(true) => {
                    let _ = tx.send(Event::Avatar { chat: id, path }).await;
                }
                Ok(false) => {}
                Err(()) => {
                    if let Ok(mut n) = NAMED.lock() {
                        n.remove(&id);
                    }
                }
            }
        });
    }
}

pub(super) fn views(m: &Message) -> i32 {
    match &m.raw {
        tl::enums::Message::Message(x) => x.views.unwrap_or(0),
        _ => 0,
    }
}

pub(super) fn signature(m: &Message) -> String {
    match &m.raw {
        tl::enums::Message::Message(x) => x.post_author.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

/// Уже спрошенные в этом запуске.
static ASKED: std::sync::LazyLock<std::sync::Mutex<HashSet<i64>>> = std::sync::LazyLock::new(Default::default);
pub(super) fn reset() {
    // Сессию прежнего аккаунта не держим: иначе её файл останется открытым.
    if let Ok(mut s) = SESSION.lock() {
        *s = None;
    }
    if let Ok(mut n) = NAMED.lock() {
        n.clear();
    }
    if let Ok(mut a) = ASKED.lock() {
        a.clear();
    }
}

/// Не больше двух загрузок разом: фото авторов не должны задерживать остальное.
static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// Просит фото автора, если это человек, пишущий в группе.
pub(super) fn want(client: &Client, tx: &Tx, m: &Message) {
    let Some(sender @ Peer::User(_)) = m.sender() else { return };
    let id = sender.id().bot_api_dialog_id_unchecked();
    if m.outgoing() || id == m.peer_id().bot_api_dialog_id_unchecked() || !ASKED.lock().is_ok_and(|mut a| a.insert(id)) {
        return;
    }
    let Some(dir) = data().map(|d| d.join("avatars")) else { return };
    let path = dir.join(format!("{id}.jpg"));
    if std::fs::metadata(&path).is_ok_and(|f| f.len() > 0) {
        let _ = tx.try_send(Event::Avatar { chat: id, path });
        return;
    }
    let (client, tx, sender) = (client.clone(), tx.clone(), sender.clone());
    tokio::spawn(async move {
        match fetch_photo(&client, &sender, &path, &GATE, Default::default()).await {
            Ok(true) => {
                let _ = tx.send(Event::Avatar { chat: id, path }).await;
            }
            Ok(false) => {}
            // Следующее его сообщение спросит фото ещё раз.
            Err(()) => {
                if let Ok(mut a) = ASKED.lock() {
                    a.remove(&id);
                }
            }
        }
    });
}
