//! Связь с Telegram: отдельный поток с tokio, команды внутрь, события наружу.

use crate::lang::tr;
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::Arc};

use grammers_client::{
    Client, SignInError,
    client::{LoginToken, PasswordToken},
    update::Update,
};
use grammers_mtsender::{ConnectionParams, SenderPool, UpdatesConfiguration};
use grammers_session::{storages::SqliteSession, types::PeerRef};
use tokio::sync::mpsc;

mod account;
mod me;
mod bots;
mod comments;
mod calls;
pub use calls::before_exit as end_calls;
pub use live::saved_name;
mod miniapp;
mod net;
mod outbox;
mod cleanup;
mod kinds;
mod live;
pub use live::forget_notify;
mod download;
mod emoji;
mod faces;
mod export;
mod find;
mod forum;
mod groups;
mod heavy;
mod manage;
mod migrated;
mod polls;
mod qr;
mod search_all;
mod reactions;
mod replies;
mod rights;
mod schedule;
mod shared;
mod shared_demo;
mod stickers;
mod unread;
mod stories;
mod stories_demo;
mod translate;
mod uploading;
pub mod unsent;

use crate::outgoing;
use crate::model::{Link, Quote, ChatInfo, MediaInfo, MediaKind, Chat, ChatKind, Cmd, Event, Folder, LinkPreview, Msg, Phase, Reaction, Span, SpanKind, Sticker};

pub struct Handle {
    pub cmds: mpsc::UnboundedSender<Cmd>,
    pub events: async_channel::Receiver<Event>,
    /// Список с прошлого запуска: окно показывает его с первого же кадра.
    pub cached: Vec<Event>,
}

/// Останавливает поток Telegram перед переключением аккаунта.
pub mod background;

pub struct Stopper {
    stop: tokio::sync::oneshot::Sender<()>,
    done: std::sync::mpsc::Receiver<()>,
}

impl Stopper {
    /// Ждёт, пока поток отпустит файл сессии. `false` — не дождались.
    pub fn stop(self) -> bool {
        let _ = self.stop.send(());
        !matches!(self.done.recv_timeout(std::time::Duration::from_secs(10)), Err(std::sync::mpsc::RecvTimeoutError::Timeout))
    }

    /// Для демо: там поток кончается сам, когда закрыт канал команд.
    pub fn none() -> Self {
        Self { stop: tokio::sync::oneshot::channel().0, done: std::sync::mpsc::channel().1 }
    }
}

/// Запускает поток Telegram для одного аккаунта. `root` — общая папка данных (там `config.txt`),
/// `dir` — папка аккаунта, `media` — его временные превью.
/// `api_id`/`api_hash` берутся из TG_ID/TG_HASH.
pub fn spawn(root: PathBuf, dir: PathBuf, media: PathBuf) -> (Handle, Stopper) {
    reset();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = async_channel::unbounded();
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    // Читаем сразу, в потоке окна: иначе первые кадры пустые.
    let cached = cached_events(&dir);
    std::thread::Builder::new()
        .name("tg".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio");
            rt.block_on(async {
                let work = run(root, dir, media, cmd_rx, ev_tx.clone());
                tokio::pin!(work);
                tokio::select! {
                    result = &mut work => if let Err(e) = result {
                        let _ = ev_tx.send(Event::Error(format!("{e}"))).await;
                    },
                    // Окно уже закрыло канал команд: даём дописать состояние обновлений.
                    Ok(()) = &mut stop_rx => {
                        // Меньше, чем ждёт `Stopper`: за это время уходят уже набранные сообщения.
                        // Без связи уходить нечему, переключение не держим.
                        let wait = std::time::Duration::from_millis(if net::up() { 8000 } else { 500 });
                        let _ = tokio::time::timeout(wait, work).await;
                    }
                }
            });
            // Сначала гасим задачи (они держат сессию), потом сообщаем, что закончили.
            drop(rt);
            let _ = done_tx.send(());
        })
        .expect("tg thread");
    (Handle { cmds: cmd_tx, events: ev_rx, cached }, Stopper { stop: stop_tx, done: done_rx })
}

/// Идущие отправки файлов, голосовых и историй: переключение аккаунта их прервало бы.
static UPLOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Живёт, пока отправка в очереди или идёт: брошенная вместе с потоком тоже снимается со счёта.
struct Uploading;

impl Uploading {
    fn new() -> Self {
        UPLOADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for Uploading {
    fn drop(&mut self) {
        UPLOADS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Отправляется файл или идёт выгрузка переписки.
pub fn uploading() -> bool {
    UPLOADS.load(std::sync::atomic::Ordering::SeqCst) > 0 || export::running()
}

/// Звонок, пришедший неоткрытому аккаунту: папка аккаунта и само обновление. Повторно
/// сервер его не пришлёт, поэтому при переключении отдаём тому, кто открывает аккаунт.
static CALL: std::sync::Mutex<Option<(PathBuf, crate::calls::engine::Update)>> = std::sync::Mutex::new(None);

pub fn hand_over_call(dir: PathBuf, call: crate::calls::engine::Update) {
    if let Ok(mut slot) = CALL.lock() {
        *slot = Some((dir, call));
    }
}

fn take_call(dir: &std::path::Path) -> Option<crate::calls::engine::Update> {
    let mut slot = CALL.lock().ok()?;
    slot.take_if(|(d, _)| d == dir).map(|(_, call)| call)
}

#[cfg(test)]
mod hand_over_tests {
    #[test]
    fn a_waiting_call_goes_only_to_its_account() {
        let (one, two) = (std::path::PathBuf::from("call-test-1"), std::path::PathBuf::from("call-test-2"));
        super::hand_over_call(one.clone(), crate::calls::engine::Update::Ringing { id: 1 });
        assert!(super::take_call(&two).is_none());
        assert!(super::take_call(&one).is_some());
        assert!(super::take_call(&one).is_none());
    }
}

/// Забывает всё, что накоплено за прошлый аккаунт: номера чатов и сообщений у разных совпадают.
fn reset() {
    if let Ok(mut n) = NAMES.lock() {
        n.clear();
    }
    if let Ok(mut d) = DATA.lock() {
        *d = None;
    }
    if let Ok(mut p) = PREVIEWS.lock() {
        *p = None;
    }
    if let Ok(mut a) = GIFS_ASKED.lock() {
        *a = None;
    }
    download::reset();
    emoji::reset();
    groups::reset();
    stickers::reset();
    account::reset();
    export::reset();
    schedule::reset();
    stories::reset();
    faces::reset();
    reactions::reset();
    search_all::reset();
    // Неотправленное прошлого аккаунта брошено вместе с его потоком: на новый не переносится.
    unsent::reset();
    net::reset();
    // Из какой группы получилась супергруппа, другому аккаунту может быть недоступно.
    *crate::migrated::links() = Default::default();
}

type Tx = async_channel::Sender<Event>;

fn name_of(p: &grammers_client::peer::Peer) -> String {
    p.name().unwrap_or(tr("Без имени", "No name")).to_string()
}

/// Текст цитаты из заголовка ответа.
fn quoted(raw: &grammers_client::tl::enums::Message) -> Option<String> {
    use grammers_client::tl::enums as e;
    let e::Message::Message(m) = raw else { return None };
    let Some(e::MessageReplyHeader::Header(h)) = &m.reply_to else { return None };
    h.quote_text.clone().filter(|t| !t.is_empty())
}

fn to_msg(m: &grammers_client::message::Message) -> Msg {
    let (topic, _) = forum::place(&m.raw);
    let shown = migrated::shown(m);
    Msg {
        markup: bots::markup(m),
        sender_id: m.sender().map(|p| p.id().bot_api_dialog_id_unchecked()).unwrap_or(0),
        views: faces::views(m),
        signature: faces::signature(m),
        topic,
        thread: comments::thread_of(&m.raw),
        replies: comments::counter(&m.raw),
        id: shown.id,
        chat_id: shown.chat,
        outgoing: m.outgoing(),
        sender: m.sender().map(name_of).unwrap_or_default(),
        text: m.text().to_string(),
        date: m.date().as_second(),
        reply_to: shown.reply_to,
        quote: quoted(&m.raw),
        edited: m.edit_date().is_some() && !m.edit_hide(),
        spans: spans(m.text(), m.fmt_entities()),
        reactions: reactions(m),
        read: false,
        media: media_info(m).or_else(|| m.action().and_then(kinds::call)),
        forwarded: forwarded_from(m),
        deleted: false,
        history: Vec::new(), history_at: Vec::new(),
        link: link_preview(m),
        group: m.grouped_id(),
        service: m.action().map(|a| kinds::service_text(a, &m.sender().map(name_of).unwrap_or_default())),
    }
}

/// Имена собеседников и каналов из списка чатов: по ним подписываются пересланные сообщения.
static NAMES: std::sync::LazyLock<std::sync::Mutex<HashMap<i64, String>>> = std::sync::LazyLock::new(Default::default);

fn forwarded_from(m: &grammers_client::message::Message) -> Option<String> {
    use grammers_client::tl::enums as e;
    use grammers_session::types::PeerId;
    let e::MessageFwdHeader::Header(h) = m.forward_header()?;
    let known = h.from_id.as_ref().and_then(|p| {
        let id = match p {
            e::Peer::User(x) => PeerId::user_unchecked(x.user_id),
            e::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
            e::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
        };
        NAMES.lock().ok()?.get(&id.bot_api_dialog_id_unchecked()).cloned()
    });
    // Пустая строка: переслано, но имя неизвестно.
    Some(h.from_name.or(known).or(h.post_author).unwrap_or_default())
}

/// Карточку своей ссылки Telegram прикладывает не сразу: перечитываем сообщение чуть позже.
fn late_preview(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, id: i32) {
    let (client, tx) = (client.clone(), tx.clone());
    tokio::spawn(async move {
        for wait in [2, 6] {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            let Ok(found) = client.get_messages_by_id(peer, &[id]).await else { return };
            let Some(m) = found.into_iter().flatten().next() else { return };
            if link_preview(&m).is_some() {
                if let Some(p) = previews() {
                    p.want(&client, &tx, chat, &m);
                }
                let _ = tx.send(Event::Edited(to_msg(&m))).await;
                return;
            }
        }
    });
}

/// Текстовое сообщение для отправки и правки. Превью ссылок по умолчанию в grammers выключено.
fn text_message(text: &str) -> grammers_client::message::InputMessage {
    formatted(text).link_preview(true)
}

/// Набранное с метками разметки (см. `markup.rs`) → текст и оформление Telegram.
fn formatted(source: &str) -> grammers_client::message::InputMessage {
    let (text, spans) = crate::markup::parse(source);
    let entities = entities(&text, &spans);
    grammers_client::message::InputMessage::new().text(text).fmt_entities(entities)
}

fn entities(text: &str, spans: &[Span]) -> Vec<grammers_client::tl::enums::MessageEntity> {
    use grammers_client::tl::types as t;
    spans
        .iter()
        .filter(|s| s.fits(text))
        .filter_map(|s| {
            // Telegram считает в кодовых единицах UTF-16.
            let offset = text[..s.range.start].encode_utf16().count() as i32;
            let length = text[s.range.clone()].encode_utf16().count() as i32;
            Some(match &s.kind {
                SpanKind::Bold => t::MessageEntityBold { offset, length }.into(),
                SpanKind::Italic => t::MessageEntityItalic { offset, length }.into(),
                SpanKind::Underline => t::MessageEntityUnderline { offset, length }.into(),
                SpanKind::Strike => t::MessageEntityStrike { offset, length }.into(),
                SpanKind::Code if text[s.range.clone()].contains('\n') => t::MessageEntityPre { offset, length, language: String::new() }.into(),
                SpanKind::Code => t::MessageEntityCode { offset, length }.into(),
                SpanKind::Spoiler => t::MessageEntitySpoiler { offset, length }.into(),
                SpanKind::Quote => t::MessageEntityBlockquote { collapsed: false, offset, length }.into(),
                SpanKind::Link(url) => t::MessageEntityTextUrl { offset, length, url: url.clone() }.into(),
                // Упоминание по имени; ключ доступа grammers берёт из сессии.
                SpanKind::Mention(id) => t::MessageEntityMentionName { offset, length, user_id: id.parse().ok()? }.into(),
                _ => return None,
            })
        })
        .collect()
}

fn link_preview(m: &grammers_client::message::Message) -> Option<LinkPreview> {
    use grammers_client::tl::enums as e;
    let grammers_client::media::Media::WebPage(w) = m.media()? else { return None };
    let e::WebPage::Page(p) = &w.raw.webpage else { return None };
    let card = LinkPreview {
        url: p.url.clone(),
        site: p.site_name.clone().unwrap_or_default(),
        title: p.title.clone().unwrap_or_default(),
        description: p.description.clone().unwrap_or_default(),
        photo: matches!(p.photo, Some(e::Photo::Photo(_))),
    };
    // Без заголовка и описания показывать нечего.
    (!card.title.is_empty() || !card.description.is_empty()).then_some(card)
}

/// Последнее закреплённое сообщение чата (через поиск с фильтром «закреплённые»).
async fn latest_pinned(client: &Client, tx: &Tx, chat: i64, peer: PeerRef) -> Option<Msg> {
    let mut it = client
        .search_messages(peer)
        .filter(grammers_client::tl::enums::MessagesFilter::InputMessagesFilterPinned);
    let found = it.next().await.ok().flatten()?;
    // Миниатюра в шапке нужна и тогда, когда само сообщение далеко в истории.
    if let Some(p) = previews() {
        p.want(client, tx, chat, &found);
    }
    Some(to_msg(&found))
}

fn media_info(m: &grammers_client::message::Message) -> Option<MediaInfo> {
    raw_media(&m.raw)
}

fn raw_media(message: &grammers_client::tl::enums::Message) -> Option<MediaInfo> {
    use grammers_client::media::Media;
    use grammers_client::tl::enums as e;
    let mk = |kind, label: String, size: u64, w, h, duration, animated| MediaInfo { kind, label, size, w, h, duration, animated, poll: None, waveform: Vec::new(), round: false, unplayed: false };
    let e::Message::Message(raw) = message else { return None };
    let Some(media) = raw.media.clone().and_then(Media::from_raw) else {
        // То, чего библиотека не разбирает: пузырь не должен остаться пустым.
        return kinds::unsupported(raw.media.as_ref()?).map(|label| mk(MediaKind::Other, label, 0, 0, 0, 0, false));
    };
    Some(match media {
        Media::Photo(p) => {
            let (mut w, mut h) = (0, 0);
            if let Some(e::Photo::Photo(ph)) = &p.raw.photo {
                for s in &ph.sizes {
                    let (sw, sh) = match s {
                        e::PhotoSize::Size(x) => (x.w, x.h),
                        e::PhotoSize::Progressive(x) => (x.w, x.h),
                        _ => continue,
                    };
                    if sw * sh > w * h {
                        (w, h) = (sw, sh);
                    }
                }
            }
            mk(MediaKind::Photo, String::new(), p.size().unwrap_or(0) as u64, w, h, 0, false)
        }
        Media::Sticker(s) => {
            let statik = s.document.mime_type() == Some("image/webp");
            // Размеры нужны, чтобы под невысоким стикером не оставалось пустоты.
            let (w, h) = s.document.resolution().unwrap_or((0, 0));
            mk(MediaKind::Sticker, s.emoji().to_string(), 0, w, h, 0, !statik)
        }
        Media::Document(d) => {
            let Some(e::Document::Document(doc)) = &d.raw.document else {
                return Some(mk(MediaKind::File, tr("Файл", "File").into(), 0, 0, 0, 0, false));
            };
            // Кружок помечен в атрибуте видео или в самом вложении; хватает любого.
            let flag = matches!(&raw.media, Some(e::MessageMedia::Document(x)) if x.round);
            let Attributes { mut kind, name, mut w, mut h, dur, gif, round, waveform } = attributes(&doc.attributes, flag);
            // Картинка, присланная файлом, показывается как фото: иначе её видно только после скачивания.
            if kind == MediaKind::File && image_ext(&doc.mime_type).is_some_and(is_inline) && doc.size <= INLINE_IMAGE {
                let size = doc.attributes.iter().find_map(|a| match a {
                    e::DocumentAttribute::ImageSize(x) => Some((x.w, x.h)),
                    _ => None,
                });
                if let Some(size) = size {
                    (kind, (w, h)) = (MediaKind::Photo, size);
                }
            }
            MediaInfo { waveform, round, unplayed: (round || kind == MediaKind::Voice) && raw.media_unread, ..mk(kind, name, doc.size.max(0) as u64, w, h, dur, gif && kind == MediaKind::Video) }
        }
        Media::Contact(_) => mk(MediaKind::Other, tr("Контакт", "Contact").into(), 0, 0, 0, 0, false),
        Media::Poll(p) => poll_media(polls::from_media(&p)),
        Media::Geo(_) | Media::Venue(_) | Media::GeoLive(_) => {
            mk(MediaKind::Other, tr("Геопозиция", "Location").into(), 0, 0, 0, 0, false)
        }
        Media::Dice(_) => mk(MediaKind::Other, tr("Кубик", "Dice").into(), 0, 0, 0, 0, false),
        _ => return None,
    })
}

/// Что говорят о файле его атрибуты.
struct Attributes {
    kind: MediaKind,
    name: String,
    w: i32,
    h: i32,
    dur: i32,
    gif: bool,
    round: bool,
    waveform: Vec<u8>,
}

/// `flag` — пометка кружка на самом вложении.
fn attributes(list: &[grammers_client::tl::enums::DocumentAttribute], flag: bool) -> Attributes {
    use grammers_client::tl::enums as e;
    let mut kind = MediaKind::File;
    let mut waveform = Vec::new();
    let (mut name, mut w, mut h, mut dur) = (String::new(), 0, 0, 0);
    let mut gif = false;
    let mut round = flag;
    for a in list {
        match a {
            e::DocumentAttribute::Filename(x) => name = x.file_name.clone(),
            e::DocumentAttribute::Video(x) => {
                kind = MediaKind::Video;
                round |= x.round_message;
                (w, h, dur) = (x.w, x.h, x.duration as i32);
            }
            e::DocumentAttribute::Animated => gif = true,
            e::DocumentAttribute::Audio(x) => {
                waveform = x.waveform.clone().filter(|_| x.voice).unwrap_or_default();
                kind = if x.voice { MediaKind::Voice } else { MediaKind::Audio };
                dur = x.duration;
                if name.is_empty() {
                    name = [x.performer.clone(), x.title.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" — ");
                }
            }
            _ => {}
        }
    }
    // У части кружков есть ещё и атрибут звука: это всё равно кружок, а не аудиофайл.
    if round {
        kind = MediaKind::Video;
        waveform.clear();
        gif = false;
    }
    Attributes { kind, name, w, h, dur, gif, round, waveform }
}

/// Опрос как вложение: подпись идёт в список чатов, сам опрос рисуется в пузыре.
fn poll_media(poll: crate::poll::Poll) -> MediaInfo {
    MediaInfo { kind: MediaKind::Other, label: poll.preview(), size: 0, w: 0, h: 0, duration: 0, animated: false, poll: Some(Box::new(poll)), waveform: Vec::new(), round: false, unplayed: false }
}

/// Пустое демо-сообщение.
fn demo_msg(chat: i64, id: i32) -> Msg {
    Msg { id, chat_id: chat, outgoing: false, sender: String::new(), text: String::new(), date: 1_790_000_000, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None }
}

/// Картинки-файлы крупнее этого сами не скачиваются.
const INLINE_IMAGE: i64 = 12 << 20;

/// Расширение для картинки по её типу. Имя от отправителя не берём: по расширению Windows решает, чем открыть.
fn image_ext(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/gif" => "gif",
        "image/heic" => "heic",
        "image/tiff" => "tiff",
        _ => return None,
    })
}

/// Что умеем нарисовать прямо в ленте.
fn is_inline(ext: &str) -> bool {
    matches!(ext, "jpg" | "png" | "webp" | "bmp")
}

/// Фоновая загрузка превью фото и стикеров в кэш.
#[derive(Clone)]
struct Previews {
    dir: PathBuf,
    asked: Arc<std::sync::Mutex<std::collections::HashSet<(i64, i32)>>>,
    gate: Arc<tokio::sync::Semaphore>,
}

// Ссылка «навсегда»: при переключении аккаунта прежняя запись просто остаётся в памяти.
static PREVIEWS: std::sync::Mutex<Option<&'static Previews>> = std::sync::Mutex::new(None);
static GIFS_ASKED: std::sync::Mutex<Option<HashSet<(i64, i32)>>> = std::sync::Mutex::new(None);

impl Previews {
    fn want(&self, client: &Client, tx: &Tx, _chat: i64, m: &grammers_client::message::Message) {
        use grammers_client::media::Media;
        emoji::want(self, client, tx, m);
        faces::want(client, tx, m);
        faces::want_repliers(client, tx, m);
        let Some(media) = m.media() else { return };
        let shown = migrated::shown(m);
        let (chat, id) = (shown.chat, shown.id);
        if let Media::Document(d) = &media {
            if media_info(m).is_some_and(|i| i.kind == MediaKind::Video) {
                self.want_thumb(client, tx, chat, id, d);
                if media_info(m).is_some_and(|i| i.animated && i.size <= GIF_AUTO) && d.mime_type() == Some("video/mp4") {
                    self.want_gif(client, tx, chat, id, d);
                }
                return;
            }
            if !media_info(m).is_some_and(|i| i.kind == MediaKind::Photo) {
                return;
            }
        }
        // Картинка из карточки ссылки скачивается так же, как обычное фото.
        let media = match media {
            Media::WebPage(w) => match &w.raw.webpage {
                grammers_client::tl::enums::WebPage::Page(p) => match &p.photo {
                    Some(photo) => Media::Photo(grammers_client::media::Photo::from_raw(photo.clone())),
                    None => return,
                },
                _ => return,
            },
            other => other,
        };
        if let Media::Sticker(s) = &media {
            if s.document.mime_type() != Some("image/webp") {
                if let Some(grammers_client::tl::enums::Document::Document(d)) = &s.document.raw.document {
                    stickers::still(self, client, tx, chat, m.id(), d.clone());
                }
            }
        }
        let ext = match &media {
            Media::Photo(p) if p.size().unwrap_or(0) < 12 * 1024 * 1024 => "jpg",
            // Стикеры маленькие (до 256 КБ у видео); всё, что заметно больше, не качаем.
            Media::Sticker(s) if s.document.size().unwrap_or(0) < 1024 * 1024 => match s.document.mime_type() {
                Some("image/webp") => "webp",
                Some("application/x-tgsticker") => "tgs",
                Some("video/webm") => "webm",
                _ => return,
            },
            Media::Document(d) => match d.mime_type().and_then(image_ext) {
                Some(ext) => ext,
                None => return,
            },
            _ => return,
        };
        let id = m.id();
        let path = self.dir.join(format!("{chat}_{id}.{ext}"));
        if path.exists() {
            let (tx, path) = (tx.clone(), path);
            tokio::spawn(async move {
                let _ = tx.send(Event::MediaReady { chat, id, path }).await;
            });
            return;
        }
        if !self.asked.lock().map(|mut a| a.insert((chat, id))).unwrap_or(false) {
            return;
        }
        let (client, tx, gate) = (client.clone(), tx.clone(), Arc::clone(&self.gate));
        let asked = Arc::clone(&self.asked);
        tokio::spawn(async move {
            let Ok(_permit) = gate.acquire().await else { return };
            let part = path.with_extension("part");
            if save_sealed(&client, &media, &part).await.is_ok() && std::fs::rename(&part, &path).is_ok() {
                let _ = tx.send(Event::MediaReady { chat, id, path }).await;
            } else if let Ok(mut a) = asked.lock() {
                // Не вышло: при следующем показе чата попробуем ещё раз.
                a.remove(&(chat, id));
            }
        });
    }
}

impl Previews {
    /// Миниатюра видео: самая крупная из тех, что Telegram прислал вместе с файлом.
    fn want_thumb(&self, client: &Client, tx: &Tx, chat: i64, id: i32, d: &grammers_client::media::Document) {
        use grammers_client::media::PhotoSize as S;
        let Some(size) = d
            .thumbs()
            .into_iter()
            .filter(|s| matches!(s, S::Size(_) | S::Progressive(_) | S::Cached(_)))
            .max_by_key(|s| s.size())
        else {
            return;
        };
        // Своё имя, чтобы не столкнуться с самим видео и его недокачанным файлом.
        let path = self.dir.join(format!("{chat}_{id}_thumb.jpg"));
        if path.exists() {
            let tx = tx.clone();
            tokio::spawn(async move {
                let _ = tx.send(Event::MediaReady { chat, id, path }).await;
            });
            return;
        }
        if !self.asked.lock().map(|mut a| a.insert((chat, id))).unwrap_or(false) {
            return;
        }
        let (client, tx, gate) = (client.clone(), tx.clone(), Arc::clone(&self.gate));
        tokio::spawn(async move {
            let Ok(_permit) = gate.acquire().await else { return };
            let part = path.with_extension("part");
            if save_sealed(&client, &size, &part).await.is_ok() && std::fs::rename(&part, &path).is_ok() {
                let _ = tx.send(Event::MediaReady { chat, id, path }).await;
            }
        });
    }
}

/// GIF крупнее этого сам не скачивается: только по клику.
const GIF_AUTO: u64 = 4 << 20;

impl Previews {
    /// Сам GIF, чтобы он играл в ленте.
    fn want_gif(&self, client: &Client, tx: &Tx, chat: i64, id: i32, d: &grammers_client::media::Document) {
        let path = self.dir.join(format!("{chat}_{id}_gif.mp4"));
        if path.exists() {
            let tx = tx.clone();
            tokio::spawn(async move {
                let _ = tx.send(Event::GifReady { chat, id, path }).await;
            });
            return;
        }
        if !GIFS_ASKED.lock().map(|mut a| a.get_or_insert_default().insert((chat, id))).unwrap_or(false) {
            return;
        }
        // Своя очередь: GIF не должны задерживать миниатюры.
        static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let (client, tx, d) = (client.clone(), tx.clone(), d.clone());
        tokio::spawn(async move {
            let Ok(_permit) = GATE.acquire().await else { return };
            let part = path.with_extension("part");
            if save_sealed(&client, &d, &part).await.is_ok() && std::fs::rename(&part, &path).is_ok() {
                let _ = tx.send(Event::GifReady { chat, id, path }).await;
            } else if let Ok(mut a) = GIFS_ASKED.lock() {
                a.get_or_insert_default().remove(&(chat, id));
            }
        });
    }
}

/// Скачивает в кэш сразу зашифрованным: открытым этот файл на диске не бывает.
async fn save_sealed<D: grammers_client::media::Downloadable>(client: &Client, what: &D, part: &std::path::Path) -> anyhow::Result<()> {
    use std::io::Write as _;
    let mut out = crate::vault::Writer::create(part)?;
    let mut chunks = client.iter_download(what);
    let done = async {
        while let Some(chunk) = chunks.next().await? {
            out.write_all(&chunk)?;
        }
        anyhow::Ok(())
    }
    .await;
    if done.is_err() {
        let _ = std::fs::remove_file(part);
    }
    done
}

/// Уже скачанная картинка сообщения: чат из кэша сразу выглядит как обычно и не прыгает,
/// когда приходит свежий ответ.
pub fn cached_preview(chat: i64, id: i32) -> Option<PathBuf> {
    let dir = &previews()?.dir;
    [".jpg", ".png", ".webp", ".bmp", ".tgs", ".webm", "_thumb.jpg"]
        .iter()
        .map(|tail| dir.join(format!("{chat}_{id}{tail}")))
        .find(|p| p.is_file())
}

/// Сколько места занимает кэш фото, видео и голосовых.
const MEDIA_BYTES: u64 = 512 << 20;

/// Убирает из кэша всё старше двух суток, а сверх `limit` — самое давнее. Свежее часа не трогаем:
/// оно может быть на экране.
fn prune_media(dir: &std::path::Path, limit: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::Duration, u64, PathBuf)> = rd
        .flatten()
        .filter_map(|f| {
            let meta = f.metadata().ok()?;
            let age = meta.modified().ok()?.elapsed().unwrap_or_default();
            meta.is_file().then(|| (age, meta.len(), f.path()))
        })
        .collect();
    // От свежих к старым: лишним оказывается хвост.
    files.sort_unstable();
    let mut total = 0;
    for (age, len, path) in files {
        total += len;
        let stale = age > std::time::Duration::from_secs(2 * 24 * 3600);
        if stale || (total > limit && age > std::time::Duration::from_secs(3600)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn previews() -> Option<&'static Previews> {
    PREVIEWS.lock().ok().and_then(|p| *p)
}

fn reactions(m: &grammers_client::message::Message) -> Vec<Reaction> {
    use grammers_client::tl::enums as e;
    let e::Message::Message(x) = &m.raw else { return Vec::new() };
    let Some(e::MessageReactions::Reactions(r)) = &x.reactions else { return Vec::new() };
    reaction_list(&r.results)
}

fn reaction_list(results: &[grammers_client::tl::enums::ReactionCount]) -> Vec<Reaction> {
    use grammers_client::tl::enums as e;
    results
        .iter()
        .filter_map(|c| {
            let e::ReactionCount::Count(c) = c;
            Some(Reaction { emoji: reactions::name(&c.reaction)?, count: c.count, mine: c.chosen_order.is_some() })
        })
        .collect()
}

/// Переводит сущности Telegram (смещения в UTF-16) в байтовые участки текста.
fn spans(text: &str, ents: Option<&Vec<grammers_client::tl::enums::MessageEntity>>) -> Vec<Span> {
    use grammers_client::tl::enums::MessageEntity as E;
    let Some(ents) = ents else { return Vec::new() };
    let range = |o: i32, l: i32| crate::model::utf16_range(text, o, l);
    let mut out = Vec::new();
    for e in ents {
        let (rg, kind) = match e {
            E::Bold(x) => (range(x.offset, x.length), SpanKind::Bold),
            E::Italic(x) => (range(x.offset, x.length), SpanKind::Italic),
            E::Underline(x) => (range(x.offset, x.length), SpanKind::Underline),
            E::Strike(x) => (range(x.offset, x.length), SpanKind::Strike),
            E::Code(x) => (range(x.offset, x.length), SpanKind::Code),
            E::Pre(x) => (range(x.offset, x.length), SpanKind::Code),
            E::Url(x) => {
                let rg = range(x.offset, x.length);
                let url = text[rg.clone()].to_string();
                (rg, SpanKind::Link(url))
            }
            E::Mention(x) => {
                let rg = range(x.offset, x.length);
                let name = text[rg.clone()].trim_start_matches('@').to_string();
                (rg, SpanKind::Mention(name))
            }
            E::MentionName(x) => (range(x.offset, x.length), SpanKind::Mention(x.user_id.to_string())),
            E::Hashtag(x) => (range(x.offset, x.length), SpanKind::Hashtag),
            E::BotCommand(x) => (range(x.offset, x.length), SpanKind::BotCommand),
            E::CustomEmoji(x) => (range(x.offset, x.length), SpanKind::CustomEmoji(x.document_id)),
            E::TextUrl(x) => (range(x.offset, x.length), SpanKind::Link(x.url.clone())),
            E::Spoiler(x) => (range(x.offset, x.length), SpanKind::Spoiler),
            E::Blockquote(x) => (range(x.offset, x.length), SpanKind::Quote),
            _ => continue,
        };
        if rg.start < rg.end {
            out.push(Span { range: rg, kind });
        }
    }
    out
}

/// Ключи, вшитые при сборке релиза (`CIEL_API_ID` / `CIEL_API_HASH`), чтобы пользователю не нужно было заводить свои.
fn builtin(name: &str) -> Option<String> {
    let v = match name {
        "TG_ID" => option_env!("CIEL_API_ID"),
        "TG_HASH" => option_env!("CIEL_API_HASH"),
        _ => None,
    };
    v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

static DATA: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Папка открытого аккаунта.
fn data() -> Option<PathBuf> {
    DATA.lock().ok().and_then(|d| d.clone())
}

fn save_json<T: serde::Serialize>(path: &std::path::Path, v: &T) {
    if let Ok(bytes) = serde_json::to_vec(v) {
        let tmp = path.with_extension("tmp");
        if crate::vault::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Что показать до ответа Telegram: список чатов, папки и аватарки прошлого запуска.
fn cached_events(dir: &std::path::Path) -> Vec<Event> {
    let chats = load_json::<Vec<Chat>>(&dir.join("chats.json")).unwrap_or_default();
    // Без файла входа впереди экран входа, а не чаты.
    if chats.is_empty() || !dir.join("cielgram.session").exists() {
        return Vec::new();
    }
    let mut out = vec![Event::Phase(Phase::Ready { me: String::new() })];
    out.extend(chats.iter().filter_map(|ch| {
        let path = dir.join("avatars").join(format!("{}.jpg", ch.id));
        path.exists().then_some(Event::Avatar { chat: ch.id, path })
    }));
    out.push(Event::Chats(chats));
    out.extend(load_json::<Vec<Folder>>(&dir.join("folders.json")).map(Event::Folders));
    out
}

fn load_json<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    serde_json::from_slice(&crate::vault::read(path).ok()?).ok()
}

/// Значение из переменной среды, `config.txt` в папке данных или вшитое при сборке.
fn setting(root: &std::path::Path, name: &str) -> Option<String> {
    let clean = |v: &str| v.trim().trim_matches('\u{feff}').trim_matches('"').trim().to_string();
    if let Ok(v) = std::env::var(name) {
        if !clean(&v).is_empty() {
            return Some(clean(&v));
        }
    }
    // Запасной путь: файл config.txt рядом с данными, строки вида TG_ID=1234567.
    let Ok(bytes) = std::fs::read(root.join("config.txt")) else { return builtin(name) };
    // Блокнот пишет UTF-8 с меткой BOM, PowerShell бывает UTF-16: понимаем оба.
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes)).into_owned()
    };
    text.lines()
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim().trim_matches('\u{feff}') == name).then(|| clean(v))
        })
        .or_else(|| builtin(name))
}

