//! Окно: вход, список чатов с поиском, лента, ответы, правка, удаление, поле ввода.

pub(crate) mod accounts;
mod account;
mod album;
mod archive;
mod beside;
mod bench;
mod kept_view;
pub use bench::launched;
mod bots;
mod call;
mod comments;
mod replies;
mod miniapp;
mod cleanup;
mod compose;
mod contacts;
mod emoji_text;
mod export;
mod extras;
mod filters;
mod forum;
mod gifs;
mod groups;
mod look;
mod mac;
mod me;
mod manage;
mod motion;
mod perf;
mod photo_viewer;
mod proxy;
mod poll;
mod post;
mod rows;
mod profile;
mod settings_view;
mod shared;
mod qr;
mod schedule;
mod search_all;
mod unread;
mod find;
mod keys;
mod select;
mod sticker_tab;
mod stories;
mod story_post;
mod ticks;
mod toast;
mod translate;
mod voice;
mod leave;
mod quote;
mod circle;

pub use compose::bind_keys;

use crate::lang::tr;
use crate::outgoing;
use crate::privacy;
use std::{cell::{Cell, RefCell}, collections::HashMap, ops::Range, path::PathBuf, rc::Rc};

use gpui_kit::{
    assets::IconName,
    base::ElementExt as _,
    prelude::FluentBuilder as _,
    component::{
        input::{Input, InputEvent, InputState},
        message_scroller::{MessageScroller, MessageScrollerState},
    },
    *,
};

use crate::{
    audio,
    sticker,
    video,
    model::{
        Chat, ChatInfo, ChatKind, Cmd, Drafts, Event, Folder, Link, MediaKind, Msg, Phase, Span, SpanKind, fit_box, fmt_date, fmt_duration,
        fmt_size, fmt_time,
    },
    theme::{self, c},
    tg,
};

/// Состояние вложений, общее с ячейками ленты.
#[derive(Default)]
struct MediaState {
    previews: HashMap<(i64, i32), PathBuf>,
    /// Неподвижные картинки анимированных стикеров.
    stills: HashMap<(i64, i32), PathBuf>,
    done: HashMap<(i64, i32), PathBuf>,
    busy: std::collections::HashSet<(i64, i32)>,
    /// Идущие скачивания: проценты. Пока запись есть, клик по вложению отменяет.
    progress: HashMap<(i64, i32), u8>,
    playback: Option<audio::Playback>,
    /// Играющий сейчас кружок: что рисовать в его пузыре.
    circle: Option<circle::Shown>,
    stickers: sticker::Stickers,
    emoji: emoji_text::Emoji,
    gifs: gifs::Gifs,
    polls: poll::Local,
    /// Кнопки ботов, на нажатие которых ещё не ответили.
    pressed: std::collections::HashSet<bots::Pressed>,
    /// Сообщения, в которых открыли спойлер.
    revealed: std::collections::HashSet<(i64, i32)>,
    /// Где в окне сейчас нарисованы фото: оттуда просмотр их открывает.
    places: Rc<RefCell<HashMap<(i64, i32), Bounds<Pixels>>>>,
}

fn open_path(path: &std::path::Path) {
    if crate::desktop::demo() {
        return;
    }
    // Файл из кэша зашифрован: другой программе отдаётся обычная копия, до выхода или следующего запуска.
    let plain;
    let path = if crate::vault::is_sealed(path) {
        let Ok(copy) = crate::vault::plain_copy(path) else { return };
        plain = copy;
        &plain
    } else {
        path
    };
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

/// Копирует файл из кэша в «Загрузки», не перезаписывая то, что там уже есть.
fn save_to_downloads(path: &std::path::Path, stem: &str) -> std::io::Result<()> {
    let dir = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads")).unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let mut to = dir.join(format!("{stem}.{ext}"));
    let mut n = 1;
    while to.exists() {
        to = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    crate::vault::export(path, &to)
}

/// Имя для сохранённого фото: то, что было у присланного файла, без пути и запретных знаков.
fn photo_stem(label: &str) -> String {
    let stem = std::path::Path::new(label).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let stem: String = stem.chars().filter(|c| !c.is_control()).map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).take(80).collect();
    if stem.trim_matches(['.', ' ']).is_empty() { "photo".into() } else { stem }
}

pub struct Cielgram {
    accounts: accounts::Bar,
    /// Меню чата в списке: чей и где открыто.
    chat_menu: Option<(i64, Point<Pixels>)>,
    emoji_open: bool,
    emoji_tab: usize,
    sticker_tab: Rc<RefCell<sticker_tab::Stickers>>,
    kept: crate::kept::Kept,
    /// Что удалили сами из этого окна: такое не сохраняется.
    own_deleted: std::collections::HashSet<(i64, i32)>,
    /// Окно с историей изменений или удалёнными сообщениями.
    kept_sheet: Option<kept_view::Sheet>,
    /// Пришедшие за этот запуск: их можно досыпать к ответу истории, старые из кэша — нет.
    live: std::collections::HashSet<(i64, i32)>,
    /// Чаты, у которых в памяти настоящая переписка (из кэша или от Telegram), а не только новое.
    loaded: std::collections::HashSet<i64>,
    /// Чаты, сверенные с Telegram за этот запуск: только их можно записывать в кэш.
    synced: std::collections::HashSet<i64>,
    /// Чат из щелчка по уведомлению, которого ещё нет в списке.
    opening: Option<i64>,
    /// Что пересылаем: (чат, сообщение). Пока задано, открыт выбор получателя.
    forwarding: Option<(i64, i32)>,
    forward_search: Entity<InputState>,
    /// Картинка из буфера, ждущая подтверждения отправки.
    key_id: Entity<InputState>,
    key_hash: Entity<InputState>,
    /// Файлы, ждущие подтверждения перед отправкой.
    staged: Vec<PathBuf>,
    proxy_input: Entity<InputState>,
    proxy_note: Option<String>,
    /// Прокси из нажатой ссылки, ждёт согласия.
    proxy_offer: Option<crate::mtproxy::Server>,
    info_open: bool,
    contacts_open: bool,
    contacts_search: Entity<InputState>,
    contacts_error: Option<String>,
    voice: Option<voice::Recording>,
    unsent_voice: Option<voice::Unsent>,
    /// Идущая отправка файлов: чат и проценты.
    uploading: Option<(i64, u8)>,
    /// Выбранная цитата и номер сообщения, из которого она.
    quote: Option<(i32, crate::model::Quote)>,
    /// Открытое поле, где выделяют часть для цитаты.
    picking: Option<quote::Picking>,
    link: Link,
    /// Просили закрыться, а отправленное ещё не ушло: спрашиваем.
    leaving: Option<leave::Leave>,
    /// Чаты, чьи сообщения ждут связи.
    waiting: std::collections::HashSet<i64>,
    /// Кружок, играющий в ленте, см. `ui/circle.rs`.
    circle: Option<circle::Playing>,
    circle_run: u64,
    groups: groups::Groups,
    manage: manage::ManageUi,
    /// Устройства, приватность и чёрный список, см. `ui/account.rs`.
    account: account::Account,
    /// Свой профиль, см. `ui/me.rs`.
    me: me::Me,
    export: export::ExportUi,
    filters: filters::FilterUi,
    bots: bots::Bots,
    call: call::CallUi,
    apps: miniapp::MiniApps,
    translations: Rc<RefCell<crate::translate::Translations>>,
    /// Состояние возможностей cielgram, см. `ui/extras.rs`.
    extra: extras::State,
    info: HashMap<i64, ChatInfo>,
    /// Общие медиа открытого профиля и меню вложения в них.
    shared: crate::shared::Shared,
    shared_menu: Option<(i32, Point<Pixels>)>,
    settings_open: bool,
    /// Открытый раздел настроек.
    settings_section: usize,
    updates: Entity<crate::update_view::Updates>,
    media: Rc<RefCell<MediaState>>,
    audio: audio::Player,
    /// Идёт таймер, двигающий полосу проигрывания.
    audio_ticking: bool,
    /// Окно просмотра видео.
    video: Option<video::Viewer>,
    video_focus: FocusHandle,
    window_keys: motion::Borrowed,
    photo_viewer: Option<photo_viewer::Viewer>,
    rows: Rc<RefCell<rows::Rows>>,
    /// Удалённые, которые ещё схлопываются в ленте.
    ghosts: Vec<Msg>,
    photo_focus: FocusHandle,
    /// Щёлкнули по фото, которого ещё нет в кэше: откроем, когда скачается.
    photo_wanted: Option<(i64, i32)>,
    /// Видео, по которому кликнули последним и которое ещё скачивается.
    video_wanted: Option<audio::Key>,
    /// Растёт с каждым запуском декодеров: по нему отсеиваются устаревшие таймеры.
    video_run: u64,
    /// Чьё видео открыто в окне.
    video_key: Option<audio::Key>,
    /// Чаты, в которых уже пришла свежая история (можно подгружать старую).
    ready: std::collections::HashSet<i64>,
    exhausted: std::collections::HashSet<i64>,
    older_pending: Option<(i64, i32)>,
    /// Лента показывает фрагмент вокруг найденного сообщения, а не хвост чата.
    detached: std::collections::HashSet<i64>,
    msg_search: Entity<InputState>,
    search_open: bool,
    searching: bool,
    results: Option<(i64, String, Vec<Msg>)>,
    /// Сообщения, найденные по всем чатам.
    hits: Option<crate::msg_search::Hits>,
    reading: unread::Reading,
    tg: tg::Handle,
    phase: Phase,
    error: Option<String>,
    chats: Vec<Chat>,
    /// Ответ поиска по Telegram и запрос, на который он пришёл.
    found: Option<(String, Vec<crate::find::Found>)>,
    /// Открытые по поиску группы и каналы, где меня нет.
    outside: std::collections::HashSet<i64>,
    /// Сообщение из открытой ссылки, к которому перейти, когда придёт переписка.
    jump_after: Option<(i64, i32)>,
    /// Какой чат был открыт, когда просили открыть другой по ссылке или приглашению.
    asked: Option<Option<i64>>,
    /// Номер переписки с собой.
    myself: Option<i64>,
    /// Где писать нельзя: вместо поля ввода кнопка звука.
    readonly: std::collections::HashSet<i64>,
    /// Вопрос по приглашению или набору стикеров.
    invite: Option<crate::find::Preview>,
    /// Где есть непрочитанные упоминания.
    mentions: std::collections::HashSet<i64>,
    /// Последнее сообщение с упоминанием: о нём сообщаем и в чате без звука.
    pinged: Option<(i64, i32)>,
    /// Чаты без звука, которых ещё нет в списке.
    quiet: std::collections::HashSet<i64>,
    avatars: HashMap<i64, PathBuf>,
    /// Имена тех, чьи аватарки стоят у комментариев.
    face_names: HashMap<i64, String>,
    /// Сообщения не из ленты, на которые в ней отвечают.
    replied: HashMap<(i64, i32), Msg>,
    replied_asked: std::collections::HashSet<(i64, i32)>,
    /// Открытое контекстное меню: сообщение и точка клика в окне.
    menu: Option<(i32, Point<Pixels>)>,
    /// Чат открытого меню и раскрыт ли в нём весь набор реакций.
    menu_chat: i64,
    menu_expanded: bool,
    /// Что можно поставить в каждом чате, где уже открывали меню.
    offers: HashMap<i64, crate::reactions::Offer>,
    folders: Vec<Folder>,
    /// 0 — все чаты, иначе номер папки + 1.
    folder: usize,
    pinned: HashMap<i64, Msg>,
    /// Кто печатает в чате и когда это началось.
    typing: HashMap<i64, std::time::Instant>,
    /// До какого сообщения собеседники прочитали наши.
    read_out: HashMap<i64, i32>,
    selected: Option<i64>,
    msgs: HashMap<i64, Vec<Msg>>,
    /// Строки текущей ленты, общие с отрисовщиком строк списка.
    shown: Rc<RefCell<Vec<Msg>>>,
    /// Выбранное сообщение (подсвечено, для него доступны действия).
    picked: Rc<Cell<Option<i32>>>,
    /// Пузырь, рядом с которым открыто меню сообщения.
    menu_bubble: Option<Bounds<Pixels>>,
    reply: Option<i32>,
    editing: Option<i32>,
    scroller: Entity<MessageScrollerState>,
    phone: Entity<InputState>,
    code: Entity<InputState>,
    password: Entity<InputState>,
    compose: Entity<InputState>,
    composer: compose::Composer,
    /// Выделенные сообщения открытого чата, общие с отрисовщиком строк.
    selection: Rc<RefCell<select::Selection>>,
    confirm_cleanup: Option<cleanup::Confirm>,
    /// Поверх переписки открыто окно: Enter не должен отправлять набранное за ним.
    covered: bool,
    forum: forum::Forum,
    /// Открытые комментарии к посту, см. `ui/comments.rs`.
    comments: comments::State,
    replies: replies::State,
    /// Недописанный текст других чатов.
    drafts: Drafts,
    search: Entity<InputState>,
    /// Счётчик смены экрана: от него зависит id анимации появления.
    screen_gen: usize,
    motion: motion::State,
    polls: poll::Polls,
    stories: stories::Stories,
    /// Отправка без звука и по расписанию, см. `ui/schedule.rs`.
    schedule: schedule::State,
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.replace('\n', " ");
    if one.chars().count() > n {
        format!("{}…", one.chars().take(n).collect::<String>())
    } else {
        one
    }
}

/// Чаты открытой папки, подходящие под поиск, в порядке списка.
fn listed_chats<'a>(chats: &'a [Chat], folders: &[Folder], folder: usize, q: &str) -> Vec<&'a Chat> {
    let own = folder.checked_sub(1).and_then(|i| folders.get(i));
    let mut listed: Vec<&Chat> = chats
        .iter()
        .filter(|ch| {
            if folder == ARCHIVE {
                return ch.archived;
            }
            match own {
                // Лежит ли архив в папке, решает сама папка.
                Some(f) => f.contains(ch),
                // Поиск по всем чатам находит и убранные в архив.
                None => !ch.archived || !q.is_empty(),
            }
        })
        .filter(|ch| {
            let name = q.trim_start_matches('@');
            q.is_empty() || ch.name.to_lowercase().contains(q) || (!name.is_empty() && ch.username.to_lowercase().contains(name))
        })
        .collect();
    // В папке свои закреплённые, остальные по времени.
    if let Some(f) = own {
        listed.sort_by_key(|ch| (f.pinned.iter().position(|id| *id == ch.id).unwrap_or(usize::MAX), std::cmp::Reverse(ch.last_date)));
    }
    listed
}

fn menu_panel() -> Div {
    div().w(px(240.)).py_1().rounded(px(theme::R_BOX)).bg(c(theme::PANEL)).border_1().border_color(c(0x2a2c33)).overflow_hidden()
}

/// Номер вкладки «Архив» (обычные папки нумеруются с нуля).
const ARCHIVE: usize = usize::MAX;

fn window_focused() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    crate::tray::own_window().is_some_and(|hwnd| unsafe { GetForegroundWindow() == hwnd })
}

/// Мигание кнопки на панели задач, если окно не в фокусе.
fn flash_if_unfocused() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let Some(hwnd) = crate::tray::own_window() else { return };
    unsafe {
        if GetForegroundWindow() == hwnd {
            return;
        }
        let info = windows_sys::Win32::UI::WindowsAndMessaging::FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 3,
            dwTimeout: 0,
        };
        FlashWindowEx(&info);
    }
}

