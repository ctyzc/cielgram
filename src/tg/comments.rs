//! Комментарии на стороне Telegram: где лежит обсуждение поста и что в нём написано.
//!
//! Отправка, реакции и отметка о прочтении идут обычными путями по чату группы обсуждения.

use grammers_client::{Client, tl};
use grammers_session::types::PeerRef;

use super::{Refs, Tx, find, previews, to_msg};
use crate::{
    comments::{Opened, Replies, Reply, Request},
    lang::tr,
    model::{Cmd, Event, Msg},
};

/// Сколько комментариев берётся за раз.
const PAGE: i32 = 40;

/// Сколько страниц читается ради одного нужного комментария.
const DEEPEST: usize = 25;

/// Счётчик под постом канала.
pub(super) fn counter(raw: &tl::enums::Message) -> Option<Replies> {
    let tl::enums::Message::Message(m) = raw else { return None };
    let tl::enums::MessageReplies::Replies(r) = m.replies.as_ref()?;
    let mut repliers = [0; 3];
    for (slot, peer) in repliers.iter_mut().zip(r.recent_repliers.iter().flatten()) {
        *slot = super::faces::peer_id(peer).bot_api_dialog_id_unchecked();
    }
    r.comments.then_some(Replies { count: r.replies, unread: matches!((r.max_id, r.read_max_id), (Some(top), Some(read)) if top > read), repliers })
}

/// Начало ветки, в которой лежит сообщение группы (0 — ни в какой). Темы форума сюда не относятся.
pub(super) fn thread_of(raw: &tl::enums::Message) -> i32 {
    let header = match raw {
        tl::enums::Message::Message(m) => m.reply_to.as_ref(),
        tl::enums::Message::Service(m) => m.reply_to.as_ref(),
        tl::enums::Message::Empty(_) => None,
    };
    match header {
        Some(tl::enums::MessageReplyHeader::Header(h)) => branch(h.forum_topic, h.reply_to_peer_id.is_some(), h.reply_to_msg_id, h.reply_to_top_id),
        _ => 0,
    }
}

/// Ответ на сообщение из другого чата веткой этой группы не считается.
fn branch(forum_topic: bool, elsewhere: bool, reply_to: Option<i32>, top: Option<i32>) -> i32 {
    if forum_topic || elsewhere {
        return 0;
    }
    top.or(reply_to).unwrap_or(0)
}

fn known(refs: &Refs, chat: i64) -> anyhow::Result<PeerRef> {
    refs.lock().ok().and_then(|r| r.get(&chat).copied()).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))
}

/// Что сказать вместо ответа Telegram.
fn explain(error: anyhow::Error) -> String {
    let text = error.to_string();
    if text.contains("MSG_ID_INVALID") {
        tr("Комментарии к этому посту закрыты или пост удалён", "Comments on this post are closed or the post is gone").into()
    } else if text.contains("CHANNEL_PRIVATE") {
        tr("Обсуждение закрыто: в эту группу вас не пускают", "The discussion is private: you have no access to this group").into()
    } else {
        text
    }
}

pub(super) async fn run(client: Client, tx: Tx, refs: Refs, request: Request) {
    let reply = match request {
        Request::Open { channel, post, upto } => match open(&client, &tx, &refs, channel, post, upto).await {
            Ok(opened) => Reply::Opened(Box::new(opened)),
            Err(e) => Reply::Failed { channel, post, error: explain(e) },
        },
        Request::Older { chat, root, before_id } => {
            let page = async { replies(&client, &tx, known(&refs, chat)?, chat, root, before_id).await };
            match page.await {
                Ok(msgs) => Reply::Older { chat, root, msgs },
                Err(e) => {
                    // Окно ждёт ответа: пустая страница отпускает его, а причина показывается строкой.
                    let _ = tx.send(Event::Error(explain(e))).await;
                    return;
                }
            }
        }
    };
    let _ = tx.send(Event::Comments(reply)).await;
}

/// Сообщения по номерам, со скачиванием превью.
async fn load(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, ids: &[i32]) -> anyhow::Result<Vec<Msg>> {
    let mut msgs = Vec::new();
    if ids.is_empty() {
        return Ok(msgs);
    }
    for m in client.get_messages_by_id(peer, ids).await?.into_iter().flatten() {
        if let Some(p) = previews() {
            p.want(client, tx, chat, &m);
        }
        msgs.push(to_msg(&m));
    }
    Ok(msgs)
}

