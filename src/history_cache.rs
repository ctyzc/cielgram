//! Последние сообщения недавно открытых чатов на диске: чат показывается сразу, пока
//! Telegram отвечает. Только удобство: всё здесь можно стереть, и ничего не потеряется.
//! Сеанс, настройки и сохранённые удалённые лежат отдельно и отсюда не трогаются.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

use crate::model::Msg;

/// Сколько сообщений на чат.
const PER_CHAT: usize = 40;
const MAX_CHATS: usize = 200;
const MAX_BYTES: u64 = 20 << 20;
/// Файл больше этого не читается.
const MAX_FILE: u64 = 4 << 20;

/// Папка кэша открытого аккаунта.
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Запись и очистка не пересекаются.
static DISK: Mutex<()> = Mutex::new(());
/// Растёт при очистке: поставленное в очередь до неё не записывается.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static WRITER: OnceLock<mpsc::Sender<(u64, i64, Vec<Msg>)>> = OnceLock::new();

fn disk() -> MutexGuard<'static, ()> {
    DISK.lock().unwrap_or_else(|e| e.into_inner())
}

fn current() -> Option<PathBuf> {
    DIR.lock().ok()?.clone()
}

/// Без вызова кэша нет (так в обычном демо-режиме). При смене аккаунта вызывается заново:
/// недописанное для прежнего отбрасывается.
pub fn init(dir: PathBuf) {
    let _lock = disk();
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut d) = DIR.lock() {
        *d = Some(dir);
    }
}

pub fn load(chat: i64) -> Option<Vec<Msg>> {
    read(&current()?, chat)
}

/// Запоминает хвост переписки. Пишет отдельный поток, чтобы окно не ждало диск.
pub fn save(chat: i64, msgs: &[Msg]) {
    if current().is_none() {
        return;
    }
    let writer = WRITER.get_or_init(|| {
        let (send, recv) = mpsc::channel::<(u64, i64, Vec<Msg>)>();
        std::thread::spawn(move || {
            while let Ok(first) = recv.recv() {
                // Из накопившегося для каждого чата нужна только последняя версия.
                let mut jobs: BTreeMap<i64, (u64, Vec<Msg>)> = BTreeMap::new();
                for (born, chat, msgs) in std::iter::once(first).chain(recv.try_iter()) {
                    jobs.insert(chat, (born, msgs));
                }
                let _lock = disk();
                let Some(dir) = current() else { continue };
                for (chat, (born, msgs)) in jobs {
                    if born == GENERATION.load(Ordering::SeqCst) {
                        write(&dir, chat, &msgs);
                    }
                }
                prune(&dir, MAX_CHATS, MAX_BYTES);
            }
        });
        send
    });
    let _ = writer.send((GENERATION.load(Ordering::SeqCst), chat, tail(msgs)));
}

