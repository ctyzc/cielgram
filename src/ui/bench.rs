//! Замер кадров в демо: `CIEL_DEMO=1 CIEL_MOTION_BENCH=файл`.
//! Окно само открывает чаты, меню и окна и прокручивает списки (мышь не трогается),
//! пишет в файл время подготовки кадров и закрывается.

use std::{
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use gpui_kit::*;

use super::Cielgram;
use crate::model::{Event, MediaKind, Msg, Reaction};

static RENDERS: AtomicU32 = AtomicU32::new(0);
static STARTED: Mutex<Option<Instant>> = Mutex::new(None);
static FRAMES: Mutex<Option<Vec<f32>>> = Mutex::new(None);
static LAUNCHED: OnceLock<Instant> = OnceLock::new();
/// Когда нарисован последний кадр и когда — первый с полным списком чатов (мс от запуска).
static DRAWN: Mutex<Option<Instant>> = Mutex::new(None);
static FIRST_FULL: Mutex<Option<f32>> = Mutex::new(None);
static CHATS: AtomicUsize = AtomicUsize::new(0);

pub fn launched() {
    let _ = LAUNCHED.set(Instant::now());
}

pub(super) fn first_full() -> Option<f32> {
    FIRST_FULL.lock().ok().and_then(|f| *f)
}

pub(super) fn drawn_since(at: Instant) -> bool {
    DRAWN.lock().ok().and_then(|d| *d).is_some_and(|d| d > at)
}

/// Начинает копить времена кадров.
pub(super) fn record() {
    if let Ok(mut f) = FRAMES.lock() {
        *f = Some(Vec::new());
    }
}

pub(super) fn recorded(name: &str) -> String {
    let mut frames = FRAMES.lock().ok().and_then(|mut f| f.take()).unwrap_or_default();
    summary(&format!("{name}, frame work"), &mut frames)
}

fn target() -> Option<PathBuf> {
    std::env::var_os("CIEL_DEMO").and_then(|_| std::env::var_os("CIEL_MOTION_BENCH")).map(PathBuf::from)
}

/// Начало построения кадра.
pub(super) fn frame_start(chats: usize) {
    CHATS.store(chats, Ordering::Relaxed);
    RENDERS.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut s) = STARTED.lock() {
        *s = Some(Instant::now());
    }
}

/// Последний элемент окна: к его отрисовке кадр собран, размещён и нарисован.
pub(super) fn frame_end() -> Option<AnyElement> {
    if target().is_none() && std::env::var_os("CIEL_DEMO_PERF").is_none() {
        return None;
    }
    Some(
        deferred(canvas(
            |_, _, _| {},
            |_, _, _, _| {
                if let Ok(mut d) = DRAWN.lock() {
                    *d = Some(Instant::now());
                }
                if CHATS.load(Ordering::Relaxed) >= 1000
                    && let Ok(mut f) = FIRST_FULL.lock()
                    && f.is_none()
                {
                    *f = LAUNCHED.get().map(|at| at.elapsed().as_secs_f32() * 1000.);
                }
                let Some(at) = STARTED.lock().ok().and_then(|mut s| s.take()) else { return };
                if let Ok(mut f) = FRAMES.lock()
                    && let Some(f) = f.as_mut()
                {
                    f.push(at.elapsed().as_secs_f32() * 1000.0);
                }
            },
        ))
        .with_priority(1000)
        .into_any_element(),
    )
}

/// Пока идёт замер, окно перерисовывается каждый кадр: меряем полную перерисовку.
fn drive(view: WeakEntity<Cielgram>, gaps: std::rc::Rc<std::cell::RefCell<(Option<Instant>, Vec<f32>)>>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        if FRAMES.lock().map_or(true, |f| f.is_none()) {
            return;
        }
        let now = Instant::now();
        let mut g = gaps.borrow_mut();
        if let Some(last) = g.0.replace(now) {
            g.1.push(now.duration_since(last).as_secs_f32() * 1000.0);
        }
        drop(g);
        view.update(cx, |_, cx| cx.notify()).ok();
        drive(view, gaps, window);
    });
}

pub(super) fn summary(name: &str, v: &mut [f32]) -> String {
    v.sort_by(f32::total_cmp);
    let at = |p: f32| v.get(((v.len().saturating_sub(1)) as f32 * p) as usize).copied().unwrap_or(0.0);
    let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
    format!("{name}: n={} mean={mean:.2} median={:.2} p95={:.2} p99={:.2} max={:.2} ms\n", v.len(), at(0.5), at(0.95), at(0.99), at(1.0))
}

pub(super) fn wheel(window: &mut Window, cx: &mut App, x: f32, y: f32, lines: f32) {
    window.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position: point(px(x), px(y)),
            delta: ScrollDelta::Lines(point(0., lines)),
            ..Default::default()
        }),
        cx,
    );
}

