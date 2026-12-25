//! Просмотр фото внутри окна: фото летит из пузыря, масштаб колесом, перетаскивание, листание по фото чата.

use crate::lang::tr;
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, viewer::{self, BOTTOM, DIM, SIDE, TOP, passed}};
use crate::{model::{Cmd, MediaKind}, photo, theme::{self, c}};
use std::time::{Duration, Instant};

const MAX_ZOOM: f32 = 8.;
/// Сколько ждать снимок, прежде чем показать, что он ещё грузится.
const LOADING_AFTER: Duration = Duration::from_millis(300);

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
    /// Повороты по четверти против часовой стрелки: только на экране, файл не меняется.
    turn: u8,
    /// Открыто меню «…».
    more: bool,
    /// Когда открыли: отсюда проявляется фон. `None` — листание, всё уже на месте.
    opened: Option<Instant>,
    /// Когда снимок нарисовался впервые: отсюда он разворачивается.
    appeared: Option<Instant>,
    closing: Option<Instant>,
}

impl Viewer {
    pub fn new(chat: i64, id: i32, origin: Option<Bounds<Pixels>>) -> Self {
        Self { chat, id, origin, zoom: 1., pan: Point::default(), drag: None, shown: Bounds::default(), loaded: Vec::new(), copied: false, saved: false, turn: 0, more: false, opened: Some(Instant::now()), appeared: None, closing: None }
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
                // В пузырь фото возвращается таким, каким там лежит.
                (v.turn, v.zoom, v.more) = (0, 1., false);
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

    fn zoom_photo(&mut self, by: f32, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.photo_viewer {
            let center = v.shown.center();
            v.set_zoom(v.zoom * by, center);
            cx.notify();
        }
    }

    fn turn_photo(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.photo_viewer {
            (v.turn, v.zoom, v.pan) = ((v.turn + 1) % 4, 1., Point::default());
            cx.notify();
        }
    }

    /// Закрывает просмотр и открывает выбор, кому переслать то, что смотрели.
    fn forward_viewed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.photo_viewer.as_ref().map(|v| (v.chat, v.id)) else { return };
        self.drop_photo(window, cx);
        self.forwarding = Some(key);
        cx.notify();
    }

