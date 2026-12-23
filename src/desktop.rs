//! Всё, что открывает окно поверх рабочего стола: выбор файлов и браузер. В демо ничего этого
//! не происходит, иначе проверка на чужом компьютере выбрасывает системные окна на экран.

use std::{future::Future, path::PathBuf};

use gpui_kit::{App, Global, PathPromptOptions};

/// Нажали ссылку на прокси: окно программы спросит, подключать ли его.
pub struct ProxyOffer(pub crate::mtproxy::Server);
impl Global for ProxyOffer {}

/// Идёт демо без аккаунта.
pub fn demo() -> bool {
    std::env::var_os("CIEL_DEMO").is_some()
}

/// Системный выбор файлов или папки. `None`: отменили или это демо.
pub fn pick(cx: &App, options: PathPromptOptions) -> impl Future<Output = Option<Vec<PathBuf>>> + use<> {
    let asked = (!demo()).then(|| cx.prompt_for_paths(options));
    async move { asked?.await.ok()?.ok()? }
}

/// Ссылка в браузере. Ссылка на MTProxy браузеру не отдаётся: предлагаем подключить здесь.
pub fn open_url(cx: &mut App, url: &str) {
    if crate::mtproxy::is_link(url) {
        match crate::mtproxy::parse(url) {
            Ok(server) => cx.set_global(ProxyOffer(server)),
            Err(e) => eprintln!("{e}"),
        }
    } else if !demo() {
        cx.open_url(url);
    }
}

#[cfg(test)]
mod tests {
    /// Новый код не должен звать выбор файлов и браузер в обход проверки на демо.
    #[test]
    fn dialogs_and_browser_go_through_this_module() {
        fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, bad);
                } else if path.file_name().is_some_and(|n| n != "desktop.rs") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    for call in ["prompt_for_paths(", "prompt_for_new_path(", "cx.open_url("] {
                        if text.contains(call) {
                            bad.push(format!("{}: {call}", path.display()));
                        }
                    }
                }
            }
        }
        let mut bad = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bad);
        assert!(bad.is_empty(), "{bad:?}");
    }
}
