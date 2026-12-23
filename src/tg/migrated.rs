//! Узнаёт, из какой обычной группы получилась супергруппа, и направляет действия в нужный чат.

use anyhow::Context as _;
use grammers_client::{Client, message::Message, tl};
use grammers_session::types::{PeerAuth, PeerId, PeerKind, PeerRef};

use crate::{
    lang::tr,
    migrated::{Old, Shown, is_old, links, real},
};

/// Спрашивает один раз за запуск. Личные чаты и обычные группы ни из чего не получаются.
pub(super) async fn old(client: &Client, chat: i64, peer: PeerRef) -> anyhow::Result<Option<Old>> {
    if peer.id.kind() != PeerKind::Channel {
        return Ok(None);
    }
    if let Some(known) = links().get(chat) {
        return Ok(known);
    }
    let tl::enums::messages::ChatFull::Full(full) =
        client.invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() }).await?;
    let found = match full.full_chat {
        tl::enums::ChatFull::ChannelFull(c) => c.migrated_from_chat_id.and_then(|id| {
            Some(Old { chat: PeerId::chat(id)?.bot_api_dialog_id_unchecked(), max_id: c.migrated_from_max_id.unwrap_or(0) })
        }),
        _ => None,
    };
    links().set(chat, found);
    Ok(found)
}

pub(super) fn peer_of(old: Old) -> anyhow::Result<PeerRef> {
    let id = PeerId::chat(-old.chat).context(tr("чат не найден", "chat not found"))?;
    Ok(PeerRef { id, auth: PeerAuth::default() })
}

/// Куда и с каким номером идти за сообщением ленты.
pub(super) async fn route(client: &Client, chat: i64, peer: PeerRef, id: i32) -> anyhow::Result<(PeerRef, i32)> {
    if !is_old(id) {
        return Ok((peer, id));
    }
    let found = old(client, chat, peer).await?.context(tr("старая переписка недоступна", "the old history is unavailable"))?;
    Ok((peer_of(found)?, real(id)))
}

/// Под каким чатом и номерами это сообщение стоит в ленте.
pub(super) fn shown(m: &Message) -> Shown {
    let chat = m.peer_id().bot_api_dialog_id_unchecked();
    let reply_chat = match &m.raw {
        tl::enums::Message::Message(x) => match &x.reply_to {
            Some(tl::enums::MessageReplyHeader::Header(h)) => match &h.reply_to_peer_id {
                Some(tl::enums::Peer::Chat(c)) => PeerId::chat(c.chat_id).map(|p| p.bot_api_dialog_id_unchecked()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    let reply_to = super::forum::place(&m.raw).1;
    links().shown(chat, m.id(), reply_to, reply_chat)
}
