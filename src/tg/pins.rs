//! Закреплённые чаты папки и порядок закреплённых, как в Telegram Desktop.

use super::*;
use grammers_client::tl;
use grammers_session::types::PeerId;

/// Изменения идут по одному: папку читаем и пишем целиком, два сразу затёрли бы друг друга.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Номер чата из адресата в папке; `me` — мой номер.
pub(super) fn filter_peer(p: &tl::enums::InputPeer, me: i64) -> Option<i64> {
    use tl::enums::InputPeer as P;
    let id = match p {
        P::User(u) => PeerId::user_unchecked(u.user_id),
        P::Chat(c) => PeerId::chat_unchecked(c.chat_id),
        P::Channel(c) => PeerId::channel_unchecked(c.channel_id),
        P::PeerSelf => return Some(me),
        _ => return None,
    };
    Some(id.bot_api_dialog_id_unchecked())
}

fn filter_id(f: &tl::enums::DialogFilter) -> Option<i32> {
    match f {
        tl::enums::DialogFilter::Filter(x) => Some(x.id),
        tl::enums::DialogFilter::Chatlist(x) => Some(x.id),
        tl::enums::DialogFilter::Default => None,
    }
}

type Peers = Vec<tl::enums::InputPeer>;

/// Закреплённые, добавленные и исключённые (у общей папки по ссылке исключённых нет).
fn lists(f: &mut tl::enums::DialogFilter) -> Option<(&mut Peers, &mut Peers, Option<&mut Peers>)> {
    match f {
        tl::enums::DialogFilter::Filter(x) => Some((&mut x.pinned_peers, &mut x.include_peers, Some(&mut x.exclude_peers))),
        tl::enums::DialogFilter::Chatlist(x) => Some((&mut x.pinned_peers, &mut x.include_peers, None)),
        tl::enums::DialogFilter::Default => None,
    }
}

/// Закреплённый чат встаёт первым и из «добавленных» уходит; открепили — остаётся в папке.
fn pin_in_filter(f: &mut tl::enums::DialogFilter, peer: tl::enums::InputPeer, chat: i64, on: bool, me: i64) {
    let Some((pinned, include, exclude)) = lists(f) else { return };
    let other = |p: &tl::enums::InputPeer| filter_peer(p, me) != Some(chat);
    let was = pinned.len();
    pinned.retain(other);
    if on {
        include.retain(other);
        if let Some(exclude) = exclude {
            exclude.retain(other);
        }
        pinned.insert(0, peer);
    } else if pinned.len() != was && include.iter().all(other) {
        include.push(peer);
    }
}

/// То же, что `Folder::set_member`, в записи Telegram.
fn member_in_filter(f: &mut tl::enums::DialogFilter, peer: tl::enums::InputPeer, chat: i64, on: bool, me: i64) {
    let by_kind = matches!(f, tl::enums::DialogFilter::Filter(x) if x.contacts || x.non_contacts || x.groups || x.broadcasts || x.bots);
    let Some((pinned, include, exclude)) = lists(f) else { return };
    let other = |p: &tl::enums::InputPeer| filter_peer(p, me) != Some(chat);
    if on {
        if let Some(exclude) = exclude {
            exclude.retain(other);
        }
        if pinned.iter().all(other) && include.iter().all(other) {
            include.push(peer);
        }
    } else {
        pinned.retain(other);
        include.retain(other);
        if let Some(exclude) = exclude {
            if by_kind && exclude.iter().all(other) {
                exclude.push(peer);
            }
        }
    }
}

/// Новый порядок закреплённых; о ком `order` молчит, те остаются за названными.
fn reorder_filter(f: &mut tl::enums::DialogFilter, order: &[i64], me: i64) {
    let Some((pinned, _, _)) = lists(f) else { return };
    pinned.sort_by_key(|p| order.iter().position(|id| Some(*id) == filter_peer(p, me)).unwrap_or(usize::MAX));
}

async fn change_folder(client: &Client, folder: i32, change: impl FnOnce(&mut tl::enums::DialogFilter, i64)) -> anyhow::Result<()> {
    let me = client.get_me().await?.id().bot_api_dialog_id_unchecked();
    let tl::enums::messages::DialogFilters::Filters(list) = client.invoke(&tl::functions::messages::GetDialogFilters {}).await?;
    let mut filter = list
        .filters
        .into_iter()
        .find(|f| filter_id(f) == Some(folder))
        .ok_or_else(|| anyhow::anyhow!(tr("папка не найдена", "folder not found")))?;
    change(&mut filter, me);
    client.invoke(&tl::functions::messages::UpdateDialogFilter { id: folder, filter: Some(filter) }).await?;
    Ok(())
}

/// Telegram не принял изменение: на экране снова должно быть то, что у него.
async fn restore(client: &Client, tx: &Tx, folder: Option<i32>, archived: bool) {
    if folder.is_some() {
        if let Ok(folders) = load_folders(client).await {
            let _ = tx.send(Event::Folders(folders)).await;
        }
        return;
    }
    let folder_id = i32::from(archived);
    let Ok(tl::enums::messages::PeerDialogs::Dialogs(d)) = client.invoke(&tl::functions::messages::GetPinnedDialogs { folder_id }).await else { return };
    let order = d
        .dialogs
        .iter()
        .filter_map(|d| match d {
            tl::enums::Dialog::Dialog(d) => Some(live::peer_id(&d.peer)),
            _ => None,
        })
        .collect();
    let _ = tx.send(Event::PinOrder { order, archived }).await;
}

