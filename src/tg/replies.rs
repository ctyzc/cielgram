//! Чат «Ответы» на стороне Telegram: из какой группы пришёл ответ и где он там лежит.

use std::collections::HashMap;

use grammers_client::{Client, tl};
use grammers_session::types::PeerRef;

use super::{Refs, Tx, find, to_msg};
use crate::{
    find::Found,
    lang::tr,
    model::{Cmd, Event, Msg},
    replies::{CHAT, Reply, Request, Source},
};

/// Где в группе лежит ответ и на что он отвечает.
struct Origin {
    id: i32,
    found: Found,
    peer: PeerRef,
    /// Номер ответа в группе.
    msg: i32,
    /// Номер моего сообщения там же.
    reply_to: Option<i32>,
    /// Выделенная часть, если отвечали с цитатой.
    quote: Option<String>,
}

async fn origins(client: &Client, refs: &Refs, ids: &[i32]) -> anyhow::Result<Vec<Origin>> {
    let id = ids.iter().map(|&id| tl::types::InputMessageId { id }.into()).collect();
    let answer = client.invoke(&tl::functions::messages::GetMessages { id }).await?;
    use tl::enums::messages::Messages as M;
    let (messages, chats) = match answer {
        M::Messages(x) => (x.messages, x.chats),
        M::Slice(x) => (x.messages, x.chats),
        M::ChannelMessages(x) => (x.messages, x.chats),
        M::NotModified(_) => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    for m in messages {
        let tl::enums::Message::Message(m) = m else { continue };
        let Some(tl::enums::MessageFwdHeader::Header(f)) = m.fwd_from else { continue };
        let (Some(peer), Some(msg)) = (f.saved_from_peer, f.saved_from_msg_id) else { continue };
        let Some(found) = find::room(refs, &peer, &chats) else { continue };
        let Some(peer) = refs.lock().ok().and_then(|r| r.get(&found.chat.id).copied()) else { continue };
        let (reply_to, quote) = match m.reply_to {
            Some(tl::enums::MessageReplyHeader::Header(h)) => (h.reply_to_msg_id, h.quote_text.filter(|t| !t.is_empty())),
            _ => (None, None),
        };
        out.push(Origin { id: m.id, found, peer, msg, reply_to, quote });
    }
    Ok(out)
}

/// Сообщения группы по номерам. Ошибка не страшна: тогда цитата будет без текста.
async fn load(client: &Client, peer: PeerRef, ids: &[i32]) -> HashMap<i32, Msg> {
    let found = client.get_messages_by_id(peer, ids).await.unwrap_or_default();
    found.into_iter().flatten().map(|m| (m.id(), to_msg(&m))).collect()
}

async fn sources(client: &Client, refs: &Refs, ids: &[i32]) -> anyhow::Result<Vec<(i32, Source)>> {
    let mut groups: HashMap<i64, Vec<Origin>> = HashMap::new();
    // Telegram отдаёт не больше сотни сообщений за раз.
    for part in ids.chunks(100) {
        for o in origins(client, refs, part).await? {
            groups.entry(o.found.chat.id).or_default().push(o);
        }
    }
    let mut out = Vec::new();
    for list in groups.into_values() {
        let wanted: Vec<i32> = list.iter().filter(|o| o.quote.is_none()).filter_map(|o| o.reply_to).collect();
        let texts = if wanted.is_empty() { HashMap::new() } else { load(client, list[0].peer, &wanted).await };
        for o in list {
            let text = o
                .quote
                .or_else(|| o.reply_to.and_then(|r| texts.get(&r)).map(Msg::quote_line))
                .unwrap_or_else(|| tr("Ваше сообщение", "Your message").to_string());
            out.push((o.id, Source { group: o.found.chat.name, text }));
        }
    }
    Ok(out)
}

/// Канал и пост, под которым лежит ветка `root` группы. `None` — это обычная переписка.
async fn post_of(client: &Client, refs: &Refs, group: PeerRef, root: i32) -> Option<(Box<Found>, i32)> {
    let id = vec![tl::types::InputMessageId { id: root }.into()];
    let answer = client.invoke(&tl::functions::channels::GetMessages { channel: group.into(), id }).await.ok()?;
    use tl::enums::messages::Messages as M;
    let (messages, chats) = match answer {
        M::Messages(x) => (x.messages, x.chats),
        M::Slice(x) => (x.messages, x.chats),
        M::ChannelMessages(x) => (x.messages, x.chats),
        M::NotModified(_) => return None,
    };
    let tl::enums::Message::Message(m) = messages.into_iter().next()? else { return None };
    let tl::enums::MessageFwdHeader::Header(f) = m.fwd_from?;
    // Такую пометку несёт только копия поста, которую Telegram сам положил в группу.
    let (Some(peer @ tl::enums::Peer::Channel(_)), Some(post)) = (f.saved_from_peer, f.saved_from_msg_id) else { return None };
    Some((Box::new(find::room(refs, &peer, &chats)?), post))
}

async fn view(client: &Client, refs: &Refs, id: i32) -> anyhow::Result<Reply> {
    let origin = origins(client, refs, &[id])
        .await?
        .pop()
        .ok_or_else(|| anyhow::anyhow!(tr("Это сообщение больше не открыть", "This message can no longer be opened")))?;
    // Тема и ветка видны только по самому ответу.
    let thread = load(client, origin.peer, &[origin.msg]).await.remove(&origin.msg);
    let topic = thread.as_ref().filter(|_| origin.found.chat.forum).map_or(0, |m| m.topic);
    let post = match thread.map_or(0, |m| m.thread) {
        0 => None,
        root => post_of(client, refs, origin.peer, root).await,
    };
    Ok(Reply::Open { found: Box::new(origin.found), msg: origin.msg, topic, post })
}

pub(super) async fn run(client: Client, tx: Tx, refs: Refs, request: Request) {
    let reply = match request {
        Request::Sources { ids } => sources(&client, &refs, &ids).await.map(Reply::Sources),
        Request::View { id } => view(&client, &refs, id).await,
    };
    let event = match reply {
        Ok(reply) => Event::Replies(reply),
        Err(e) => Event::Error(e.to_string()),
    };
    let _ = tx.send(event).await;
}

/// Демо (`CIEL_DEMO_REPLIES=1`): чат «Ответы» и группа, на сообщения которой он ссылается.
pub(super) mod demo {
    use super::*;
    use crate::model::{Chat, ChatKind};

    const GROUP: i64 = -1_000_000_000_092;

    pub fn on() -> bool {
        std::env::var_os("CIEL_DEMO_REPLIES").is_some()
    }

    pub fn chat() -> Chat {
        Chat { name: crate::replies::name().into(), last_text: "Так я так же..".into(), ..crate::tg::live::saved_chat(CHAT) }
    }

    fn group() -> Chat {
        Chat { name: "takedo [chat]".into(), kind: ChatKind::Group, ..crate::tg::live::saved_chat(GROUP) }
    }

    const ROWS: [(&str, &str); 3] = [
        ("служебный персонал", "А что нет так в этом?"),
        ("я думаю у меня опен сурс проектов больше чем у тебя будет", "Да я тебя поздравляю, опен сурс проектов то больше, но толку от этого никакого, так как ты никак не сможешь его продвинуть"),
        ("я с телефона ты же видишь", "Так я так же.."),
    ];

    fn msg(chat: i64, id: i32, sender: &str, text: String) -> Msg {
        Msg { chat_id: chat, sender: sender.into(), sender_id: 7, text, date: 1_790_000_000 + i64::from(id) * 60, ..Msg::blank(id) }
    }

    /// Группа: сообщение `n` моё, `100 + n` — ответ на него.
    fn history() -> Vec<Msg> {
        let filler = (10..70).map(|i| msg(GROUP, i, "Анна", format!("Сообщение группы {i}")));
        let mine = (1..).zip(ROWS).map(|(n, (mine, _))| Msg { outgoing: true, ..msg(GROUP, n, "", mine.into()) });
        let answers = (101..).zip(ROWS).map(|(id, (_, answer))| Msg { reply_to: Some(id - 100), ..msg(GROUP, id, "Саша", answer.into()) });
        let mut list: Vec<Msg> = mine.chain(filler).chain(answers).collect();
        list.extend((110..150).map(|i| msg(GROUP, i, "Анна", format!("Сообщение группы {i}"))));
        list.sort_by_key(|m| m.id);
        list
    }

    /// `true` — команда обработана здесь.
    pub async fn handle(cmd: &Cmd, tx: &Tx) -> bool {
        let event = match cmd {
            Cmd::OpenChat(CHAT) => {
                // Номера в заголовке ответа совпадают с номерами самих копий: их нельзя путать.
                let msgs = (1..).zip(ROWS).map(|(n, (_, answer))| Msg { forwarded: Some("Саша".into()), reply_to: Some(1), ..msg(CHAT, n, "Саша", answer.into()) }).collect();
                Event::History { chat: CHAT, msgs, older: false }
            }
            Cmd::LoadOlder { chat: CHAT, .. } => Event::History { chat: CHAT, msgs: Vec::new(), older: true },
            Cmd::OpenChat(GROUP) => Event::History { chat: GROUP, msgs: history(), older: false },
            Cmd::LoadOlder { chat: GROUP, .. } => Event::History { chat: GROUP, msgs: Vec::new(), older: true },
            Cmd::Replies(Request::Sources { ids }) => {
                let found = ids.iter().filter_map(|&id| ROWS.get(usize::try_from(id - 1).ok()?).map(|(mine, _)| (id, Source { group: group().name, text: (*mine).into() })));
                Event::Replies(Reply::Sources(found.collect()))
            }
            Cmd::Replies(Request::View { id }) => {
                use super::super::comments::demo as posts;
                let found = |chat| Box::new(Found { chat, outside: false, readonly: false });
                // Вместе с `CIEL_DEMO_COMMENTS=1` первый ответ — давний комментарий под первым постом.
                match posts::on() && *id == 1 {
                    true => Event::Replies(Reply::Open { found: found(group()), msg: 1005, topic: 0, post: Some((found(posts::chat()), 1)) }),
                    false => Event::Replies(Reply::Open { found: found(group()), msg: 100 + id, topic: 0, post: None }),
                }
            }
            _ => return false,
        };
        let _ = tx.send(event).await;
        true
    }
}
