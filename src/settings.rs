//! Настройки приложения: хранятся в `settings.json` рядом с данными.

use crate::lang::tr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

static NOTIFY: AtomicBool = AtomicBool::new(true);
static FLASH: AtomicBool = AtomicBool::new(true);
static CLOSE_TO_TRAY: AtomicBool = AtomicBool::new(false);
static GHOST: AtomicBool = AtomicBool::new(false);
static KEEP_DELETED: AtomicBool = AtomicBool::new(false);
static KEEP_EDITS: AtomicBool = AtomicBool::new(false);
static FADE_DELETED: AtomicBool = AtomicBool::new(false);
static PROXY: Mutex<String> = Mutex::new(String::new());
static CHECK_UPDATES: AtomicBool = AtomicBool::new(true);
static STREAMER: AtomicBool = AtomicBool::new(false);
static LANGUAGE: Mutex<String> = Mutex::new(String::new());
static ENGLISH: AtomicBool = AtomicBool::new(false);
static FONT: AtomicU8 = AtomicU8::new(16);
static ACCENT: AtomicU8 = AtomicU8::new(0);
static STORIES: AtomicBool = AtomicBool::new(true);
static ARCHIVE_COLLAPSED: AtomicBool = AtomicBool::new(false);
/// Скорость голосовых в десятых долях.
static VOICE_SPEED: AtomicU8 = AtomicU8::new(10);
/// Микрофон и динамики для звонков; пусто — какие по умолчанию.
static CALL_DEVICES: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));
static FILE: OnceLock<PathBuf> = OnceLock::new();

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    #[serde(default = "yes")]
    notify: bool,
    #[serde(default = "yes")]
    flash: bool,
    #[serde(default)]
    close_to_tray: bool,
    #[serde(default)]
    ghost: bool,
    #[serde(default)]
    keep_deleted: bool,
    /// Раньше одна настройка отвечала и за удалённые, и за правки: без этого поля берётся она.
    #[serde(default)]
    keep_edits: Option<bool>,
    #[serde(default)]
    fade_deleted: bool,
    #[serde(default)]
    proxy: String,
    #[serde(default = "yes")]
    check_updates: bool,
    #[serde(default)]
    streamer: bool,
    #[serde(default)]
    language: String,
    #[serde(default)]
    english: bool,
    #[serde(default = "normal_font")]
    font_size: u8,
    #[serde(default)]
    accent: u8,
    #[serde(default = "yes")]
    stories: bool,
    #[serde(default)]
    call_mic: String,
    #[serde(default)]
    call_speaker: String,
    #[serde(default)]
    voice_speed: u8,
    #[serde(default)]
    archive_collapsed: bool,
}

fn normal_font() -> u8 {
    16
}

fn yes() -> bool {
    true
}

pub fn load(dir: &Path) {
    let file = dir.join("settings.json");
    if let Some(s) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Stored>(&b).ok()) {
        NOTIFY.store(s.notify, Ordering::Relaxed);
        FLASH.store(s.flash, Ordering::Relaxed);
        CLOSE_TO_TRAY.store(s.close_to_tray, Ordering::Relaxed);
        GHOST.store(s.ghost, Ordering::Relaxed);
        KEEP_DELETED.store(s.keep_deleted, Ordering::Relaxed);
        KEEP_EDITS.store(s.keep_edits.unwrap_or(s.keep_deleted), Ordering::Relaxed);
        FADE_DELETED.store(s.fade_deleted, Ordering::Relaxed);
        set_proxy(s.proxy);
        CHECK_UPDATES.store(s.check_updates, Ordering::Relaxed);
        STREAMER.store(s.streamer, Ordering::Relaxed);
        set_language(&s.language);
        set_english(s.english);
        set_font_size(s.font_size);
        set_accent(s.accent);
        set_stories(s.stories);
        set_call_mic(s.call_mic);
        set_call_speaker(s.call_speaker);
        set_voice_speed(s.voice_speed);
        set_archive_collapsed(s.archive_collapsed);
    }
    let _ = FILE.set(file);
}

