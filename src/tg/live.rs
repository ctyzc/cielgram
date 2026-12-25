//! Изменения, сделанные с других устройств: реакции, закрепы и папки. И закрепление чата в списке.

use std::{collections::HashMap, path::{Path, PathBuf}};

use grammers_client::{Client, tl};
use grammers_session::types::{PeerId, PeerRef};

use super::{Refs, Tx, latest_pinned, load_folders, reaction_list};
use crate::{
    lang::tr,
    model::{Chat, ChatKind, Event},
};

pub(super) fn peer_id(p: &tl::enums::Peer) -> i64 {
    match p {
        tl::enums::Peer::User(x) => PeerId::user_unchecked(x.user_id),
        tl::enums::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
        tl::enums::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
    }
    .bot_api_dialog_id_unchecked()
}

/// То, что видно из самого обновления, без запросов.
pub(super) fn event(u: &tl::enums::Update) -> Option<Event> {
    use tl::enums::Update as U;
    match u {
        U::MessageReactions(x) => {
            let tl::enums::MessageReactions::Reactions(r) = &x.reactions;
            Some(Event::Reactions { chat: peer_id(&x.peer), id: x.msg_id, list: reaction_list(&r.results), min: r.min })
        }
        U::DialogPinned(x) => match &x.peer {
            tl::enums::DialogPeer::Peer(p) => Some(Event::PinnedChat { chat: peer_id(&p.peer), on: x.pinned }),
            _ => None,
        },
        // Папка 1 — архив, без папки — общий список.
        U::PinnedDialogs(x) if x.folder_id.unwrap_or(0) <= 1 => {
            let order = x.order.as_ref()?;
            let order = order.iter().filter_map(|p| match p {
                tl::enums::DialogPeer::Peer(p) => Some(peer_id(&p.peer)),
                _ => None,
            }).collect();
            Some(Event::PinOrder { order, archived: x.folder_id == Some(1) })
        }
        // Черновики тем форума и переписок внутри каналов пока не переносим.
        U::DraftMessage(x) if x.top_msg_id.is_none() && x.saved_peer_id.is_none() => {
            Some(Event::Drafts(vec![(peer_id(&x.peer), draft_text(&x.draft))]))
        }
        _ => None,
    }
}

pub(super) fn draft_text(d: &tl::enums::DraftMessage) -> String {
    match d {
        tl::enums::DraftMessage::Message(d) => d.message.clone(),
        tl::enums::DraftMessage::Empty(_) => String::new(),
    }
}

/// То, ради чего надо переспросить Telegram: папки и закреплённое сообщение чата.
pub(super) fn refresh(client: &Client, tx: &Tx, refs: &Refs, u: &tl::enums::Update, opened: i64) {
    use tl::enums::Update as U;
    let chat = match u {
        U::DialogFilter(_) | U::DialogFilterOrder(_) | U::DialogFilters => {
            let (client, tx) = (client.clone(), tx.clone());
            tokio::spawn(async move {
                if let Ok(folders) = load_folders(&client).await {
                    let _ = tx.send(Event::Folders(folders)).await;
                }
            });
            return;
        }
        // Порядок закреплённых поменялся, а новый в обновлении не прислан.
        U::PinnedDialogs(x) if x.order.is_none() && x.folder_id.unwrap_or(0) <= 1 => {
            let (client, tx, folder_id) = (client.clone(), tx.clone(), x.folder_id.unwrap_or(0));
            tokio::spawn(async move {
                let Ok(tl::enums::messages::PeerDialogs::Dialogs(d)) = client.invoke(&tl::functions::messages::GetPinnedDialogs { folder_id }).await else { return };
                let order = d.dialogs.iter().filter_map(|d| match d {
                    tl::enums::Dialog::Dialog(d) => Some(peer_id(&d.peer)),
                    _ => None,
                }).collect();
                let _ = tx.send(Event::PinOrder { order, archived: folder_id == 1 }).await;
            });
            return;
        }
        U::PinnedMessages(x) => peer_id(&x.peer),
        U::PinnedChannelMessages(x) => PeerId::channel_unchecked(x.channel_id).bot_api_dialog_id_unchecked(),
        _ => return,
    };
    // Только открытый чат: в остальных закреп спросят при открытии. Иначе после долгого
    // перерыва у большого аккаунта это пачка запросов разом.
    if chat != opened {
        return;
    }
    let Some(peer) = refs.lock().ok().and_then(|r| r.get(&chat).copied()) else { return };
    let (client, tx) = (client.clone(), tx.clone());
    tokio::spawn(async move {
        let msg = latest_pinned(&client, &tx, chat, peer).await;
        let _ = tx.send(Event::Pinned { chat, msg }).await;
    });
}

