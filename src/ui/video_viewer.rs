//! Окно просмотра видео: кадр летит из пузыря, снизу плавающая панель управления.

use crate::lang::tr;
use gpui_kit::{assets::IconName, *};

use super::{Cielgram, motion, save_to_downloads, viewer::{self, BOTTOM, DIM, TOP, passed, white}};
use crate::{audio, theme::{self, c}};
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::atomic::Ordering, time::{Duration, Instant}};

/// Панель появляется не сразу: сначала кадр долетает до места.
const PANEL_AFTER: Duration = Duration::from_millis(300);
/// Сколько панель остаётся после последнего движения мыши, пока видео идёт.
const PANEL_IDLE: Duration = Duration::from_millis(2500);
const PANEL_W: f32 = 510.;
const PANEL_H: f32 = 93.;
const SEEK_STEP: Duration = Duration::from_secs(5);

/// За какой ползунок тянут.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// Доля от всей длины; перемотка происходит, когда отпустят.
    Seek(f32),
    Volume,
    Speed,
}

/// Где лежат ползунки: по ним положение мыши переводится в долю.
#[derive(Clone, Default)]
struct Tracks {
    seek: Rc<Cell<Bounds<Pixels>>>,
    volume: Rc<Cell<Bounds<Pixels>>>,
    speed: Rc<Cell<Bounds<Pixels>>>,
}

/// Всё, что касается только того, как видео показано; декодеры живут в `video::Viewer`.
pub(super) struct Screen {
    /// Пузырь, из которого открыли.
    origin: Option<Bounds<Pixels>>,
    /// Миниатюра: она летит, пока нет первого кадра.
    thumb: Option<PathBuf>,
    /// Размер из Telegram, пока нет первого кадра.
    natural: (f32, f32),
    appeared: Option<Instant>,
    closing: Option<Instant>,
    moved: Instant,
    pointer: Point<Pixels>,
    drag: Option<Drag>,
    /// Открыт выбор скорости.
    speeds: bool,
    /// Где кадр нарисован: щелчок мимо него закрывает просмотр.
    shown: Bounds<Pixels>,
    tracks: Tracks,
}

