//! Свои возможности cielgram: всё включается в разделе настроек «cielgram» и по умолчанию
//! выключено. Лежит отдельным файлом `cielgram.json` рядом с остальными настройками.

use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

/// Что делает двойной щелчок по сообщению.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoubleClick {
    #[default]
    Nothing,
    Reply,
    Like,
    Translate,
    Copy,
    Edit,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Extras {
    /// Подсказки в поле ввода: расчёты, валюты, единицы.
    pub hints: bool,
    /// В какую валюту переводить, если она не названа.
    pub currency: String,
    /// Кнопка перевода перед отправкой.
    pub translate_button: bool,
    /// Язык, на который переводится набранное.
    pub translate_to: String,
    pub double_click: DoubleClick,
    /// ID в профиле.
    pub show_id: bool,
    /// Секунды во времени сообщений.
    pub seconds: bool,
    /// «Был(а) 5 минут назад» под именем собеседника.
    pub last_seen: bool,
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            hints: false,
            currency: "RSD".into(),
            translate_button: false,
            translate_to: "en".into(),
            double_click: DoubleClick::Nothing,
            show_id: false,
            seconds: false,
            last_seen: false,
        }
    }
}

static CURRENT: RwLock<Option<Extras>> = RwLock::new(None);
static FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn load(dir: &Path) {
    let file = dir.join("cielgram.json");
    let read = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Extras>(&b).ok());
    if let Ok(mut current) = CURRENT.write() {
        *current = read;
    }
    let _ = FILE.set(file);
}

pub fn get() -> Extras {
    CURRENT.read().ok().and_then(|c| c.clone()).unwrap_or_default()
}

/// Секунды спрашиваются при каждой отрисовке времени: без копии всей структуры.
pub fn seconds() -> bool {
    CURRENT.read().ok().and_then(|c| c.as_ref().map(|e| e.seconds)).unwrap_or(false)
}

/// Меняет настройку и сразу пишет файл.
pub fn change(edit: impl FnOnce(&mut Extras)) {
    let mut now = get();
    edit(&mut now);
    if let Some(file) = FILE.get() {
        if let Ok(bytes) = serde_json::to_vec_pretty(&now) {
            if let Some(parent) = file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(file, bytes);
        }
    }
    if let Ok(mut current) = CURRENT.write() {
        *current = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::{DoubleClick, Extras};

    #[test]
    fn everything_is_off_until_chosen_and_old_files_still_load() {
        let e: Extras = serde_json::from_str("{}").unwrap();
        assert_eq!(e, Extras::default());
        assert!(!e.hints && !e.translate_button && !e.show_id && !e.seconds && !e.last_seen);
        assert_eq!(e.double_click, DoubleClick::Nothing);
        let e: Extras = serde_json::from_str(r#"{"double_click":"like","unknown":1}"#).unwrap();
        assert_eq!(e.double_click, DoubleClick::Like);
    }
}
