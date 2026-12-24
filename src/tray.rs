//! Значок в области уведомлений и всплывающие уведомления о новых сообщениях.
//! Клик по значку возвращает окно на передний план.

use crate::lang::tr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_NOTIFY_NOW: u32 = WM_APP + 2;
const WM_BADGE: u32 = WM_APP + 3;
const ICON_ID: u32 = 1;

static HIDDEN: AtomicIsize = AtomicIsize::new(0);
static PENDING: Mutex<Option<(String, String)>> = Mutex::new(None);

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

/// Убирает главное окно из захвата экрана (снимки, запись, трансляции) или возвращает.
pub fn set_capture_hidden(hide: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    own_window().is_some_and(|w| unsafe { SetWindowDisplayAffinity(w, if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) != 0 })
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
                    // Щелчок по уведомлению: показываем окно и чат, о котором оно было.
                    NIN_BALLOONUSERCLICK => {
                        show_main();
                        let chat = NOTIFIED.load(Ordering::SeqCst);
                        if chat != 0 {
                            let _ = CLICKS.0.try_send(chat);
                        }
                    }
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
                                let _ = CLICKS.0.try_send(QUIT_ASKED);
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
                let mut nid = base_data(hwnd);
                nid.uFlags = NIF_ICON | NIF_TIP;
                let painted = painted_icon(wp);
                nid.hIcon = painted.unwrap_or_else(|| small_icon());
                fill(&mut nid.szTip, &if wp == 0 { "ciel".to_string() } else { format!("ciel · {wp}") });
                Shell_NotifyIconW(NIM_MODIFY, &nid);
                // Оболочка держит свою копию значка.
                if let Some(icon) = painted {
                    DestroyIcon(icon);
                }
                0
            }
            WM_NOTIFY_NOW => {
                if let Some((title, text)) = PENDING.lock().ok().and_then(|mut p| p.take()) {
                    let mut nid = base_data(hwnd);
                    nid.uFlags = NIF_INFO;
                    fill(&mut nid.szInfoTitle, &title);
                    fill(&mut nid.szInfo, &text);
                    nid.dwInfoFlags = NIIF_NONE;
                    Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
                0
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
            let mut nid = base_data(hwnd);
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = small_icon();
            fill(&mut nid.szTip, "ciel");
            Shell_NotifyIconW(NIM_ADD, &nid);
            HIDDEN.store(hwnd as isize, Ordering::SeqCst);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .ok();
}

/// Значок из ресурсов программы нужного размера; без него (в тестах) — системный.
unsafe fn app_icon(side: i32) -> HICON {
    unsafe {
        let own = LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as *const u16, IMAGE_ICON, side, side, LR_SHARED);
        if own.is_null() { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) } else { own as HICON }
    }
}

/// Значок в размере трея: чтобы оболочка не уменьшала крупный и не мылила его.
unsafe fn small_icon() -> HICON {
    unsafe { app_icon(GetSystemMetrics(SM_CXSMICON)) }
}

/// Значок программы с числом на нём. `None` — без числа или значок не нарисовался.
unsafe fn painted_icon(count: usize) -> Option<HICON> {
    use windows_sys::Win32::Graphics::Gdi::*;
    const SIDE: i32 = 32;
    if count == 0 {
        return None;
    }
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (SIDE, -SIDE);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits = std::ptr::null_mut();
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let color = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if color.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, color);
        DrawIconEx(dc, 0, 0, app_icon(SIDE), SIDE, SIDE, 0, std::ptr::null_mut(), DI_NORMAL);
        GdiFlush();
        crate::badges::paint(std::slice::from_raw_parts_mut(bits as *mut u8, (SIDE * SIDE * 4) as usize), SIDE as usize, count);
        SelectObject(dc, old);
        DeleteDC(dc);
        // Прозрачность берётся из самих пикселей, маска нужна только по форме.
        let empty = [0u8; (SIDE * SIDE / 8) as usize];
        let mask = CreateBitmap(SIDE, SIDE, 1, 1, empty.as_ptr() as *const _);
        let icon = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        DeleteObject(mask);
        DeleteObject(color);
        (!icon.is_null()).then_some(icon)
    }
}

/// Показывает на значке число чатов с непрочитанным.
pub fn badge(count: usize) {
    static SHOWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let hwnd = HIDDEN.load(Ordering::SeqCst);
    if hwnd != 0 && SHOWN.swap(count, Ordering::SeqCst) != count {
        unsafe {
            PostMessageW(hwnd as HWND, WM_BADGE, count, 0);
        }
    }
}

/// Чат последнего уведомления.
static NOTIFIED: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static CLICKS: std::sync::LazyLock<(async_channel::Sender<i64>, async_channel::Receiver<i64>)> = std::sync::LazyLock::new(async_channel::unbounded);

/// Приходит вместо номера чата: «Выход» из меню, пока не всё отправлено.
pub const QUIT_ASKED: i64 = i64::MIN;

/// Щелчки по уведомлениям: номера чатов.
pub fn clicks() -> async_channel::Receiver<i64> {
    CLICKS.1.clone()
}

/// Показывает всплывающее уведомление от значка в трее.
pub fn notify(chat: i64, title: &str, text: &str) {
    NOTIFIED.store(chat, Ordering::SeqCst);
    let hwnd = HIDDEN.load(Ordering::SeqCst);
    if hwnd == 0 {
        return;
    }
    if let Ok(mut p) = PENDING.lock() {
        *p = Some((title.to_string(), text.to_string()));
    }
    unsafe {
        PostMessageW(hwnd as HWND, WM_NOTIFY_NOW, 0, 0);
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