fn clock(d: Duration) -> String {
    let s = d.as_secs_f32().round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

fn part_of(track: &Rc<Cell<Bounds<Pixels>>>, at: Point<Pixels>) -> f32 {
    let b = track.get();
    if b.size.width <= px(0.) {
        return 0.;
    }
    ((at.x - b.origin.x) / b.size.width).clamp(0., 1.)
}

/// Скорость по месту ползунка: от 0,5 до 2,5.
fn speed_at(part: f32) -> u8 {
    5 + (part.clamp(0., 1.) * 20.).round() as u8
}

/// Размер кадра в свободном месте: целиком и во всю ширину или высоту.
fn filled((w, h): (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let (w, h) = (w.max(1.), h.max(1.));
    let k = (area.0 / w).min(area.1 / h);
    (w * k, h * k)
}

/// Полоса с ручкой; `loaded` — уже скачанные участки впереди.
fn track(value: f32, loaded: Vec<(f32, f32)>, knob: f32, place: Rc<Cell<Bounds<Pixels>>>) -> Div {
    let line = |from: f32, to: f32, color: Hsla| {
        div().absolute().top(px(8.)).left(relative(from)).w(relative((to - from).max(0.))).h(px(5.)).rounded_full().bg(color)
    };
    div()
        .relative()
        .h(px(20.))
        .cursor_pointer()
        .child(line(0., 1., white(0.2)))
        .children(loaded.into_iter().map(|(from, to)| line(from, to, white(0.2))))
        .child(line(0., value, white(0.95)))
        .child(div().absolute().top(px(10.5 - knob / 2.)).left(relative(value)).ml(px(-knob / 2.)).size(px(knob)).rounded_full().bg(white(1.)))
        .child(canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
}

/// Скачанные участки: сплошные куски из ста проб.
fn loaded(has: impl Fn(f32) -> bool) -> Vec<(f32, f32)> {
    const STEPS: usize = 100;
    let mut out: Vec<(f32, f32)> = Vec::new();
    for i in 0..STEPS {
        if !has((i as f32 + 0.5) / STEPS as f32) {
            continue;
        }
        let (from, to) = (i as f32 / STEPS as f32, (i + 1) as f32 / STEPS as f32);
        match out.last_mut() {
            Some(last) if last.1 >= from => last.1 = to,
            _ => out.push((from, to)),
        }
    }
    out
}

/// Значок «играть» или «пауза» крупнее, чем на миниатюре.
fn play_glyph(playing: bool) -> Div {
    if playing {
        let bar = || div().w(px(6.)).h(px(22.)).rounded(px(1.5)).bg(white(0.95));
        div().flex().gap(px(6.)).child(bar()).child(bar())
    } else {
        div().text_size(px(24.)).text_color(white(0.95)).child("▶")
    }
}

impl Cielgram {
    pub(super) fn video_screen_for(&self, key: audio::Key) -> Screen {
        let st = self.media.borrow();
        let origin = st.places.borrow().get(&key).copied();
        let thumb = st.previews.get(&key).filter(|p| p.exists()).cloned();
        drop(st);
        let natural = self.media_info(key).filter(|m| m.w > 0 && m.h > 0).map_or((16., 9.), |m| (m.w as f32, m.h as f32));
        Screen { origin, thumb, natural, appeared: None, closing: None, moved: Instant::now(), pointer: Point::default(), drag: None, speeds: false, shown: Bounds::default(), tracks: Tracks::default() }
    }

    /// Закрывает плавно: кадр уезжает обратно в пузырь.
    pub(super) fn leave_video(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return self.close_video(cx);
        }
        let origin = self.video_key.and_then(|key| self.media.borrow().places.borrow().get(&key).copied());
        if let (Some(v), Some(s)) = (&mut self.video, &mut self.video_screen) {
            if s.closing.is_none() {
                v.set_paused(true);
                s.closing = Some(Instant::now());
                // Лента могла подвинуться, пока смотрели.
                s.origin = origin;
                (s.drag, s.speeds) = (None, false);
            }
        }
        cx.notify();
    }

    fn toggle_video(&mut self, cx: &mut Context<Self>) {
        let Some(v) = &mut self.video else { return };
        if v.finished() {
            self.play_video(Duration::ZERO, cx);
        } else {
            v.toggle();
        }
        cx.notify();
    }

    fn set_video_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.video {
            self.video_volume = volume;
            v.set_volume(volume);
            cx.notify();
        }
    }

    fn set_video_speed(&mut self, tenths: u8, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.video {
            self.video_speed = tenths;
            v.set_speed(tenths);
            cx.notify();
        }
    }

    fn mute_video(&mut self, cx: &mut Context<Self>) {
        let now = if self.video_volume > 0. {
            self.video_unmuted = self.video_volume;
            0.
        } else {
            self.video_unmuted
        };
        self.set_video_volume(now, cx);
    }

    fn save_video(&mut self, cx: &mut Context<Self>) {
        let Some(v) = &mut self.video else { return };
        match &v.stream {
            // Ещё качается: сохранится, когда придёт весь, даже если окно закроют.
            Some(s) if !s.done() => s.save.store(true, Ordering::Relaxed),
            _ if !v.saved && !v.pending() => match save_to_downloads(&v.path, "video") {
                Ok(()) => v.saved = true,
                Err(e) => self.error = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}")),
            },
            _ => {}
        }
        cx.notify();
    }

    fn fullscreen_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        self.video_fullscreen = !self.video_fullscreen;
        cx.notify();
    }

    fn video_press(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_screen.as_ref().is_none_or(|s| s.closing.is_some()) {
            return;
        }
        if let Some(s) = &mut self.video_screen {
            s.moved = Instant::now();
        }
        match key.key.as_str() {
            "escape" => {
                if self.video_screen.as_mut().is_some_and(|s| std::mem::take(&mut s.speeds)) {
                    cx.notify();
                } else {
                    self.leave_video(cx);
                }
            }
            "space" => self.toggle_video(cx),
            "left" | "right" => {
                let Some(v) = &self.video else { return };
                let to = if key.key == "left" { v.position().saturating_sub(SEEK_STEP) } else { (v.position() + SEEK_STEP).min(v.total) };
                self.play_video(to, cx);
            }
            "f" | "а" => self.fullscreen_video(window, cx),
            "m" | "ь" => self.mute_video(cx),
            _ => {}
        }
    }

    fn video_point(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(s) = &mut self.video_screen else { return };
        let tracks = s.tracks.clone();
        match s.drag {
            Some(Drag::Seek(_)) => {
                s.drag = Some(Drag::Seek(part_of(&tracks.seek, at)));
                cx.notify();
            }
            Some(Drag::Volume) => self.set_video_volume(part_of(&tracks.volume, at), cx),
            Some(Drag::Speed) => self.set_video_speed(speed_at(part_of(&tracks.speed, at)), cx),
            None => {}
        }
    }

    fn video_release(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.video_screen.as_mut().and_then(|s| s.drag.take()) else { return };
        if let (Drag::Seek(part), Some(v)) = (drag, &self.video) {
            let to = v.total.mul_f32(part);
            self.play_video(to, cx);
        }
        cx.notify();
    }

    pub(super) fn video_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.video_screen.as_ref().and_then(|s| s.closing).is_some_and(|c| passed(c, theme::PHOTO_CLOSE) >= 1.) {
            self.close_video(cx);
        }
        if self.video.is_none() {
            self.video_screen = None;
            if std::mem::take(&mut self.video_fullscreen) && window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            return None;
        }
        let key = self.video_key?;
        let still = cx.reduce_motion();
        let full = self.video_fullscreen;
        let view = window.viewport_size();
        let (top, bottom) = if full { (0., 0.) } else { (TOP, BOTTOM) };
        let area = ((view.width / px(1.)).max(100.), (view.height / px(1.) - top - bottom).max(100.));

        let v = self.video.as_ref()?;
        let s = self.video_screen.as_mut()?;
        let stream = v.stream.as_ref().filter(|s| !s.done());
        let failed = v.stream.as_ref().and_then(|s| s.error());
        let percent = v.loading();
        let frame = v.frame();
        let natural = frame.as_ref().map_or(s.natural, |f| {
            let size = f.size(0);
            (i32::from(size.width) as f32, i32::from(size.height) as f32)
        });
        let (w, h) = filled(natural, area);
        let rest = Bounds::new(point(px((area.0 - w) / 2.), px(top + (area.1 - h) / 2.)), size(px(w), px(h)));
        s.shown = rest;

        // Открытие 0 → 1, закрытие 1 → 0.
        let opened = *s.appeared.get_or_insert_with(Instant::now);
        let grown = match s.closing {
            Some(c) => 1. - theme::ease_spring(passed(c, theme::PHOTO_CLOSE)),
            None if !still => theme::ease_spring(passed(opened, theme::PHOTO_OPEN)),
            None => 1.,
        };
        let dim = match s.closing {
            Some(_) => grown,
            None if !still => passed(opened, theme::PHOTO_OPEN),
            None => 1.,
        };
        let over_panel = {
            let low = view.height - px(bottom + if full { 24. } else { 12. });
            let half = view.width / 2.;
            s.pointer.y > low - px(PANEL_H) && s.pointer.y < low && (s.pointer.x - half).abs() < px(PANEL_W / 2.)
        };
        let wanted = s.closing.is_none()
            && (still || opened.elapsed() >= PANEL_AFTER)
            && (v.paused() || v.finished() || v.buffering() || s.drag.is_some() || s.speeds || over_panel || s.moved.elapsed() < PANEL_IDLE);
        let alpha = motion::value("video-panel", f32::from(u8::from(wanted)), theme::SHORT, window, cx);
        // Пока всё ещё движется, а кадров видео может и не быть (пауза, ожидание сети).
        if s.closing.is_some() || opened.elapsed() < PANEL_AFTER + theme::SHORT {
            window.request_animation_frame();
        }

        let picture = frame
            .map(|f| viewer::flying(img(ImageSource::from(f)), w / h, s.origin, rest, grown))
            .or_else(|| s.thumb.clone().map(|p| viewer::flying(img(crate::photo::file(p)), w / h, s.origin, rest, grown)));

        let note: Option<String> = if let Some(e) = &failed {
            Some(tf!("Не удалось загрузить видео: {e}", "Could not load the video: {e}"))
        } else if v.unsupported {
            let p = percent.unwrap_or(100);
            Some(tf!("Это видео откроется в другой программе после загрузки: {p}%", "This video will open in another program once loaded: {p}%"))
        } else if v.image_missing() || v.buffering() {
            Some(percent.map_or_else(|| tr("загрузка…", "loading…").to_string(), |p| tf!("загрузка… {p}%", "loading… {p}%")))
        } else {
            None
        };
        let note = note.filter(|_| s.closing.is_none()).map(|n| {
            div()
                .absolute()
                .left_0()
                .top(rest.origin.y)
                .w_full()
                .h(rest.size.height)
                .flex()
                .items_center()
                .justify_center()
                .child(div().px_3().py_1().rounded_full().bg(hsla(0., 0., 0.0, 0.6)).child(n))
        });

        let total = v.total;
        let at = match s.drag {
            Some(Drag::Seek(part)) => total.mul_f32(part),
            _ => v.position(),
        };
        let done = if total.is_zero() { 0. } else { (at.as_secs_f32() / total.as_secs_f32()).clamp(0., 1.) };
        let ahead = stream.map_or_else(Vec::new, |s| loaded(|at| s.has(at)));
        let playing = !v.paused() && !v.finished();
        let saved = v.saved;
        let waiting = stream.is_some_and(|s| s.save.load(Ordering::Relaxed));
        let can_save = failed.is_none() && !v.pending();
        let (volume, speed) = (self.video_volume, self.video_speed);
        let tracks = s.tracks.clone();
        let speeds = s.speeds && s.closing.is_none();
        let closing = s.closing.is_some();

        macro_rules! press {
            ($element:expr, $run:expr) => {
                $element.on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let run: fn(&mut Self, Point<Pixels>, &mut Window, &mut Context<Self>) = $run;
                    run(this, ev.position, window, cx);
                }))
            };
        }
        let grab = |this: &mut Self, drag: Drag, at: Point<Pixels>, cx: &mut Context<Self>| {
            if let Some(s) = &mut this.video_screen {
                s.drag = Some(drag);
            }
            this.video_point(at, cx);
        };

        let volume_icon = if volume == 0. { IconName::VolumeX } else { IconName::Volume2 };
        let row = div()
            .relative()
            .h(px(44.))
            .flex()
            .items_center()
            .child(press!(viewer::action("video-mute", volume_icon), |this, _, _, cx| this.mute_video(cx)))
            .child(press!(div().id("video-volume").w(px(56.)).child(track(volume, Vec::new(), 8., tracks.volume.clone())), |this, at, _, cx| {
                if let Some(s) = &mut this.video_screen {
                    s.drag = Some(Drag::Volume);
                }
                this.video_point(at, cx);
            }))
            .child(div().flex_1())
            .child(press!(
                viewer::action("video-full", if full { IconName::Minimize2 } else { IconName::Maximize2 }),
                |this, _, window, cx| this.fullscreen_video(window, cx)
            ))
            .child(press!(
                div()
                    .id("video-speed")
                    .w(px(48.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(theme::text(theme::T_MENU))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|s| s.bg(white(0.12)))
                    .child(format!("{:.1}x", f32::from(speed) / 10.)),
                |this, _, _, cx| {
                    if let Some(s) = &mut this.video_screen {
                        s.speeds = !s.speeds;
                        cx.notify();
                    }
                }
            ))
            .child(
                div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(press!(
                    div().id("video-play").size(px(44.)).flex().items_center().justify_center().rounded_full().cursor_pointer().child(play_glyph(playing)),
                    |this, _, _, cx| this.toggle_video(cx)
                )),
            );
        let seek = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .text_size(theme::text(theme::T_TIME))
            .child(div().w(px(44.)).child(clock(at)))
            .child(div().id("video-seek").flex_1().child(track(done, ahead, if total.is_zero() { 0. } else { 8. }, tracks.seek.clone())).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    grab(this, Drag::Seek(0.), ev.position, cx);
                }),
            ))
            .child(div().w(px(44.)).flex().justify_end().child(clock(total)));
        let width = PANEL_W.min(area.0 - 24.);
        let low = bottom + if full { 24. } else { 12. };
        let panel = (alpha > 0.).then(|| {
            div()
                .id("video-panel")
                .absolute()
                .left(px((area.0 - width) / 2.))
                .bottom(px(low))
                .w(px(width))
                .h(px(PANEL_H))
                .px(px(12.))
                .py(px(4.))
                .rounded(px(theme::R_BOX))
                .bg(c(theme::PANEL).opacity(0.86))
                .border_1()
                .border_color(c(theme::BORDER))
                .opacity(alpha)
                .occlude()
                .child(row)
                .child(seek)
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
        });

        let speed_menu = (speeds && alpha > 0.).then(|| {
            let part = f32::from(speed.saturating_sub(5)) / 20.;
            div()
                .absolute()
                .left(px((area.0 + width) / 2. - 200.))
                .bottom(px(low + PANEL_H + 8.))
                .w(px(200.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .rounded(px(theme::R_MENU))
                .bg(c(theme::MENU_BG))
                .border_1()
                .border_color(c(theme::BORDER))
                .text_size(theme::text(theme::T_MENU))
                .occlude()
                .child(div().flex().items_center().gap(px(10.)).child(viewer::icon(IconName::Gauge, 16., white(0.8))).child(
                    press!(div().id("video-speed-track").flex_1().child(track(part, Vec::new(), 12., tracks.speed.clone())), |this, at, _, cx| {
                        if let Some(s) = &mut this.video_screen {
                            s.drag = Some(Drag::Speed);
                        }
                        this.video_point(at, cx);
                    }),
                ))
                .child(div().pl(px(26.)).child(format!("{:.1}x", f32::from(speed) / 10.)))
                .child(div().h(px(1.)).bg(c(theme::SEPARATOR)))
                .child(press!(
                    div()
                        .id("video-speed-reset")
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .py_1()
                        .rounded(px(theme::R_MENU / 2.))
                        .cursor_pointer()
                        .hover(|s| s.bg(c(theme::MENU_OVER)))
                        .child(viewer::icon(IconName::RotateCcw, 16., white(0.8)))
                        .child(tr("Обычная скорость", "Set to Default")),
                    |this, _, _, cx| this.set_video_speed(10, cx)
                ))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
        });

        let bar = (!full).then(|| {
            let mut actions = Vec::new();
            if can_save {
                let name = if saved { IconName::Check } else if waiting { IconName::Clock } else { IconName::ArrowDownToLine };
                actions.push(press!(viewer::action("video-save", name), |this, _, _, cx| this.save_video(cx)).into_any_element());
            }
            actions.push(
                press!(viewer::action("video-forward", IconName::Forward), |this, _, _, cx| {
                    let key = this.video_key;
                    this.close_video(cx);
                    this.forwarding = key;
                })
                .into_any_element(),
            );
            let note = if waiting { Some(tr("сохранится после загрузки", "will be saved once loaded").to_string()) } else { saved.then(|| tr("сохранено в «Загрузки»", "saved to Downloads").to_string()) };
            viewer::bottom_bar(self.viewed_author(key.0, key.1), note, actions).opacity(dim)
        });

        Some(
            div()
                .id("video-viewer")
                .track_focus(&self.video_focus)
                .absolute()
                .inset_0()
                .occlude()
                .overflow_hidden()
                .bg(hsla(0., 0., 0.0, if full { dim } else { DIM * dim }))
                .text_color(white(0.95))
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.video_press(&ev.keystroke, window, cx);
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    // Иначе щелчок заберёт фокус и клавиши уйдут мимо.
                    window.prevent_default();
                    let Some(s) = &mut this.video_screen else { return };
                    s.moved = Instant::now();
                    if std::mem::take(&mut s.speeds) {
                        cx.notify();
                    } else if !s.shown.contains(&ev.position) {
                        this.leave_video(cx);
                    } else if ev.click_count == 2 {
                        // Первый щелчок пары уже остановил или пустил видео: возвращаем.
                        this.toggle_video(cx);
                        this.fullscreen_video(window, cx);
                    } else {
                        this.toggle_video(cx);
                    }
                }))
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    let Some(s) = &mut this.video_screen else { return };
                    if s.pointer == ev.position {
                        return;
                    }
                    (s.pointer, s.moved) = (ev.position, Instant::now());
                    if s.drag.is_some() && ev.pressed_button != Some(MouseButton::Left) {
                        this.video_release(cx);
                    } else {
                        this.video_point(ev.position, cx);
                        cx.notify();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.video_release(cx)))
                .children(picture)
                .children(note)
                .children(bar)
                .children((!full && !closing).then(|| {
                    press!(viewer::close_cross("video-close").opacity(dim), |this, _, _, cx| this.leave_video(cx))
                }))
                .children(panel)
                .children(speed_menu)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, clock, filled, loaded, speed_at};

    #[test]
    fn panel_values() {
        assert_eq!(clock(Duration::from_secs(42)), "00:42");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
        assert_eq!([0., 0.25, 0.75, 1., 2.].map(speed_at), [5, 10, 20, 25, 25]);
        assert_eq!(filled((320., 240.), (1000., 600.)), (800., 600.));
        assert_eq!(loaded(|at| at < 0.2 || at > 0.9), [(0., 0.2), (0.9, 1.)]);
        assert!(loaded(|_| false).is_empty());
    }
}
