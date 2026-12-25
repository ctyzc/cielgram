//! Кружки в ленте: круглая миниатюра, по щелчку играет на месте со звуком и кольцом вокруг.
//! Разом играет только один; остальные — неподвижные картинки и процессор не занимают.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;

use super::{Cielgram, MediaState, audio, open_path};
use crate::lang::tr;
use crate::model::{MediaInfo, fmt_duration};
use crate::theme::c;
use crate::video;

/// Диаметр кружка в переписке.
const SIZE: f32 = 240.;
/// Толщина кольца проигрывания и его отступ от картинки.
const RING: f32 = 3.;

pub(super) struct Playing {
    pub key: audio::Key,
    path: PathBuf,
    player: video::Viewer,
    /// Растёт с каждым запуском: по нему умирают старые таймеры.
    run: u64,
}

/// Что сейчас рисовать в пузыре играющего кружка.
#[derive(Clone)]
pub(super) struct Shown {
    key: audio::Key,
    frame: Option<Arc<RenderImage>>,
    pos: Duration,
    total: Duration,
    paused: bool,
}

impl Playing {
    fn shown(&self) -> Shown {
        Shown { key: self.key, frame: self.player.frame(), pos: self.player.position(), total: self.player.total, paused: self.player.paused() }
    }
}

/// Доля пройденного, от 0 до 1.
fn part(pos: Duration, total: Duration) -> f32 {
    if total.is_zero() { 0.0 } else { (pos.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0) }
}

/// Точки дуги кольца от верха по часовой стрелке, относительно центра.
fn arc(part: f32, radius: f32) -> Vec<(f32, f32)> {
    const FULL: f32 = 96.;
    let steps = (FULL * part).ceil() as usize;
    (0..=steps)
        .map(|i| {
            let angle = (i as f32 / FULL).min(part) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            (radius * angle.cos(), radius * angle.sin())
        })
        .collect()
}

fn ring(part: f32, ink: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if part <= 0.0 {
                return;
            }
            let center = bounds.center();
            let points = arc(part, f32::from(bounds.size.width) / 2.0 - RING / 2.0);
            let at = |(x, y): (f32, f32)| center + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(RING));
            path.move_to(at(points[0]));
            for p in &points[1..] {
                path.line_to(at(*p));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, c(ink));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Кружок внутри пузыря.
pub(super) fn bubble(
    id: i32,
    key: audio::Key,
    mi: &MediaInfo,
    st: &MediaState,
    loading: Option<String>,
    colors: audio::Colors,
    click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let playing = st.circle.as_ref().filter(|s| s.key == key);
    let inner = SIZE - 2.0 * (RING + 2.0);
    let picture = match playing.and_then(|s| s.frame.clone()) {
        Some(frame) => Some(ImageSource::from(frame)),
        None => st.previews.get(&key).cloned().map(crate::photo::file),
    };
    let face = div().size(px(inner)).rounded_full().bg(hsla(0., 0., 0.5, 0.15));
    let face = match picture {
        Some(picture) => face.child(img(picture).size(px(inner)).rounded_full().object_fit(ObjectFit::Cover)),
        None => face,
    };
    let mut note = match playing {
        Some(s) => fmt_duration(s.total.saturating_sub(s.pos).as_secs_f32().ceil() as i32),
        None => fmt_duration(mi.duration),
    };
    if let Some(l) = &loading {
        note = l.clone();
    } else if st.busy.contains(&key) {
        note = tr("загрузка…", "loading…").to_string();
    }
    // «Играть» поверх стоящего и стоящего на паузе; у идущего ничего лишнего.
    let play = playing.is_none_or(|s| s.paused).then(|| {
        div().absolute().inset_0().flex().items_center().justify_center().child(
            div().size(px(48.)).flex().items_center().justify_center().rounded_full().bg(hsla(0., 0., 0.0, 0.55)).text_color(hsla(0., 0., 1.0, 0.95)).child("▶"),
        )
    });
    let badge = div()
        .absolute()
        .left(px(4.))
        .bottom(px(4.))
        .px_2()
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded_full()
        .bg(hsla(0., 0., 0.0, 0.55))
        .text_xs()
        .text_color(hsla(0., 0., 1.0, 0.95))
        .child(note)
        // Точка: получатель ещё не смотрел.
        .children(mi.unplayed.then(|| div().size(px(7.)).rounded_full().bg(hsla(0., 0., 1.0, 0.95))));
    div()
        .id(("media", id as usize))
        .relative()
        .size(px(SIZE))
        .flex_none()
        .mb_1()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, click)
        .child(face)
        // Кадр кружка — квадрат с белыми углами: по самому краю от них остаётся светлая нитка,
        // поэтому край закрыт тонким ободком цвета фона.
        .child(div().absolute().left(px(RING + 1.5)).top(px(RING + 1.5)).size(px(inner + 1.0)).rounded_full().border(px(1.5)).border_color(c(colors.paper)))
        .children(playing.map(|s| ring(part(s.pos, s.total), colors.ink)))
        .children(play)
        .child(badge)
        .into_any_element()
}