/// Как подключаться: через выбранный прокси или напрямую. Одно на открытый аккаунт и фоновые,
/// чтобы никто из них не пошёл мимо прокси.
async fn connection_params(session: &Arc<SqliteSession>) -> anyhow::Result<ConnectionParams> {
    // Прокси берётся из настроек при запуске. Мимо него не ходим, даже если он не отвечает.
    let mut params = ConnectionParams::default();
    let proxy = crate::settings::proxy();
    crate::settings::set_active_proxy(&proxy);
    if crate::mtproxy::is_link(&proxy) {
        // MTProxy: grammers ходит к переходнику на этом компьютере, а тот — к прокси.
        let server = crate::mtproxy::parse(&proxy).map_err(|e| anyhow::anyhow!(e))?;
        use grammers_session::Session as _;
        let known = Arc::clone(session);
        let dc_of: crate::mtproxy::Lookup = Arc::new(move |ip| {
            (1..=5).find(|id| known.dc_option(*id).ok().flatten().is_some_and(|d| ip == std::net::IpAddr::V4(*d.ipv4.ip()) || ip == std::net::IpAddr::V6(*d.ipv6.ip()))).map(|id| id as i16)
        });
        params.proxy_url = Some(crate::mtproxy::start(server, dc_of).await?);
        params.transport = Box::new(|| Box::new(grammers_mtproto::transport::Intermediate::new()));
    } else {
        params.proxy_url = Some(proxy).filter(|p| !p.is_empty());
    }
    Ok(params)
}