impl Cielgram {
    pub fn new(mut tg: tg::Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cached = std::mem::take(&mut tg.cached);
        let phone = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Номер телефона, +7…", "Phone number, +7…")));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Код из Telegram", "Code from Telegram")));
        let password =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Облачный пароль", "Cloud password")).masked(true));
        let compose = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Написать сообщение…", "Write a message…")));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Поиск", "Search")));
        let key_id = cx.new(|cx| InputState::new(window, cx).placeholder(tr("api_id, например 1234567", "api_id, for example 1234567")));
        let key_hash = cx.new(|cx| InputState::new(window, cx).placeholder(tr("api_hash, длинная строка", "api_hash, a long string")));
        let forward_search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Кому переслать", "Forward to")));
        cx.subscribe_in(&forward_search, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        let proxy_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("адрес:порт или ссылка MTProxy", "host:port or an MTProxy link")));
        proxy_input.update(cx, |s, cx| s.set_value(crate::settings::proxy(), window, cx));
        cx.subscribe_in(&proxy_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.save_proxy(cx);
            }
        })
        .detach();
        let contacts_search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Поиск по контактам", "Search contacts")));
        // Список контактов отбирается по мере набора.
        cx.subscribe_in(&contacts_search, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        let msg_search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Поиск по сообщениям, Enter", "Search messages, Enter")));
        let scroller = cx.new(|cx| {
            MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom)
        });

        let on_enter = |kind: u8| {
            move |this: &mut Self,
                  _: &Entity<InputState>,
                  ev: &InputEvent,
                  window: &mut Window,
                  cx: &mut Context<Self>| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit(kind, window, cx);
                }
            }
        };
        cx.subscribe_in(&phone, window, on_enter(0)).detach();
        cx.subscribe_in(&code, window, on_enter(1)).detach();
        cx.subscribe_in(&password, window, on_enter(2)).detach();
        // Enter при открытых подсказках подставляет выбранную, а не отправляет.
        cx.subscribe_in(&compose, window, |this, _, ev: &InputEvent, window, cx| {
            let under = this.covered || this.photo_viewer.is_some() || this.stories.open();
            if matches!(ev, InputEvent::PressEnter { .. }) && !under && !this.accept_suggestion(window, cx) {
                this.submit(3, window, cx);
            }
            if matches!(ev, InputEvent::Change) {
                this.draft_typed(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&key_id, window, on_enter(4)).detach();
        cx.subscribe_in(&key_hash, window, on_enter(4)).detach();
        // Поиск фильтрует список по мере набора.
        cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_typed(window, cx);
                this.search_all_typed(window, cx);
                cx.notify();
            }
        })
        .detach();

        cx.subscribe_in(&msg_search, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.run_search(cx);
            }
        })
        .detach();
        // Вернулись в окно: пришедшее в открытый чат теперь прочитано.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.mark_seen(cx);
                if let Some(chat) = this.selected {
                    toast::dismiss(chat, cx);
                }
            } else if let Some(rec) = &mut this.voice {
                // Отпускание кнопки можем не увидеть: случайный щелчок потом не должен отправить.
                rec.held = None;
            }
        })
        .detach();
        cx.observe_global::<crate::desktop::ProxyOffer>(|this, cx| {
            this.proxy_offer = Some(cx.global::<crate::desktop::ProxyOffer>().0.clone());
            cx.notify();
        })
        .detach();
        // Esc закрывает профиль. Слушаем нажатия всего окна: в профиле фокусу быть негде.
        cx.observe_keystrokes(|this, ev, window, cx| {
            if this.stories.open() {
                this.story_key(&ev.keystroke, window, cx);
            } else if this.photo_viewer.is_some() {
                this.photo_key(&ev.keystroke, window, cx);
            } else if ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified() {
                if this.invite.take().is_some() || this.proxy_offer.take().is_some() || this.close_story_post(window, cx) || this.account.dismiss() || this.me.dismiss() || this.bots.dialog.take().is_some() {
                    cx.notify();
                } else if this.voice.is_some() {
                    this.cancel_voice(cx);
                } else if !this.schedule_escape(cx) && !this.manage_escape(window, cx) && !this.cleanup_escape(cx) && !this.close_top_layer(cx) && !this.edit_escape(window, cx) && !this.comments_escape(window, cx) && !this.archive_escape(cx) {
                    if this.info_open {
                        this.close_profile_on_esc(cx);
                    } else {
                        this.close_chat_on_esc(cx);
                    }
                }
            } else {
                this.window_shortcut(&ev.keystroke, window, cx);
            }
        })
        .detach();
        // Прокрутка к началу ленты подгружает более старые сообщения.
        cx.observe(&scroller, |this, _, cx| {
            this.check_top(cx);
            cx.notify();
        })
        .detach();

        // События из Telegram-потока.
        let rx = tg.events.clone();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                // Картинки счётчик не меняют, а приходят тысячами: ради них чаты не пересчитываем.
                let counts = !matches!(ev, Event::Avatar { .. } | Event::MediaReady { .. } | Event::EmojiReady { .. });
                let handled = this.update_in(cx, |this, window, cx| {
                    this.on_event(ev, window, cx);
                    // Окно в трее не рисуется, а счётчик на значке должен быть верным.
                    if counts {
                        crate::tray::badge(crate::badges::total(&this.chats, &this.mentions));
                    }
                });
                if handled.is_err() {
                    break;
                }
            }
        })
        .detach();
        sticker_timer(cx);
        toast::start(window, cx);
        bench::start(window, cx);
        perf::start(window, cx);
        extras::tick(cx);

        let mut this = Self {
            key_id,
            key_hash,
            staged: Vec::new(),
            proxy_input,
            proxy_note: None,
            proxy_offer: None,
            info_open: false,
            contacts_open: false,
            contacts_search,
            contacts_error: None,
            voice: None,
            unsent_voice: None,
            uploading: None,
            quote: None,
            picking: None,
            link: Link::Online,
            leaving: None,
            waiting: Default::default(),
            circle: None,
            circle_run: 0,
            groups: groups::Groups::new(window, cx),
            manage: manage::ManageUi::new(window, cx),
            account: account::Account::new(window, cx),
            me: me::Me::new(window, cx),
            export: export::ExportUi::new(window, cx),
            filters: filters::FilterUi::new(window, cx),
            bots: Default::default(),
            call: Default::default(),
            apps: Default::default(),
            translations: Default::default(),
            extra: Default::default(),
            info: HashMap::new(),
            shared: Default::default(),
            shared_menu: None,
            settings_open: std::env::var_os("CIEL_DEMO_SETTINGS").is_some(),
            settings_section: 0,
            updates: cx.new(crate::update_view::Updates::new),
            media: Rc::new(RefCell::new(MediaState::default())),
            audio: Default::default(),
            audio_ticking: false,
            video: None,
            video_focus: cx.focus_handle(),
            window_keys: Default::default(),
            photo_viewer: None,
            rows: Default::default(),
            ghosts: Vec::new(),
            photo_focus: cx.focus_handle(),
            photo_wanted: None,
            video_wanted: None,
            video_run: 0,
            video_key: None,
            ready: Default::default(),
            exhausted: Default::default(),
            older_pending: None,
            detached: Default::default(),
            msg_search,
            forward_search,
            forwarding: None,
            chat_menu: None,
            emoji_open: false,
            emoji_tab: 0,
            sticker_tab: Default::default(),
            kept: crate::kept::Kept::new(crate::accounts::current_dir()),
            accounts: Default::default(),
            own_deleted: Default::default(),
            kept_sheet: None,
            live: Default::default(),
            loaded: Default::default(),
            synced: Default::default(),
            opening: None,
            search_open: false,
            searching: false,
            results: None,
            hits: None,
            reading: Default::default(),
            tg,
            phase: Phase::Connecting,
            error: None,
            chats: Vec::new(),
            found: None,
            outside: Default::default(),
            jump_after: None,
            asked: None,
            myself: None,
            readonly: Default::default(),
            invite: None,
            mentions: Default::default(),
            pinged: None,
            quiet: Default::default(),
            avatars: HashMap::new(),
            face_names: HashMap::new(),
            replied: HashMap::new(),
            replied_asked: Default::default(),
            menu: None,
            menu_chat: 0,
            menu_expanded: false,
            offers: HashMap::new(),
            folders: Vec::new(),
            folder: 0,
            pinned: HashMap::new(),
            typing: HashMap::new(),
            read_out: HashMap::new(),
            selected: None,
            msgs: HashMap::new(),
            shown: Rc::new(RefCell::new(Vec::new())),
            picked: Rc::new(Cell::new(None)),
            menu_bubble: None,
            reply: None,
            editing: None,
            scroller,
            phone,
            code,
            password,
            compose,
            composer: compose::Composer::new(window, cx),
            selection: Default::default(),
            confirm_cleanup: None,
            covered: false,
            forum: Default::default(),
            comments: Default::default(),
            replies: Default::default(),
            drafts: Drafts::default(),
            search,
            screen_gen: 0,
            motion: Default::default(),
            polls: Default::default(),
            stories: stories::Stories::new(window, cx),
            schedule: Default::default(),
        };
        for event in cached {
            this.on_event(event, window, cx);
        }
        // Первый кадр показывается целиком, без проявления из пустоты.
        this.screen_gen = 0;
        this
    }

    fn submit(&mut self, kind: u8, window: &mut Window, cx: &mut Context<Self>) {
        let take = |s: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>| {
            let v = s.read(cx).value().to_string();
            s.update(cx, |s, cx| s.set_value("", window, cx));
            v
        };
        self.error = None;
        match kind {
            0 => {
                let v = take(&self.phone, window, cx);
                let _ = self.tg.cmds.send(Cmd::Phone(v));
            }
            1 => {
                let v = take(&self.code, window, cx);
                let _ = self.tg.cmds.send(Cmd::Code(v));
            }
            2 => {
                let v = take(&self.password, window, cx);
                let _ = self.tg.cmds.send(Cmd::Password(v));
            }
            4 => {
                let id = take(&self.key_id, window, cx);
                let hash = take(&self.key_hash, window, cx);
                let _ = self.tg.cmds.send(Cmd::Keys { id, hash });
            }
            // Есть файлы в очереди: Enter отправляет их, текст становится подписью.
            _ if !self.staged.is_empty() && self.editing.is_none() => self.send_staged(window, cx),
            _ => {
                let text = take(&self.compose, window, cx);
                if let (Some(chat), false) = (self.selected, text.trim().is_empty()) {
                    if let Some(id) = self.editing {
                        let _ = self.tg.cmds.send(Cmd::Edit { chat, id, text });
                        self.end_edit(window, cx);
                    } else {
                        let reply_to = self.take_reply();
                        let quote = self.take_quote(reply_to);
                        let _ = self.dispatch(Cmd::Send { chat, text, reply_to, quote });
                        // Отправленное больше не черновик и на других устройствах.
                        if !self.threaded(chat) {
                            self.sync_draft(chat, "");
                        }
                    }
                    self.picked.set(None);
                }
            }
        }
        cx.notify();
    }

    fn on_event(&mut self, ev: Event, window: &mut Window, cx: &mut Context<Self>) {
        let replies_may_change = matches!(ev, Event::History { .. } | Event::New(_) | Event::Edited(_) | Event::Comments(_));
        match ev {
            Event::Replied { chat, msgs } => {
                for m in msgs {
                    self.replied.insert((chat, m.id), m);
                }
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::Face { id, name } => {
                self.face_names.insert(id, name);
            }
            Event::Stories(reply) => self.story_event(reply, window, cx),
            Event::Phase(p) => {
                // Новый QR-код на том же экране не повторяет появление.
                if std::mem::discriminant(&self.phase) != std::mem::discriminant(&p) {
                    self.screen_gen += 1;
                }
                // Пустое имя: это ещё только список из кэша, вход не подтверждён.
                if let Phase::Ready { me } = &p {
                    if !me.is_empty() {
                        cx.emit(accounts::Action::SignedIn(me.clone()));
                    }
                }
                self.phase = p;
                self.error = None;
            }
            Event::Waiting { chat, on } => {
                if on {
                    self.waiting.insert(chat);
                } else {
                    self.waiting.remove(&chat);
                }
            }
            Event::Resync(chat) => self.reload_open(chat),
            Event::Net(link) => {
                // После обрыва открытая переписка дочитывается заново.
                if std::mem::replace(&mut self.link, link) == Link::Updating && link == Link::Online {
                    if let Some(chat) = self.selected {
                        self.reload_open(chat);
                    }
                    if self.error.as_deref().is_some_and(crate::errors::stale_offline) {
                        self.error = None;
                    }
                }
            }
            Event::Uploading { chat, percent } => self.uploading = percent.map(|p| (chat, p)),
            Event::VoiceFailed { chat, voice, reply_to, error } => {
                self.error = Some(tf!("Не отправлено: {error}", "Not sent: {error}"));
                self.unsent_voice = Some(voice::Unsent { chat, reply_to, voice });
            }
            Event::SignedOut => cx.emit(accounts::Action::SignedOut),
            Event::SendFailed { chat, text, reply_to, edit, error } => {
                self.error = Some(tf!("Не отправлено: {error}", "Not sent: {error}"));
                if !text.is_empty() && !self.failed_elsewhere(chat, &text, reply_to, edit) {
                    if self.selected == Some(chat) {
                        // Неудачная правка не должна склеиваться с черновиком.
                        let typed = if edit.is_some() && self.editing.is_none() {
                            self.keep_draft(cx);
                            String::new()
                        } else {
                            self.compose.read(cx).value().to_string()
                        };
                        let back = if typed.is_empty() { text } else { format!("{text} {typed}") };
                        self.compose.update(cx, |s, cx| s.set_value(back, window, cx));
                        self.reply = reply_to.filter(|r| Some(*r) != self.topic_root());
                        self.editing = edit;
                    } else if edit.is_none() {
                        let typed = self.drafts.get(chat);
                        let back = if typed.is_empty() { text } else { format!("{text} {typed}") };
                        self.drafts.save(chat, &back);
                    }
                }
            }
            Event::DownloadFailed { chat, id, error } => {
                {
                    let mut st = self.media.borrow_mut();
                    st.busy.remove(&(chat, id));
                    st.progress.remove(&(chat, id));
                }
                if self.video_wanted == Some((chat, id)) {
                    self.video_wanted = None;
                }
                if self.video_key == Some((chat, id)) && self.video.as_ref().is_some_and(|v| v.pending()) {
                    self.close_video(cx);
                }
                self.audio.forget((chat, id));
                self.sync_audio(cx);
                self.error = Some(tf!("Не скачалось: {error}", "Download failed: {error}"));
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::Error(e) => {
                // Иначе подгрузка старых сообщений не повторится.
                self.older_pending = None;
                self.searching = false;
                self.accounts.failed(&e);
                self.error = Some(e);
            }
            Event::Group(reply) => self.group_event(reply, window, cx),
            Event::Mentions { chat, list } => self.set_mentions(chat, list, cx),
            Event::Cleared { chat } => self.history_cleared(chat, cx),
            Event::ChatGone { chat } => self.chat_gone(chat, cx),
            Event::Manage { chat, reply } => self.manage_event(chat, reply, window, cx),
            Event::Me(reply) => self.me_event(reply, window, cx),
            Event::Account(reply) => {
                self.account.state.apply(reply);
                cx.notify();
            }
            Event::Shared(reply) => {
                self.shared.accept(reply);
                cx.notify();
            }
            Event::Export(reply) => self.export_event(reply, cx),
            Event::Poll(reply) => self.poll_event(reply, cx),
            Event::Scheduled(reply) => self.schedule_event(reply, window, cx),
            Event::Bot(reply) => self.bot_reply(reply, window, cx),
            Event::Comments(reply) => self.comments_event(reply, window, cx),
            Event::Call(view) => self.call_event(view, cx),
            Event::Translated { chat, id, result } => self.translated(chat, id, result, cx),
            Event::TextTranslated { ticket, result } => self.draft_translated(ticket, result, cx),
            Event::Seen { chat, seen } => self.seen_changed(chat, seen, cx),
            Event::Info { chat, info } => {
                self.info.insert(chat, info);
                cx.notify();
            }
            Event::MediaReady { chat, id, path } => {
                self.media.borrow_mut().previews.insert((chat, id), path);
                if self.selected == Some(chat) {
                    self.remeasure_message(id, cx);
                }
            }
            Event::EmojiReady { id, path } => {
                if self.media.borrow_mut().emoji.files.insert(id, path.clone()) != Some(path) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::StickerLists { recent, sets } => {
                let mut st = self.sticker_tab.borrow_mut();
                (st.recent, st.sets) = (recent, sets);
                cx.notify();
            }
            Event::StickerSet { set, stickers } => {
                self.sticker_tab.borrow_mut().loaded.insert(set, stickers);
                cx.notify();
            }
            Event::StickerThumb { id, path } => {
                self.sticker_tab.borrow_mut().thumbs.insert(id, path);
                cx.notify();
            }
            Event::StillReady { chat, id, path } => {
                self.media.borrow_mut().stills.insert((chat, id), path);
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::GifReady { chat, id, path } => {
                let fresh = {
                    let mut st = self.media.borrow_mut();
                    // Файл уже есть: клик открывает просмотр без скачивания.
                    st.done.insert((chat, id), path.clone());
                    st.gifs.add((chat, id), path)
                };
                if fresh && self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::Progress { chat, id, percent } => {
                {
                    let mut st = self.media.borrow_mut();
                    // Опоздавшее после отмены сообщение о процентах не оживляет загрузку.
                    if st.busy.contains(&(chat, id)) {
                        st.progress.insert((chat, id), percent);
                    }
                }
                if self.selected == Some(chat) {
                    self.remeasure_message(id, cx);
                }
            }
            Event::Downloaded { chat, id, path } => {
                {
                    let mut st = self.media.borrow_mut();
                    st.busy.remove(&(chat, id));
                    st.progress.remove(&(chat, id));
                    st.done.insert((chat, id), path.clone());
                }
                // Голосовые и аудио не открываем внешним плеером: они играют в окне.
                if self.audio.is_wanted((chat, id)) {
                    self.play_file((chat, id), path, cx);
                } else if self.video_key == Some((chat, id)) && self.video.as_ref().is_some_and(|v| v.pending()) {
                    // Файл нашёлся целиком: окно уже ждёт его.
                    if let Some(v) = &mut self.video {
                        v.path = path;
                    }
                    self.play_video(std::time::Duration::ZERO, cx);
                } else if self.video_wanted == Some((chat, id)) {
                    self.open_video((chat, id), path, window, cx);
                } else if self.media_info((chat, id)).is_some_and(|i| i.kind == MediaKind::Photo) {
                    // Фото открывается только в своём окне, и только если его всё ещё ждут.
                    if self.photo_wanted.take_if(|k| *k == (chat, id)).is_some() && self.selected == Some(chat) {
                        self.open_photo(chat, id, window, cx);
                    }
                } else if !self.is_audio((chat, id)) && !self.is_video((chat, id)) {
                    open_path(&path);
                }
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::Streaming { chat, id, stream } => {
                match self.video.as_mut().filter(|v| v.pending() && self.video_key == Some((chat, id))) {
                    Some(v) => {
                        v.path = stream.path.clone();
                        v.stream = Some(stream);
                        self.play_video(std::time::Duration::ZERO, cx);
                    }
                    // Окно уже закрыли: качать незачем.
                    None => stream.close(),
                }
            }
            Event::StreamDone { chat, id, stream } => {
                self.media.borrow_mut().done.insert((chat, id), stream.path.clone());
                let mine = self.video.as_ref().is_some_and(|v| v.stream.as_ref().is_some_and(|s| std::sync::Arc::ptr_eq(s, &stream)));
                if stream.save.load(std::sync::atomic::Ordering::Relaxed) {
                    match save_to_downloads(&stream.path, "video") {
                        Ok(()) => {
                            if let Some(v) = self.video.as_mut().filter(|_| mine) {
                                v.saved = true;
                            }
                        }
                        Err(e) => self.error = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}")),
                    }
                }
                if mine && self.video.as_ref().is_some_and(|v| v.unsupported) {
                    self.close_video(cx);
                    open_path(&stream.path);
                }
                cx.notify();
            }
            Event::SearchResults { chat, query, msgs } => {
                self.searching = false;
                if self.selected == Some(chat) && self.search_open {
                    self.results = Some((chat, query, msgs));
                    cx.notify();
                }
            }
            Event::Topics { chat, list } => {
                self.set_topics(chat, list);
                cx.notify();
            }
            Event::TopicHistory { chat, topic, msgs, older } => {
                // Ответ по теме, из которой уже ушли, не показываем.
                if self.open_topic(chat) == Some(topic) {
                    self.on_event(Event::History { chat, msgs, older }, window, cx);
                }
            }
            Event::Around { chat, mut msgs, target } => {
                self.reading.release(chat);
                // Куски всей переписки группы в окне комментариев не показываются.
                if self.comments.on(chat) {
                    return;
                }
                if self.is_forum(chat) {
                    msgs.retain(|m| self.topic_shows(m));
                    if !msgs.iter().any(|m| m.id == target) {
                        self.error = Some(tr("Это сообщение в другой теме", "This message is in another topic").into());
                        cx.notify();
                        return;
                    }
                }
                self.msgs.insert(chat, msgs);
                self.restore(chat, false);
                self.detached.insert(chat);
                self.ready.insert(chat);
                self.results = None;
                self.search_open = false;
                self.apply_read(chat);
                if self.selected == Some(chat) {
                    self.refresh_list(false, true, cx);
                    let ix = self.msgs.get(&chat).and_then(|l| l.iter().position(|m| m.id == target));
                    if let Some(ix) = ix {
                        self.picked.set(Some(target));
                        self.scroller.update(cx, |s, cx| {
                            s.scroll_to_item(ix, cx);
                        });
                    }
                }
                cx.notify();
            }
            Event::Typing { chat, on } => {
                if on {
                    self.typing.insert(chat, std::time::Instant::now());
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(6)).await;
                        this.update(cx, |_, cx| cx.notify()).ok();
                    })
                    .detach();
                } else {
                    self.typing.remove(&chat);
                }
                cx.notify();
            }
            Event::ReadOutbox { chat, max_id } => {
                let e = self.read_out.entry(chat).or_insert(0);
                *e = (*e).max(max_id);
                self.apply_read(chat);
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::Reacted(m) => self.set_reactions(m.chat_id, m.id, m.reactions, false, cx),
            Event::Reactions { chat, id, list, min } => self.set_reactions(chat, id, list, min, cx),
            Event::ReactionsFor { chat, offer } => {
                self.offers.insert(chat, offer);
                cx.notify();
            }
            Event::PinnedChat { chat, on } => crate::model::set_pinned(&mut self.chats, chat, on),
            Event::PinOrder { order, archived } => crate::model::pin_order(&mut self.chats, &order, archived),
            Event::Open { found, msg } => {
                let id = found.chat.id;
                self.add_found(*found);
                // Ответ мог опоздать: пока его ждали, ушли в другой чат или открыли окно.
                let busy = self.covered || self.covered_by_window() || self.photo_viewer.is_some() || self.stories.open() || self.voice.is_some();
                if !find::answer_wanted(self.asked.take(), self.selected, busy) {
                    return;
                }
                self.contacts_open = false;
                self.jump_after = msg.map(|msg| (id, msg));
                self.open_chat(id, window, cx);
                // Переписка уже свежая: новая история не придёт, переходим сразу.
                self.finish_jump(id, cx);
            }
            Event::Replies(reply) => self.replies_event(reply, window, cx),
            Event::SearchedAll { query, result } => {
                if let Some(hits) = &mut self.hits {
                    hits.take(&query, result);
                }
            }
            Event::Found { query, list } => {
                if crate::find::query(&self.search.read(cx).value()) == Some(query.clone()) {
                    self.found = Some((query, list));
                }
            }
            Event::Myself(id) => self.myself = Some(id),
            Event::Drafts(list) => {
                for (chat, text) in list {
                    let open = self.selected == Some(chat) && !self.threaded(chat);
                    if open && self.editing.is_none() {
                        let typed = self.compose.read(cx).value().to_string();
                        if let Some(text) = self.drafts.remote(chat, &text, &typed) {
                            self.compose.update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                    } else {
                        let kept = self.drafts.get(chat).to_string();
                        self.drafts.remote(chat, &text, &kept);
                    }
                }
                cx.notify();
            }
            Event::Invite(preview) => self.invite = Some(*preview),
            // Вкладка стикеров спросит список наборов заново.
            Event::StickersAdded(_) => self.sticker_tab.borrow_mut().reopen(),
            Event::Mentioned(list) => {
                // В режиме призрака отметки не уходят, и сервер вернёт уже увиденное: так и должно быть.
                self.mentions = list.into_iter().collect();
            }
            Event::Mention { chat, id } => {
                self.pinged = Some((chat, id));
                if self.is_forum(chat) && self.selected == Some(chat) && window_focused() {
                    self.see_mentions(chat, true);
                } else {
                    self.mentions.insert(chat);
                }
            }
            Event::ReadOnly(list) => {
                // Группы открытого обсуждения в списке чатов нет: её запрет сохраняем.
                let thread = self.comments.thread.as_ref().map(|t| t.chat).filter(|c| self.readonly.contains(c));
                self.readonly = list.into_iter().chain(thread).collect();
            }
            Event::Joined { chat } => {
                self.outside.remove(&chat);
            }
            Event::Folders(f) => {
                self.folders = f;
                if self.folder != ARCHIVE {
                    self.folder = self.folder.min(self.folders.len());
                }
            }
            Event::Pinned { chat, msg } => match msg {
                Some(m) => {
                    self.pinned.insert(chat, m);
                }
                None => {
                    self.pinned.remove(&chat);
                }
            },
            Event::Avatar { chat, path } => {
                self.avatars.insert(chat, path);
            }
            Event::Chats(chats) => {
                for ch in &chats {
                    let e = self.read_out.entry(ch.id).or_insert(0);
                    *e = (*e).max(ch.read_outbox);
                }
                // Открытая пустая переписка с контактом переживает перечитывание списка.
                let blank = self.selected.filter(|id| !chats.iter().any(|c| c.id == *id));
                let blank = blank.and_then(|id| self.chats.iter().find(|c| c.id == id && c.last_date == 0).cloned());
                self.chats = chats;
                self.chats.extend(blank);
                if let Some(chat) = self.opening.filter(|id| self.chats.iter().any(|c| c.id == *id)) {
                    self.opening = None;
                    if !self.busy() && self.selected.is_none() {
                        self.open_chat(chat, window, cx);
                    }
                }
                let ids: Vec<i64> = self.read_out.keys().copied().collect();
                for id in ids {
                    self.apply_read(id);
                }
                self.manage_demo(window, cx);
                // Для проверки окна без аккаунта: CIEL_DEMO_OPEN=1 открывает первый чат и выбирает сообщение.
                if std::env::var_os("CIEL_DEMO_OPEN").is_some() && self.selected.is_none() {
                    if let Some(id) = self.chats.first().map(|c| c.id) {
                        self.open_chat(id, window, cx);
                        // CIEL_DEMO_DRAFT=1: набрать текст, уйти в другой чат и вернуться.
                        if std::env::var_os("CIEL_DEMO_DRAFT").is_some() {
                            self.compose.update(cx, |s, cx| s.set_value("Не забыть купить молоко", window, cx));
                            if let Some(other) = self.chats.get(1).map(|c| c.id) {
                                self.open_chat(other, window, cx);
                                self.open_chat(id, window, cx);
                            }
                        }
                        self.picked.set(Some(27));
                        if std::env::var_os("CIEL_DEMO_INFO").is_some() {
                            self.info_open = true;
                            let _ = self.tg.cmds.send(Cmd::Info { chat: id });
                        }
                        if std::env::var_os("CIEL_DEMO_MENU").is_some() {
                            // CIEL_DEMO_EDGE=1: у нижнего правого угла, чтобы проверить, что меню остаётся в окне.
                            let at = if std::env::var_os("CIEL_DEMO_EDGE").is_some() { point(px(1030.), px(690.)) } else { point(px(520.), px(260.)) };
                            self.open_menu(28, at, cx);
                        }
                    }
                }
            }
            Event::History { chat, msgs, older } => {
                // Это переписка всей группы, а открыта одна ветка комментариев.
                if self.comments.on(chat) {
                    return;
                }
                if older {
                    let n = msgs.len();
                    self.older_pending = None;
                    if n == 0 {
                        self.exhausted.insert(chat);
                    } else {
                        let list = self.msgs.entry(chat).or_default();
                        let mut all = msgs;
                        all.append(list);
                        *list = all;
                        let tail = !self.detached.contains(&chat);
                        let had = list.len();
                        self.restore(chat, tail);
                        let n = n + self.msgs.get(&chat).map_or(0, |l| l.len() - had);
                        self.apply_read(chat);
                        if self.selected == Some(chat) {
                            *self.shown.borrow_mut() = self.msgs.get(&chat).cloned().unwrap_or_default();
                            self.scroller.update(cx, |s, cx| {
                                s.prepend(n, cx);
                            });
                        }
                    }
                } else {
                    let mut msgs = msgs;
                    let before = self.msgs.get(&chat).cloned().unwrap_or_default();
                    self.note_missed(chat, &before, &msgs);
                    if self.keep_place(chat, &msgs, cx) {
                        return;
                    }
                    // Пока человек читает выше, уже подгруженное старое остаётся на месте.
                    if self.selected == Some(chat) && self.scroller.read(cx).is_scrolled_up() {
                        if let Some(at) = msgs.first().and_then(|first| before.iter().position(|m| m.id == first.id)) {
                            msgs.splice(0..0, before[..at].iter().cloned());
                        }
                    }
                    // Пока шёл запрос, могли прийти сообщения новее ответа: не выбрасываем их.
                    if !self.detached.contains(&chat) {
                        if let (Some(last), Some(old)) = (msgs.last().map(|m| m.id), self.msgs.get(&chat)) {
                            msgs.extend(old.iter().filter(|m| m.id > last && !m.deleted && self.live.contains(&(chat, m.id))).cloned());
                        }
                    }
                    self.msgs.insert(chat, msgs);
                    self.restore(chat, true);
                    self.ready.insert(chat);
                    self.exhausted.remove(&chat);
                    self.detached.remove(&chat);
                    self.older_pending = None;
                    self.apply_read(chat);
                    self.loaded.insert(chat);
                    self.synced.insert(chat);
                    self.remember(chat);
                    if self.selected == Some(chat) {
                        self.show_fresh(cx);
                        self.show_unread(chat, cx);
                        self.finish_jump(chat, cx);
                        if std::env::var_os("CIEL_DEMO_MEDIA").is_some() {
                            self.scroller.update(cx, |s, cx| {
                                s.scroll_to_item(13, cx);
                            });
                        }
                        if std::env::var_os("CIEL_DEMO_KEPT").is_some() {
                            crate::settings::set_keep_deleted(true);
                            crate::settings::set_keep_edits(true);
                            if let Some(l) = self.msgs.get_mut(&chat) {
                                for m in l.iter_mut() {
                                    m.deleted = m.id == 28;
                                    if m.id == 29 {
                                        m.history = vec!["Первый вариант этого сообщения".into()];
                                        m.history_at = vec![m.date + 60];
                                        m.edited = true;
                                    }
                                    if m.deleted || !m.history.is_empty() {
                                        self.kept.put(m);
                                    }
                                }
                            }
                            self.refresh_list(true, true, cx);
                        }
                        if std::env::var_os("CIEL_DEMO_FAIL").is_some() {
                            self.error = Some("Не отправлено: нет соединения с Telegram".into());
                            self.compose.update(cx, |s, cx| s.set_value("Это сообщение не ушло", window, cx));
                        }
                        if std::env::var_os("CIEL_DEMO_ALBUM").is_some() {
                            self.scroller.update(cx, |s, cx| {
                                s.scroll_to_item(26, cx);
                            });
                        }
                        // CIEL_DEMO_GIF=1: открыть демо-ролик как GIF (должен крутиться по кругу).
                        if std::env::var_os("CIEL_DEMO_GIF").is_some() && self.video.is_none() {
                            if let Some(m) = self.msgs.get_mut(&chat).and_then(|l| l.iter_mut().find(|m| m.id == 14)) {
                                if let Some(mi) = &mut m.media {
                                    mi.animated = true;
                                }
                            }
                            self.media_click(chat, 14, window, cx);
                        }
                        // CIEL_DEMO_AUTOGIF=1: показать GIF, который играет в ленте.
                        if std::env::var_os("CIEL_DEMO_AUTOGIF").is_some() {
                            self.scroller.update(cx, |s, cx| {
                                s.scroll_to_item(13, cx);
                            });
                        }
                        if std::env::var_os("CIEL_DEMO_DOWNLOAD").is_some() {
                            self.media.borrow_mut().busy.insert((chat, 9));
                            let _ = self.tg.cmds.send(Cmd::Download { chat, id: 9 });
                            self.scroller.update(cx, |s, cx| {
                                s.scroll_to_item(8, cx);
                            });
                        }
                        if std::env::var_os("CIEL_DEMO_EMOJI").is_some() {
                            self.emoji_open = true;
                            self.compose.update(cx, |s, cx| {
                                s.set_value("Привет ", window, cx);
                                s.insert("😀", window, cx);
                            });
                        }
                        // CIEL_DEMO_EXPORT=номер чата: окно экспорта.
                        if let Some(id) = std::env::var("CIEL_DEMO_EXPORT").ok().and_then(|v| v.parse().ok()) {
                            self.open_export(id, cx);
                        }
                        if std::env::var_os("CIEL_DEMO_CHATMENU").is_some() {
                            self.chat_menu = Some((3, point(px(200.), px(250.))));
                        }
                        if std::env::var_os("CIEL_DEMO_FORWARD").is_some() {
                            self.forwarding = Some((chat, 29));
                            self.forward_search.update(cx, |s, cx| s.focus(window, cx));
                        }
                        if std::env::var_os("CIEL_DEMO_PASTE").is_some() {
                            self.stage(demo_paste().into_iter().collect(), cx);
                        }
                        // CIEL_DEMO_FILES=1: несколько файлов в очереди на отправку.
                        if std::env::var_os("CIEL_DEMO_FILES").is_some() && self.staged.is_empty() {
                            let mut paths: Vec<PathBuf> = demo_paste().into_iter().collect();
                            for name in ["ciel-demo-отчёт за декабрь.pdf", "ciel-demo-архив.zip"] {
                                let p = std::env::temp_dir().join(name);
                                if std::fs::write(&p, b"demo").is_ok() {
                                    paths.push(p);
                                }
                            }
                            self.stage(paths, cx);
                        }
                        if std::env::var_os("CIEL_DEMO_JUMP").is_some() {
                            self.jump_to(5, cx);
                        }
                        if std::env::var_os("CIEL_DEMO_AUDIO").is_some() && !self.audio_ticking {
                            self.scroller.update(cx, |s, cx| {
                                s.scroll_to_item(8, cx);
                            });
                            self.audio_click((chat, 10), cx);
                        }
                        if std::env::var_os("CIEL_DEMO_SEARCH").is_some() && !self.search_open {
                            self.search_open = true;
                            let _ = self.tg.cmds.send(Cmd::Search { chat, query: "сообщение 2".into() });
                        }
                    }
                }
            }
            Event::Muted(list) => {
                for (chat, muted) in list {
                    match self.chats.iter_mut().find(|c| c.id == chat) {
                        Some(c) => c.muted = muted,
                        // Чата в списке ещё нет: запоминаем до его первого сообщения.
                        None if muted => {
                            self.quiet.insert(chat);
                        }
                        None => {
                            self.quiet.remove(&chat);
                        }
                    }
                }
            }
            Event::ChatFlags { chat, muted, archived, unread_mark } => {
                if let Some(ch) = self.chats.iter_mut().find(|c| c.id == chat) {
                    ch.muted = muted.unwrap_or(ch.muted);
                    ch.unread_mark = unread_mark.unwrap_or(ch.unread_mark);
                }
                if let Some(on) = archived {
                    crate::model::set_archived(&mut self.chats, chat, on);
                }
                self.leave_empty_archive();
            }
            Event::Archived(list) => {
                for (chat, on) in list {
                    crate::model::set_archived(&mut self.chats, chat, on);
                }
                self.leave_empty_archive();
            }
            Event::Preview { chat, top, text, date } => {
                // Пока спрашивали, могло прийти новое сообщение: его не затираем.
                let newer = self.msgs.get(&chat).is_some_and(|l| l.iter().any(|m| m.id > top && !m.deleted && self.live.contains(&(chat, m.id))));
                if !newer {
                    crate::model::set_preview(&mut self.chats, chat, top, &text, date);
                }
            }
            Event::ReadMarks(list) => self.reading.marks(list),
            Event::UnreadAt { chat, msgs, mark, end } => self.on_unread_at(chat, msgs, mark, end, cx),
            Event::Newer { chat, after, msgs, end } => self.on_newer(chat, after, msgs, end, cx),
            Event::ReadInbox { chat, unread, max } => {
                self.reading.server(chat, unread, max);
                // Прочитано всё (хоть бы и на телефоне): значка @ тоже нет.
                if unread == 0 {
                    self.mentions.remove(&chat);
                    // Прочитано на другом устройстве: окошко больше не нужно.
                    toast::dismiss(chat, cx);
                }
                if let Some(ch) = self.chats.iter_mut().find(|c| c.id == chat) {
                    ch.unread = unread;
                }
            }
            Event::New(mut m) => {
                // Сообщения идут — связь вернулась, старая жалоба на неё не нужна.
                if self.error.as_deref().is_some_and(crate::errors::stale_offline) {
                    self.error = None;
                }
                self.tidy_comment(&mut m);
                let chat = m.chat_id;
                self.live.insert((chat, m.id));
                // Спрашиваем до `bump_chat`: он сам отмечает сообщение учтённым.
                let listed = crate::model::already_listed(&self.chats, chat, m.id);
                // Один и тот же ответ может прийти дважды: счётчик растёт только на новом.
                if !self.msgs.get(&chat).is_some_and(|l| l.iter().any(|x| x.id == m.id)) {
                    let text = crate::tg::preview_text(&m);
                    // Обычный чат читается тем, что побывало на экране; форум — целиком, как раньше.
                    let seen = self.is_forum(chat) && self.selected == Some(chat) && window_focused() && self.topic_shows(&m);
                    crate::model::bump_chat(&mut self.chats, chat, m.id, &text, m.date, m.outgoing, seen);
                }
                let muted = self.chats.iter().find(|c| c.id == chat).map_or_else(|| self.quiet.contains(&chat), |c| c.muted) && self.pinged != Some((chat, m.id));
                // Скрытое фильтром не должно напоминать о себе.
                let filtered = !m.outgoing && self.filters.list.borrow().matches(chat, &m.text);
                if !m.outgoing {
                    if (listed || muted || filtered) && !window_focused() {
                        // Чат без звука или сообщение уже учтено: ни мигания, ни уведомления.
                    } else if !window_focused() {
                        if crate::settings::flash() {
                            flash_if_unfocused();
                        }
                        let name = self.chats.iter().find(|c| c.id == chat).map(|c| c.name.clone()).unwrap_or_default();
                        let sender = self.chats.iter().any(|c| c.id == chat && c.kind == ChatKind::Group).then(|| m.sender.clone()).filter(|s| !s.is_empty() && !privacy::on());
                        let line = m.line();
                        let body = if line.is_empty() { tr("Вложение", "Attachment").to_string() } else { short(&line, 120) };
                        if crate::settings::notify() {
                            let (name, body) = privacy::notification(privacy::on(), name, body);
                            crate::tray::notify_from(chat, &name, sender.as_deref(), &body);
                        }
                    }
                    self.note_unread(chat, m.id);
                }
                // Отправили, находясь в старой части переписки: возвращаемся к последним.
                if m.outgoing && self.selected == Some(chat) && self.detached.contains(&chat) {
                    self.back_to_latest(chat, cx);
                }
                // Форум: в ленту идёт только открытая тема, остальное считается в списке тем.
                if !self.topic_shows(&m) {
                    self.count_new(&m);
                    cx.notify();
                    return;
                }
                // Открытая тема, но окна не видно: счётчик темы нужен, чтобы потом снять его и у чата.
                if self.threaded(chat) && !window_focused() {
                    self.count_new(&m);
                }
                let read_now = !m.outgoing && self.threaded(chat) && self.selected == Some(chat) && window_focused();
                if self.selected == Some(chat) {
                    self.bot_force_reply(&m);
                }
                let outgoing = m.outgoing;
                let list = self.msgs.entry(chat).or_default();
                if !self.detached.contains(&chat) && !list.iter().any(|x| x.id == m.id) {
                    if self.selected == Some(chat) && !cx.reduce_motion() {
                        self.rows.borrow_mut().appear((chat, m.id));
                    }
                    list.push(m);
                }
                if read_now {
                    self.read_topic(chat);
                }
                self.apply_read(chat);
                self.remember(chat);
                if self.selected == Some(chat) {
                    if !self.append_shown(chat, cx) {
                        self.show_fresh(cx);
                    }
                    // Читающего выше вниз не тянем.
                    if outgoing || !self.scroller.read(cx).is_scrolled_up() {
                        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
                    }
                }
            }
            Event::Edited(mut m) => {
                self.tidy_comment(&mut m);
                let chat = m.chat_id;
                crate::model::edit_preview(&mut self.chats, chat, m.id, &crate::tg::preview_text(&m));
                if let Some(slot) =
                    self.msgs.get_mut(&chat).and_then(|l| l.iter_mut().find(|x| x.id == m.id))
                {
                    let mut m = m;
                    // Правка приходит без сведений о своём голосе: берём их из прежней копии.
                    if let (Some(new), Some(old)) = (m.media.as_mut().and_then(|i| i.poll.as_mut()), slot.poll()) {
                        new.inherit(old);
                    }
                    m.history = std::mem::take(&mut slot.history);
                    m.history_at = std::mem::take(&mut slot.history_at);
                    if crate::settings::keep_edits() && slot.text != m.text {
                        m.remember_text(slot.text.clone(), crate::days::now());
                        self.kept.put(&m);
                    }
                    if (slot.text != m.text || slot.media != m.media || slot.markup != m.markup) && !cx.reduce_motion() {
                        self.rows.borrow_mut().change((chat, m.id), 0.35, Vec::new());
                    }
                    *slot = m;
                }
                self.apply_read(chat);
                self.remember(chat);
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Event::ContentsRead { chat, ids } => self.contents_read(chat, &ids, cx),
            Event::Deleted { chat, ids } => {
                self.shared.remove(chat, &ids);
                if self.circle.as_ref().is_some_and(|p| chat.is_none_or(|c| c == p.key.0) && ids.contains(&p.key.1)) {
                    self.stop_circle(cx);
                }
                if let Some(hits) = &mut self.hits {
                    hits.remove(chat, &ids);
                }
                let playing = self.media.borrow().playback.map(|p| p.key);
                if let Some(key) = playing.filter(|(c, id)| chat.is_none_or(|x| x == *c) && ids.contains(id)) {
                    self.audio.forget(key);
                    self.sync_audio(cx);
                }
                // Что из удаляемого сейчас в ленте: ему ещё схлопываться.
                let open = self.selected;
                let gone: Vec<Msg> = open
                    .filter(|_| !cx.reduce_motion())
                    .and_then(|c| self.msgs.get(&c))
                    .map(|l| l.iter().filter(|m| ids.contains(&m.id) && m.group.is_none()).cloned().collect())
                    .unwrap_or_default();
                for (cid, list) in self.msgs.iter_mut() {
                    // Без номера чата удаление относится к обычным чатам, не к каналам.
                    let applies = match chat {
                        Some(c) => *cid == c,
                        None => *cid > -1_000_000_000_000,
                    };
                    if applies {
                        let keep = crate::settings::keep_deleted();
                        let (kept, own) = (&mut self.kept, &self.own_deleted);
                        list.retain_mut(|m| {
                            if !ids.contains(&m.id) {
                                return true;
                            }
                            if !keep || m.service.is_some() || own.contains(&(*cid, m.id)) {
                                return false;
                            }
                            m.deleted = true;
                            kept.put(m);
                            true
                        });
                    }
                }
                // Список чатов: сразу берём предыдущее из открытой переписки, а верное спрашиваем у сервера.
                for c in crate::model::lost_previews(&self.chats, chat, &ids) {
                    let complete = self.synced.contains(&c) && !self.detached.contains(&c) && !self.threaded(c);
                    let last = self.msgs.get(&c).filter(|_| complete).and_then(|l| l.iter().rev().find(|m| !m.deleted));
                    if let Some((top, text, date)) = last.map(|m| (m.id, crate::tg::preview_text(m), m.date)) {
                        crate::model::set_preview(&mut self.chats, c, top, &text, date);
                    }
                    let _ = self.tg.cmds.send(Cmd::Preview { chat: c });
                }
                let touched: Vec<i64> = self.synced.iter().copied().filter(|c| chat.is_none_or(|x| x == *c)).collect();
                for c in touched {
                    self.remember(c);
                }
                if self.picked.get().is_some_and(|p| ids.contains(&p)) {
                    self.picked.set(None);
                }
                for m in gone {
                    let key = (m.chat_id, m.id);
                    match self.msgs.get(&m.chat_id).and_then(|l| l.iter().find(|x| x.id == m.id)) {
                        // Сохранённое остаётся с пометкой «удалено».
                        Some(x) if x.deleted && !m.deleted => self.rows.borrow_mut().change(key, 0.5, Vec::new()),
                        Some(_) => {}
                        None => {
                            if self.rows.borrow_mut().leave(key) {
                                self.ghosts.push(m);
                            }
                        }
                    }
                }
                self.show_fresh(cx);
                if !self.ghosts.is_empty() {
                    let done: Vec<(i64, i32)> = self.ghosts.iter().map(|m| (m.chat_id, m.id)).collect();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(theme::WRAP).await;
                        this.update(cx, |this, cx| {
                            this.ghosts.retain(|m| !done.contains(&(m.chat_id, m.id)));
                            this.show_fresh(cx);
                        })
                        .ok();
                    })
                    .detach();
                }
            }
        }
        if replies_may_change {
            self.want_replied();
        }
        cx.notify();
    }

    /// Переписка из кэша: видна сразу, пока Telegram отвечает. `replace` — в памяти сейчас
    /// кусок из середины, его надо выбросить, даже если в кэше пусто.
    fn set_reactions(&mut self, chat: i64, id: i32, mut list: Vec<crate::model::Reaction>, min: bool, cx: &mut Context<Self>) {
        let Some(slot) = self.msgs.get_mut(&chat).and_then(|l| l.iter_mut().find(|x| x.id == id)) else { return };
        if min {
            crate::model::keep_mine(&slot.reactions, &mut list);
        }
        if slot.reactions == list {
            return;
        }
        if !cx.reduce_motion() {
            let fresh = list.iter()
                .filter(|r| !slot.reactions.iter().any(|o| o.emoji == r.emoji && o.count >= r.count))
                .map(|r| r.emoji.clone())
                .collect();
            self.rows.borrow_mut().change((chat, id), 1., fresh);
        }
        slot.reactions = list;
        self.remember(chat);
        if self.selected == Some(chat) {
            self.refresh_list(false, false, cx);
        }
    }

    /// Щелчок по уведомлению открывает его чат, если поверх переписки нет окна с несохранённым.
    /// Упоминания увидены. `fresh` — пришло в открытый чат и в списке ещё не отмечено.
    fn see_mentions(&mut self, chat: i64, fresh: bool) {
        if (self.mentions.remove(&chat) || fresh) && !crate::settings::ghost() {
            let _ = self.tg.cmds.send(Cmd::ReadMentions { chat });
        }
    }

    /// Поверх переписки есть то, что пропадёт при уходе из неё.
    fn busy(&self) -> bool {
        self.covered || self.covered_by_window() || self.photo_viewer.is_some() || self.stories.open()
    }

    fn open_notified(&mut self, chat: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
        }
        if !self.busy() {
            if self.chats.iter().any(|c| c.id == chat) {
                self.open_chat(chat, window, cx);
            } else {
                // Аккаунт только что открыли, и чата в сохранённом списке ещё нет: дождёмся свежего.
                self.opening = Some(chat);
            }
        }
        cx.notify();
    }

    fn show_cached(&mut self, chat: i64, replace: bool) {
        match crate::history_cache::load(chat) {
            Some(mut list) => {
                let last = list.last().map_or(0, |m| m.id);
                if let Some(old) = self.msgs.get(&chat).filter(|_| !replace) {
                    list.extend(old.iter().filter(|m| m.id > last && self.live.contains(&(chat, m.id))).cloned());
                }
                for m in &list {
                    if let Some(path) = crate::tg::cached_preview(chat, m.id) {
                        self.media.borrow_mut().previews.entry((chat, m.id)).or_insert(path);
                    }
                }
                self.msgs.insert(chat, list);
                self.loaded.insert(chat);
                self.restore(chat, true);
                self.apply_read(chat);
            }
            None if replace => {
                self.msgs.remove(&chat);
                self.loaded.remove(&chat);
            }
            None => {}
        }
    }

    /// Уход из куска старой переписки к свежим сообщениям.
    fn back_to_latest(&mut self, chat: i64, cx: &mut Context<Self>) {
        self.reading.release(chat);
        self.detached.remove(&chat);
        self.ready.remove(&chat);
        if !self.threaded(chat) {
            self.show_cached(chat, true);
            self.refresh_list(true, true, cx);
        }
        self.reload(chat);
    }

    /// Свежий ответ не смыкается с показанным (пришло слишком много), а человек читает выше:
    /// показанное остаётся как кусок старой переписки, к новым ведёт «К последним».
    fn keep_place(&mut self, chat: i64, fresh: &[Msg], cx: &mut Context<Self>) -> bool {
        if self.selected != Some(chat) || self.detached.contains(&chat) || !self.scroller.read(cx).is_scrolled_up() {
            return false;
        }
        let Some(list) = self.msgs.get_mut(&chat) else { return false };
        let seen = list.iter().filter(|m| !self.live.contains(&(chat, m.id))).map(|m| m.id).max();
        if !matches!((fresh.first(), seen), (Some(first), Some(seen)) if first.id > seen) {
            return false;
        }
        let seen = seen.unwrap_or(0);
        list.retain(|m| m.id <= seen);
        self.detached.insert(chat);
        self.loaded.insert(chat);
        self.ready.insert(chat);
        self.older_pending = None;
        if !self.threaded(chat) {
            crate::history_cache::save(chat, fresh);
        }
        self.apply_read(chat);
        self.show_fresh(cx);
        cx.notify();
        true
    }

    /// Пока мы не слушали, что-то могли удалить или изменить: при включённом сохранении
    /// это остаётся у нас, как и при изменениях на глазах.
    fn note_missed(&mut self, chat: i64, before: &[Msg], fresh: &[Msg]) {
        let (deleted, edits) = (crate::settings::keep_deleted(), crate::settings::keep_edits());
        if !(deleted || edits) || self.threaded(chat) {
            return;
        }
        let skip = before
            .iter()
            .map(|m| m.id)
            .filter(|id| self.own_deleted.contains(&(chat, *id)) || self.live.contains(&(chat, *id)))
            .collect();
        for m in crate::history_cache::missed(before, fresh, &skip).into_iter().filter(|m| if m.deleted { deleted } else { edits }) {
            self.kept.put(&m);
        }
    }

    /// Кладёт хвост открытого чата в кэш.
    fn remember(&self, chat: i64) {
        if self.synced.contains(&chat) && !self.detached.contains(&chat) && !self.threaded(chat) {
            if let Some(list) = self.msgs.get(&chat) {
                crate::history_cache::save(chat, list);
            }
        }
    }

    /// Свежий ответ поверх показанного: меняются только разошедшиеся строки, поэтому
    /// место чтения остаётся на экране.
    fn show_fresh(&mut self, cx: &mut Context<Self>) {
        let new = self.listed();
        self.want_sources(&new);
        if *self.shown.borrow() == new {
            return;
        }
        let ids = |list: &[Msg]| list.iter().map(|m| m.id).collect::<Vec<_>>();
        let splices = crate::model::splices(&ids(&self.shown.borrow()), &ids(&new));
        // Пустая лента: сразу встаём в конец.
        if self.shown.borrow().is_empty() {
            self.refresh_list(true, true, cx);
            return;
        }
        *self.shown.borrow_mut() = new;
        self.scroller.update(cx, |s, cx| {
            for (old, count) in splices {
                s.splice(old, count, cx);
            }
            s.remeasure(cx);
        });
    }

    /// Что показывает лента: сообщения открытого чата и ещё не схлопнувшиеся удалённые.
    fn listed(&self) -> Vec<Msg> {
        let Some(chat) = self.selected else { return Vec::new() };
        let mut list = self.msgs.get(&chat).cloned().unwrap_or_default();
        for g in self.ghosts.iter().filter(|g| g.chat_id == chat) {
            if let Err(at) = list.binary_search_by_key(&g.id, |m| m.id) {
                list.insert(at, g.clone());
            }
        }
        list
    }

    /// У одного сообщения изменилось вложение: перемеряется только его строка (и его альбом),
    /// сама переписка не копируется.
    fn remeasure_message(&mut self, id: i32, cx: &mut Context<Self>) {
        let rows = {
            let shown = self.shown.borrow();
            let Some(at) = shown.iter().rposition(|m| m.id == id) else { return };
            album::group_of(&shown, at).unwrap_or(at..at + 1)
        };
        self.scroller.update(cx, |s, cx| {
            s.remeasure_items(rows, cx);
        });
        cx.notify();
    }

    /// Частый случай: в конец добавилось ровно одно сообщение. `false` — изменилось что-то ещё.
    fn append_shown(&mut self, chat: i64, cx: &mut Context<Self>) -> bool {
        if !self.ghosts.is_empty() {
            return false;
        }
        let Some([.., before, new]) = self.msgs.get(&chat).map(Vec::as_slice) else { return false };
        let mut shown = self.shown.borrow_mut();
        if shown.len() + 1 != self.msgs[&chat].len() || shown.last() != Some(before) {
            return false;
        }
        let at = shown.len();
        shown.push(new.clone());
        drop(shown);
        self.scroller.update(cx, |s, cx| {
            s.append(1, cx);
            // Новый снимок альбома переносит его строку вниз: прежняя должна опустеть.
            s.remeasure_items(at.saturating_sub(10)..at + 1, cx);
        });
        true
    }

    /// `count_changed`: число строк поменялось, иначе строки только перемеряются.
    fn refresh_list(&mut self, to_end: bool, count_changed: bool, cx: &mut Context<Self>) {
        let list = self.listed();
        self.want_sources(&list);
        let n = list.len();
        *self.shown.borrow_mut() = list;
        self.scroller.update(cx, |s, cx| {
            if count_changed {
                s.reset(n, cx);
            } else {
                s.remeasure(cx);
            }
            if to_end {
                s.scroll_to_end(cx);
            }
        });
    }

    /// Открытый чат увидели: снимаем счётчик. В режиме призрака отметка на сервер не уйдёт.
    fn mark_seen(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        // Из комментариев значок @ всей группы не снимается; в обычном чате он ждёт, пока дочитают.
        if self.is_forum(chat) || (!self.comments.on(chat) && !self.chats.iter().any(|c| c.id == chat && c.unread > 0)) {
            self.see_mentions(chat, false);
        }
        if self.threaded(chat) {
            self.read_topic(chat);
            cx.notify();
            return;
        }
        // Перерисовка заново отметит то, что на экране.
        cx.notify();
    }

    fn open_chat(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
        self.settings_open = false;
        toast::dismiss(id, cx);
        if self.selected == Some(id) && !self.threaded(id) {
            self.info_open = false;
            cx.notify();
            self.mark_seen(cx);
            return;
        }
        // Текст изменяемого сообщения черновиком не считается.
        self.keep_draft(cx);
        self.leave_topic();
        // У форума своя лента у каждой темы: открывается список тем.
        if self.is_forum(id) {
            self.msgs.remove(&id);
        }
        let draft = self.drafts.get(id).to_string();
        self.compose.update(cx, |s, cx| s.set_value(draft, window, cx));
        self.selected = Some(id);
        // Упоминание в непрочитанном увидят, когда долистают; у форума отметки по экрану нет.
        if self.is_forum(id) || !self.chats.iter().any(|c| c.id == id && c.unread > 0) {
            self.see_mentions(id, false);
        }
        self.ready.remove(&id);
        let was_detached = self.detached.remove(&id);
        if !self.is_forum(id) && (was_detached || !self.loaded.contains(&id)) {
            self.show_cached(id, was_detached);
        }
        self.search_open = false;
        self.info_open = false;
        self.results = None;
        if let Some(ch) = self.chats.iter_mut().find(|c| c.id == id) {
            if ch.unread_mark {
                ch.unread_mark = false;
                // Снятие точки отмечает прочитанным всё, поэтому — только когда читать нечего.
                if ch.unread == 0 {
                    let _ = self.tg.cmds.send(Cmd::MarkUnread { chat: id, on: false });
                }
            }
        }
        self.want_unread(id);
        self.picked.set(None);
        // Меню принадлежит сообщению прежнего чата: в группах и каналах такой же номер есть и в новом.
        self.menu = None;
        self.selection.borrow_mut().clear();
        self.cancel_staged(cx);
        self.reply = None;
        self.editing = None;
        self.screen_gen += 1;
        self.retry_sources();
        self.refresh_list(true, true, cx);
        self.reload(id);
        self.ask_seen(id);
        self.polls_opened(id, cx);
        self.scheduled_opened(id);
        self.bot_opened(id);
        cx.notify();
    }

    /// Прокручивает к сообщению и подсвечивает его; если его нет в памяти, подгружает.
    fn jump_to(&mut self, id: i32, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        // Отрицательный номер в «Ответах» — щелчок по цитате: она ведёт в саму группу.
        if chat == crate::replies::CHAT && id < 0 {
            self.view_in_chat(-id, cx);
            return;
        }
        self.search_open = false;
        self.results = None;
        let ix = self.msgs.get(&chat).and_then(|l| l.iter().position(|m| m.id == id));
        match ix {
            Some(ix) => {
                self.picked.set(Some(id));
                self.scroller.update(cx, |s, cx| {
                    s.scroll_to_item(ix, cx);
                });
            }
            None if self.comments.on(chat) => {
                self.error = Some(tr("Это сообщение раньше: прокрутите обсуждение выше", "That message is earlier: scroll the discussion up").into());
            }
            None => {
                self.reading.hold(chat);
                let _ = self.tg.cmds.send(Cmd::Jump { chat, id });
            }
        }
        cx.notify();
    }

    /// Открывает чат из упоминания. Если его нет в списке, открывает ссылку t.me.
    fn open_mention(&mut self, who: &str, window: &mut Window, cx: &mut Context<Self>) {
        let found = match who.parse::<i64>() {
            Ok(id) => self.chats.iter().find(|c| c.id == id),
            Err(_) => self.chats.iter().find(|c| c.username.eq_ignore_ascii_case(who)),
        };
        if let Some(id) = found.map(|c| c.id) {
            self.open_chat(id, window, cx);
        } else if self.open_bot_link(&format!("https://t.me/{who}"), window, cx) {
        } else if !who.is_empty() && who.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && who.parse::<i64>().is_err() {
            crate::desktop::open_url(cx, &format!("https://t.me/{who}"));
        }
    }

    /// Клик по хэштегу ищет его в открытом чате.
    fn search_tag(&mut self, tag: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        self.search_open = true;
        self.searching = true;
        self.results = None;
        self.msg_search.update(cx, |s, cx| s.set_value(tag.clone(), window, cx));
        let _ = self.tg.cmds.send(Cmd::Search { chat, query: tag });
        cx.notify();
    }

    /// Ставит файлы в очередь: уйдут только после подтверждения.
    fn stage(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // В списке тем отправлять некуда.
        if self.selected.is_none_or(|chat| self.shows_topics(chat) || self.readonly.contains(&chat) || self.outside.contains(&chat)) {
            return;
        }
        for p in paths {
            if p.is_file() && !self.staged.contains(&p) {
                self.staged.push(p);
            }
        }
        cx.notify();
    }

    fn unstage(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.staged.len() {
            let p = self.staged.remove(index);
            // Стираем только свои временные картинки, файлы пользователя не трогаем.
            if outgoing::is_pasted(&p) {
                let _ = std::fs::remove_file(p);
            }
        }
        cx.notify();
    }

    fn cancel_staged(&mut self, cx: &mut Context<Self>) {
        while !self.staged.is_empty() {
            self.unstage(0, cx);
        }
    }

    fn save_proxy(&mut self, cx: &mut Context<Self>) {
        let text = self.proxy_input.read(cx).value().to_string();
        self.proxy_note = Some(match crate::settings::parse_proxy(&text) {
            Ok(url) => {
                crate::settings::set_proxy(url);
                crate::settings::save();
                tr("Сохранено. Заработает после перезапуска.", "Saved. Takes effect after a restart.").to_string()
            }
            Err(e) => e.to_string(),
        });
        cx.notify();
    }

    /// Проставляет «прочитано» у своих сообщений чата по последней известной отметке.
    fn apply_read(&mut self, chat: i64) {
        let max = self.read_out.get(&chat).copied().unwrap_or(0);
        if let Some(list) = self.msgs.get_mut(&chat) {
            for m in list.iter_mut() {
                m.read = m.outgoing && m.id <= max;
            }
        }
    }

    fn is_typing(&self, chat: i64) -> bool {
        self.typing.get(&chat).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(6))
    }

    fn results_view(&mut self, chat: i64, cx: &mut Context<Self>) -> AnyElement {
        let col = div().id("results").size_full().overflow_y_scroll().px_3();
        let hint = |t: &str| div().p_4().text_color(c(theme::SUB)).child(t.to_string()).into_any_element();
        if self.searching {
            return col.child(hint(tr("Ищу…", "Searching…"))).into_any_element();
        }
        let Some((rc, query, msgs)) = &self.results else {
            return col.child(hint(tr("Введите слово и нажмите Enter.", "Type a word and press Enter."))).into_any_element();
        };
        if *rc != chat {
            return col.child(hint(tr("Введите слово и нажмите Enter.", "Type a word and press Enter."))).into_any_element();
        }
        if msgs.is_empty() {
            return col.child(hint(&tf!("По запросу «{query}» ничего не найдено.", "Nothing found for “{query}”."))).into_any_element();
        }
        let rows: Vec<_> = msgs
            .iter()
            .map(|m| {
                let id = m.id;
                let who = if m.outgoing { tr("Вы", "You").to_string() } else if privacy::on() { String::new() } else { m.sender.clone() };
                div()
                    .id(("res", id as usize))
                    .px_3()
                    .py_2()
                    .rounded(px(theme::R_BUTTON))
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.tg.cmds.send(Cmd::Jump { chat, id });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(theme::SUB))
                            .child(format!("{} {}  {}", fmt_date(m.date), fmt_time(m.date), who)),
                    )
                    .child(div().text_color(c(theme::FG)).child(if self.filters.list.borrow().hides(chat, id, m.outgoing, &m.text) {
                        tr("Скрыто фильтром", "Hidden by a filter").to_string()
                    } else {
                        // Спойлер и в результатах поиска остаётся скрытым.
                        short(&crate::markup::mask(&m.text, &m.spans), 140)
                    }))
            })
            .collect();
        col.children(rows).into_any_element()
    }

    /// Окно выбора чата, в который переслать сообщение.
    fn forward_view(&mut self, from: i64, id: i32, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let q = self.forward_search.read(cx).value().to_lowercase();
        let found: Vec<(i64, String)> = self
            .chats
            .iter()
            .filter(|ch| q.is_empty() || ch.name.to_lowercase().contains(&q))
            .map(|ch| (ch.id, privacy::chat_name(privacy::on(), ch)))
            .collect();
        // При тысяче чатов строятся только видимые строки.
        let count = found.len();
        let rows = uniform_list("forward-list", count, cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            range
                .map(|ix| {
                    let (to, name) = found[ix].clone();
                    let picture = this.avatars.get(&to).filter(|_| !privacy::on()).cloned();
                    mac::row()
                        .id(("fwd", to as usize))
                        // Строки одной высоты: строятся только видимые.
                        .relative()
                        .h(px(FORWARD_ROW))
                        .children((ix > 0).then(|| div().absolute().top_0().left_3().right_3().h(px(1.)).bg(c(theme::BORDER))))
                        .justify_start()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // Второй щелчок по гаснущему окну: список чатов уже переставлен, и
                            // сообщение ушло бы ещё кому-то.
                            if this.forwarding.take().is_none() {
                                return;
                            }
                            let many = std::mem::take(&mut this.selection.borrow_mut().forward);
                            if many.is_empty() {
                                let _ = this.dispatch(Cmd::Forward { from, to, id });
                            } else {
                                this.end_selection(cx);
                                let _ = this.dispatch(Cmd::ForwardMany { from, to, ids: many });
                            }
                            this.open_chat(to, window, cx);
                        }))
                        .child(mac::avatar(to, &name, picture, 34.))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .into_any_element()
                })
                .collect::<Vec<AnyElement>>()
        }))
        .h(px((count as f32 * FORWARD_ROW).min(360.)));
        let card = mac::sheet(400.)
            .child(mac::sheet_header(
                tr("Переслать", "Forward"),
                mac::icon_button("forward-close", IconName::Close).on_click(cx.listener(|this, _, _, cx| {
                    this.forwarding = None;
                    cx.notify();
                })),
            ))
            .child(mac::field(&self.forward_search))
            .child(div().h(px(360.)).child(mac::card(Vec::new()).child(rows)));
        deferred(
            mac::overlay_at(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(card), shown)
                .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                    this.forwarding = None;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.forwarding = None;
                    cx.notify();
                })),
        )
        .with_priority(20)
        .into_any_element()
    }

    /// Бросает изменение сообщения: поле ввода снова пустое.
    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.end_edit(window, cx) {
            return false;
        }
        cx.notify();
        true
    }

    /// Esc во время изменения сообщения, когда переписка на экране.
    fn edit_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.settings_open && !self.info_open && self.cancel_edit(window, cx)
    }

    /// Esc: закрывает одно меню или окно поверх чата. Формы с набранным так не закрываются.
    fn close_top_layer(&mut self, cx: &mut Context<Self>) -> bool {
        if self.forwarding.take().is_some() || std::mem::take(&mut self.filters.open) || self.chat_menu.take().is_some() {
        } else if self.menu.is_some() {
            self.close_menu(cx);
        } else if self.kept_sheet.take().is_some() {
        } else if self.export.covering() {
            self.close_export(cx);
        } else if !self.polls.close_top() {
            return false;
        }
        cx.notify();
        true
    }

    /// Открыто ли что-то поверх переписки.
    fn covered_by_window(&self) -> bool {
        self.settings_open
            || self.chat_menu.is_some()
            || self.kept_sheet.is_some()
            || self.forwarding.is_some()
            || self.video.is_some()
            || self.filters.open
            || self.groups.covering()
            || self.stories.post.covering()
            || self.composer.covering()
            || self.confirm_cleanup.is_some()
            || self.manage.covering()
            || self.proxy_offer.is_some()
            || self.account.covering()
            || self.me.covering()
            || self.export.covering()
    }

    /// Профиль закрывается, только если поверх него ничего нет.
    fn close_profile_on_esc(&mut self, cx: &mut Context<Self>) {
        let covered = self.covered_by_window();
        if self.info_open && !covered {
            self.info_open = false;
            cx.notify();
        }
    }

    fn restore(&mut self, chat: i64, tail: bool) {
        let deleted = crate::settings::keep_deleted();
        if !(deleted || crate::settings::keep_edits()) {
            return;
        }
        if let Some(list) = self.msgs.get_mut(&chat) {
            crate::model::merge_kept(list, self.kept.chat(chat), tail, deleted);
        }
        // Сохранённые удалённые лежат по чатам: из чужих тем их убираем.
        if let Some(thread) = self.comments.in_chat(chat) {
            if let Some(list) = self.msgs.get_mut(&chat) {
                list.retain(|m| thread.shows(m));
            }
        } else if let Some(topic) = self.open_topic(chat).filter(|_| self.is_forum(chat)) {
            if let Some(list) = self.msgs.get_mut(&chat) {
                list.retain(|m| crate::model::in_topic(m.topic, topic));
            }
        }
    }

    fn chat_menu_view(&self, chat: i64, pos: Point<Pixels>, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        if chat == archive::ROW_MENU {
            let rows = self.archive_menu_items(cx);
            return self.menu_shell(menu_panel().children(rows), pos, shown, cx);
        }
        let Some(ch) = self.chats.iter().find(|c| c.id == chat) else { return div().into_any_element() };
        let unread = ch.unread > 0 || ch.unread_mark;
        // Внутри папки закрепление своё, а эта команда меняет общее: там её не предлагаем.
        let in_folder = self.folder != ARCHIVE && self.folder != 0;
        let pin = (!in_folder).then(|| (if ch.pinned { tr("Открепить", "Unpin") } else { tr("Закрепить", "Pin") }, Cmd::PinChat { chat, on: !ch.pinned }));
        let can_archive = archive::can_archive(ch);
        let items = [
            (if ch.muted { tr("Включить звук", "Unmute") } else { tr("Выключить звук", "Mute") }, Cmd::Mute { chat, on: !ch.muted }),
            (if ch.archived { tr("Вернуть из архива", "Unarchive") } else { tr("В архив", "Archive") }, Cmd::Archive { chat, on: !ch.archived }),
            (
                if unread { tr("Отметить прочитанным", "Mark as read") } else { tr("Отметить непрочитанным", "Mark as unread") },
                Cmd::MarkUnread { chat, on: !unread },
            ),
        ];
        // В режиме призрака отметка о прочтении не уходит: не предлагаем действие, которое не сработает.
        let useless = crate::settings::ghost() && ch.unread > 0;
        let mut rest = items.into_iter();
        let sound = rest.next();
        let rows: Vec<_> = pin
            .into_iter()
            .chain(sound)
            .chain((!ch.muted).then(|| (tr("Без звука на час", "Mute for an hour"), Cmd::MuteFor { chat, seconds: 3600 })))
            .chain((!ch.muted).then(|| (tr("Без звука на день", "Mute for a day"), Cmd::MuteFor { chat, seconds: 86_400 })))
            .chain(rest)
            .filter(|(_, cmd)| !(useless && matches!(cmd, Cmd::MarkUnread { .. })))
            .filter(|(_, cmd)| can_archive || !matches!(cmd, Cmd::Archive { .. }))
            .enumerate()
            .map(|(i, (label, cmd))| {
                // Команда без `Clone`: кладём в ячейку и забираем по клику.
                let cmd = std::cell::Cell::new(Some(cmd));
                div()
                    .id(("chat-item", i))
                    .px_4()
                    .py_2()
                    .cursor_pointer()
                    .text_color(c(theme::FG))
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(cmd) = cmd.take() {
                            // «Прочитано» снимает и счётчик, и ручную пометку.
                            if let Cmd::MarkUnread { chat, on: false } = cmd {
                                let _ = this.tg.cmds.send(Cmd::MarkRead { chat });
                                if let Some(ch) = this.chats.iter_mut().find(|c| c.id == chat) {
                                    ch.unread = 0;
                                }
                            }
                            if let Cmd::Archive { on, .. } = cmd {
                                let text = if on {
                                    tr("Чат убран в архив. Чаты без звука остаются там и после новых сообщений.", "Chat archived. Muted chats stay archived when new messages arrive.")
                                } else {
                                    tr("Чат возвращён из архива", "Chat restored from your archive")
                                };
                                this.toast(text.into(), cx);
                            }
                            let _ = this.tg.cmds.send(cmd);
                        }
                        this.chat_menu = None;
                        cx.notify();
                    }))
                    .child(label)
            })
            .collect();
        let panel = menu_panel()
            .children(rows)
            .children(self.deleted_menu_item(chat, cx))
            .child(self.export_menu_item(chat, cx))
            .children(self.cleanup_menu_items(chat, cx));
        self.menu_shell(panel, pos, shown, cx)
    }

    /// Меню по правой кнопке в списке чатов: гаснет по нажатию мимо него.
    fn menu_shell(&self, panel: Div, pos: Point<Pixels>, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let close = cx.listener(|this: &mut Self, _: &MouseDownEvent, _, cx| {
            this.chat_menu = None;
            cx.notify();
        });
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, close)
                .child(
                    anchored()
                        .position(pos)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .relative()
                                .top(px((shown - 1.0) * 8.0))
                                .opacity(shown)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(panel),
                        ),
                ),
        )
        .with_priority(15)
        .into_any_element()
    }

    fn check_top(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        if !self.ready.contains(&chat) || self.exhausted.contains(&chat) {
            return;
        }
        if self.scroller.read(cx).logical_scroll_top().item_ix >= 3 {
            return;
        }
        self.load_older(chat);
    }

    fn load_older(&mut self, chat: i64) {
        if self.comments.on(chat) {
            self.older_comments(chat);
            return;
        }
        if !self.ready.contains(&chat) || self.exhausted.contains(&chat) {
            return;
        }
        let Some(first) = self.msgs.get(&chat).and_then(|l| l.first()).map(|m| m.id) else { return };
        if self.older_pending == Some((chat, first)) {
            return;
        }
        self.older_pending = Some((chat, first));
        let cmd = match self.open_topic(chat) {
            Some(topic) => Cmd::TopicOlder { chat, topic, before_id: first },
            None => Cmd::LoadOlder { chat, before_id: first },
        };
        let _ = self.tg.cmds.send(cmd);
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let query = self.msg_search.read(cx).value().trim().to_string();
        let Some(chat) = self.selected else { return };
        if query.is_empty() {
            self.results = None;
        } else {
            self.searching = true;
            let _ = self.tg.cmds.send(Cmd::Search { chat, query });
        }
        cx.notify();
    }

    fn media_click(&mut self, chat: i64, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let key = (chat, id);
        if self.is_audio(key) {
            self.audio_click(key, cx);
            return;
        }
        if self.is_video(key) {
            self.video_click(key, window, cx);
            return;
        }
        let target = {
            let st = self.media.borrow();
            // Из кэша файл могли уже вычистить: тогда качаем заново.
            st.done.get(&key).into_iter().chain(st.previews.get(&key)).find(|p| p.exists()).cloned()
        };
        let photo = self.media_info(key).is_some_and(|mi| mi.kind == MediaKind::Photo);
        if let Some(p) = target {
            if photo {
                self.open_photo(chat, id, window, cx);
            } else {
                open_path(&p);
            }
            return;
        }
        if photo {
            self.photo_wanted = Some(key);
        }
        // Фото, которое не подгрузилось само, клик запрашивает ещё раз.
        if self.media_info(key).is_some_and(|mi| mi.kind == MediaKind::Sticker) {
            return;
        }
        if self.media.borrow_mut().busy.insert(key) {
            let _ = self.tg.cmds.send(Cmd::Download { chat, id });
            self.refresh_list(false, false, cx);
        }
    }

    fn media_info(&self, (chat, id): audio::Key) -> Option<&crate::model::MediaInfo> {
        let here = self.msgs.get(&chat).and_then(|l| l.iter().find(|m| m.id == id)).and_then(|m| m.media.as_ref());
        // Открытое из профиля может не быть в загруженной переписке.
        here.or_else(|| self.shared.media((chat, id)))
    }

    fn is_audio(&self, key: audio::Key) -> bool {
        self.media_info(key).is_some_and(|mi| matches!(mi.kind, MediaKind::Voice | MediaKind::Audio))
    }

    fn is_video(&self, key: audio::Key) -> bool {
        self.media_info(key).is_some_and(|mi| mi.kind == MediaKind::Video)
    }

    /// Клик по видео: скачать (если нужно) и открыть окно просмотра.
    fn video_click(&mut self, key: audio::Key, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_circle(key, cx) {
            return;
        }
        let (busy, path) = {
            let st = self.media.borrow();
            (st.busy.contains(&key), st.done.get(&key).filter(|p| p.exists()).cloned())
        };
        self.video_wanted = Some(key);
        match path {
            _ if busy => {}
            Some(p) => self.open_video(key, p, window, cx),
            // Кружок маленький и играет в самой переписке: сначала скачивается целиком.
            None if self.plays_in_chat(key) => {
                if self.media.borrow_mut().busy.insert(key) {
                    let _ = self.tg.cmds.send(Cmd::Download { chat: key.0, id: key.1 });
                }
            }
            // Окно открывается сразу, играть начнёт с первыми кусками.
            None => {
                self.open_video(key, PathBuf::new(), window, cx);
                let _ = self.tg.cmds.send(Cmd::Stream { chat: key.0, id: key.1 });
            }
        }
    }

    fn open_video(&mut self, key: audio::Key, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Кружок играет прямо в переписке; из профиля он открывается обычным просмотром.
        if self.plays_in_chat(key) {
            self.video_wanted = None;
            self.play_circle(key, path, cx);
            return;
        }
        self.stop_circle(cx);
        self.close_video(cx);
        self.audio.stop();
        self.sync_audio(cx);
        let total = self.media_info(key).map_or(0, |mi| mi.duration.max(0) as u64);
        let mut viewer = video::Viewer::new(path, std::time::Duration::from_secs(total));
        viewer.looping = self.media_info(key).is_some_and(|mi| mi.animated);
        self.video = Some(viewer);
        self.video_key = Some(key);
        window.focus(&self.video_focus, cx);
        self.play_video(std::time::Duration::ZERO, cx);
    }

    fn close_video(&mut self, cx: &mut Context<Self>) {
        self.video_wanted = None;
        if let Some(image) = self.video.take().and_then(|mut v| v.take_image()) {
            cx.drop_image(image, None);
        }
        cx.notify();
    }

    /// Запускает декодеры с позиции `from` и таймер кадров.
    fn play_video(&mut self, from: std::time::Duration, cx: &mut Context<Self>) {
        let Some(v) = &mut self.video else { return };
        self.video_run += 1;
        let run = self.video_run;
        v.rewind(from);
        v.generation = run;
        if v.pending() {
            cx.notify();
            return;
        }
        let path = v.path.clone();
        let open = v.opener();
        // Пока качается, перерисовываем проценты и полосу: в том числе пока декодер ещё ждёт начала.
        if v.loading().is_some() {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                    let going = this.update(cx, |this, cx| {
                        let Some(v) = this.video.as_mut().filter(|v| v.generation == run) else { return false };
                        if v.loading_changed() {
                            cx.notify();
                        }
                        v.loading().is_some()
                    });
                    if !going.unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            let session = cx.background_executor().spawn(async move { open() }).await;
            let started = this.update(cx, |this, cx| {
                let Some(v) = this.video.as_mut().filter(|v| v.generation == run) else { return false };
                match session {
                    Ok(s) => {
                        v.start(s);
                        true
                    }
                    // Связь оборвалась: окно само скажет об этом.
                    Err(_) if v.stream.as_ref().is_some_and(|s| s.error().is_some()) => {
                        cx.notify();
                        true
                    }
                    // Редкий кодек, а файл ещё не весь: другой программе отдадим, когда докачается.
                    Err(_) if v.loading().is_some() => {
                        v.unsupported = true;
                        cx.notify();
                        true
                    }
                    // Не смогли декодировать сами (редкий кодек): отдаём системному плееру.
                    Err(_) => {
                        this.close_video(cx);
                        open_path(&path);
                        false
                    }
                }
            });
            if !started.unwrap_or(false) {
                return;
            }
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
                let more = this.update(cx, |this, cx| {
                    let Some(v) = this.video.as_mut().filter(|v| v.generation == run) else { return false };
                    if let Some(old) = v.tick() {
                        cx.drop_image(old, None);
                        cx.notify();
                    }
                    if v.finished() {
                        cx.notify();
                        // GIF крутится по кругу: открываем тот же файл заново.
                        if v.looping && !v.total.is_zero() {
                            this.play_video(std::time::Duration::ZERO, cx);
                            return false;
                        }
                    }
                    !v.finished()
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn video_action(&mut self, action: video::Action, cx: &mut Context<Self>) {
        let Some(v) = &mut self.video else { return };
        match action {
            video::Action::Close => self.close_video(cx),
            video::Action::Toggle if v.finished() => self.play_video(std::time::Duration::ZERO, cx),
            video::Action::Toggle => v.toggle(),
            video::Action::Seek(part) => {
                let to = v.total.mul_f32(part);
                self.play_video(to, cx);
            }
            video::Action::Save => {
                match &v.stream {
                    // Ещё качается: сохранится, когда придёт весь, даже если окно закроют.
                    Some(s) if !s.done() => s.save.store(true, std::sync::atomic::Ordering::Relaxed),
                    _ if !v.saved && !v.pending() => match save_to_downloads(&v.path, "video") {
                        Ok(()) => v.saved = true,
                        Err(e) => self.error = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}")),
                    },
                    _ => {}
                }
            }
        }
        cx.notify();
    }

    /// Клик по голосовому: пауза или продолжение, иначе скачать (если нужно) и включить.
    /// Включили чужое непрослушанное голосовое: точка гаснет, отправитель узнаёт (не в режиме призрака).
    fn listened(&mut self, (chat, id): audio::Key, cx: &mut Context<Self>) {
        let Some(m) = self.msgs.get_mut(&chat).and_then(|l| l.iter_mut().find(|m| m.id == id)) else { return };
        if m.outgoing {
            return;
        }
        let Some(mi) = m.media.as_mut().filter(|i| i.unplayed) else { return };
        mi.unplayed = false;
        let _ = self.tg.cmds.send(Cmd::ReadContents { chat, id });
        self.refresh_list(false, false, cx);
    }

    /// Голосовые прослушали: собеседник наши или мы сами с другого устройства.
    fn contents_read(&mut self, chat: Option<i64>, ids: &[i32], cx: &mut Context<Self>) {
        let mut changed = false;
        for (c, list) in self.msgs.iter_mut() {
            // Без номера чата — личные чаты и обычные группы, у каналов свои номера сообщений.
            let applies = chat.map_or(*c > -1_000_000_000_000, |x| x == *c);
            for m in list.iter_mut().filter(|m| applies && ids.contains(&m.id)) {
                if let Some(mi) = m.media.as_mut().filter(|i| i.unplayed) {
                    mi.unplayed = false;
                    changed = true;
                }
            }
        }
        if changed {
            self.refresh_list(false, false, cx);
        }
    }

    fn audio_click(&mut self, key: audio::Key, cx: &mut Context<Self>) {
        self.stop_circle(cx);
        // Кружок, который ещё качается, не должен потом перебить голосовое.
        self.video_wanted = None;
        if !self.audio.toggle(key) {
            self.listened(key, cx);
            self.audio.request(key);
            let (busy, path) = {
                let st = self.media.borrow();
                (st.busy.contains(&key), st.done.get(&key).filter(|p| p.exists()).cloned())
            };
            match path {
                _ if busy => {}
                Some(p) => self.play_file(key, p, cx),
                None => {
                    self.media.borrow_mut().busy.insert(key);
                    let _ = self.tg.cmds.send(Cmd::Download { chat: key.0, id: key.1 });
                }
            }
        }
        self.sync_audio(cx);
    }

    /// Декодирует файл в фоне и включает его.
    fn play_file(&mut self, key: audio::Key, path: PathBuf, cx: &mut Context<Self>) {
        let length = self.media_info(key).map_or(0, |mi| mi.duration.max(0) as u64);
        let voice = self.media_info(key).is_some_and(|mi| mi.kind == MediaKind::Voice);
        self.media.borrow_mut().busy.insert(key);
        cx.spawn(async move |this, cx| {
            let file = path.clone();
            let clip = cx.background_executor().spawn(async move { audio::open(&file) }).await;
            this.update(cx, |this, cx| {
                this.media.borrow_mut().busy.remove(&key);
                let wanted = this.audio.is_wanted(key);
                let speed = voice.then(crate::settings::voice_speed);
                let started = clip.and_then(|c| this.audio.start(key, c, std::time::Duration::from_secs(length), speed));
                // Не смогли проиграть сами (формат, нет устройства вывода): отдаём системному плееру.
                if started.is_err() && wanted {
                    this.audio.forget(key);
                    open_path(&path);
                }
                this.sync_audio(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Голосовое доиграло само: включаем следующее в этом чате.
    fn play_next_voice(&mut self, cx: &mut Context<Self>) {
        let Some((chat, id)) = self.audio.take_finished() else { return };
        // Во время записи, звонка, видео или историй звук сам собой не начинается.
        if self.voice.is_some() || self.call.on() || self.video.is_some() || self.stories.open() {
            return;
        }
        if self.media_info((chat, id)).is_none_or(|mi| mi.kind != MediaKind::Voice) {
            return;
        }
        if let Some(next) = self.msgs.get(&chat).and_then(|l| audio::next_voice(l, id)) {
            self.audio_click((chat, next), cx);
        }
    }

    /// Кнопка на карточке голосового: 1×, 1,5×, 2×; выбор запоминается.
    fn cycle_voice_speed(&mut self, cx: &mut Context<Self>) {
        let next = audio::next_speed(crate::settings::voice_speed());
        crate::settings::set_voice_speed(next);
        crate::settings::save();
        self.audio.set_speed(next);
        cx.notify();
    }

    /// Переносит состояние плеера в ячейки ленты и, пока играет, обновляет его по таймеру.
    fn sync_audio(&mut self, cx: &mut Context<Self>) {
        let state = self.audio.snapshot();
        self.media.borrow_mut().playback = state;
        cx.notify();
        self.play_next_voice(cx);
        if self.audio_ticking || !state.is_some_and(|s| s.playing) {
            return;
        }
        self.audio_ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
            let more = this.update(cx, |this, cx| {
                let state = this.audio.snapshot();
                this.media.borrow_mut().playback = state;
                this.audio_ticking = state.is_some_and(|s| s.playing);
                cx.notify();
                this.play_next_voice(cx);
                this.audio_ticking
            });
            if !more.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    fn send_staged(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        if self.staged.is_empty() {
            return;
        }
        let caption = self.compose.read(cx).value().to_string();
        if !caption.is_empty() {
            self.compose.update(cx, |s, cx| s.set_value("", window, cx));
            if let Some(chat) = self.selected.filter(|c| !self.threaded(*c)) {
                self.drafts.save(chat, "");
                self.sync_draft(chat, "");
            }
            // Подпись из темы или комментариев не остаётся и их черновиком.
            if let Some((chat, topic)) = self.selected.and_then(|c| Some((c, self.open_topic(c)?))) {
                self.drop_thread_draft(chat, topic);
            }
        }
        let paths = std::mem::take(&mut self.staged);
        let reply_to = self.take_reply();
        let _ = self.dispatch(Cmd::SendFiles { chat, paths, caption, reply_to, root: self.topic_root() });
        cx.notify();
    }

    /// Переспрашивает переписку, если она открыта целиком.
    fn reload_open(&mut self, chat: i64) {
        if self.selected == Some(chat) && !self.threaded(chat) && !self.detached.contains(&chat) {
            let _ = self.tg.cmds.send(Cmd::OpenChat(chat));
        }
    }

    fn upload_strip(&self, chat: i64, cx: &mut Context<Self>) -> Option<Div> {
        let (_, percent) = self.uploading.filter(|u| u.0 == chat)?;
        Some(
            div()
                .mx_3()
                .py_1()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(div().flex_1().min_w_0().truncate().text_color(c(theme::SUB)).child(tf!("Отправка файлов… {percent}%", "Sending files… {percent}%")))
                // На последнем шаге сообщение уже уходит: отменять нечего.
                .children((percent < 99).then(|| {
                    mac::link("upload-cancel", tr("Отменить", "Cancel")).on_click(cx.listener(|this, _, _, _| {
                        let _ = this.tg.cmds.send(Cmd::CancelUpload);
                    }))
                })),
        )
    }

    fn staged_view(&self, cx: &mut Context<Self>) -> Div {
        let files: Vec<(PathBuf, outgoing::Kind)> = self
            .staged
            .iter()
            .map(|p| (p.clone(), outgoing::kind_of(p, std::fs::metadata(p).map_or(0, |m| m.len()))))
            .collect();
        let items: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(i, (path, kind))| {
                let body = if *kind == outgoing::Kind::Photo {
                    div().child(img(crate::photo::file(path.clone())).w(px(96.)).h(px(64.)).object_fit(ObjectFit::Contain))
                } else {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let icon = match kind {
                        outgoing::Kind::Video => IconName::Film,
                        outgoing::Kind::Audio => IconName::Music,
                        _ => IconName::File,
                    };
                    div().max_w(px(220.)).py_2().flex().items_center().gap_2().text_sm().text_color(c(theme::FG))
                        .child(mac::icon(icon, 15., theme::FG).flex_none())
                        .child(div().min_w_0().truncate().child(name))
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(theme::R_BUTTON))
                    .bg(c(theme::PANEL))
                    .child(body)
                    .child(
                        div()
                            .id(("unstage", i))
                            .px_1()
                            .cursor_pointer()
                            .text_color(c(theme::SUB))
                            .child("✕")
                            .on_click(cx.listener(move |this, _, _, cx| this.unstage(i, cx))),
                    )
            })
            .collect();
        let count = files.len();
        let albums = outgoing::albums(files).len();
        let hint = match (count, albums) {
            (1, _) => tr("Отправить? Текст из поля уйдёт подписью.", "Send? The text in the field becomes the caption.").to_string(),
            (_, 1) => tf!("Файлов: {count}, уйдут одним альбомом. Текст из поля станет общей подписью.", "{count} files will go as one album. The text in the field becomes the shared caption."),
            _ => tf!("Файлов: {count}, уйдут частями: {albums}. Подпись достанется первой.", "{count} files will go in {albums} parts. The caption goes with the first."),
        };
        div()
            .mx_3()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(theme::R_BUTTON))
            .bg(c(theme::COMPOSE))
            .child(div().id("staged").max_h(px(180.)).overflow_y_scroll().flex().flex_wrap().gap_2().children(items))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().text_sm().text_color(c(theme::DIALOG_TEXT)).child(hint))
                    .child(self.pill("paste-send", tr("Отправить", "Send"), cx, |this, window, cx| this.send_staged(window, cx))
                        .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| this.open_send_menu(ev.position, cx))))
                    .child(self.pill("paste-cancel", tr("Отмена", "Cancel"), cx, |this, _, cx| this.cancel_staged(cx))),
            )
    }

    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = crate::desktop::pick(cx, PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Some(paths) = rx.await {
                this.update_in(cx, |this, _, cx| this.stage(paths, cx)).ok();
            }
        })
        .detach();
    }

    fn open_menu(&mut self, id: i32, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu_expanded = false;
        if let Some(chat) = self.selected {
            self.menu_chat = chat;
            // Ограничения могли измениться: спрашиваем при каждом открытии, а пока видны прежние.
            let _ = self.tg.cmds.send(Cmd::ReactionsFor { chat });
        }
        // Пузырь не обводим: меню встаёт рядом с ним, и так видно, о каком оно.
        self.picked.set(None);
        self.menu_bubble = beside::find(id, pos);
        self.menu = Some((id, pos));
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.picked.set(None);
            cx.notify();
        }
    }

    /// Панель как в Telegram: ряд реакций сверху и список действий под ним.
    fn menu_view(&self, id: i32, pos: Point<Pixels>, shown: f32, view: Size<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = self.shown.borrow().iter().find(|x| x.id == id).cloned() else {
            return div().into_any_element();
        };
        let is_pinned = self.selected.and_then(|c| self.pinned.get(&c)).is_some_and(|p| p.id == id);
        let reactions = self.reaction_picker(&m, cx);
        let rows = Cell::new(0usize);
        let item = |key: &'static str, label: &str, danger: bool, cx: &mut Context<Self>,
                    on: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
            rows.set(rows.get() + 1);
            div()
                .id(key)
                .px_4()
                .py_2()
                .cursor_pointer()
                .text_color(if danger { c(theme::RED) } else { c(theme::FG) })
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    on(this, window, cx);
                    this.close_menu(cx);
                }))
                .child(label.to_string())
        };
        if m.deleted {
            let text = m.text.clone();
            let only = div()
                .w(px(220.))
                .py_1()
                .rounded(px(theme::R_BOX))
                .bg(c(theme::PANEL))
                .border_1()
                .border_color(c(0x2a2c33))
                .child(item("m-copy", tr("Копировать текст", "Copy text"), false, cx, Box::new(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })))
                .children((!m.history.is_empty()).then(|| item("m-history", tr("История изменений", "Edit history"), false, cx, Box::new(move |this, _, _| this.open_edit_history(id)))))
                .child(item("m-drop", tr("Убрать из переписки", "Remove from chat"), true, cx, Box::new(move |this, _, cx| this.drop_deleted(id, cx))));
            let height = px(10. + 40. * rows.get() as f32);
            let at = beside::place(self.menu_bubble, m.outgoing, pos, size(px(220.), height), view);
            return deferred(anchored().anchor(at.corner).position(at.at).snap_to_window_with_margin(px(8.)).child(div().occlude().opacity(shown).child(only)))
                .with_priority(10)
                .into_any_element();
        }
        let mut list = div()
            .w(px(220.))
            .py_1()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(0x2a2c33))
            .overflow_hidden()
            // На сообщения из старой группы (до преобразования в супергруппу) ответить нельзя.
            .children((!crate::migrated::is_old(id)).then(|| item("m-reply", tr("Ответить", "Reply"), false, cx, Box::new(move |this, window, cx| {
                this.end_edit(window, cx);
                this.reply = Some(id);
            }))))
            .child(item("m-pin", if is_pinned { tr("Открепить", "Unpin") } else { tr("Закрепить", "Pin") }, false, cx, Box::new(move |this, _, _| {
                if let Some(chat) = this.selected {
                    let _ = this.tg.cmds.send(Cmd::Pin { chat, id, pin: !is_pinned });
                }
            })));
        if !m.history.is_empty() {
            list = list.child(item("m-history", tr("История изменений", "Edit history"), false, cx, Box::new(move |this, _, _| this.open_edit_history(id))));
        }
        list = list.child(item("m-select", tr("Выбрать", "Select"), false, cx, Box::new(move |this, window, cx| {
            this.end_edit(window, cx);
            this.start_selection(id, cx);
        })));
        list = list.child(item("m-forward", tr("Переслать", "Forward"), false, cx, Box::new(move |this, window, cx| {
            if let Some(chat) = this.selected {
                this.selection.borrow_mut().forward.clear();
                this.forwarding = Some((chat, id));
                this.forward_search.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    // Фокус в поиск: сразу можно набирать, и Esc доходит до окна.
                    s.focus(window, cx);
                });
            }
        })));
        // Единственный путь, которым фото попадает в папки пользователя.
        // Картинка-файл, которую не показываем в ленте (GIF, HEIC, очень большая), после открытия
        // тоже лежит в кэше, и сохранить её можно так же.
        let cached = m.media.as_ref().and_then(|i| {
            let st = self.media.borrow();
            let path = match i.kind {
                MediaKind::Photo => st.previews.get(&(m.chat_id, id)).or_else(|| st.done.get(&(m.chat_id, id))),
                MediaKind::File => st.done.get(&(m.chat_id, id)).filter(|p| p.starts_with(std::env::temp_dir())),
                _ => None,
            };
            path.map(|p| (i, p.clone()))
        });
        if let Some((info, path)) = cached {
            let stem = photo_stem(&info.label);
            list = list.child(item("m-save", tr("Сохранить", "Save"), false, cx, Box::new(move |this, _, _| {
                if let Err(e) = save_to_downloads(&path, &stem) {
                    this.error = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}"));
                }
            })));
        }
        if !m.text.is_empty() {
            let text = m.text.clone();
            list = list.child(item("m-translate", self.translate_label(&m), false, cx, Box::new(move |this, _, cx| {
                if let Some(chat) = this.selected {
                    this.translate_click(chat, id, &text, cx);
                }
            })));
        }
        if !m.text.is_empty() {
            let text = m.text.clone();
            list = list.child(item("m-copy", tr("Копировать текст", "Copy text"), false, cx, Box::new(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            })));
        }
        for (key, label, action) in self.poll_actions(&m) {
            list = list.child(item(key, label, false, cx, Box::new(move |this, _, _| this.poll_action(action, id))));
        }
        if m.outgoing {
            let text = crate::markup::unparse(&m.text, &m.spans);
            if m.can_edit() {
                list = list.child(item("m-edit", tr("Изменить", "Edit"), false, cx, Box::new(move |this, window, cx| {
                    this.reply = None;
                    this.begin_edit(id, text.clone(), window, cx);
                })));
            }
            list = list
                .child(item("m-del", tr("Удалить", "Delete"), true, cx, Box::new(move |this, _, _| {
                    if let Some(chat) = this.selected {
                        this.ask_delete(chat, vec![id]);
                    }
                })));
        }
        // Ряд реакций шире списка: по нему и решаем, помещается ли меню сбоку.
        let need = match (&reactions, self.menu_expanded) {
            (Some(_), true) => size(px(318.), px(266.)),
            (Some(_), false) => size(px(318.), px(52. + 10. + 40. * rows.get() as f32)),
            (None, _) => size(px(220.), px(10. + 40. * rows.get() as f32)),
        };
        let at = beside::place(self.menu_bubble, m.outgoing, pos, need, view);
        // Затемнения нет: пустая подложка ловит клики снаружи и закрывает меню.
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_menu(cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_menu(cx)))
                // `anchored` сдвигает меню внутрь окна, если у края оно не помещается.
                .child(
                    anchored().anchor(at.corner).position(at.at).snap_to_window_with_margin(px(8.)).child(
                        div()
                            .flex()
                            .flex_col()
                            .map(|d| if at.right { d.items_end() } else { d.items_start() })
                            .gap_2()
                            .relative()
                            .top(px((shown - 1.0) * 8.0))
                            .opacity(shown)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children(reactions)
                            // Раскрытый набор занимает место действий.
                            .children((!self.menu_expanded).then_some(list)),
                    ),
                ),
        )
        .with_priority(10)
        .into_any_element()
    }

    /// Ряд частых реакций с кнопкой «ещё», а по ней — все разрешённые.
    fn reaction_picker(&self, m: &Msg, cx: &mut Context<Self>) -> Option<AnyElement> {
        const CELL: f32 = 34.;
        let chat = self.menu_chat;
        // Ответ про другой чат сюда не попадает: набор берётся по чату самого меню.
        if self.selected != Some(chat) || m.service.is_some() {
            return None;
        }
        let (quick, all) = crate::reactions::for_message(self.offers.get(&chat)?, &m.reactions);
        if quick.is_empty() {
            return None;
        }
        let expanded = self.menu_expanded;
        let more = !expanded && all.len() > quick.len();
        let shown = if expanded { all } else { quick };
        let id = m.id;
        let cells: Vec<AnyElement> = shown
            .into_iter()
            .enumerate()
            .map(|(i, emoji)| {
                let mine = m.reactions.iter().any(|r| r.emoji == emoji && r.mine);
                let face = match crate::reactions::custom_id(&emoji) {
                    Some(n) => match self.media.borrow().emoji.picture(n) {
                        Some(picture) => img(picture).size(px(24.)).object_fit(ObjectFit::Contain).into_any_element(),
                        None => "✨".into_any_element(),
                    },
                    None => emoji.clone().into_any_element(),
                };
                div()
                    .id(("re", i))
                    .size(px(CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(if mine { c(theme::DIALOG_ACTIVE) } else { c(theme::PANEL) })
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.react(chat, id, emoji.clone(), mine, expanded);
                        this.close_menu(cx);
                    }))
                    .child(face)
                    .into_any_element()
            })
            .collect();
        let panel = div()
            .flex()
            .gap_1()
            .px_2()
            .py_1()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(0x2a2c33));
        Some(if expanded {
            panel
                .flex_wrap()
                .w(px(8. * CELL + 7. * 4. + 18.))
                .id("re-all")
                .max_h(px(264.))
                .overflow_y_scroll()
                .children(cells)
                .into_any_element()
        } else {
            panel
                .children(cells)
                .children(more.then(|| {
                    mac::icon_button("re-more", IconName::ChevronDown).on_click(cx.listener(|this, _, _, cx| {
                        this.menu_expanded = true;
                        cx.notify();
                    }))
                }))
                .into_any_element()
        })
    }

    /// Реакция уходит только в тот чат, для которого её предлагали, и только пока он открыт.
    fn react(&self, chat: i64, id: i32, emoji: String, remove: bool, recent: bool) {
        if self.selected == Some(chat) {
            let _ = self.tg.cmds.send(Cmd::React { chat, id, emoji, remove, recent });
        }
    }

    fn picked_msg(&self) -> Option<Msg> {
        let id = self.picked.get()?;
        self.shown.borrow().iter().find(|m| m.id == id).cloned()
    }

    // ---- отрисовка ----

    /// Ошиблись номером или аккаунтом: вернуться к первому шагу без перезапуска.
    fn change_number(&self, cx: &mut Context<Self>) -> AnyElement {
        mac::link("login-back", tr("Изменить номер", "Change the number"))
            .on_click(cx.listener(|this, _, _, _| {
                let _ = this.tg.cmds.send(Cmd::QrCancel);
            }))
            .into_any_element()
    }

    fn login_view(&self, title: &str, input: &Entity<InputState>, kind: u8, extra: Option<AnyElement>, cx: &mut Context<Self>) -> Div {
        div().size_full().flex().items_center().justify_center().child(
            div()
                .w(px(340.))
                .flex()
                .flex_col()
                .gap_3()
                .child(div().flex().justify_center().child(mac::logo()))
                .child(div().flex().justify_center().text_2xl().font_weight(FontWeight::SEMIBOLD).child("ciel"))
                .child(div().w_full().text_center().pb_2().text_color(c(theme::SUB)).child(title.to_string()))
                .child(mac::field(input))
                .child(mac::primary("login-next", tr("Продолжить", "Continue"))
                    .on_click(cx.listener(move |this, _, window, cx| this.submit(kind, window, cx))))
                .children(extra)
                .children(
                    self.error.as_deref().map(|e| div().w_full().text_center().text_sm().text_color(c(theme::RED)).child(crate::errors::friendly(e))),
                ),
        )
    }

    fn chat_row(&self, chat: &Chat, cx: &mut Context<Self>) -> impl IntoElement {
        let id = chat.id;
        // Пока открыты комментарии, в списке подсвечен их канал.
        let active = self.selected == Some(id) || self.comments.thread.as_ref().is_some_and(|t| t.channel == id && self.selected == Some(t.chat));
        let avatar = self.avatars.get(&id).filter(|_| !privacy::on()).cloned();
        let preview = if self.is_typing(id) { tr("печатает…", "typing…").to_string() } else { chat.last_text.replace('\n', " ") };
        div()
            .id(("chat", id as usize))
            .flex()
            .gap_3()
            .items_center()
            .px_2()
            .mx_2()
            .rounded(px(theme::R_BOX))
            .cursor_pointer()
            .when(active, |d| d.bg(c(theme::DIALOG_ACTIVE)))
            .hover(|s| s.bg(c(if active { theme::DIALOG_ACTIVE } else { theme::DIALOG_OVER })))
            .on_click(cx.listener(move |this, _, window, cx| this.open_row(id, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.chat_menu = Some((id, ev.position));
                cx.notify();
            }))
            .child(self.chat_avatar(id, &chat.name, avatar, if active { theme::DIALOG_ACTIVE } else { theme::PANEL }, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(rems(crate::extras::density().row().0))
                    .py_1()
                    .flex()
                    .flex_col()
                    .relative()
                    // Разделитель начинается после аватара, как в macOS. Справа он кончается там,
                    // где начинается скругление строки: иначе его край торчит из-за угла выделения.
                    // У выделенной строки нет и черты строки выше: она лежит прямо на кромке выделения.
                    .children(active.then(|| div().absolute().top(px(-1.)).left_0().right_0().h(px(1.)).bg(c(theme::PANEL))))
                    .children((!active).then(|| div().absolute().bottom_0().left_0().right(px(theme::R_BOX - 8.)).h(px(1.)).bg(c(theme::BORDER))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::FG)).child(chat.name.clone()))
                            .children(chat.muted.then(|| mac::icon(IconName::VolumeOff, 13., theme::SUB)))
                            .child(div().flex_1())
                            .child(div().flex_none().text_xs().text_color(c(theme::SUB)).child(crate::days::in_list(chat.last_date, crate::days::now(), crate::model::local_offset_secs(), crate::settings::english()))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .line_height(rems(1.2))
                                    .max_h(rems(1.2 * crate::extras::density().row().2 as f32))
                                    .overflow_hidden()
                                    .line_clamp(crate::extras::density().row().2)
                                    .text_ellipsis()
                                    .text_color(c(theme::DIALOG_TEXT))
                                    .child(preview),
                            )
                            .children(self.mentions.contains(&chat.id).then(|| {
                                div().flex_none().min_w(px(20.)).flex().justify_center().rounded_full().bg(c(theme::FG)).text_color(c(theme::OUT_FG)).text_xs().child("@")
                            }))
                            .children((chat.unread > 0 || chat.unread_mark).then(|| {
                                div()
                                    .flex_none()
                                    .min_w(px(20.))
                                    .px_2()
                                    .flex()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(c(if chat.muted { theme::BADGE_MUTED } else { theme::FG }))
                                    .text_color(c(theme::OUT_FG))
                                    .text_xs()
                                    .child(if chat.unread > 0 { chat.unread.to_string() } else { "•".to_string() })
                            }))
                            // Значок закрепления стоит там, где нет счётчика.
                            .children((chat.pinned && chat.unread == 0 && !chat.unread_mark && !self.mentions.contains(&chat.id)).then(|| mac::icon(IconName::Pin, 14., theme::SUB))),
                    ),
            )
    }

    /// Отправка, которую нельзя молча потерять при закрытии.
    fn dispatch(&mut self, cmd: Cmd) {
        crate::tg::unsent::queued(&cmd);
        let _ = self.tg.cmds.send(cmd);
    }

    fn pill(&self, id: &'static str, label: &str, cx: &mut Context<Self>,
            on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Stateful<Div> {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded(px(theme::R_BUTTON))
            .bg(c(theme::DIALOG_ACTIVE))
            .text_sm()
            .text_color(c(theme::FG))
            .cursor_pointer()
            .hover(|s| s.bg(c(0x2e3037)))
            .on_click(cx.listener(move |this, _, window, cx| on(this, window, cx)))
            .child(label.to_string())
    }

    fn cancel_download(&mut self, key: audio::Key, cx: &mut Context<Self>) {
        let _ = self.tg.cmds.send(Cmd::CancelDownload { chat: key.0, id: key.1 });
        {
            let mut st = self.media.borrow_mut();
            st.busy.remove(&key);
            st.progress.remove(&key);
        }
        // Чтобы скачанное в последний миг не открылось само.
        if self.video_wanted == Some(key) {
            self.video_wanted = None;
        }
        self.audio.forget(key);
        self.sync_audio(cx);
        self.refresh_list(false, false, cx);
    }

    fn emoji_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let (tabs, picks) = (cx.entity().downgrade(), cx.entity().downgrade());
        let (sends, redraws) = (cx.entity().downgrade(), cx.entity().downgrade());
        let (state, cmds) = (self.sticker_tab.clone(), self.tg.cmds.clone());
        crate::emoji::panel(
            self.emoji_tab,
            std::rc::Rc::new(move |tab, cx: &mut App| {
                tabs.update(cx, |this, cx| {
                    if tab == crate::emoji::STICKERS {
                        this.sticker_tab.borrow_mut().reopen();
                    }
                    this.emoji_tab = tab;
                    cx.notify();
                })
                .ok();
            }),
            std::rc::Rc::new(move |emoji, window: &mut Window, cx: &mut App| {
                picks
                    .update(cx, |this, cx| {
                        // Вставляется туда, где стоит курсор; фокус остаётся в поле.
                        this.compose.update(cx, |s, cx| {
                            s.insert(emoji, window, cx);
                            s.focus(window, cx);
                        });
                    })
                    .ok();
            }),
            move || {
                sticker_tab::view(
                    &state,
                    &cmds,
                    std::rc::Rc::new(move |id, cx: &mut App| {
                        sends.update(cx, |this, cx| this.send_sticker(id, cx)).ok();
                    }),
                    std::rc::Rc::new(move |cx: &mut App| {
                        redraws.update(cx, |_, cx| cx.notify()).ok();
                    }),
                )
            },
        )
    }

    fn send_sticker(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        let reply_to = self.take_reply();
        let _ = self.dispatch(Cmd::SendSticker { chat, id, reply_to });
        cx.notify();
    }

    /// Чаты открытой папки, подходящие под поиск, в порядке списка.
    fn main_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.stories_fetch();
        let q = self.search.read(cx).value().to_lowercase();
        let mut listed = listed_chats(&self.chats, &self.folders, self.folder, &q);
        let found = self.found_rows(&q, &listed);
        listed.extend(found.iter());
        // Чаты, поменявшиеся местами, переезжают; другая папка или поиск — просто другой список.
        let ids: Vec<i64> = listed.iter().map(|ch| ch.id).collect();
        let time = if cx.reduce_motion() { std::time::Duration::ZERO } else { theme::WRAP };
        let offsets = self.motion.chats.offsets(motion::list_key(self.folder, &q), &ids, std::time::Instant::now(), time);
        if offsets.iter().any(|o| *o != 0.0) {
            window.request_animation_frame();
        }
        // Строим только строки, попавшие в окно: при тысяче чатов иначе каждый кадр строилась бы вся тысяча.
        let count = listed.len();
        let own = self.folder.checked_sub(1).and_then(|i| self.folders.get(i));
        let row_rems = crate::extras::density().row().0;
        let row_height = f32::from(window.rem_size()) * row_rems;
        let archive_row = self.archive_row_shown(&q);
        let above = if self.stories.row_shown { stories::ROW } else { 0. } + if archive_row { Self::archive_row_height(row_height) } else { 0. };
        let view = f32::from(self.stories.scroll.bounds().size.height);
        let view = if view > 0. { view } else { f32::from(window.viewport_size().height) };
        let near = motion::visible(-f32::from(self.stories.scroll.offset().y) - above, view, row_height, count);
        let seen: Vec<(usize, f32, Chat)> = listed
            .iter()
            .enumerate()
            .zip(offsets)
            // Переезжающую строку рисуем и там, где она сейчас, а не только на новом месте.
            .filter(|((i, _), offset)| near.contains(i) || (*offset != 0. && near.contains(&((*i as f32 + offset).max(0.) as usize))))
            .map(|((i, ch), offset)| {
                let mut ch = privacy::chat(privacy::on(), ch);
                if let Some(f) = own {
                    ch.pinned = f.pinned.contains(&ch.id);
                }
                if !privacy::on() && self.filters.list.borrow().matches(ch.id, &ch.last_text) {
                    ch.last_text = tr("Скрыто фильтром", "Hidden by a filter").into();
                }
                (i, offset, ch)
            })
            .collect();
        let rows: Vec<(usize, f32, AnyElement)> =
            seen.iter().map(|(i, offset, ch)| (*i, *offset, self.chat_row(ch, cx).into_any_element())).collect();

        let hits = self.hit_rows(cx);
        let in_settings = self.settings_open;
        // Ряд историй только над всеми чатами: не в папке и не в поиске.
        let plain_list = !in_settings && !self.contacts_open && (self.folder == 0 || self.folder == ARCHIVE) && q.is_empty();
        let story_row = if plain_list { self.story_row(cx) } else { None };
        self.stories.row_shown = story_row.is_some();
        let story_stack = if story_row.is_some() { self.story_stack(cx) } else { None };
        let header = div()
            .h(px(48.))
            .flex_none()
            .px_3()
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().gap_2().font_weight(FontWeight::SEMIBOLD).children(story_stack).child(
                    if in_settings {
                        tr("Настройки", "Settings")
                    } else if let Some(state) = link_title(self.link) {
                        state
                    } else if self.contacts_open {
                        tr("Контакты", "Contacts")
                    } else if self.folder == ARCHIVE {
                        tr("Архив чатов", "Archived Chats")
                    } else {
                        tr("Чаты", "Chats")
                    },
                ),
            )
            .child(div().flex().items_center().gap_2().child(mac::traffic_lights()).children((!in_settings && !self.contacts_open && self.folder == ARCHIVE).then(|| {
                mac::icon_button("archive-back", IconName::ChevronLeft).on_click(cx.listener(|this, _, _, cx| this.open_archive(false, cx)))
            })))
            .children((!in_settings && !self.contacts_open && self.folder != ARCHIVE).then(|| {
                let story = (crate::settings::stories() && !privacy::on()).then(|| {
                    mac::icon_button("open-new-story", IconName::Plus)
                        .on_click(cx.listener(|this, _, window, cx| this.open_story_post(window, cx)))
                });
                let chat = mac::icon_button("open-new-chat", IconName::SquarePen)
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_chat(window, cx)));
                div().flex().gap_1().children(story).child(chat)
            }));
        let search = div()
            .mx_3()
            .mb_1()
            .pl_3()
            .py_1()
            .flex()
            .items_center()
            .gap_1()
            .rounded_full()
            .bg(c(theme::SEARCH_BG))
            .border_1()
            .border_color(c(theme::BORDER))
            .child(mac::icon(IconName::Search, 15., theme::SUB))
            .child(div().flex_1().child(Input::new(&self.search).appearance(false).bordered(false)));
        // Папки: подписи с чертой под выбранной.
        let tabs = (!self.folders.is_empty() && self.folder != ARCHIVE).then(|| {
            let mut tabs = div().id("folders").flex_none().px_3().flex().gap_4().overflow_x_scroll().border_b_1().border_color(c(theme::BORDER));
            let mut names = vec![tr("Все чаты", "All Chats").to_string()];
            names.extend(self.folders.iter().map(|f| f.title.clone()));
            for (i, name) in names.into_iter().enumerate() {
                let active = self.folder == i;
                let badge = crate::badges::folder(&self.chats, i.checked_sub(1).and_then(|i| self.folders.get(i)), &self.mentions);
                tabs = tabs.child(
                    div()
                        .id(("folder", i))
                        .flex_none()
                        .pt_1()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .cursor_pointer()
                        .text_color(if active { c(theme::FG) } else { c(theme::SUB) })
                        .hover(|s| s.text_color(c(theme::FG)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.folder = i;
                            cx.notify();
                        }))
                        .child(div().flex().items_center().gap_1().child(name).children(badge.map(|(n, quiet)| {
                            div().px(px(5.)).rounded_full().bg(c(if quiet { theme::BADGE_MUTED } else { theme::FG })).text_color(c(theme::OUT_FG)).text_xs().child(n.to_string())
                        })))
                        .child(div().relative().h(px(3.)).child(motion::Highlight { on: active, color: theme::FG })),
                );
            }
            tabs
        });
        // Архив — первая строка списка, прокручивается вместе с ним.
        let archive = archive_row.then(|| self.archive_row(cx));
        let sidebar = div()
            .w(px(340.))
            .h_full()
            .flex_none()
            .relative()
            .flex()
            .flex_col()
            .rounded(px(theme::R_PANEL))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(theme::BORDER))
            .overflow_hidden()
            .child(header);
        // Чаты, контакты и настройки въезжают с той стороны, где их кнопка внизу.
        let side = if in_settings { 2 } else if self.contacts_open { 0 } else { 1 };
        let from = self.motion.side(side);
        let still = self.screen_gen == 0 && from == 0.0;
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .relative()
            .map(|d| {
                if in_settings {
                    d.child(self.settings_sidebar(cx))
                } else if self.contacts_open {
                    d.child(self.contacts_sidebar(cx))
                } else {
                    d.child(search)
                        .children(tabs)
                        // Отступ внизу, чтобы последний чат не прятался под панелью.
                        .child(div().id("chats").flex_1().min_h_0().pt_1().pb(px(70.)).overflow_y_scroll().track_scroll(&self.stories.scroll).children(story_row).children(archive).child(motion::moving_list(rows, count, row_rems, theme::PANEL)).children(hits))
                }
            });
        let sidebar = sidebar
            .child(motion::enter(body, ("sidebar", side), theme::FADE, move |el, t| {
                let t = if still { 1.0 } else { t };
                el.opacity(t).left(px((1.0 - t) * 16.0 * from))
            }))
            .child(self.bottom_bar(cx));

        // Строка ленты: пузырь с ответом, пометкой «изменено» и подсветкой выбранного.
        let shown = self.shown.clone();
        let picked = self.picked.clone();
        let media_state = self.media.clone();
        let filter_list = self.filters.list.clone();
        let translations = self.translations.clone();
        let this = cx.entity().downgrade();
        let answers = self.replies.sources.clone();
        let row_motion = self.rows.clone();
        let selection = self.selection.clone();
        let chat_open = self.selected.unwrap_or_default();
        let in_replies = chat_open == crate::replies::CHAT;
        let in_group = in_replies || self.comments.on(chat_open) || self.chats.iter().any(|ch| ch.id == chat_open && ch.kind == ChatKind::Group);
        // В комментариях своя отметка: черту и «прочитано» всей группы они не трогают.
        let in_thread = self.comments.on(chat_open);
        // Посты канала идут слева, под его именем и с кнопкой пересылки сбоку.
        let channel = self.chats.iter().find(|ch| ch.id == chat_open && ch.kind == ChatKind::Channel && !in_thread).map(|ch| privacy::chat_name(privacy::on(), ch));
        let chat_title = self.chats.iter().find(|ch| ch.id == chat_open).map(|ch| ch.name.clone()).unwrap_or_default();
        let replied: HashMap<i32, Msg> = self.replied.iter().filter(|((c, _), _)| *c == chat_open).map(|((_, id), m)| (*id, m.clone())).collect();
        let line = self.reading.line.filter(|(c, _)| *c == chat_open && !in_thread).map(|(_, id)| id);
        let mark = self.reading.mark(chat_open);
        let detached = self.detached.contains(&chat_open);
        let list = MessageScroller::new("history", self.scroller.clone(), move |ix, window, cx| {
            // Список сообщает только о смене «прокручено / внизу», но не о том, что дошли до начала.
            // Поэтому спрашиваем о старых, когда рисуются первые строки.
            if ix < 3 {
                let this = this.clone();
                cx.defer(move |cx| {
                    this.update(cx, |this, cx| this.check_top(cx)).ok();
                });
            }
            let all = shown.borrow();
            if detached && ix + 4 > all.len() {
                let this = this.clone();
                cx.defer(move |cx| {
                    this.update(cx, |this, _| this.load_newer()).ok();
                });
            }
            // Просвет между сообщениями ставим сами: у пустой строки альбома его быть не должно.
            let last = ix + 1 == all.len();
            let spaced = move |el: AnyElement| if last { el } else { div().w_full().pb(px(2.)).child(el).into_any_element() };
            let Some(mut m) = all.get(ix).cloned() else { return div().into_any_element() };
            // Сообщение перед этим (перед всем альбомом): от него зависят дата и имя автора.
            let mut first = ix;
            // Альбом рисуется целиком в строке своего последнего сообщения, остальные строки пустые.
            let mut members = Vec::new();
            if let Some(range) = album::group_of(&all, ix) {
                if ix + 1 != range.end {
                    return div().into_any_element();
                }
                first = range.start;
                members = all[range].to_vec();
                m = album::representative(&members);
            }
            let before = first.checked_sub(1).and_then(|i| all.get(i));
            let offset = crate::model::local_offset_secs();
            let head = all.get(first).unwrap_or(&m);
            let day = crate::days::starts_day(before, head, offset)
                .then(|| crate::days::separator(head.date, crate::days::now(), offset, crate::settings::english()));
            let author = (in_group && crate::days::shows_author(before, head, offset)).then(|| head.sender.clone());
            // Слева от чужих сообщений в группе — место под фото; само фото у последнего из подряд.
            let face = (in_group && !m.outgoing && m.service.is_none()).then(|| {
                let shown = !privacy::on() && crate::days::ends_run(&m, all.get(ix + 1), offset);
                shown.then(|| (m.sender_id, m.sender.clone()))
            });
            let spaced = move |el: AnyElement| match day {
                Some(day) => div().w_full().flex().flex_col().child(day_line(day)).child(spaced(el)).into_any_element(),
                None => spaced(el),
            };
            let unread_above = line == Some(head.id);
            let spaced = move |el: AnyElement| {
                if unread_above {
                    div().w_full().flex().flex_col().child(unread::line()).child(spaced(el)).into_any_element()
                } else {
                    spaced(el)
                }
            };
            // Самое новое входящее в строке: по нему двигается отметка «прочитано».
            let seen = members.iter().chain([&m]).filter(|x| !in_thread && !x.outgoing && x.id > mark).map(|x| x.id).max();
            {
                // Альбом прячется целиком, если подходит подпись любого из его сообщений.
                let filters = filter_list.borrow();
                let hidden = |x: &&Msg| filters.hides(x.chat_id, x.id, x.outgoing, &x.text);
                if let Some(x) = members.iter().chain([&m]).find(hidden) {
                    return spaced(filters::placeholder(x.chat_id, x.id, &this).into_any_element());
                }
            }
            privacy::message(privacy::on(), &mut m);
            // Комментарии альбома числятся за одним из его сообщений.
            let discussed = members.iter().chain([&m]).find_map(|x| Some((x.chat_id, x.id, x.replies?)));
            let part = m.quote.as_ref().map(|q| format!("«{}»", privacy::preview(privacy::on(), short(&q.replace('\n', " "), 60))));
            let quote = m.reply_to.map(|rid| {
                let found = all.iter().find(|x| x.id == rid).or_else(|| replied.get(&rid));
                let fallback = if rid == 0 { tr("Ответ на сообщение из другого чата", "Reply to a message from another chat") } else { tr("Ответ на сообщение", "Reply to a message") };
                let mut q = post::Quoted { id: rid, name: String::new(), text: fallback.to_string(), thumb: None, seed: m.chat_id };
                if let Some(x) = found {
                    if filter_list.borrow().hides(x.chat_id, x.id, x.outgoing, &x.text) {
                        q.text = tr("Скрыто фильтром", "Hidden by a filter").to_string();
                    } else {
                        q.text = privacy::preview(privacy::on(), short(&x.quote_line(), 100));
                        if !privacy::on() {
                            q.name = if x.outgoing && channel.is_none() {
                                tr("Вы", "You").to_string()
                            } else if x.sender.is_empty() {
                                chat_title.clone()
                            } else {
                                x.sender.clone()
                            };
                            q.thumb = post::thumb(x, &media_state.borrow());
                        }
                        // Цвет имени тот же, что у автора над пузырём.
                        q.seed = if x.sender_id != 0 { x.sender_id } else { crate::days::name_seed(&q.name) };
                    }
                }
                if let Some(part) = part.clone() {
                    q.text = part;
                }
                q
            });
            drop(all);
            // В «Ответах» номер в заголовке относится к группе: цитата своя, а пометки «переслано» нет.
            let answered = in_replies && m.forwarded.is_some();
            let quote = if in_replies {
                m.forwarded = None;
                answers.get(&m.id).map(|s| {
                    let line = |text: &str| privacy::preview(privacy::on(), short(&text.replace('\n', " "), 60));
                    let name = line(&s.group);
                    let seed = crate::days::name_seed(&name);
                    post::Quoted { id: -m.id, name, text: line(&s.text), thumb: None, seed }
                })
            } else {
                quote
            };
            let post = channel.as_ref().filter(|_| m.service.is_none() && !in_replies);
            if post.is_some() {
                m.outgoing = false;
            }
            let id = m.id;
            let weak = this.clone();
            let (w_close, w_open) = (weak.clone(), weak.clone());
            let card = link_card(&m, &media_state.borrow());
            let card = translate::under(&translations.borrow(), &m, card);
            let text = (!m.text.is_empty()).then(|| message_text(&m, &media_state.borrow(), &weak));
            let (mut visual, mut extra) = (None, None);
            if !members.is_empty() {
                let (state, weak) = (media_state.clone(), weak.clone());
                let draw = move |corners| album::grid(&members, &state.borrow(), &weak, corners);
                visual = Some(Visual { width: album::WIDTH, draw: Box::new(draw) });
            } else if let Some(mi) = m.media.as_ref().filter(|i| i.kind == MediaKind::Photo) {
                // С подписью или шапкой пузырь не бывает уже строки текста.
                let framed = author.is_some() || text.is_some() || card.is_some() || quote.is_some() || m.forwarded.is_some() || !m.reactions.is_empty();
                let size = crate::photo::frame(mi.w, mi.h, framed);
                let (state, weak, m) = (media_state.clone(), weak.clone(), m.clone());
                let draw = move |corners| album::tile(&m, size, &state.borrow(), &weak, corners);
                visual = Some(Visual { width: size.0, draw: Box::new(draw) });
            } else {
                extra = media_block(&m, &media_state.borrow(), &weak);
            }
            let key = (m.chat_id, id);
            let m_selectable = m.service.is_none();
            let pop = row_motion.borrow().pop(key);
            let under = bots::inline(&m, &media_state.borrow().pressed, &weak);
            let foot = discussed.map(|(channel, post, replies)| {
                let app = this.upgrade();
                let faces: Vec<(i64, String, Option<PathBuf>)> = replies
                    .repliers
                    .into_iter()
                    .filter(|id| *id != 0 && !privacy::on())
                    .map(|id| {
                        let app = app.as_ref().map(|a| a.read(cx));
                        let name = app.and_then(|a| a.face_names.get(&id).cloned()).unwrap_or_default();
                        (id, name, app.and_then(|a| a.avatars.get(&id).cloned()))
                    })
                    .collect();
                comments::bar(channel, post, replies, faces, &weak)
            });
            let side = post.map(|_| post::forward_button(m.chat_id, id, &weak));
            let under = if answered { Some(replies::bar(id, &weak)) } else { under };
            let author = post.cloned().or(author).filter(|_| !privacy::on() && !in_replies);
            let picture = face.as_ref().and_then(|f| f.as_ref()).and_then(|(id, _)| this.upgrade()?.read(cx).avatars.get(id).cloned());
            let custom = |n| media_state.borrow().emoji.picture(n);
            let row = bubble(&m, author, quote, picked.get() == Some(id), visual, extra, card, &weak, text, foot, under, side, pop, &custom)
                .id(("msg", id as usize))
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let twice = ev.click_count == 2;
                    w_close
                        .update(cx, |this, cx| {
                            this.close_menu(cx);
                            if twice {
                                this.double_click(id, window, cx);
                            }
                        })
                        .ok();
                })
                .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    let pos = ev.position;
                    w_open.update(cx, |this, cx| this.open_menu(id, pos, cx)).ok();
                })
                .into_any_element();
            let row = match face {
                Some(face) => {
                    let face = face.map(|(id, name)| mac::avatar(id, &name, picture, 32.));
                    div().w_full().flex().items_end().child(div().flex_none().w(px(44.)).pl(px(12.)).pb(px(2.)).children(face)).child(div().flex_1().min_w_0().child(row)).into_any_element()
                }
                None => row,
            };
            let sel = selection.borrow();
            let row = if sel.active_in(chat_open) && m_selectable {
                select::selectable(row, id, sel.has(id), &this)
            } else {
                row
            };
            drop(sel);
            let row = rows::row(&row_motion, key, spaced(row), window);
            match seen {
                Some(id) => unread::watch(row, chat_open, id, this.clone()),
                None => row,
            }
        })
        .jump_button(false)
        .with_row_style(StyleRefinement::default().pb_0());

        // Панель действий над полем ввода.
        let mut strip = div().px_4().flex().flex_wrap().gap_2().items_center();
        let mut has_strip = false;
        let mut context = None;
        if let Some(rid) = self.reply {
            let t = self.shown.borrow().iter().find(|x| x.id == rid).map(|x| short(&x.line(), 80));
            context = Some(match self.quoted_part() {
                Some(part) => tf!("Цитата: «{}»", "Quote: “{}”", privacy::preview(privacy::on(), short(&part.replace('\n', " "), 80))),
                None => tf!("Ответ: {}", "Reply: {}", privacy::preview(privacy::on(), t.unwrap_or_default())),
            });
        } else if self.editing.is_some() {
            context = Some(tr("Изменение сообщения", "Editing a message").to_string());
        }
        if let Some(text) = context {
            has_strip = true;
            strip = strip
                .child(div().flex_1().truncate().text_sm().text_color(c(theme::SUB)).child(text))
                .children(self.quote_link(cx))
                .child(self.pill("act-cancel", tr("Отмена", "Cancel"), cx, |this, window, cx| {
                    this.cancel_edit(window, cx);
                    this.reply = None;
                    cx.notify();
                }));
        }

        // Ушли из переписки, где писали голосовое: запись отменяется.
        if let Some(rec) = &self.voice {
            if self.selected != Some(rec.chat) || self.settings_open || self.info_open || self.topic_root() != rec.topic {
                self.voice = None;
            }
        }

        // Ушли из переписки с играющим кружком: он замолкает.
        if self.circle.as_ref().is_some_and(|p| self.selected != Some(p.key.0) || self.settings_open || self.info_open) {
            self.stop_circle(cx);
        }

        if !self.info_open || self.settings_open || self.selected != Some(self.shared.chat) {
            self.shared.close();
            self.shared_menu = None;
        }

        let pane = match self.selected {
            _ if self.settings_open => self.settings_pane(cx),
            None => div()
                .flex_1()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(div().absolute().top_0().left_0().w_full().h(px(48.)).window_control_area(WindowControlArea::Drag))
                .child(mac::capsule().px_4().py_1().text_sm().text_color(c(theme::DIALOG_TEXT)).child(tr(
                    "Выберите чат, чтобы начать переписку",
                    "Select a chat to start messaging",
                ))),
            Some(id) if self.info_open && self.manage.open(id) => self.manage_pane(id, cx),
            Some(id) if self.info_open => {
                let title = self.chats.iter().find(|ch| ch.id == id).map(|ch| privacy::chat_name(privacy::on(), ch)).unwrap_or_default();
                self.profile_pane(id, &title, cx)
            }
            Some(id) if self.shows_topics(id) => self.topics_pane(id, cx),
            Some(id) => {
                let title = self
                    .chats
                    .iter()
                    .find(|ch| ch.id == id)
                    .map(|ch| privacy::chat_name(privacy::on(), ch))
                    .unwrap_or_default();
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .flex()
                    .flex_col()
                    .children(extras::wallpaper())
                    .child(self.chat_header(id, &title, cx))
                    .child(motion::Glide::new("slot-search", self.search_open.then(|| {
                        mac::capsule()
                            .mx_3()
                            .mb_1()
                            .px_3()
                            .py_1()
                            .child(Input::new(&self.msg_search).appearance(false).bordered(false))
                    })))
                    .child(motion::Glide::new("slot-pinned", self.pinned.get(&id).filter(|_| !self.comments.on(id)).map(|p| {
                        let pin = p.id;
                        div()
                            .id("pinned-banner")
                            .cursor_pointer()
                            .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                            .on_click(cx.listener(move |this, _, _, cx| this.jump_to(pin, cx)))
                            .mx_3()
                            .mb_1()
                            .px_4()
                            .py_2()
                            .rounded(px(18.))
                            .bg(c(theme::COMPOSE))
                            .border_1()
                            .border_color(c(theme::BORDER))
                            .text_sm()
                            .text_color(c(theme::DIALOG_TEXT))
                            .child(post::pinned(
                                if self.filters.list.borrow().hides(id, p.id, p.outgoing, &p.text) {
                                    tr("Скрыто фильтром", "Hidden by a filter").to_string()
                                } else {
                                    privacy::preview(privacy::on(), short(&p.quote_line(), 100))
                                },
                                post::thumb(p, &self.media.borrow()).filter(|_| !privacy::on() && !self.filters.list.borrow().hides(id, p.id, p.outgoing, &p.text)),
                            ))
                    })))
                    .child(div().flex_1().min_h_0().child(if self.search_open {
                        self.results_view(id, cx)
                    } else {
                        self.with_down_button(id, list.into_any_element(), cx)
                    }))
                    .child(motion::Glide::new("slot-reply", has_strip.then(|| strip.py_1())))
                    .child(motion::Glide::new("slot-error", self.error.clone().map(|e| {
                        div()
                            .mx_3()
                            .px_3()
                            .py_1()
                            .flex()
                            .items_center()
                            .gap_3()
                            .rounded(px(theme::R_BUTTON))
                            .bg(c(theme::COMPOSE))
                            .child(div().flex_1().min_w_0().text_sm().text_color(c(theme::RED)).child(crate::errors::friendly(&e)))
                            .child(self.pill("error-close", "✕", cx, |this, _, cx| {
                                this.error = None;
                                cx.notify();
                            }))
                    })))
                    .child(motion::Glide::new("slot-hint", self.hint_strip(cx)))
                    .child(motion::Glide::new("slot-commands", self.command_list(id, cx)))
                    .child(motion::Glide::new("slot-suggest", self.suggestion_list(id, cx)))
                    .child(motion::Glide::new("slot-translate", self.translate_panel(cx)))
                    .child(motion::Glide::new("slot-staged", (!self.staged.is_empty()).then(|| self.staged_view(cx))))
                    .child(motion::Glide::new("slot-emoji", self.emoji_open.then(|| self.emoji_view(cx))))
                    .child(motion::Glide::new("slot-voice", self.unsent_voice_strip(id, cx)))
                    // При запуске без сети очередь ещё не разбирается, а отправленное уже ждёт.
                    .child(motion::Glide::new("slot-waiting", (self.waiting.contains(&id) || (self.link == Link::Waiting && crate::tg::unsent::count() > 0)).then(|| {
                        div().mx_3().py_1().text_sm().text_color(c(theme::SUB)).child(tr("Нет связи: сообщения уйдут сами, когда она вернётся", "No connection: messages will be sent once it is back"))
                    })))
                    .child(motion::Glide::new("slot-upload", self.upload_strip(id, cx)))
                    .child(motion::Glide::new("slot-quote", self.quote_panel(cx)))
                    .child(match (&self.voice, self.start_bar(id, cx)) {
                        _ if self.selecting() => self.selection_bar(cx),
                        _ if self.outside.contains(&id) => self.join_bar(id, cx).unwrap_or_else(div),
                        _ if self.readonly.contains(&id) => self.readonly_bar(id, cx),
                        (Some(rec), _) => self.recording_bar(rec, cx),
                        (None, Some(start)) => start,
                        (None, None) => self.compose_bar(cx),
                    })
                    .child(motion::Glide::new("slot-keyboard", self.reply_keyboard(id, cx)))
                    .child(motion::Glide::new("slot-toast", self.bot_toast()))
            }
        };

        // Смена чата или раздела: панель проявляется, профиль и настройки выезжают справа.
        let (view, travel) = match self.selected {
            _ if self.settings_open => (1 + self.settings_section, 16.0),
            None => (0, 0.0),
            Some(_) if self.info_open => (100, 28.0),
            Some(_) => (101, 0.0),
        };
        let pane_id = SharedString::from(format!("pane-{}-{view}", self.screen_gen));
        // Первый кадр после запуска показывается сразу.
        let first = self.screen_gen == 0 && travel == 0.0;
        let pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.stage(paths.paths().to_vec(), cx);
            }))
            .child(pane)
            .relative();
        let time = if travel == 0.0 { theme::FADE } else { theme::SLIDE };
        let pane = motion::enter(pane, pane_id, time, move |el, t| {
            let t = if first { 1.0 } else { t };
            el.opacity(0.15 + 0.85 * t).left(px((1.0 - t) * travel))
        });

        let menu = self.motion.menu.sample("menu", self.menu, theme::MENU, window, cx).map(|((id, pos), shown, open)| {
            let menu = self.menu_view(id, pos, shown, window.viewport_size(), cx);
            motion::layer(menu, open)
        });
        if !self.info_open {
            self.stories.profile_closed();
            self.groups.panel_closed();
            self.manage.panel_closed();
        }
        let new_chat = self.group_form(window, cx);
        let new_story = self.story_post_form(window, cx);
        let confirm = self.group_confirm(window, cx);
        let manage_confirm = self.manage_confirm(window, cx);
        if !self.settings_open {
            self.account.settings_closed();
            self.me.settings_closed();
        }
        if !self.info_open {
            self.account.state.status.clear();
        }
        let account_confirm = self.account_confirm(window, cx);
        let me_confirm = self.me_confirm(window, cx);
        let export = self.export_view(window, cx);
        let filters = self.filters_view(window, cx);
        let polls = self.poll_layers(window, cx);
        let scheduled = self.schedule_layers(window, cx);
        let chat_menu = self.motion.chat_menu.sample("chat-menu", self.chat_menu, theme::MENU, window, cx).map(|((chat, pos), shown, open)| {
            let menu = self.chat_menu_view(chat, pos, shown, cx);
            motion::layer(menu, open)
        });
        let bot_dialog = self.bot_dialog(window, cx);
        let invite = self.invite_dialog(window, cx);
        let link = self.link_dialog(window, cx);
        let proxy_confirm = self.proxy_confirm(window, cx);
        let cleanup = self.cleanup_dialog(window, cx);
        let story_menu = self.story_menu(cx);
        let kept_sheet = self.kept_sheet_view(window, cx);
        let forward = self.motion.forward.sample("forward", self.forwarding, theme::BOX, window, cx).map(|((from, id), shown, open)| {
            let view = self.forward_view(from, id, shown, cx);
            motion::layer(view, open)
        });
        // Меню и свёрнутый экспорт переписку не закрывают.
        self.covered = forward.is_some()
            || new_chat.is_some()
            || new_story.is_some()
            || confirm.is_some()
            || manage_confirm.is_some()
            || account_confirm.is_some()
            || me_confirm.is_some()
            || filters.is_some()
            || kept_sheet.is_some()
            || bot_dialog.is_some()
            || invite.is_some()
            || link.is_some()
            || proxy_confirm.is_some()
            || cleanup.is_some()
            || !polls.is_empty()
            || !scheduled.is_empty()
            || self.export.sheet_open();
        let taken = self.covered || self.photo_viewer.is_some() || self.stories.open() || self.video.is_some();
        self.window_keys.step(taken, window, cx);
        div().size_full().relative().flex().gap_1().p_2().child(sidebar).child(pane).children(menu).children(forward).children(chat_menu).children(kept_sheet).children(new_chat).children(new_story).children(confirm).children(manage_confirm).children(account_confirm).children(me_confirm).children(filters).children(export).children(polls).children(scheduled).children(bot_dialog).children(invite).children(story_menu).children(link).children(cleanup).children(proxy_confirm)
    }

    /// Шапка открытого чата: капсула с собеседником и капсула с кнопками.
    fn chat_header(&mut self, id: i64, title: &str, cx: &mut Context<Self>) -> Div {
        let picture = self.avatars.get(&id).filter(|_| !privacy::on()).cloned();
        let typing = self.is_typing(id);
        let back = self.topic_back(id, cx);
        // Обсуждение поста: в шапке канал, а профиль, звонок и поиск по группе не нужны.
        let comments = self.comments_title(id);
        let in_comments = comments.is_some();
        let (face, title, under_title) = match comments {
            Some((channel, title, name)) => (channel, title, Some(name)),
            None => (id, self.topic_title(id, title), None),
        };
        let picture = if in_comments { self.avatars.get(&face).filter(|_| !privacy::on()).cloned() } else { picture };
        let avatar_name = under_title.clone().unwrap_or_else(|| title.clone());
        let seen = self.seen_line(id).filter(|_| !typing);
        div()
            .flex_none()
            .px_3()
            .pt_1()
            .pb_2()
            .flex()
            .items_center()
            .gap_2()
            .window_control_area(WindowControlArea::Drag)
            .child(
                mac::capsule()
                    .id("chat-title")
                    .flex_1()
                    .min_w_0()
                    .h(px(48.))
                    .px_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .occlude()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.comments.on(id) {
                            return;
                        }
                        this.info_open = !this.info_open;
                        if this.info_open && !this.info.contains_key(&id) {
                            let _ = this.tg.cmds.send(Cmd::Info { chat: id });
                        }
                        cx.notify();
                    }))
                    .child(mac::avatar(face, &avatar_name, picture, 38.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).line_height(rems(1.2)).child(title))
                            .children(under_title.map(|s| div().truncate().text_xs().line_height(rems(1.0)).text_color(c(theme::SUB)).child(s)))
                            .children(typing.then(|| div().text_xs().line_height(rems(1.0)).text_color(c(theme::SUB)).child(tr("печатает…", "typing…"))))
                            .children(seen.map(|s| div().text_xs().line_height(rems(1.0)).text_color(c(theme::SUB)).child(s))),
                    ),
            )
            .children(back.map(|b| div().occlude().child(b)))
            .children((!in_comments).then(|| {
                mac::capsule()
                    .flex_none()
                    .h(px(48.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(self.call_button(id, cx))
                    .children((!self.shows_topics(id)).then(|| mac::icon_button("search-toggle", if self.search_open { IconName::Close } else { IconName::Search })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.search_open = !this.search_open;
                            this.results = None;
                            if this.search_open {
                                this.msg_search.update(cx, |s, cx| s.focus(window, cx));
                            }
                            cx.notify();
                        }))))
                    .child(mac::icon_button("chat-more", IconName::Ellipsis).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.chat_menu = Some((id, ev.position()));
                        cx.notify();
                    })))
            }))
    }

    /// Скрепка, поле ввода со смайлом и кнопка отправки.
    fn compose_bar(&self, cx: &mut Context<Self>) -> Div {
        let lit = !self.staged.is_empty() || !self.compose.read(cx).value().trim().is_empty();
        let weak = cx.entity().downgrade();
        div()
            .flex_none()
            .px_3()
            .pt_1()
            .pb_2()
            .flex()
            .items_end()
            .gap_2()
            .child(mac::round_button("attach", IconName::Paperclip, false)
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| this.attach_click(ev.position(), window, cx))))
            .child(
                mac::capsule()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(44.))
                    .pl_2()
                    .pr_1()
                    .flex()
                    .items_center()
                    .children(self.menu_app_button(cx))
                    .child(self.compose_field(
                        Input::new(&self.compose).appearance(false).bordered(false).on_paste(move |item, _, cx| {
                            let Some(path) = save_pasted(item) else { return false };
                            weak.update(cx, |this, cx| {
                                this.stage(vec![path], cx);
                            })
                            .is_ok()
                        }),
                        cx,
                    ))
                    .children(self.translate_button(cx))
                    .children(self.scheduled_button(cx))
                    .children(self.command_button(cx))
                    .children(self.keyboard_button(cx))
                    .child(mac::icon_button("emoji-toggle", IconName::FaceSlightlySmiling).on_click(cx.listener(|this, _, _, cx| {
                        this.emoji_open = !this.emoji_open;
                        cx.notify();
                    }))),
            )
            // Пока нечего отправлять, на месте стрелки микрофон.
            .child(if lit || self.editing.is_some() {
                mac::round_button("send", IconName::ArrowUp, lit)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(3, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| this.open_send_menu(ev.position, cx)))
            } else {
                mac::round_button("mic", IconName::Mic, false).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.start_voice(cx)))
            })
    }
}