pub fn save() {
    let Some(file) = FILE.get() else { return };
    let s = Stored { notify: notify(), flash: flash(), close_to_tray: close_to_tray(), ghost: ghost(), keep_deleted: keep_deleted(), keep_edits: Some(keep_edits()), fade_deleted: fade_deleted(), proxy: proxy(), check_updates: check_updates(), streamer: streamer(), language: language().into(), english: english(), font_size: FONT.load(Ordering::Relaxed), accent: accent(), stories: stories(), call_mic: call_mic(), call_speaker: call_speaker(), voice_speed: voice_speed(), archive_collapsed: archive_collapsed() };
    if let Ok(bytes) = serde_json::to_vec_pretty(&s) {
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = crate::atomic::write(file, bytes);
    }
}

/// Адрес SOCKS5-прокси вида `socks5://[имя:пароль@]адрес:порт`; пустой — без прокси.
pub fn proxy() -> String {
    PROXY.lock().map(|p| p.clone()).unwrap_or_default()
}
pub fn set_proxy(v: String) {
    if let Ok(mut p) = PROXY.lock() {
        *p = v;
    }
}

/// С каким прокси подключались к Telegram: новый из настроек заработает только после перезапуска.
static ACTIVE_PROXY: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn active_proxy() -> String {
    ACTIVE_PROXY.lock().map(|p| p.clone()).unwrap_or_default()
}
/// Выбран прокси (тот, с которым подключались, или новый): звонки идти через него не умеют.
pub fn proxied() -> bool {
    !active_proxy().is_empty() || !proxy().is_empty()
}
pub fn set_active_proxy(v: &str) {
    if let Ok(mut p) = ACTIVE_PROXY.lock() {
        *p = v.to_string();
    }
}

/// Приводит введённый адрес к виду для библиотеки или объясняет, что с ним не так.
pub fn parse_proxy(input: &str) -> Result<String, &'static str> {
    let format = tr("Нужен вид адрес:порт или имя:пароль@адрес:порт", "Expected host:port or user:password@host:port");
    let s = input.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if crate::mtproxy::is_link(s) {
        return crate::mtproxy::parse(s).map(|server| server.link());
    }
    let rest = s.strip_prefix("socks5://").unwrap_or(s);
    if rest.contains("://") {
        return Err(tr("Поддерживается только SOCKS5", "Only SOCKS5 is supported"));
    }
    let rest = rest.trim_end_matches('/');
    let (login, server) = match rest.rsplit_once('@') {
        Some((login, server)) => (Some(login), server),
        None => (None, rest),
    };
    if let Some(login) = login {
        // Библиотека передаёт имя и пароль как есть из адреса, поэтому особые знаки она исказит.
        let plain = |c: char| c.is_ascii_alphanumeric() || "-._~!$&'()*+,".contains(c);
        let (user, pass) = login.split_once(':').unwrap_or((login, ""));
        if user.is_empty() || !user.chars().chain(pass.chars()).all(plain) {
            return Err(tr("В имени и пароле можно только латиницу, цифры и -._~!$&'()*+,", "User and password may contain only Latin letters, digits and -._~!$&'()*+,"));
        }
    }
    let (host, port) = server.rsplit_once(':').ok_or(format)?;
    let v6 = host.starts_with('[') && host.ends_with(']');
    let host_ok = v6 || (!host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'));
    if !host_ok || port.parse::<u16>().map_or(true, |p| p == 0) {
        return Err(format);
    }
    Ok(format!("socks5://{rest}"))
}

/// Интерфейс на английском.
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}
pub fn set_english(v: bool) {
    ENGLISH.store(v, Ordering::Relaxed);
}
/// Размеры шрифта на выбор, в пикселях.
pub const FONT_SIZES: [u8; 4] = [14, 16, 18, 20];
pub fn font_size() -> f32 {
    f32::from(FONT.load(Ordering::Relaxed))
}
pub fn set_font_size(v: u8) {
    FONT.store(if FONT_SIZES.contains(&v) { v } else { 16 }, Ordering::Relaxed);
}
/// Номер цвета акцента, см. `theme::ACCENTS`.
pub fn accent() -> u8 {
    ACCENT.load(Ordering::Relaxed)
}
pub fn set_accent(v: u8) {
    ACCENT.store(v, Ordering::Relaxed);
}

/// Строка архива в списке свёрнута в узкую.
pub fn archive_collapsed() -> bool {
    ARCHIVE_COLLAPSED.load(Ordering::Relaxed)
}
pub fn set_archive_collapsed(v: bool) {
    ARCHIVE_COLLAPSED.store(v, Ordering::Relaxed);
}