async fn run(
    root: PathBuf,
    dir: PathBuf,
    media_dir: PathBuf,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    tx: Tx,
) -> anyhow::Result<()> {
    let setting = |name: &str| setting(&root, name);
    // Ключи: переменные среды, config.txt или вшитые при сборке. Если их нет, просим ввести свои.
    let (api_id, api_hash): (i32, String) = loop {
        if let (Some(i), Some(h)) = (setting("TG_ID"), setting("TG_HASH")) {
            match i.parse::<i32>() {
                Ok(id) => break (id, h),
                Err(_) => {
                    let _ = tx
                        .send(Event::Error(tr("TG_ID должен быть числом, например 1234567 (это api_id, не api_hash и не телефон)", "TG_ID must be a number such as 1234567 (this is api_id, not api_hash and not a phone number)").into()))
                        .await;
                }
            }
        }
        let _ = tx.send(Event::Phase(Phase::NeedKeys)).await;
        loop {
            let Some(cmd) = cmds.recv().await else { anyhow::bail!(tr("окно закрыто", "the window is closed")) };
            let Cmd::Keys { id, hash } = cmd else { continue };
            let (id, hash) = (id.trim().trim_matches('"').to_string(), hash.trim().trim_matches('"').to_string());
            let Ok(_) = id.parse::<i32>() else {
                let _ = tx.send(Event::Error(tr("api_id это число, например 1234567", "api_id is a number such as 1234567").into())).await;
                continue;
            };
            if hash.len() < 16 || !hash.chars().all(|c| c.is_ascii_alphanumeric()) {
                let _ = tx.send(Event::Error(tr("api_hash это длинная строка из букв и цифр (около 32 символов)", "api_hash is a long string of letters and digits (about 32 characters)").into())).await;
                continue;
            }
            std::fs::create_dir_all(&root)?;
            crate::atomic::write(&root.join("config.txt"), format!("TG_ID={id}\nTG_HASH={hash}\n"))?;
            break;
        }
        // Читаем только что сохранённые значения.
        let text = std::fs::read_to_string(root.join("config.txt")).unwrap_or_default();
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(&format!("{k}=")).map(|v| v.trim().to_string()));
        if let (Some(i), Some(h)) = (get("TG_ID"), get("TG_HASH")) {
            if let Ok(id) = i.parse::<i32>() {
                break (id, h);
            }
        }
    };

    std::fs::create_dir_all(&dir)?;
    if let Ok(mut d) = DATA.lock() {
        *d = Some(dir.clone());
    }
    // Превью фото живут во временной папке и сами чистятся: постоянно ничего не копим.
    let _ = std::fs::create_dir_all(&media_dir);
    let _ = std::fs::remove_dir_all(dir.join("media")); // старый постоянный кэш прошлых сборок
    prune_media(&media_dir, MEDIA_BYTES);
    let watched = media_dir.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
            prune_media(&watched, MEDIA_BYTES);
        }
    });
    if let Ok(mut p) = PREVIEWS.lock() {
        *p = Some(Box::leak(Box::new(Previews {
            dir: media_dir,
            asked: Default::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(4)),
        })));
    }
    let session = Arc::new(SqliteSession::open(dir.join(crate::accounts::SESSION)).await?);
    faces::remember_session(Arc::clone(&session));
    let params = connection_params(&session).await?;
    let SenderPool { runner, updates, handle } = SenderPool::with_configuration(Arc::clone(&session), api_id, params);
    let mut updates = updates;
    let client = Client::new(handle.clone());
    tokio::spawn(runner.run());

    // Кэш прошлого запуска: список чатов виден сразу, пока идёт подключение.
    if let Some(chats) = load_json::<Vec<Chat>>(&dir.join("chats.json")) {
        if !chats.is_empty() {
            let _ = tx.send(Event::Phase(Phase::Ready { me: String::new() })).await;
            for ch in &chats {
                let p = dir.join("avatars").join(format!("{}.jpg", ch.id));
                if p.exists() {
                    let _ = tx.send(Event::Avatar { chat: ch.id, path: p }).await;
                }
            }
            let _ = tx.send(Event::Chats(chats)).await;
        }
    } else {
        let _ = tx.send(Event::Phase(Phase::Connecting)).await;
    }

    // Без сети не падаем с ошибкой, а ждём её: набранное тем временем копится в очереди команд.
    net::wait_for_server(&client, &tx).await;

    if !client.is_authorized().await? {
        let qr = qr::QrLogin {
            client: &client,
            handle: &handle,
            session: &session,
            api_id,
            api_hash: &api_hash,
            cmds: &mut cmds,
            updates: &mut updates,
            tx: &tx,
        };
        login(qr).await?;
        // Вход заново — возможно, в другой аккаунт: чужие переписки из кэша не показываем.
        crate::history_cache::clear();
    }
    let me = client.get_me().await?;
    let _ = tx
        .send(Event::Phase(Phase::Ready { me: me.full_name() }))
        .await;

    let _ = tx.send(Event::Myself(me.id().bot_api_dialog_id_unchecked())).await;
    if let Some(account) = data() {
        let client = client.clone();
        tokio::spawn(async move {
            let _ = me::keep_photo(&client, &account).await;
        });
    }

    let refs: Refs = Default::default();
    let mut avatars = Avatars::new(&dir);
    // Большой список читается десятками запросов, и Telegram может попросить подождать: из-за
    // этого программа не должна остаться без связи, список перечитаем позже.
    let mut first = true;
    let failed = match send_dialogs(&client, &tx, &refs, &mut avatars, first).await {
        Ok(()) => {
            first = false;
            false
        }
        Err(e) => {
            let _ = tx.send(Event::Error(format!("{e}"))).await;
            true
        }
    };
    if let Ok(f) = load_folders(&client).await {
        save_json(&dir.join("folders.json"), &f);
        let _ = tx.send(Event::Folders(f)).await;
    }

    let mut stream = client
        .stream_updates(updates, UpdatesConfiguration { catch_up: true })
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    // Полное перечитывание списка чатов дорогое (и Telegram за частые запросы заставляет ждать),
    // поэтому оно идёт в отдельной задаче и только когда без него не обойтись.
    let stale = Arc::new(tokio::sync::Notify::new());
    if failed {
        stale.notify_one();
    }
    {
        let (client, tx, refs, stale) = (client.clone(), tx.clone(), refs.clone(), stale.clone());
        tokio::spawn(async move {
            loop {
                stale.notified().await;
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                match send_dialogs(&client, &tx, &refs, &mut avatars, first).await {
                    Ok(()) => first = false,
                    Err(e) => {
                        let _ = tx.send(Event::Error(format!("{e}"))).await;
                        // Пока ни разу не прочитали целиком, пробуем снова.
                        if first {
                            stale.notify_one();
                        }
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            }
        });
    }
    // Чат на экране: для него одного переспрашиваем закреплённое сообщение.
    let mut opened = 0;

    // Команды не должны ждать друг друга: долгая загрузка не задерживает отправку.
    // Тексты и файлы идут своими очередями, чтобы сохранять порядок отправки.
    let (texts, texts_done) = lane(&client, &tx, &refs);
    let (files, _) = lane(&client, &tx, &refs);
    {
        let (handle, session, stale) = (handle.clone(), Arc::clone(&session), stale.clone());
        let drop_connection = move || {
            use grammers_session::Session as _;
            if let Ok(dc) = session.home_dc_id() {
                handle.disconnect_from_dc(dc);
            }
        };
        tokio::spawn(net::watch(client.clone(), tx.clone(), drop_connection, move || stale.notify_one()));
    }
    let calls = calls::Calls::spawn(client.clone(), tx.clone(), refs.clone());
    if let Some(call) = take_call(&dir) {
        calls.update(call);
    }

    // grammers сам не запоминает, какие обновления уже получены: без этого после запуска
    // старые сообщения приходят заново.
    let mut save_state = tokio::time::interval(std::time::Duration::from_secs(3));
    save_state.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Правки, удаления, реакции, отметки прочтения и черновики: их, как и очередь текстов,
    // дожидаемся, прежде чем отпустить аккаунт.
    let mut farewell = tokio::task::JoinSet::new();

    loop {
        // Порядок веток важен: состояние пишется, только когда очередь обновлений пуста.
        tokio::select! {
            biased;
            cmd = cmds.recv() => {
                if let Some(Cmd::OpenChat(id)) = &cmd {
                    opened = *id;
                }
                while farewell.try_join_next().is_some() {}
                let Some(cmd) = cmd else {
                    drop(texts);
                    let _ = texts_done.await;
                    while farewell.join_next().await.is_some() {}
                    calls.shutdown().await;
                    let _ = stream.sync_update_state().await;
                    return Ok(());
                };
                match cmd {
                    Cmd::Send { .. } | Cmd::Forward { .. } | Cmd::ForwardMany { .. } | Cmd::SendSticker { .. } | Cmd::Scheduled(crate::schedule::Request::Text { .. }) => { let _ = texts.send((cmd, None)); }
                    Cmd::SendFiles { .. } | Cmd::SendVoice { .. } | Cmd::Scheduled(crate::schedule::Request::Files { .. }) => { let _ = files.send((cmd, Some(Uploading::new()))); }
                    Cmd::CancelUpload => uploading::cancel(),
                    Cmd::Call(request) => calls.request(request),
                    cmd @ (Cmd::Find { .. } | Cmd::OpenLink { .. } | Cmd::Join { .. } | Cmd::CheckInvite(_) | Cmd::AcceptInvite(_)) => {
                        let (client, tx, refs, stale) = (client.clone(), tx.clone(), refs.clone(), stale.clone());
                        tokio::spawn(async move {
                            if find::run(client, tx, refs, cmd).await {
                                stale.notify_one();
                            }
                        });
                    }
                    Cmd::Comments(request) => {
                        tokio::spawn(comments::run(client.clone(), tx.clone(), refs.clone(), request));
                    }
                    Cmd::Replies(request) => {
                        tokio::spawn(replies::run(client.clone(), tx.clone(), refs.clone(), request));
                    }
                    Cmd::SearchAll { query, more } => {
                        let (client, tx, refs) = (client.clone(), tx.clone(), refs.clone());
                        tokio::spawn(async move { search_all::run(&client, &tx, &refs, query, more).await });
                    }
                    Cmd::Unread { chat, mark } => {
                        tokio::spawn(unread::run_around(client.clone(), tx.clone(), refs.clone(), chat, mark));
                    }
                    Cmd::Newer { chat, after } => {
                        tokio::spawn(unread::run_newer(client.clone(), tx.clone(), refs.clone(), chat, after));
                    }
                    Cmd::OpenSaved => {
                        tokio::spawn(live::open_saved(client.clone(), tx.clone(), refs.clone()));
                    }
                    Cmd::Bot(request) => {
                        tokio::spawn(bots::run(client.clone(), tx.clone(), refs.clone(), request));
                    }
                    Cmd::SignOut => match client.sign_out().await {
                        Err(e) if !e.is("AUTH_KEY_UNREGISTERED") => {
                            let _ = tx.send(Event::Error(tf!("Выйти не удалось: {e}", "Sign out failed: {e}"))).await;
                        }
                        _ => {
                            let _ = tx.send(Event::SignedOut).await;
                            return Ok(());
                        }
                    },
                    Cmd::Group(request) => {
                        let (client, tx, refs, stale) = (client.clone(), tx.clone(), refs.clone(), stale.clone());
                        tokio::spawn(async move {
                            if groups::run(client, tx, refs, request).await {
                                stale.notify_one();
                            }
                        });
                    }
                    Cmd::Manage { chat, request } => {
                        let (client, tx, refs, stale) = (client.clone(), tx.clone(), refs.clone(), stale.clone());
                        tokio::spawn(async move {
                            if manage::run(client, tx, refs, chat, request).await {
                                stale.notify_one();
                            }
                        });
                    }
                    Cmd::Account(request) => {
                        tokio::spawn(account::run(client.clone(), tx.clone(), refs.clone(), request));
                    }
                    Cmd::Me(request) => {
                        tokio::spawn(me::run(client.clone(), tx.clone(), request));
                    }
                    Cmd::Poll(request) => {
                        let (client, tx, refs) = (client.clone(), tx.clone(), refs.clone());
                        tokio::spawn(async move { polls::run(&client, &tx, &refs, request).await });
                    }
                    Cmd::Stories(request) => {
                        let (client, tx, refs) = (client.clone(), tx.clone(), refs.clone());
                        let busy = matches!(request, crate::stories::Request::Post(_)).then(Uploading::new);
                        tokio::spawn(async move {
                            let _busy = busy;
                            stories::run(&client, &tx, &refs, request).await;
                        });
                    }
                    cmd @ (Cmd::SaveDraft { .. } | Cmd::ReadUpTo { .. } | Cmd::ReadTopic { .. } | Cmd::ReadMentions { .. } | Cmd::MarkRead { .. } | Cmd::MarkUnread { .. }
                        | Cmd::Edit { .. } | Cmd::React { .. } | Cmd::DeleteMany { .. } | Cmd::Pin { .. } | Cmd::PinChat { .. } | Cmd::Mute { .. } | Cmd::MuteFor { .. } | Cmd::Archive { .. }) => {
                        let (client, tx, refs) = (client.clone(), tx.clone(), refs.clone());
                        farewell.spawn(async move { run_cmd(&client, &tx, &refs, cmd).await });
                    }
                    cmd => {
                        let (client, tx, refs) = (client.clone(), tx.clone(), refs.clone());
                        tokio::spawn(async move { run_cmd(&client, &tx, &refs, cmd).await });
                    }
                }
            }
            upd = stream.next() => {
                match upd {
                    Ok(Update::NewMessage(m)) => {
                        if let Some(peer) = m.peer_ref().await.ok().flatten() {
                            let id = peer.id.bot_api_dialog_id_unchecked();
                            if let Some(p) = previews() {
                                p.want(&client, &tx, id, &m);
                            }
                            // Ещё не встречавшийся чат живёт по общей настройке своего вида.
                            let kind = match m.peer() {
                                Some(grammers_client::peer::Peer::Channel(_)) => ChatKind::Channel,
                                Some(grammers_client::peer::Peer::Group(_)) => ChatKind::Group,
                                _ if peer.id.kind() == grammers_session::types::PeerKind::User => ChatKind::NonContact,
                                _ => ChatKind::Group,
                            };
                            if let Some(muted) = live::newcomer(id, kind) {
                                let _ = tx.send(Event::Muted(vec![(id, muted)])).await;
                            }
                            // Чата ещё нет в списке: перечитаем список.
                            let new = refs.lock().map(|mut r| {
                                let new = !r.contains_key(&id);
                                r.entry(id).or_insert(peer);
                                new
                            });
                            if new.unwrap_or(false) {
                                stale.notify_one();
                            }
                        }
                        if m.mentioned() && !m.outgoing() {
                            let shown = migrated::shown(&m);
                            let _ = tx.send(Event::Mention { chat: shown.chat, id: shown.id }).await;
                        }
                        let _ = tx.send(Event::New(to_msg(&m))).await;
                    }
                    Ok(Update::MessageEdited(m)) => {
                        if let Some(p) = previews() {
                            emoji::want(p, &client, &tx, &m);
                        }
                        let _ = tx.send(Event::Edited(to_msg(&m))).await;
                    }
                    Ok(Update::MessageDeleted(d)) => {
                        let chat = d.channel_id().map(|id| {
                            grammers_session::types::PeerId::channel_unchecked(id).bot_api_dialog_id_unchecked()
                        });
                        if chat.is_none() {
                            // Среди них могут быть сообщения старых групп, показанные в супергруппах.
                            let joined = crate::migrated::links().joined();
                            for new in joined {
                                let ids = d.messages().iter().map(|id| crate::migrated::old_id(*id)).collect();
                                let _ = tx.send(Event::Deleted { chat: Some(new), ids }).await;
                            }
                        }
                        let _ = tx.send(Event::Deleted { chat, ids: d.messages().to_vec() }).await;
                    }
                    Ok(Update::Raw(r)) => {
                        if let Some(changed) = live::notify_update(&r.raw) {
                            let _ = tx.send(Event::Muted(changed)).await;
                            live::save_notify();
                        } else if let Some(u) = calls::update(&r.raw) {
                            calls.update(u);
                        } else if let Some(ev) = raw_event(&r.raw).or_else(|| live::event(&r.raw)) {
                            if let (Event::Reactions { list, .. }, Some(p)) = (&ev, previews()) {
                                emoji::want_ids(p, &client, &tx, list.iter().filter_map(|r| crate::reactions::custom_id(&r.emoji)).collect());
                            }
                            let _ = tx.send(ev).await;
                        } else {
                            live::refresh(&client, &tx, &refs, &r.raw, opened);
                        }
                    }
                    Ok(_) => {}
                    Err(e) => { let _ = tx.send(Event::Error(format!("{e}"))).await; }
                }
            }
            _ = save_state.tick() => {
                let over = live::expired_mutes();
                if !over.is_empty() {
                    let _ = tx.send(Event::Muted(over)).await;
                }
                live::save_notify();
                if let Err(e) = stream.sync_update_state().await {
                    let _ = tx.send(Event::Error(format!("{e}"))).await;
                }
            }
        }
    }
}

/// Отправка набранного текста. Без связи ждёт и уходит ровно один раз.
async fn send_text(client: &Client, tx: &Tx, peer: PeerRef, chat: i64, text: &str, reply_to: Option<i32>, quote: Option<Quote>) -> anyhow::Result<()> {
    use grammers_client::tl;
    let (plain, spans) = crate::markup::parse(text);
    // Упоминанию по имени нужен ключ доступа, его подставляет только сам grammers.
    let sent = if quote.is_none() && spans.iter().any(|s| matches!(s.kind, SpanKind::Mention(_))) {
        Some(client.send_message(peer, text_message(text).reply_to(reply_to)).await?)
    } else {
        let marks = entities(&plain, &spans).into_iter().filter(|e| !matches!(e, tl::enums::MessageEntity::MentionName(_))).collect();
        let (quote_text, quote_entities, quote_offset) = match quote {
            Some(q) => {
                let marks = entities(&q.text, &q.spans);
                (Some(q.text), (!marks.is_empty()).then_some(marks), Some(q.offset))
            }
            None => (None, None, None),
        };
        let reply = reply_to.map(|id| {
            tl::types::InputReplyToMessage { reply_to_msg_id: id, top_msg_id: None, reply_to_peer_id: None, quote_text, quote_entities, quote_offset, monoforum_peer_id: None, todo_item_id: None, poll_option: None, quote_rich: None }.into()
        });
        let request = outbox::request(peer, plain, marks, reply);
        match outbox::deliver(client, tx, chat, &request).await? {
            // Уже ушло: не вышло перечитать — сообщение придёт с обновлением списка.
            Some(id) => client.get_messages_by_id(peer, &[id]).await.ok().and_then(|mut found| found.pop().flatten()),
            None => None,
        }
    };
    let Some(m) = sent else {
        let _ = tx.send(Event::Resync(chat)).await;
        return Ok(());
    };
    let _ = tx.send(Event::New(to_msg(&m))).await;
    if text.contains('.') && link_preview(&m).is_none() {
        late_preview(client, tx, peer, chat, m.id());
    }
    Ok(())
}

/// Адреса чатов, общие для всех задач.
type Refs = Arc<std::sync::Mutex<HashMap<i64, PeerRef>>>;

/// Очередь команд, выполняемых строго по порядку.
fn lane(client: &Client, tx: &Tx, refs: &Refs) -> (mpsc::UnboundedSender<(Cmd, Option<Uploading>)>, tokio::task::JoinHandle<()>) {
    let (send, mut recv) = mpsc::unbounded_channel::<(Cmd, Option<Uploading>)>();
    let (client, tx, refs) = (client.clone(), tx.clone(), refs.clone());
    let done = tokio::spawn(async move {
        while let Some((cmd, _busy)) = recv.recv().await {
            run_cmd(&client, &tx, &refs, cmd).await;
        }
    });
    (send, done)
}

async fn run_cmd(client: &Client, tx: &Tx, refs: &Refs, cmd: Cmd) {
    let _sent = unsent::Guard::of(&cmd);
    let mut known = refs.lock().map(|r| r.clone()).unwrap_or_default();
    let name = format!("{cmd:?}");
    let name = name.split([' ', '(', '{']).next().unwrap_or_default().to_string();
    let started = std::time::Instant::now();
    let typed = match &cmd {
        Cmd::Send { chat, text, reply_to, .. } => Some((*chat, text.clone(), *reply_to, None)),
        Cmd::SendFiles { chat, caption, reply_to, .. } => Some((*chat, caption.clone(), *reply_to, None)),
        Cmd::Edit { chat, id, text } => Some((*chat, text.clone(), None, Some(*id))),
        _ => None,
    };
    let loading = match &cmd {
        Cmd::Download { chat, id } | Cmd::Stream { chat, id } => Some((*chat, *id)),
        _ => None,
    };
    let voice = match &cmd {
        Cmd::SendVoice { chat, voice, reply_to } => Some((*chat, voice.clone(), *reply_to)),
        _ => None,
    };
    if let Err(e) = handle_cmd(client, tx, &mut known, cmd).await {
        if let Some((chat, voice, reply_to)) = voice {
            let _ = tx.send(Event::VoiceFailed { chat, voice, reply_to, error: format!("{e}") }).await;
            return;
        }
        let _ = match typed {
            Some((chat, text, reply_to, edit)) => {
                tx.send(Event::SendFailed { chat, text, reply_to, edit, error: format!("{e}") }).await
            }
            None => match loading {
                Some((chat, id)) => tx.send(Event::DownloadFailed { chat, id, error: format!("{e}") }).await,
                None => tx.send(Event::Error(format!("{e}"))).await,
            },
        };
    }
    log_slow(&name, started.elapsed());
}

/// Загруженный файл и то, что Telegram надо знать о видео.
struct Upload {
    file: grammers_client::media::Uploaded,
    kind: outgoing::Kind,
    video: Option<(grammers_client::media::Attribute, grammers_client::media::Uploaded)>,
}

/// Загружает файл пользователя как есть, а свой зашифрованный (голосовое, вставленную картинку) —
/// расшифровывая в памяти: открытой копии на диске не появляется.
async fn upload_path(client: &Client, path: &std::path::Path) -> std::io::Result<grammers_client::media::Uploaded> {
    let _moving = net::Transfer::new();
    if !crate::vault::is_sealed(path) {
        return client.upload_file(path).await;
    }
    let data = crate::vault::read(path)?;
    let size = data.len();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    client.upload_stream(&mut std::io::Cursor::new(data), size, name).await
}

async fn upload(client: &Client, path: PathBuf, kind: outgoing::Kind, meter: &mut uploading::Meter) -> anyhow::Result<Upload> {
    let file = uploading::upload(client, &path, meter).await?;
    let mut video = None;
    if kind == outgoing::Kind::Video {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cover = outgoing::temp_media().join(format!("cover-{}-{n}.jpg", std::process::id()));
        let to = cover.clone();
        // Не разобрали ролик: уйдёт обычным файлом.
        if let Ok(Ok((w, h, duration))) = tokio::task::spawn_blocking(move || crate::video::probe(&path, &to)).await {
            let info = grammers_client::media::Attribute::Video { round_message: false, supports_streaming: true, duration, w, h };
            video = Some((info, client.upload_file(&cover).await?));
        }
        let _ = std::fs::remove_file(cover);
    }
    Ok(Upload { file, kind, video })
}

/// Отправляет один альбом; одиночный файл — обычным сообщением.
async fn send_album(
    client: &Client,
    tx: &Tx,
    chat: i64,
    peer: PeerRef,
    album: Vec<(PathBuf, outgoing::Kind)>,
    caption: &str,
    reply_to: Option<i32>,
    meter: &mut uploading::Meter,
) -> anyhow::Result<Option<i32>> {
    let mut ups = Vec::new();
    for (path, kind) in album {
        // Отменить можно, пока файл грузится: отправленное сообщение уже не отзываем.
        tokio::select! {
            up = upload(client, path, kind, meter) => ups.push(up?),
            () = uploading::CANCEL.notified() => anyhow::bail!(tr("отправка отменена", "the upload was cancelled")),
        }
    }
    let sent = if ups.len() == 1 {
        let Some(u) = ups.pop() else { return Ok(None) };
        let msg = formatted(caption).reply_to(reply_to);
        let msg = match (u.kind, u.video) {
            (outgoing::Kind::Photo, _) => msg.photo(u.file),
            (_, Some((info, cover))) => msg.document(u.file).attribute(info).thumbnail(cover),
            _ => msg.file(u.file),
        };
        vec![Some(client.send_message(peer, msg).await?)]
    } else {
        let medias = ups
            .into_iter()
            .enumerate()
            .map(|(i, u)| {
                let (plain, spans) = crate::markup::parse(if i == 0 { caption } else { "" });
                let marks = entities(&plain, &spans);
                let m = grammers_client::media::InputMedia::new().caption(plain).fmt_entities(marks).reply_to(reply_to);
                match (u.kind, u.video) {
                    (outgoing::Kind::Photo, _) => m.photo(u.file),
                    (_, Some((info, cover))) => m.document(u.file).attribute(info).thumbnail(cover),
                    _ => m.file(u.file),
                }
            })
            .collect();
        client.send_album(peer, medias).await?
    };
    let lost = sent.iter().filter(|m| m.is_none()).count();
    // Тема форума, в которую легло отправленное: туда же пойдут следующие части.
    let mut topic = None;
    for m in sent.into_iter().flatten() {
        if let Some(p) = previews() {
            p.want(client, tx, chat, &m);
        }
        let msg = to_msg(&m);
        topic = topic.or(Some(msg.topic).filter(|t| *t > 1));
        let _ = tx.send(Event::New(msg)).await;
    }
    if lost > 0 {
        let _ = tx.send(Event::Error(tf!("Не отправилось файлов: {lost}", "Files not sent: {lost}"))).await;
    }
    Ok(topic)
}

/// Долгие запросы пишутся в `slow.log`: только название команды и время, без содержимого.
fn log_slow(what: &str, took: std::time::Duration) {
    use std::io::Write as _;
    if took.as_secs() < 2 {
        return;
    }
    let Some(dir) = data() else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("slow.log")) {
        let _ = writeln!(f, "{now} {what} {:.1}s", took.as_secs_f32());
    }
}