/// Ошибка связи словами вместо внутреннего «request error…». Отказы Telegram (`rpc error`) не трогаем.
/// Текст сообщения вместе с картинками кастомных эмодзи.
fn message_text(m: &Msg, st: &MediaState, weak: &WeakEntity<Cielgram>) -> AnyElement {
    let open = st.revealed.contains(&(m.chat_id, m.id));
    let Some((m, places)) = st.emoji.prepare(m) else { return rich_text(m, open, weak).0 };
    let (body, layout) = rich_text(&m, open, weak);
    match layout {
        Some(layout) => emoji_text::Inline { body, layout, places }.into_any_element(),
        None => body,
    }
}

/// Текст сообщения с жирным, курсивом, кодом и кликабельными ссылками; с ним его раскладка,
/// если оформление есть.
fn rich_text(m: &Msg, open: bool, weak: &WeakEntity<Cielgram>) -> (AnyElement, Option<TextLayout>) {
    // Смещения из файла на диске могут попасть в середину буквы: такое оформление пропускаем.
    let spans: Vec<&Span> = m.spans.iter().filter(|sp| sp.fits(&m.text)).collect();
    if spans.is_empty() {
        return (m.text.clone().into_any_element(), None);
    }
    let ink = if m.outgoing { c(theme::out_fg()) } else { c(theme::FG) };
    let style_of = |kind: &SpanKind, into: &mut HighlightStyle| match kind {
        SpanKind::CustomEmoji(_) => {}
        SpanKind::Bold => into.font_weight = Some(FontWeight::BOLD),
        SpanKind::Italic => into.font_style = Some(FontStyle::Italic),
        SpanKind::Underline => {
            into.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(ink), wavy: false })
        }
        SpanKind::Strike => {
            into.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: Some(ink) })
        }
        SpanKind::Code => into.background_color = Some(hsla(0., 0., 0.5, 0.25)),
        SpanKind::Quote => into.background_color = Some(hsla(0., 0., 0.5, 0.16)),
        // Закрытый спойлер красится отдельно, поверх всего остального.
        SpanKind::Spoiler => {}
        SpanKind::Link(_) => {
            into.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(ink), wavy: false })
        }
        // На тёмном и на светлом пузыре нужен свой оттенок синего.
        SpanKind::Mention(_) | SpanKind::Hashtag | SpanKind::BotCommand => {
            into.color = Some(c(theme::link(m.outgoing)))
        }
    };
    // Участки могут перекрываться (жирный + ссылка): режем по границам и складываем стили.
    let mut cuts: Vec<usize> = vec![0, m.text.len()];
    for sp in &spans {
        cuts.push(sp.range.start);
        cuts.push(sp.range.end);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let mut st = HighlightStyle::default();
        let mut any = false;
        for sp in spans.iter().filter(|sp| sp.range.start <= a && sp.range.end >= b) {
            style_of(&sp.kind, &mut st);
            any = true;
        }
        if !open && spans.iter().any(|sp| sp.kind == SpanKind::Spoiler && sp.range.start <= a && sp.range.end >= b) {
            let cover: Hsla = c(0x8e8f92);
            st = HighlightStyle { color: Some(cover), background_color: Some(cover), ..Default::default() };
            any = true;
        }
        if any {
            highlights.push((a..b, st));
        }
    }
    let covered: Vec<Range<usize>> = spans.iter().filter(|sp| !open && sp.kind == SpanKind::Spoiler).map(|sp| sp.range.clone()).collect();
    let mut hits: Vec<(Range<usize>, SpanKind)> = spans
        .iter()
        .filter(|sp| matches!(sp.kind, SpanKind::Link(_) | SpanKind::Mention(_) | SpanKind::Hashtag | SpanKind::BotCommand))
        // Под спойлером ничего не нажимается, пока он закрыт.
        .filter(|sp| !covered.iter().any(|r| r.start < sp.range.end && sp.range.start < r.end))
        .map(|sp| (sp.range.clone(), sp.kind.clone()))
        .collect();
    hits.extend(covered.into_iter().map(|r| (r, SpanKind::Spoiler)));
    let styled = StyledText::new(m.text.clone()).with_highlights(highlights);
    let layout = styled.layout().clone();
    if hits.is_empty() {
        return (styled.into_any_element(), Some(layout));
    }
    let ranges: Vec<Range<usize>> = hits.iter().map(|(r, _)| r.clone()).collect();
    let text = m.text.clone();
    let weak = weak.clone();
    let key = (m.chat_id, m.id);
    let body = InteractiveText::new(("txt", m.id as usize), styled)
        .on_click(ranges, move |ix, window, cx| {
            let Some((range, kind)) = hits.get(ix) else { return };
            match kind {
                SpanKind::Spoiler => {
                    weak.update(cx, |this, cx| {
                        this.media.borrow_mut().revealed.insert(key);
                        cx.notify();
                    })
                    .ok();
                }
                // Открываем только обычные веб-ссылки.
                SpanKind::Link(u) if u.starts_with("http://") || u.starts_with("https://") || crate::mtproxy::is_link(u) => {
                    if !weak.update(cx, |this, cx| this.open_bot_link(u, window, cx)).unwrap_or(false) {
                        crate::desktop::open_url(cx, u);
                    }
                }
                SpanKind::BotCommand => {
                    let line = text.get(range.clone()).unwrap_or_default().to_string();
                    weak.update(cx, |this, cx| this.tap_command(line, window, cx)).ok();
                }
                SpanKind::Mention(who) => {
                    weak.update(cx, |this, cx| this.open_mention(who, window, cx)).ok();
                }
                SpanKind::Hashtag => {
                    let tag = text.get(range.clone()).unwrap_or_default().to_string();
                    weak.update(cx, |this, cx| this.search_tag(tag, window, cx)).ok();
                }
                _ => {}
            }
        })
        .into_any_element();
    (body, Some(layout))
}