pub fn voice_speed() -> u8 {
    VOICE_SPEED.load(Ordering::Relaxed)
}
pub fn set_voice_speed(tenths: u8) {
    VOICE_SPEED.store(if matches!(tenths, 15 | 20) { tenths } else { 10 }, Ordering::Relaxed);
}

/// Папка данных (там же, где настройки).
pub fn dir() -> Option<PathBuf> {
    FILE.get().and_then(|f| f.parent()).map(Path::to_path_buf)
}
/// Режим призрака: не отправлять отметки о прочтении.
pub fn ghost() -> bool {
    GHOST.load(Ordering::Relaxed)
}
pub fn set_ghost(v: bool) {
    GHOST.store(v, Ordering::Relaxed);
}
pub fn keep_deleted() -> bool {
    KEEP_DELETED.load(Ordering::Relaxed)
}
pub fn set_keep_deleted(v: bool) {
    KEEP_DELETED.store(v, Ordering::Relaxed);
}
/// Помнить прежние тексты изменённых сообщений.
pub fn keep_edits() -> bool {
    KEEP_EDITS.load(Ordering::Relaxed)
}
pub fn set_keep_edits(v: bool) {
    KEEP_EDITS.store(v, Ordering::Relaxed);
}
/// Показывать удалённые сообщения полупрозрачными.
pub fn fade_deleted() -> bool {
    FADE_DELETED.load(Ordering::Relaxed)
}
pub fn set_fade_deleted(v: bool) {
    FADE_DELETED.store(v, Ordering::Relaxed);
}
pub fn check_updates() -> bool {
    CHECK_UPDATES.load(Ordering::Relaxed)
}
pub fn set_check_updates(v: bool) {
    CHECK_UPDATES.store(v, Ordering::Relaxed);
}
/// Язык перевода сообщений.
pub fn language() -> &'static str {
    LANGUAGE.lock().map_or("ru", |l| crate::translate::known(&l))
}
pub fn set_language(v: &str) {
    if let Ok(mut l) = LANGUAGE.lock() {
        *l = v.to_string();
    }
}
/// Истории над списком чатов.
pub fn stories() -> bool {
    STORIES.load(Ordering::Relaxed)
}
pub fn set_stories(v: bool) {
    STORIES.store(v, Ordering::Relaxed);
}
pub fn call_mic() -> String {
    CALL_DEVICES.lock().map(|d| d.0.clone()).unwrap_or_default()
}
pub fn set_call_mic(v: String) {
    if let Ok(mut d) = CALL_DEVICES.lock() {
        d.0 = v;
    }
}
pub fn call_speaker() -> String {
    CALL_DEVICES.lock().map(|d| d.1.clone()).unwrap_or_default()
}
pub fn set_call_speaker(v: String) {
    if let Ok(mut d) = CALL_DEVICES.lock() {
        d.1 = v;
    }
}
/// Режим стримера, см. `privacy`.
pub fn streamer() -> bool {
    STREAMER.load(Ordering::Relaxed)
}
pub fn set_streamer(v: bool) {
    STREAMER.store(v, Ordering::Relaxed);
}
pub fn notify() -> bool {
    NOTIFY.load(Ordering::Relaxed)
}
pub fn flash() -> bool {
    FLASH.load(Ordering::Relaxed)
}
pub fn close_to_tray() -> bool {
    CLOSE_TO_TRAY.load(Ordering::Relaxed)
}
pub fn set_notify(v: bool) {
    NOTIFY.store(v, Ordering::Relaxed);
}
pub fn set_flash(v: bool) {
    FLASH.store(v, Ordering::Relaxed);
}
pub fn set_close_to_tray(v: bool) {
    CLOSE_TO_TRAY.store(v, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::parse_proxy;

    #[test]
    fn proxy_addresses() {
        assert_eq!(parse_proxy("  "), Ok(String::new()));
        assert_eq!(parse_proxy("127.0.0.1:1080"), Ok("socks5://127.0.0.1:1080".into()));
        assert_eq!(parse_proxy("socks5://bob:pw1@host.example:5678/"), Ok("socks5://bob:pw1@host.example:5678".into()));
        assert!(parse_proxy("[::1]:1080").is_ok());
        for bad in ["host", "host:0", "host:99999", "http://h:1", "bob:p@ss@h:1", "bob:p ss@h:1", "tg://proxy?server=a", "tg://socks?server=a&port=1", ":1080"] {
            assert!(parse_proxy(bad).is_err(), "{bad}");
        }
    }
}
