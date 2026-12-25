//! Значок в области уведомлений и очередь уведомлений о новых сообщениях (окошки рисует
//! `ui::toast`). Клик по значку возвращает окно на передний план.

use crate::lang::tr;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_BADGE: u32 = WM_APP + 3;
const ICON_ID: u32 = 1;

static HIDDEN: AtomicIsize = AtomicIsize::new(0);

fn main_window() -> HWND {
    // Только своё: по одному заголовку нашлось бы и окно второй копии.
    own_window().unwrap_or(std::ptr::null_mut())
}

/// Главное окно именно этого процесса: рядом может работать вторая копия.
pub fn own_window() -> Option<HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};
    let title = wide("ciel");
    let mut w = std::ptr::null_mut();
    loop {
        w = unsafe { FindWindowExW(std::ptr::null_mut(), w, std::ptr::null(), title.as_ptr()) };
        if w.is_null() {
            return None;
        }
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(w, &mut process) };
        if process == std::process::id() {
            return Some(w);
        }
    }
}

/// Видно ли главное окно: не спрятано в трей и не свёрнуто.
pub fn main_visible() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    own_window().is_none_or(|w| unsafe { IsWindowVisible(w) != 0 && IsIconic(w) == 0 })
}

/// Убирает одно окно из захвата экрана (снимки, запись, трансляции) или возвращает.
pub fn hide_from_capture(window: HWND, hide: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    unsafe { SetWindowDisplayAffinity(window, if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) != 0 }
}

/// То же со всеми окнами этого процесса. Ответ — получилось ли с главным.
pub fn set_capture_hidden(hide: bool) -> bool {
    unsafe extern "system" fn each(window: HWND, hide: LPARAM) -> i32 {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        if process == std::process::id() {
            hide_from_capture(window, hide != 0);
        }
        1
    }
    unsafe { EnumWindows(Some(each), LPARAM::from(hide)) };
    own_window().is_some_and(|w| hide_from_capture(w, hide))
}

/// Окно убрано в трей.
pub fn hidden() -> bool {
    let w = main_window();
    !w.is_null() && unsafe { IsWindowVisible(w) } == 0
}

/// Прячет главное окно (значок в трее остаётся).
pub fn hide_main() {
    let w = main_window();
    if !w.is_null() {
        unsafe {
            ShowWindow(w, SW_HIDE);
        }
    }
}

