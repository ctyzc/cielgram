//! Просмотр фото внутри окна: тёмный фон, масштаб колесом, перетаскивание, листание по фото чата.

use crate::lang::tr;
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{Cielgram, motion};
use crate::{model::{Cmd, MediaKind}, photo, theme};
use std::time::{Duration, Instant};

/// Поля вокруг снимка: сверху кнопки, по бокам стрелки.
const TOP: f32 = 56.;
const SIDE: f32 = 64.;
const BOTTOM: f32 = 16.;
const MAX_ZOOM: f32 = 8.;

pub(super) struct Viewer {
    pub chat: i64,
    pub id: i32,
    /// Где снимок лежал в ленте, когда его открыли или долистали до него: отсюда его удобно
    /// разворачивать и сюда сворачивать.
    pub origin: Option<Bounds<Pixels>>,
    zoom: f32,
    /// Сдвиг центра снимка от середины свободного места.
    pan: Point<Pixels>,
    /// Где схватили и какой тогда был сдвиг.
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    /// Где снимок нарисован в последний раз: щелчок мимо него закрывает просмотр.
    shown: Bounds<Pixels>,
    /// Крупные картинки, которые держим только пока смотрим.
    loaded: Vec<photo::Key>,
    pub copied: bool,
    pub saved: bool,
    /// Когда открыли: отсюда проявляется фон. `None` — листание, всё уже на месте.
    opened: Option<Instant>,
    /// Когда снимок нарисовался впервые: отсюда он разворачивается.
    appeared: Option<Instant>,
    closing: Option<Instant>,
}

impl Viewer {
    pub fn new(chat: i64, id: i32, origin: Option<Bounds<Pixels>>) -> Self {
        Self { chat, id, origin, zoom: 1., pan: Point::default(), drag: None, shown: Bounds::default(), loaded: Vec::new(), copied: false, saved: false, opened: Some(Instant::now()), appeared: None, closing: None }
    }

    fn set_zoom(&mut self, zoom: f32, anchor: Point<Pixels>) {
        let zoom = zoom.clamp(1., MAX_ZOOM);
        // Точка под курсором остаётся на месте.
        let center = self.shown.center();
        let k = zoom / self.zoom;
        let moved = point((anchor.x - center.x) * (1. - k), (anchor.y - center.y) * (1. - k));
        self.pan = if zoom <= 1. { Point::default() } else { self.pan + moved };
        self.zoom = zoom;
    }
}

/// Размер снимка на экране без увеличения: целиком в свободном месте и не крупнее оригинала.
fn fitted(pixels: (f32, f32), scale: f32, area: (f32, f32)) -> (f32, f32) {
    let (w, h) = (pixels.0.max(1.) / scale, pixels.1.max(1.) / scale);
    let k = (area.0 / w).min(area.1 / h).min(1.);
    (w * k, h * k)
}

/// Сдвиг не даёт увести снимок дальше его собственного края.
fn clamp_pan(pan: f32, size: f32, area: f32) -> f32 {
    let room = ((size - area) / 2.).max(0.);
    pan.clamp(-room, room)
}

impl Cielgram {
    pub(super) fn open_photo(&mut self, chat: i64, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let origin = self.media.borrow().places.borrow().get(&(chat, id)).copied();
        self.photo_viewer = Some(Viewer::new(chat, id, origin));
        // Фокус уходит из поля ввода, иначе стрелки и Enter достанутся ему.
        window.focus(&self.photo_focus, cx);
        cx.notify();
    }

