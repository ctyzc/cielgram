//! Темы в группах (форумы): список тем, сообщения одной темы, отметка о прочтении.
//!
//! Отправка идёт обычным путём: сообщение попадает в тему, если отвечает на её первое
//! сообщение или на любое сообщение внутри неё.

use crate::lang::tr;
use std::collections::HashMap;

use grammers_client::{Client, tl};
use grammers_session::types::PeerRef;

use super::{Tx, previews, to_msg};
use crate::model::{Cmd, Event, Msg, Topic};

/// Сколько сообщений темы берётся за раз.
const PAGE: i32 = 40;

/// Номер общей темы.
const GENERAL: i32 = 1;

/// Тема сообщения (0 — общая) и номер того, на что оно на самом деле отвечает.
pub(super) fn place(raw: &tl::enums::Message) -> (i32, Option<i32>) {
    let (id, header) = match raw {
        tl::enums::Message::Message(m) => (m.id, m.reply_to.as_ref()),
        tl::enums::Message::Service(m) => {
            // Само сообщение о создании темы — её начало.
            if matches!(m.action, tl::enums::MessageAction::TopicCreate(_)) {
                return (m.id, None);
            }
            (m.id, m.reply_to.as_ref())
        }
        tl::enums::Message::Empty(_) => return (0, None),
    };
    let _ = id;
    match header {
        Some(tl::enums::MessageReplyHeader::Header(h)) => split(h.forum_topic, h.reply_to_msg_id, h.reply_to_top_id),
        _ => (0, None),
    }
}

/// В теме «ответ» без `top` — это просто принадлежность к теме, а не цитата.
fn split(forum_topic: bool, reply_to: Option<i32>, top: Option<i32>) -> (i32, Option<i32>) {
    if !forum_topic {
        return (0, reply_to);
    }
    match top {
        Some(top) => (top, reply_to.filter(|r| *r != top)),
        None => (reply_to.unwrap_or(0), None),
    }
}

pub(super) async fn run(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, cmd: Cmd) -> anyhow::Result<()> {
    let peer = |chat: i64| refs.get(&chat).copied().ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")));
    match cmd {
        Cmd::Topics { chat } => {
            let list = topics(client, peer(chat)?).await?;
            let _ = tx.send(Event::Topics { chat, list }).await;
        }
        Cmd::OpenTopic { chat, topic } => history(client, tx, peer(chat)?, chat, topic, 0).await?,
        Cmd::TopicOlder { chat, topic, before_id } => history(client, tx, peer(chat)?, chat, topic, before_id).await?,
        Cmd::ReadTopic { chat, topic, max_id } => read(client, peer(chat)?, topic, max_id).await?,
        _ => {}
    }
    Ok(())
}

