//! Экспорт чата: чтение истории из Telegram и демо-источник.

use std::{
    collections::HashMap,
    io::Write as _,
    path::Path,
    sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

use grammers_client::{Client, InvocationError, client::MessageIter, media::Media, tl};
use grammers_session::types::{PeerKind, PeerRef};

use super::{Tx, image_ext, migrated, to_msg};
use crate::{
    export::{Options, Reply, Request, Skip, run::{self, Halt, Item, Job, Outcome, Source, Stop, index}},
    lang::tr,
    migrated::Old,
    model::{Event, MediaInfo, MediaKind, Msg, fmt_date_with, local_offset_secs},
};

/// Сообщений за один запрос; между запросами пауза, чтобы не злить Telegram.
const PAGE: usize = 99;
const CHUNK: i32 = 512 * 1024;

/// Одна выгрузка за раз.
static ACTIVE: LazyLock<Mutex<Option<Stop>>> = LazyLock::new(Default::default);

fn claim() -> Option<Stop> {
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    if active.is_some() {
        return None;
    }
    let stop: Stop = Arc::new(AtomicBool::new(false));
    *active = Some(stop.clone());
    Some(stop)
}

/// Смена аккаунта: выгрузку прежнего останавливаем и освобождаем место новой.
/// Сама она остаётся незаконченной и продолжается из своего аккаунта.
pub(super) fn reset() {
    cancel();
    release();
}

pub(super) fn running() -> bool {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

fn release() {
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn cancel() {
    if let Some(stop) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        stop.store(true, Ordering::Relaxed);
    }
}

fn send(tx: &Tx, reply: Reply) {
    let _ = tx.try_send(Event::Export(reply));
}

fn failed(tx: &Tx, chat: i64, error: impl Into<String>) {
    send(tx, Reply::Failed { chat, error: error.into() });
}

fn today() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    fmt_date_with(now, local_offset_secs())
}

fn job_for(tx: &Tx, chat: i64, request: Request) -> Option<Job> {
    match request {
        Request::Start(options) => match Job::create(options, &today()) {
            Ok(job) => Some(job),
            Err(e) => {
                failed(tx, chat, tf!("Не получилось создать папку: {e}", "Could not create the folder: {e}"));
                None
            }
        },
        _ => {
            let job = index::get(chat).and_then(|d| Job::open(&d));
            if job.is_none() {
                failed(tx, chat, tr("Незаконченная выгрузка не найдена", "The unfinished export was not found"));
            }
            job
        }
    }
}

async fn drive<S: Source>(src: &mut S, job: Job, stop: &Stop, tx: &Tx) {
    let (chat, dir) = (job.chat(), job.dir.clone());
    index::set(chat, Some(dir));
    let tx = tx.clone();
    match run::run(src, job, stop, &mut |r| send(&tx, r)).await {
        Outcome::Unfinished => {}
        Outcome::Done | Outcome::Refused => index::set(chat, None),
    }
}

// ---------- Telegram ----------

/// Разрешает ли чат сохранять своё содержимое.
async fn allowed(client: &Client, peer: PeerRef) -> Result<bool, InvocationError> {
    let chats = match peer.id.kind() {
        PeerKind::Channel => client.invoke(&tl::functions::channels::GetChannels { id: vec![peer.into()] }).await?,
        PeerKind::Chat => {
            let Some(id) = peer.id.bare_id() else { return Ok(false) };
            client.invoke(&tl::functions::messages::GetChats { id: vec![id] }).await?
        }
        _ => {
            let tl::enums::users::UserFull::Full(full) = client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }).await?;
            let tl::enums::UserFull::Full(user) = full.full_user;
            return Ok(!user.noforwards_my_enabled && !user.noforwards_peer_enabled);
        }
    };
    let list = match chats {
        tl::enums::messages::Chats::Chats(c) => c.chats,
        tl::enums::messages::Chats::Slice(c) => c.chats,
    };
    // Не поняли ответ — считаем, что нельзя.
    Ok(!list.is_empty()
        && list.iter().all(|c| match c {
            tl::enums::Chat::Chat(c) => !c.noforwards,
            tl::enums::Chat::Channel(c) => !c.noforwards,
            _ => false,
        }))
}