/// Закрепляет чат вверху списка или открепляет его.
pub(super) async fn pin_chat(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, chat: i64, on: bool) -> anyhow::Result<()> {
    let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
    let peer = tl::enums::InputDialogPeer::Peer(tl::types::InputDialogPeer { peer: peer.into() });
    if let Err(e) = client.invoke(&tl::functions::messages::ToggleDialogPin { pinned: on, peer }).await {
        if e.to_string().contains("PINNED_DIALOGS_TOO_MUCH") {
            anyhow::bail!(tr("Закреплено уже слишком много чатов: открепите один", "Too many pinned chats: unpin one first"));
        }
        return Err(e.into());
    }
    let _ = tx.send(Event::PinnedChat { chat, on }).await;
    Ok(())
}

/// «Избранное»: переписка с собой. В списке чатов его может ещё не быть.
pub(super) async fn open_saved(client: Client, tx: Tx, refs: Refs) {
    let found = async {
        let me = client.get_me().await?;
        let peer = me.to_ref().await.ok().flatten().ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
        anyhow::Ok((me.id().bot_api_dialog_id_unchecked(), peer))
    };
    let event = match found.await {
        Ok((id, peer)) => {
            if let Ok(mut r) = refs.lock() {
                r.insert(id, peer);
            }
            let _ = tx.send(Event::Myself(id)).await;
            Event::Open { found: Box::new(crate::find::Found { chat: saved_chat(id), outside: false, readonly: false }), msg: None }
        }
        Err(e) => Event::Error(format!("{e}")),
    };
    let _ = tx.send(event).await;
}

pub fn saved_name() -> &'static str {
    tr("Избранное", "Saved Messages")
}

/// Пустая запись списка для переписки с собой.
pub(super) fn saved_chat(id: i64) -> Chat {
    Chat { id, name: saved_name().into(), last_text: String::new(), last_date: 0, unread: 0, kind: ChatKind::Contact, last_out: false, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top: 0 }
}

/// Временные отключения звука, взведённые в этом запуске: аккаунт (его папка) и чат — и до
/// какого времени. Переключение аккаунта их не стирает: вернувшись, взводим таймеры заново.
static MUTES: std::sync::LazyLock<std::sync::Mutex<HashMap<(PathBuf, i64), i32>>> = std::sync::LazyLock::new(Default::default);

fn here(chat: i64) -> (PathBuf, i64) {
    (super::data().unwrap_or_default(), chat)
}

/// Звук поменяли по-другому: прежний срок больше не действует.
pub(super) fn forget_mute(chat: i64) {
    if let Ok(mut m) = MUTES.lock() {
        m.remove(&here(chat));
    }
}

/// Из аккаунта вышли: в его папке может оказаться другой.
pub fn forget_mutes(dir: &Path) {
    if let Ok(mut m) = MUTES.lock() {
        m.retain(|(d, _), _| d != dir);
    }
}

/// Сроки отключённых на время чатов этого аккаунта.
pub(super) fn muted_until(dir: &Path) -> HashMap<i64, i32> {
    MUTES.lock().map(|m| m.iter().filter(|((d, _), _)| d == dir).map(|((_, c), t)| (*c, *t)).collect()).unwrap_or_default()
}

/// Снова открыли аккаунт: таймеры пропали вместе с его прошлым потоком.
pub(super) fn rearm(tx: &Tx, dir: &Path) {
    let now = crate::days::now() as i32;
    for (chat, until) in muted_until(dir) {
        unmute_later(tx.clone(), chat, until, until.saturating_sub(now));
    }
}

