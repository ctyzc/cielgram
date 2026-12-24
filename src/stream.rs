//! Видео, которое играет, пока качается. Куски ложатся в зашифрованный файл кэша на свои
//! места в любом порядке; декодер читает его и ждёт, если нужного куска ещё нет, а загрузчик
//! берёт первым то, чего ждут (в том числе после перемотки), и дальше читает вперёд.

use std::{
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

/// Столько запрашивается у Telegram за раз.
pub const CHUNK: usize = 512 * 1024;

#[derive(Debug)]
pub(crate) struct State {
    /// Где лежит файл сейчас: временный, а скачанный целиком — под своим именем.
    file: PathBuf,
    writer: Option<crate::vault::Writer>,
    pub(crate) have: Vec<bool>,
    flying: Vec<bool>,
    /// Куски, которых сейчас ждёт декодер; последний — самый срочный.
    waiting: Vec<usize>,
    /// Где декодер читал в последний раз: оттуда качаем вперёд.
    head: usize,
    left: usize,
    error: Option<String>,
    closed: bool,
}

/// Все начатые потоки: окно с видео могли закрыть, а сохранение ещё идёт.
static STARTED: Mutex<Vec<std::sync::Weak<Stream>>> = Mutex::new(Vec::new());

/// Идёт ли сейчас сохранение видео, которое просили сохранить.
pub fn saving() -> bool {
    STARTED.lock().is_ok_and(|all| all.iter().filter_map(std::sync::Weak::upgrade).any(|s| s.unsaved()))
}

#[derive(Debug)]
pub struct Stream {
    /// Имя файла, когда он скачан целиком.
    pub path: PathBuf,
    pub size: u64,
    chunk: usize,
    state: Mutex<State>,
    changed: Condvar,
    /// Будит загрузчик: понадобился другой кусок или смотреть больше некому.
    pub wake: tokio::sync::Notify,
    /// Просили сохранить: докачать, даже если окно закрыли, и положить в «Загрузки».
    pub save: AtomicBool,
}

impl Stream {
    pub fn new(path: PathBuf, size: u64, chunk: usize) -> io::Result<Arc<Self>> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let file = path.with_extension(format!("{}-{}.part", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed)));
        let writer = crate::vault::Writer::create(&file)?;
        let chunks = size.div_ceil(chunk as u64) as usize;
        let state = State {
            file,
            writer: Some(writer),
            have: vec![false; chunks],
            flying: vec![false; chunks],
            waiting: Vec::new(),
            head: 0,
            left: chunks,
            error: None,
            closed: false,
        };
        let stream = Arc::new(Self { path, size, chunk, state: Mutex::new(state), changed: Condvar::new(), wake: Default::default(), save: AtomicBool::new(false) });
        if let Ok(mut all) = STARTED.lock() {
            all.retain(|s| s.strong_count() > 0);
            all.push(Arc::downgrade(&stream));
        }
        Ok(stream)
    }

    /// Просили сохранить, и сохранение ещё может дойти до конца.
    fn unsaved(&self) -> bool {
        let s = self.lock();
        self.save.load(Ordering::Relaxed) && s.left > 0 && !s.closed && s.error.is_none()
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn chunk(&self) -> usize {
        self.chunk
    }

    /// Какой кусок качать следующим; он считается взятым.
    pub fn take_next(&self) -> Option<usize> {
        let mut s = self.lock();
        if s.closed || s.error.is_some() {
            return None;
        }
        let free = |s: &State, i: usize| !s.have[i] && !s.flying[i];
        let next = s
            .waiting
            .iter()
            .rev()
            .copied()
            .find(|&i| free(&s, i))
            .or_else(|| (s.head..s.have.len()).chain(0..s.head).find(|&i| free(&s, i)))?;
        s.flying[next] = true;
        Some(next)
    }

    /// Пришёл кусок. Последний переименовывает файл в окончательный.
    pub fn store(&self, i: usize, data: &[u8]) -> io::Result<()> {
        let mut s = self.lock();
        if s.closed || s.have.get(i) != Some(&false) {
            return Ok(());
        }
        let at = i as u64 * self.chunk as u64;
        // Обрезанный кусок не выдаём за скачанный.
        if data.len() as u64 != (self.size - at).min(self.chunk as u64) {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short chunk"));
        }
        if let Some(writer) = &mut s.writer {
            writer.write_at(at, data)?;
        }
        s.have[i] = true;
        s.waiting.retain(|&w| w != i);
        s.left -= 1;
        if s.left == 0 {
            s.writer = None;
            std::fs::rename(&s.file, &self.path)?;
            s.file = self.path.clone();
        }
        drop(s);
        self.changed.notify_all();
        Ok(())
    }

    pub fn fail(&self, error: String) {
        self.lock().error.get_or_insert(error);
        self.changed.notify_all();
        self.wake.notify_one();
    }

    /// Смотреть больше некому: загрузка останавливается, недокачанное стирается.
    pub fn close(&self) {
        let mut s = self.lock();
        if s.closed {
            return;
        }
        s.closed = true;
        s.writer = None;
        if s.left > 0 {
            let _ = std::fs::remove_file(&s.file);
        }
        drop(s);
        self.changed.notify_all();
        self.wake.notify_one();
    }

    pub fn closed(&self) -> bool {
        self.lock().closed
    }

    pub fn done(&self) -> bool {
        self.lock().left == 0
    }

    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    pub fn percent(&self) -> u8 {
        let s = self.lock();
        ((s.have.len() - s.left) * 100).checked_div(s.have.len()).unwrap_or(100) as u8
    }

    /// Скачано ли место на этой доле файла: для полосы перемотки.
    pub fn has(&self, part: f32) -> bool {
        let s = self.lock();
        let i = (part.clamp(0.0, 1.0) * s.have.len() as f32) as usize;
        s.have.get(i.min(s.have.len().saturating_sub(1))).copied().unwrap_or(true)
    }

    /// Ждёт кусок с этим местом. Отмена (`cancel`) или обрыв — ошибка.
    fn wait(&self, at: u64, cancel: &AtomicBool) -> io::Result<()> {
        let i = (at / self.chunk as u64) as usize;
        let mut s = self.lock();
        s.head = i;
        while !s.have[i] {
            if s.closed || cancel.load(Ordering::Relaxed) {
                s.waiting.retain(|&w| w != i);
                return Err(io::ErrorKind::Interrupted.into());
            }
            if let Some(e) = &s.error {
                return Err(io::Error::other(e.clone()));
            }
            if s.waiting.last() != Some(&i) {
                s.waiting.retain(|&w| w != i);
                s.waiting.push(i);
                self.wake.notify_one();
            }
            // Отмену никто не сигналит: заглядываем сами.
            s = self.changed.wait_timeout(s, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        }
        Ok(())
    }

    fn open(self: &Arc<Self>, cancel: Arc<AtomicBool>) -> io::Result<Cursor> {
        let file: PathBuf = self.lock().file.clone();
        // Между этими строками файл могли переименовать: тогда он уже под своим именем.
        let file = crate::vault::open(&file).or_else(|_| crate::vault::open(&self.path))?;
        Ok(Cursor { stream: self.clone(), file, pos: 0, cancel })
    }
}

/// Чтение недокачанного файла: как обычного, только с ожиданием.
pub struct Cursor {
    stream: Arc<Stream>,
    file: crate::vault::Reader,
    pos: u64,
    cancel: Arc<AtomicBool>,
}

impl Cursor {
    pub fn len(&self) -> u64 {
        self.stream.size
    }
}

impl Read for Cursor {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.stream.size || buf.is_empty() {
            return Ok(0);
        }
        self.stream.wait(self.pos, &self.cancel)?;
        let chunk = self.stream.chunk as u64;
        // До конца этого куска: следующего может ещё не быть.
        let most = (chunk - self.pos % chunk).min(self.stream.size - self.pos).min(buf.len() as u64) as usize;
        self.file.seek(SeekFrom::Start(self.pos))?;
        let n = self.file.read(&mut buf[..most])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Cursor {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.stream.size.checked_add_signed(d),
        };
        self.pos = to.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

/// Открывает недокачанный файл для декодера.
pub fn cursor(stream: &Arc<Stream>, cancel: Arc<AtomicBool>) -> io::Result<Cursor> {
    stream.open(cancel)
}

/// Отдаёт только то, чего прямо сейчас ждут: видно, сколько файла нужно декодеру на самом деле.
#[cfg(test)]
pub(crate) fn serve_wanted(stream: &Arc<Stream>, data: Vec<u8>) -> std::thread::JoinHandle<()> {
    let stream = stream.clone();
    std::thread::spawn(move || {
        while !stream.done() && !stream.closed() {
            std::thread::sleep(Duration::from_millis(1));
            if stream.lock().waiting.is_empty() {
                continue;
            }
            let Some(i) = stream.take_next() else { continue };
            let from = i * stream.chunk;
            let _ = stream.store(i, &data[from..(from + stream.chunk).min(data.len())]);
        }
    })
}

#[cfg(test)]
pub(crate) fn serve(stream: &Arc<Stream>, data: Vec<u8>, delay: Duration) -> std::thread::JoinHandle<Vec<usize>> {
    let stream = stream.clone();
    std::thread::spawn(move || {
        let mut order = Vec::new();
        while !stream.done() && !stream.closed() {
            std::thread::sleep(delay);
            let Some(i) = stream.take_next() else { continue };
            let from = i * stream.chunk;
            stream.store(i, &data[from..(from + stream.chunk).min(data.len())]).unwrap();
            order.push(i);
        }
        order
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(tag: &str, size: usize) -> (PathBuf, Arc<Stream>, Vec<u8>) {
        let dir = std::env::temp_dir().join(format!("ciel-test-stream-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let stream = Stream::new(dir.join("v.mp4"), size as u64, 1000).unwrap();
        (dir, stream, data)
    }

    #[test]
    fn a_reader_waits_and_gets_what_it_asked_for_first() {
        let (dir, stream, data) = stream("order", 9500);
        let mut reader = cursor(&stream, Default::default()).unwrap();
        let server = serve(&stream, data.clone(), Duration::from_millis(20));
        reader.seek(SeekFrom::End(-100)).unwrap();
        let mut tail = Vec::new();
        reader.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, data[9400..]);
        reader.seek(SeekFrom::Start(4500)).unwrap();
        let mut some = [0; 2000];
        reader.read_exact(&mut some).unwrap();
        assert_eq!(some, data[4500..6500]);
        let order = server.join().unwrap();
        // Конец файла взят раньше середины, а не по порядку.
        assert!(order.iter().position(|&i| i == 9) < order.iter().position(|&i| i == 4), "{order:?}");
        assert!(stream.done() && dir.join("v.mp4").exists());
        assert_eq!(crate::vault::read(&stream.path).unwrap(), data);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_and_close_let_a_waiting_reader_go() {
        let (dir, stream, _) = stream("cancel", 3000);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut reader = cursor(&stream, cancel.clone()).unwrap();
        let waiting = std::thread::spawn(move || reader.read(&mut [0; 10]).is_err());
        std::thread::sleep(Duration::from_millis(50));
        cancel.store(true, Ordering::Relaxed);
        assert!(waiting.join().unwrap());
        stream.close();
        assert_eq!(stream.take_next(), None);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_short_chunk_is_not_accepted() {
        let (dir, stream, _) = stream("short", 3000);
        assert!(stream.store(0, &[0; 10]).is_err());
        assert!(!stream.has(0.0));
        stream.close();
        let _ = std::fs::remove_dir_all(dir);
    }
}