fn halt(e: InvocationError) -> Halt {
    match e {
        InvocationError::Rpc(r) if r.code == 420 => Halt::Wait(Duration::from_secs(u64::from(r.value.unwrap_or(30)) + 1)),
        InvocationError::Rpc(r) if r.name.contains("FORWARDS_RESTRICTED") => Halt::Forbidden,
        e => Halt::Network(e.to_string()),
    }
}

struct Telegram {
    client: Client,
    peer: PeerRef,
    title: String,
    options: Options,
    iter: Option<MessageIter>,
    /// Группа, из которой получилась эта супергруппа: её переписка идёт первой.
    old: Option<Old>,
    in_old: bool,
    /// Старая группа есть, но читать её нельзя.
    unreadable: bool,
    missed: bool,
    checked: Instant,
    /// Вложения последней страницы.
    media: HashMap<i32, Media>,
}

/// Расширение файла: по типу, потом по имени, потом по виду вложения.
fn extension(media: &Media, info: &MediaInfo) -> String {
    if info.kind == MediaKind::Photo {
        return "jpg".into();
    }
    let mime = match media {
        Media::Document(d) => d.mime_type().unwrap_or(""),
        Media::Sticker(s) => s.document.mime_type().unwrap_or(""),
        _ => "",
    };
    if let Some(ext) = image_ext(mime) {
        return ext.into();
    }
    let known = match mime {
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "audio/ogg" => "ogg",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "application/x-tgsticker" => "tgs",
        "application/pdf" => "pdf",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    match info.label.rsplit_once('.') {
        Some((_, e)) if (1..=8).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) => e.to_ascii_lowercase(),
        _ => "bin".into(),
    }
}

/// Что выгружаем из одного сообщения. Запрет на сохранение не обходим: от такого остаётся только пометка.
fn item(m: &grammers_client::message::Message, title: &str, media_out: &mut HashMap<i32, Media>) -> Item {
    let mut msg = to_msg(m);
    if msg.sender.is_empty() {
        msg.sender = if msg.outgoing { tr("Вы", "You").into() } else { title.to_string() };
    }
    let raw = match &m.raw {
        tl::enums::Message::Message(raw) => Some(raw),
        _ => None,
    };
    if raw.is_some_and(|r| r.noforwards) {
        let msg = Msg {
            sender: String::new(),
            text: String::new(),
            spans: Vec::new(),
            reactions: Vec::new(),
            media: None,
            link: None,
            forwarded: None,
            reply_to: None,
            service: Some(tr("Сообщение с запретом на сохранение", "A message that may not be saved").into()),
            ..msg
        };
        return Item { msg, size: 0, ext: String::new(), skip: Some(Skip::Protected) };
    }
    use tl::enums::MessageMedia as R;
    // Звонок — служебное сообщение, файла у него нет.
    let msg = Msg { media: msg.media.filter(|i| i.kind != MediaKind::Call), ..msg };
    let raw_media = raw.and_then(|r| r.media.as_ref());
    let expiring = match raw_media {
        Some(R::Photo(p)) => p.ttl_seconds.is_some(),
        Some(R::Document(d)) => d.ttl_seconds.is_some(),
        _ => false,
    };
    let (mut size, mut ext, mut skip) = (0, String::new(), None);
    match (m.media(), msg.media.as_ref()) {
        _ if expiring => skip = Some(Skip::Expiring),
        (Some(media), Some(info)) if info.kind != MediaKind::Other => {
            size = if info.size > 0 { info.size } else { media.size().unwrap_or(0) as u64 };
            ext = extension(&media, info);
            media_out.insert(msg.id, media);
        }
        (None, _) if raw_media.is_some_and(|x| !matches!(x, R::Empty | R::WebPage(_))) => skip = Some(Skip::Unsupported),
        _ => {}
    }
    Item { msg, size, ext, skip }
}

impl Telegram {
    fn open(&mut self, in_old: bool, offset: i32) -> Result<(), Halt> {
        let peer = match self.old {
            Some(old) if in_old => migrated::peer_of(old).map_err(|e| Halt::Network(e.to_string()))?,
            _ => self.peer,
        };
        let mut iter = self.client.iter_messages(peer).reverse(true).offset_id(offset);
        if let (0, Some(from)) = (offset, self.options.from) {
            // Дата в запросе не включается: берём с секунды раньше.
            iter = iter.offset_date((from - 1).clamp(0, i32::MAX.into()) as i32);
        }
        self.iter = Some(iter);
        self.in_old = in_old;
        Ok(())
    }
}