/// Сохраняет картинку из буфера во временный PNG (его потом чистит кэш превью).
fn save_pasted(item: &ClipboardItem) -> Option<PathBuf> {
    // Из Word, Excel и браузера вместе с текстом приходит и картинка: тогда вставляем текст.
    if item.text().is_some_and(|t| !t.trim().is_empty()) {
        return None;
    }
    let image = item.entries().iter().find_map(|e| match e {
        ClipboardEntry::Image(i) => Some(i),
        _ => None,
    })?;
    let dir = std::env::temp_dir().join("cielgram-rs").join("media");
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    // Снимки экрана часто лежат в буфере как BMP, а Telegram такое фото не принимает.
    if image.format == ImageFormat::Bmp {
        let path = dir.join(format!("paste-{stamp}.png"));
        let mut png = std::io::Cursor::new(Vec::new());
        image::load_from_memory_with_format(&image.bytes, image::ImageFormat::Bmp).ok()?.write_to(&mut png, image::ImageFormat::Png).ok()?;
        crate::vault::write(&path, png.get_ref()).ok()?;
        return Some(path);
    }
    let path = dir.join(format!("paste-{stamp}.{}", image.format.extension()));
    crate::vault::write(&path, &image.bytes).ok()?;
    Some(path)
}

/// Картинка для демо-режима, чтобы не трогать настоящий буфер обмена.
/// Заголовок списка, пока связь не в порядке.
fn link_title(link: Link) -> Option<&'static str> {
    match link {
        Link::Waiting => Some(tr("Ожидание сети…", "Waiting for network…")),
        Link::Connecting => Some(tr("Соединение…", "Connecting…")),
        Link::Updating => Some(tr("Обновление…", "Updating…")),
        Link::Online => None,
    }
}