/// При запуске: открытые файлы прошлых сборок шифруются, брошенные временные стираются.
pub fn seal_old(data: &Path) {
    for (path, ..) in files(&data.join("cache")) {
        if path.extension().is_some_and(|e| e == "json") {
            crate::vault::seal_file(&path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
    // Список чатов хранит последние строки переписок.
    for name in ["chats.json", "folders.json"] {
        crate::vault::seal_file(&data.join(name));
        let _ = std::fs::remove_file(data.join(name).with_extension("tmp"));
    }
}

/// Стирает весь кэш.
pub fn clear() {
    let _lock = disk();
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(dir) = current() {
        prune(&dir, 0, 0);
    }
}

/// Сколько байт занимает кэш.
pub fn size() -> u64 {
    current().map_or(0, |dir| files(&dir).iter().map(|f| f.1).sum())
}

/// Что из переписки кладётся на диск: без удалённых и без прежних текстов (они живут в `kept`).
fn tail(msgs: &[Msg]) -> Vec<Msg> {
    let mut out: Vec<Msg> = msgs.iter().rev().filter(|m| !m.deleted).take(PER_CHAT).cloned().collect();
    out.reverse();
    for m in &mut out {
        m.history.clear();
        m.history_at.clear();
    }
    out
}

fn read(dir: &Path, chat: i64) -> Option<Vec<Msg>> {
    let path = dir.join(format!("{chat}.json"));
    if std::fs::metadata(&path).ok()?.len() > MAX_FILE {
        return None;
    }
    let msgs: Vec<Msg> = serde_json::from_slice(&crate::vault::read(&path).ok()?).ok()?;
    (!msgs.is_empty() && msgs.iter().all(|m| m.chat_id == chat)).then_some(msgs)
}

fn write(dir: &Path, chat: i64, msgs: &[Msg]) {
    let path = dir.join(format!("{chat}.json"));
    if msgs.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    // Временный ключ: записанное всё равно никто не прочтёт.
    if !crate::vault::lasting() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(msgs) else { return };
    let tmp = path.with_extension("tmp");
    if std::fs::create_dir_all(dir).is_ok() && crate::vault::write(&tmp, &bytes).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Только свои файлы (`<номер чата>.json|tmp`): путь, размер, когда записан.
fn files(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let ours = path.file_stem()?.to_str()?.parse::<i64>().is_ok()
                && matches!(path.extension()?.to_str()?, "json" | "tmp");
            let info = e.metadata().ok()?;
            (ours && info.is_file()).then(|| (path, info.len(), info.modified().unwrap_or(std::time::UNIX_EPOCH)))
        })
        .collect()
}

/// Оставляет самые свежие чаты в пределах числа и объёма.
fn prune(dir: &Path, chats: usize, bytes: u64) {
    let mut list = files(dir);
    list.sort_by_key(|f| std::cmp::Reverse(f.2));
    let mut total = 0;
    for (i, (path, len, _)) in list.into_iter().enumerate() {
        total += len;
        if i >= chats || total > bytes {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Что изменилось, пока мы не слушали: сверяет показанное раньше (`before`) со свежим ответом.
/// Удалённые чужие сообщения и прежние тексты изменённых отдаются на сохранение; нужно
/// только при включённой настройке «Сохранять удалённые и изменённые».
pub fn missed(before: &[Msg], fresh: &[Msg], skip: &HashSet<i32>) -> Vec<Msg> {
    // Пустой ответ ничего не доказывает.
    let Some(first) = fresh.first().map(|m| m.id) else { return Vec::new() };
    let now: BTreeMap<i32, &Msg> = fresh.iter().map(|m| (m.id, m)).collect();
    let mut out = Vec::new();
    for old in before.iter().filter(|m| m.id >= first && !m.deleted && m.service.is_none()) {
        match now.get(&old.id) {
            Some(new) if new.text != old.text => {
                let mut m = (*new).clone();
                m.history = old.history.clone();
                m.history_at = old.history_at.clone();
                m.remember_text(old.text.clone(), crate::days::now());
                out.push(m);
            }
            None if !old.outgoing && !skip.contains(&old.id) => out.push(Msg { deleted: true, ..old.clone() }),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i32, text: &str) -> Msg {
        Msg {
            id,
            chat_id: 7,
            outgoing: false,
            sender: String::new(),
            text: text.into(),
            date: 0,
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
            topic: 0,
            sender_id: 0, views: 0, signature: String::new(), markup: None,
            thread: 0,
            replies: None, quote: None,
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ciel-test-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn each_account_has_its_own_cache() {
        let root = std::env::temp_dir().join(format!("ciel-cache-accounts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (one, two) = (root.join("one"), root.join("two"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        // Номера чатов у двух аккаунтов совпадают.
        super::init(one.clone());
        super::save(7, &[msg(10, "первый")]);
        let started = std::time::Instant::now();
        while super::load(7).is_none() && started.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(super::load(7).is_some());
        super::init(two);
        assert!(super::load(7).is_none());
        super::init(one);
        assert_eq!(super::load(7).map(|l| l[0].id), Some(10));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_only_a_clean_tail_and_survives_a_broken_file() {
        let dir = temp("tail");
        let mut list: Vec<Msg> = (1..=60).map(|i| msg(i, "a")).collect();
        list[59].deleted = true;
        list[58].history = vec!["было".into()];
        write(&dir, 7, &tail(&list));
        let back = read(&dir, 7).unwrap();
        assert_eq!((back.len(), back[0].id, back[39].id), (40, 20, 59));
        assert!(back[39].history.is_empty());
        // Чужой файл под этим номером и обрывок не показываются.
        std::fs::copy(dir.join("7.json"), dir.join("8.json")).unwrap();
        assert!(read(&dir, 8).is_none());
        std::fs::write(dir.join("7.json"), b"[{\"id\":").unwrap();
        assert!(read(&dir, 7).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "замер, не проверка"]
    fn time_to_read_a_chat() {
        let dir = temp("time");
        let list: Vec<Msg> = (1..=PER_CHAT as i32).map(|i| msg(i, &"обычное сообщение в переписке ".repeat(8))).collect();
        let plain = serde_json::to_vec(&list).unwrap();
        std::fs::write(dir.join("7.json"), &plain).unwrap();
        let time = |label: &str| {
            let started = std::time::Instant::now();
            for _ in 0..2000 {
                assert!(read(&dir, 7).is_some());
            }
            println!("{label}: {:?} per chat of {} bytes", started.elapsed() / 2000, plain.len());
        };
        time("plain");
        crate::vault::seal_file(&dir.join("7.json"));
        assert!(crate::vault::is_sealed(&dir.join("7.json")));
        time("sealed");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_old_readable_cache_is_sealed_on_start() {
        let data = temp("seal");
        let dir = data.join("cache");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("7.json"), serde_json::to_vec(&[msg(1, "тайна")]).unwrap()).unwrap();
        std::fs::write(dir.join("8.tmp"), b"half").unwrap();
        std::fs::write(data.join("chats.json"), b"[]").unwrap();
        seal_old(&data);
        assert!(crate::vault::is_sealed(&dir.join("7.json")) && crate::vault::is_sealed(&data.join("chats.json")));
        assert!(!dir.join("8.tmp").exists());
        assert_eq!(read(&dir, 7).unwrap()[0].text, "тайна");
        // Запись тоже зашифрована, а испорченный файл — просто нет кэша.
        write(&dir, 7, &[msg(2, "тайна")]);
        assert!(crate::vault::is_sealed(&dir.join("7.json")));
        std::fs::write(dir.join("7.json"), b"CIELENC1 damaged").unwrap();
        assert!(read(&dir, 7).is_none());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn pruning_and_clearing_never_touch_other_files() {
        let dir = temp("prune");
        for chat in 1..=5 {
            write(&dir, chat, &[Msg { chat_id: chat, ..msg(1, "a") }]);
        }
        for other in ["settings.json", "cielgram.session", "chats.json"] {
            std::fs::write(dir.join(other), b"x").unwrap();
        }
        prune(&dir, 2, MAX_BYTES);
        assert_eq!(files(&dir).len(), 2);
        prune(&dir, 0, 0);
        assert!(files(&dir).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_what_was_deleted_or_edited_while_away() {
        let mine = Msg { outgoing: true, ..msg(4, "моё") };
        let before = [msg(1, "старое"), msg(2, "было"), msg(3, "сотрут"), mine, msg(5, "сам удалил")];
        let fresh = [msg(2, "стало")];
        let found = missed(&before, &fresh, &HashSet::from([5]));
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].id, found[0].history.clone()), (2, vec!["было".to_string()]));
        assert_eq!((found[1].id, found[1].deleted), (3, true));
        assert!(missed(&before, &[], &HashSet::new()).is_empty());
    }
}
