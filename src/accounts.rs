//! Несколько аккаунтов.
//!
//! Первый аккаунт (номер 0) лежит прямо в папке данных, как и раньше: прошлые сборки открывают
//! его без изменений. Остальные — в `accounts/<номер>/`. Список и выбранный — в `accounts.json`.
//! Настройки, фильтры и `config.txt` общие для всех.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

pub const SESSION: &str = "cielgram.session";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: u32,
    pub name: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    active: u32,
    list: Vec<Account>,
}

pub struct Accounts {
    /// `None`: демо-режим, на диск ничего не пишется и с него не читается.
    root: Option<PathBuf>,
    stored: Stored,
}

static CURRENT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Папка открытого сейчас аккаунта (`None` в демо).
pub fn current_dir() -> Option<PathBuf> {
    CURRENT.lock().ok().and_then(|d| d.clone())
}

pub fn set_current_dir(dir: Option<PathBuf>) {
    if let Ok(mut d) = CURRENT.lock() {
        *d = dir;
    }
}

/// Папка со своим фото внутри папки аккаунта: по нему аккаунт узнаётся в списке аккаунтов.
pub const PHOTO: &str = "me";

/// Скачанное фото аккаунта: `<папка аккаунта>/me/<номер фото>.jpg`.
pub fn photo_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir.join(PHOTO)).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "jpg"))
}

pub fn dir_of(root: &Path, id: u32) -> PathBuf {
    if id == 0 { root.to_path_buf() } else { root.join("accounts").join(id.to_string()) }
}

/// Временные превью: номера чатов и сообщений у аккаунтов совпадают, поэтому папки разные.
pub fn media_of(id: u32) -> PathBuf {
    let dir = crate::outgoing::temp_media();
    if id == 0 { dir } else { dir.join(format!("a{id}")) }
}

impl Accounts {
    pub fn load(root: PathBuf) -> Self {
        // В именах — кто вы: список зашифрован, как и кэш. Открытый файл прежней сборки
        // читается один раз и тут же запечатывается.
        let file = root.join("accounts.json");
        crate::vault::seal_file(&file);
        let _ = std::fs::remove_file(root.join("accounts.tmp"));
        let stored = match crate::vault::read(&file) {
            // Файла нет: прежняя установка с одним аккаунтом.
            Err(_) => Stored { active: 0, list: vec![Account { id: 0, name: String::new() }] },
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| recover(&root)),
        };
        Self { root: Some(root), stored }
    }

    pub fn demo() -> Self {
        let list = vec![Account { id: 0, name: "Анна Демо".into() }, Account { id: 1, name: "Рабочий".into() }];
        Self { root: None, stored: Stored { active: 0, list } }
    }

    pub fn is_demo(&self) -> bool {
        self.root.is_none()
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn list(&self) -> &[Account] {
        &self.stored.list
    }

    /// С какого аккаунта начинать.
    pub fn active(&self) -> u32 {
        let list = &self.stored.list;
        match list.iter().find(|a| a.id == self.stored.active) {
            Some(a) => a.id,
            None => list.first().map_or(0, |a| a.id),
        }
    }

    pub fn has(&self, id: u32) -> bool {
        self.stored.list.iter().any(|a| a.id == id)
    }

    /// Свободное место для нового аккаунта. В список он попадёт только после входа.
    pub fn free_id(&self) -> u32 {
        (0..).find(|id| !self.has(*id)).unwrap_or(0)
    }

    /// Вход выполнен: запоминаем имя и делаем аккаунт выбранным.
    pub fn signed_in(&mut self, id: u32, name: &str) {
        match self.stored.list.iter_mut().find(|a| a.id == id) {
            Some(a) => a.name = name.to_string(),
            None => {
                self.stored.list.push(Account { id, name: name.to_string() });
                self.stored.list.sort_by_key(|a| a.id);
            }
        }
        self.stored.active = id;
        self.save();
    }

    pub fn select(&mut self, id: u32) {
        if self.has(id) {
            self.stored.active = id;
            self.save();
        }
    }

    /// Выход выполнен: стирает только данные этого аккаунта. Поток Telegram уже должен быть
    /// остановлен, иначе Windows не отдаст файл сессии.
    pub fn remove(&mut self, id: u32) -> std::io::Result<()> {
        self.stored.list.retain(|a| a.id != id);
        self.stored.active = self.active();
        self.save();
        match &self.root {
            Some(root) => wipe(root, id, &media_of(id)),
            None => Ok(()),
        }
    }

    /// Стирает входы на сайтах из мини-приложений под этим номером.
    pub fn forget_web(&self, id: u32) {
        if let Some(root) = &self.root {
            forget_web(&dir_of(root, id));
        }
    }

    fn save(&self) {
        let Some(root) = &self.root else { return };
        let _ = std::fs::create_dir_all(root);
        let file = root.join("accounts.json");
        // С временным ключом зашифрованное не прочесть после перезапуска, а открытым имена
        // не пишем: остаются номера, имя вернётся при входе в аккаунт.
        if crate::vault::lasting() {
            let Ok(bytes) = serde_json::to_vec(&self.stored) else { return };
            let _ = crate::vault::replace(&file, &bytes);
        } else {
            let list = self.stored.list.iter().map(|a| Account { id: a.id, name: String::new() }).collect();
            let Ok(bytes) = serde_json::to_vec(&Stored { active: self.stored.active, list }) else { return };
            let tmp = root.join("accounts.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, file);
            }
        }
    }
}