    /// Закрывает плавно: снимок уезжает на своё место в ленте.
    pub(super) fn close_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return self.drop_photo(window, cx);
        }
        if let Some(v) = &mut self.photo_viewer {
            if v.closing.is_none() {
                v.closing = Some(Instant::now());
                v.drag = None;
                // Лента могла подвинуться, пока смотрели.
                v.origin = self.media.borrow().places.borrow().get(&(v.chat, v.id)).copied();
            }
        }
        cx.notify();
    }

    fn drop_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut v) = self.photo_viewer.take() {
            release(&mut v, window, cx);
        }
        cx.notify();
    }

    /// Фото чата по порядку, без скрытых фильтрами.
    fn photos(&self, chat: i64) -> Vec<i32> {
        // Открыто из профиля: листаются фото открытой там вкладки, от старых к новым.
        if self.info_open && self.shared.is_open(chat) {
            return self.shared_items().iter().rev().filter(|m| m.media.as_ref().is_some_and(|i| i.kind == MediaKind::Photo)).map(|m| m.id).collect();
        }
        let filters = self.filters.list.borrow();
        self.msgs
            .get(&chat)
            .into_iter()
            .flatten()
            .filter(|m| m.media.as_ref().is_some_and(|i| i.kind == MediaKind::Photo))
            .filter(|m| !filters.hides(m.chat_id, m.id, m.outgoing, &m.text))
            .map(|m| m.id)
            .collect()
    }

    fn step_photo(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut v) = self.photo_viewer.take() else { return };
        let list = self.photos(v.chat);
        let next = list.iter().position(|&x| x == v.id).and_then(|at| at.checked_add_signed(by)).and_then(|at| Some((at, *list.get(at)?)));
        if let Some((at, id)) = next {
            release(&mut v, window, cx);
            let origin = self.media.borrow().places.borrow().get(&(v.chat, id)).copied();
            v = Viewer::new(v.chat, id, origin);
            v.opened = None;
            // Дошли до самого старого из загруженных: просим ещё.
            if at == 0 && self.info_open && self.shared.is_open(v.chat) {
                self.shared_more(cx);
            } else if at == 0 && self.selected == Some(v.chat) {
                self.load_older(v.chat);
            }
        }
        self.photo_viewer = Some(v);
        cx.notify();
    }

    /// Файл открытого фото, если он уже в кэше.
    fn viewed_file(&self) -> Option<std::path::PathBuf> {
        let v = self.photo_viewer.as_ref()?;
        let st = self.media.borrow();
        st.previews.get(&(v.chat, v.id)).into_iter().chain(st.done.get(&(v.chat, v.id))).find(|p| p.exists()).cloned()
    }

    fn save_photo(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.viewed_file() else { return };
        let Some(v) = &self.photo_viewer else { return };
        if v.saved {
            return;
        }
        let stem = super::photo_stem(self.media_info((v.chat, v.id)).map_or("", |i| i.label.as_str()));
        match super::save_to_downloads(&path, &stem) {
            Ok(()) => {
                if let Some(v) = &mut self.photo_viewer {
                    v.saved = true;
                }
            }
            Err(e) => self.error = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}")),
        }
        cx.notify();
    }

    fn copy_photo(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.viewed_file() else { return };
        let Some(id) = self.photo_viewer.as_ref().map(|v| v.id) else { return };
        cx.spawn(async move |this, cx| {
            let ready = cx.background_executor().spawn(async move { crate::clipboard_image::prepare(&path) }).await;
            this.update(cx, |this, cx| {
                let done = ready.is_some_and(|p| crate::clipboard_image::put(&p));
                match &mut this.photo_viewer {
                    Some(v) if done && v.id == id => v.copied = true,
                    _ if !done => this.error = Some(tr("Не удалось скопировать фото", "Could not copy the photo").into()),
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Клавиши, пока открыт просмотр.
    pub(super) fn photo_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let command = key.modifiers.control;
        let center = self.photo_viewer.as_ref().map(|v| v.shown.center()).unwrap_or_default();
        match key.key.as_str() {
            "escape" => self.close_photo(window, cx),
            "left" => self.step_photo(-1, window, cx),
            "right" => self.step_photo(1, window, cx),
            "c" | "с" if command => self.copy_photo(cx),
            "s" | "ы" if command => self.save_photo(cx),
            "=" | "+" | "-" => {
                if let Some(v) = &mut self.photo_viewer {
                    let k = if key.key == "-" { 1. / 1.25 } else { 1.25 };
                    v.set_zoom(v.zoom * k, center);
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    pub(super) fn photo_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (chat, id) = self.photo_viewer.as_ref().map(|v| (v.chat, v.id))?;
        let list = self.photos(chat);
        let Some(at) = list.iter().position(|&x| x == id) else {
            // Сообщение удалили или скрыли, пока смотрели.
            self.drop_photo(window, cx);
            return None;
        };
        if self.photo_viewer.as_ref().and_then(|v| v.closing).is_some_and(|c| passed(c, theme::SLIDE) >= 1.) {
            self.drop_photo(window, cx);
            return None;
        }
        let path = self.viewed_file();
        if path.is_none() && self.media.borrow_mut().busy.insert((chat, id)) {
            let _ = self.tg.cmds.send(Cmd::Download { chat, id });
        }

        let view = window.viewport_size();
        let scale = window.scale_factor();
        let area = ((view.width / px(1.) - SIDE * 2.).max(100.), (view.height / px(1.) - TOP - BOTTOM).max(100.));
        let middle = point(view.width / 2., px(TOP + area.1 / 2.));
        let full = path.as_ref().and_then(|p| photo::load_full(p, window, cx));
        let still = cx.reduce_motion();
        let v = self.photo_viewer.as_mut()?;
        // Открытие 0 → 1, закрытие 1 → 0.
        let shut = v.closing.map(|c| theme::ease_out_cubic(passed(c, theme::SLIDE)));
        let dim = match (shut, v.opened) {
            (Some(s), _) => 1. - s,
            (None, Some(at)) if !still => passed(at, theme::FADE),
            _ => 1.,
        };
        let mut moving = dim < 1. || v.closing.is_some();

        let mut picture = None;
        v.shown = Bounds::default();
        if let (Some(path), Some(full)) = (&path, &full) {
            let pixels = full.size(0);
            let (w, h) = fitted((i32::from(pixels.width) as f32, i32::from(pixels.height) as f32), scale, area);
            let (zw, zh) = (w * v.zoom, h * v.zoom);
            v.pan = point(px(clamp_pan(v.pan.x / px(1.), zw, area.0)), px(clamp_pan(v.pan.y / px(1.), zh, area.1)));
            let origin = point(middle.x + v.pan.x - px(zw / 2.), middle.y + v.pan.y - px(zh / 2.));
            v.shown = Bounds::new(origin, size(px(zw), px(zh)));
            let big = photo::Key::full(path.clone());
            if !v.loaded.contains(&big) {
                v.loaded.push(big);
            }
            // Целиком показываем заранее уменьшенную копию: она чётче. При увеличении нужен оригинал.
            let small = (v.zoom <= 1.).then(|| {
                let key = photo::Key::fitted(path.clone(), w * scale, h * scale);
                if !v.loaded.contains(&key) {
                    v.loaded.push(key.clone());
                }
                photo::load_fitted(&key, window, cx)
            });
            let image = small.flatten().unwrap_or_else(|| full.clone());
            let grown = match (shut, v.opened) {
                (Some(s), _) => 1. - s,
                (None, Some(_)) if !still => {
                    let t = passed(*v.appeared.get_or_insert_with(Instant::now), theme::SLIDE);
                    moving |= t < 1.;
                    motion::ease(t)
                }
                _ => 1.,
            };
            // Без места в ленте снимок просто чуть подрастает на свету.
            let from = v.origin.filter(|o| o.size.width > px(0.) && o.size.height > px(0.));
            let start = from.unwrap_or_else(|| {
                let c = v.shown.center();
                Bounds::new(point(c.x - px(zw * 0.46), c.y - px(zh * 0.46)), size(px(zw * 0.92), px(zh * 0.92)))
            });
            let frame = if grown == 1. { v.shown } else { lerp(start, v.shown, grown) };
            let inside = cover(frame, zw / zh);
            picture = Some(
                div()
                    .absolute()
                    .left(frame.origin.x)
                    .top(frame.origin.y)
                    .w(frame.size.width)
                    .h(frame.size.height)
                    .overflow_hidden()
                    .when(from.is_none(), |d| d.opacity(grown.clamp(0., 1.)))
                    .child(
                        img(ImageSource::from(image))
                            .absolute()
                            .left(inside.origin.x)
                            .top(inside.origin.y)
                            .w(inside.size.width)
                            .h(inside.size.height),
                    ),
            );
        }

        let button = |id: &'static str, label: &str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded(px(10.))
                .bg(hsla(0., 0., 0.0, 0.6))
                .hover(|s| s.bg(hsla(0., 0., 0.2, 0.85)))
                .cursor_pointer()
                .child(label.to_string())
        };
        let arrow = |name: &'static str, glyph: &'static str, by: isize, cx: &mut Context<Self>| {
            div()
                .id(name)
                .absolute()
                .top(middle.y - px(22.))
                .size(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(hsla(0., 0., 0.0, 0.6))
                .hover(|s| s.bg(hsla(0., 0., 0.2, 0.85)))
                .cursor_pointer()
                .text_xl()
                .child(glyph)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.step_photo(by, window, cx);
                }))
        };
        let (copied, saved, zoomed) = (v.copied, v.saved, v.zoom > 1.);
        if moving {
            window.request_animation_frame();
        }
        let bar = div()
            .opacity(dim)
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(TOP))
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().flex().child(div().px_3().py_1().rounded(px(10.)).bg(hsla(0., 0., 0.0, 0.6)).child(tf!("{} из {}", "{} of {}", at + 1, list.len()))))
            .child(button("photo-copy", if copied { tr("Скопировано", "Copied") } else { tr("Копировать", "Copy") })
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.copy_photo(cx);
                })))
            .child(button("photo-save", if saved { tr("Сохранено в «Загрузки»", "Saved to Downloads") } else { tr("Сохранить", "Save") })
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.save_photo(cx);
                })))
            .child(button("photo-close", "✕").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_photo(window, cx);
            })));

        Some(
            div()
                .id("photo-viewer")
                .track_focus(&self.photo_focus)
                .absolute()
                .inset_0()
                .occlude()
                .overflow_hidden()
                .bg(hsla(0., 0., 0.0, 0.92 * dim))
                .text_color(hsla(0., 0., 1.0, 0.95))
                .when(zoomed, |d| d.cursor_pointer())
                .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    // Иначе щелчок заберёт фокус и клавиши уйдут мимо.
                    window.prevent_default();
                    let Some(v) = &mut this.photo_viewer else { return };
                    let loading = v.shown == Bounds::default();
                    if loading || v.shown.contains(&ev.position) {
                        if ev.click_count == 2 {
                            let zoom = if v.zoom > 1. { 1. } else { 2.5 };
                            v.set_zoom(zoom, ev.position);
                            cx.notify();
                        }
                        v.drag = Some((ev.position, v.pan));
                    } else {
                        this.close_photo(window, cx);
                    }
                }))
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    let Some(v) = &mut this.photo_viewer else { return };
                    let Some((from, pan)) = v.drag else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        v.drag = None;
                    } else if v.zoom > 1. {
                        v.pan = pan + (ev.position - from);
                        cx.notify();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| {
                    if let Some(v) = &mut this.photo_viewer {
                        v.drag = None;
                    }
                }))
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    let Some(v) = &mut this.photo_viewer else { return };
                    let lines = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => d.y / px(40.),
                    };
                    // Один щелчок колеса в Windows это три строки: от него масштаб меняется на четверть.
                    v.set_zoom(v.zoom * 1.25f32.powf((lines / 3.).clamp(-3., 3.)), ev.position);
                    cx.notify();
                }))
                .map(|d| match picture {
                    Some(picture) => d.child(picture),
                    None => d.child(div().size_full().flex().items_center().justify_center().child(tr("загрузка…", "loading…"))),
                })
                .child(bar)
                .children((at > 0).then(|| arrow("photo-prev", "‹", -1, cx).left(px(10.)).opacity(dim)))
                .children((at + 1 < list.len()).then(|| arrow("photo-next", "›", 1, cx).right(px(10.)).opacity(dim)))
                .into_any_element(),
        )
    }
}

