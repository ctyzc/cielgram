//! Удалённые собеседником и изменённые сообщения: лежат в `<данные>/kept/<чат>.json`.

use std::{collections::{BTreeMap, HashMap}, path::PathBuf};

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

    pub fn put(&mut self, msg: &Msg) {
        self.load(msg.chat_id).insert(msg.id, msg.clone());
        let Some(dir) = &self.dir else { return };
        let Some(list) = self.chats.get(&msg.chat_id) else { return };
        let list: Vec<&Msg> = list.values().collect();
        if let Ok(bytes) = serde_json::to_vec(&list) {
            let _ = std::fs::create_dir_all(dir);
            let path = dir.join(format!("{}.json", msg.chat_id));
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }

    fn load(&mut self, chat: i64) -> &mut BTreeMap<i32, Msg> {
        let dir = self.dir.clone();
        self.chats.entry(chat).or_insert_with(|| {
            dir.and_then(|d| std::fs::read(d.join(format!("{chat}.json"))).ok())
                .and_then(|b| serde_json::from_slice::<Vec<Msg>>(&b).ok())
                .map(|l| l.into_iter().map(|m| (m.id, m)).collect())
                .unwrap_or_default()
        })
    }
}