impl Source for Telegram {
    fn old_missed(&self) -> bool {
        self.missed
    }

    async fn page(&mut self, after: i32) -> Result<Vec<Item>, Halt> {
        // Запрет могли включить, пока идёт выгрузка.
        if self.checked.elapsed() > Duration::from_secs(120) {
            if !allowed(&self.client, self.peer).await.map_err(halt)? {
                return Err(Halt::Forbidden);
            }
            self.checked = Instant::now();
        }
        if self.iter.is_none() {
            // Положительный номер значит, что старая часть уже позади.
            self.missed |= self.unreadable && after <= 0;
            let (in_old, offset) = crate::migrated::resume(after, self.old.is_some());
            self.open(in_old, offset)?;
        } else {
            tokio::time::sleep(Duration::from_millis(1100)).await;
        }
        self.media.clear();
        let mut out = Vec::new();
        let last_old = self.old.map_or(0, |o| o.max_id);
        while out.len() < PAGE {
            let Some(iter) = self.iter.as_mut() else { break };
            match iter.next().await {
                Ok(Some(m)) if !(self.in_old && m.id() > last_old) => out.push(item(&m, &self.title, &mut self.media)),
                // Старая переписка кончилась — дальше супергруппа.
                Ok(_) if self.in_old => self.open(false, 0)?,
                Ok(_) => break,
                // Старую группу прочитать нельзя (например, в ней не состояли).
                Err(InvocationError::Rpc(r)) if self.in_old && matches!(r.code, 400 | 403) => {
                    self.missed = true;
                    self.open(false, 0)?
                }
                Err(e) => {
                    // Начнём заново с того же места.
                    self.iter = None;
                    return Err(halt(e));
                }
            }
        }
        Ok(out)
    }

    async fn fetch(&mut self, id: i32, to: &Path, on: &mut (dyn FnMut(u8) + Send)) -> Result<u64, Halt> {
        let Some(media) = self.media.get(&id).cloned() else { return Err(Halt::File("no media".into())) };
        let size = match &media {
            Media::Document(d) => d.size().unwrap_or(0) as u64,
            Media::Sticker(s) => s.document.size().unwrap_or(0) as u64,
            // У фото размер приблизительный.
            _ => 0,
        };
        // Недокачанное с прошлого раза продолжаем целыми кусками.
        let part = to.with_extension("part");
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&part)?;
        let whole = if size > 0 { file.metadata()?.len() / CHUNK as u64 } else { 0 };
        let mut got = whole * CHUNK as u64;
        file.set_len(got)?;
        let mut file = file;
        std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(got))?;
        let mut download = self.client.iter_download(&media).chunk_size(CHUNK).skip_chunks(whole as i32);
        loop {
            match download.next().await {
                Ok(Some(bytes)) => {
                    file.write_all(&bytes)?;
                    got += bytes.len() as u64;
                    if size > 0 {
                        on((got * 100 / size).min(100) as u8);
                    }
                }
                Ok(None) => break,
                Err(InvocationError::Rpc(r)) if r.name.starts_with("FILE_REFERENCE") => {
                    // Ссылка на файл устарела: перечитываем сообщение, следующая попытка возьмёт новую.
                    let (peer, real) = migrated::route(&self.client, self.options.chat, self.peer, id).await.map_err(|e| Halt::File(e.to_string()))?;
                    let found = self.client.get_messages_by_id(peer, &[real]).await.map_err(halt)?;
                    if let Some(media) = found.into_iter().flatten().next().and_then(|m| m.media()) {
                        self.media.insert(id, media);
                    }
                    return Err(Halt::File(r.name));
                }
                Err(InvocationError::Rpc(r)) if r.code != 420 && r.code < 500 && r.code > 0 => return Err(Halt::File(r.name)),
                Err(e) => return Err(halt(e)),
            }
        }
        if got < size {
            return Err(Halt::File("short".into()));
        }
        drop(file);
        std::fs::rename(&part, to)?;
        Ok(got)
    }
}