fn step(this: &mut Cielgram, n: usize, window: &mut Window, cx: &mut Context<Cielgram>) {
    let chat = |this: &Cielgram, i: usize| this.chats.get(i).map(|c| c.id);
    let last_msg = this.shown.borrow().last().map(|m| m.id);
    let at = point(px(700.), px(300.));
    match n {
        0 | 2 => {
            if let Some(id) = chat(this, 0) {
                this.open_chat(id, window, cx);
            }
        }
        1 => {
            if let Some(id) = chat(this, 1) {
                this.open_chat(id, window, cx);
            }
        }
        3 => {
            if let Some(id) = last_msg {
                this.open_menu(id, at, cx);
            }
        }
        4 => this.close_menu(cx),
        5 => this.chat_menu = chat(this, 0).map(|id| (id, at)),
        6 => this.chat_menu = None,
        7 => this.open_filters(cx),
        8 => this.filters.open = false,
        9 => this.forwarding = chat(this, 0).zip(last_msg),
        10 => this.forwarding = None,
        11 => this.settings_open = true,
        12 => this.open_contacts(cx),
        13 => {
            this.contacts_open = false;
            this.settings_open = false;
        }
        14 => this.info_open = true,
        15 => this.info_open = false,
        // Последний чат переезжает наверх, как при новом сообщении.
        16 | 17 => this.chats.rotate_right(1),
        18 => (0..6).for_each(|_| wheel(window, cx, 700., 350., 1.)),
        19 => (0..6).for_each(|_| wheel(window, cx, 700., 350., -1.)),
        20 => wheel(window, cx, 150., 350., -3.),
        21 => wheel(window, cx, 150., 350., 3.),
        // Сообщения: пришло, отправили, изменили, поставили реакцию, удалили.
        22 => {
            if let Some(id) = chat(this, 0) {
                this.open_chat(id, window, cx);
            }
        }
        23 => this.on_event(Event::New(sample(this, 2000, false, "Пришло новое сообщение: оно выезжает снизу")), window, cx),
        24 => this.on_event(Event::New(sample(this, 2001, true, "А это ответ")), window, cx),
        25 => {
            let mut m = sample(this, 2000, false, "Пришло новое сообщение, а теперь его изменили: текст стал заметно длиннее, и строка растёт плавно, а не прыжком");
            m.edited = true;
            this.on_event(Event::Edited(m), window, cx);
        }
        26 => {
            let mut m = sample(this, 2000, false, "");
            m.reactions = vec![Reaction { emoji: "👍".into(), count: 1, mine: true }];
            this.on_event(Event::Reacted(m), window, cx);
        }
        27 => this.on_event(Event::Deleted { chat: this.selected, ids: vec![2001] }, window, cx),
        28 => {
            let photo = this.shown.borrow().iter().rposition(|m| m.media.as_ref().is_some_and(|i| i.kind == MediaKind::Photo));
            if let Some(ix) = photo {
                this.scroller.update(cx, |s, cx| {
                    s.scroll_to_item(ix, cx);
                });
            }
        }
        29 => {
            let photo = this.shown.borrow().iter().rev().find(|m| m.media.as_ref().is_some_and(|i| i.kind == MediaKind::Photo)).map(|m| (m.chat_id, m.id));
            if let Some((chat, id)) = photo {
                this.open_photo(chat, id, window, cx);
            }
        }
        30 => {}
        31 => this.close_photo(window, cx),
        32 => this.open_new_chat(window, cx),
        _ => this.groups.form = None,
    }
    cx.notify();
}

const STEPS: usize = 34;

fn sample(this: &Cielgram, id: i32, outgoing: bool, text: &str) -> Msg {
    let date = this.shown.borrow().last().map_or(0, |m| m.date);
    Msg { id, chat_id: this.selected.unwrap_or(1), outgoing, sender: String::new(), text: text.into(), date, reply_to: None, edited: false, spans: Vec::new(), reactions: Vec::new(), service: None, read: false, media: None, forwarded: None, deleted: false, history: Vec::new(), history_at: Vec::new(), link: None, group: None, topic: 0, sender_id: 0, views: 0, signature: String::new(), markup: None, thread: 0, replies: None, quote: None }
}

pub(super) fn start(window: &mut Window, cx: &mut Context<Cielgram>) {
    let Some(out) = target() else { return };
    cx.spawn_in(window, async move |this, cx| {
        let pause = |ms| cx.background_executor().timer(Duration::from_millis(ms));
        pause(2000).await;
        let gaps = std::rc::Rc::new(std::cell::RefCell::new((None, Vec::new())));
        if let Ok(mut f) = FRAMES.lock() {
            *f = Some(Vec::new());
        }
        let (view, g) = (this.clone(), gaps.clone());
        if this.update_in(cx, |_, window, _| drive(view, g, window)).is_err() {
            return;
        }
        // CIEL_MOTION_FROM=22: один проход с этого шага, для записи.
        let from = std::env::var("CIEL_MOTION_FROM").ok().and_then(|v| v.parse().ok());
        for _round in 0..if from.is_some() { 1 } else { 2 } {
            for n in from.unwrap_or(0)..STEPS {
                if this.update_in(cx, |this, window, cx| step(this, n, window, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(450)).await;
            }
        }
        let mut frames = FRAMES.lock().ok().and_then(|mut f| f.take()).unwrap_or_default();
        // Покой: ничего не происходит, перерисовок почти не должно быть.
        cx.background_executor().timer(Duration::from_millis(1500)).await;
        let before = RENDERS.load(Ordering::Relaxed);
        cx.background_executor().timer(Duration::from_millis(3000)).await;
        let idle = RENDERS.load(Ordering::Relaxed) - before;
        let mut gaps = std::mem::take(&mut gaps.borrow_mut().1);
        let report = summary("frame work", &mut frames) + &summary("frame interval", &mut gaps) + &format!("idle renders in 3 s: {idle}\n");
        let _ = std::fs::write(out, report);
        this.update(cx, |_, cx| cx.quit()).ok();
    })
    .detach();
}
