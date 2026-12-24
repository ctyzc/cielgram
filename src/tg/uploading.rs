//! Ход отправки файлов: проценты для окна и отмена.

use std::io;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};

use super::{Event, Tx};

/// Будит только того, кто грузит прямо сейчас: следующие в очереди отмены не видят.
pub(super) static CANCEL: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(super) fn cancel() {
    CANCEL.notify_waiters();
}

/// Мелочь уходит мгновенно: полоска только мелькала бы.
const SHOWN_FROM: u64 = 1 << 20;

/// Сколько из общего объёма прочитано на отправку.
pub(super) struct Meter {
    tx: Tx,
    chat: i64,
    total: u64,
    done: u64,
    shown: u8,
    _moving: super::net::Transfer,
}

impl Meter {
    pub(super) fn new(tx: &Tx, chat: i64, total: u64) -> Self {
        let meter = Self { tx: tx.clone(), chat, total, done: 0, shown: 0, _moving: super::net::Transfer::new() };
        meter.report(Some(0));
        meter
    }

    fn report(&self, percent: Option<u8>) {
        if self.total >= SHOWN_FROM {
            let _ = self.tx.try_send(Event::Uploading { chat: self.chat, percent });
        }
    }

    fn add(&mut self, bytes: u64) {
        self.done += bytes;
        super::net::moved();
        // Пока сервер не принял всё, ста процентов не бывает.
        let percent = (self.done.saturating_mul(100) / self.total.max(1)).min(99) as u8;
        if percent > self.shown {
            self.shown = percent;
            self.report(Some(percent));
        }
    }
}

impl Drop for Meter {
    /// Полоска гаснет при любом исходе: успех, ошибка, отмена.
    fn drop(&mut self) {
        if self.total >= SHOWN_FROM {
            // Очередь окна может быть занята, а это сообщение терять нельзя.
            let (tx, chat) = (self.tx.clone(), self.chat);
            if tx.try_send(Event::Uploading { chat, percent: None }).is_err() {
                tokio::spawn(async move {
                    let _ = tx.send(Event::Uploading { chat, percent: None }).await;
                });
            }
        }
    }
}

struct Counted<'a, R> {
    inner: R,
    meter: &'a mut Meter,
}

impl<R: AsyncRead + Unpin> AsyncRead for Counted<'_, R> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(poll, Poll::Ready(Ok(()))) {
            let n = (buf.filled().len() - before) as u64;
            self.meter.add(n);
        }
        poll
    }
}

/// То же, что `upload_path`, но со счётчиком.
pub(super) async fn upload(client: &grammers_client::Client, path: &Path, meter: &mut Meter) -> io::Result<grammers_client::media::Uploaded> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if crate::vault::is_sealed(path) {
        let data = crate::vault::read(path)?;
        let size = data.len();
        let mut stream = Counted { inner: std::io::Cursor::new(data), meter };
        return client.upload_stream(&mut stream, size, name).await;
    }
    let file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len() as usize;
    let mut stream = Counted { inner: file, meter };
    client.upload_stream(&mut stream, size, name).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn percents_grow_and_the_bar_always_goes_out() {
        let (tx, rx) = async_channel::unbounded();
        let total = 2 * SHOWN_FROM;
        {
            let mut meter = Meter::new(&tx, 7, total);
            let mut stream = Counted { inner: std::io::Cursor::new(vec![0u8; total as usize]), meter: &mut meter };
            let mut half = vec![0u8; SHOWN_FROM as usize];
            stream.read_exact(&mut half).await.unwrap();
            stream.read_exact(&mut half).await.unwrap();
        }
        let mut seen = Vec::new();
        while let Ok(Event::Uploading { chat: 7, percent }) = rx.try_recv() {
            seen.push(percent);
        }
        assert_eq!(seen.first(), Some(&Some(0)));
        assert_eq!(seen[seen.len() - 2..], [Some(99), None]);
    }

    #[test]
    fn small_files_stay_quiet() {
        let (tx, rx) = async_channel::unbounded();
        Meter::new(&tx, 1, 10).add(10);
        assert!(rx.try_recv().is_err());
    }
}
