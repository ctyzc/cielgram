//! Ход выгрузки: страницы от старых к новым, журнал на диске для продолжения, в конце HTML и JSON.

use std::{
    future::Future,
    io::{self, BufRead as _, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{Attachment, Now, Options, Record, Reply, Skip, Stat, name, render, wants};
use crate::{
    lang::tr,
    model::{MediaKind, Msg},
};

/// Кнопка «Отмена».
pub type Stop = Arc<AtomicBool>;

/// Сообщение от источника.
pub struct Item {
    pub msg: Msg,
    pub size: u64,
    /// Расширение файла вложения.
    pub ext: String,
    /// Источник уже решил не скачивать.
    pub skip: Option<Skip>,
}

pub enum Halt {
    Wait(Duration),
    Network(String),
    /// Чат запретил сохранять.
    Forbidden,
    /// Не вышло только с этим файлом.
    File(String),
    Disk(String),
    Cancelled,
}

impl From<io::Error> for Halt {
    fn from(e: io::Error) -> Self {
        Halt::Disk(e.to_string())
    }
}

pub trait Source: Send {
    /// Следующие сообщения новее `after` (`i32::MIN` — с самого начала), от старых к новым; пусто — дальше ничего нет.
    fn page(&mut self, after: i32) -> impl Future<Output = Result<Vec<Item>, Halt>> + Send;
    /// Скачивает вложение сообщения в `to`, отдаёт размер.
    fn fetch(&mut self, id: i32, to: &Path, on: &mut (dyn FnMut(u8) + Send)) -> impl Future<Output = Result<u64, Halt>> + Send;
    /// Часть переписки (старая группа) осталась недоступной.
    fn old_missed(&self) -> bool {
        false
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct State {
    options: Options,
    cursor: i32,
    journal_len: u64,
    stat: Stat,
}

/// Папка выгрузки с журналом внутри.
pub struct Job {
    pub dir: PathBuf,
    state: State,
}

fn hidden(dir: &Path) -> PathBuf {
    dir.join(".export")
}

fn save_state(dir: &Path, state: &State) -> io::Result<()> {
    let tmp = hidden(dir).join("state.tmp");
    std::fs::write(&tmp, serde_json::to_vec(state)?)?;
    std::fs::rename(tmp, hidden(dir).join("state.json"))
}

impl Job {
    /// Своя новая папка внутри выбранной.
    pub fn create(options: Options, day: &str) -> io::Result<Self> {
        let base = name::clean(&format!("{}_{day}", options.title));
        std::fs::create_dir_all(&options.parent)?;
        let mut dir = options.parent.join(&base);
        let mut n = 1;
        // `create_dir` не перезапишет чужую папку с тем же именем.
        while let Err(e) = std::fs::create_dir(&dir) {
            if e.kind() != io::ErrorKind::AlreadyExists || n > 999 {
                return Err(e);
            }
            n += 1;
            dir = options.parent.join(format!("{base} ({n})"));
        }
        std::fs::create_dir(hidden(&dir))?;
        // Номера старой группы отрицательные, поэтому начало — самое малое число.
        let state = State { options, cursor: i32::MIN, journal_len: 0, stat: Stat::default() };
        save_state(&dir, &state)?;
        Ok(Self { dir, state })
    }

    pub fn open(dir: &Path) -> Option<Self> {
        let state: State = serde_json::from_slice(&std::fs::read(hidden(dir).join("state.json")).ok()?).ok()?;
        Some(Self { dir: dir.to_path_buf(), state })
    }

    pub fn options(&self) -> Options {
        self.state.options.clone()
    }

    pub fn chat(&self) -> i64 {
        self.state.options.chat
    }

    /// Открывает журнал, отрезая недописанный хвост.
    fn journal(&self) -> io::Result<std::fs::File> {
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(hidden(&self.dir).join("messages.jsonl"))?;
        file.set_len(self.state.journal_len)?;
        let mut file = file;
        io::Seek::seek(&mut file, io::SeekFrom::End(0))?;
        Ok(file)
    }

    fn commit(&mut self, journal: &mut std::fs::File) -> io::Result<()> {
        journal.flush()?;
        self.state.journal_len = journal.metadata()?.len();
        save_state(&self.dir, &self.state)
    }

    fn records(&self) -> io::Result<Vec<Record>> {
        let file = std::fs::File::open(hidden(&self.dir).join("messages.jsonl"))?;
        io::BufReader::new(file).lines().map(|line| Ok(serde_json::from_str(&line?)?)).collect()
    }
}

const BACKOFF: [u64; 5] = [2, 5, 15, 30, 60];

/// Пауза мелкими шагами, чтобы отмена срабатывала сразу.
async fn pause(time: Duration, stop: &Stop, mut left: impl FnMut(u64)) -> Result<(), Halt> {
    let end = Instant::now() + time;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Halt::Cancelled);
        }
        let rest = end.saturating_duration_since(Instant::now());
        if rest.is_zero() {
            return Ok(());
        }
        left(rest.as_secs_f64().ceil() as u64);
        tokio::time::sleep(rest.min(Duration::from_millis(200))).await;
    }
}

async fn cancelled(stop: &Stop) {
    while !stop.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

struct Teller<'a> {
    chat: i64,
    out: &'a mut (dyn FnMut(Reply) + Send),
    last: Option<Instant>,
}

impl Teller<'_> {
    /// Не чаще четырёх раз в секунду.
    fn progress(&mut self, stat: &Stat, now: Now, force: bool) {
        if !force && self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return;
        }
        self.last = Some(Instant::now());
        (self.out)(Reply::Progress { chat: self.chat, stat: Stat { now, ..stat.clone() } });
    }
}

