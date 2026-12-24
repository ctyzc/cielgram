//! Окошки уведомлений в углу экрана вместо уведомлений Windows, как в Telegram Desktop:
//! щелчок открывает чат, крестик закрывает, правая кнопка закрывает все, фокус не забирается.
//! Пока за компьютером никого нет, окошко ждёт; после первого движения гаснет само.

use std::{
    cell::RefCell,
    path::PathBuf,
    sync::atomic::{AtomicIsize, AtomicU64, Ordering},
    time::Duration,
};

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{Cielgram, mac, motion};
use crate::theme::{self, c};
use crate::tray::Note;

const WIDTH: f32 = 320.;
const HEIGHT: f32 = 86.;
const GAP: f32 = 8.;
const MARGIN: f32 = 12.;
/// Больше стопка не растёт: самое старое уступает место.
const LIMIT: usize = 3;
/// Сколько окошко висит после того, как человек зашевелился.
const STAY: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
struct Open {
    id: u64,
    account: u32,
    chat: i64,
    hwnd: isize,
}

thread_local! {
    /// Открытые окошки, старые впереди. Только главный поток.
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

/// Принимает уведомления из очереди и открывает для них окошки.
pub(super) fn start(window: &mut Window, cx: &mut Context<Cielgram>) {
    // Экран у каждого аккаунта свой, а очередь одна: задача прежнего экрана отменяется,
    // иначе она забрала бы себе следующее уведомление и потеряла его.
    thread_local!(static READER: RefCell<Option<Task<()>>> = const { RefCell::new(None) });
    let notes = crate::tray::notes();
    let task = cx.spawn_in(window, async move |this, cx| {
        while let Ok(note) = notes.recv().await {
            let shown = this.update(cx, |this, cx| {
                // В памяти фото только у открытого аккаунта, у остальных берём с диска.
                let picture = this.avatars.get(&note.chat).filter(|_| note.account == crate::tray::account()).cloned();
                let picture = picture.or_else(|| photo_on_disk(note.account, note.chat));
                show(note, picture, cx);
            });
            if shown.is_err() {
                break;
            }
        }
    });
    READER.set(Some(task));
    demo(cx);
}

/// Уже скачанное фото чата любого аккаунта.
fn photo_on_disk(account: u32, chat: i64) -> Option<PathBuf> {
    let path = crate::accounts::dir_of(&crate::data_dir(), account).join("avatars").join(format!("{chat}.jpg"));
    path.is_file().then_some(path)
}

/// `CIEL_DEMO_TOAST=1`: несколько примеров через пару секунд после запуска демо.
fn demo(cx: &mut Context<Cielgram>) {
    if !crate::desktop::demo() || std::env::var_os("CIEL_DEMO_TOAST").is_none() {
        return;
    }
    cx.spawn(async move |_, cx| {
        cx.background_executor().timer(Duration::from_secs(2)).await;
        crate::tray::notify(1, "Анна", "привет! ты где?");
        crate::tray::notify_from(2, "Рабочий чат", Some("Борис"), "Скинул макет, посмотри, когда будет минутка");
        crate::tray::notify(3, "Очень длинное название канала, которое не помещается", "И очень длинный текст сообщения, который должен переноситься на вторую строку и обрываться многоточием в конце 🙂");
    })
    .detach();
}

/// Не мешаем полноэкранной игре и показу презентации — Windows свои уведомления тоже прятала.
fn busy() -> bool {
    use windows_sys::Win32::UI::Shell::*;
    let mut state = 0;
    let asked = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    asked && matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

/// Тот же звук, что был у уведомлений Windows.
fn sound() {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    let name: Vec<u16> = "Notification.Default\0".encode_utf16().collect();
    unsafe { PlaySoundW(name.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
}

fn show(note: Note, picture: Option<PathBuf>, cx: &mut App) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let demo = crate::desktop::demo();
    if !demo {
        if busy() {
            return;
        }
        sound();
    }
    // Демо не вылезает на главный экран.
    let main = cx.primary_display().map(|d| d.id());
    let display = cx.displays().into_iter().find(|d| demo && Some(d.id()) != main).or_else(|| cx.primary_display());
    let Some(display) = display else { return };
    let area = display.visible_bounds();
    let corner = point(area.origin.x + area.size.width - px(WIDTH + MARGIN), area.origin.y + area.size.height - px(HEIGHT + MARGIN));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(corner, size(px(WIDTH), px(HEIGHT))))),
        display_id: Some(display.id()),
        kind: WindowKind::PopUp,
        focus: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        titlebar: None,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    gpui_kit::open_window(options, cx, move |window, cx| {
        let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        if hwnd != 0 {
            keep_in_background(hwnd as HWND);
            add(Open { id, account: note.account, chat: note.chat, hwnd }, cx);
        }
        cx.new(|cx| Toast::new(id, note, picture, cx))
    })
    .detach_and_log_err(cx);
}

static ORIGINAL: AtomicIsize = AtomicIsize::new(0);

/// GPUI по щелчку активирует окно; уведомление не должно отнимать фокус у игры или редактора.
unsafe extern "system" fn quiet(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    unsafe {
        let original: WNDPROC = std::mem::transmute::<isize, WNDPROC>(ORIGINAL.load(Ordering::Relaxed));
        CallWindowProcW(original, hwnd, msg, wp, lp)
    }
}

fn keep_in_background(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as isize);
        ORIGINAL.store(GetWindowLongPtrW(hwnd, GWLP_WNDPROC), Ordering::Relaxed);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, quiet as *const () as isize);
        // Режим стримера: окошко тоже не попадает в захват экрана.
        crate::privacy::cover(hwnd);
    }
}

