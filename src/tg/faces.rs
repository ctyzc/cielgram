//! Фото авторов в группах и то, что есть только у постов канала: просмотры и подпись.

use std::collections::HashSet;

use grammers_client::{Client, message::Message, peer::Peer, tl};

use super::{DATA, Tx, save_sealed};
use crate::model::Event;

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
/// Не больше двух загрузок разом: фото авторов не должны задерживать остальное.
static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// Просит фото автора, если это человек, пишущий в группе.
pub(super) fn want(client: &Client, tx: &Tx, m: &Message) {
    let Some(sender @ Peer::User(_)) = m.sender() else { return };
    let id = sender.id().bot_api_dialog_id_unchecked();
    if m.outgoing() || id == m.peer_id().bot_api_dialog_id_unchecked() || !ASKED.lock().is_ok_and(|mut a| a.insert(id)) {
        return;
    }
    let Some(dir) = DATA.get().map(|d| d.join("avatars")) else { return };
    let path = dir.join(format!("{id}.jpg"));
    if std::fs::metadata(&path).is_ok_and(|f| f.len() > 0) {
        let _ = tx.try_send(Event::Avatar { chat: id, path });
        return;
    }
    let (client, tx, sender) = (client.clone(), tx.clone(), sender.clone());
    tokio::spawn(async move {
        let Ok(_permit) = GATE.acquire().await else { return };
        let Ok(Some(photo)) = sender.photo(false).await else { return };
        // Своё имя недокачанного: тот же человек может качаться и как собеседник из списка чатов.
        let part = path.with_extension("face.part");
        if save_sealed(&client, &photo, &part).await.is_ok() && std::fs::rename(&part, &path).is_ok() {
            let _ = tx.send(Event::Avatar { chat: id, path }).await;
        }
    });
}
