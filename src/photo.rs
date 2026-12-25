//! Фото в ленте: картинка заранее ужимается ровно под свой размер на экране.
//! Без этого видеокарта уменьшает снимок в несколько раз на лету, и он выходит мыльным и рваным.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::*;
use image::{DynamicImage, ImageDecoder as _, ImageReader, Limits, imageops::FilterType};

/// Больше этого по стороне не разбираем: картинку прислал чужой человек.
const MAX_SIDE: u32 = 12_000;
const MAX_ALLOC: u64 = 256 << 20;

/// Что ужать и до какого размера в настоящих пикселях экрана. Нули: целиком, как есть.
#[derive(Clone, Hash, PartialEq, Eq)]
pub struct Key {
    path: PathBuf,
    w: u32,
    h: u32,
    /// Повороты по четверти против часовой стрелки.
    turn: u8,
}

struct Fitted;

impl Asset for Fitted {
    type Source = Key;
    type Output = Option<Arc<RenderImage>>;

    fn load(key: Key, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { render(&key) }
    }
}

/// Размер фото в пузыре. `framed`: рядом есть текст или шапка, узким пузырь не делаем.
pub fn frame(w: i32, h: i32, framed: bool) -> (f32, f32) {
    let (w, h) = if w > 0 && h > 0 { (w as f32, h as f32) } else { (320., 240.) };
    let k = (MAX_W / w).min(MAX_H / h).min(1.0);
    let min_w = if framed { 220. } else { 120. };
    ((w * k).clamp(min_w, MAX_W), (h * k).clamp(80., MAX_H))
}

const MAX_W: f32 = 400.;
const MAX_H: f32 = 420.;

/// Картинка файла, заполняющая рамку `w`×`h` (в логических пикселях).
pub fn source(path: PathBuf, w: f32, h: f32) -> ImageSource {
    ImageSource::Custom(Arc::new(move |window, cx| {
        let scale = window.scale_factor();
        let key = Key { path: path.clone(), w: (w * scale).round() as u32, h: (h * scale).round() as u32, turn: 0 };
        window.use_asset::<Fitted>(&key, cx)?.map(Ok)
    }))
}

/// Картинка целиком из файла кэша или пользователя. Вместо `img(путь)`: тот не читает зашифрованное.
pub fn file(path: impl Into<PathBuf>) -> ImageSource {
    let key = Key::full(path.into());
    ImageSource::Custom(Arc::new(move |window, cx| window.use_asset::<Fitted>(&key, cx)?.map(Ok)))
}

impl Key {
    pub fn full(path: PathBuf) -> Self {
        Self { path, w: 0, h: 0, turn: 0 }
    }

    pub fn fitted(path: PathBuf, w: f32, h: f32) -> Self {
        Self { path, w: (w.round() as u32).max(1), h: (h.round() as u32).max(1), turn: 0 }
    }

    pub fn turned(mut self, turn: u8) -> Self {
        self.turn = turn % 4;
        self
    }
}

/// Картинка целиком, в своём размере. `None`: ещё читается или не читается.
pub fn load_full(path: &std::path::Path, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    load_fitted(&Key::full(path.to_path_buf()), window, cx)
}

pub fn load_fitted(key: &Key, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    window.use_asset::<Fitted>(key, cx)?
}

/// Забывает разобранную картинку, чтобы она не занимала память.
pub fn release(key: &Key, window: &mut Window, cx: &mut App) {
    // use_asset тут нельзя: он работает только во время рисования, а отпускают по клавише или щелчку.
    if let Some(Some(image)) = cx.fetch_asset::<Fitted>(key) {
        cx.drop_image(image, Some(window));
    }
    cx.remove_asset::<Fitted>(key);
}

fn render(key: &Key) -> Option<Arc<RenderImage>> {
    let pic = decode(&key.path)?;
    let pic = if key.w == 0 { pic } else { fit(pic, key.w, key.h) };
    let pic = match key.turn {
        1 => pic.rotate270(),
        2 => pic.rotate180(),
        3 => pic.rotate90(),
        _ => pic,
    };
    let mut out = pic.into_rgba8();
    // GPUI ждёт порядок BGRA.
    out.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new([image::Frame::new(out)])))
}

pub fn decode(path: &std::path::Path) -> Option<DynamicImage> {
    // Формат определяем по содержимому: расширение у присланного файла может врать.
    let file = std::io::BufReader::new(crate::vault::open(path).ok()?);
    let mut reader = ImageReader::new(file).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().ok();
    let mut pic = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turn) = turn {
        pic.apply_orientation(turn);
    }
    Some(pic)
}

/// Обрезает по центру до пропорций рамки и уменьшает. Увеличивать незачем: это сделает видеокарта.
fn fit(pic: DynamicImage, w: u32, h: u32) -> DynamicImage {
    let (w, h) = (w.max(1), h.max(1));
    let (sw, sh) = (pic.width(), pic.height());
    let (cw, ch) = if u64::from(sw) * u64::from(h) > u64::from(sh) * u64::from(w) {
        ((u64::from(sh) * u64::from(w) / u64::from(h)).max(1) as u32, sh)
    } else {
        (sw, (u64::from(sw) * u64::from(h) / u64::from(w)).max(1) as u32)
    };
    let cut = pic.crop_imm((sw - cw) / 2, (sh - ch) / 2, cw, ch);
    if cw <= w {
        return cut;
    }
    cut.resize_exact(w, h, FilterType::Lanczos3)
}

#[cfg(test)]
mod tests {
    use super::{fit, DynamicImage};

    #[test]
    fn fit_crops_to_the_box_and_never_upscales() {
        let pic = DynamicImage::new_rgb8(1280, 960);
        let out = fit(pic.clone(), 500, 500);
        assert_eq!((out.width(), out.height()), (500, 500));
        let out = fit(pic.clone(), 500, 375);
        assert_eq!((out.width(), out.height()), (500, 375));
        let out = fit(DynamicImage::new_rgb8(100, 80), 400, 400);
        assert_eq!((out.width(), out.height()), (80, 80));
    }
}