async fn replies(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, root: i32, before_id: i32) -> anyhow::Result<Vec<Msg>> {
    let answer = client
        .invoke(&tl::functions::messages::GetReplies {
            peer: peer.into(),
            msg_id: root,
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
    load(client, tx, peer, chat, &ids).await
}

async fn open(client: &Client, tx: &Tx, refs: &Refs, channel: i64, post: i32, upto: i32) -> anyhow::Result<Opened> {
    let request = tl::functions::messages::GetDiscussionMessage { peer: known(refs, channel)?.into(), msg_id: post };
    let tl::enums::messages::DiscussionMessage::Message(answer) = client.invoke(&request).await?;
    let closed = || anyhow::anyhow!(tr("Комментарии к этому посту закрыты", "Comments on this post are closed"));
    let peer = answer
        .messages
        .iter()
        .find_map(|m| match m {
            tl::enums::Message::Message(m) => Some(m.peer_id.clone()),
            tl::enums::Message::Service(m) => Some(m.peer_id.clone()),
            tl::enums::Message::Empty(_) => None,
        })
        .ok_or_else(closed)?;
    let found = find::discussion(refs, &peer, &answer.chats).ok_or_else(closed)?;
    let chat = found.chat.id;
    let readonly = found.readonly;
    anyhow::ensure!(chat != channel, closed());
    let join_to_send = answer.chats.iter().any(|c| {
        matches!(c, tl::enums::Chat::Channel(c) if c.join_to_send && c.left && grammers_session::types::PeerId::channel_unchecked(c.id).bot_api_dialog_id_unchecked() == chat)
    });
    let group = known(refs, chat)?;
    let mut roots: Vec<i32> = answer.messages.iter().map(|m| m.id()).collect();
    roots.sort_unstable();
    let root = *roots.first().ok_or_else(closed)?;
    let mut msgs = load(client, tx, group, chat, &roots).await?;
    let mut tail = replies(client, tx, group, chat, root, 0).await?;
    // Страницы идут подряд, без дыр: дочитываем назад, пока не покажется нужный комментарий.
    for _ in 1..DEEPEST {
        let Some(first) = tail.first().map(|m| m.id).filter(|first| upto > 0 && *first > upto) else { break };
        let mut older = replies(client, tx, group, chat, root, first).await?;
        if older.is_empty() {
            break;
        }
        older.append(&mut tail);
        tail = older;
    }
    msgs.extend(tail);
    Ok(Opened { channel, post, group: found.chat, roots, msgs, read_outbox: answer.read_outbox_max_id.unwrap_or(0), must_join: join_to_send, readonly })
}

/// Демо: канал с постами и его обсуждение (`CIEL_DEMO_COMMENTS=1`).
pub(super) mod demo {
    use super::*;
    use crate::model::{Chat, ChatKind};

    pub const CHANNEL: i64 = -1_000_000_000_090;
    pub const GROUP: i64 = -1_000_000_000_091;

    pub fn on() -> bool {
        std::env::var_os("CIEL_DEMO_COMMENTS").is_some()
    }

    pub fn chat() -> Chat {
        Chat { name: "Новости с обсуждением".into(), kind: ChatKind::Channel, last_text: "Голосуем за название".into(), ..crate::tg::live::saved_chat(CHANNEL) }
    }

    fn msg(chat: i64, id: i32, sender: &str, text: String) -> Msg {
        Msg { chat_id: chat, sender: sender.into(), text, date: 1_790_000_000 + i64::from(id) * 60, ..Msg::blank(id) }
    }

    fn posts() -> Vec<Msg> {
        [(1, "Вышла новая версия", 87, true), (2, "Расписание на неделю", 0, false), (3, "Голосуем за название", 3, false)]
            .into_iter()
            .map(|(id, text, count, unread)| {
                let mut m = Msg { replies: Some(Replies { count, unread, repliers: if count > 0 { [301, 302, 303] } else { [0; 3] } }), views: 360, ..msg(CHANNEL, id, "Новости с обсуждением", text.into()) };
                // Первый пост с фото и закреплён, третий отвечает на него и собрал реакции.
                if id == 1 {
                    m.media = super::super::demo_media(11);
                }
                if id == 3 {
                    m.reply_to = Some(1);
                    m.reactions = vec![crate::model::Reaction { emoji: "❤".into(), count: 9, mine: false }];
                }
                m
            })
            .collect()
    }

    /// Копия поста в группе: у поста `p` номер `p * 1000`.
    fn comment(post: i32, n: i32) -> Msg {
        let root = post * 1000;
        let who = ["Анна", "Борис", "Вера"][(n % 3) as usize];
        let reply_to = if n % 5 == 0 && n > 1 { root + n - 1 } else { root };
        Msg { thread: root, reply_to: Some(reply_to), ..msg(GROUP, root + n, who, format!("Комментарий {n} к посту {post}")) }
    }

    fn page(post: i32, before: i32) -> Vec<Msg> {
        let total = posts().iter().find(|p| p.id == post).and_then(|p| p.replies).map_or(0, |r| r.count);
        let end = if before == 0 { total } else { (before - post * 1000 - 1).min(total) };
        ((end - PAGE + 1).max(1)..=end).map(|n| comment(post, n)).collect()
    }

    /// `true` — команда обработана здесь.
    pub async fn handle(cmd: &Cmd, tx: &Tx, sent: &mut i32) -> bool {
        let event = match cmd {
            Cmd::OpenChat(CHANNEL) => {
                for (id, name) in [(301, "Анна"), (302, "Саша"), (303, "Борис")] {
                    let _ = tx.send(Event::Face { id, name: name.into() }).await;
                }
                let _ = tx.send(Event::History { chat: CHANNEL, msgs: posts(), older: false }).await;
                if let Some(path) = super::super::demo_photo(26) {
                    let _ = tx.send(Event::MediaReady { chat: CHANNEL, id: 1, path }).await;
                }
                Event::Pinned { chat: CHANNEL, msg: posts().into_iter().next() }
            }
            Cmd::LoadOlder { chat: CHANNEL, .. } => Event::History { chat: CHANNEL, msgs: Vec::new(), older: true },
            Cmd::Comments(Request::Open { channel, post, upto }) => {
                let root = post * 1000;
                let text = posts().into_iter().find(|p| p.id == *post).map(|p| p.text).unwrap_or_default();
                let mut msgs = vec![Msg { forwarded: Some("Новости с обсуждением".into()), ..msg(GROUP, root, "Новости с обсуждением", text) }];
                let mut tail = page(*post, 0);
                while let Some(first) = tail.first().map(|m| m.id).filter(|first| *upto > 0 && first > upto) {
                    let mut older = page(*post, first);
                    if older.is_empty() {
                        break;
                    }
                    older.append(&mut tail);
                    tail = older;
                }
                msgs.extend(tail);
                let group = Chat { name: "Обсуждение новостей".into(), kind: ChatKind::Group, ..crate::tg::live::saved_chat(GROUP) };
                Event::Comments(Reply::Opened(Box::new(Opened { channel: *channel, post: *post, group, roots: vec![root], msgs, read_outbox: 0, must_join: false, readonly: false })))
            }
            Cmd::Comments(Request::Older { chat, root, before_id }) => Event::Comments(Reply::Older { chat: *chat, root: *root, msgs: page(root / 1000, *before_id) }),
            Cmd::Send { chat: GROUP, text, reply_to, .. } => {
                *sent += 1;
                let thread = reply_to.map_or(0, |r| r / 1000 * 1000);
                let (text, spans) = crate::markup::parse(text);
                Event::New(Msg { outgoing: true, spans, thread, reply_to: *reply_to, date: 1_790_300_000 + i64::from(*sent) * 60, ..msg(GROUP, 900_000 + *sent, "", text) })
            }
            _ => return false,
        };
        let _ = tx.send(event).await;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::branch;

    #[test]
    fn which_thread_a_message_is_in() {
        assert_eq!(branch(false, false, Some(11), None), 11, "комментарий к посту");
        assert_eq!(branch(false, false, Some(20), Some(11)), 11, "ответ на комментарий");
        assert_eq!(branch(false, false, None, None), 0);
        assert_eq!(branch(true, false, Some(11), None), 0, "тема форума");
        assert_eq!(branch(false, true, Some(11), None), 0, "ответ на чужой чат");
    }
}