pub async fn run(client: &Client, tx: &Tx, refs: &HashMap<i64, PeerRef>, request: Request) {
    let chat = match &request {
        Request::Cancel => return cancel(),
        Request::Discard { chat } => return index::set(*chat, None),
        Request::Check { chat } | Request::Resume { chat } => *chat,
        Request::Start(o) => o.chat,
    };
    let Some(peer) = refs.get(&chat).copied() else {
        return failed(tx, chat, tr("чат не найден", "chat not found"));
    };
    // Не смогли проверить — не начинаем.
    let ok = match allowed(client, peer).await {
        Ok(ok) => ok,
        Err(e) => return failed(tx, chat, tf!("Не удалось проверить чат: {e}", "Could not check the chat: {e}")),
    };
    if matches!(request, Request::Check { .. }) || !ok {
        return send(tx, Reply::Checked { chat, allowed: ok, unfinished: index::get(chat) });
    }
    let Some(stop) = claim() else {
        return failed(tx, chat, tr("Уже идёт другой экспорт", "Another export is already running"));
    };
    // Старую группу берём, только если и в ней разрешено сохранять.
    let old = match migrated::old(client, chat, peer).await {
        Ok(old) => old,
        Err(e) => {
            release();
            return failed(tx, chat, tf!("Не удалось проверить чат: {e}", "Could not check the chat: {e}"));
        }
    };
    let joined = old.is_some();
    let old = match old {
        Some(old) => match migrated::peer_of(old) {
            Ok(peer) => match allowed(client, peer).await {
                Ok(true) => Some(old),
                Ok(false) => None,
                Err(InvocationError::Rpc(r)) if matches!(r.code, 400 | 403) => None,
                Err(e) => {
                    release();
                    return failed(tx, chat, tf!("Не удалось проверить чат: {e}", "Could not check the chat: {e}"));
                }
            },
            Err(_) => None,
        },
        None => None,
    };
    if let Some(job) = job_for(tx, chat, request) {
        let options = job.options();
        let mut src = Telegram { client: client.clone(), peer, title: options.title.clone(), options, iter: None, old, in_old: false, unreadable: joined && old.is_none(), missed: false, checked: Instant::now(), media: HashMap::new() };
        drive(&mut src, job, &stop, tx).await;
    }
    release();
}

// ---------- Демо ----------

/// В демо этот чат запрещает сохранять.
const FORBIDDEN_CHAT: i64 = 4;
const DEMO_TOTAL: i32 = 250;

struct Demo {
    title: String,
    waited: bool,
}

fn demo_item(id: i32, title: &str) -> Item {
    use crate::model::{Reaction, Span, SpanKind};
    let outgoing = id % 3 == 0;
    let mut text = format!("Сообщение {id}: обсуждаем план на неделю.");
    let mut spans = Vec::new();
    let mut media = None;
    let mut ext = String::new();
    let mut skip = None;
    let mut service = None;
    let mk = |kind, label: &str, size| Some(MediaInfo { kind, label: label.into(), size, w: 1280, h: 960, duration: 4, animated: false, poll: None, waveform: Vec::new(), round: false, unplayed: false });
    match id {
        2 => text = "<script>alert('это просто текст')</script> <img src=x onerror=alert(1)>".into(),
        3 => {
            text = "жми сюда, это опасная ссылка; а это обычная".into();
            let bad = text.find(',').unwrap_or(0);
            let good = text.find("обычная").unwrap_or(0);
            spans = vec![
                Span { range: 0..bad, kind: SpanKind::Link("javascript:alert(1)".into()) },
                Span { range: good..text.len(), kind: SpanKind::Link("https://example.com/".into()) },
            ];
        }
        4 => {
            text = "жирный и курсив пересекаются".into();
            spans = vec![
                Span { range: 0..22, kind: SpanKind::Bold },
                Span { range: 13..30, kind: SpanKind::Italic },
            ];
        }
        5 => (media, ext) = (mk(MediaKind::Photo, "", 90_000), "png".into()),
        6 => (media, ext) = (mk(MediaKind::Video, "", 48_000), "mp4".into()),
        7 => (media, ext) = (mk(MediaKind::Voice, "", 20_000), "ogg".into()),
        8 => (media, ext) = (mk(MediaKind::File, r"..\..\отчёт <final>.txt", 64), "txt".into()),
        9 => (media, ext) = (mk(MediaKind::Sticker, "🙂", 2_000), "webp".into()),
        10 => {
            text = String::new();
            media = mk(MediaKind::Photo, "", 90_000);
            skip = Some(Skip::Expiring);
        }
        11 => {
            text = String::new();
            service = Some(tr("Сообщение с запретом на сохранение", "A message that may not be saved").to_string());
            skip = Some(Skip::Protected);
        }
        12 => (media, ext) = (mk(MediaKind::File, "архив-за-год.zip", 3_000_000_000), "zip".into()),
        _ => {}
    }
    let msg = Msg {
        id,
        chat_id: 1,
        outgoing,
        sender: if outgoing { tr("Вы", "You").into() } else { title.to_string() },
        text,
        // По 40 сообщений в день.
        date: 1_790_000_000 - i64::from(DEMO_TOTAL - id) * 2160,
        reply_to: (id % 17 == 0).then(|| id - 9),
        edited: id % 13 == 0,
        spans,
        reactions: if id % 11 == 0 { vec![Reaction { emoji: "👍".into(), count: 2, mine: false }] } else { Vec::new() },
        service,
        read: false,
        media,
        forwarded: (id == 14).then(|| "Саша".to_string()),
        deleted: false,
        history: Vec::new(), history_at: Vec::new(),
        link: None,
        group: None,
        topic: 0,
        sender_id: 0, views: 0, signature: String::new(), markup: None,
        thread: 0,
        replies: None, quote: None,
    };
    let size = msg.media.as_ref().map_or(0, |m| m.size);
    Item { msg, size, ext, skip }
}

