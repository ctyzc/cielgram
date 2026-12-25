//! Удалённые собеседником и изменённые сообщения: лежат в `<данные>/kept/<чат>.json`,
//! зашифрованными тем же ключом, что и кэш (`vault`). Больше их взять неоткуда.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use crate::model::Msg;

#[derive(Default)]
pub struct Kept {
    /// `None`: только в памяти (демо-режим).
    dir: Option<PathBuf>,
    chats: HashMap<i64, BTreeMap<i32, Msg>>,
}

impl Kept {
    pub fn new(data: Option<PathBuf>) -> Self {
        Self { dir: data.map(|d| d.join("kept")), chats: HashMap::new() }
    }

    pub fn chat(&mut self, chat: i64) -> &BTreeMap<i32, Msg> {
        self.load(chat)
    }

    /// Историю чата стёрли сами: сохранённое из неё тоже.
    pub fn forget(&mut self, chat: i64) {
        self.chats.remove(&chat);
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_file(dir.join(format!("{chat}.json")));
            for path in set_aside(dir).into_iter().filter(|(id, _)| *id == chat).map(|(_, p)| p) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    pub fn put(&mut self, msg: &Msg) {
        self.load(msg.chat_id).insert(msg.id, msg.clone());
        self.write(msg.chat_id);
    }

    /// Убирает одно сохранённое сообщение насовсем.
    pub fn remove(&mut self, chat: i64, id: i32) {
        if self.load(chat).remove(&id).is_some() {
            self.write(chat);
        }
    }

    /// Убирает все удалённые сообщения чата; прежние тексты остальных остаются.
    pub fn clear_deleted(&mut self, chat: i64) {
        let list = self.load(chat);
        let before = list.len();
        list.retain(|_, m| !m.deleted);
        if list.len() != before {
            self.write(chat);
        }
    }

    fn write(&self, chat: i64) {
        let Some(dir) = &self.dir else { return };
        let Some(list) = self.chats.get(&chat) else { return };
        let list: Vec<&Msg> = list.values().collect();
        if let Ok(bytes) = serde_json::to_vec(&list) {
            let _ = std::fs::create_dir_all(dir);
            store(&dir.join(format!("{chat}.json")), &bytes);
        }
    }

    fn load(&mut self, chat: i64) -> &mut BTreeMap<i32, Msg> {
        let dir = self.dir.clone();
        self.chats.entry(chat).or_insert_with(|| {
            dir.map(|d| d.join(format!("{chat}.json")))
                .and_then(|path| match read(&path) {
                    Ok(list) => list,
                    // Нечитаемый файл (чужой ключ, обрывок) откладываем в сторону, чтобы следующая
                    // запись его не затёрла.
                    Err(()) => {
                        let _ = std::fs::rename(&path, crate::vault::free_name(&path, "bad"));
                        None
                    }
                })
                .map(|l| l.into_iter().map(|m| (m.id, m)).collect())
                .unwrap_or_default()
        })
    }
}

/// `Ok(None)` — файла нет.
fn read(path: &Path) -> Result<Option<Vec<Msg>>, ()> {
    match crate::vault::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| ()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// Пишет через временный файл. С временным ключом — открытым, как раньше: потерять нельзя.
fn store(path: &Path, bytes: &[u8]) {
    if crate::vault::lasting() {
        let _ = crate::vault::replace(path, bytes);
    } else {
        let _ = crate::atomic::write(path, bytes);
    }
}

/// Отложенные нечитаемые файлы: `<чат>.bad`, `<чат>.bad1`…
fn set_aside(dir: &Path) -> Vec<(i64, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            p.extension()?.to_str()?.starts_with("bad").then_some(())?;
            Some((p.file_stem()?.to_str()?.parse().ok()?, p))
        })
        .collect()
}

