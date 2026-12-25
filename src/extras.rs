//! Свои возможности cielgram: всё включается в разделе настроек «cielgram» и по умолчанию
//! выключено. Лежит отдельным файлом `cielgram.json` рядом с остальными настройками.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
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

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarShape {
    #[default]
    Circle,
    Rounded,
    Square,
}

impl AvatarShape {
    /// Скругление картинки такого размера.
    pub fn radius(self, size: f32) -> f32 {
        match self {
            Self::Circle => size / 2.0,
            Self::Rounded => size * 0.3,
            Self::Square => size * 0.1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconSet {
    #[default]
    Regular,
    Thin,
    Bold,
}

/// Скругления пузырей на выбор; 17 — как было.
pub const BUBBLE_RADII: [u8; 4] = [6, 12, 17, 22];

/// Оттенок окна и панелей; цвета см. `theme::c`.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Graphite,
    Black,
    Navy,
}

/// Что лежит под перепиской.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wallpaper {
    #[default]
    Plain,
    Blue,
    Green,
    Violet,
    Sunset,
    /// Своя картинка, путь в `Extras::picture`.
    Picture,
}

/// Плотность списка чатов.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Roomy,
}

impl Density {
    /// Высота строки в rem, аватарка в пикселях и строк превью.
    pub fn row(self) -> (f32, f32, usize) {
        match self {
            Self::Compact => (3.5, 40.0, 1),
            Self::Normal => (crate::theme::CHAT_ROW / 16.0, crate::theme::CHAT_AVATAR, 2),
            Self::Roomy => (5.5, 58.0, 2),
        }
    }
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
    pub avatar_shape: AvatarShape,
    pub bubble_radius: u8,
    pub icons: IconSet,
    /// Пружинные анимации; читают их сами анимации через `springs()`.
    pub springs: bool,
    pub tone: Tone,
    pub wallpaper: Wallpaper,
    pub picture: String,
    pub density: Density,
    /// «Хвостик»: острый угол пузыря со стороны отправителя.
    pub tail: bool,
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
            avatar_shape: AvatarShape::Circle,
            bubble_radius: 17,
            icons: IconSet::Regular,
            springs: false,
            tone: Tone::Graphite,
            wallpaper: Wallpaper::Plain,
            picture: String::new(),
            density: Density::Normal,
            tail: true,
        }
    }
}

/// Оттенок отдельно: его спрашивает каждый цвет при каждой отрисовке.
static TONE: AtomicU8 = AtomicU8::new(0);
static CURRENT: RwLock<Option<Extras>> = RwLock::new(None);
static FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn load(dir: &Path) {
    let file = dir.join("cielgram.json");
    let read = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Extras>(&b).ok());
    TONE.store(read.as_ref().map_or(0, |e| e.tone as u8), Ordering::Relaxed);
    if let Ok(mut current) = CURRENT.write() {
        *current = read;
    }
    let _ = FILE.set(file);
}

pub fn get() -> Extras {
    CURRENT.read().ok().and_then(|c| c.clone()).unwrap_or_default()
}

/// Одно значение без копии всей структуры: спрашивается при каждой отрисовке.
fn read<T: Default>(f: impl FnOnce(&Extras) -> T) -> Option<T> {
    CURRENT.read().ok().and_then(|c| c.as_ref().map(f))
}

pub fn seconds() -> bool {
    read(|e| e.seconds).unwrap_or(false)
}

pub fn avatar_shape() -> AvatarShape {
    read(|e| e.avatar_shape).unwrap_or_default()
}

pub fn bubble_radius() -> f32 {
    f32::from(read(|e| e.bubble_radius).filter(|r| BUBBLE_RADII.contains(r)).unwrap_or(17))
}

pub fn tone() -> Tone {
    match TONE.load(Ordering::Relaxed) {
        1 => Tone::Black,
        2 => Tone::Navy,
        _ => Tone::Graphite,
    }
}

pub fn density() -> Density {
    read(|e| e.density).unwrap_or_default()
}

/// Скругление угла «хвостика»: без него угол такой же, как остальные.
pub fn tail() -> f32 {
    if read(|e| e.tail).unwrap_or(true) { bubble_radius().min(6.0) } else { bubble_radius() }
}

pub fn icons() -> IconSet {
    read(|e| e.icons).unwrap_or_default()
}

/// Пружинить ли анимации: читает ui/motion.rs.
pub fn springs() -> bool {
    read(|e| e.springs).unwrap_or(false)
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
            let _ = crate::atomic::write(file, bytes);
        }
    }
    TONE.store(now.tone as u8, Ordering::Relaxed);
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