/// `accounts.json` не читается: собираем список по папкам, в которых есть сессии.
fn recover(root: &Path) -> Stored {
    let mut ids: Vec<u32> = std::fs::read_dir(root.join("accounts"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(SESSION).is_file())
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|id| *id > 0)
        .collect();
    ids.sort_unstable();
    if root.join(SESSION).is_file() {
        ids.insert(0, 0);
    }
    Stored { active: 0, list: ids.into_iter().map(|id| Account { id, name: String::new() }).collect() }
}

/// Браузер мини-приложения отпускает файлы не сразу после закрытия окна.
fn forget_web(dir: &Path) {
    for _ in 0..20 {
        match std::fs::remove_dir_all(dir.join("webview")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => return,
        }
    }
}

fn wipe(root: &Path, id: u32, media: &Path) -> std::io::Result<()> {
    fn gone(result: std::io::Result<()>) -> std::io::Result<()> {
        match result {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
    // Превью: только файлы, чтобы у первого аккаунта не задеть папки остальных.
    for file in std::fs::read_dir(media).into_iter().flatten().flatten() {
        if file.path().is_file() {
            let _ = std::fs::remove_file(file.path());
        }
    }
    forget_web(&dir_of(root, id));
    if id != 0 {
        // Сначала вход: даже если что-то ещё занято, он не должен остаться.
        for name in ["", "-journal", "-wal", "-shm"] {
            gone(std::fs::remove_file(dir_of(root, id).join(format!("{SESSION}{name}"))))?;
        }
        return gone(std::fs::remove_dir_all(dir_of(root, id)));
    }
    // У первого аккаунта папка общая с настройками: удаляем по именам только его файлы.
    for name in ["", "-journal", "-wal", "-shm"] {
        gone(std::fs::remove_file(root.join(format!("{SESSION}{name}"))))?;
    }
    for name in ["chats.json", "chats.tmp", "folders.json", "folders.tmp", "slow.log", "exports.json"] {
        gone(std::fs::remove_file(root.join(name)))?;
    }
    for name in ["avatars", "cache", "kept", PHOTO] {
        gone(std::fs::remove_dir_all(root.join(name)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Выдуманная папка данных прежней сборки с одним аккаунтом.
    fn old_install(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ciel-test-accounts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["avatars", "cache", "kept", "webview"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("1.json"), "old").unwrap();
        }
        for file in [SESSION, "chats.json", "folders.json", "settings.json", "config.txt", "filters.json"] {
            std::fs::write(root.join(file), format!("old {file}")).unwrap();
        }
        root
    }

    fn snapshot(root: &Path) -> Vec<(String, String)> {
        [SESSION, "chats.json", "settings.json", "config.txt", "filters.json", "kept/1.json"]
            .iter()
            .map(|f| (f.to_string(), std::fs::read_to_string(root.join(f)).unwrap_or_default()))
            .collect()
    }

    #[test]
    fn account_names_are_not_readable_on_disk() {
        let root = std::env::temp_dir().join(format!("ciel-test-accounts-sealed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("accounts.json");
        let readable = || std::fs::read(&file).unwrap().windows("Секрет".len()).any(|w| w == "Секрет".as_bytes());
        // Файл прежней сборки: читается и сразу запечатывается.
        std::fs::write(&file, r#"{"active":0,"list":[{"id":0,"name":"Секрет"}]}"#).unwrap();
        let mut all = Accounts::load(root.clone());
        assert_eq!(all.list()[0].name, "Секрет");
        assert!(!readable());
        all.signed_in(1, "Секрет второй");
        assert!(!readable());
        assert_eq!(Accounts::load(root.clone()).list()[1].name, "Секрет второй");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn second_account_leaves_the_first_one_in_place() {
        let root = old_install("add");
        let before = snapshot(&root);
        let mut all = Accounts::load(root.clone());
        assert_eq!((all.active(), all.list().len()), (0, 1));
        assert!(!root.join("accounts.json").exists(), "reading must not write");

        let id = all.free_id();
        assert_eq!(id, 1);
        assert!(!all.has(id), "not listed before signing in");
        all.signed_in(0, "Первый");
        all.signed_in(id, "Второй");

        let mut again = Accounts::load(root.clone());
        assert_eq!((again.active(), again.list().len()), (1, 2));
        again.select(0);
        assert_eq!(Accounts::load(root.clone()).active(), 0);
        assert_eq!(snapshot(&root), before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn signing_out_removes_only_that_account() {
        let root = old_install("out");
        let before = snapshot(&root);
        let second = dir_of(&root, 1);
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(second.join(SESSION), "second").unwrap();
        let mut all = Accounts::load(root.clone());
        all.signed_in(1, "Второй");

        all.remove(1).unwrap();
        assert!(!second.exists());
        assert_eq!(snapshot(&root), before);
        assert_eq!(all.active(), 0);

        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(second.join(SESSION), "second").unwrap();
        all.signed_in(1, "Второй");
        all.remove(0).unwrap();
        assert!(!root.join(SESSION).exists() && !root.join("chats.json").exists() && !root.join("folders.json").exists() && !root.join("kept").exists());
        for kept in ["settings.json", "config.txt", "filters.json"] {
            assert!(root.join(kept).exists(), "{kept}");
        }
        assert_eq!(std::fs::read_to_string(second.join(SESSION)).unwrap(), "second");
        assert_eq!((all.active(), all.free_id()), (1, 0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_broken_list_is_rebuilt_from_the_folders() {
        let root = old_install("broken");
        std::fs::create_dir_all(dir_of(&root, 2)).unwrap();
        std::fs::write(dir_of(&root, 2).join(SESSION), "x").unwrap();
        std::fs::write(root.join("accounts.json"), "{not json").unwrap();
        let all = Accounts::load(root.clone());
        assert_eq!(all.list().iter().map(|a| a.id).collect::<Vec<_>>(), [0, 2]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn site_sign_ins_go_with_the_account() {
        let root = old_install("web");
        Accounts::load(root.clone()).remove(0).unwrap();
        assert!(!root.join("webview").exists());
        assert!(root.join("config.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
