//! Режим стримера: окна программы не попадают в захват экрана (снимки, запись, трансляции).
//! На самом экране всё остаётся как есть.
//!
//! Раньше режим ещё подменял имена, номера, аватарки и превью. Это убрано; функции ниже
//! возвращают данные без изменений и оставлены, пока их вызовы не вычищены из окна.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::model::{Chat, ChatInfo, Msg};

/// Прятать ли данные на экране: всегда нет.
pub fn on() -> bool {
    false
}

pub fn chat_name(_hide: bool, chat: &Chat) -> String {
    chat.name.clone()
}

pub fn chat(_hide: bool, chat: &Chat) -> Chat {
    chat.clone()
}

pub fn person(_hide: bool, _id: i64, name: &str) -> String {
    name.to_string()
}

pub fn message(_hide: bool, _m: &mut Msg) {}

pub fn preview(_hide: bool, text: String) -> String {
    text
}

pub fn notification(_hide: bool, name: String, body: String) -> (String, String) {
    (name, body)
}

pub fn info(_hide: bool, info: &ChatInfo) -> ChatInfo {
    info.clone()
}

/// Окна демо-режима можно оставить видимыми для снимков.
fn wanted() -> bool {
    let demo = std::env::var_os("CIEL_DEMO").is_some() && std::env::var_os("CIEL_DEMO_CAPTURE").is_some();
    crate::settings::streamer() && !demo
}

/// Для только что созданного второго окна (приложения бота, уведомления): в режиме стримера
/// оно тоже не должно попадать в захват. Можно звать из любого потока.
pub fn cover(window: windows_sys::Win32::Foundation::HWND) {
    if wanted() {
        crate::tray::hide_from_capture(window, true);
    }
}

/// Приводит все окна программы к настройке. Зовётся при каждой отрисовке: пока окна ещё нет,
/// попытка повторится. `false` — Windows отказала.
pub fn apply_capture() -> bool {
    // 0 — ещё не выставлено, 1 — окна видны захвату, 2 — спрятаны.
    static APPLIED: AtomicU8 = AtomicU8::new(0);
    let hide = wanted();
    let want = if hide { 2 } else { 1 };
    let applied = APPLIED.load(Ordering::Relaxed);
    // Обычный запуск без режима стримера окно не трогает.
    if applied == want || (applied == 0 && !hide) {
        return true;
    }
    let done = crate::tray::set_capture_hidden(hide);
    if done {
        APPLIED.store(want, Ordering::Relaxed);
    }
    done
}