async fn login(mut ways: qr::QrLogin<'_>) -> anyhow::Result<()> {
    let (client, api_hash, tx) = (ways.client, ways.api_hash, ways.tx);
    let mut token: Option<LoginToken> = None;
    let mut pass: Option<PasswordToken> = None;
    let _ = tx.send(Event::Phase(Phase::NeedPhone)).await;
    loop {
        let Some(cmd) = ways.cmds.recv().await else { anyhow::bail!(tr("окно закрыто", "the window is closed")) };
        match cmd {
            Cmd::Qr => {
                if ways.run().await? == qr::Outcome::SignedIn {
                    return Ok(());
                }
                let _ = tx.send(Event::Phase(Phase::NeedPhone)).await;
            }
            // «Изменить номер» с шага кода или пароля: всё начатое бросаем.
            Cmd::QrCancel => {
                token = None;
                pass = None;
                let _ = tx.send(Event::Phase(Phase::NeedPhone)).await;
            }
            Cmd::Phone(p) => match client.request_login_code(p.trim(), api_hash).await {
                Ok(t) => {
                    token = Some(t);
                    let _ = tx.send(Event::Phase(Phase::NeedCode)).await;
                }
                Err(e) => { let _ = tx.send(Event::Error(format!("{e}"))).await; }
            },
            Cmd::Code(c) => {
                let Some(t) = &token else { continue };
                match client.sign_in(t, c.trim()).await {
                    Ok(_) => return Ok(()),
                    Err(SignInError::PasswordRequired(pt)) => {
                        let hint = pt.hint().unwrap_or("").to_string();
                        pass = Some(pt);
                        let _ = tx.send(Event::Phase(Phase::NeedPassword { hint })).await;
                    }
                    Err(SignInError::InvalidCode) => {
                        let _ = tx.send(Event::Error(tr("Неверный код", "Wrong code").into())).await;
                    }
                    Err(e) => {
                        let expired = e.to_string().contains("PHONE_CODE_EXPIRED");
                        // По старому коду уже не войти: снова спрашиваем номер.
                        // Смена шага стирает ошибку, поэтому она уходит следом.
                        if expired {
                            let _ = tx.send(Event::Phase(Phase::NeedPhone)).await;
                        }
                        let _ = tx.send(Event::Error(format!("{e}"))).await;
                    }
                }
            }
            Cmd::Password(p) => {
                let Some(pt) = pass.take() else { continue };
                match client.check_password(pt, p.trim()).await {
                    Ok(_) => return Ok(()),
                    // Опечатка в пароле: остаёмся на этом шаге, а не начинаем с номера.
                    Err(SignInError::InvalidPassword(again)) => {
                        pass = Some(again);
                        let _ = tx.send(Event::Error(tr("Неверный пароль", "Wrong password").into())).await;
                    }
                    Err(e) => {
                        // Токен пароля одноразовый: просим код заново.
                        let _ = tx.send(Event::Phase(Phase::NeedPhone)).await;
                        let _ = tx.send(Event::Error(format!("{e}"))).await;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Столько первых чатов списка получают фото сразу, остальные — по одному и с паузой:
/// тысячи скачиваний подряд Telegram считает наплывом.
const EAGER_AVATARS: usize = 200;

/// Скачивание аватарок в `<данные>/avatars/<id>.jpg`, не больше четырёх одновременно.
struct Avatars {
    dir: PathBuf,
    requested: Arc<std::sync::Mutex<HashSet<i64>>>,
    gate: Arc<tokio::sync::Semaphore>,
    slow: Arc<tokio::sync::Semaphore>,
}

impl Avatars {
    fn new(data: &std::path::Path) -> Self {
        let dir = data.join("avatars");
        let _ = std::fs::create_dir_all(&dir);
        Self { dir, requested: Default::default(), gate: Arc::new(tokio::sync::Semaphore::new(4)), slow: Arc::new(tokio::sync::Semaphore::new(1)) }
    }

    fn want(&mut self, client: &Client, tx: &Tx, id: i64, peer: &grammers_client::peer::Peer) {
        let Ok(mut requested) = self.requested.lock() else { return };
        if !requested.insert(id) {
            return;
        }
        let asked = requested.len();
        drop(requested);
        let path = self.dir.join(format!("{id}.jpg"));
        if std::fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) {
            let _ = tx.try_send(Event::Avatar { chat: id, path });
            return;
        }
        let late = asked > EAGER_AVATARS;
        let gate = if late { self.slow.clone() } else { self.gate.clone() };
        let (client, tx, peer, requested) = (client.clone(), tx.clone(), peer.clone(), self.requested.clone());
        let pace = std::time::Duration::from_millis(if late { 300 } else { 0 });
        tokio::spawn(async move {
            match fetch_photo(&client, &peer, &path, &gate, pace).await {
                Ok(true) => {
                    let _ = tx.send(Event::Avatar { chat: id, path }).await;
                }
                Ok(false) => {}
                // Не вышло и с повторами: спросим снова при следующем чтении списка.
                Err(()) => {
                    if let Ok(mut r) = requested.lock() {
                        r.remove(&id);
                    }
                }
            }
        });
    }
}

/// Качает фото собеседника в `path`. Разовый сбой повторяем, иначе человек остаётся без фото
/// до перезапуска. `Ok(false)` — фото у него нет, `Err` — скачать так и не вышло.
async fn fetch_photo(
    client: &Client,
    peer: &grammers_client::peer::Peer,
    path: &std::path::Path,
    gate: &tokio::sync::Semaphore,
    pace: std::time::Duration,
) -> Result<bool, ()> {
    // Одного человека могут качать из двух мест разом: у каждой загрузки свой недокачанный файл.
    static PART: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let part = path.with_extension(format!("{}.part", PART.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    for wait in [0, 3, 20] {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let Ok(_permit) = gate.acquire().await else { return Err(()) };
        tokio::time::sleep(pace).await;
        match peer.photo(false).await {
            Ok(None) => return Ok(false),
            Ok(Some(photo)) => {
                if save_sealed(client, &photo, &part).await.is_ok() && std::fs::rename(&part, path).is_ok() {
                    return Ok(true);
                }
                let _ = std::fs::remove_file(&part);
            }
            Err(_) => {}
        }
    }
    Err(())
}

async fn send_dialogs(
    client: &Client,
    tx: &Tx,
    refs: &Refs,
    avatars: &mut Avatars,
    first: bool,
) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    // До списка: чат без своей настройки считается по общей.
    live::load_shared(client).await;
    let mut it = client.iter_dialogs().limit(MAX_DIALOGS);
    let mut chats = Vec::new();
    // Список из прошлого запуска уже на экране: неполным его не заменяем.
    let mut early = !data().is_some_and(|d| d.join("chats.json").exists());
    let mut readonly = Vec::new();
    let mut mentioned = Vec::new();
    let mut marks = Vec::new();
    let mut drafts = Vec::new();
    while let Some(d) = it.next().await? {
        let id = d.peer_id().bot_api_dialog_id_unchecked();
        if let Ok(mut r) = refs.lock() {
            r.insert(id, d.peer_ref());
        }
        // Строка самой папки «Архив» чатом не является.
        if !matches!(&d.raw, grammers_client::tl::enums::Dialog::Dialog(_)) {
            continue;
        }
        avatars.want(client, tx, id, d.peer());
        let (unread, read_outbox) = match &d.raw {
            grammers_client::tl::enums::Dialog::Dialog(x) => (x.unread_count, x.read_outbox_max_id),
            _ => (0, 0),
        };
        if let grammers_client::tl::enums::Dialog::Dialog(x) = &d.raw {
            marks.push((id, x.read_inbox_max_id));
        }
        if matches!(&d.raw, grammers_client::tl::enums::Dialog::Dialog(x) if x.unread_mentions_count > 0) {
            mentioned.push(id);
        }
        if let grammers_client::tl::enums::Dialog::Dialog(grammers_client::tl::types::Dialog { draft: Some(draft), .. }) = &d.raw {
            drafts.push((id, live::draft_text(draft)));
        }
        let kind = match d.peer() {
            grammers_client::peer::Peer::User(u) if u.is_bot() => ChatKind::Bot,
            grammers_client::peer::Peer::User(u) if u.contact() => ChatKind::Contact,
            grammers_client::peer::Peer::User(_) => ChatKind::NonContact,
            grammers_client::peer::Peer::Channel(_) => ChatKind::Channel,
            _ => ChatKind::Group,
        };
        // Преобразованная в супергруппу обычная группа остаётся в ответе Telegram пустой оболочкой.
        if matches!(d.peer(), grammers_client::peer::Peer::Group(g)
            if matches!(&g.raw, grammers_client::tl::enums::Chat::Chat(c) if c.migrated_to.is_some()))
        {
            continue;
        }
        // Переписка с собой называется не своим именем, а «Избранное».
        let name = match d.peer() {
            grammers_client::peer::Peer::User(u) if u.is_self() => live::saved_name().to_string(),
            _ if id == crate::replies::CHAT => crate::replies::name().to_string(),
            peer => name_of(peer),
        };
        if let Ok(mut n) = NAMES.lock() {
            n.insert(id, name_of(d.peer()));
        }
        let room = match d.peer() {
            grammers_client::peer::Peer::Channel(c) => Some(grammers_client::tl::enums::Chat::Channel(c.raw.clone())),
            grammers_client::peer::Peer::Group(g) => Some(g.raw.clone()),
            _ => None,
        };
        // В «Ответы» писать некуда.
        if id == crate::replies::CHAT || room.is_some_and(|room| !rights::can_write(&room)) {
            readonly.push(id);
        }
        let pinned = matches!(&d.raw, grammers_client::tl::enums::Dialog::Dialog(x) if x.pinned);
        let top = match &d.raw {
            grammers_client::tl::enums::Dialog::Dialog(x) => x.top_message,
            _ => 0,
        };
        let (muted, unread_mark) = match &d.raw {
            grammers_client::tl::enums::Dialog::Dialog(x) => (live::listed(id, kind, &x.notify_settings), x.unread_mark),
            _ => (false, false),
        };
        chats.push(Chat {
            id,
            top,
            pinned,
            muted,
            unread_mark,
            archived: matches!(&d.raw, grammers_client::tl::enums::Dialog::Dialog(x) if x.folder_id == Some(1)),
            forum: matches!(d.peer(), grammers_client::peer::Peer::Group(g)
                if matches!(&g.raw, grammers_client::tl::enums::Chat::Channel(c) if c.forum)),
            name,
            last_text: d.last_message.as_ref().map(|m| list_line(&m.raw, &m.sender().map(name_of).unwrap_or_default())).unwrap_or_default(),
            last_date: d.last_message.as_ref().map(|m| m.date().as_second()).unwrap_or(0),
            unread,
            kind,
            read_outbox,
            username: d.peer().username().filter(|n| !n.is_empty()).or_else(|| d.peer().usernames().first().copied()).unwrap_or_default().to_string(),
        });
        // Первый запуск у большого аккаунта: первые чаты показываем, не дожидаясь остальных.
        if early && chats.len() == 100 {
            early = false;
            let _ = tx.send(Event::Chats(chats.clone())).await;
        }
    }
    // Отдельный запрос архива даёт его порядок (сначала закреплённые) и чаты, не вошедшие в общий список.
    match archived_dialogs(client, refs, &chats, &mut readonly, &mut mentioned, &mut drafts).await {
        Ok((more, order)) => merge_archive(&mut chats, more, &order),
        Err(e) => {
            let _ = tx.send(Event::Error(tf!("Не удалось загрузить архив: {e}", "Could not load the archive: {e}"))).await;
        }
    }
    for folder in [0, 1] {
        match pinned_dialogs(client, refs, &chats, folder, &mut readonly, &mut mentioned, &mut drafts).await {
            Ok((more, order)) => apply_pins(&mut chats, more, &order, folder == 1),
            Err(e) => {
                let _ = tx.send(Event::Error(tf!("Не удалось загрузить закреплённые чаты: {e}", "Could not load the pinned chats: {e}"))).await;
            }
        }
    }
    if let Some(d) = data() {
        save_json(&d.join("chats.json"), &chats);
    }
    live::save_notify();
    let _ = tx.send(Event::ReadOnly(readonly)).await;
    let _ = tx.send(Event::Mentioned(mentioned)).await;
    let _ = tx.send(Event::ReadMarks(marks)).await;
    // Только в первый раз: дальше черновики приходят обновлениями, а собранное за долгое
    // перечитывание уже устарело и вернуло бы в поле ввода только что отправленное.
    if first {
        let _ = tx.send(Event::Drafts(drafts)).await;
    }
    let _ = tx.send(Event::Chats(chats)).await;
    log_slow("Dialogs", started.elapsed());
    Ok(())
}

/// Сколько чатов списка (и столько же архива) читаем: запас на очень большой аккаунт.
const MAX_DIALOGS: usize = 5000;
/// Столько Telegram отдаёт за один запрос.
const DIALOG_PAGE: usize = 100;

/// Откуда просить следующую страницу списка: по последнему чату, у которого известно сообщение.
/// `None` — страница последняя. `last` — номер и дата верхнего сообщения каждого чата по порядку.
fn next_page(got: usize, sliced: bool, last: &[(i64, i32, i32)]) -> Option<(i64, i32, i32)> {
    if !sliced || got < DIALOG_PAGE {
        return None;
    }
    last.last().copied()
}

/// Строка сообщения для списка чатов.
pub fn preview_text(m: &Msg) -> String {
    let line = m.quote_line();
    if line.is_empty() { tr("Вложение", "Attachment").to_string() } else { line }
}

/// Та же строка по сообщению из списка чатов: у звонка, нового участника и других событий
/// и у вложения без подписи своего текста нет.
pub(crate) fn list_line(raw: &grammers_client::tl::enums::Message, who: &str) -> String {
    use grammers_client::tl::enums as e;
    match raw {
        e::Message::Empty(_) => String::new(),
        e::Message::Service(s) => kinds::service_text(&s.action, who),
        e::Message::Message(m) if !m.message.is_empty() => crate::markup::mask(&m.message, &spans(&m.message, m.entities.as_ref())),
        e::Message::Message(m) => {
            let media = raw_media(raw);
            if media.is_none() && m.media.is_none() {
                return String::new();
            }
            preview_text(&Msg { media, ..demo_msg(0, m.id) })
        }
    }
}

/// Складывает архив с общим списком: `order` — номера чатов архива по порядку сервера и закреплены ли они.
fn merge_archive(chats: &mut Vec<Chat>, more: Vec<Chat>, order: &[(i64, bool)]) {
    chats.extend(more);
    let at: HashMap<i64, (usize, bool)> = order.iter().enumerate().map(|(i, (id, pinned))| (*id, (i, *pinned))).collect();
    for c in chats.iter_mut() {
        if let Some((_, pinned)) = at.get(&c.id) {
            c.archived = true;
            c.pinned = *pinned;
        }
    }
    // Сортировка устойчивая: общий список остаётся как был и идёт первым.
    chats.sort_by_key(|c| if c.archived { (1, at.get(&c.id).map_or(usize::MAX, |p| p.0)) } else { (0, 0) });
}

/// Части ответа Telegram со списком чатов.
struct Answer {
    dialogs: Vec<grammers_client::tl::enums::Dialog>,
    messages: Vec<grammers_client::tl::enums::Message>,
    users: Vec<grammers_client::tl::enums::User>,
    groups: Vec<grammers_client::tl::enums::Chat>,
}

/// Куда складывается разобранное.
struct Found<'a> {
    out: &'a mut Vec<Chat>,
    listed: &'a mut HashSet<i64>,
    order: &'a mut Vec<(i64, bool)>,
    offsets: &'a mut Vec<(i64, i32, i32)>,
    readonly: &'a mut Vec<i64>,
    mentioned: &'a mut Vec<i64>,
    drafts: &'a mut Vec<(i64, String)>,
}

/// Чаты из ответа: в `out` — те, которых нет в `known`, в `order` — все по порядку сервера.
fn read_dialogs(answer: Answer, refs: &Refs, known: &mut HashSet<i64>, found: &mut Found) {
    use grammers_client::tl;
    use grammers_session::types::{PeerAuth, PeerId};
    let Answer { dialogs, messages, users, groups } = answer;
    let mut own = None;
    let id_of = |p: &tl::enums::Peer| {
        match p {
            tl::enums::Peer::User(x) => PeerId::user_unchecked(x.user_id),
            tl::enums::Peer::Chat(x) => PeerId::chat_unchecked(x.chat_id),
            tl::enums::Peer::Channel(x) => PeerId::channel_unchecked(x.channel_id),
        }
    };
    // Имя, вид, имя пользователя и ключ доступа каждого участника ответа.
    let mut peers: HashMap<i64, (PeerId, String, ChatKind, String, i64)> = HashMap::new();
    for u in users {
        let tl::enums::User::User(u) = u else { continue };
        if u.is_self {
            own = Some(PeerId::user_unchecked(u.id).bot_api_dialog_id_unchecked());
        }
        let pid = PeerId::user_unchecked(u.id);
        let name = [u.first_name.as_deref(), u.last_name.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let kind = if u.bot { ChatKind::Bot } else if u.contact { ChatKind::Contact } else { ChatKind::NonContact };
        peers.insert(pid.bot_api_dialog_id_unchecked(), (pid, name, kind, find::handle(u.username.as_deref(), u.usernames.as_deref()), u.access_hash.unwrap_or(0)));
    }
    let people: HashMap<i64, String> = peers.iter().map(|(id, p)| (*id, p.1.clone())).collect();
    let mut forums = HashSet::new();
    for g in groups {
        if !rights::can_write(&g) {
            let id = match &g {
                tl::enums::Chat::Chat(c) => Some(PeerId::chat_unchecked(c.id)),
                tl::enums::Chat::Channel(c) => Some(PeerId::channel_unchecked(c.id)),
                _ => None,
            };
            found.readonly.extend(id.map(|id| id.bot_api_dialog_id_unchecked()));
        }
        match g {
            tl::enums::Chat::Chat(c) if c.migrated_to.is_none() => {
                let pid = PeerId::chat_unchecked(c.id);
                peers.insert(pid.bot_api_dialog_id_unchecked(), (pid, c.title, ChatKind::Group, String::new(), 0));
            }
            tl::enums::Chat::Channel(c) => {
                let pid = PeerId::channel_unchecked(c.id);
                if c.forum {
                    forums.insert(pid.bot_api_dialog_id_unchecked());
                }
                let kind = if c.broadcast { ChatKind::Channel } else { ChatKind::Group };
                peers.insert(pid.bot_api_dialog_id_unchecked(), (pid, c.title, kind, find::handle(c.username.as_deref(), c.usernames.as_deref()), c.access_hash.unwrap_or(0)));
            }
            _ => {}
        }
    }
    for d in dialogs {
        let tl::enums::Dialog::Dialog(d) = d else { continue };
        let id = id_of(&d.peer).bot_api_dialog_id_unchecked();
        let date = messages.iter().find_map(|m| match m {
            tl::enums::Message::Message(m) if m.id == d.top_message && id_of(&m.peer_id) == id_of(&d.peer) => Some(m.date),
            tl::enums::Message::Service(m) if m.id == d.top_message && id_of(&m.peer_id) == id_of(&d.peer) => Some(m.date),
            _ => None,
        });
        if let Some(date) = date {
            found.offsets.push((id, d.top_message, date));
        }
        if found.listed.insert(id) {
            found.order.push((id, d.pinned));
        }
        if !known.insert(id) {
            continue;
        }
        let Some((pid, name, kind, username, hash)) = peers.get(&id).cloned() else { continue };
        if d.unread_mentions_count > 0 {
            found.mentioned.push(id);
        }
        if let Some(draft) = &d.draft {
            found.drafts.push((id, live::draft_text(draft)));
        }
        if let Ok(mut r) = refs.lock() {
            r.insert(id, PeerRef { id: pid, auth: PeerAuth::from_hash(hash) });
        }
        if let Ok(mut n) = NAMES.lock() {
            n.insert(id, name.clone());
        }
        let last = messages.iter().find_map(|m| {
            let (top, peer, from, out, date) = match m {
                tl::enums::Message::Message(m) => (m.id, &m.peer_id, &m.from_id, m.out, m.date),
                tl::enums::Message::Service(m) => (m.id, &m.peer_id, &m.from_id, m.out, m.date),
                tl::enums::Message::Empty(_) => return None,
            };
            if top != d.top_message || id_of(peer) != pid {
                return None;
            }
            // Без отправителя: в личной переписке своё написал я, остальное — от самого чата.
            let author = match from {
                Some(from) => Some(id_of(from).bot_api_dialog_id_unchecked()),
                None if out && matches!(peer, tl::enums::Peer::User(_)) => own,
                None => Some(id),
            };
            let who = author.and_then(|a| NAMES.lock().ok()?.get(&a).cloned().or_else(|| people.get(&a).cloned())).unwrap_or_default();
            Some((list_line(m, &who), i64::from(date)))
        });
        let (last_text, last_date) = last.unwrap_or_default();
        found.out.push(Chat {
            id,
            name: if Some(id) == own { live::saved_name().to_string() } else { name },
            last_text,
            last_date,
            unread: d.unread_count,
            kind,
            read_outbox: d.read_outbox_max_id,
            username,
            pinned: d.pinned,
            muted: live::listed(id, kind, &d.notify_settings),
            archived: d.folder_id == Some(1),
            forum: forums.contains(&id),
            unread_mark: d.unread_mark,
            top: d.top_message,
        });
    }
}

/// Складывает с общим списком закреплённые чаты папки: сервер отдаёт их сверху вниз.
fn apply_pins(chats: &mut Vec<Chat>, more: Vec<Chat>, order: &[i64], archived: bool) {
    chats.extend(more);
    crate::model::pin_order(chats, order, archived);
}

/// Закреплённые чаты общего списка (папка 0) или архива (1): чаты, которых нет в `have`, и порядок.
/// В общем списке всех чатов Telegram закрепления не отмечает, их спрашивают отдельно.
async fn pinned_dialogs(client: &Client, refs: &Refs, have: &[Chat], folder_id: i32, readonly: &mut Vec<i64>, mentioned: &mut Vec<i64>, drafts: &mut Vec<(i64, String)>) -> anyhow::Result<(Vec<Chat>, Vec<i64>)> {
    use grammers_client::tl;
    let tl::enums::messages::PeerDialogs::Dialogs(d) = client.invoke(&tl::functions::messages::GetPinnedDialogs { folder_id }).await?;
    let mut known: HashSet<i64> = have.iter().map(|c| c.id).collect();
    let (mut out, mut listed, mut order, mut offsets) = (Vec::new(), HashSet::new(), Vec::new(), Vec::new());
    let answer = Answer { dialogs: d.dialogs, messages: d.messages, users: d.users, groups: d.chats };
    read_dialogs(answer, refs, &mut known, &mut Found { out: &mut out, listed: &mut listed, order: &mut order, offsets: &mut offsets, readonly, mentioned, drafts });
    Ok((out, order.into_iter().map(|(id, _)| id).collect()))
}

/// Чаты из архива (папка 1): те, которых ещё нет в `have`, и порядок всего архива.
async fn archived_dialogs(client: &Client, refs: &Refs, have: &[Chat], readonly: &mut Vec<i64>, mentioned: &mut Vec<i64>, drafts: &mut Vec<(i64, String)>) -> anyhow::Result<(Vec<Chat>, Vec<(i64, bool)>)> {
    use grammers_client::tl;
    let mut request = tl::functions::messages::GetDialogs {
        exclude_pinned: false,
        folder_id: Some(1),
        offset_date: 0,
        offset_id: 0,
        offset_peer: tl::enums::InputPeer::Empty,
        limit: DIALOG_PAGE as i32,
        hash: 0,
    };
    let mut out = Vec::new();
    // Что уже есть в списке: при тысячах чатов перебор всего списка на каждый был бы долгим.
    let mut known: HashSet<i64> = have.iter().map(|c| c.id).collect();
    let mut order = Vec::new();
    let mut listed = HashSet::new();
    loop {
        let (dialogs, messages, users, groups, sliced) = match client.invoke(&request).await? {
            tl::enums::messages::Dialogs::Dialogs(d) => (d.dialogs, d.messages, d.users, d.chats, false),
            tl::enums::messages::Dialogs::Slice(d) => (d.dialogs, d.messages, d.users, d.chats, true),
            tl::enums::messages::Dialogs::NotModified(_) => break,
        };
        let got = dialogs.len();
        let before = order.len();
        let mut offsets = Vec::new();
        let answer = Answer { dialogs, messages, users, groups };
        read_dialogs(answer, refs, &mut known, &mut Found { out: &mut out, listed: &mut listed, order: &mut order, offsets: &mut offsets, readonly, mentioned, drafts });
        let Some((id, offset_id, offset_date)) = next_page(got, sliced, &offsets) else { break };
        // Ничего нового не пришло: сервер отдаёт то же самое.
        if order.len() == before || order.len() >= MAX_DIALOGS {
            break;
        }
        let Some(peer) = refs.lock().ok().and_then(|r| r.get(&id).copied()) else { break };
        request.exclude_pinned = true;
        (request.offset_id, request.offset_date, request.offset_peer) = (offset_id, offset_date, peer.into());
    }
    Ok((out, order))
}

fn seen_of(status: &grammers_client::tl::enums::UserStatus) -> crate::seen::Seen {
    use crate::seen::Seen;
    use grammers_client::tl::enums::UserStatus as S;
    match status {
        S::Online(x) => Seen::Online { until: x.expires.into() },
        S::Offline(x) => Seen::At(x.was_online.into()),
        S::Recently(_) => Seen::Recently,
        S::LastWeek(_) => Seen::LastWeek,
        S::LastMonth(_) => Seen::LastMonth,
        S::Empty => Seen::LongAgo,
    }
}

fn raw_event(u: &grammers_client::tl::enums::Update) -> Option<Event> {
    use grammers_client::tl::enums as e;
    use grammers_session::types::PeerId;
    let id = |p: PeerId| p.bot_api_dialog_id_unchecked();
    let typing = |a: &e::SendMessageAction| !matches!(a, e::SendMessageAction::SendMessageCancelAction);
    let peer = peer_chat;
    match u {
        e::Update::MessagePoll(_) => polls::event(u),
        e::Update::Story(_) | e::Update::ReadStories(_) => stories::event(u),
        e::Update::NewScheduledMessage(x) => match &x.message {
            e::Message::Message(m) => Some(Event::Scheduled(crate::schedule::Reply::Changed { chat: peer(&m.peer_id) })),
            _ => None,
        },
        e::Update::DeleteScheduledMessages(x) => Some(Event::Scheduled(crate::schedule::Reply::Changed { chat: peer(&x.peer) })),
        e::Update::UserStatus(x) => Some(Event::Seen { chat: id(PeerId::user_unchecked(x.user_id)), seen: seen_of(&x.status) }),
        e::Update::ReadMessagesContents(x) => Some(Event::ContentsRead { chat: None, ids: x.messages.clone() }),
        e::Update::ChannelReadMessagesContents(x) => Some(Event::ContentsRead { chat: Some(id(PeerId::channel_unchecked(x.channel_id))), ids: x.messages.clone() }),
        e::Update::UserTyping(x) => Some(Event::Typing { chat: id(PeerId::user_unchecked(x.user_id)), on: typing(&x.action) }),
        e::Update::ChatUserTyping(x) => Some(Event::Typing { chat: id(PeerId::chat_unchecked(x.chat_id)), on: typing(&x.action) }),
        e::Update::ChannelUserTyping(x) => Some(Event::Typing { chat: id(PeerId::channel_unchecked(x.channel_id)), on: typing(&x.action) }),
        e::Update::ReadHistoryInbox(x) => Some(Event::ReadInbox { chat: peer(&x.peer), unread: x.still_unread_count, max: x.max_id }),
        e::Update::ReadChannelInbox(x) => Some(Event::ReadInbox { chat: id(PeerId::channel_unchecked(x.channel_id)), unread: x.still_unread_count, max: x.max_id }),
        e::Update::DialogUnreadMark(x) => match &x.peer {
            e::DialogPeer::Peer(p) => Some(Event::ChatFlags { chat: peer(&p.peer), muted: None, archived: None, unread_mark: Some(x.unread) }),
            _ => None,
        },
        e::Update::FolderPeers(x) => Some(Event::Archived(x.folder_peers.iter().map(|f| {
            let e::FolderPeer::Peer(f) = f;
            (peer(&f.peer), f.folder_id == 1)
        }).collect())),
        e::Update::ReadHistoryOutbox(x) => Some(Event::ReadOutbox { chat: peer(&x.peer), max_id: x.max_id }),
        e::Update::ReadChannelOutbox(x) => Some(Event::ReadOutbox { chat: id(PeerId::channel_unchecked(x.channel_id)), max_id: x.max_id }),
        _ => None,
    }
}

fn peer_chat(p: &grammers_client::tl::enums::Peer) -> i64 {
    use grammers_client::tl::enums::Peer as P;
    use grammers_session::types::PeerId;
    match p {
        P::User(x) => PeerId::user_unchecked(x.user_id),
        P::Chat(x) => PeerId::chat_unchecked(x.chat_id),
        P::Channel(x) => PeerId::channel_unchecked(x.channel_id),
    }
    .bot_api_dialog_id_unchecked()
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect()
}

async fn load_folders(client: &Client) -> anyhow::Result<Vec<Folder>> {
    use grammers_client::tl;
    use grammers_session::types::PeerId;
    let tl::enums::messages::DialogFilters::Filters(list) =
        client.invoke(&tl::functions::messages::GetDialogFilters {}).await?;
    let ids = |peers: &[tl::enums::InputPeer]| -> Vec<i64> {
        peers
            .iter()
            .filter_map(|p| match p {
                tl::enums::InputPeer::User(u) => Some(PeerId::user_unchecked(u.user_id)),
                tl::enums::InputPeer::Chat(c) => Some(PeerId::chat_unchecked(c.chat_id)),
                tl::enums::InputPeer::Channel(c) => Some(PeerId::channel_unchecked(c.channel_id)),
                _ => None,
            })
            .map(|p| p.bot_api_dialog_id_unchecked())
            .collect()
    };
    let mut out = Vec::new();
    for f in list.filters {
        match f {
            tl::enums::DialogFilter::Filter(x) => out.push(Folder {
                id: x.id,
                title: match &x.title { tl::enums::TextWithEntities::Entities(t) => t.text.clone() },
                include: ids(&x.include_peers).into_iter().chain(ids(&x.pinned_peers)).collect(),
                pinned: ids(&x.pinned_peers),
                exclude: ids(&x.exclude_peers),
                contacts: x.contacts,
                non_contacts: x.non_contacts,
                groups: x.groups,
                broadcasts: x.broadcasts,
                bots: x.bots,
                exclude_read: x.exclude_read,
                exclude_muted: x.exclude_muted,
                exclude_archived: x.exclude_archived,
            }),
            tl::enums::DialogFilter::Chatlist(x) => out.push(Folder {
                id: x.id,
                title: match &x.title { tl::enums::TextWithEntities::Entities(t) => t.text.clone() },
                include: ids(&x.include_peers).into_iter().chain(ids(&x.pinned_peers)).collect(),
                pinned: ids(&x.pinned_peers),
                ..Default::default()
            }),
            _ => {}
        }
    }
    Ok(out)
}

async fn handle_cmd(
    client: &Client,
    tx: &Tx,
    refs: &mut HashMap<i64, PeerRef>,
    cmd: Cmd,
) -> anyhow::Result<()> {
    use grammers_client::tl;
    // Ответу некуда записать, из какого чата сообщение: лучше отказ, чем ответ на чужое с тем же номером.
    if let Cmd::Send { reply_to, .. } | Cmd::SendFiles { reply_to, .. } | Cmd::SendVoice { reply_to, .. } | Cmd::SendSticker { reply_to, .. } = &cmd {
        anyhow::ensure!(
            !reply_to.is_some_and(crate::migrated::is_old),
            tr("на сообщения из старой группы ответить пока нельзя", "replying to messages of the old group is not possible yet")
        );
    }
    match cmd {
        Cmd::OpenChat(id) => history(client, tx, refs, id, 0, false).await?,
        Cmd::Replied { chat, ids } => {
            let Some(peer) = refs.get(&chat).copied() else { return Ok(()) };
            let (client, tx) = (client.clone(), tx.clone());
            // Отдельной задачей и без сообщения об ошибке: лента уже показана и без этого.
            tokio::spawn(async move {
                for some in ids.chunks(100) {
                    let Ok(found) = client.get_messages_by_id(peer, some).await else { return };
                    let msgs = found
                        .into_iter()
                        .flatten()
                        .map(|m| {
                            if let Some(p) = previews() {
                                p.want(&client, &tx, chat, &m);
                            }
                            to_msg(&m)
                        })
                        .collect();
                    let _ = tx.send(Event::Replied { chat, msgs }).await;
                }
            });
        }
        Cmd::LoadOlder { chat, before_id } => history(client, tx, refs, chat, before_id, true).await?,
        Cmd::Send { chat, text, reply_to, quote } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            send_text(client, tx, peer, chat, &text, reply_to, quote).await?;
        }
        Cmd::SendVoice { chat, voice, reply_to } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let file = upload_path(client, &voice.path).await?;
            let info = grammers_client::media::Attribute::Voice {
                duration: std::time::Duration::from_secs(voice.seconds.into()),
                waveform: Some(voice.waveform),
            };
            let msg = grammers_client::message::InputMessage::new().document(file).mime_type("audio/ogg").attribute(info).reply_to(reply_to);
            let m = client.send_message(peer, msg).await?;
            let _ = std::fs::remove_file(&voice.path);
            if let Some(p) = previews() {
                p.want(client, tx, chat, &m);
            }
            let _ = tx.send(Event::New(to_msg(&m))).await;
        }
        Cmd::Edit { chat, id, text } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let (peer, id) = migrated::route(client, chat, peer, id).await?;
            client.edit_message(peer, id, text_message(&text)).await?;
            if let Some(m) = client.get_messages_by_id(peer, &[id]).await?.into_iter().flatten().next() {
                let _ = tx.send(Event::Edited(to_msg(&m))).await;
                if text.contains('.') && link_preview(&m).is_none() {
                    late_preview(client, tx, peer, chat, id);
                }
            }
        }
        Cmd::ReactionsFor { chat } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let offer = reactions::offer(client, chat, peer).await;
            if let Some(p) = previews() {
                emoji::want_ids(p, client, tx, offer.all.iter().filter_map(|r| crate::reactions::custom_id(r)).collect());
            }
            let _ = tx.send(Event::ReactionsFor { chat, offer }).await;
        }
        Cmd::React { chat, id, emoji, remove, recent } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let (peer, id) = migrated::route(client, chat, peer, id).await?;
            reactions::send(client, peer, id, emoji, remove, recent).await.map_err(|e| {
                if e.to_string().contains("REACTION_INVALID") {
                    anyhow::anyhow!(tr("Такая реакция в этом чате выключена", "This reaction is turned off in this chat"))
                } else {
                    e
                }
            })?;
            if let Some(m) = client.get_messages_by_id(peer, &[id]).await?.into_iter().flatten().next() {
                if let Some(p) = previews() {
                    emoji::want(p, client, tx, &m);
                }
                let _ = tx.send(Event::Reacted(to_msg(&m))).await;
            }
        }
        Cmd::Scheduled(request) => schedule::run(client, tx, refs, request).await,
        cmd @ (Cmd::ForwardMany { .. } | Cmd::DeleteMany { .. } | Cmd::ClearHistory { .. } | Cmd::DeleteChat { .. }) => {
            cleanup::run(client, tx, refs, cmd).await?
        }
        Cmd::Mentions { chat } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            // Участников могут не показывать: тогда просто без подсказок.
            let _ = groups::mentions(client, tx, chat, peer).await;
        }
        Cmd::CancelDownload { chat, id } => download::cancel((chat, id)),
        Cmd::Export(request) => export::run(client, tx, refs, request).await,
        Cmd::Shared(request) => shared::run(client, tx, refs, request).await,
        cmd @ (Cmd::Download { chat, id } | Cmd::Stream { chat, id }) => {
            let streaming = matches!(cmd, Cmd::Stream { .. });
            let ticket = download::Ticket::new((chat, id));
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let (peer, real) = migrated::route(client, chat, peer, id).await?;
            let m = client
                .get_messages_by_id(peer, &[real])
                .await?
                .into_iter()
                .flatten()
                .next()
                .ok_or_else(|| anyhow::anyhow!(tr("сообщение не найдено", "message not found")))?;
            let media = m.media().ok_or_else(|| anyhow::anyhow!(tr("во вложении нечего скачивать", "the attachment has nothing to download")))?;
            let info = media_info(&m);
            let dir = std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("Downloads"))
                .unwrap_or_else(|| PathBuf::from("."));
            let _ = std::fs::create_dir_all(&dir);
            let mime = match &media {
                grammers_client::media::Media::Document(d) => d.mime_type().unwrap_or("").to_string(),
                _ => String::new(),
            };
            let ext = match mime.as_str() {
                "audio/ogg" => "ogg",
                "audio/mpeg" => "mp3",
                "video/mp4" => "mp4",
                "image/jpeg" => "jpg",
                _ => "bin",
            };
            let name = match info.as_ref().map(|i| (i.kind, i.label.clone())) {
                Some((_, l)) if l.contains('.') => safe_name(&l),
                Some((MediaKind::Voice, _)) => format!("voice_{id}.{ext}"),
                Some((MediaKind::Video, _)) => format!("video_{id}.{ext}"),
                Some((_, l)) if !l.is_empty() => format!("{}.{ext}", safe_name(&l)),
                _ => format!("file_{id}.{ext}"),
            };
            // Размер для процентов знаем только у файлов; у фото он приблизительный.
            let size = match &media {
                grammers_client::media::Media::Document(d) => d.size().unwrap_or(0) as u64,
                _ => 0,
            };
            // Фото и картинки-файлы открываются из кэша: в папки пользователя их кладёт только «Сохранить».
            let picture = if info.as_ref().is_some_and(|i| i.kind == MediaKind::Photo) && mime.is_empty() {
                Some("jpg")
            } else {
                image_ext(&mime)
            };
            if let (Some(ext), Some(cache)) = (picture, previews()) {
                let path = cache.dir.join(format!("{chat}_{id}.{ext}"));
                if !path.exists() && !download::fetch(client, tx, &media, size, &ticket, &path).await? {
                    return Ok(());
                }
                if is_inline(ext) {
                    let _ = tx.send(Event::MediaReady { chat, id, path: path.clone() }).await;
                }
                let _ = tx.send(Event::Downloaded { chat, id, path }).await;
                return Ok(());
            }
            // Видео тоже играет в окне. Качаем отдельной задачей: большой файл не должен задерживать остальное.
            if let (Some(MediaKind::Video), Some(cache)) = (info.as_ref().map(|i| i.kind), previews()) {
                let label = info.as_ref().map(|i| i.label.as_str()).unwrap_or("");
                let path = cache.dir.join(format!("{chat}_{id}.{}", crate::video::cache_ext(label, &mime)));
                let (client, tx) = (client.clone(), tx.clone());
                // Смотреть можно сразу: размер известен, куски берутся в нужном порядке.
                if streaming && size > 0 && !path.exists() {
                    let stream = crate::stream::Stream::new(path, size, crate::stream::CHUNK)?;
                    let _ = tx.send(Event::Streaming { chat, id, stream: stream.clone() }).await;
                    tokio::spawn(async move { download::stream(&client, &tx, &media, stream, (chat, id)).await });
                    return Ok(());
                }
                tokio::spawn(async move {
                    if !path.exists() {
                        match download::fetch(&client, &tx, &media, size, &ticket, &path).await {
                            Ok(true) => {}
                            Ok(false) => return,
                            Err(e) => {
                                let _ = tx.send(Event::DownloadFailed { chat, id, error: format!("{e}") }).await;
                                return;
                            }
                        }
                    }
                    let _ = tx.send(Event::Downloaded { chat, id, path }).await;
                });
                return Ok(());
            }
            // Голосовые играют в окне и в «Загрузках» не нужны: кладём во временный кэш превью.
            if let (Some(MediaKind::Voice), Some(cache)) = (info.as_ref().map(|i| i.kind), previews()) {
                let path = cache.dir.join(format!("{chat}_{id}.{ext}"));
                if !path.exists() && !download::fetch(client, tx, &media, size, &ticket, &path).await? {
                    return Ok(());
                }
                let _ = tx.send(Event::Downloaded { chat, id, path }).await;
                return Ok(());
            }
            let mut path = dir.join(&name);
            let mut n = 1;
            while path.exists() {
                let stem = std::path::Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or("file").to_string();
                let ext = std::path::Path::new(&name).extension().and_then(|s| s.to_str()).unwrap_or("bin").to_string();
                path = dir.join(format!("{stem} ({n}).{ext}"));
                n += 1;
            }
            if !download::fetch(client, tx, &media, size, &ticket, &path).await? {
                return Ok(());
            }
            let _ = tx.send(Event::Downloaded { chat, id, path }).await;
        }
        Cmd::SendFiles { chat, paths, caption, reply_to, root } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let sent = paths.clone();
            let files = paths
                .into_iter()
                .map(|p| {
                    let size = std::fs::metadata(&p).map_or(0, |m| m.len());
                    let kind = outgoing::kind_of(&p, size);
                    (p, kind)
                })
                .collect();
            let mut topic = root;
            let total = sent.iter().map(|p| std::fs::metadata(p).map_or(0, |m| m.len())).sum();
            let mut meter = uploading::Meter::new(tx, chat, total);
            for (n, album) in outgoing::albums(files).into_iter().enumerate() {
                // Без ответа на начало темы следующие части ушли бы в общую тему форума.
                let (caption, reply_to) = if n == 0 { (caption.as_str(), reply_to) } else { ("", topic) };
                match send_album(client, tx, chat, peer, album, caption, reply_to, &mut meter).await {
                    Ok(sent) => topic = topic.or(sent),
                    // Первый не ушёл: вернём подпись в поле. Дальше подпись уже у получателя.
                    Err(e) if n == 0 => {
                        outgoing::forget_pasted(sent);
                        return Err(e);
                    }
                    Err(e) => {
                        let _ = tx.send(Event::Error(tf!("Отправилось не всё: {e}", "Not everything was sent: {e}"))).await;
                        break;
                    }
                }
            }
            outgoing::forget_pasted(sent);
        }
        Cmd::Search { chat, query } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let mut it = client.search_messages(peer).query(&query);
            let mut msgs = Vec::new();
            while let Some(m) = it.next().await? {
                msgs.push(to_msg(&m));
                if msgs.len() >= 50 {
                    break;
                }
            }
            // Затем то же в старой группе: всё найденное там старше.
            if let Some(old) = migrated::old(client, chat, peer).await.ok().flatten().filter(|_| msgs.len() < 50) {
                let mut it = client.search_messages(migrated::peer_of(old)?).query(&query);
                while let Some(m) = it.next().await? {
                    msgs.push(to_msg(&m));
                    if msgs.len() >= 50 {
                        break;
                    }
                }
            }
            let _ = tx.send(Event::SearchResults { chat, query, msgs }).await;
        }
        Cmd::Jump { chat, id } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let (peer, real) = migrated::route(client, chat, peer, id).await?;
            let mut it = client.iter_messages(peer).offset_id(real.saturating_add(21)).limit(41);
            let mut msgs = Vec::new();
            while let Some(m) = it.next().await? {
                if let Some(p) = previews() {
                    p.want(client, tx, chat, &m);
                }
                msgs.push(to_msg(&m));
            }
            msgs.reverse();
            let _ = tx.send(Event::Around { chat, msgs, target: id }).await;
        }
        Cmd::Preview { chat } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let last = client.iter_messages(peer).limit(1).next().await?.map(|m| to_msg(&m));
            let (top, date) = last.as_ref().map_or((0, 0), |m| (m.id, m.date));
            let text = last.map(|m| preview_text(&m)).unwrap_or_default();
            let _ = tx.send(Event::Preview { chat, top, text, date }).await;
        }
        Cmd::Info { chat } => {
            use grammers_client::tl;
            use grammers_session::types::PeerKind;
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let mut info = ChatInfo::default();
            match peer.id.kind() {
                PeerKind::User => {
                    let tl::enums::users::UserFull::Full(f) =
                        client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }).await?;
                    let tl::enums::UserFull::Full(u) = f.full_user;
                    info.about = u.about.unwrap_or_default();
                    for us in f.users {
                        if let tl::enums::User::User(x) = us {
                            if x.id == u.id {
                                info.username = x.username.unwrap_or_default();
                                info.phone = x.phone.unwrap_or_default();
                            }
                        }
                    }
                }
                PeerKind::Channel => {
                    let tl::enums::messages::ChatFull::Full(f) = client
                        .invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() })
                        .await?;
                    if let tl::enums::ChatFull::ChannelFull(c) = f.full_chat {
                        info.about = c.about;
                        info.members = c.participants_count.unwrap_or(0);
                    }
                    for ch in f.chats {
                        if let tl::enums::Chat::Channel(x) = ch {
                            if let Some(u) = x.username {
                                info.username = u;
                            }
                        }
                    }
                }
                _ => {
                    if let Some(bare) = peer.id.bare_id() {
                        let tl::enums::messages::ChatFull::Full(f) =
                            client.invoke(&tl::functions::messages::GetFullChat { chat_id: bare }).await?;
                        if let tl::enums::ChatFull::Full(c) = f.full_chat {
                            info.about = c.about;
                        }
                        for ch in f.chats {
                            if let tl::enums::Chat::Chat(x) = ch {
                                info.members = x.participants_count;
                            }
                        }
                    }
                }
            }
            if !matches!(peer.id.kind(), PeerKind::User) {
                let mut it = client.iter_participants(peer);
                while let Ok(Some(p)) = it.next().await {
                    info.list.push(p.user.full_name());
                    if info.list.len() >= 30 {
                        break;
                    }
                }
            }
            let _ = tx.send(Event::Info { chat, info }).await;
        }
        Cmd::Forward { from, to, id } => {
            let source = *refs.get(&from).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let target = *refs.get(&to).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let (source, id) = migrated::route(client, from, source, id).await?;
            for m in client.forward_messages(target, &[id], source).await?.into_iter().flatten() {
                if let Some(p) = previews() {
                    p.want(client, tx, to, &m);
                }
                let mut msg = to_msg(&m);
                msg.chat_id = to;
                let _ = tx.send(Event::New(msg)).await;
            }
        }
        Cmd::PinChat { chat, on } => live::pin_chat(client, tx, refs, chat, on).await?,
        Cmd::ReadMentions { chat } => {
            if crate::settings::ghost() {
                return Ok(());
            }
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            client.invoke(&tl::functions::messages::ReadMentions { peer: peer.into(), top_msg_id: None }).await?;
        }
        Cmd::SaveDraft { chat, text } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            client
                .invoke(&tl::functions::messages::SaveDraft {
                    no_webpage: false,
                    invert_media: false,
                    reply_to: None,
                    peer: peer.into(),
                    message: text,
                    entities: None,
                    media: None,
                    effect: None,
                    suggested_post: None,
                    rich_message: None,
                })
                .await?;
        }
        Cmd::MuteFor { chat, seconds } => live::mute_for(client, tx, refs, chat, seconds).await?,
        Cmd::Mute { chat, on } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            client
                .invoke(&tl::functions::account::UpdateNotifySettings {
                    peer: tl::enums::InputNotifyPeer::Peer(tl::types::InputNotifyPeer { peer: peer.into() }),
                    settings: tl::enums::InputPeerNotifySettings::Settings(tl::types::InputPeerNotifySettings {
                        show_previews: None,
                        silent: None,
                        mute_until: Some(if on { i32::MAX } else { 0 }),
                        sound: None,
                        stories_muted: None,
                        stories_hide_sender: None,
                        stories_sound: None,
                    }),
                })
                .await?;
            live::set_mute(chat, if on { i32::MAX } else { 0 });
            let _ = tx.send(Event::ChatFlags { chat, muted: Some(on), archived: None, unread_mark: None }).await;
        }
        Cmd::Archive { chat, on } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            client
                .invoke(&tl::functions::folders::EditPeerFolders {
                    folder_peers: vec![tl::enums::InputFolderPeer::Peer(tl::types::InputFolderPeer {
                        peer: peer.into(),
                        folder_id: i32::from(on),
                    })],
                })
                .await?;
            let _ = tx.send(Event::ChatFlags { chat, muted: None, archived: Some(on), unread_mark: None }).await;
        }
        Cmd::MarkUnread { chat, on } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            client
                .invoke(&tl::functions::messages::MarkDialogUnread {
                    unread: on,
                    parent_peer: None,
                    peer: tl::enums::InputDialogPeer::Peer(tl::types::InputDialogPeer { peer: peer.into() }),
                })
                .await?;
            // «Прочитанным» значит и сбросить счётчик непрочитанных, а не только точку.
            if !on && !crate::settings::ghost() {
                client.mark_as_read(peer).await?;
                let _ = tx.send(Event::ReadInbox { chat, unread: 0, max: 0 }).await;
            }
            let _ = tx.send(Event::ChatFlags { chat, muted: None, archived: None, unread_mark: Some(on) }).await;
        }
        Cmd::ReadUpTo { chat, max_id } => unread::read_up_to(client, refs, chat, max_id).await?,
        Cmd::MarkRead { chat } => {
            if let Some(peer) = refs.get(&chat).filter(|_| !crate::settings::ghost()) {
                client.mark_as_read(*peer).await?;
            }
        }
        Cmd::ReadContents { chat, id } => {
            if let Some(peer) = refs.get(&chat).copied().filter(|_| !crate::settings::ghost()) {
                let (target, real) = migrated::route(client, chat, peer, id).await?;
                if target.id.kind() == grammers_session::types::PeerKind::Channel {
                    client.invoke(&grammers_client::tl::functions::channels::ReadMessageContents { channel: target.into(), id: vec![real] }).await?;
                } else {
                    client.invoke(&grammers_client::tl::functions::messages::ReadMessageContents { id: vec![real] }).await?;
                }
            }
        }
        Cmd::Pin { chat, id, pin } => {
            let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
            let (target, real) = migrated::route(client, chat, peer, id).await?;
            if pin { client.pin_message(target, real).await?; } else { client.unpin_message(target, real).await?; }
            let msg = latest_pinned(client, tx, chat, peer).await;
            let _ = tx.send(Event::Pinned { chat, msg }).await;
        }
        cmd @ (Cmd::Stickers | Cmd::StickerSet { .. } | Cmd::StickerThumbs { .. } | Cmd::SendSticker { .. }) => {
            stickers::run(client, tx, refs, cmd).await?
        }
        cmd @ (Cmd::Topics { .. } | Cmd::OpenTopic { .. } | Cmd::TopicOlder { .. } | Cmd::ReadTopic { .. }) => {
            forum::run(client, tx, refs, cmd).await?
        }
        Cmd::TranslateText { ticket, text, lang } => {
            let result = translate::text(client, text, lang.into()).await;
            let _ = tx.send(Event::TextTranslated { ticket, result }).await;
        }
        Cmd::Seen { chat } => {
            use grammers_client::tl;
            let Some(peer) = refs.get(&chat).copied() else { return Ok(()) };
            // Не вышло — подписи просто нет, об этом не стоит сообщать ошибкой.
            let request = tl::functions::users::GetUsers { id: vec![peer.into()] };
            if let Ok(users) = client.invoke(&request).await {
                if let Some(seen) = users.into_iter().find_map(|u| match u {
                    tl::enums::User::User(x) if !x.bot && !x.is_self => x.status.as_ref().map(seen_of),
                    _ => None,
                }) {
                    let _ = tx.send(Event::Seen { chat, seen }).await;
                }
            }
        }
        Cmd::Translate { chat, id, lang } => {
            let result = translate::run(client, refs, chat, id, lang.into()).await;
            let _ = tx.send(Event::Translated { chat, id, result }).await;
        }
        _ => {}
    }
    Ok(())
}