async fn page<S: Source>(src: &mut S, after: i32, stop: &Stop, stat: &Stat, tell: &mut Teller<'_>) -> Result<Vec<Item>, Halt> {
    let mut failures = 0;
    loop {
        let got = tokio::select! {
            got = src.page(after) => got,
            _ = cancelled(stop) => Err(Halt::Cancelled),
        };
        match got {
            Err(Halt::Wait(time)) => pause(time, stop, |s| tell.progress(stat, Now::Waiting { seconds: s }, false)).await?,
            Err(Halt::Network(e)) => {
                let Some(secs) = BACKOFF.get(failures) else { return Err(Halt::Network(e)) };
                failures += 1;
                pause(Duration::from_secs(*secs), stop, |_| {}).await?;
            }
            other => return other,
        }
    }
}

/// Скачивает один файл. Неудача с самим файлом не останавливает выгрузку.
async fn file<S: Source>(src: &mut S, id: i32, to: &Path, label: &str, stop: &Stop, stat: &Stat, tell: &mut Teller<'_>) -> Result<Option<u64>, Halt> {
    let (mut failures, mut broken) = (0, 0);
    loop {
        tell.progress(stat, Now::File { name: label.to_string(), percent: 0 }, false);
        let got = {
            let mut on = |percent| tell.progress(stat, Now::File { name: label.to_string(), percent }, false);
            tokio::select! {
                got = src.fetch(id, to, &mut on) => got,
                _ = cancelled(stop) => Err(Halt::Cancelled),
            }
        };
        match got {
            Ok(size) => return Ok(Some(size)),
            Err(Halt::Wait(time)) => pause(time, stop, |s| tell.progress(stat, Now::Waiting { seconds: s }, false)).await?,
            Err(Halt::Network(e)) => {
                let Some(secs) = BACKOFF.get(failures) else { return Err(Halt::Network(e)) };
                failures += 1;
                pause(Duration::from_secs(*secs), stop, |_| {}).await?;
            }
            Err(Halt::File(_)) => {
                broken += 1;
                if broken >= 3 {
                    return Ok(None);
                }
            }
            Err(e) => return Err(e),
        }
    }
}

