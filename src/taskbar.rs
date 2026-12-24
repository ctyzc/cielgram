//! Красный значок с числом непрочитанных поверх кнопки программы на панели задач.

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::HSTRING;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, IsWindowVisible, SM_CXSMICON};

/// Готовые значки: по полосе на размер, кадры «1»…«9» и «9+».
const PICTURES: [(u32, &[u8]); 4] = [
    (16, include_bytes!("../assets/overlay/16.png")),
    (20, include_bytes!("../assets/overlay/20.png")),
    (24, include_bytes!("../assets/overlay/24.png")),
    (32, include_bytes!("../assets/overlay/32.png")),
];

/// Кадр для числа; 0 — значка нет. Больше девяти — «9+».
fn picture(want: u32, count: usize) -> Option<image::RgbaImage> {
    let at = count.min(10).checked_sub(1)? as u32;
    crate::tray::frame(&PICTURES, want, at)
}

thread_local! {
    static LIST: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
}

fn list() -> Option<ITaskbarList3> {
    LIST.with_borrow_mut(|list| {
        if list.is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let made: Option<ITaskbarList3> = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok();
                *list = made.filter(|l| l.HrInit().is_ok());
            }
        }
        list.clone()
    })
}

/// Ставит или убирает значок на кнопке окна. Пока окно спрятано в трей, кнопки нет:
/// поток трея повторяет вызов, и значок возвращается вместе с ней.
pub fn show(window: windows_sys::Win32::Foundation::HWND, count: usize) {
    if window.is_null() || unsafe { IsWindowVisible(window) } == 0 {
        return;
    }
    let Some(list) = list() else { return };
    let side = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(window)) }.max(16) as u32;
    let icon = picture(side, count).and_then(|p| unsafe { crate::tray::icon_of(&p) });
    let text = HSTRING::from(if icon.is_some() { tf!("Непрочитанных: {count}", "Unread: {count}") } else { String::new() });
    unsafe {
        let _ = list.SetOverlayIcon(HWND(window), HICON(icon.unwrap_or(std::ptr::null_mut())), &text);
        // Панель задач держит свою копию значка.
        if let Some(icon) = icon {
            DestroyIcon(icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PICTURES, picture};

    #[test]
    fn numbers_above_nine_read_as_nine_plus() {
        for (side, strip) in PICTURES {
            let strip = image::load_from_memory(strip).unwrap();
            assert_eq!((strip.width(), strip.height()), (side * 10, side));
        }
        assert!(picture(16, 0).is_none());
        assert_ne!(picture(16, 9), picture(16, 10));
        assert_eq!(picture(16, 10), picture(16, 5000));
        assert_eq!(picture(28, 1).unwrap().width(), 32);
    }
}
