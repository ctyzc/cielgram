//! Без звука и по расписанию: отправка и список запланированных.
//!
//! У запланированных сообщений своя нумерация: их номера нельзя передавать в обычные команды,
//! и наоборот. Отправленное по расписанию не показывается в переписке.

use std::{collections::HashMap, path::PathBuf};

use anyhow::Context as _;
use grammers_client::{Client, message::InputMessage, tl};
use grammers_session::types::PeerRef;

use super::{Tx, outgoing, previews, to_msg, upload, Upload};
use crate::{
    lang::tr,
    model::Event,
    schedule::{self, How, Item, Reply, Request},
};

pub(super) async fn run(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, request: Request) {
    let chat = match &request {
        Request::Text { chat, .. }
        | Request::Files { chat, .. }
        | Request::List { chat }
        | Request::Edit { chat, .. }
        | Request::Move { chat, .. }
        | Request::SendNow { chat, .. }
        | Request::Delete { chat, .. } => *chat,
    };
    let peer = refs.get(&chat).copied().context(tr("чат не найден", "chat not found"));
    match request {
        Request::Text { text, reply_to, how, .. } => {
            let sent = match peer {
                Ok(peer) => send_text(client, tx, peer, chat, &text, reply_to, how).await,
                Err(e) => Err(e),
            };
            if let Err(e) = sent {
                reply(tx, Reply::Failed { chat, text, reply_to, paths: Vec::new(), error: schedule::explain(&format!("{e}")) }).await;
            }
        }
        Request::Files { paths, caption, reply_to, topic, how, .. } => match peer {
            Ok(peer) => send_files(client, tx, peer, chat, paths, caption, reply_to, topic, how).await,
            Err(e) => reply(tx, Reply::Failed { chat, text: caption, reply_to, paths, error: format!("{e}") }).await,
        },
        Request::List { .. } => {
            let found = match peer {
                Ok(peer) => list(client, peer).await,
                Err(e) => Err(e),
            };
            // Не вышло — кнопки списка просто нет или он остаётся прежним.
            if let Ok((items, own)) = found {
                reply(tx, Reply::List { chat, items, own }).await;
            }
        }
        action => {
            let done = match peer {
                Ok(peer) => act(client, peer, &action).await,
                Err(e) => Err(e),
            };
            match done {
                Ok(()) if matches!(action, Request::SendNow { .. }) => reply(tx, Reply::Delivered { chat }).await,
                Ok(()) => {}
                Err(e) => reply(tx, Reply::ActionFailed { chat, error: schedule::explain(&format!("{e}")) }).await,
            }
            reply(tx, Reply::Changed { chat }).await;
        }
    }
}

async fn reply(tx: &Tx, r: Reply) {
    let _ = tx.send(Event::Scheduled(r)).await;
}

/// Прямо перед отправкой сверяемся с часами сервера: время в прошлом Telegram понял бы как «сейчас».
async fn still_ahead(client: &Client, at: i64) -> anyhow::Result<i32> {
    let tl::enums::Config::Config(config) = client.invoke(&tl::functions::help::GetConfig {}).await?;
    if at < i64::from(config.date) + schedule::SERVER_MARGIN {
        anyhow::bail!(tr(
            "выбранное время уже подошло, ничего не отправлено",
            "the chosen time has already come, nothing was sent"
        ));
    }
    Ok(i32::try_from(at)?)
}

async fn timed(client: &Client, message: InputMessage, how: How) -> anyhow::Result<InputMessage> {
    let message = message.silent(how.silent);
    Ok(match how.at {
        Some(at) => {
            let at = still_ahead(client, at).await?;
            message.schedule_date(Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at as u64)))
        }
        None => message,
    })
}

/// Отправленное сразу появляется в чате, запланированное — только в списке.
async fn finish(client: &Client, tx: &Tx, chat: i64, sent: &grammers_client::message::Message, how: How) {
    if how.at.is_none() {
        if let Some(p) = previews() {
            p.want(client, tx, chat, sent);
        }
        let _ = tx.send(Event::New(to_msg(sent))).await;
    }
}