fn target(msg: &Msg, kind: MediaKind, ext: &str) -> String {
    // Сообщения старой группы: имя файла по настоящему номеру с пометкой, без минуса.
    let id = if crate::migrated::is_old(msg.id) { format!("old{}", crate::migrated::real(msg.id)) } else { msg.id.to_string() };
    let dir = match kind {
        MediaKind::Photo => "photos",
        MediaKind::Video => "video",
        MediaKind::Voice => "voice",
        MediaKind::Sticker => "stickers",
        _ => "files",
    };
    let label = msg.media.as_ref().map(|m| m.label.as_str()).unwrap_or("");
    if matches!(kind, MediaKind::File | MediaKind::Audio) && !label.is_empty() {
        let mut own = name::clean(label);
        let tail = format!(".{ext}");
        if !ext.is_empty() && !own.to_lowercase().ends_with(&tail) {
            own.push_str(&tail);
        }
        format!("{dir}/{id}_{own}")
    } else {
        let ext = if ext.is_empty() { "bin".to_string() } else { name::clean(ext) };
        format!("{dir}/{id}.{ext}")
    }
}

async fn collect<S: Source>(src: &mut S, job: &mut Job, stop: &Stop, tell: &mut Teller<'_>) -> Result<(), Halt> {
    let mut journal = job.journal()?;
    let o = job.state.options.clone();
    'pages: loop {
        tell.progress(&job.state.stat, Now::Messages, false);
        let items = page(src, job.state.cursor, stop, &job.state.stat, tell).await?;
        job.state.stat.old_missed |= src.old_missed();
        let before = job.state.cursor;
        for item in items {
            if stop.load(Ordering::Relaxed) {
                job.commit(&mut journal)?;
                return Err(Halt::Cancelled);
            }
            let Item { msg, size, ext, skip } = item;
            if msg.id <= job.state.cursor {
                continue;
            }
            if o.to.is_some_and(|to| msg.date >= to) {
                break 'pages;
            }
            if o.from.is_some_and(|from| msg.date < from) {
                job.state.cursor = msg.id;
                continue;
            }
            let kind = msg.media.as_ref().map(|m| m.kind);
            let mut saved = false;
            let attachment = match (skip, kind) {
                (Some(skip), _) => Attachment::Skipped(skip),
                (None, None) => Attachment::None,
                (None, Some(kind)) => match wants(&o, kind, size) {
                    Err(skip) => Attachment::Skipped(skip),
                    Ok(()) => {
                        let rel = target(&msg, kind, &ext);
                        let path = job.dir.join(&rel);
                        if let Some(parent) = path.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        let label = rel.rsplit('/').next().unwrap_or("").to_string();
                        match file(src, msg.id, &path, &label, stop, &job.state.stat, tell).await {
                            Ok(Some(size)) => {
                                saved = true;
                                job.state.stat.files += 1;
                                job.state.stat.bytes += size;
                                Attachment::Saved { rel, size }
                            }
                            Ok(None) => Attachment::Skipped(Skip::Failed),
                            Err(e) => {
                                job.commit(&mut journal)?;
                                return Err(e);
                            }
                        }
                    }
                },
            };
            if matches!(attachment, Attachment::Skipped(_)) {
                job.state.stat.skipped += 1;
            }
            job.state.stat.messages += 1;
            job.state.cursor = msg.id;
            let mut line = serde_json::to_vec(&Record { msg, attachment }).map_err(io::Error::from)?;
            line.push(b'\n');
            journal.write_all(&line)?;
            // После файла и каждые полсотни сообщений: повторно качать не придётся.
            if saved || job.state.stat.messages % 50 == 0 {
                job.commit(&mut journal)?;
            }
            tell.progress(&job.state.stat, Now::Messages, false);
        }
        job.commit(&mut journal)?;
        if job.state.cursor == before {
            break;
        }
    }
    job.commit(&mut journal)?;
    Ok(())
}

fn write_out(job: &Job, offset: i64, now: i64) -> io::Result<()> {
    let records = job.records()?;
    let o = &job.state.options;
    if o.html {
        render::html(&job.dir, &o.title, &records, offset)?;
    }
    if o.json {
        render::json(&job.dir, o, &records, now)?;
    }
    Ok(())
}

pub enum Outcome {
    Done,
    /// Можно продолжить.
    Unfinished,
    /// Продолжать нечего.
    Refused,
}

