//! Настройки приложения: хранятся в `settings.json` рядом с данными.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static NOTIFY: AtomicBool = AtomicBool::new(true);
static FLASH: AtomicBool = AtomicBool::new(true);
static CLOSE_TO_TRAY: AtomicBool = AtomicBool::new(false);
static GHOST: AtomicBool = AtomicBool::new(false);
static KEEP_DELETED: AtomicBool = AtomicBool::new(false);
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
    }
    let _ = FILE.set(file);
}

pub fn save() {
    let Some(file) = FILE.get() else { return };
    let s = Stored { notify: notify(), flash: flash(), close_to_tray: close_to_tray(), ghost: ghost(), keep_deleted: keep_deleted() };
    if let Ok(bytes) = serde_json::to_vec_pretty(&s) {
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(file, bytes);
    }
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