/// Звук поменяли на другом устройстве: свой срок снимаем, если он там уже не тот.
pub(super) fn mute_changed(chat: i64, until: Option<i32>) {
    drop_mute(here(chat), until);
}

/// То же для аккаунта из папки `dir`, который сейчас не открыт.
pub(super) fn mute_changed_in(dir: &Path, chat: i64, until: Option<i32>) {
    drop_mute((dir.to_path_buf(), chat), until);
}

fn drop_mute(key: (PathBuf, i64), until: Option<i32>) {
    if let Ok(mut m) = MUTES.lock() {
        if m.get(&key).is_some_and(|t| Some(*t) != until) {
            m.remove(&key);
        }
    }
}

/// Выключает звук на время. Telegram вернёт его сам, а окно узнаёт об этом по своим часам.
pub(super) async fn mute_for(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, chat: i64, seconds: i32) -> anyhow::Result<()> {
    let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
    let until = (crate::days::now() as i32).saturating_add(seconds);
    client
        .invoke(&tl::functions::account::UpdateNotifySettings {
            peer: tl::enums::InputNotifyPeer::Peer(tl::types::InputNotifyPeer { peer: peer.into() }),
            settings: tl::enums::InputPeerNotifySettings::Settings(tl::types::InputPeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until: Some(until),
                sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_sound: None,
            }),
        })
        .await?;
    let _ = tx.send(Event::ChatFlags { chat, muted: Some(true), archived: None, unread_mark: None }).await;
    unmute_later(tx.clone(), chat, until, seconds);
    Ok(())
}

pub(super) fn unmute_later(tx: Tx, chat: i64, until: i32, seconds: i32) {
    let key = here(chat);
    if let Ok(mut m) = MUTES.lock() {
        m.insert(key.clone(), until);
    }
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(seconds.max(0) as u64)).await;
        let mine = MUTES.lock().is_ok_and(|mut m| {
            let mine = m.get(&key) == Some(&until);
            if mine {
                m.remove(&key);
            }
            mine
        });
        if mine {
            let _ = tx.send(Event::ChatFlags { chat, muted: Some(false), archived: None, unread_mark: None }).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{event, tl};
    use crate::model::Event;

    #[test]
    fn mute_times_belong_to_their_account() {
        let (one, two) = (std::path::Path::new("mute-test-1"), std::path::Path::new("mute-test-2"));
        super::MUTES.lock().unwrap().extend([((one.to_path_buf(), 5), 100), ((two.to_path_buf(), 5), 200)]);
        assert_eq!(super::muted_until(one), [(5, 100)].into());
        // Обновление неоткрытого аккаунта не задевает тот же номер чата у другого.
        super::mute_changed_in(one, 5, None);
        assert!(super::muted_until(one).is_empty());
        assert_eq!(super::muted_until(two), [(5, 200)].into());
        super::forget_mutes(one);
        assert!(super::muted_until(one).is_empty());
        assert_eq!(super::muted_until(two), [(5, 200)].into());
        super::forget_mutes(two);
    }

    #[test]
    fn other_devices() {
        let user = |id| tl::enums::Peer::User(tl::types::PeerUser { user_id: id });
        let dialog = |id| tl::enums::DialogPeer::Peer(tl::types::DialogPeer { peer: user(id) });
        let pinned = tl::enums::Update::DialogPinned(tl::types::UpdateDialogPinned { pinned: true, folder_id: None, peer: dialog(7) });
        assert!(matches!(event(&pinned), Some(Event::PinnedChat { chat: 7, on: true })));
        let order = |folder_id| tl::enums::Update::PinnedDialogs(tl::types::UpdatePinnedDialogs { folder_id, order: Some(vec![dialog(2), dialog(1)]) });
        assert!(matches!(event(&order(None)), Some(Event::PinOrder { order: o, archived: false }) if o == [2, 1]));
        // Порядок внутри архива общий список не трогает.
        assert!(matches!(event(&order(Some(1))), Some(Event::PinOrder { archived: true, .. })));
        assert!(event(&order(Some(2))).is_none());
    }
}