pub async fn run<S: Source>(src: &mut S, mut job: Job, stop: &Stop, out: &mut (dyn FnMut(Reply) + Send)) -> Outcome {
    let chat = job.chat();
    let mut tell = Teller { chat, out, last: None };
    let mut result = collect(src, &mut job, stop, &mut tell).await;
    if result.is_ok() {
        tell.progress(&job.state.stat, Now::Rendering, true);
        let offset = crate::model::local_offset_secs();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        result = write_out(&job, offset, now).map_err(Halt::from);
    }
    let dir = job.dir.clone();
    let (reply, outcome) = match result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(hidden(&dir));
            (Reply::Done { chat, dir, stat: job.state.stat.clone() }, Outcome::Done)
        }
        Err(Halt::Cancelled) => (Reply::Stopped { chat, dir }, Outcome::Unfinished),
        Err(Halt::Forbidden) => (
            Reply::Failed { chat, error: tr("В этом чате сохранение запрещено, экспорт остановлен.", "Saving is not allowed in this chat, the export was stopped.").into() },
            Outcome::Refused,
        ),
        Err(Halt::Network(e) | Halt::Disk(e) | Halt::File(e)) => (Reply::Failed { chat, error: e }, Outcome::Unfinished),
        Err(Halt::Wait(_)) => (Reply::Failed { chat, error: "flood wait".into() }, Outcome::Unfinished),
    };
    (tell.out)(reply);
    outcome
}

/// Незаконченные выгрузки по чатам: чтобы продолжить и после перезапуска.
pub mod index {
    use std::{collections::BTreeMap, path::PathBuf};

    fn file() -> PathBuf {
        // У каждого аккаунта свой список: номера общих чатов совпадают.
        crate::accounts::current_dir().or_else(crate::settings::dir).unwrap_or_else(std::env::temp_dir).join("exports.json")
    }