pub fn show_main() {
    let w = main_window();
    if !w.is_null() {
        unsafe {
            ShowWindow(w, SW_SHOW);
            ShowWindow(w, SW_RESTORE);
            SetForegroundWindow(w);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fill<const N: usize>(dst: &mut [u16; N], s: &str) {
    for (i, u) in s.encode_utf16().take(N - 1).enumerate() {
        dst[i] = u;
    }
}

unsafe fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ICON_ID;
    nid
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TRAY => {
                match lp as u32 {
                    WM_LBUTTONUP => show_main(),
                    WM_RBUTTONUP => {
                        let menu = CreatePopupMenu();
                        AppendMenuW(menu, MF_STRING, 1, wide(tr("Открыть", "Open")).as_ptr());
                        AppendMenuW(menu, MF_STRING, 2, wide(tr("Выход", "Quit")).as_ptr());
                        let mut pt = std::mem::zeroed();
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, std::ptr::null());
                        DestroyMenu(menu);
                        match cmd {
                            1 => show_main(),
                            2 if crate::tg::unsent::count() > 0 => {
                                show_main();
                                let _ = CLICKS.0.try_send((ACCOUNT.load(Ordering::SeqCst), QUIT_ASKED));
                            }
                            2 => {
                                let nid = base_data(hwnd);
                                Shell_NotifyIconW(NIM_DELETE, &nid);
                                // Идущий звонок сначала кладём: выход обрывает всё сразу.
                                crate::tg::end_calls();
                                crate::vault::clear_opened();
                                std::process::exit(0);
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_BADGE => {
                show_icon(hwnd, wp, false);
                crate::taskbar::show(main_window(), wp);
                0
            }
            // Кнопка на панели задач появляется заново после трея и перезапуска проводника.
            WM_TIMER => {
                let count = SHOWN.load(Ordering::SeqCst);
                if count > 0 {
                    crate::taskbar::show(main_window(), count);
                }
                0
            }
            // Сменился масштаб или экран: значок нужен другого размера.
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                show_icon(hwnd, SHOWN.load(Ordering::SeqCst), false);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let nid = base_data(hwnd);
                Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Запускает поток со скрытым окном и значком в трее.
pub fn start() {
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(|| unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide("ciel_tray");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = hinst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            show_icon(hwnd, 0, true);
            HIDDEN.store(hwnd as isize, Ordering::SeqCst);
            SetTimer(hwnd, 1, 1000, None);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .ok();
}

/// Готовые значки трея: по полосе на размер, кадр 0 обычный, кадр 1 с красным кружком.
const PICTURES: [(u32, &[u8]); 4] = [
    (16, include_bytes!("../assets/tray/16.png")),
    (20, include_bytes!("../assets/tray/20.png")),
    (24, include_bytes!("../assets/tray/24.png")),
    (32, include_bytes!("../assets/tray/32.png")),
];

/// Кадр `at` из полосы нужного размера: ближайший не меньше `want`, а если таких нет, самый крупный.
pub fn frame(pictures: &[(u32, &[u8])], want: u32, at: u32) -> Option<image::RgbaImage> {
    let (side, strip) = pictures.iter().find(|p| p.0 >= want).or_else(|| pictures.last())?;
    let strip = image::load_from_memory(strip).ok()?.into_rgba8();
    Some(image::imageops::crop_imm(&strip, at * side, 0, *side, *side).to_image())
}

/// В трее числа нет: при непрочитанных только кружок, число стоит на панели задач.
fn picture(want: u32, count: usize) -> Option<image::RgbaImage> {
    frame(&PICTURES, want, u32::from(count > 0))
}

/// Размер значка трея с учётом масштаба того экрана, где панель задач.
unsafe fn tray_side() -> u32 {
    unsafe {
        let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        let dpi = if bar.is_null() { GetDpiForSystem() } else { GetDpiForWindow(bar) };
        GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(16) as u32
    }
}

/// Значок трея; картинка берётся как есть.
unsafe fn tray_icon(count: usize) -> Option<HICON> {
    unsafe { icon_of(&picture(tray_side(), count)?) }
}

/// Значок Windows из квадратной картинки. Освобождает вызывающий (`DestroyIcon`).
pub unsafe fn icon_of(picture: &image::RgbaImage) -> Option<HICON> {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let side = picture.width() as i32;
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (side, -side);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(std::ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return None;
        }
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (side * side * 4) as usize);
        for (to, from) in pixels.chunks_exact_mut(4).zip(picture.pixels()) {
            let [r, g, b, a] = from.0;
            to.copy_from_slice(&[b, g, r, a]);
        }
        // Прозрачность берётся из самих пикселей; строки маски выровнены по два байта.
        let empty = vec![0u8; ((side + 15) / 16 * 2 * side) as usize];
        let mask = CreateBitmap(side, side, 1, 1, empty.as_ptr() as *const _);
        let icon = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        DeleteObject(mask);
        DeleteObject(color);
        (!icon.is_null()).then_some(icon)
    }
}

/// Ставит значок и подсказку; `add` — в первый раз.
unsafe fn show_icon(hwnd: HWND, count: usize, add: bool) {
    unsafe {
        let mut nid = base_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_TIP;
        if add {
            nid.uFlags |= NIF_MESSAGE;
            nid.uCallbackMessage = WM_TRAY;
        }
        let own = tray_icon(count);
        nid.hIcon = own.unwrap_or_else(|| LoadIconW(std::ptr::null_mut(), IDI_APPLICATION));
        fill(&mut nid.szTip, &if count == 0 { "ciel".to_string() } else { format!("ciel · {count}") });
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
        // Оболочка держит свою копию значка.
        if let Some(icon) = own {
            DestroyIcon(icon);
        }
    }
}

/// Число, которое сейчас на значке.
static SHOWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Непрочитанные сообщения: кружок в трее и число на панели задач.
pub fn badge(count: usize) {
    let hwnd = HIDDEN.load(Ordering::SeqCst);
    if hwnd != 0 && SHOWN.swap(count, Ordering::SeqCst) != count {
        unsafe {
            PostMessageW(hwnd as HWND, WM_BADGE, count, 0);
        }
    }
}

/// Открытый аккаунт: его уведомления и щелчки по ним.
static ACCOUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static CLICKS: std::sync::LazyLock<(async_channel::Sender<(u32, i64)>, async_channel::Receiver<(u32, i64)>)> = std::sync::LazyLock::new(async_channel::unbounded);

/// Приходит вместо номера чата: «Выход» из меню, пока не всё отправлено.
pub const QUIT_ASKED: i64 = i64::MIN;

pub fn set_account(id: u32) {
    ACCOUNT.store(id, Ordering::SeqCst);
}

/// Щелчки по уведомлениям: аккаунт и чат.
pub fn clicks() -> async_channel::Receiver<(u32, i64)> {
    CLICKS.1.clone()
}

/// Номер открытого аккаунта.
pub fn account() -> u32 {
    ACCOUNT.load(Ordering::SeqCst)
}

/// Что показать в уведомлении.
pub struct Note {
    /// Аккаунт, которому пришло сообщение.
    pub account: u32,
    /// Чат, который откроется по щелчку; 0 — только показать окно.
    pub chat: i64,
    pub title: String,
    /// Автор внутри группы: отдельной строкой.
    pub sender: Option<String>,
    pub text: String,
}

static NOTES: std::sync::LazyLock<(async_channel::Sender<Note>, async_channel::Receiver<Note>)> = std::sync::LazyLock::new(async_channel::unbounded);

/// Очередь уведомлений для окна программы.
pub fn notes() -> async_channel::Receiver<Note> {
    NOTES.1.clone()
}

/// Просит показать окошко уведомления.
pub fn notify(chat: i64, title: &str, text: &str) {
    notify_for(ACCOUNT.load(Ordering::SeqCst), chat, title, text);
}

/// То же для неоткрытого аккаунта.
pub fn notify_for(account: u32, chat: i64, title: &str, text: &str) {
    let _ = NOTES.0.try_send(Note { account, chat, title: title.to_string(), sender: None, text: text.to_string() });
}

/// То же с автором сообщения в группе.
pub fn notify_from(chat: i64, title: &str, sender: Option<&str>, text: &str) {
    let _ = NOTES.0.try_send(Note { account: account(), chat, title: title.to_string(), sender: sender.map(str::to_string), text: text.to_string() });
}

/// Щёлкнули по уведомлению: показываем окно и чат, о котором оно было.
pub fn clicked(account: u32, chat: i64) {
    show_main();
    if chat != 0 {
        let _ = CLICKS.0.try_send((account, chat));
    }
}

/// Убирает значок при выходе, чтобы он не оставался призраком.
pub fn stop() {
    let hwnd = HIDDEN.load(Ordering::SeqCst);
    if hwnd != 0 {
        unsafe {
            SendMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PICTURES, picture, tray_icon, tray_side};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    #[test]
    fn the_icon_holds_the_picture_unchanged() {
        for count in [0, 3, 99] {
            unsafe {
                let want = picture(tray_side(), count).unwrap();
                let side = want.width() as i32;
                let icon = tray_icon(count).unwrap();
                let mut parts: ICONINFO = std::mem::zeroed();
                assert!(GetIconInfo(icon, &mut parts) != 0);
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (side, -side);
                (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
                let mut pixels = vec![0u8; (side * side * 4) as usize];
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                assert_eq!(GetDIBits(dc, parts.hbmColor, 0, side as u32, pixels.as_mut_ptr() as *mut _, &mut info, DIB_RGB_COLORS), side);
                DeleteDC(dc);
                DeleteObject(parts.hbmColor);
                DeleteObject(parts.hbmMask);
                DestroyIcon(icon);
                for (got, from) in pixels.chunks_exact(4).zip(want.pixels()) {
                    let [r, g, b, a] = from.0;
                    // У прозрачных точек цвет не виден и может не сохраниться.
                    assert_eq!(got[3], a);
                    if a == 255 {
                        assert_eq!([got[0], got[1], got[2]], [b, g, r]);
                    }
                }
            }
        }
    }

    #[test]
    fn ready_pictures_are_cut_out_whole() {
        for (side, strip) in PICTURES {
            let strip = image::load_from_memory(strip).unwrap();
            assert_eq!((strip.width(), strip.height()), (side * 2, side));
        }
        // 100% и 125% берут свой размер, 175% и выше — самый крупный.
        for (want, side) in [(16, 16), (20, 20), (24, 24), (28, 32), (32, 32), (48, 32)] {
            assert_eq!(picture(want, 0).unwrap().width(), side);
        }
        // В трее цифр нет: любое число непрочитанных выглядит одинаково.
        assert_ne!(picture(16, 0), picture(16, 1));
        assert_eq!(picture(16, 1), picture(16, 500));
    }
}