fn demo_paste() -> Option<PathBuf> {
    let path = std::env::temp_dir().join("cielgram-rs-demo-paste.png");
    let pic = image::RgbImage::from_fn(192, 128, |x, y| image::Rgb([(x % 255) as u8, (y * 2 % 255) as u8, 160]));
    pic.save(&path).ok()?;
    Some(path)
}

/// Карточка ссылки под текстом: сайт, заголовок, описание и маленькая картинка.
fn link_card(m: &Msg, st: &MediaState) -> Option<AnyElement> {
    let p = m.link.as_ref()?;
    let picture = p.photo.then(|| st.previews.get(&(m.chat_id, m.id)).cloned()).flatten();
    let (accent, sub) = if m.outgoing { (c(theme::link(true)), c(theme::out_date())) } else { (c(theme::link(false)), c(theme::IN_DATE)) };
    let url = p.url.clone();
    Some(
        div()
            .id(("link", m.id as usize))
            .mt_1()
            .pl_2()
            .border_l_2()
            .border_color(accent)
            .flex()
            .gap_3()
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                if url.starts_with("http://") || url.starts_with("https://") || crate::mtproxy::is_link(&url) {
                    crate::desktop::open_url(cx, &url);
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .children((!p.site.is_empty()).then(|| div().text_color(accent).child(p.site.clone())))
                    .children((!p.title.is_empty()).then(|| div().font_weight(FontWeight::BOLD).child(short(&p.title, 90))))
                    .children((!p.description.is_empty()).then(|| div().text_color(sub).child(short(&p.description, 160)))),
            )
            .children(picture.map(|path| img(crate::photo::source(path, 64., 64.)).size(px(64.)).flex_none().rounded(px(8.)).object_fit(ObjectFit::Cover)))
            .into_any_element(),
    )
}