/// Добирает сообщения от новых к старым.
async fn fill(client: &Client, tx: &Tx, chat: i64, peer: PeerRef, offset: i32, limit: usize, msgs: &mut Vec<Msg>) -> anyhow::Result<()> {
    let mut it = client.iter_messages(peer).offset_id(offset).limit(limit);
    while let Some(m) = it.next().await? {
        if let Some(p) = previews() {
            p.want(client, tx, chat, &m);
        }
        msgs.push(to_msg(&m));
    }
    Ok(())
}

/// Сообщения старой группы перед `before_id`, от новых к старым. У остальных чатов пусто.
async fn older_part(client: &Client, tx: &Tx, chat: i64, peer: PeerRef, before_id: i32, limit: usize, msgs: &mut Vec<Msg>) -> anyhow::Result<()> {
    let Some(old) = migrated::old(client, chat, peer).await? else { return Ok(()) };
    let offset = if crate::migrated::is_old(before_id) { crate::migrated::real(before_id) } else { old.max_id.saturating_add(1) };
    fill(client, tx, chat, migrated::peer_of(old)?, offset, limit, msgs).await
}

/// Сколько сообщений приходит за один раз.
pub const PAGE: usize = 40;

/// Демо с длинной перепиской и непрочитанным (CIEL_DEMO_UNREAD=число).
pub fn demo_unread() -> bool {
    DEMO.load(std::sync::atomic::Ordering::Relaxed) && unread::demo::count().is_some()
}

