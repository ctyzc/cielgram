//! Выделенные сообщения (переслать, удалить) и очистка, удаление чата.

use grammers_client::{Client, tl};
use grammers_session::types::{PeerKind, PeerRef};

use std::collections::HashMap;

use super::{Tx, migrated, previews, to_msg};
use crate::{
    lang::tr,
    migrated::{is_old, real},
    model::{Cmd, Event},
};

pub(super) async fn run(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, cmd: Cmd) -> anyhow::Result<()> {
    let peer = |chat: i64| -> anyhow::Result<PeerRef> {
        refs.get(&chat).copied().ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))
    };
    match cmd {
        Cmd::ForwardMany { from, to, ids } => {
            let (source, target) = (peer(from)?, peer(to)?);
            // Сначала те, что из старой группы: они старше. За один запрос Telegram берёт не больше ста.
            let (old, new): (Vec<i32>, Vec<i32>) = ids.into_iter().partition(|id| is_old(*id));
            let mut parts = Vec::new();
            if let Some(first) = old.first() {
                let (old_source, _) = migrated::route(client, from, source, *first).await?;
                let old: Vec<i32> = old.iter().map(|id| real(*id)).collect();
                parts.extend(old.chunks(100).map(|part| (old_source, part.to_vec())));
            }
            parts.extend(new.chunks(100).map(|part| (source, part.to_vec())));
            for (source, part) in parts {
                for m in client.forward_messages(target, &part, source).await?.into_iter().flatten() {
                    if let Some(p) = previews() {
                        p.want(client, tx, to, &m);
                    }
                    let mut msg = to_msg(&m);
                    msg.chat_id = to;
                    let _ = tx.send(Event::New(msg)).await;
                }
            }
        }
        Cmd::DeleteMany { chat, ids, revoke } => {
            let peer = peer(chat)?;
            let (old, ids): (Vec<i32>, Vec<i32>) = ids.into_iter().partition(|id| is_old(*id));
            for part in old.chunks(100) {
                // В супергруппе окно обещает удаление у всех: и для старой части так же.
                client.invoke(&tl::functions::messages::DeleteMessages { revoke: true, id: part.iter().map(|id| real(*id)).collect() }).await?;
                let _ = tx.send(Event::Deleted { chat: Some(chat), ids: part.to_vec() }).await;
            }
            for part in ids.chunks(100) {
                if peer.id.kind() == PeerKind::Channel {
                    client.invoke(&tl::functions::channels::DeleteMessages { channel: peer.into(), id: part.to_vec() }).await?;
                } else {
                    client.invoke(&tl::functions::messages::DeleteMessages { revoke, id: part.to_vec() }).await?;
                }
                let _ = tx.send(Event::Deleted { chat: Some(chat), ids: part.to_vec() }).await;
            }
        }
        Cmd::ClearHistory { chat, revoke } => {
            let peer = peer(chat)?;
            if peer.id.kind() == PeerKind::Channel {
                // Супергруппе нужен номер, до которого чистить: берём последнее сообщение.
                if let Some(last) = client.iter_messages(peer).limit(1).next().await? {
                    client
                        .invoke(&tl::functions::channels::DeleteHistory { for_everyone: false, channel: peer.into(), max_id: last.id() })
                        .await?;
                }
                // Своя копия старой группы тоже чистится, иначе она всплывёт при прокрутке.
                if let Some(old) = migrated::old(client, chat, peer).await? {
                    history(client, migrated::peer_of(old)?, true, false).await?;
                }
            } else {
                history(client, peer, true, revoke).await?;
            }
            let _ = tx.send(Event::Cleared { chat }).await;
        }
        Cmd::DeleteChat { chat, revoke } => {
            let peer = peer(chat)?;
            match peer.id.kind() {
                PeerKind::Channel => {
                    client.invoke(&tl::functions::channels::LeaveChannel { channel: peer.into() }).await?;
                }
                PeerKind::Chat => {
                    client
                        .invoke(&tl::functions::messages::DeleteChatUser {
                            revoke_history: false,
                            chat_id: peer.into(),
                            user_id: tl::enums::InputUser::UserSelf,
                        })
                        .await?;
                    // Покинутая группа остаётся в списке, пока не стёрта переписка.
                    history(client, peer, false, false).await?;
                }
                _ => history(client, peer, false, revoke).await?,
            }
            let _ = tx.send(Event::ChatGone { chat }).await;
        }
        _ => {}
    }
    Ok(())
}

/// Стирает переписку личного чата или обычной группы; Telegram отдаёт её частями.
async fn history(client: &Client, peer: PeerRef, just_clear: bool, revoke: bool) -> anyhow::Result<()> {
    loop {
        let tl::enums::messages::AffectedHistory::History(done) = client
            .invoke(&tl::functions::messages::DeleteHistory { just_clear, revoke, peer: peer.into(), max_id: 0, min_date: None, max_date: None })
            .await?;
        if done.offset <= 0 {
            return Ok(());
        }
    }
}