    /// Клавиши, пока открыт просмотр.
    pub(super) fn photo_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let command = key.modifiers.control;
        match key.key.as_str() {
            "escape" => self.close_photo(window, cx),
            "left" => self.step_photo(-1, window, cx),
            "right" => self.step_photo(1, window, cx),
            "c" | "с" if command => self.copy_photo(cx),
            "s" | "ы" if command => self.save_photo(cx),
            "=" | "+" => self.zoom_photo(1.25, cx),
            "-" => self.zoom_photo(1. / 1.25, cx),
            "r" | "к" => self.turn_photo(cx),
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
        if self.photo_viewer.as_ref().and_then(|v| v.closing).is_some_and(|c| passed(c, theme::PHOTO_CLOSE) >= 1.) {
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
        // Открытие 0 → 1, закрытие 1 → 0. Фон темнеет вместе с полётом снимка.
        let shut = v.closing.map(|c| theme::ease_spring(passed(c, theme::PHOTO_CLOSE)));
        // Пока снимок разбирается, не темним: иначе фон уедет вперёд. Долгую загрузку не прячем.
        if v.appeared.is_none() && (full.is_some() || v.opened.is_some_and(|at| at.elapsed() >= LOADING_AFTER)) {
            v.appeared = Some(Instant::now());
        }
        let progress = match v.opened {
            Some(_) if !still => v.appeared.map_or(0., |at| passed(at, theme::PHOTO_OPEN)),
            _ => 1.,
        };
        let dim = shut.map_or(progress, |s| 1. - s);
        let moving = progress < 1. || v.closing.is_some();
        let waiting = progress == 0.;

        let mut picture = None;
        v.shown = Bounds::default();
        if let (Some(path), Some(full)) = (&path, &full) {
            let pixels = full.size(0);
            let pixels = (i32::from(pixels.width) as f32, i32::from(pixels.height) as f32);
            let odd = v.turn % 2 == 1;
            let (w, h) = fitted(if odd { (pixels.1, pixels.0) } else { pixels }, scale, area);
            let (zw, zh) = (w * v.zoom, h * v.zoom);
            v.pan = point(px(clamp_pan(v.pan.x / px(1.), zw, area.0)), px(clamp_pan(v.pan.y / px(1.), zh, area.1)));
            let origin = point(middle.x + v.pan.x - px(zw / 2.), middle.y + v.pan.y - px(zh / 2.));
            v.shown = Bounds::new(origin, size(px(zw), px(zh)));
            let big = photo::Key::full(path.clone()).turned(v.turn);
            if !v.loaded.contains(&big) {
                v.loaded.push(big.clone());
            }
            // Целиком показываем заранее уменьшенную копию: она чётче. При увеличении нужен оригинал.
            let small = (v.zoom <= 1. && v.turn == 0).then(|| {
                let key = photo::Key::fitted(path.clone(), w * scale, h * scale);
                if !v.loaded.contains(&key) {
                    v.loaded.push(key.clone());
                }
                photo::load_fitted(&key, window, cx)
            });
            // Повёрнутое готовится из оригинала отдельно; пока его нет, виден прежний кадр.
            let turned = (v.turn != 0).then(|| {
                if !v.loaded.contains(&big) {
                    v.loaded.push(big.clone());
                }
                photo::load_fitted(&big, window, cx)
            });
            let image = turned.flatten().or_else(|| small.flatten()).unwrap_or_else(|| full.clone());
            let grown = shut.map_or_else(|| theme::ease_spring(progress), |s| 1. - s);
            picture = Some(viewer::flying(img(ImageSource::from(image)), zw / zh, v.origin, v.shown, grown));
        }

        let (copied, saved, zoomed, more, zoom) = (v.copied, v.saved, v.zoom > 1., v.more, v.zoom);
        if moving {
            window.request_animation_frame();
        }
        let arrow = |name: &'static str, glyph: IconName, by: isize, cx: &mut Context<Self>| {
            viewer::action(name, glyph)
                .absolute()
                .top(middle.y - px(20.))
                .opacity(dim)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.step_photo(by, window, cx);
                }))
        };
        macro_rules! press {
            ($id:literal, $icon:expr, $run:expr) => {
                viewer::action($id, $icon)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        let run: fn(&mut Self, &mut Window, &mut Context<Self>) = $run;
                        run(this, window, cx);
                    }))
                    .into_any_element()
            };
        }
        let actions = vec![
            press!("photo-zoom-out", IconName::ZoomOut, |this, _, cx| this.zoom_photo(1. / 1.25, cx)),
            press!("photo-zoom-in", IconName::ZoomIn, |this, _, cx| this.zoom_photo(1.25, cx)),
            press!("photo-turn", IconName::RotateCcwSquare, |this, _, cx| this.turn_photo(cx)),
            div().w(px(28.)).flex_none().into_any_element(),
            press!("photo-save", if saved { IconName::Check } else { IconName::ArrowDownToLine }, |this, _, cx| this.save_photo(cx)),
            press!("photo-forward", IconName::Forward, |this, window, cx| this.forward_viewed(window, cx)),
            press!("photo-more", IconName::Ellipsis, |this, _, cx| {
                if let Some(v) = &mut this.photo_viewer {
                    v.more = !v.more;
                    cx.notify();
                }
            }),
        ];
        let count = (list.len() > 1).then(|| tf!("{} из {}", "{} of {}", at + 1, list.len()));
        let bar = viewer::bottom_bar(self.viewed_author(chat, id), count, actions).opacity(dim);
        let menu = more.then(|| {
            let item = div()
                .id("photo-copy")
                .px_3()
                .py_1()
                .rounded(px(theme::R_MENU / 2.))
                .cursor_pointer()
                .hover(|s| s.bg(c(theme::MENU_OVER)))
                .child(if copied { tr("Скопировано", "Copied") } else { tr("Копировать фото", "Copy photo") })
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.copy_photo(cx);
                }));
            div()
                .absolute()
                .right(px(24.))
                .bottom(px(BOTTOM - 8.))
                .p_1()
                .rounded(px(theme::R_MENU))
                .bg(c(theme::MENU_BG))
                .border_1()
                .border_color(c(theme::BORDER))
                .text_size(theme::text(theme::T_MENU))
                .occlude()
                .child(item)
        });
        let percent = (zoom > 1.).then(|| {
            div().absolute().top(px(6.)).left(px(12.)).text_size(theme::text(theme::T_TIME)).text_color(viewer::white(0.7)).child(format!("{:.0}%", zoom * 100.))
        });

        Some(
            div()
                .id("photo-viewer")
                .track_focus(&self.photo_focus)
                .absolute()
                .inset_0()
                .occlude()
                .overflow_hidden()
                .bg(hsla(0., 0., 0.0, DIM * dim))
                .text_color(viewer::white(0.95))
                .when(zoomed, |d| d.cursor_pointer())
                .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    // Иначе щелчок заберёт фокус и клавиши уйдут мимо.
                    window.prevent_default();
                    let Some(v) = &mut this.photo_viewer else { return };
                    if std::mem::take(&mut v.more) {
                        cx.notify();
                        return;
                    }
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
                    None if waiting => d,
                    None => d.child(div().size_full().flex().items_center().justify_center().child(tr("загрузка…", "loading…"))),
                })
                .child(bar)
                .child(viewer::close_cross("photo-close").opacity(dim).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.close_photo(window, cx);
                })))
                .children(percent)
                .children(menu)
                .children((at > 0).then(|| arrow("photo-prev", IconName::ChevronLeft, -1, cx).left(px(12.))))
                .children((at + 1 < list.len()).then(|| arrow("photo-next", IconName::ChevronRight, 1, cx).right(px(12.))))
                .into_any_element(),
        )
    }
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