static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

async fn history(
    client: &Client,
    tx: &Tx,
    refs: &HashMap<i64, PeerRef>,
    chat: i64,
    before_id: i32,
    older: bool,
) -> anyhow::Result<()> {
    let peer = *refs.get(&chat).ok_or_else(|| anyhow::anyhow!(tr("чат не найден", "chat not found")))?;
    let mut msgs = Vec::new();
    let in_old = crate::migrated::is_old(before_id);
    if !in_old {
        fill(client, tx, chat, peer, before_id, PAGE, &mut msgs).await?;
    }
    // Кончилась переписка супергруппы — дальше идёт та, из которой она получилась.
    if msgs.len() < PAGE {
        // Если показать уже нечего, отказ надо видеть: пустой ответ значил бы «это всё».
        if let Err(e) = older_part(client, tx, chat, peer, before_id, PAGE - msgs.len(), &mut msgs).await {
            if older && msgs.is_empty() {
                return Err(e);
            }
        }
    }
    msgs.reverse();
    let _ = tx.send(Event::History { chat, msgs, older }).await;
    if !older {
        let msg = latest_pinned(client, tx, chat, peer).await;
        let _ = tx.send(Event::Pinned { chat, msg }).await;
    }
    Ok(())
}

fn demo_media(i: i32) -> Option<MediaInfo> {
    let mk = |kind, label: &str, size, w, h, duration, animated| {
        Some(MediaInfo { kind, label: label.into(), size, w, h, duration, animated, poll: None, waveform: Vec::new(), round: false, unplayed: false })
    };
    match i {
        9 => mk(MediaKind::File, "отчёт-за-квартал.pdf", 1_300_000, 0, 0, 0, false),
        10 => mk(MediaKind::Voice, "", 48_000, 0, 0, 12, false).map(|i| MediaInfo { waveform: demo_wave(10), round: false, unplayed: true, ..i }),
        11 => mk(MediaKind::Photo, "", 240_000, 1280, 960, 0, false),
        27 => mk(MediaKind::Sticker, "🔵", 0, 0, 0, 0, false),
        28 => mk(MediaKind::Sticker, "🙂", 0, 0, 0, 0, true),
        29 => mk(MediaKind::Sticker, "🌀", 0, 0, 0, 0, true),
        15 => mk(MediaKind::Voice, "", 16_000, 0, 0, 4, false).map(|i| MediaInfo { waveform: demo_wave(15), ..i }),
        14 => mk(MediaKind::Video, "", 48_000, 320, 240, 4, std::env::var_os("CIEL_DEMO_AUTOGIF").is_some()),
        16 => mk(MediaKind::Audio, "Демо — тон 440 Гц", 96_000, 0, 0, 8, false),
        _ => None,
    }
}

/// Придуманная волна голосового: 100 значений по 5 бит, как присылает Telegram.
fn demo_wave(seed: u32) -> Vec<u8> {
    let mut out = vec![0u8; 63];
    for i in 0..100u32 {
        let value = (((i * 7 + seed) % 23) * (1 + (i / 9 + seed) % 3) % 32) as u16;
        let (byte, shift) = (i as usize * 5 / 8, i * 5 % 8);
        let bits = value << shift;
        out[byte] |= bits as u8;
        if let Some(next) = out.get_mut(byte + 1) {
            *next |= (bits >> 8) as u8;
        }
    }
    out
}

fn demo_photo_size(n: i32) -> (i32, i32) {
    match n {
        27 => (720, 1280),
        30 => (1280, 720),
        _ => (1280, 960),
    }
}

/// Крупный снимок с тонкими кольцами и штрихами: на них сразу видно, чётко ли уменьшена картинка.
fn demo_photo(n: i32) -> Option<PathBuf> {
    let (w, h) = demo_photo_size(n);
    let path = std::env::temp_dir().join(format!("cielgram-rs-demo-photo-{n}.png"));
    let pic = image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
        let sky = [40 + (n as u32 * 53 % 120) as u8, 70 + (y * 120 / h as u32) as u8, 150];
        let (dx, dy) = (i64::from(x) - i64::from(w) / 2, i64::from(y) - i64::from(h) / 3);
        let ring = (((dx * dx + dy * dy) as f64).sqrt() as u32) % 14 < 3 && dx * dx + dy * dy < 60_000;
        // Ряды коротких штрихов, похожие на строки текста.
        let line = y > h as u32 * 2 / 3 && y % 34 < 14 && x % 90 < 64 && x % 9 < 3 && x > 80 && x < w as u32 - 80;
        image::Rgb(if ring || line { [240, 240, 240] } else { sky })
    });
    pic.save(&path).ok()?;
    Some(path)
}

/// Демо: видео «качается» мелкими кусками с задержкой (`CIEL_DEMO_STREAM` — миллисекунд на кусок).
async fn demo_stream(tx: &Tx, chat: i64, id: i32) {
    let Some(video) = demo_video() else { return };
    let Ok(data) = crate::vault::read(&video) else { return };
    let dir = crate::outgoing::temp_media();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("demo-stream-{chat}_{id}.mp4"));
    let _ = std::fs::remove_file(&path);
    let Ok(stream) = crate::stream::Stream::new(path, data.len() as u64, 4096) else { return };
    let delay = std::env::var("CIEL_DEMO_STREAM").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    let _ = tx.send(Event::Streaming { chat, id, stream: stream.clone() }).await;
    let tx = tx.clone();
    tokio::spawn(async move {
        while !stream.done() && !stream.closed() {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            let Some(i) = stream.take_next() else { break };
            let from = i * stream.chunk();
            if let Err(e) = stream.store(i, &data[from..(from + stream.chunk()).min(data.len())]) {
                stream.fail(e.to_string());
            }
        }
        if stream.done() {
            let _ = tx.send(Event::StreamDone { chat, id, stream }).await;
        }
    });
}

/// Маленький ролик для демо-режима, вшитый в программу.
fn demo_video() -> Option<PathBuf> {
    let path = std::env::temp_dir().join("ciel-demo-video.mp4");
    std::fs::write(&path, include_bytes!("../../assets/demo.mp4")).ok()?;
    Some(path)
}

fn demo_message_reactions(id: i32) -> Vec<Reaction> {
    if id % 4 != 0 {
        return Vec::new();
    }
    vec![Reaction { emoji: "👍".into(), count: 2, mine: true }, Reaction { emoji: "🔥".into(), count: 1, mine: false }]
}

/// Демо без Premium: своя реакция одна.
fn demo_react(list: &mut Vec<Reaction>, emoji: &str, remove: bool) {
    for r in list.iter_mut().filter(|r| r.mine) {
        r.mine = false;
        r.count -= 1;
    }
    list.retain(|r| r.count > 0);
    if remove {
        return;
    }
    match list.iter_mut().find(|r| r.emoji == emoji) {
        Some(r) => (r.count, r.mine) = (r.count + 1, true),
        None => list.push(Reaction { emoji: emoji.to_string(), count: 1, mine: true }),
    }
}

/// «Мама» (чат 3) разрешает только часть, остальные чаты — всё.
fn demo_offer(chat: i64) -> crate::reactions::Offer {
    use crate::reactions::{Allowed, custom};
    let standard: Vec<String> = "👍 👎 ❤ 🔥 🥰 👏 😁 🤔 🤯 😱 🤬 😢 🎉 🤩 🤮 💩 🙏 👌 🕊 🤡 🥱 🥴 😍 🐳 🌚 🌭 💯 🤣 ⚡ 🍌 🏆 💔 🤨 😐 🍓 🍾 💋 😈 😴 😭 🤓 👻 👀 🎃 🙈 😇 😨 🤝 ✍ 🤗 🫡 🎅 🎄 ☃ 💅 🤪 🗿 🆒 💘 🙉 🦄 😘 💊 🙊 😎 👾 🤷 😡"
        .split_whitespace()
        .map(String::from)
        .collect();
    let allowed = match chat {
        3 => Allowed::Some(vec!["👍".into(), "❤".into(), custom(1), custom(2), custom(3)]),
        _ => Allowed::All { custom: false },
    };
    crate::reactions::offer(&allowed, &standard, &[], false, false, crate::reactions::UNIQUE)
}

/// Где стоят кружки при CIEL_DEMO_CIRCLES=файл.mp4: входящие и свои.
const DEMO_CIRCLES: [i32; 4] = [23, 24, 25, 30];

/// Квадратный ролик из переменной среды как кружок: сам файл и первый кадр для миниатюры.
fn demo_circle() -> Option<(PathBuf, PathBuf)> {
    let path = PathBuf::from(std::env::var_os("CIEL_DEMO_CIRCLES")?);
    let cover = std::env::temp_dir().join("cielgram-rs-demo-circle.png");
    crate::video::poster(&path, &cover).ok()?;
    Some((path, cover))
}