fn lerp(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
    Bounds::new(
        point(mix(a.origin.x, b.origin.x), mix(a.origin.y, b.origin.y)),
        size(mix(a.size.width, b.size.width), mix(a.size.height, b.size.height)),
    )
}

/// Где лежит картинка с пропорциями `ratio`, чтобы закрыть `frame` целиком: так она обрезана в ленте.
fn cover(frame: Bounds<Pixels>, ratio: f32) -> Bounds<Pixels> {
    let (w, h) = (frame.size.width, frame.size.height);
    let (w, h) = if w / h > ratio { (w, w / ratio) } else { (h * ratio, h) };
    Bounds::new(point((frame.size.width - w) / 2., (frame.size.height - h) / 2.), size(w, h))
}

/// Доля пути за время `time`, начиная с `from`.
fn passed(from: Instant, time: Duration) -> f32 {
    (from.elapsed().as_secs_f32() / time.as_secs_f32()).min(1.)
}

/// Отпускает крупные картинки: иначе каждая пролистанная так и осталась бы в памяти.
fn release(v: &mut Viewer, window: &mut Window, cx: &mut App) {
    for key in v.loaded.drain(..) {
        photo::release(&key, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_pan, fitted};

    #[test]
    fn photo_fits_the_area_and_is_not_upscaled() {
        assert_eq!(fitted((2000., 1000.), 1., (1000., 800.)), (1000., 500.));
        assert_eq!(fitted((300., 150.), 1.5, (1000., 800.)), (200., 100.));
        assert_eq!(clamp_pan(500., 1200., 1000.), 100.);
        assert_eq!(clamp_pan(-50., 800., 1000.), 0.);
    }
}