/// Клик по вложению: открыть, скачать или отменить скачивание.
fn media_press(chat: i64, id: i32, w: WeakEntity<Cielgram>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |ev: &MouseDownEvent, window: &mut Window, cx: &mut App| {
        // Иначе клик заберёт фокус себе, и Esc в окне видео не сработает.
        window.prevent_default();
        // Второй щелчок двойного клика не должен сразу отменять только что начатое.
        let again = ev.click_count > 1;
        w.update(cx, |this, cx| {
            let loading = this.media.borrow().progress.contains_key(&(chat, id));
            match (loading, again) {
                (false, _) => this.media_click(chat, id, window, cx),
                (true, false) => this.cancel_download((chat, id), cx),
                (true, true) => {}
            }
        })
        .ok();
    }
}

/// Меняет кадры анимированных стикеров, пока они на экране.
fn sticker_timer(cx: &mut Context<Cielgram>) {
    cx.spawn(async move |this, cx| {
        let mut wait = std::time::Duration::ZERO;
        loop {
            cx.background_executor().timer(wait).await;
            let next = this.update(cx, |this, cx| {
                let (old, changed, next) = {
                    let st = this.media.borrow();
                    let (mut old, changed, next) = st.stickers.tick();
                    let (more, emoji_changed, emoji_next) = st.emoji.players.tick();
                    old.extend(more);
                    // Под окном просмотра и в спрятанном окне смотреть на GIF некому.
                    let paused = this.video.is_some() || !crate::tray::main_visible();
                    let (frames, gif_changed, gif_next) = st.gifs.tick(paused);
                    old.extend(frames);
                    (old, changed || emoji_changed || gif_changed, next.min(emoji_next).min(gif_next))
                };
                for image in old {
                    cx.drop_image(image, None);
                }
                if changed {
                    cx.notify();
                }
                next
            });
            let Ok(next) = next else { break };
            wait = next;
        }
    })
    .detach();
}

