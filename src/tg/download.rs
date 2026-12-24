//! Скачивание вложения кусками: с процентами и отменой.

use crate::lang::tr;
use std::{
    collections::{HashMap, VecDeque},
    io::Write as _,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, LazyLock, Mutex,
    },
};

use grammers_client::{media::Media, Client};

use crate::model::Event;
use crate::stream::Stream;

const CHUNK: i32 = 512 * 1024;
/// Сколько кусков запрашивать одновременно, когда размер известен.
const PARALLEL: usize = 4;

type Key = (i64, i32);
static ACTIVE: LazyLock<Mutex<HashMap<Key, Arc<AtomicBool>>>> = LazyLock::new(Default::default);

pub(super) fn reset() {
    if let Ok(mut a) = ACTIVE.lock() {
        a.clear();
    }
}

/// Заводит загрузку до первого запроса, чтобы отмена не потерялась.
pub struct Ticket {
    key: Key,
    cancelled: Arc<AtomicBool>,
}

impl Ticket {
    pub fn new(key: Key) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        if let Ok(mut a) = ACTIVE.lock() {
            a.insert(key, cancelled.clone());
        }
        Self { key, cancelled }
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Ok(mut a) = ACTIVE.lock() {
            // Ту же вещь могли уже начать качать заново: чужую запись не трогаем.
            if a.get(&self.key).is_some_and(|f| Arc::ptr_eq(f, &self.cancelled)) {
                a.remove(&self.key);
            }
        }
    }
}

pub fn cancel(key: Key) {
    if let Some(flag) = ACTIVE.lock().ok().and_then(|a| a.get(&key).cloned()) {
        flag.store(true, Ordering::Relaxed);
    }
}

/// Один кусок по номеру; сбой связи — ещё пара попыток.
async fn part(client: &Client, media: &Media, i: usize, chunk: usize) -> anyhow::Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        let mut it = client.iter_download(media).chunk_size(chunk as i32).skip_chunks(i as i32);
        match it.next().await {
            Ok(bytes) => return Ok(bytes.unwrap_or_default()),
            Err(e) if attempt >= 2 => return Err(e.into()),
            Err(_) => attempt += 1,
        }
        tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
    }
}

/// Поток аккаунта остановили (переключение) посреди загрузки: кусков больше не будет, поэтому
/// ждущий их декодер отпускаем, а недокачанное стираем.
struct Abandoned(Arc<Stream>);

impl Drop for Abandoned {
    fn drop(&mut self) {
        if !self.0.done() && self.0.error().is_none() {
            self.0.close();
        }
    }
}

/// Качает видео, которое уже смотрят: сначала то, чего ждёт декодер. Кончается, когда скачано всё,
/// окно закрыли или связь не вернулась.
pub async fn stream(client: &Client, tx: &async_channel::Sender<Event>, media: &Media, stream: Arc<Stream>, (chat, id): Key) {
    let _moving = super::net::Transfer::new();
    let _abandoned = Abandoned(stream.clone());
    let mut flying = tokio::task::JoinSet::new();
    while !stream.done() {
        if stream.closed() || stream.error().is_some() {
            break;
        }
        while flying.len() < PARALLEL {
            let Some(i) = stream.take_next() else { break };
            let (client, media, chunk) = (client.clone(), media.clone(), stream.chunk());
            flying.spawn(async move { (i, part(&client, &media, i, chunk).await) });
        }
        tokio::select! {
            Some(got) = flying.join_next() => {
                let done = got.map_err(anyhow::Error::from).and_then(|(i, bytes)| Ok(stream.store(i, &bytes?)?));
                match done {
                    Ok(()) => super::net::moved(),
                    Err(e) => stream.fail(e.to_string()),
                }
            }
            _ = stream.wake.notified() => {}
        }
    }
    if stream.done() {
        let _ = tx.send(Event::StreamDone { chat, id, stream }).await;
    } else if let Some(error) = stream.error().filter(|_| stream.save.load(Ordering::Relaxed)) {
        let _ = tx.send(Event::DownloadFailed { chat, id, error }).await;
    }
}

/// Качает в `path` через временный файл. `false`: отменили, на диске ничего не осталось.
pub async fn fetch(
    client: &Client,
    tx: &async_channel::Sender<Event>,
    media: &Media,
    size: u64,
    ticket: &Ticket,
    path: &Path,
) -> anyhow::Result<bool> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    // Своё имя у каждой попытки: отменённая не должна стереть файл новой.
    let part = path.with_extension(format!("{}.part", SERIAL.fetch_add(1, Ordering::Relaxed)));
    let done = write_parts(client, tx, media, size, ticket, &part).await;
    if matches!(done, Ok(true)) {
        std::fs::rename(&part, path)?;
    } else {
        let _ = std::fs::remove_file(&part);
    }
    done
}

async fn write_parts(
    client: &Client,
    tx: &async_channel::Sender<Event>,
    media: &Media,
    size: u64,
    ticket: &Ticket,
    part: &Path,
) -> anyhow::Result<bool> {
    let (chat, id) = ticket.key;
    // В кэш — зашифрованным, в папку пользователя — обычным файлом.
    let mut file: Box<dyn std::io::Write + Send> = if part.starts_with(crate::outgoing::temp_media()) {
        Box::new(crate::vault::Writer::create(part)?)
    } else {
        Box::new(std::fs::File::create(part)?)
    };
    let mut got = 0u64;
    let mut shown = None;
    // Размер неизвестен: идём по порядку одним запросом за другим.
    let mut serial = (size == 0).then(|| client.iter_download(media).chunk_size(CHUNK));
    let chunks = size.div_ceil(CHUNK as u64);
    let mut next = 0u64;
    let mut queue = VecDeque::new();
    let _moving = super::net::Transfer::new();
    loop {
        if ticket.cancelled() {
            queue.iter().for_each(|t: &tokio::task::JoinHandle<_>| t.abort());
            return Ok(false);
        }
        let percent = (got * 100).checked_div(size).map_or(0, |p| p.min(100) as u8);
        if shown != Some(percent) {
            shown = Some(percent);
            let _ = tx.send(Event::Progress { chat, id, percent }).await;
        }
        let bytes = if let Some(it) = serial.as_mut() {
            it.next().await?
        } else {
            while queue.len() < PARALLEL && next < chunks {
                let mut it = client.iter_download(media).chunk_size(CHUNK).skip_chunks(next as i32);
                queue.push_back(tokio::spawn(async move { it.next().await }));
                next += 1;
            }
            match queue.pop_front() {
                Some(task) => task.await??,
                None => None,
            }
        };
        let Some(bytes) = bytes else { break };
        file.write_all(&bytes)?;
        got += bytes.len() as u64;
        super::net::moved();
    }
    // Обрезанный файл не выдаём за скачанный.
    anyhow::ensure!(size == 0 || got >= size, tr("файл скачался не полностью", "the file was not downloaded completely"));
    Ok(true)
}
