//! Выделенные сообщения (переслать, удалить) и очистка, удаление чата.

use grammers_client::{Client, tl};
use grammers_session::types::{PeerKind, PeerRef};

use std::collections::HashMap;

use super::{Tx, previews, to_msg};
use crate::{lang::tr, model::{Cmd, Event}};

pub(super) async fn run(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, cmd: Cmd) -> anyhow::Result<()> {
    let peer = |chat: i64| -> anyhow::Result<PeerRef> {
        refs.get(&chat).copied().ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))
    };
    match cmd {
        Cmd::ForwardMany { from, to, ids } => {
            let (source, target) = (peer(from)?, peer(to)?);
            // За один запрос Telegram берёт не больше ста.
            for part in ids.chunks(100) {
                for m in client.forward_messages(target, part, source).await?.into_iter().flatten() {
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
