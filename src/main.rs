#![windows_subsystem = "windows"]
// Первым: макрос `tf!` нужен всем модулям ниже.
#[macro_use]
mod lang;
mod accounts;
mod miniapp;
mod account;
mod me;
mod atomic;
mod audio;
mod badges;
mod bots;
mod calc;
mod calls;
mod clipboard_image;
mod comments;
mod desktop;
mod emoji;
mod errors;
mod export;
mod find;
mod extras;
mod rates;
mod reactions;
mod replies;
mod seen;
mod groups;
mod history_cache;
mod icons;
mod filters;
mod privacy;
mod translate;
mod kept;
mod manage;
mod migrated;
mod mtproxy;
mod markup;
mod days;
mod model;
mod msg_search;
mod outgoing;
mod phone;
mod photo;
mod poll;
mod schedule;
mod settings;
mod shared;
mod sticker;
mod stretch;
mod sticker_check;
mod sticker_fix;
mod sticker_lottie;
mod stories;
mod stream;
mod tg;
mod tray;
mod taskbar;
mod theme;
mod ui;
mod update;
mod update_view;
mod vault;
mod video;
mod voice;
mod vp9;

use gpui_kit::*;

/// Папка данных. Демо живёт во временной, чтобы не читать и не менять настоящие настройки и фильтры.
fn data_dir() -> std::path::PathBuf {
    if std::env::var_os("CIEL_DEMO").is_some() {
        return std::env::temp_dir().join("cielgram-rs-demo-data");
    }
    std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("cielgram-rs")
}

/// Просили перезапуститься (например, после смены прокси).
pub static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Размер шрифта из настроек: от него считаются и буквы, и отступы.
pub fn apply_font(cx: &mut App) {
    gpui_kit::component::Theme::global_mut(cx).font_size = px(settings::font_size());
}

/// Шрифт интерфейса — Inter (SIL OFL, лицензия рядом с файлами). Встроен в программу;
/// не загрузился — остаётся системный.
fn embed_font(cx: &mut App) {
    macro_rules! faces {
        ($($name:literal),*) => {
            vec![$(std::borrow::Cow::Borrowed(include_bytes!(concat!("../assets/fonts/Inter-", $name, ".ttf")).as_slice())),*]
        };
    }
    if cx.text_system().add_fonts(faces!("Regular", "Italic", "Medium", "SemiBold", "Bold", "BoldItalic")).is_ok() {
        gpui_kit::component::Theme::update(cx, |theme| theme.font_family = "Inter".into());
    }
}

fn main() {
    ui::launched();
    // Настройки нужны раньше сети: режим призрака должен действовать с первого запроса.
    settings::load(&data_dir());
    extras::load(&data_dir());
    // Кэш картинок и видео зашифрован; всё, что лежит открытым (от прошлых сборок), стирается.
    // Демо берёт случайный ключ и чужое не трогает.
    if std::env::var_os("CIEL_DEMO").is_none() {
        vault::init(&data_dir());
        vault::sweep(&outgoing::temp_media());
        vault::sweep(&data_dir().join("avatars"));
        vault::sweep(&data_dir().join(accounts::PHOTO));
        history_cache::seal_old(&data_dir());
        kept::seal_old(&data_dir());
        // Аватарки и переписки других аккаунтов. Файлы входа в их папках не трогаем.
        for account in std::fs::read_dir(data_dir().join("accounts")).into_iter().flatten().flatten() {
            vault::sweep(&account.path().join("avatars"));
            vault::sweep(&account.path().join(accounts::PHOTO));
            history_cache::seal_old(&account.path());
            kept::seal_old(&account.path());
        }
    }
    vault::clear_opened();
    // Кэш переписок. В демо только по просьбе и в своей временной папке.
    // Настоящим аккаунтам папку задаёт `ui::accounts::Shell`, у каждого свою.
    if std::env::var_os("CIEL_DEMO").is_some() && std::env::var_os("CIEL_DEMO_CACHE").is_some() {
        history_cache::init(std::env::temp_dir().join("cielgram-rs-demo-cache"));
    }
    // CIEL_DEMO_LOOK=1: английский и голубой акцент в демо, на диск не пишется.
    if std::env::var_os("CIEL_DEMO").is_some() && std::env::var_os("CIEL_DEMO_LOOK").is_some() {
        settings::set_english(true);
        settings::set_accent(1);
        settings::set_font_size(18);
    }
    let accounts = if std::env::var_os("CIEL_DEMO").is_some() {
        accounts::Accounts::demo()
    } else {
        accounts::Accounts::load(data_dir())
    };
    tray::start();
    // Без набора значков кнопки компонентов (например «вниз») выходят пустыми кружками.
    gpui_kit::application().with_assets(icons::Icons).run(move |cx| {
        gpui_kit::init(cx);
        // Окно всегда тёмное: без этого при светлой теме Windows набранный текст чёрный на чёрном.
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        apply_font(cx);
        embed_font(cx);
        ui::bind_keys(cx);
        // Демо-окна открываются на втором мониторе и не забирают фокус, чтобы не мешать.
        // CIEL_ASIDE=1 — то же самое для проверки обычного запуска на выдуманной папке данных.
        let aside = std::env::var_os("CIEL_DEMO").or_else(|| std::env::var_os("CIEL_ASIDE")).and_then(|_| {
            let main = cx.primary_display()?.id();
            cx.displays().into_iter().find(|d| d.id() != main)
        });
        if aside.is_none() {
            cx.activate(true);
        }
        let bounds = match &aside {
            Some(screen) => {
                let area = screen.bounds();
                let want = size(px(1060.).min(area.size.width), px(720.).min(area.size.height));
                Bounds::centered_at(area.center(), want)
            }
            None => Bounds::centered(None, size(px(1100.), px(720.)), cx),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: aside.as_ref().map(|d| d.id()),
            // Уже этого карточки опросов, фото и кнопки ботов обрезаются по краю.
            window_min_size: Some(size(px(800.), px(480.))),
            focus: aside.is_none(),
            titlebar: Some(TitlebarOptions {
                title: Some("ciel".into()),
                // Шапки Windows нет: вместо неё кнопки-«светофор», как в macOS.
                appears_transparent: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            let view = cx.new(|cx| ui::accounts::Shell::new(accounts, window, cx));
            let asked = view.downgrade();
            // Окошки уведомлений — отдельные окна: без этого они держали бы программу после закрытия.
            let main_window = window.window_handle().window_id();
            cx.on_window_closed(move |cx, closed| {
                if closed == main_window {
                    cx.quit();
                }
            })
            .detach();
            window.on_window_should_close(cx, move |_, cx| {
                if settings::close_to_tray() {
                    tray::hide_main();
                    false
                } else if tg::unsent::count() == 0 {
                    true
                } else {
                    asked.update(cx, |view, cx| view.may_close(cx)).unwrap_or(true)
                }
            });
            view
        })
        .detach_and_log_err(cx);
    });
    tray::stop();
    tg::end_calls();
    // Открытые копии для других программ не переживают выход.
    vault::clear_opened();
    if RESTART.load(std::sync::atomic::Ordering::Relaxed) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
    }
}