/// При запуске: открытые файлы прошлых сборок шифруются. Отложенное, которое снова читается
/// (прежняя сборка не понимает шифрования и убирает такие файлы в `.bad`), возвращается на место.
pub fn seal_old(data: &Path) {
    let dir = data.join("kept");
    if !crate::vault::lasting() {
        return;
    }
    for (chat, bad) in set_aside(&dir) {
        let Ok(Some(old)) = read(&bad) else { continue };
        let path = dir.join(format!("{chat}.json"));
        let Ok(current) = read(&path) else { continue };
        let mut all: BTreeMap<i32, Msg> = old.into_iter().map(|m| (m.id, m)).collect();
        all.extend(current.unwrap_or_default().into_iter().map(|m| (m.id, m)));
        let list: Vec<&Msg> = all.values().collect();
        let Ok(bytes) = serde_json::to_vec(&list) else { continue };
        if crate::vault::replace(&path, &bytes).is_ok() {
            let _ = std::fs::remove_file(bad);
        }
    }
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let extension = path.extension().and_then(|e| e.to_str());
        match extension {
            Some("json") => crate::vault::seal_file(&path),
            // Обрыв посреди записи. Если основного файла ещё нет, а этот читается — он и есть.
            Some("tmp") => {
                let main = path.with_extension("json");
                if !main.exists() && matches!(read(&path), Ok(Some(_))) && std::fs::rename(&path, &main).is_ok() {
                    crate::vault::seal_file(&main);
                } else {
                    let _ = std::fs::remove_file(path);
                }
            }
            Some("seal") => {
                let _ = std::fs::remove_file(path);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: i32, text: &str) -> Msg {
        let mut m = Msg {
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
            deleted: true,
            history: Vec::new(), history_at: Vec::new(),
            link: None,
            group: None,
            topic: 0,
            sender_id: 0, views: 0, signature: String::new(), markup: None,
            thread: 0,
            replies: None, quote: None,
        };
        m.history.push(format!("прежний {text}"));
        m
    }

    fn data(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ciel-test-kept-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("kept")).unwrap();
        dir
    }

    fn texts(data: &Path) -> Vec<(i32, String, Vec<String>)> {
        Kept::new(Some(data.to_path_buf())).chat(7).values().map(|m| (m.id, m.text.clone(), m.history.clone())).collect()
    }

    #[test]
    fn each_account_keeps_its_own_deleted_messages() {
        let (one, two) = (data("account-one"), data("account-two"));
        // Номера чатов и сообщений у двух аккаунтов совпадают.
        Kept::new(Some(one.clone())).put(&msg(3, "из первого"));
        assert!(texts(&two).is_empty());
        Kept::new(Some(two.clone())).put(&msg(3, "из второго"));
        Kept::new(Some(two.clone())).clear_deleted(7);
        assert_eq!(texts(&one)[0].1, "из первого");
        assert!(texts(&two).is_empty());
        let _ = std::fs::remove_dir_all(one);
        let _ = std::fs::remove_dir_all(two);
    }

    fn hidden(path: &Path) -> bool {
        let word = "тайна".as_bytes();
        !std::fs::read(path).unwrap().windows(word.len()).any(|w| w == word)
    }

    #[test]
    fn old_readable_files_are_sealed_and_nothing_is_lost() {
        let data = data("convert");
        let file = data.join("kept/7.json");
        std::fs::write(&file, serde_json::to_vec(&[msg(1, "тайна"), msg(2, "тайна два")]).unwrap()).unwrap();
        let before = texts(&data);
        seal_old(&data);
        assert!(crate::vault::is_sealed(&file) && hidden(&file));
        assert_eq!(texts(&data), before);
        // Второй запуск ничего не меняет, новое сообщение добавляется к старым.
        seal_old(&data);
        Kept::new(Some(data.clone())).put(&msg(3, "тайна три"));
        assert_eq!(texts(&data).len(), 3);
        assert!(hidden(&file));
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn what_an_old_build_set_aside_comes_back() {
        let data = data("back");
        let file = data.join("kept/7.json");
        Kept::new(Some(data.clone())).put(&msg(1, "тайна"));
        // Прежняя сборка не прочитала файл, убрала его и начала новый открытым.
        std::fs::rename(&file, data.join("kept/7.bad")).unwrap();
        std::fs::write(&file, serde_json::to_vec(&[msg(2, "тайна два")]).unwrap()).unwrap();
        seal_old(&data);
        assert_eq!(texts(&data).iter().map(|t| t.0).collect::<Vec<_>>(), [1, 2]);
        assert!(crate::vault::is_sealed(&file) && !data.join("kept/7.bad").exists());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_not_written_over() {
        let data = data("damaged");
        let file = data.join("kept/7.json");
        std::fs::write(&file, b"[{\"id\":").unwrap();
        std::fs::write(data.join("kept/7.bad"), b"older").unwrap();
        assert!(texts(&data).is_empty());
        assert_eq!(std::fs::read(data.join("kept/7.bad")).unwrap(), b"older");
        assert_eq!(std::fs::read(data.join("kept/7.bad1")).unwrap(), b"[{\"id\":");
        Kept::new(Some(data.clone())).forget(7);
        assert_eq!(std::fs::read_dir(data.join("kept")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn removing_deleted_ones_leaves_edited_ones() {
        let data = data("clear");
        let mut kept = Kept::new(Some(data.clone()));
        let mut edited = msg(1, "тайна");
        edited.deleted = false;
        kept.put(&edited);
        kept.put(&msg(2, "тайна два"));
        kept.put(&msg(3, "тайна три"));
        kept.remove(7, 3);
        assert_eq!(texts(&data).iter().map(|t| t.0).collect::<Vec<_>>(), [1, 2]);
        kept.clear_deleted(7);
        assert_eq!(texts(&data).iter().map(|t| t.0).collect::<Vec<_>>(), [1]);
        assert!(hidden(&data.join("kept/7.json")));
        let _ = std::fs::remove_dir_all(data);
    }

    /// Файл прошлой сборки, где о времени правок ещё не знали, читается целиком.
    #[test]
    fn records_without_edit_times_are_read() {
        let mut old = serde_json::to_value([msg(1, "тайна")]).unwrap();
        old[0].as_object_mut().unwrap().remove("history_at");
        let data = data("undated");
        std::fs::write(data.join("kept/7.json"), serde_json::to_vec(&old).unwrap()).unwrap();
        let mut kept = Kept::new(Some(data.clone()));
        let mut m = kept.chat(7)[&1].clone();
        assert_eq!(m.versions(), [("прежний тайна", 0), ("тайна", 0)]);
        m.remember_text("второй".into(), 50);
        assert_eq!(m.history_at, [0, 50]);
        let _ = std::fs::remove_dir_all(data);
    }

    /// Проверка на копии настоящих данных: CIEL_CHECK_DATA=папка (без сеанса).
    #[test]
    #[ignore = "нужна копия папки данных"]
    fn converting_a_copy_keeps_every_message() {
        let Some(data) = std::env::var_os("CIEL_CHECK_DATA").map(PathBuf::from) else { return };
        assert!(!data.join("cielgram.session").exists(), "only a copy without the session");
        let all = |data: &Path| {
            let mut out = Vec::new();
            for sub in ["kept", "cache", "."] {
                for e in std::fs::read_dir(data.join(sub)).into_iter().flatten().flatten() {
                    let name = e.file_name();
                    let converted = sub != "." || name == "chats.json" || name == "folders.json";
                    if converted && e.path().extension().is_some_and(|x| x == "json") {
                        out.push((e.path(), crate::vault::read(&e.path()).unwrap()));
                    }
                }
            }
            out.sort();
            out
        };
        let before = all(&data);
        let started = std::time::Instant::now();
        crate::history_cache::seal_old(&data);
        seal_old(&data);
        let took = started.elapsed();
        // Без assert_eq: при расхождении он напечатал бы тексты переписок.
        assert!(all(&data) == before, "contents changed");
        assert!(before.iter().all(|(p, _)| crate::vault::is_sealed(p)));
        let bytes: usize = before.iter().map(|f| f.1.len()).sum();
        println!("{} files, {bytes} bytes, converted in {took:?}", before.len());
    }
}