/// Демо без аккаунта: фальшивые чаты, чтобы проверить окно (CIEL_DEMO=1).
pub fn demo() -> Handle {
    DEMO.store(true, std::sync::atomic::Ordering::Relaxed);
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Cmd>();
    let (ev_tx, ev_rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            // CIEL_DEMO_QR=1: экран входа по QR-коду.
            if std::env::var_os("CIEL_DEMO_QR").is_some() {
                qr::demo(&mut cmd_rx, &ev_tx).await;
            }
            let circle = demo_circle();
            let now = 1_790_000_000;
            let names = ["Анна", "Рабочий чат", "Мама", "ciel dev", "Саша"];
            let chats: Vec<Chat> = names
                .iter()
                .enumerate()
                .map(|(i, n)| Chat {
                    id: i as i64 + 1,
                    name: n.to_string(),
                    last_text: format!("Последнее сообщение от {n}"),
                    last_date: now - 600 * i as i64,
                    unread: if i == 1 { 3 } else { 0 },
                    kind: if i % 2 == 0 { ChatKind::Contact } else { ChatKind::Group },
                    read_outbox: 20,
                    pinned: i == 0,
                    muted: i == 2,
                    archived: i == 4,
                    unread_mark: i == 3,
                    top: 0,
                    forum: i == 1 && std::env::var_os("CIEL_DEMO_FORUM").is_some(),
                    username: if i == 1 { "boris".into() } else { String::new() },
                })
                .collect();
            if std::env::var_os("CIEL_DEMO_KEYS").is_some() {
                let _ = ev_tx.send(Event::Phase(Phase::NeedKeys)).await;
                std::future::pending::<()>().await;
            }
            let mut chats = chats;
            // CIEL_DEMO_BOTS=1: два демо-бота, с историей и новый.
            let with_bots = std::env::var_os("CIEL_DEMO_BOTS").is_some();
            if with_bots {
                chats.splice(1..1, bots::demo_chats());
            }
            let mut bot_sent = 0;
            // CIEL_DEMO_STORIES=1: придуманные истории и список подлиннее.
            let with_stories = std::env::var_os("CIEL_DEMO_STORIES").is_some() || heavy::on();
            if with_stories {
                chats.extend(stories_demo::chats());
            }
            // CIEL_DEMO_CHANNEL=1: канал, в котором я владелец (чат номер 90).
            if std::env::var_os("CIEL_DEMO_CHANNEL").is_some() {
                let news = Chat { id: 90, name: "Новости ciel".into(), last_text: "Вышла новая версия".into(), last_date: now - 60, unread: 0, kind: ChatKind::Channel, read_outbox: 20, pinned: false, muted: false, archived: false, unread_mark: false, top: 0, forum: false, username: String::new() };
                chats.insert(1, news);
            }
            if comments::demo::on() {
                chats.insert(0, comments::demo::chat());
            }
            if replies::demo::on() {
                chats.insert(0, replies::demo::chat());
            }
            if heavy::on() {
                heavy::add_chats(&mut chats);
            }
            let _ = ev_tx.send(Event::Phase(Phase::Ready { me: "demo".into() })).await;
            let mut demo_groups = groups::Demo::new(&chats);
            let mut demo_manage = manage::Demo::new(&chats);
            let mut demo_polls = polls::Demo::default();
            let mut demo_account = account::Demo::default();
            let mut demo_me = me::Demo::default();
            let mut demo_scheduled = schedule::Demo::default();
            if let Some(n) = unread::demo::count() {
                chats[0].unread = n;
                let _ = ev_tx.send(Event::ReadMarks(vec![(1, unread::demo::LAST - n)])).await;
            }
            let _ = ev_tx.send(Event::Chats(chats)).await;
            if replies::demo::on() {
                let _ = ev_tx.send(Event::ReadOnly(vec![crate::replies::CHAT])).await;
            }
            let folders = vec![
                Folder { id: 1, title: "Личные".into(), contacts: true, pinned: vec![3], ..Default::default() },
                Folder { id: 2, title: "Группы".into(), groups: true, ..Default::default() },
            ];
            let _ = ev_tx.send(Event::Folders(folders)).await;
            // Во второй демо-переписке меня упомянули.
            let _ = ev_tx.send(Event::Mentioned(vec![2])).await;
            if heavy::on() {
                heavy::avatars(&ev_tx).await;
            }
            // Сколько стикеров отправлено в демо: для номеров сообщений.
            let mut sent = 0;
            let mut forum_sent = 0;
            let mut comments_sent = 0;
            let mut demo_calls = calls::Demo::default();
            // CIEL_DEMO_CALL=in: при запуске звонит первый чат.
            if std::env::var("CIEL_DEMO_CALL").as_deref() == Ok("in") {
                demo_calls.incoming(&ev_tx, 1).await;
            }
            let mut demo_hits = 0usize;
            let mut demo_reactions = std::collections::HashMap::<(i64, i32), Vec<Reaction>>::new();
            let mut demo_upload: Option<(tokio::task::JoinHandle<()>, i64, String)> = None;
            // CIEL_DEMO_OFFLINE=n: первые n секунд сети нет, потом она возвращается.
            let back_at = std::env::var("CIEL_DEMO_OFFLINE").ok().and_then(|v| v.parse::<u64>().ok()).map(|n| tokio::time::Instant::now() + std::time::Duration::from_secs(n));
            if let Some(at) = back_at {
                let tx = ev_tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(Event::Net(Link::Waiting)).await;
                    tokio::time::sleep_until(at).await;
                    let _ = tx.send(Event::Net(Link::Updating)).await;
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    let _ = tx.send(Event::Net(Link::Online)).await;
                });
            }
            while let Some(cmd) = cmd_rx.recv().await {
                let _sent = unsent::Guard::of(&cmd);
                // Отправка файлов понарошку: полоска с процентами и отмена, в сеть ничего не идёт.
                match &cmd {
                    Cmd::SendFiles { chat, caption, .. } => {
                        let (tx, chat) = (ev_tx.clone(), *chat);
                        let task = tokio::spawn(async move {
                            for percent in (0..100).step_by(4) {
                                let _ = tx.send(Event::Uploading { chat, percent: Some(percent) }).await;
                                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            }
                            let _ = tx.send(Event::Uploading { chat, percent: None }).await;
                        });
                        demo_upload = Some((task, chat, caption.clone()));
                        continue;
                    }
                    Cmd::CancelUpload => {
                        if let Some((task, chat, text)) = demo_upload.take().filter(|u| !u.0.is_finished()) {
                            task.abort();
                            let _ = ev_tx.send(Event::Uploading { chat, percent: None }).await;
                            let error = tr("отправка отменена", "the upload was cancelled").to_string();
                            let _ = ev_tx.send(Event::SendFailed { chat, text, reply_to: None, edit: None, error }).await;
                        }
                        continue;
                    }
                    Cmd::Send { chat, .. } if back_at.is_some_and(|at| tokio::time::Instant::now() < at) => {
                        // Очередь ждёт связи, а за ней и следующие команды.
                        let chat = *chat;
                        let _ = ev_tx.send(Event::Waiting { chat, on: true }).await;
                        tokio::time::sleep_until(back_at.unwrap_or_else(tokio::time::Instant::now)).await;
                        let _ = ev_tx.send(Event::Waiting { chat, on: false }).await;
                    }
                    _ => {}
                }
                if comments::demo::on() && comments::demo::handle(&cmd, &ev_tx, &mut comments_sent).await {
                    continue;
                }
                if replies::demo::on() && replies::demo::handle(&cmd, &ev_tx).await {
                    continue;
                }
                if with_bots && bots::demo(&cmd, &ev_tx, &mut bot_sent).await {
                    continue;
                }
                if std::env::var_os("CIEL_DEMO_FORUM").is_some() && forum::demo(&cmd, &ev_tx, &mut forum_sent).await {
                    continue;
                }
                match cmd {
                    Cmd::Call(request) => demo_calls.run(&ev_tx, request).await,
                    Cmd::Info { chat } => {
                        // Как у Telegram: участники есть только у групп (в демо это чётные номера).
                        let group = chat % 2 == 0;
                        let info = ChatInfo {
                            username: "anna_demo".into(),
                            phone: "+7 900 000-00-00".into(),
                            about: "Это демо-профиль: описание «о себе» из Telegram.".into(),
                            members: if group { 3 } else { 0 },
                            list: if group { vec!["Анна".into(), "Вы".into(), "Борис".into()] } else { Vec::new() },
                        };
                        let _ = ev_tx.send(Event::Info { chat, info }).await;
                    }
                    Cmd::TranslateText { ticket, text, lang } => {
                        let result = if lang == "de" {
                            Err(crate::translate::explain("PREMIUM_ACCOUNT_REQUIRED"))
                        } else {
                            Ok(format!("[{lang}] demo: {text}"))
                        };
                        let _ = ev_tx.send(Event::TextTranslated { ticket, result }).await;
                    }
                    Cmd::Seen { chat } => {
                        let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                        let seen = if chat == 1 { crate::seen::Seen::At(real - 300) } else { crate::seen::Seen::Recently };
                        let _ = ev_tx.send(Event::Seen { chat, seen }).await;
                    }
                    Cmd::Translate { chat, id, lang } => {
                        // Немецкий в демо изображает отказ.
                        let result = if lang == "de" {
                            Err(crate::translate::explain("PREMIUM_ACCOUNT_REQUIRED"))
                        } else {
                            Ok(format!("[{lang}] Демо-перевод сообщения {id}: так он выглядит под оригиналом."))
                        };
                        let _ = ev_tx.send(Event::Translated { chat, id, result }).await;
                    }
                    Cmd::ReactionsFor { chat } => {
                        let offer = demo_offer(chat);
                        for (n, (_, path)) in (1..).zip(crate::sticker::demo()) {
                            let _ = ev_tx.send(Event::EmojiReady { id: n, path }).await;
                        }
                        let _ = ev_tx.send(Event::ReactionsFor { chat, offer }).await;
                    }
                    Cmd::React { chat, id, emoji, remove, .. } => {
                        // Как в самих сообщениях демо: у каждого четвёртого уже есть реакции.
                        let list = demo_reactions.entry((chat, id)).or_insert_with(|| demo_message_reactions(id));
                        demo_react(list, &emoji, remove);
                        let _ = ev_tx.send(Event::Reactions { chat, id, list: list.clone(), min: false }).await;
                    }
                    Cmd::Me(request) => {
                        for reply in demo_me.handle(request) {
                            let _ = ev_tx.send(Event::Me(reply)).await;
                        }
                    }
                    Cmd::DeleteMany { chat, ids, .. } => {
                        let _ = ev_tx.send(Event::Deleted { chat: Some(chat), ids }).await;
                    }
                    Cmd::ForwardMany { to, ids, .. } => {
                        for id in ids {
                            sent += 1;
                            let msg = Msg { chat_id: to, outgoing: true, text: format!("Пересланное сообщение {id}"), date: now, forwarded: Some("Анна".into()), ..Msg::blank(2000 + sent) };
                            let _ = ev_tx.send(Event::New(msg)).await;
                        }
                    }
                    Cmd::Forward { to, id, .. } => {
                        sent += 1;
                        let msg = Msg { chat_id: to, outgoing: true, text: format!("Пересланное сообщение {id}"), date: now, forwarded: Some("Анна".into()), ..Msg::blank(2000 + sent) };
                        let _ = ev_tx.send(Event::New(msg)).await;
                    }
                    Cmd::ClearHistory { chat, .. } => {
                        let _ = ev_tx.send(Event::Cleared { chat }).await;
                    }
                    Cmd::DeleteChat { chat, .. } => {
                        let _ = ev_tx.send(Event::ChatGone { chat }).await;
                    }
                    Cmd::Account(request) => {
                        for reply in demo_account.handle(request) {
                            let _ = ev_tx.send(Event::Account(reply)).await;
                        }
                    }
                    Cmd::Group(request) => {
                        let _ = ev_tx.send(Event::Group(demo_groups.handle(request))).await;
                    }
                    Cmd::Mentions { chat } => {
                        let list = [("Анна Петрова", "anya"), ("Борис", "boris"), ("Вера Кузнецова", ""), ("Глеб", "")]
                            .into_iter()
                            .zip(100..)
                            .map(|((name, username), id)| crate::model::Mention { id, name: name.into(), username: username.into() })
                            .collect();
                        let _ = ev_tx.send(Event::Mentions { chat, list }).await;
                    }
                    Cmd::Manage { chat, request } => {
                        for reply in demo_manage.handle(chat, request) {
                            let _ = ev_tx.send(Event::Manage { chat, reply }).await;
                        }
                    }
                    Cmd::Shared(request) => shared_demo::run(&ev_tx, request).await,
                    Cmd::Stories(request) if with_stories => stories_demo::run(&ev_tx, request).await,
                    Cmd::Jump { chat, id } => {
                        shared_demo::around(&ev_tx, chat, id).await;
                    }
                    // Отдельной задачей: выгрузка долгая, а отмена должна проходить.
                    Cmd::Export(request) => {
                        tokio::spawn(export::demo(ev_tx.clone(), request));
                    }
                    Cmd::Poll(request) => {
                        for event in demo_polls.handle(request) {
                            let _ = ev_tx.send(event).await;
                        }
                    }
                    Cmd::Scheduled(request) => {
                        // CIEL_DEMO_SELF=1: первый чат изображает «Избранное».
                        let own = if std::env::var_os("CIEL_DEMO_SELF").is_some() { 1 } else { 0 };
                        for event in demo_scheduled.handle(request, own) {
                            let _ = ev_tx.send(event).await;
                        }
                    }
                    Cmd::Search { chat, query } => {
                        let q = query.to_lowercase();
                        let msgs: Vec<Msg> = (1..=30)
                            .filter(|i| format!("привет сообщение {i}").contains(&q))
                            .take(8)
                            .map(|i| Msg { id: i, chat_id: chat, outgoing: false, sender: "Анна".into(), text: format!("Привет! Сообщение {i}"), date: now - 60 * (31 - i as i64), reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None })
                            .collect();
                        let _ = ev_tx.send(Event::SearchResults { chat, query, msgs }).await;
                    }
                    // CIEL_DEMO_MIGRATED=1: выше начала переписки идёт старая группа с отрицательными номерами.
                    Cmd::LoadOlder { chat, before_id } if std::env::var_os("CIEL_DEMO_MIGRATED").is_some() => {
                        let end = if crate::migrated::is_old(before_id) { crate::migrated::real(before_id) } else { 41 };
                        let msgs: Vec<Msg> = ((end - 20).max(1)..end)
                            .map(|i| {
                                let id = crate::migrated::old_id(i);
                                let reply_to = (i == 39).then(|| crate::migrated::old_id(35));
                                Msg { id, reply_to, sender: "Анна".into(), text: format!("Из старой группы, сообщение {i}"), date: now - 86_400 - 60 * (50 - i64::from(i)), ..demo_msg(chat, id) }
                            })
                            .collect();
                        let _ = ev_tx.send(Event::History { chat, msgs, older: true }).await;
                    }
                    Cmd::LoadOlder { chat, before_id } => {
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                        let msgs: Vec<Msg> = (before_id - 20..before_id)
                            .filter(|i| *i > -60)
                            .map(|i| Msg { id: i, chat_id: chat, outgoing: false, sender: "Анна".into(), text: format!("Старое сообщение {i}"), date: now - 60 * (31 - i as i64), reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None })
                            .collect();
                        let _ = ev_tx.send(Event::History { chat, msgs, older: true }).await;
                    }
                    Cmd::Unread { chat, mark } => unread::demo::around(&ev_tx, chat, mark).await,
                    Cmd::Newer { chat, after } => unread::demo::newer(&ev_tx, chat, after).await,
                    Cmd::OpenChat(1) if unread::demo::count().is_some() => {
                        let last = unread::demo::LAST;
                        let _ = ev_tx.send(Event::History { chat: 1, msgs: unread::demo::msgs(last - 39, last), older: false }).await;
                    }
                    Cmd::OpenChat(heavy::BIG) if heavy::on() => heavy::open(&ev_tx, &mut demo_polls).await,
                    Cmd::OpenChat(id) => {
                        // CIEL_DEMO_DELAY=мс: история приходит с задержкой, как по медленной сети.
                        if let Some(ms) = std::env::var("CIEL_DEMO_DELAY").ok().and_then(|v| v.parse().ok()) {
                            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                        }
                        let mut msgs: Vec<Msg> = (1..=30)
                            .map(|i| Msg {
                                id: i,
                                chat_id: id,
                                outgoing: i % 3 == 0,
                                // Вторая демо-переписка — группа: у чужих сообщений есть авторы.
                                sender_id: if i % 3 == 0 || id != 2 { 0 } else { 301 + i64::from((i / 4) % 3) },
                                sender: if i % 3 == 0 || id != 2 { String::new() } else { ["Анна", "Саша", "Борис"][(i / 4) as usize % 3].into() },
                                text: if i % 3 == 0 {
                                    format!("Ответ номер {i}")
                                } else {
                                    format!("Привет! Сообщение {i}: проверяем перенос длинной строки на русском языке в пузыре.")
                                },
                                // Начало переписки — позавчерашнее: видно разделитель дней.
                                date: now - 60 * (31 - i as i64) - if i <= 8 { 2 * 86_400 } else { 0 },
                                reply_to: if i % 5 == 0 { Some(i - 2) } else { None },
                                edited: i % 7 == 0,
                                read: i % 2 == 0,
                                media: demo_media(i),
                                forwarded: (i == 29).then(|| "Саша".to_string()),
                                deleted: false,
                                history: Vec::new(), history_at: Vec::new(),
                                link: (i == 29).then(|| LinkPreview {
                                    url: "https://example.com/news".into(),
                                    site: "Example".into(),
                                    title: "Заголовок страницы, на которую ведёт ссылка".into(),
                                    description: "Короткое описание сайта: о чём страница и зачем её открывать. Длинный текст обрезается.".into(),
                                    photo: true,
                                }),
                                group: None,
                                topic: 0,
                                views: 0, signature: String::new(), markup: None,
                                thread: 0,
                                replies: None, quote: None,
                                service: if i == 12 { Some("Анна закрепила сообщение".to_string()) } else { None },
                                reactions: demo_message_reactions(i),
                                spans: if i % 3 != 0 { vec![Span { range: 0..13, kind: SpanKind::Bold }, Span { range: 14..28, kind: SpanKind::Italic }, Span { range: 24..32, kind: SpanKind::Link("https://example.com".into()) }] } else { Vec::new() },
                            })
                            .collect();
                        if let Some(last) = msgs.last_mut() {
                            last.text = "Спроси у @boris про #релиз".into();
                            let at = |w: &str| last.text.find(w).map(|a| a..a + w.len()).unwrap_or(0..0);
                            last.spans = vec![
                                Span { range: at("@boris"), kind: SpanKind::Mention("boris".into()) },
                                Span { range: at("#релиз"), kind: SpanKind::Hashtag },
                            ];
                            last.reply_to = Some(5);
                        }
                        // CIEL_DEMO_CALLS=1: в конце переписки два звонка (исходящий и пропущенный) и два голосовых.
                        if std::env::var_os("CIEL_DEMO_CALLS").is_some() {
                            for m in msgs.iter_mut().filter(|m| matches!(m.id, 27 | 28)) {
                                let out = m.id == 27;
                                (m.outgoing, m.reply_to, m.forwarded, m.link, m.edited) = (out, None, None, None, false);
                                m.text.clear();
                                m.spans.clear();
                                m.reactions.clear();
                                m.service = Some(tr("Звонок", "Call").into());
                                let label = if out { "" } else { "missed" };
                                m.media = Some(MediaInfo { kind: MediaKind::Call, label: label.into(), size: 0, w: 0, h: 0, duration: if out { 3 } else { 0 }, animated: false, poll: None, waveform: Vec::new(), round: false, unplayed: false });
                            }
                            for m in msgs.iter_mut().filter(|m| matches!(m.id, 29 | 30)) {
                                let out = m.id == 30;
                                (m.outgoing, m.reply_to, m.forwarded, m.link, m.edited, m.read) = (out, None, None, None, false, true);
                                m.text.clear();
                                m.spans.clear();
                                m.reactions.clear();
                                m.media = demo_media(if out { 15 } else { 10 });
                            }
                        }
                        // CIEL_DEMO_EMOJI=1: в последнем сообщении — кастомные эмодзи всех трёх видов и один недоступный.
                        let custom = std::env::var_os("CIEL_DEMO_EMOJI").is_some();
                        if let Some(last) = msgs.last_mut().filter(|_| custom) {
                            last.text = "Эмодзи: 🔵 webp, 🙂 tgs, 🌀 webm, ⭐ нет файла, снова 🙂 в длинной строке, которая переносится".into();
                            let found = |w: &str| last.text.match_indices(w).map(|(a, _)| a..a + w.len()).collect::<Vec<_>>();
                            last.spans = ["🔵", "🙂", "🌀", "⭐"]
                                .into_iter()
                                .zip(1..)
                                .flat_map(|(w, n)| found(w).into_iter().map(move |range| Span { range, kind: SpanKind::CustomEmoji(n) }))
                                .collect();
                        }
                        // CIEL_DEMO_POLLS=1: в конце переписки опросы: обычный, открытый с выбором нескольких, викторина, завершённый.
                        if std::env::var_os("CIEL_DEMO_POLLS").is_some() {
                            for m in msgs.iter_mut().filter(|m| polls::DEMO_IDS.contains(&m.id)) {
                                (m.outgoing, m.reply_to, m.forwarded, m.link, m.service, m.edited) = (m.id == 30, None, None, None, None, false);
                                m.text.clear();
                                m.spans.clear();
                                m.reactions.clear();
                                m.media = Some(poll_media(demo_polls.poll(id, m.id)));
                            }
                        }
                        // CIEL_DEMO_CIRCLES: кружки в конце переписки и голосовое между ними.
                        if circle.is_some() {
                            for m in msgs.iter_mut().filter(|m| DEMO_CIRCLES.contains(&m.id) || m.id == 26) {
                                (m.reply_to, m.forwarded, m.link, m.service, m.edited) = (None, None, None, None, false);
                                m.text.clear();
                                m.spans.clear();
                                m.reactions.clear();
                                m.media = demo_media(if m.id == 26 { 10 } else { 14 });
                                if let Some(mi) = m.media.as_mut().filter(|_| m.id != 26) {
                                    (mi.w, mi.h, mi.duration, mi.round, mi.unplayed) = (384, 384, 4, true, m.id != 24);
                                }
                            }
                        }
                        // Живые стикеры рядом мешали бы смотреть на нагрузку от самих кружков.
                        for m in msgs.iter_mut().filter(|m| circle.is_some() && (27..=29).contains(&m.id)) {
                            (m.media, m.link, m.forwarded) = (None, None, None);
                        }
                        // CIEL_DEMO_ALBUM=1: сообщения 24–27 становятся альбомом из трёх фото и видео.
                        let album = std::env::var_os("CIEL_DEMO_ALBUM").is_some();
                        if album {
                            for m in msgs.iter_mut().filter(|m| (24..=27).contains(&m.id)) {
                                m.group = Some(1);
                                m.outgoing = false;
                                m.reply_to = None;
                                m.spans.clear();
                                m.text = if m.id == 24 { "Подпись к альбому".into() } else { String::new() };
                                m.media = demo_media(if m.id == 26 { 14 } else { 11 });
                            }
                        }
                        // CIEL_DEMO_PHOTO=1: в конце переписки фото во всех видах: без подписи, с подписью, пересланное, ответ.
                        let photos = std::env::var_os("CIEL_DEMO_PHOTO").is_some();
                        if photos {
                            for m in msgs.iter_mut().filter(|m| (26..=30).contains(&m.id)) {
                                m.outgoing = matches!(m.id, 27 | 30);
                                m.reply_to = (m.id == 30).then_some(28);
                                m.forwarded = (m.id == 29).then(|| "Саша".to_string());
                                m.text = match m.id {
                                    28 => "Фото с подписью: строка переносится по ширине снимка, время стоит в конце подписи.".into(),
                                    30 => "Ответ картинкой".into(),
                                    _ => String::new(),
                                };
                                (m.spans, m.reactions, m.link, m.service, m.edited) = (Vec::new(), Vec::new(), None, None, false);
                                m.media = demo_media(11).map(|mut i| {
                                    (i.w, i.h) = demo_photo_size(m.id);
                                    i
                                });
                            }
                        }
                        // CIEL_DEMO_MANY=1: вся переписка из анимированных стикеров, у каждого свой файл.
                        let many = std::env::var_os("CIEL_DEMO_MANY").is_some();
                        let mut copies = Vec::new();
                        if many {
                            let files = crate::sticker::demo();
                            for m in &mut msgs {
                                let which = if m.id % 2 == 0 { 2 } else { 1 };
                                let (sticker, file) = &files[which];
                                m.media = demo_media(*sticker);
                                m.text.clear();
                                m.spans.clear();
                                m.reactions.clear();
                                (m.link, m.forwarded, m.reply_to, m.service) = (None, None, None, None);
                                let copy = file.with_file_name(format!("ciel-demo-many-{}-{}.{}", id, m.id, file.extension().unwrap_or_default().to_string_lossy()));
                                // Историю могут запросить дважды: файл, который уже разбирают, не переписываем.
                                if copy.exists() || std::fs::copy(file, &copy).is_ok() {
                                    copies.push((m.id, copy));
                                }
                            }
                        }
                        let _ = ev_tx.send(Event::History { chat: id, msgs, older: false }).await;
                        for (message, path) in copies {
                            let _ = ev_tx.send(Event::MediaReady { chat: id, id: message, path }).await;
                        }
                        for n in (26..=30).filter(|_| photos) {
                            if let Some(path) = demo_photo(n) {
                                let _ = ev_tx.send(Event::MediaReady { chat: id, id: n, path }).await;
                            }
                        }
                        for n in (24..=27).filter(|_| album) {
                            let pic = std::env::temp_dir().join(format!("cielgram-rs-demo-{n}.png"));
                            if image::RgbImage::from_fn(200, 150, |x, y| image::Rgb([(n * 40) as u8, x as u8, y as u8])).save(&pic).is_ok() {
                                let _ = ev_tx.send(Event::MediaReady { chat: id, id: n, path: pic }).await;
                            }
                        }
                        let pic = std::env::temp_dir().join("cielgram-rs-demo-link.png");
                        if image::RgbImage::from_fn(128, 128, |x, y| image::Rgb([90, x as u8, (y * 2) as u8])).save(&pic).is_ok() && !photos && !many {
                            let _ = ev_tx.send(Event::MediaReady { chat: id, id: 29, path: pic }).await;
                        }
                        if let Some((_, cover)) = &circle {
                            for n in DEMO_CIRCLES {
                                let _ = ev_tx.send(Event::MediaReady { chat: id, id: n, path: cover.clone() }).await;
                            }
                        }
                        if let Some(video) = demo_video() {
                            let path = video.with_extension("png");
                            if crate::video::poster(&video, &path).is_ok() {
                                let _ = ev_tx.send(Event::MediaReady { chat: id, id: 14, path }).await;
                            }
                        }
                        // CIEL_DEMO_AUTOGIF=1: сообщение 14 становится GIF, который играет в ленте сам.
                        if let Some(path) = demo_video().filter(|_| std::env::var_os("CIEL_DEMO_AUTOGIF").is_some()) {
                            let _ = ev_tx.send(Event::GifReady { chat: id, id: 14, path }).await;
                        }
                        for (n, (_, path)) in (1..).zip(crate::sticker::demo()).filter(|_| custom) {
                            let _ = ev_tx.send(Event::EmojiReady { id: n, path }).await;
                        }
                        // Неподвижная картинка анимированных: у демо это статичный стикер.
                        if let Some((_, path)) = crate::sticker::demo().into_iter().next() {
                            for sticker in [28, 29] {
                                let _ = ev_tx.send(Event::StillReady { chat: id, id: sticker, path: path.clone() }).await;
                            }
                        }
                        for (sticker, path) in crate::sticker::demo().into_iter().filter(|_| !photos && !many) {
                            let _ = ev_tx.send(Event::MediaReady { chat: id, id: sticker, path }).await;
                        }
                        let pinned = Msg { id: 5, chat_id: id, outgoing: false, sender: String::new(), text: "Закреплённое сообщение: правила чата".into(), date: now, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None };
                        let _ = ev_tx.send(Event::Pinned { chat: id, msg: Some(pinned) }).await;
                        if std::env::var_os("CIEL_DEMO_MENU").is_none() {
                            let _ = ev_tx.send(Event::Typing { chat: id, on: true }).await;
                        }
                    }
                    Cmd::Stream { chat, id } if demo_media(id).is_some_and(|m| m.kind == MediaKind::Video) => {
                        demo_stream(&ev_tx, chat, id).await;
                    }
                    Cmd::Download { chat, id } | Cmd::Stream { chat, id } => {
                        if shared_demo::download(&ev_tx, chat, id).await {
                            continue;
                        }
                        if id == 9 {
                            let _ = ev_tx.send(Event::Progress { chat, id, percent: 37 }).await;
                        }
                        if let Some((path, _)) = circle.as_ref().filter(|_| DEMO_CIRCLES.contains(&id)) {
                            let _ = ev_tx.send(Event::Downloaded { chat, id, path: path.clone() }).await;
                        }
                        if demo_media(id).is_some_and(|m| m.kind == MediaKind::Video) {
                            if let Some(path) = demo_video() {
                                let _ = ev_tx.send(Event::Downloaded { chat, id, path }).await;
                            }
                        }
                        // Голосовое и аудио в демо — настоящий Ogg/Opus, чтобы проверить плеер.
                        // Голосовые из CIEL_DEMO_CALLS стоят под номерами 29 и 30.
                        let like = match id {
                            29 if std::env::var_os("CIEL_DEMO_CALLS").is_some() => 10,
                            30 if std::env::var_os("CIEL_DEMO_CALLS").is_some() => 15,
                            // Между кружками стоит голосовое.
                            26 if circle.is_some() => 10,
                            _ => id,
                        };
                        if let Some(mi) = demo_media(like).filter(|m| matches!(m.kind, MediaKind::Voice | MediaKind::Audio)) {
                            let path = std::env::temp_dir().join(format!("ciel-demo-{id}.ogg"));
                            if std::fs::write(&path, crate::audio::demo_tone(mi.duration as u32)).is_ok() {
                                let _ = ev_tx.send(Event::Downloaded { chat, id, path }).await;
                            }
                        }
                    }
                    Cmd::OpenSaved => {
                        let found = crate::find::Found { chat: live::saved_chat(100), outside: false, readonly: false };
                        let _ = ev_tx.send(Event::Open { found: Box::new(found), msg: None }).await;
                    }
                    Cmd::SearchAll { query, more } => {
                        demo_hits = if more { demo_hits } else { 0 };
                        let (hits, end) = search_all::demo(&query, demo_hits);
                        demo_hits += hits.len();
                        let _ = ev_tx.send(Event::SearchedAll { query, result: Ok((hits, end)) }).await;
                    }
                    Cmd::Find { query } => {
                        let list = find::demo(&query);
                        let _ = ev_tx.send(Event::Found { query, list }).await;
                    }
                    Cmd::OpenLink { username, msg } => {
                        if let Some(found) = find::demo(&username.to_lowercase()).into_iter().next() {
                            let _ = ev_tx.send(Event::Open { found: Box::new(found), msg }).await;
                        }
                    }
                    Cmd::CheckInvite(link) => {
                        let channel = false;
                        let title = match &link { crate::find::Invite::Chat(_) => "Клуб любителей ciel", crate::find::Invite::Stickers(_) => "Коты" };
                        let _ = ev_tx.send(Event::Invite(Box::new(crate::find::Preview { link, title: title.into(), count: 24, channel }))).await;
                    }
                    Cmd::AcceptInvite(crate::find::Invite::Stickers(name)) => {
                        let _ = ev_tx.send(Event::StickersAdded(name)).await;
                    }
                    Cmd::Join { chat } => {
                        let _ = ev_tx.send(Event::Joined { chat }).await;
                    }
                    Cmd::PinChat { chat, on } => {
                        let _ = ev_tx.send(Event::PinnedChat { chat, on }).await;
                    }
                    Cmd::MuteFor { chat, seconds } => {
                        let _ = ev_tx.send(Event::ChatFlags { chat, muted: Some(true), archived: None, unread_mark: None }).await;
                        let later = ev_tx.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(seconds.max(0) as u64)).await;
                            let _ = later.send(Event::Muted(vec![(chat, false)])).await;
                        });
                    }
                    Cmd::Mute { chat, on } => {
                        let _ = ev_tx.send(Event::ChatFlags { chat, muted: Some(on), archived: None, unread_mark: None }).await;
                    }
                    Cmd::Archive { chat, on } => {
                        let _ = ev_tx.send(Event::ChatFlags { chat, muted: None, archived: Some(on), unread_mark: None }).await;
                    }
                    Cmd::MarkUnread { chat, on } => {
                        let _ = ev_tx.send(Event::ChatFlags { chat, muted: None, archived: None, unread_mark: Some(on) }).await;
                    }
                    Cmd::Stickers => {
                        let stickers = |from: i64, n: i64| (from..from + n).map(|id| Sticker { id, emoji: ["🔵", "🙂", "🌀"][(id % 3) as usize].into() }).collect::<Vec<_>>();
                        let sets = vec![(1, "Круги".to_string()), (2, "Набор с длинным названием".to_string())];
                        let _ = ev_tx.send(Event::StickerLists { recent: stickers(0, 5), sets }).await;
                    }
                    Cmd::StickerSet { set } => {
                        let stickers = (set * 100..set * 100 + 60).map(|id| Sticker { id, emoji: "🙂".into() }).collect();
                        let _ = ev_tx.send(Event::StickerSet { set, stickers }).await;
                    }
                    Cmd::StickerThumbs { ids } => {
                        for id in ids {
                            let path = std::env::temp_dir().join(format!("cielgram-rs-demo-thumb-{}.png", id % 7));
                            let k = (id % 7) as u8 * 36;
                            let pic = image::RgbaImage::from_fn(96, 96, |x, y| {
                                let inside = (x as i32 - 48).pow(2) + (y as i32 - 48).pow(2) < 46 * 46;
                                image::Rgba([k, 255 - k, 180, if inside { 255 } else { 0 }])
                            });
                            if pic.save(&path).is_ok() {
                                let _ = ev_tx.send(Event::StickerThumb { id, path }).await;
                            }
                        }
                    }
                    Cmd::SendSticker { chat, id, reply_to } => {
                        // Отправленным становится один из трёх вшитых стикеров: по остатку от номера.
                        let n = (id % 3) as usize;
                        let Some((from, path)) = crate::sticker::demo().into_iter().nth(n) else { continue };
                        let msg = Msg { id: 1001 + sent, chat_id: chat, outgoing: true, sender: String::new(), text: String::new(), date: now, reply_to, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: demo_media(from), forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None };
                        sent += 1;
                        let ready = Event::MediaReady { chat, id: msg.id, path };
                        let _ = ev_tx.send(Event::New(msg)).await;
                        let _ = ev_tx.send(ready).await;
                    }
                    Cmd::SendVoice { chat, voice, reply_to } => {
                        let media = demo_media(10).map(|mut m| {
                            m.duration = voice.seconds as i32;
                            m
                        });
                        let msg = Msg { id: 1001 + sent, chat_id: chat, outgoing: true, sender: String::new(), text: String::new(), date: now, reply_to, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None };
                        sent += 1;
                        let ready = Event::MediaReady { chat, id: msg.id, path: voice.path };
                        let _ = ev_tx.send(Event::New(msg)).await;
                        let _ = ev_tx.send(ready).await;
                    }
                    Cmd::Send { chat, text, reply_to, quote } => {
                        let (text, spans) = crate::markup::parse(&text);
                        sent += 1;
                        let _ = ev_tx
                            .send(Event::New(Msg { id: 2000 + sent, chat_id: chat, outgoing: true, sender: String::new(), text, date: now, reply_to, edited: false, spans, reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: quote.map(|q| q.text) }))
                            .await;
                    }
                    Cmd::Edit { chat, id, text } => {
                        let (text, spans) = crate::markup::parse(&text);
                        let msg = Msg { chat_id: chat, outgoing: true, text, spans, date: now, edited: true, ..Msg::blank(id) };
                        let _ = ev_tx.send(Event::Edited(msg)).await;
                    }
                    _ => {}
                }
            }
        });
    });
    Handle { cmds: cmd_tx, events: ev_rx, cached: Vec::new() }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn the_last_list_is_ready_before_telegram_answers() {
        let dir = std::env::temp_dir().join(format!("ciel-cache-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("avatars")).unwrap();
        let chat = Chat { id: 5, name: "Анна".into(), last_text: String::new(), last_date: 1, unread: 0, kind: ChatKind::Contact, read_outbox: 0, username: String::new(), pinned: false, muted: false, archived: false, unread_mark: false, forum: false, top: 0 };
        save_json(&dir.join("chats.json"), &vec![chat]);
        save_json(&dir.join("folders.json"), &vec![Folder { id: 2, title: "Личные".into(), ..Default::default() }]);
        std::fs::write(dir.join("avatars/5.jpg"), b"x").unwrap();
        // Без файла входа впереди экран входа.
        assert!(cached_events(&dir).is_empty());
        std::fs::write(dir.join("cielgram.session"), b"x").unwrap();
        let events = cached_events(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(&events[..], [Event::Phase(Phase::Ready { .. }), Event::Avatar { chat: 5, .. }, Event::Chats(c), Event::Folders(f)] if c.len() == 1 && f.len() == 1));
    }
}

#[cfg(test)]
mod dialog_tests {
    use super::{DIALOG_PAGE, next_page};

    #[test]
    fn full_slice_asks_for_more() {
        assert_eq!(next_page(DIALOG_PAGE, true, &[(1, 10, 100), (2, 7, 90)]), Some((2, 7, 90)));
        // Неполная страница, весь список разом или не от чего отсчитывать — конец.
        assert_eq!(next_page(DIALOG_PAGE - 1, true, &[(1, 10, 100)]), None);
        assert_eq!(next_page(DIALOG_PAGE, false, &[(1, 10, 100)]), None);
        assert_eq!(next_page(DIALOG_PAGE, true, &[]), None);
    }

    #[test]
    fn paging_walks_a_large_account_once() {
        // Придуманный архив: 1234 чата, чем дальше, тем старее; сервер отдаёт по странице после указанного.
        let all: Vec<(i64, i32, i32)> = (1..=1234).map(|i| (i64::from(i), i, 100_000 - i)).collect();
        let (mut seen, mut from, mut requests) = (Vec::new(), 0, 0);
        loop {
            let page: Vec<_> = all.iter().skip(from).take(DIALOG_PAGE).copied().collect();
            requests += 1;
            seen.extend(page.iter().map(|d| d.0));
            let Some((last, ..)) = next_page(page.len(), true, &page) else { break };
            from = last as usize;
        }
        assert_eq!(requests, 13);
        assert!(seen.iter().copied().eq(1..=1234));
    }
}

#[cfg(test)]
mod archive_tests {
    use super::*;

    #[test]
    fn pins_follow_the_server_order() {
        let chat = |id, date| Chat { last_date: date, ..live::saved_chat(id) };
        // Сервер прислал общий список по времени и без пометок о закреплении.
        let mut chats = vec![chat(1, 90), chat(2, 80), chat(3, 70)];
        apply_pins(&mut chats, vec![chat(4, 10)], &[3, 4], false);
        assert_eq!(chats.iter().map(|c| (c.id, c.pinned)).collect::<Vec<_>>(), [(3, true), (4, true), (1, false), (2, false)]);
    }

    #[test]
    fn archive_keeps_server_order_after_main_list() {
        let chat = |id, archived| Chat { archived, ..live::saved_chat(id) };
        // Архивные чаты приходят и в общем списке, вперемешку с обычными.
        let mut chats = vec![chat(1, false), chat(2, true), chat(3, false), chat(4, true)];
        merge_archive(&mut chats, vec![chat(5, true)], &[(4, true), (5, false), (2, false)]);
        assert_eq!(chats.iter().map(|c| c.id).collect::<Vec<_>>(), [1, 3, 4, 5, 2]);
        assert!(chats[2].pinned && !chats[3].pinned);
    }
}

#[cfg(test)]
mod round_tests {
    use grammers_client::tl::{enums::DocumentAttribute as A, types};

    use super::{MediaKind, attributes};

    fn video(round_message: bool) -> A {
        A::Video(types::DocumentAttributeVideo { round_message, supports_streaming: true, nosound: false, duration: 6.0, w: 384, h: 384, preload_prefix_size: None, video_start_ts: None, video_codec: None })
    }

    fn sound() -> A {
        A::Audio(types::DocumentAttributeAudio { voice: false, duration: 6, title: None, performer: None, waveform: None })
    }

    #[test]
    fn a_video_message_stays_one_next_to_a_sound_attribute() {
        for list in [vec![video(true), sound()], vec![sound(), video(true)]] {
            let found = attributes(&list, false);
            assert!(found.round && found.kind == MediaKind::Video);
        }
        // Пометка только на самом вложении.
        let found = attributes(&[video(false), sound()], true);
        assert!(found.round && found.kind == MediaKind::Video && found.w == 384);
    }

    #[test]
    fn ordinary_files_are_not_video_messages() {
        let found = attributes(&[video(false)], false);
        assert!(!found.round && found.kind == MediaKind::Video);
        assert!(attributes(&[sound()], false).kind == MediaKind::Audio);
    }
}
