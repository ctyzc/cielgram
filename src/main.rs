#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod audio;
mod model;
mod settings;
mod tg;
mod tray;
mod theme;
mod ui;

use gpui_kit::*;

fn data_dir() -> std::path::PathBuf {
    std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("cielgram-rs")
}

fn main() {
    let handle = if std::env::var_os("CIEL_DEMO").is_some() {
        tg::demo()
    } else {
        tg::spawn(data_dir())
    };
    settings::load(&data_dir());
    tray::start();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        cx.activate(true);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.), px(720.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("ciel".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.on_window_should_close(cx, |_, _| {
                if settings::close_to_tray() {
                    tray::hide_main();
                    false
                } else {
                    true
                }
            });
            cx.new(|cx| ui::Cielgram::new(handle, window, cx))
        })
        .detach_and_log_err(cx);
    });
    tray::stop();
}