fn explain(e: anyhow::Error) -> anyhow::Error {
    let text = e.to_string();
    if text.contains("FILTER_INCLUDE_EMPTY") {
        anyhow::anyhow!(tr("В папке должен остаться хотя бы один чат", "A folder needs at least one chat"))
    } else if text.contains("PINNED_DIALOGS_TOO_MUCH") || text.contains("FILTER_INCLUDE_TOO_MUCH") {
        anyhow::anyhow!(tr("В папке уже слишком много чатов: уберите или открепите один", "Too many chats in the folder: remove or unpin one first"))
    } else {
        e
    }
}

pub(super) async fn pin_in_folder(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, folder: i32, chat: i64, on: bool) -> anyhow::Result<()> {
    let _turn = TURN.lock().await;
    let done = async {
        let peer: tl::enums::InputPeer = (*refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?).into();
        change_folder(client, folder, |f, me| pin_in_filter(f, peer, chat, on, me)).await
    }
    .await;
    if let Err(e) = done {
        restore(client, tx, Some(folder), false).await;
        return Err(explain(e));
    }
    Ok(())
}

pub(super) async fn member(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, folder: i32, chat: i64, on: bool) -> anyhow::Result<()> {
    let _turn = TURN.lock().await;
    let done = async {
        let peer: tl::enums::InputPeer = (*refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?).into();
        change_folder(client, folder, |f, me| member_in_filter(f, peer, chat, on, me)).await
    }
    .await;
    if let Err(e) = done {
        restore(client, tx, Some(folder), false).await;
        return Err(explain(e));
    }
    Ok(())
}

pub(super) async fn reorder(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, folder: Option<i32>, archived: bool, order: Vec<i64>) -> anyhow::Result<()> {
    let _turn = TURN.lock().await;
    let done = match folder {
        Some(folder) => change_folder(client, folder, |f, me| reorder_filter(f, &order, me)).await,
        None => {
            let order = order
                .iter()
                .filter_map(|id| refs.get(id))
                .map(|peer| tl::enums::InputDialogPeer::Peer(tl::types::InputDialogPeer { peer: (*peer).into() }))
                .collect();
            // Без `force`: чат, о котором здесь ещё не знают, открепиться не должен.
            let request = tl::functions::messages::ReorderPinnedDialogs { force: false, folder_id: i32::from(archived), order };
            client.invoke(&request).await.map(drop).map_err(Into::into)
        }
    };
    if let Err(e) = done {
        restore(client, tx, folder, archived).await;
        return Err(explain(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(id: i64) -> tl::enums::InputPeer {
        tl::enums::InputPeer::User(tl::types::InputPeerUser { user_id: id, access_hash: 1 })
    }

    fn folder(pinned: &[i64], include: &[i64], exclude: &[i64]) -> tl::enums::DialogFilter {
        tl::enums::DialogFilter::Chatlist(tl::types::DialogFilterChatlist {
            has_my_invites: false,
            title_noanimate: false,
            id: 2,
            title: tl::enums::TextWithEntities::Entities(tl::types::TextWithEntities { text: "п".into(), entities: Vec::new() }),
            emoticon: Some("x".into()),
            color: Some(3),
            pinned_peers: pinned.iter().copied().map(peer).collect(),
            include_peers: include.iter().chain(exclude).copied().map(peer).collect(),
        })
    }

    fn ids(f: &mut tl::enums::DialogFilter) -> (Vec<i64>, Vec<i64>) {
        let (pinned, include, _) = lists(f).unwrap();
        let ids = |p: &Peers| p.iter().filter_map(|p| filter_peer(p, 99)).collect();
        (ids(pinned), ids(include))
    }

    #[test]
    fn pinning_keeps_the_chat_in_the_folder() {
        let mut f = folder(&[1], &[2, 3], &[]);
        pin_in_filter(&mut f, peer(3), 3, true, 99);
        assert_eq!(ids(&mut f), (vec![3, 1], vec![2]));
        pin_in_filter(&mut f, peer(1), 1, false, 99);
        assert_eq!(ids(&mut f), (vec![3], vec![2, 1]));
        // Открепить незакреплённый: ничего не добавляется.
        pin_in_filter(&mut f, peer(7), 7, false, 99);
        assert_eq!(ids(&mut f), (vec![3], vec![2, 1]));
    }

    #[test]
    fn reorder_keeps_unnamed_pins() {
        let mut f = folder(&[1, 2, 3], &[], &[]);
        reorder_filter(&mut f, &[3, 1], 99);
        assert_eq!(ids(&mut f).0, [3, 1, 2]);
    }

    #[test]
    fn a_chat_moves_in_and_out_of_a_folder() {
        let mut f = folder(&[1], &[2], &[]);
        member_in_filter(&mut f, peer(3), 3, true, 0);
        member_in_filter(&mut f, peer(1), 1, true, 0);
        assert_eq!(ids(&mut f), (vec![1], vec![2, 3]));
        member_in_filter(&mut f, peer(1), 1, false, 0);
        member_in_filter(&mut f, peer(2), 2, false, 0);
        assert_eq!(ids(&mut f), (vec![], vec![3]));
    }
}