impl Cielgram {
    /// Это кружок из открытой переписки (а не из профиля).
    pub(super) fn plays_in_chat(&self, (chat, id): audio::Key) -> bool {
        self.selected == Some(chat)
            && !self.info_open
            && self.msgs.get(&chat).is_some_and(|l| l.iter().any(|m| m.id == id && m.media.as_ref().is_some_and(|i| i.round)))
    }

    /// Щелчок по уже играющему: пауза или дальше. `false` — этот не играет.
    pub(super) fn toggle_circle(&mut self, key: audio::Key, cx: &mut Context<Self>) -> bool {
        let Some(playing) = self.circle.as_mut().filter(|p| p.key == key) else { return false };
        playing.player.toggle();
        self.media.borrow_mut().circle = Some(playing.shown());
        // На паузе таймер живёт дальше, но кадры не меняются и окно не перерисовывается.
        cx.notify();
        true
    }

    pub(super) fn play_circle(&mut self, key: audio::Key, path: PathBuf, cx: &mut Context<Self>) {
        self.stop_circle(cx);
        self.close_video(cx);
        self.audio.stop();
        self.sync_audio(cx);
        self.voice = None;
        let total = self.media_info(key).map_or(0, |mi| mi.duration.max(0) as u64);
        let player = video::Viewer::new(path.clone(), Duration::from_secs(total));
        self.circle_run += 1;
        let run = self.circle_run;
        let playing = Playing { key, path: path.clone(), player, run };
        self.media.borrow_mut().circle = Some(playing.shown());
        self.circle = Some(playing);
        self.listened(key, cx);
        cx.spawn(async move |this, cx| {
            let session = cx.background_executor().spawn(async move { video::open(&path, Duration::ZERO) }).await;
            let started = this.update(cx, |this, cx| {
                let Some(p) = this.circle.as_mut().filter(|p| p.run == run) else { return false };
                match session {
                    Ok(s) => {
                        p.player.start(s);
                        true
                    }
                    // Свой декодер не справился: как обычное видео, отдаём системному плееру.
                    Err(_) => {
                        let path = p.path.clone();
                        this.stop_circle(cx);
                        open_path(&path);
                        false
                    }
                }
            });
            if !started.unwrap_or(false) {
                return;
            }
            loop {
                cx.background_executor().timer(Duration::from_millis(10)).await;
                let Ok(true) = this.update(cx, |this, cx| this.circle_tick(run, cx)) else { break };
            }
        })
        .detach();
        cx.notify();
    }

    fn circle_tick(&mut self, run: u64, cx: &mut Context<Self>) -> bool {
        let Some(playing) = self.circle.as_mut().filter(|p| p.run == run) else { return false };
        // Окно убрали с глаз: не играем в пустоту.
        if crate::tray::hidden() {
            self.stop_circle(cx);
            return false;
        }
        let old = playing.player.tick();
        let finished = playing.player.finished();
        if old.is_some() {
            self.media.borrow_mut().circle = Some(playing.shown());
        }
        if let Some(old) = old {
            cx.drop_image(old, None);
            cx.notify();
        }
        if finished {
            self.stop_circle(cx);
        }
        !finished
    }

    pub(super) fn stop_circle(&mut self, cx: &mut Context<Self>) {
        let Some(mut playing) = self.circle.take() else { return };
        self.media.borrow_mut().circle = None;
        if let Some(image) = playing.player.take_image() {
            cx.drop_image(image, None);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // Не `*`: вместе с ним пришёл бы макрос `test` из gpui.
    use super::{Duration, arc, part};

    #[test]
    fn the_ring_goes_clockwise_from_the_top() {
        let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        let quarter = arc(0.25, 10.);
        assert!(close(quarter[0], (0., -10.)), "{:?}", quarter[0]);
        assert!(close(*quarter.last().unwrap(), (10., 0.)), "{quarter:?}");
        let whole = arc(1.0, 10.);
        assert!(close(*whole.last().unwrap(), (0., -10.)));
    }

    #[test]
    fn a_part_is_never_outside_the_ring() {
        let s = Duration::from_secs;
        assert_eq!(part(s(1), s(4)), 0.25);
        assert_eq!(part(s(9), s(4)), 1.0);
        assert_eq!(part(s(9), s(0)), 0.0);
    }
}