fn add(new: Open, cx: &mut App) {
    let extra = OPEN.with_borrow_mut(|open| {
        open.push(new);
        let over = open.len().saturating_sub(LIMIT);
        open.drain(..over).collect::<Vec<_>>()
    });
    extra.iter().for_each(destroy);
    restack(cx);
}

fn destroy(one: &Open) {
    unsafe { PostMessageW(one.hwnd as HWND, WM_CLOSE, 0, 0) };
}

/// Закрывает отобранные окошки и сдвигает остальные к углу.
fn close(which: impl Fn(&Open) -> bool, cx: &mut App) {
    let gone = OPEN.with_borrow_mut(|open| {
        let gone: Vec<Open> = open.iter().copied().filter(|o| which(o)).collect();
        open.retain(|o| !which(o));
        gone
    });
    if !gone.is_empty() {
        gone.iter().for_each(destroy);
        restack(cx);
    }
}

/// Чат открыли или прочитали: его окошки больше не нужны.
pub(super) fn dismiss(chat: i64, cx: &mut App) {
    let account = crate::tray::account();
    close(|o| o.account == account && o.chat == chat, cx);
}

/// Расставляет окошки стопкой от правого нижнего угла, новое — внизу.
fn restack(cx: &mut App) {
    // Отдельной задачей: перемещение окна сразу зовёт обработчики GPUI, пока приложение занято.
    cx.foreground_executor()
        .spawn(async {
            let open = OPEN.with_borrow(Clone::clone);
            for (place, one) in open.iter().rev().enumerate() {
                unsafe { put(one.hwnd as HWND, place as i32) };
            }
        })
        .detach();
}

unsafe fn put(hwnd: HWND, place: i32) {
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    unsafe {
        let mut own: RECT = std::mem::zeroed();
        let mut card: RECT = std::mem::zeroed();
        let mut start: POINT = std::mem::zeroed();
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetWindowRect(hwnd, &mut own) == 0
            || GetClientRect(hwnd, &mut card) == 0
            || ClientToScreen(hwnd, &mut start) == 0
            || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
        {
            return;
        }
        let scale = GetDpiForWindow(hwnd) as f32 / 96.;
        let (gap, margin) = ((GAP * scale) as i32, (MARGIN * scale) as i32);
        // Вокруг карточки у окна есть невидимые поля: отступы считаются от самой карточки.
        let x = monitor.rcWork.right - margin - card.right - (start.x - own.left);
        let y = monitor.rcWork.bottom - margin - card.bottom - place * (card.bottom + gap) - (start.y - own.top);
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Когда человек в последний раз трогал мышь или клавиатуру.
fn last_input() -> u32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

struct Toast {
    id: u64,
    note: Note,
    picture: Option<PathBuf>,
    hovered: bool,
    leaving: bool,
}

impl Toast {
    fn new(id: u64, note: Note, picture: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let born = last_input();
        cx.spawn(async move |this, cx| {
            let mut left = STAY;
            while !left.is_zero() {
                cx.background_executor().timer(TICK).await;
                let Ok(hovered) = this.update(cx, |this, cx| {
                    // Фото могло докачаться уже после появления окошка.
                    if this.picture.is_none() {
                        this.picture = photo_on_disk(this.note.account, this.note.chat);
                        if this.picture.is_some() {
                            cx.notify();
                        }
                    }
                    this.hovered
                }) else {
                    return;
                };
                if hovered {
                    left = STAY;
                } else if last_input() != born {
                    left = left.saturating_sub(TICK);
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.leaving = true;
                cx.notify();
            });
            cx.background_executor().timer(theme::SLIDE).await;
            let _ = this.update(cx, |_, cx| close(|o| o.id == id, cx));
        })
        .detach();
        Self { id, note, picture, hovered: false, leaving: false }
    }
}

impl Render for Toast {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, account, chat) = (self.id, self.note.account, self.note.chat);
        let shown = motion::value("toast-shown", if self.leaving { 0. } else { 1. }, theme::SLIDE, window, cx);
        let text_lines = if self.note.sender.is_some() { 1 } else { 2 };
        let card = div()
            .id("toast")
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .pl(px(11.))
            .pr(px(10.))
            .rounded(px(10.))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(theme::BORDER))
            .cursor_pointer()
            .on_hover(cx.listener(|this, over, _, _| this.hovered = *over))
            .on_click(move |_, _, cx| {
                close(|o| o.id == id, cx);
                crate::tray::clicked(account, chat);
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| close(|_| true, cx))
            .child(mac::avatar(chat, &self.note.title, self.picture.clone(), 62.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    // Справа от названия стоит крестик.
                    .child(div().mr(px(20.)).truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::FG)).child(self.note.title.clone()))
                    .when_some(self.note.sender.clone(), |d, sender| d.child(div().truncate().text_color(c(theme::link(false))).child(sender)))
                    .child(div().line_clamp(text_lines).text_ellipsis().text_color(c(theme::DIALOG_TEXT)).child(self.note.text.replace('\n', " "))),
            )
            .child(
                div()
                    .id("toast-close")
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(11.))
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .child(mac::icon(IconName::Close, 14., theme::SUB))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        close(|o| o.id == id, cx);
                    }),
            );
        // Въезжает справа, гаснет на месте.
        div().size_full().opacity(shown).child(motion::enter(div().size_full().relative().child(card), "toast-enter", theme::SLIDE, |el, t| {
            el.left(px((1. - t) * 40.)).opacity(t)
        }))
    }
}
