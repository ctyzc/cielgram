//! Реакции: список сервера, ограничения чата и отправка.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use grammers_client::{Client, session::types::PeerRef, tl};

use crate::reactions::{self, Allowed, Offer};

/// Общее для всех чатов.
#[derive(Clone, Default)]
struct Catalog {
    premium: bool,
    myself: i64,
    standard: Vec<String>,
    favorite: Vec<String>,
}

static CATALOG: Mutex<Option<(Instant, Catalog)>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(600);

/// Другой аккаунт: Premium, частые реакции и «Избранное» у него свои.
pub(super) fn reset() {
    if let Ok(mut c) = CATALOG.lock() {
        *c = None;
    }
}

pub(super) fn name(r: &tl::enums::Reaction) -> Option<String> {
    match r {
        tl::enums::Reaction::Emoji(e) => Some(e.emoticon.clone()),
        tl::enums::Reaction::CustomEmoji(e) => Some(reactions::custom(e.document_id)),
        // Платные (звёзды) не показываем: это траты.
        tl::enums::Reaction::Empty | tl::enums::Reaction::Paid => None,
    }
}

fn raw(reaction: String) -> tl::enums::Reaction {
    match reactions::custom_id(&reaction) {
        Some(document_id) => tl::types::ReactionCustomEmoji { document_id }.into(),
        None => tl::types::ReactionEmoji { emoticon: reaction }.into(),
    }
}

async fn me(client: &Client) -> anyhow::Result<(i64, bool)> {
    let me = client.get_me().await?;
    let tl::enums::User::User(user) = &me.raw else { anyhow::bail!("no user") };
    Ok((user.id, user.premium))
}

async fn catalog(client: &Client) -> anyhow::Result<Catalog> {
    if let Some((at, found)) = CATALOG.lock().ok().and_then(|c| c.clone())
        && at.elapsed() < FRESH
    {
        return Ok(found);
    }
    let (myself, premium) = me(client).await?;
    let tl::enums::messages::AvailableReactions::Reactions(found) =
        client.invoke(&tl::functions::messages::GetAvailableReactions { hash: 0 }).await?
    else {
        anyhow::bail!("no reactions")
    };
    let standard = found
        .reactions
        .into_iter()
        .filter_map(|tl::enums::AvailableReaction::Reaction(r)| (!r.inactive && (premium || !r.premium)).then_some(r.reaction))
        .collect();
    // Без частых и недавних меню всё равно работает.
    let mut favorite = Vec::new();
    let top = client.invoke(&tl::functions::messages::GetTopReactions { limit: 20, hash: 0 }).await;
    let recent = client.invoke(&tl::functions::messages::GetRecentReactions { limit: 30, hash: 0 }).await;
    for list in [top, recent].into_iter().flatten() {
        if let tl::enums::messages::Reactions::Reactions(list) = list {
            favorite.extend(list.reactions.iter().filter_map(name));
        }
    }
    let catalog = Catalog { premium, myself, standard, favorite };
    if let Ok(mut c) = CATALOG.lock() {
        *c = Some((Instant::now(), catalog.clone()));
    }
    Ok(catalog)
}

/// Ограничения чата и его предел разных реакций.
async fn allowed(client: &Client, peer: PeerRef) -> anyhow::Result<(Allowed, usize)> {
    use grammers_client::session::types::PeerKind;
    use tl::enums::{ChatFull as F, ChatReactions as C};
    let answer = match peer.id.kind() {
        // В личных чатах ограничений нет.
        PeerKind::User => return Ok((Allowed::All { custom: true }, reactions::UNIQUE)),
        PeerKind::Channel => client.invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() }).await?,
        PeerKind::Chat => client.invoke(&tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id().context("no chat")? }).await?,
    };
    let tl::enums::messages::ChatFull::Full(found) = answer;
    let (available, limit) = match found.full_chat {
        F::Full(f) => (f.available_reactions, f.reactions_limit),
        F::ChannelFull(f) => (f.available_reactions, f.reactions_limit),
        _ => anyhow::bail!("no chat"),
    };
    let allowed = match available {
        None | Some(C::None) => Allowed::Off,
        Some(C::All(a)) => Allowed::All { custom: a.allow_custom },
        Some(C::Some(s)) => Allowed::Some(s.reactions.iter().filter_map(name).collect()),
    };
    Ok((allowed, limit.map_or(reactions::UNIQUE, |n| n.max(1) as usize)))
}

/// Что предложить в этом чате. Не вышло узнать — прежние шесть: лишнее сервер всё равно не примет.
pub(super) async fn offer(client: &Client, chat: i64, peer: PeerRef) -> Offer {
    let found = async {
        let catalog = catalog(client).await?;
        let (allowed, unique) = allowed(client, peer).await?;
        anyhow::Ok(reactions::offer(&allowed, &catalog.standard, &catalog.favorite, catalog.premium, chat == catalog.myself, unique))
    };
    found.await.unwrap_or_else(|_| {
        let six = ["👍", "❤", "😂", "🔥", "😮", "😢"].map(String::from).to_vec();
        reactions::offer(&Allowed::All { custom: false }, &six, &[], false, false, reactions::UNIQUE)
    })
}

/// Ставит или снимает реакцию, не теряя остальные свои (у Premium их до трёх).
pub(super) async fn send(client: &Client, peer: PeerRef, msg_id: i32, emoji: String, remove: bool, recent: bool) -> anyhow::Result<()> {
    let premium = catalog(client).await.is_ok_and(|c| c.premium);
    let message = client.get_messages_by_id(peer, &[msg_id]).await?.into_iter().flatten().next();
    let mut mine: Vec<(i32, String)> = Vec::new();
    if let Some(tl::enums::Message::Message(x)) = message.as_ref().map(|m| &m.raw)
        && let Some(tl::enums::MessageReactions::Reactions(r)) = &x.reactions
    {
        for tl::enums::ReactionCount::Count(c) in &r.results {
            if let (Some(order), Some(n)) = (c.chosen_order, name(&c.reaction)) {
                mine.push((order, n));
            }
        }
    }
    mine.sort();
    let mine = mine.into_iter().map(|(_, n)| n).collect();
    let set = reactions::next_set(mine, &emoji, remove, if premium { 3 } else { 1 });
    client
        .invoke(&tl::functions::messages::SendReaction {
            big: false,
            add_to_recent: recent && !remove,
            peer: peer.into(),
            msg_id,
            reaction: Some(set.into_iter().map(raw).collect()),
        })
        .await?;
    Ok(())
}