impl Source for Demo {
    async fn page(&mut self, after: i32) -> Result<Vec<Item>, Halt> {
        // CIEL_DEMO_EXPORT_SLOW=мс: задержка на страницу, чтобы увидеть ход выгрузки.
        let ms = std::env::var("CIEL_DEMO_EXPORT_SLOW").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        if after >= 100 && !self.waited {
            self.waited = true;
            return Err(Halt::Wait(Duration::from_secs(3)));
        }
        let old = if std::env::var_os("CIEL_DEMO_MIGRATED").is_some() { 40 } else { 0 };
        let (in_old, from) = crate::migrated::resume(after, old > 0);
        let before = if in_old { from + 1..=old } else { 1..=0 };
        let new = if in_old { 0 } else { from };
        let before = before.map(|i| {
            let mut item = demo_item(1, &self.title);
            item.msg.id = crate::migrated::old_id(i);
            item.msg.text = format!("Из старой группы, сообщение {i}");
            item.msg.date -= i64::from(41 - i) * 2160;
            item
        });
        Ok(before.chain((new + 1..=DEMO_TOTAL).map(|id| demo_item(id, &self.title))).take(PAGE).collect())
    }

    async fn fetch(&mut self, id: i32, to: &Path, on: &mut (dyn FnMut(u8) + Send)) -> Result<u64, Halt> {
        on(50);
        let bytes = match id {
            5 => std::fs::read(super::demo_photo(1).ok_or_else(|| Halt::File("photo".into()))?)?,
            6 => std::fs::read(super::demo_video().ok_or_else(|| Halt::File("video".into()))?)?,
            7 => crate::audio::demo_tone(3),
            9 => {
                let pic = image::RgbaImage::from_fn(128, 128, |x, y| {
                    let (dx, dy) = (x as i32 - 64, y as i32 - 64);
                    image::Rgba(if dx * dx + dy * dy < 3600 { [255, 204, 77, 255] } else { [0, 0, 0, 0] })
                });
                let mut out = std::io::Cursor::new(Vec::new());
                pic.write_to(&mut out, image::ImageFormat::WebP).map_err(|e| Halt::File(e.to_string()))?;
                out.into_inner()
            }
            _ => "Демо-файл экспорта.\n".as_bytes().to_vec(),
        };
        std::fs::write(to, &bytes)?;
        Ok(bytes.len() as u64)
    }
}

pub async fn demo(tx: Tx, request: Request) {
    let chat = match &request {
        Request::Cancel => return cancel(),
        Request::Discard { chat } => return index::set(*chat, None),
        Request::Check { chat } | Request::Resume { chat } => *chat,
        Request::Start(o) => o.chat,
    };
    let ok = chat != FORBIDDEN_CHAT;
    if matches!(request, Request::Check { .. }) || !ok {
        return send(&tx, Reply::Checked { chat, allowed: ok, unfinished: index::get(chat) });
    }
    let Some(stop) = claim() else {
        return failed(&tx, chat, tr("Уже идёт другой экспорт", "Another export is already running"));
    };
    if let Some(job) = job_for(&tx, chat, request) {
        let title = job.options().title;
        drive(&mut Demo { title, waited: false }, job, &stop, &tx).await;
    }
    release();
}
