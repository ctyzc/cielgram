//! Копирование фото в буфер обмена Windows. GPUI кладёт только PNG, а Paint и многие другие
//! программы вставляют лишь обычный растр (CF_DIB), поэтому кладём оба.

use std::path::Path;

use windows_sys::Win32::{
    Foundation::GlobalFree,
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::Input::KeyboardAndMouse::GetActiveWindow,
};

const CF_DIB: u32 = 8;

/// Картинка, готовая к отправке в буфер. Готовится в фоне: большое фото разбирается долго.
pub struct Prepared {
    dib: Vec<u8>,
    png: Vec<u8>,
}

pub fn prepare(path: &Path) -> Option<Prepared> {
    let pic = crate::photo::decode(path)?.into_rgba8();
    let mut png = std::io::Cursor::new(Vec::new());
    pic.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Prepared { dib: dib(&pic), png: png.into_inner() })
}

/// Заголовок BITMAPINFOHEADER и строки снизу вверх, по 4 байта на точку в порядке BGRA.
/// Прозрачное кладётся на белое: в CF_DIB прозрачности нет.
fn dib(pic: &image::RgbaImage) -> Vec<u8> {
    let (w, h) = pic.dimensions();
    let mut out = Vec::with_capacity(40 + w as usize * h as usize * 4);
    for v in [40, w, h] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.resize(40, 0);
    for y in (0..h).rev() {
        for x in 0..w {
            let [r, g, b, a] = pic.get_pixel(x, y).0;
            let mix = |v: u8| ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
            out.extend_from_slice(&[mix(b), mix(g), mix(r), 255]);
        }
    }
    out
}

/// Зовётся из потока окна: без окна-владельца Windows может не принять данные.
pub fn put(picture: &Prepared) -> bool {
    let name: Vec<u16> = "PNG\0".encode_utf16().collect();
    // SAFETY: буфер открывается и закрывается здесь же, память отдаётся системе только при успехе.
    unsafe {
        if OpenClipboard(GetActiveWindow()) == 0 {
            return false;
        }
        EmptyClipboard();
        let done = set(CF_DIB, &picture.dib);
        set(RegisterClipboardFormatW(name.as_ptr()), &picture.png);
        CloseClipboard();
        done
    }
}

/// # Safety
/// Буфер обмена должен быть открыт этим потоком.
unsafe fn set(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if block.is_null() {
            return false;
        }
        let to = GlobalLock(block);
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
            GlobalUnlock(block);
            if !SetClipboardData(format, block).is_null() {
                return true;
            }
        }
        GlobalFree(block);
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dib_is_bottom_up_bgra_on_white() {
        let mut pic = image::RgbaImage::new(1, 2);
        pic.put_pixel(0, 0, image::Rgba([10, 20, 30, 255]));
        pic.put_pixel(0, 1, image::Rgba([0, 0, 0, 0]));
        let out = super::dib(&pic);
        assert_eq!(out.len(), 40 + 8);
        assert_eq!(&out[..12], [40, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(&out[40..], [255, 255, 255, 255, 30, 20, 10, 255]);
    }
}