async fn topics(client: &Client, peer: PeerRef) -> anyhow::Result<Vec<Topic>> {
    // Одна страница: сотни тем хватает почти любой группе.
    let tl::enums::messages::ForumTopics::Topics(answer) = client
        .invoke(&tl::functions::messages::GetForumTopics {
            peer: peer.into(),
            q: None,
            offset_date: 0,
            offset_id: 0,
            offset_topic: 0,
            limit: 100,
        })
        .await?;
    // Последние сообщения тем: у события и у вложения без подписи своего текста нет.
    let names: HashMap<i64, String> = answer
        .users
        .iter()
        .filter_map(|u| match u {
            tl::enums::User::User(u) => Some((u.id, [u.first_name.as_deref(), u.last_name.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "))),
            _ => None,
        })
        .collect();
    let last: HashMap<i32, String> = answer
        .messages
        .iter()
        .filter_map(|m| {
            let (id, from) = match m {
                tl::enums::Message::Message(m) => (m.id, &m.from_id),
                tl::enums::Message::Service(m) => (m.id, &m.from_id),
                tl::enums::Message::Empty(_) => return None,
            };
            let who = match from {
                Some(tl::enums::Peer::User(u)) => names.get(&u.user_id).map_or("", String::as_str),
                _ => "",
            };
            Some((id, super::list_line(m, who)))
        })
        .collect();
    Ok(answer
        .topics
        .iter()
        .filter_map(|t| {
            let tl::enums::ForumTopic::Topic(t) = t else { return None };
            (!t.hidden).then(|| Topic {
                id: t.id,
                title: t.title.clone(),
                last_text: last.get(&t.top_message).cloned().unwrap_or_default(),
                unread: t.unread_count,
                read_outbox: t.read_outbox_max_id,
                color: t.icon_color as u32,
                pinned: t.pinned,
                closed: t.closed,
            })
        })
        .collect())
}

/// `before_id == 0` — открыть тему, иначе подгрузить более старые.
async fn history(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, topic: i32, before_id: i32) -> anyhow::Result<()> {
    // Ниже этого номера в общей теме остаётся только переписка старой группы.
    if crate::migrated::is_old(before_id) && topic != GENERAL {
        let _ = tx.send(Event::TopicHistory { chat, topic, msgs: Vec::new(), older: true }).await;
        return Ok(());
    }
    if crate::migrated::is_old(before_id) {
        let mut msgs = Vec::new();
        super::older_part(client, tx, chat, peer, before_id, PAGE as usize, &mut msgs).await?;
        msgs.reverse();
        let _ = tx.send(Event::TopicHistory { chat, topic, msgs, older: true }).await;
        return Ok(());
    }
    let answer = client
        .invoke(&tl::functions::messages::GetReplies {
            peer: peer.into(),
            msg_id: topic,
            offset_id: before_id,
            offset_date: 0,
            add_offset: 0,
            limit: PAGE,
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
        .await?;
    use tl::enums::messages::Messages as M;
    let raw = match answer {
        M::Messages(x) => x.messages,
        M::Slice(x) => x.messages,
        M::ChannelMessages(x) => x.messages,
        M::NotModified(_) => Vec::new(),
    };
    let mut ids: Vec<i32> = raw.iter().map(|m| m.id()).collect();
    ids.sort_unstable();
    // Второй запрос нужен, чтобы получить сообщения с отправителями и вложениями в виде библиотеки.
    let mut msgs: Vec<Msg> = Vec::new();
    if !ids.is_empty() {
        for m in client.get_messages_by_id(peer, &ids).await?.into_iter().flatten() {
            if let Some(p) = previews() {
                p.want(client, tx, chat, &m);
            }
            msgs.push(to_msg(&m));
        }
    }
    let newest = msgs.last().map(|m| m.id);
    // Общая тема продолжается перепиской группы, из которой получился форум.
    if topic == GENERAL && msgs.len() < PAGE as usize {
        let mut old = Vec::new();
        match super::older_part(client, tx, chat, peer, 0, PAGE as usize - msgs.len(), &mut old).await {
            Err(e) if msgs.is_empty() => return Err(e),
            _ => {}
        }
        old.reverse();
        old.append(&mut msgs);
        msgs = old;
    }
    let _ = tx.send(Event::TopicHistory { chat, topic, msgs, older: before_id != 0 }).await;
    if let (0, Some(max_id)) = (before_id, newest) {
        read(client, peer, topic, max_id).await?;
    }
    Ok(())
}

async fn read(client: &Client, peer: PeerRef, topic: i32, max_id: i32) -> anyhow::Result<()> {
    if !crate::settings::ghost() {
        client
            .invoke(&tl::functions::messages::ReadDiscussion { peer: peer.into(), msg_id: topic, read_max_id: max_id })
            .await?;
    }
    Ok(())
}

/// Демо: что отвечает «Telegram» в группе с темами. `true` — команда обработана здесь.
pub(super) async fn demo(cmd: &Cmd, tx: &Tx, sent: &mut i32) -> bool {
    const CHAT: i64 = 2;
    let msg = |id: i32, topic: i32, text: String| Msg {
        id,
        chat_id: CHAT,
        outgoing: false,
        sender: "Анна".into(),
        text,
        date: 1_790_000_000 - 60 * i64::from(10_000 - id),
        reply_to: None,
        edited: false,
        spans: Vec::new(),
        reactions: Vec::new(),
        service: None,
        read: false,
        media: None,
        forwarded: None,
        deleted: false,
        history: Vec::new(), history_at: Vec::new(),
        link: None,
        group: None,
        topic,
        sender_id: 0, views: 0, signature: String::new(), markup: None,
        thread: 0,
        replies: None, quote: None,
    };
    match cmd {
        Cmd::Topics { chat } => {
            let topic = |id, title: &str, unread, color, pinned, closed| Topic {
                id,
                title: title.into(),
                last_text: format!("Последнее сообщение в теме «{title}»"),
                unread,
                read_outbox: 0,
                color,
                pinned,
                closed,
            };
            let list = vec![
                topic(1, "Общая", 0, 0x6fb9f0, true, false),
                topic(100, "Сборка и релизы", 3, 0x8eee98, false, false),
                topic(200, "Идеи", 1, 0xffd67e, false, false),
                topic(300, "Старое", 0, 0xfb6f5f, false, true),
            ];
            let _ = tx.send(Event::Topics { chat: *chat, list }).await;
        }
        Cmd::OpenTopic { chat, topic } => {
            let (first, mark) = if *topic == 1 { (2, 0) } else { (*topic + 1, *topic) };
            let mut msgs: Vec<Msg> = (first..first + 12).map(|id| msg(id, mark, format!("Тема {topic}, сообщение {id}"))).collect();
            if *topic == GENERAL && std::env::var_os("CIEL_DEMO_MIGRATED").is_some() {
                // Даты — как у сообщений перед началом темы: демо считает дату из номера, а он тут отрицательный.
                let old = (1..21).map(|i| Msg { id: crate::migrated::old_id(i), ..msg(i - 100, 0, format!("Из старой группы, сообщение {i}")) });
                msgs.splice(0..0, old);
            }
            let _ = tx.send(Event::TopicHistory { chat: *chat, topic: *topic, msgs, older: false }).await;
        }
        Cmd::TopicOlder { chat, topic, .. } => {
            let _ = tx.send(Event::TopicHistory { chat: *chat, topic: *topic, msgs: Vec::new(), older: true }).await;
        }
        Cmd::ReadTopic { .. } => {}
        Cmd::Send { chat, text, reply_to, .. } if *chat == CHAT => {
            // Номера демо-сообщений темы N идут сразу после N, по этому и узнаём тему ответа.
            let root = reply_to.filter(|r| *r >= 100);
            let topic = root.map_or(0, |r| r / 100 * 100);
            *sent += 1;
            let mut m = msg(5000 + *sent, topic, text.clone());
            m.outgoing = true;
            m.reply_to = reply_to.filter(|r| *r != topic);
            let _ = tx.send(Event::New(m)).await;
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn a_reply_to_the_topic_root_is_not_a_quote() {
        // Обычное сообщение в теме 100.
        assert_eq!(split(true, Some(100), None), (100, None));
        // Ответ на сообщение 105 внутри темы 100.
        assert_eq!(split(true, Some(105), Some(100)), (100, Some(105)));
        assert_eq!(split(true, Some(100), Some(100)), (100, None));
        // Ответ в общей теме.
        assert_eq!(split(false, Some(7), None), (0, Some(7)));
        assert_eq!(split(false, Some(7), Some(5)), (0, Some(7)));
    }
}