fn speed_button(weak: WeakEntity<Cielgram>) -> audio::SpeedButton {
    let press = move |_: &mut Window, cx: &mut App| {
        weak.update(cx, |this, cx| this.cycle_voice_speed(cx)).ok();
    };
    (crate::settings::voice_speed(), Box::new(press))
}

/// Вложение внутри пузыря: картинка с нужными пропорциями или карточка файла.
fn media_block(m: &Msg, st: &MediaState, weak: &WeakEntity<Cielgram>) -> Option<AnyElement> {
    let mi = m.media.as_ref()?;
    let key = (m.chat_id, m.id);
    let (chat, id) = key;
    let click = media_press(chat, id, weak.clone());
    let tint = hsla(0., 0., 0.5, 0.15);
    let loading = st.progress.get(&key).map(|p| tf!("загрузка {p}% · отменить", "loading {p}% · cancel"));
    Some(match mi.kind {
        // Фото рисует пузырь сам: от него зависят ширина и скругления.
        MediaKind::Photo => return None,
        MediaKind::Sticker => {
            let (w, h) = sticker_size(mi.w, mi.h);
            let holder = div().id(("media", id as usize)).w(px(w)).h(px(h));
            let picture = st.previews.get(&key).and_then(|p| {
                if mi.animated {
                    st.stickers.show(p).map(ImageSource::from)
                } else {
                    st.stickers.still(p).then(|| crate::photo::file(p.clone()))
                }
            });
            // Кадров ещё нет или не будет (нет декодера, файл не разобрался): неподвижная картинка.
            let picture = picture.or_else(|| st.stills.get(&key).map(|p| crate::photo::file(p.clone())));
            match picture {
                Some(picture) => holder.child(img(picture).w(px(w)).h(px(h)).object_fit(ObjectFit::Contain)).into_any_element(),
                None => holder.flex().items_center().justify_center().text_size(px(64.)).child(mi.label.clone()).into_any_element(),
            }
        }
        MediaKind::Other => match &mi.poll {
            Some(p) => poll::card(m, p, st, weak),
            None => div().mb_1().child(mi.label.clone()).into_any_element(),
        },
        // Звонок рисует пузырь сам.
        MediaKind::Call => return None,
        MediaKind::Voice | MediaKind::Audio => {
            let voice = mi.kind == MediaKind::Voice;
            let title = (!voice).then(|| if mi.label.is_empty() { tr("Аудио", "Audio").to_string() } else { mi.label.clone() });
            let state = st.playback.filter(|p| p.key == key);
            // У голосового время пишется как в Telegram: 00:02.
            let time = |sec: i32| if voice { format!("{:02}:{:02}", sec / 60, sec % 60) } else { fmt_duration(sec) };
            let note = if let Some(l) = &loading {
                l.clone()
            } else if st.busy.contains(&key) {
                tr("загрузка…", "loading…").to_string()
            } else if let Some(p) = state {
                format!("{} / {}", time(p.pos.as_secs() as i32), time(p.total.as_secs_f32().round() as i32))
            } else {
                let mut sub = Vec::new();
                if mi.duration > 0 {
                    sub.push(time(mi.duration));
                }
                if mi.size > 0 {
                    sub.push(fmt_size(mi.size));
                }
                sub.join(", ")
            };
            let colors = if m.outgoing {
                audio::Colors { ink: theme::out_fg(), paper: theme::out_bg() }
            } else {
                audio::Colors { ink: theme::FG, paper: theme::IN_BG }
            };
            let what = audio::Card { id, title, note, wave: voice.then(|| mi.waveform.clone()), unplayed: mi.unplayed, colors };
            let seek = weak.clone();
            let speed = voice.then(|| speed_button(weak.clone()));
            audio::card(what, state, click, move |part, _, cx| {
                seek.update(cx, |this, cx| {
                    this.audio.seek(key, part);
                    this.sync_audio(cx);
                })
                .ok();
            }, speed)
        }
        MediaKind::Video if mi.round => {
            // Цвета того, на чём лежит кружок: без подписи и шапок это фон переписки.
            let bare = m.text.is_empty() && m.reply_to.is_none() && m.forwarded.is_none() && m.history.is_empty();
            let colors = match (bare, m.outgoing) {
                (true, _) => audio::Colors { ink: theme::FG, paper: theme::BACKDROP },
                (false, true) => audio::Colors { ink: theme::out_fg(), paper: theme::out_bg() },
                (false, false) => audio::Colors { ink: theme::FG, paper: theme::IN_BG },
            };
            circle::bubble(id, key, mi, st, loading, colors, click)
        }
        MediaKind::Video => {
            if let Some(frame) = mi.animated.then(|| st.gifs.show(key)).flatten() {
                return Some(video::gif(id, fit_box(mi.w, mi.h), frame, click));
            }
            let mut note = if mi.animated {
                "GIF".to_string()
            } else if mi.duration > 0 {
                fmt_duration(mi.duration)
            } else {
                tr("Видео", "Video").to_string()
            };
            if let Some(l) = &loading {
                note = format!("{note} · {l}");
            } else if st.busy.contains(&key) {
                note.push_str(tr(" · загрузка…", " · loading…"));
            } else if !st.done.contains_key(&key) && mi.size > 0 {
                note = format!("{note} · {}", fmt_size(mi.size));
            }
            video::thumb(id, fit_box(mi.w, mi.h), st.previews.get(&key).cloned(), note, click)
        }
        MediaKind::File => {
            let icon = mac::icon(IconName::File, 20., if m.outgoing { theme::out_fg() } else { theme::FG });
            let title: String = if mi.label.is_empty() { tr("Файл", "File").into() } else { mi.label.clone() };
            let mut sub = Vec::new();
            if mi.duration > 0 {
                sub.push(fmt_duration(mi.duration));
            }
            if mi.size > 0 {
                sub.push(fmt_size(mi.size));
            }
            let state = if let Some(l) = &loading {
                l.as_str()
            } else if st.busy.contains(&key) {
                tr("скачивается…", "downloading…")
            } else if st.done.contains_key(&key) {
                tr("открыть", "open")
            } else {
                tr("скачать", "download")
            };
            sub.push(state.to_string());
            div()
                .id(("media", id as usize))
                .mb_1()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(px(12.))
                .bg(tint)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, click)
                .child(div().size(px(40.)).flex().items_center().justify_center().rounded_full().bg(tint).child(icon))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().child(title))
                        .child(div().text_xs().opacity(0.7).child(sub.join(" · "))),
                )
                .into_any_element()
        }
    })
}