async fn send_text(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, text: &str, reply_to: Option<i32>, how: How) -> anyhow::Result<()> {
    let message = timed(client, super::text_message(text).reply_to(reply_to), how).await?;
    let sent = client.send_message(peer, message).await?;
    finish(client, tx, chat, &sent, how).await;
    if how.at.is_some() {
        reply(tx, Reply::Changed { chat }).await;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn send_files(
    client: &Client,
    tx: &Tx,
    peer: PeerRef,
    chat: i64,
    paths: Vec<PathBuf>,
    caption: String,
    reply_to: Option<i32>,
    topic: Option<i32>,
    how: How,
) {
    let all = paths.clone();
    let files = paths
        .into_iter()
        .map(|p| {
            let size = std::fs::metadata(&p).map_or(0, |m| m.len());
            let kind = outgoing::kind_of(&p, size);
            (p, kind)
        })
        .collect();
    let albums = outgoing::albums(files);
    let mut failed = None;
    let mut left = Vec::new();
    for (n, album) in albums.into_iter().enumerate() {
        let names: Vec<PathBuf> = album.iter().map(|(p, _)| p.clone()).collect();
        if failed.is_none() {
            let (words, to) = if n == 0 { (caption.as_str(), reply_to) } else { ("", topic) };
            match send_album(client, tx, peer, chat, album, words, to, how).await {
                Ok(()) => continue,
                Err(e) => failed = Some((n, schedule::explain(&format!("{e}")))),
            }
        }
        left.extend(names);
    }
    // Неотправленное вернётся в окно для повтора; остальное из буфера стираем.
    crate::outgoing::forget_pasted(all.into_iter().filter(|p| !left.contains(p)));
    if let Some((n, error)) = failed {
        // Первая часть не ушла — вернуть и подпись; иначе подпись уже у получателя.
        let text = if n == 0 { caption } else { String::new() };
        reply(tx, Reply::Failed { chat, text, reply_to, paths: left, error }).await;
    }
    reply(tx, if how.at.is_some() { Reply::Changed { chat } } else { Reply::Delivered { chat } }).await;
}

#[allow(clippy::too_many_arguments)]
async fn send_album(
    client: &Client,
    tx: &Tx,
    peer: PeerRef,
    chat: i64,
    album: Vec<(PathBuf, outgoing::Kind)>,
    caption: &str,
    reply_to: Option<i32>,
    how: How,
) -> anyhow::Result<()> {
    let mut ups = Vec::new();
    for (path, kind) in album {
        let name = path.clone();
        // Отложенное грузится без полоски.
        ups.push((name, upload(client, path, kind, &mut super::uploading::Meter::new(tx, chat, 0)).await?));
    }
    if ups.len() == 1 {
        let Some((_, u)) = ups.pop() else { return Ok(()) };
        let msg = super::formatted(caption).reply_to(reply_to);
        let msg = match (u.kind, u.video) {
            (outgoing::Kind::Photo, _) => msg.photo(u.file),
            (_, Some((info, cover))) => msg.document(u.file).attribute(info).thumbnail(cover),
            _ => msg.file(u.file),
        };
        let msg = timed(client, msg, how).await?;
        let sent = client.send_message(peer, msg).await?;
        finish(client, tx, chat, &sent, how).await;
        return Ok(());
    }
    // `Client::send_album` не умеет ни «без звука», ни расписание: собираем запрос сами.
    let mut multi = Vec::with_capacity(ups.len());
    let first = random_base();
    for (i, (path, u)) in ups.into_iter().enumerate() {
        let media = client.upload_media(peer, uploaded(&path, u)).await?;
        let media: tl::enums::InputMedia = match media {
            Some(grammers_client::media::Media::Photo(p)) => p.to_raw_input_media().into(),
            Some(grammers_client::media::Media::Document(d)) => d.to_raw_input_media().into(),
            _ => anyhow::bail!(tr("Telegram не принял файл", "Telegram did not accept a file")),
        };
        let (message, spans) = crate::markup::parse(if i == 0 { caption } else { "" });
        let marks = super::entities(&message, &spans);
        multi.push(tl::enums::InputSingleMedia::Media(tl::types::InputSingleMedia {
            media,
            random_id: first.wrapping_add(i as i64),
            message,
            entities: (!marks.is_empty()).then_some(marks),
        }));
    }
    let schedule_date = match how.at {
        Some(at) => Some(still_ahead(client, at).await?),
        None => None,
    };
    client
        .invoke(&tl::functions::messages::SendMultiMedia {
            silent: how.silent,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: peer.into(),
            reply_to: reply_to.map(|id| {
                tl::types::InputReplyToMessage {
                    reply_to_msg_id: id,
                    top_msg_id: None,
                    reply_to_peer_id: None,
                    quote_text: None,
                    quote_entities: None,
                    quote_offset: None,
                    monoforum_peer_id: None,
                    todo_item_id: None,
                    poll_option: None,
                    quote_rich: None,
                }
                .into()
            }),
            multi_media: multi,
            schedule_date,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
        })
        .await?;
    Ok(())
}

/// Случайный номер отправки: по нему Telegram отсеивает повторы.
fn random_base() -> i64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(schedule::now());
    h.finish() as i64
}

fn uploaded(path: &std::path::Path, u: Upload) -> tl::enums::InputMedia {
    if u.kind == outgoing::Kind::Photo {
        return tl::types::InputMediaUploadedPhoto {
            spoiler: false,
            live_photo: false,
            file: u.file.raw,
            stickers: None,
            ttl_seconds: None,
            video: None,
        }
        .into();
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    let mut attributes: Vec<tl::enums::DocumentAttribute> = vec![tl::types::DocumentAttributeFilename { file_name: name }.into()];
    let (mut thumb, mut force_file) = (None, true);
    if let Some((info, cover)) = u.video {
        attributes.push(info.into());
        (thumb, force_file) = (Some(cover.raw), false);
    }
    tl::types::InputMediaUploadedDocument {
        nosound_video: false,
        force_file,
        spoiler: false,
        file: u.file.raw,
        thumb,
        mime_type: mime_guess::from_path(path).first_or_octet_stream().essence_str().to_string(),
        attributes,
        stickers: None,
        ttl_seconds: None,
        video_cover: None,
        video_timestamp: None,
    }
    .into()
}

/// Свой номер: по нему отличаем напоминания в «Избранном».
static ME: std::sync::Mutex<Option<grammers_session::types::PeerId>> = std::sync::Mutex::new(None);

pub(super) fn reset() {
    *ME.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

async fn list(client: &Client, peer: PeerRef) -> anyhow::Result<(Vec<Item>, bool)> {
    let known = *ME.lock().unwrap_or_else(|e| e.into_inner());
    let me = match known {
        Some(me) => me,
        None => {
            let me = client.get_me().await?.id();
            *ME.lock().unwrap_or_else(|e| e.into_inner()) = Some(me);
            me
        }
    };
    let found = client.invoke(&tl::functions::messages::GetScheduledHistory { peer: peer.into(), hash: 0 }).await?;
    use tl::enums::messages::Messages as M;
    let raw = match found {
        M::Messages(m) => m.messages,
        M::Slice(m) => m.messages,
        M::ChannelMessages(m) => m.messages,
        M::NotModified(_) => Vec::new(),
    };
    let items = raw
        .into_iter()
        .filter_map(|raw| {
            let tl::enums::Message::Message(m) = &raw else { return None };
            let (id, date, text, silent, group) = (m.id, i64::from(m.date), m.message.clone(), m.silent, m.grouped_id);
            let media = m.media.as_ref().and_then(media_label);
            Some(Item { id, date, text, media, silent, group })
        })
        .collect();
    Ok((items, peer.id == me))
}

/// Как назвать вложение в списке; карточка ссылки вложением не считается.
fn media_label(media: &tl::enums::MessageMedia) -> Option<String> {
    use tl::enums::{DocumentAttribute as A, MessageMedia as M};
    Some(match media {
        M::Empty | M::WebPage(_) => return None,
        M::Photo(_) => tr("Фото", "Photo").to_string(),
        M::Document(d) => {
            let Some(tl::enums::Document::Document(doc)) = &d.document else { return Some(tr("Файл", "File").to_string()) };
            let mut name = None;
            for a in &doc.attributes {
                match a {
                    A::Sticker(s) => return Some(format!("{} {}", s.alt, tr("Стикер", "Sticker"))),
                    A::Video(_) => return Some(tr("Видео", "Video").to_string()),
                    A::Audio(x) if x.voice => return Some(tr("Голосовое", "Voice message").to_string()),
                    A::Filename(x) => name = Some(x.file_name.clone()),
                    _ => {}
                }
            }
            name.unwrap_or_else(|| tr("Файл", "File").to_string())
        }
        M::Poll(_) => tr("Опрос", "Poll").to_string(),
        _ => tr("Вложение", "Attachment").to_string(),
    })
}

async fn act(client: &Client, peer: PeerRef, action: &Request) -> anyhow::Result<()> {
    match action {
        Request::Edit { id, text, at, .. } => edit(client, peer, *id, Some(text), *at).await?,
        Request::Move { ids, at, .. } => {
            for id in ids {
                edit(client, peer, *id, None, *at).await?;
            }
        }
        Request::SendNow { ids, .. } => {
            client.invoke(&tl::functions::messages::SendScheduledMessages { peer: peer.into(), id: ids.clone() }).await?;
        }
        Request::Delete { ids, .. } => {
            client.invoke(&tl::functions::messages::DeleteScheduledMessages { peer: peer.into(), id: ids.clone() }).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Правка запланированного. `schedule_date` есть всегда: без него Telegram взял бы обычное сообщение с тем же номером.
async fn edit(client: &Client, peer: PeerRef, id: i32, text: Option<&String>, at: i64) -> anyhow::Result<()> {
    let at = still_ahead(client, at).await?;
    client
        .invoke(&tl::functions::messages::EditMessage {
            no_webpage: false,
            invert_media: false,
            peer: peer.into(),
            id,
            message: text.cloned(),
            media: None,
            reply_markup: None,
            entities: None,
            schedule_date: Some(at),
            schedule_repeat_period: None,
            quick_reply_shortcut_id: None,
            rich_message: None,
        })
        .await?;
    Ok(())
}

/// Демо без аккаунта: список в памяти. Текст «отказ» изображает отказ сервера.
#[derive(Default)]
pub(super) struct Demo {
    items: Vec<(i64, Item)>,
    next: i32,
}

impl Demo {
    pub(super) fn handle(&mut self, request: Request, own: i64) -> Vec<Event> {
        let done = |r| Event::Scheduled(r);
        let now = schedule::now();
        match request {
            Request::Text { chat, text, reply_to, how } => {
                if text == "отказ" {
                    let error = schedule::explain("rpc error 400: SCHEDULE_TOO_MUCH");
                    return vec![done(Reply::Failed { chat, text, reply_to, paths: Vec::new(), error })];
                }
                match how.at {
                    Some(at) => {
                        self.add(chat, at, text, None, how.silent, None);
                        vec![done(Reply::Changed { chat })]
                    }
                    None => vec![self.arrived(chat, text)],
                }
            }
            Request::Files { chat, paths, caption, how, .. } => {
                let group = (paths.len() > 1).then_some(i64::from(self.next) + 100);
                for (i, p) in paths.iter().enumerate() {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("файл").to_string();
                    let text = if i == 0 { caption.clone() } else { String::new() };
                    self.add(chat, how.at.unwrap_or(now), text, Some(name), how.silent, group);
                }
                vec![done(Reply::Changed { chat })]
            }
            Request::List { chat } => {
                let items = self.items.iter().filter(|(c, _)| *c == chat).map(|(_, i)| i.clone()).collect();
                vec![done(Reply::List { chat, items, own: chat == own })]
            }
            Request::Edit { chat, id, text, .. } => {
                if let Some((_, i)) = self.items.iter_mut().find(|(c, i)| *c == chat && i.id == id) {
                    i.text = text;
                }
                vec![done(Reply::Changed { chat })]
            }
            Request::Move { chat, ids, at } => {
                for (c, i) in &mut self.items {
                    if *c == chat && ids.contains(&i.id) {
                        i.date = at;
                    }
                }
                vec![done(Reply::Changed { chat })]
            }
            Request::SendNow { chat, ids } => {
                let text = self.items.iter().find(|(c, i)| *c == chat && ids.contains(&i.id)).map(|(_, i)| i.text.clone());
                self.items.retain(|(c, i)| !(*c == chat && ids.contains(&i.id)));
                let mut out = vec![done(Reply::Changed { chat })];
                out.extend(text.map(|t| self.arrived(chat, t)));
                out
            }
            Request::Delete { chat, ids } => {
                self.items.retain(|(c, i)| !(*c == chat && ids.contains(&i.id)));
                vec![done(Reply::Changed { chat })]
            }
        }
    }

    fn add(&mut self, chat: i64, date: i64, text: String, media: Option<String>, silent: bool, group: Option<i64>) {
        self.next += 1;
        self.items.push((chat, Item { id: self.next, date, text, media, silent, group }));
    }

    fn arrived(&mut self, chat: i64, text: String) -> Event {
        self.next += 1;
        let mut msg = super::demo_msg(chat, 2000 + self.next);
        (msg.outgoing, msg.text, msg.date) = (true, text, schedule::now());
        Event::New(msg)
    }
}