    fn load() -> BTreeMap<i64, PathBuf> {
        std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn get(chat: i64) -> Option<PathBuf> {
        load().remove(&chat).filter(|d| super::Job::open(d).is_some_and(|j| j.chat() == chat))
    }

    pub fn set(chat: i64, dir: Option<PathBuf>) {
        let mut all = load();
        match dir {
            Some(dir) => all.insert(chat, dir),
            None => all.remove(&chat),
        };
        if let Ok(bytes) = serde_json::to_vec(&all) {
            // Папки настроек может ещё не быть.
            if let Some(parent) = file().parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = crate::atomic::write(&file(), bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{export::test_options, model::MediaInfo};

    struct Fake {
        total: i32,
        /// Сколько сообщений в старой группе.
        old: i32,
        /// Отменить, когда выдано это сообщение.
        cancel_at: Option<(i32, Stop)>,
        wait_once: bool,
        forbid_after: Option<i32>,
        missed: bool,
    }

    fn msg(id: i32) -> Msg {
        let media = (crate::migrated::real(id) % 7 == 0).then(|| MediaInfo { kind: MediaKind::File, label: "a.txt".into(), size: 3, w: 0, h: 0, duration: 0, animated: false, poll: None, waveform: Vec::new(), round: false, unplayed: false });
        Msg { id, chat_id: 1, outgoing: false, sender: "Анна".into(), text: format!("текст {id}"), date: i64::from(if id < 0 { crate::migrated::real(id) } else { id + 100 }) * 60, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None }
    }

    impl Source for Fake {
        fn old_missed(&self) -> bool {
            self.missed
        }

        async fn page(&mut self, after: i32) -> Result<Vec<Item>, Halt> {
            if std::mem::take(&mut self.wait_once) {
                return Err(Halt::Wait(Duration::from_millis(50)));
            }
            if self.forbid_after.is_some_and(|f| after >= f) {
                return Err(Halt::Forbidden);
            }
            let (in_old, from) = crate::migrated::resume(after, self.old > 0);
            let before = if in_old { from + 1..=self.old } else { 1..=0 };
            let new = if in_old { 0 } else { from };
            let ids: Vec<i32> = before.map(crate::migrated::old_id).chain(new + 1..=self.total).take(10).collect();
            if let Some((at, stop)) = &self.cancel_at {
                if ids.contains(at) {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            Ok(ids.into_iter().map(|i| Item { msg: msg(i), size: 3, ext: "txt".into(), skip: None }).collect())
        }

        async fn fetch(&mut self, id: i32, to: &Path, _on: &mut (dyn FnMut(u8) + Send)) -> Result<u64, Halt> {
            if id == 14 {
                return Err(Halt::File("нет файла".into()));
            }
            std::fs::write(to, "abc")?;
            Ok(3)
        }
    }

    fn fake() -> Fake {
        Fake { total: 60, old: 0, cancel_at: None, wait_once: false, forbid_after: None, missed: false }
    }

    fn job(tag: &str) -> Job {
        let mut o = test_options();
        o.parent = std::env::temp_dir().join(format!("ciel-export-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&o.parent);
        Job::create(o, "01.01.2026").unwrap()
    }

    fn ids(dir: &Path) -> Vec<i64> {
        let all: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("result.json")).unwrap()).unwrap();
        all["messages"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect()
    }

    fn drive(src: &mut Fake, job: Job, stop: &Stop) -> Outcome {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(run(src, job, stop, &mut |_| {}))
    }

    #[test]
    fn a_missing_old_history_is_reported() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for missed in [false, true] {
            let job = job(if missed { "missed" } else { "whole" });
            let parent = job.dir.parent().unwrap().to_path_buf();
            let mut told = None;
            rt.block_on(run(&mut Fake { missed, ..fake() }, job, &Stop::default(), &mut |r| {
                if let Reply::Done { stat, .. } = r {
                    told = Some(stat.old_missed);
                }
            }));
            assert_eq!(told, Some(missed));
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn cancel_then_resume_has_no_gaps_or_repeats() {
        let job = job("resume");
        let dir = job.dir.clone();
        let stop = Stop::default();
        let mut src = Fake { cancel_at: Some((25, stop.clone())), ..fake() };
        assert!(matches!(drive(&mut src, job, &stop), Outcome::Unfinished));
        assert!(!dir.join("result.json").exists());
        // Недописанный хвост журнала отрезается.
        let journal = hidden(&dir).join("messages.jsonl");
        std::fs::OpenOptions::new().append(true).open(&journal).unwrap().write_all(b"{\"torn").unwrap();
        let job = Job::open(&dir).unwrap();
        assert!(matches!(drive(&mut fake(), job, &Stop::default()), Outcome::Done));
        assert_eq!(ids(&dir), (1..=60).collect::<Vec<_>>());
        assert!(dir.join("messages.html").exists() && !hidden(&dir).exists());
        assert!(dir.join("files/7_a.txt").exists() && !dir.join("files/14_a.txt").exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn the_old_group_comes_first_and_a_resume_at_the_border_keeps_every_message() {
        use crate::migrated::old_id;
        let want: Vec<i64> = (1..=25).map(|i| i64::from(old_id(i))).chain(1..=30).collect();
        // Отмена в старой группе, на самой границе и сразу после неё.
        for (n, at) in [old_id(13), old_id(25), 1, 6].into_iter().enumerate() {
            let job = job(&format!("joined-{n}"));
            let dir = job.dir.clone();
            let stop = Stop::default();
            let mut src = Fake { total: 30, old: 25, cancel_at: Some((at, stop.clone())), ..fake() };
            assert!(matches!(drive(&mut src, job, &stop), Outcome::Unfinished));
            let job = Job::open(&dir).unwrap();
            assert!(matches!(drive(&mut Fake { total: 30, old: 25, ..fake() }, job, &Stop::default()), Outcome::Done));
            assert_eq!(ids(&dir), want, "cancel at {at}");
            assert!(dir.join("files/old7_a.txt").exists() && dir.join("files/7_a.txt").exists());
            let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        }
    }

    #[test]
    fn waits_and_goes_on() {
        let job = job("wait");
        let dir = job.dir.clone();
        let mut src = Fake { wait_once: true, ..fake() };
        assert!(matches!(drive(&mut src, job, &Stop::default()), Outcome::Done));
        assert_eq!(ids(&dir).len(), 60);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn protection_midway_renders_nothing() {
        let job = job("forbid");
        let dir = job.dir.clone();
        let mut src = Fake { forbid_after: Some(20), ..fake() };
        assert!(matches!(drive(&mut src, job, &Stop::default()), Outcome::Refused));
        assert!(!dir.join("result.json").exists() && !dir.join("messages.html").exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