/// Фото или альбом в пузыре: занимают всю его ширину, скругления подбирает пузырь.
struct Visual {
    width: f32,
    draw: Box<dyn FnOnce(Corners<Pixels>) -> AnyElement>,
}

#[allow(clippy::too_many_arguments)]
/// Дата посередине ленты.
fn day_line(text: String) -> Div {
    div().w_full().py_2().flex().justify_center().child(
        div().px_3().py(px(2.)).rounded_full().bg(hsla(0., 0., 0.5, 0.18)).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::DIALOG_TEXT)).child(text),
    )
}

fn bubble(
    m: &Msg,
    author: Option<String>,
    quote: Option<post::Quoted>,
    picked: bool,
    visual: Option<Visual>,
    mut extra: Option<AnyElement>,
    card: Option<AnyElement>,
    weak: &WeakEntity<Cielgram>,
    text: Option<AnyElement>,
    foot: Option<AnyElement>,
    under: Option<AnyElement>,
    side: Option<AnyElement>,
    pop: Option<(f32, Vec<String>)>,
    emoji: &dyn Fn(i64) -> Option<ImageSource>,
) -> Div {
    if let Some(mi) = m.media.as_ref().filter(|mi| mi.kind == MediaKind::Call) {
        return call_bubble(m, mi, picked, weak);
    }
    if let Some(text) = &m.service {
        return div().w_full().py_2().flex().justify_center().child(
            div()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(hsla(0., 0., 0.5, 0.18))
                .text_sm()
                .text_color(c(theme::DIALOG_TEXT))
                .child(text.clone()),
        );
    }
    let (bg, fg, date) = if m.outgoing {
        (theme::out_bg(), theme::out_fg(), theme::out_date())
    } else {
        (theme::IN_BG, theme::FG, theme::IN_DATE)
    };
    // Кружок без подписи лежит прямо на фоне переписки, как в Telegram.
    let bare = m.media.as_ref().is_some_and(|i| i.round) && text.is_none() && quote.is_none() && m.forwarded.is_none() && card.is_none() && m.history.is_empty();
    let date = if bare { theme::IN_DATE } else { date };
    let row = div().w_full().px_3().py(px(2.)).flex();
    let row = if m.outgoing { row.justify_end() } else { row.justify_start() };
    let time = if m.edited { tf!("изменено  {}", "edited  {}", fmt_time(m.date)) } else { fmt_time(m.date) };
    // Подпись под сообщением: пометки со значками и время.
    let marks = |ink: u32| {
        let mark = |name: IconName, text: String| {
            div().flex().items_center().gap(px(3.)).mr(px(4.)).child(mac::icon(name, 12., ink)).child(text)
        };
        div()
            .flex()
            .items_center()
            .gap(px(3.))
            .children(m.deleted.then(|| mark(IconName::Trash, tr("удалено", "deleted").into())))
            .children((!m.signature.is_empty() && !privacy::on()).then(|| div().mr(px(4.)).child(m.signature.clone())))
            .children((m.views > 0).then(|| mark(IconName::Eye, crate::days::short_count(m.views))))
            .child(time.clone())
    };
    // Простое сообщение: время в той же строке, что и текст.
    let inline = extra.is_none() && card.is_none() && m.reactions.is_empty();
    // Фото без подписи и реакций: время лежит прямо на нём.
    let footless = text.is_none() && card.is_none() && m.reactions.is_empty() && foot.is_none();
    let on_photo = visual.is_some() && footless;
    let pill = on_photo.then(|| {
        div()
            .absolute()
            .right(px(6.))
            .bottom(px(6.))
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(3.))
            .rounded_full()
            .bg(hsla(0., 0., 0.0, 0.5))
            .text_xs()
            .text_color(hsla(0., 0., 1.0, 0.95))
            .child(marks(0xffffff))
            // Поверх снимка обе галочки белые: различаются числом.
            .children(m.outgoing.then(|| ticks::ticks(m.read, 0xffffff, 0xffffff)))
    });
    let stamp = div()
        .flex_none()
        .ml_auto()
        .flex()
        .items_center()
        .gap(px(3.))
        .text_xs()
        .text_color(c(date))
        .child(marks(date))
        .children(m.outgoing.then(|| ticks::ticks(m.read, date, if bare { theme::IN_DATE } else { theme::read_tick() })));
    let (text, stamp) = match text {
        Some(text) if inline => (
            Some(div().flex().flex_wrap().items_end().gap_x_2().child(div().min_w_0().max_w_full().child(text)).child(stamp)),
            None,
        ),
        text => (text.map(|t| div().child(t)), (!on_photo).then_some(stamp)),
    };

    let quote = quote.map(|q| post::quote(q, m.outgoing, weak));
    let forwarded = m.forwarded.as_ref().map(|who| {
        let label = if who.is_empty() { tr("Переслано", "Forwarded").to_string() } else { tf!("Переслано от {who}", "Forwarded from {who}") };
        div().text_sm().text_color(c(date)).child(label)
    });
    let author = author.map(|name| {
        let seed = if m.sender_id != 0 { m.sender_id } else { crate::days::name_seed(&name) };
        let color = mac::colors(seed).0;
        div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(c(color)).truncate().child(name)
    });
    let reactions = (!m.reactions.is_empty()).then(|| {
        div().mt_1().flex().flex_wrap().gap_1().children(m.reactions.iter().enumerate().map(|(i, r)| {
            // Новая реакция проявляется и чуть расходится в стороны.
            let shown = pop.as_ref().filter(|(_, fresh)| fresh.contains(&r.emoji)).map_or(1., |(t, _)| *t);
            div()
                .opacity(shown.min(1.))
                .px(px(3. + 6. * shown))
                .py(px(3.))
                .rounded_full()
                .text_sm()
                .bg(if r.mine { c(0x8e8f92) } else { hsla(0., 0., 0.5, 0.25) })
                .flex()
                .items_center()
                .gap_1()
                .map(|d| match crate::reactions::custom_id(&r.emoji) {
                    Some(n) => match emoji(n) {
                        Some(picture) => d.child(img(picture).size(px(18.)).object_fit(ObjectFit::Contain)),
                        None => d.child("✨"),
                    },
                    None => d.child(r.emoji.clone()),
                })
                .child(r.count.to_string())
                // Щелчок по реакции под сообщением ставит или снимает свою: так без Premium
                // можно поддержать и кастомную, которую уже кто-то поставил.
                .id(("chip", i))
                .cursor_pointer()
                .on_click({
                    let (weak, chat, id, name, mine) = (weak.clone(), m.chat_id, m.id, r.emoji.clone(), r.mine);
                    move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = weak.update(cx, |this, _| {
                            if !this.selecting() {
                                this.react(chat, id, name.clone(), mine, false);
                            }
                        });
                    }
                })
        }))
    });
    // Кнопки бота лежат под пузырём и тянутся по его ширине.
    let stack = |bubble: Div, under: Option<AnyElement>| match under {
        Some(under) => div().flex().flex_col().max_w(px(520.)).min_w(px(340.)).child(bubble).child(under),
        None => bubble,
    };
    // Стикер лежит без пузыря; время — в полупрозрачной плашке справа снизу.
    if let Some(picture) = extra.take_if(|_| m.media.as_ref().is_some_and(|mi| mi.kind == MediaKind::Sticker)) {
        let ink = hsla(0., 0., 1., 0.8);
        let time = div()
            .flex_none()
            .px(px(7.))
            .rounded_full()
            .flex()
            .items_center()
            .gap(px(3.))
            .bg(hsla(0., 0., 0.45, 0.3))
            .text_xs()
            .text_color(ink)
            .child(marks(0xffffff))
            .children(m.outgoing.then(|| ticks::ticks(m.read, 0xffffff, 0xffffff)));
        // Ответ, пересылка и автор — своей маленькой плашкой над стикером.
        let plate = || div().rounded(px(crate::extras::bubble_radius())).bg(c(bg)).text_color(c(fg)).px_3().py(px(6.));
        let head = (author.is_some() || quote.is_some() || forwarded.is_some())
            .then(|| plate().max_w(px(320.)).min_w_0().children(author).children(quote).children(forwarded));
        let column = if m.outgoing { div().items_end() } else { div().items_start() };
        let column = column
            .flex()
            .flex_col()
            .gap(px(3.))
            .max_w(px(520.))
            .when(m.deleted && crate::settings::fade_deleted(), |d| d.opacity(0.55))
            .children(head)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(4.))
                    // Меню сообщения встаёт сбоку от стикера, а не поверх него.
                    .on_prepaint({
                        let id = m.id;
                        move |bounds, _, _| beside::record(id, bounds)
                    })
                    .child(div().flex_none().when(picked, |d| d.rounded(px(8.)).border_2().border_color(c(0x8e8f92))).child(picture))
                    .child(time),
            )
            .children(reactions)
            .children(foot.map(|f| plate().min_w(px(240.)).child(div().mx(px(-12.)).my(px(-6.)).child(f))));
        return row.child(stack(column, under)).children(side.map(|s| div().flex().flex_col().justify_end().child(s)));
    }
    let bare_voice = text.is_none() && card.is_none() && m.reactions.is_empty()
        && m.media.as_ref().is_some_and(|mi| mi.kind == MediaKind::Voice);
    // Реакции и время стоят в одной строке, как в Telegram.
    let (reactions, stamp) = match (reactions, stamp) {
        (Some(chips), Some(stamp)) => (Some(div().flex().items_end().gap_3().child(chips.flex_1().min_w_0()).child(stamp)), None),
        other => other,
    };
    let stamp = stamp.map(|s| div().flex().when(bare_voice, |d| d.mt(px(-18.))).child(s));

    let shell = div()
        .rounded(px(crate::extras::bubble_radius()))
        // «Хвостик»: угол со стороны отправителя чуть острее.
        .map(|d| if m.outgoing { d.rounded_br(px(crate::extras::tail())) } else { d.rounded_bl(px(crate::extras::tail())) })
        .text_color(c(fg))
        .when(picked, |d| d.border_2().border_color(c(0x8e8f92)))
        .when(m.deleted && crate::settings::fade_deleted(), |d| d.opacity(0.55))
        .on_prepaint({
            let id = m.id;
            move |bounds, _, _| beside::record(id, bounds)
        });
    let framed = foot.is_some();
    let side = side.map(|s| div().flex().flex_col().justify_end().child(s));
    let Some(visual) = visual else {
        return row.child(stack(
            shell
                .when(framed, |d| d.min_w(px(300.)))
                // В узком окне длинный текст переносится, а не уезжает за край.
                .min_w_0()
                .max_w(px(520.))
                .px_3()
                .py(px(6.))
                .when(!bare, |d| d.bg(c(bg)))
                .children(author)
                .children(quote)
                .children(forwarded)
                .children(extra)
                .children(text)
                .children(card)
                .children(reactions)
                .children(stamp)
                // Строка комментариев идёт во всю ширину пузыря.
                .children(foot.map(|f| div().mt(px(6.)).mx(px(-12.)).mb(px(-6.)).child(f))),
            under,
        )).children(side);
    };

    let head = author.is_some() || quote.is_some() || forwarded.is_some();
    let round = |on: bool, r: f32| if on { px(r) } else { px(0.) };
    let corners = Corners {
        top_left: round(!head, crate::extras::bubble_radius()),
        top_right: round(!head, crate::extras::bubble_radius()),
        bottom_right: round(footless, if m.outgoing { crate::extras::tail() } else { crate::extras::bubble_radius() }),
        bottom_left: round(footless, if m.outgoing { crate::extras::bubble_radius() } else { crate::extras::tail() }),
    };
    // Рамка выделения не должна съедать ширину снимка.
    let width = visual.width + if picked { 4. } else { 0. };
    row.child(stack(
        shell
            .w(px(width))
            .flex_none()
            .when(head || !footless, |d| d.bg(c(bg)))
            .children(head.then(|| div().px_3().pt(px(6.)).pb(px(4.)).children(author).children(quote).children(forwarded)))
            .child(div().relative().child((visual.draw)(corners)).children(pill))
            .children((text.is_some() || card.is_some() || reactions.is_some() || stamp.is_some()).then(|| div().px_3().py(px(6.)).children(text).children(card).children(reactions).children(stamp)))
            .children(foot),
        under,
    ))
    .children(side)
}

/// Наибольшая сторона стикера в переписке.
const STICKER: f32 = 208.;

/// Размер стикера на экране: длинная сторона `STICKER`, без размеров — квадрат.
fn sticker_size(w: i32, h: i32) -> (f32, f32) {
    let long = w.max(h) as f32;
    if w <= 0 || h <= 0 {
        return (STICKER, STICKER);
    }
    (STICKER * w as f32 / long, STICKER * h as f32 / long)
}

/// «3 секунды», «2 минуты».
fn call_length(sec: i32) -> String {
    let (n, forms, en) = if sec < 60 {
        (sec, ["секунда", "секунды", "секунд"], "second")
    } else {
        (sec / 60, ["минута", "минуты", "минут"], "minute")
    };
    if crate::settings::english() {
        return format!("{n} {en}{}", if n == 1 { "" } else { "s" });
    }
    let form = match (n % 10, n % 100) {
        (1, h) if h != 11 => 0,
        (2..=4, h) if !(12..=14).contains(&h) => 1,
        _ => 2,
    };
    format!("{n} {}", forms[form])
}

/// Чем назвать звонок и красить ли стрелку красным.
fn call_title(outgoing: bool, video: bool, reason: &str, length: i32) -> (String, bool) {
    let (title, failed) = match (outgoing, reason) {
        (true, _) if length == 0 => (tr("Отменённый звонок", "Cancelled call"), true),
        (true, _) => (tr("Исходящий звонок", "Outgoing call"), false),
        (false, "missed") => (tr("Пропущенный звонок", "Missed call"), true),
        (false, "busy") => (tr("Отклонённый звонок", "Declined call"), true),
        (false, _) => (tr("Входящий звонок", "Incoming call"), false),
    };
    let title = if video { format!("{title} ({})", tr("видео", "video")) } else { title.to_string() };
    (title, failed)
}

/// Звонок в переписке: направление, время, длительность и трубка. Щелчок перезванивает.
fn call_bubble(m: &Msg, mi: &crate::model::MediaInfo, picked: bool, weak: &WeakEntity<Cielgram>) -> Div {
    let (bg, fg, date) = if m.outgoing {
        (theme::out_bg(), theme::out_fg(), theme::out_date())
    } else {
        (theme::IN_BG, theme::FG, theme::IN_DATE)
    };
    let (title, failed) = call_title(m.outgoing, mi.animated, &mi.label, mi.duration);
    let mut note = fmt_time(m.date);
    if mi.duration > 0 {
        note = format!("{note}, {}", call_length(mi.duration));
    }
    if m.deleted {
        note = tf!("{note} · удалено", "{note} · deleted");
    }
    let arrow = if m.outgoing { IconName::ArrowUpRight } else { IconName::ArrowDownLeft };
    let (weak, chat) = (weak.clone(), m.chat_id);
    let row = div().w_full().px_3().py(px(2.)).flex();
    let row = if m.outgoing { row.justify_end() } else { row.justify_start() };
    row.child(
        div()
            .id(("call", m.id as usize))
            .min_w(px(230.))
            .px_3()
            .py(px(7.))
            .flex()
            .items_center()
            .gap_4()
            .rounded(px(crate::extras::bubble_radius()))
            .map(|d| if m.outgoing { d.rounded_br(px(crate::extras::tail())) } else { d.rounded_bl(px(crate::extras::tail())) })
            .bg(c(bg))
            .text_color(c(fg))
            .when(picked, |d| d.border_2().border_color(c(0x8e8f92)))
            .on_prepaint({
                let id = m.id;
                move |bounds, _, _| beside::record(id, bounds)
            })
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.selecting() {
                        this.start_call(chat, cx);
                    }
                });
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_sm()
                            .text_color(c(date))
                            .child(mac::icon(arrow, 14., if failed { theme::RED } else { fg }))
                            .child(note),
                    ),
            )
            .child(mac::icon(IconName::Phone, 22., fg)),
    )
}

/// Высота строки в окне пересылки.
const FORWARD_ROW: f32 = 51.;

impl Render for Cielgram {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        privacy::apply_capture();
        bench::frame_start(self.chats.len());
        let photo = self.photo_overlay(window, cx);
        let story = self.story_overlay(window, cx);
        // Открытие проявляется, после закрытия гаснет оставшаяся темнота.
        let veil = motion::value("story-veil", f32::from(u8::from(story.is_some())), theme::FADE, window, cx);
        let story = match story {
            Some(view) => Some(motion::enter(div().absolute().inset_0().child(view), "story-in", theme::FADE, |el, t| el.opacity(t)).into_any_element()),
            None => (veil > 0.).then(|| div().absolute().inset_0().bg(hsla(0., 0., 0., 0.94 * veil)).into_any_element()),
        };
        let body = match self.phase.clone() {
            Phase::Connecting => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c(theme::SUB))
                .flex_col()
                .gap_3()
                .child(self.error.as_deref().map_or_else(|| link_title(self.link).unwrap_or(tr("Подключение…", "Connecting…")).to_string(), crate::errors::friendly))
                // Поток Telegram после такой ошибки уже не работает: начинаем заново.
                .children((self.error.is_some() || self.link == Link::Waiting).then(|| {
                    self.pill("retry", tr("Повторить", "Retry"), cx, |this, _, cx| {
                        this.may_leave(leave::Leave::Restart, cx);
                    })
                })),
            Phase::NeedKeys => div().size_full().flex().items_center().justify_center().child(
                div()
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().flex().justify_center().child(mac::logo()))
                    .child(div().w_full().text_center().text_xl().font_weight(FontWeight::SEMIBOLD).child(tr("Нужны ключи Telegram API", "Telegram API keys are needed")))
                    .child(div().w_full().text_center().text_sm().text_color(c(theme::SUB)).child(
                        tr("Откройте my.telegram.org, войдите, выберите «API development tools», создайте приложение и скопируйте api_id и api_hash сюда. Они сохранятся только на этом компьютере, в файле config.txt рядом с данными программы. Никому их не показывайте.", "Open my.telegram.org, sign in, choose “API development tools”, create an application and copy api_id and api_hash here. They are saved only on this computer, in config.txt next to the program data. Do not show them to anyone."),
                    ))
                    .child(mac::field(&self.key_id))
                    .child(mac::field(&self.key_hash))
                    .child(mac::primary("keys-save", tr("Сохранить и продолжить", "Save and continue"))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(4, window, cx))))
                    .child(mac::link("open-my-telegram", tr("Открыть my.telegram.org", "Open my.telegram.org"))
                        .on_click(|_, _, cx| crate::desktop::open_url(cx, "https://my.telegram.org/apps")))
                    .children(self.error.clone().map(|e| div().w_full().text_center().text_sm().text_color(c(theme::RED)).child(e))),
            ),
            Phase::NeedPhone => {
                let qr = mac::link("qr-open", tr("Войти по QR-коду", "Sign in with a QR code"))
                    .on_click(cx.listener(|this, _, _, _| {
                        let _ = this.tg.cmds.send(Cmd::Qr);
                    }))
                    .into_any_element();
                self.login_view(tr("Введите номер телефона", "Enter your phone number"), &self.phone, 0, Some(qr), cx)
            }
            Phase::NeedQr(code) => self.qr_view(&code, cx),
            Phase::NeedCode => {
                let back = self.change_number(cx);
                self.login_view(tr("Введите код из Telegram", "Enter the code from Telegram"), &self.code, 1, Some(back), cx)
            }
            Phase::NeedPassword { hint } => {
                let t = if hint.is_empty() {
                    tr("Введите облачный пароль", "Enter your cloud password").to_string()
                } else {
                    tf!("Облачный пароль (подсказка: {hint})", "Cloud password (hint: {hint})")
                };
                let back = self.change_number(cx);
                self.login_view(&t, &self.password, 2, Some(back), cx)
            }
            Phase::Ready { .. } => self.main_view(window, cx),
        };
        // До входа главного окна нет, а прокси бывает нужен именно тут.
        let before_login = !matches!(self.phase, Phase::Ready { .. });
        let proxy_button = before_login.then(|| {
            div().absolute().bottom(px(16.)).left(px(16.)).child(self.pill("proxy-open", tr("Прокси", "Proxy"), cx, |this, _, cx| {
                this.settings_open = true;
                cx.notify();
            }))
        });
        let settings = (before_login && self.settings_open).then(|| self.settings_view(cx));
        let viewer = self.video.as_ref().map(|v| {
            let this = cx.entity().downgrade();
            video::overlay(v, &self.video_focus, move |action, _, cx| {
                this.update(cx, |this, cx| this.video_action(action, cx)).ok();
            })
        });
        // Плавно сменяются только шаги входа и главное окно: смену чатов ведёт сама панель.
        let step: usize = match self.phase {
            Phase::Connecting => 0,
            Phase::NeedKeys => 1,
            Phase::NeedPhone => 2,
            Phase::NeedQr(_) => 3,
            Phase::NeedCode => 4,
            Phase::NeedPassword { .. } => 5,
            Phase::Ready { .. } => 6,
        };
        let first = self.screen_gen == 0;
        div().relative().size_full().bg(c(theme::BACKDROP)).text_color(c(theme::FG))
        // Первым: колесо перехватывается раньше всех прочих слушателей.
        .child(motion::smooth_wheel())
        .child(motion::enter(body, ("screen", step), theme::SLIDE, move |el, t| el.opacity(if first { 1.0 } else { t })))
        .children(before_login.then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(44.))
                .px_4()
                .flex()
                .items_center()
                .window_control_area(WindowControlArea::Drag)
                .child(mac::traffic_lights())
        }))
        .children(self.shared_menu_view(cx))
        .children(viewer)
        .children(before_login.then(|| self.account_back(cx)).flatten())
        .children(photo)
        .children(story)
        .children(self.call_view(cx))
        .children(self.leave_view(cx))
        .children(proxy_button)
        .children(settings)
        .child(self.updates.clone())
        .children(bench::frame_end())
    }
}
