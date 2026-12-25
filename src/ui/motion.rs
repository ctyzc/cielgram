//! Движение интерфейса: длительности, смягчение и прерываемые переходы.
//!
//! Всё идёт от текущего значения к новой цели (можно перебить на полпути), кадры просит только
//! пока что-то движется, а при выключенных в Windows «эффектах анимации» встаёт сразу на место.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    base::ElementExt as _,
    base::motion::{Presence, Transition, transition},
    prelude::FluentBuilder as _,
    *,
};

use crate::theme::{self, c};

/// Кривая движения: мягкое торможение или, если включены пружинные анимации, лёгкий перелёт.
pub(super) fn ease(t: f32) -> f32 {
    if crate::extras::springs() { spring(t) } else { theme::ease_out_cubic(t) }
}

/// Пружина во времени: перелетает цель примерно на 6% и возвращается.
fn spring(t: f32) -> f32 {
    if t >= 1. {
        return 1.;
    }
    let t = t.max(0.);
    1. - (-7. * t).exp() * ((7.8 * t).cos() + 0.55 * (7.8 * t).sin()) * (1. - t * t * t)
}

/// Переход с той же кривой. Закрытие идёт без пружины: `open == false`.
pub(super) fn policy(time: Duration, open: bool) -> Transition {
    let t = Transition::new(time);
    if open && crate::extras::springs() { t.ease(spring) } else { t }
}

/// Значение, плавно идущее к `target`. Первый показ сразу на месте.
pub(super) fn value(id: impl Into<ElementId>, target: f32, time: Duration, window: &mut Window, cx: &mut App) -> f32 {
    transition(id.into(), target, policy(time, true), window, cx)
}

/// Появление при первом показе: `t` от 0 к 1. Новый `id` — новое появление.
pub(super) fn enter<E: IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    time: Duration,
    apply: impl Fn(E, f32) -> E + 'static,
) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(time), move |el, t| apply(el, ease(t)))
}

/// Подстраница въезжает справа на всю ширину панели, быстро и с мягким торможением.
pub(super) fn slide_in<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(theme::PAGE_IN), |el, t| {
        // Экспонента с постоянной 80 мс из 320.
        let v = (1. - (-4. * t).exp()) / (1. - (-4f32).exp());
        el.relative().left(relative(1. - v))
    })
}

/// То, что закрывают, ещё дорисовывается, пока гаснет.
pub(super) struct Leaving<T> {
    shown: Option<T>,
    focus: FocusTrail<FocusHandle>,
    /// Ровный ход времени со своим временем закрытия: кривую рисующий накладывает сам.
    close: Option<Duration>,
}

impl<T> Default for Leaving<T> {
    fn default() -> Self {
        Self { shown: None, focus: FocusTrail::default(), close: None }
    }
}

/// Где был фокус, пока окно было закрыто и открыто: закрывающееся не должно принимать клавиши.
struct FocusTrail<F> {
    open: bool,
    before: Option<F>,
    inside: Option<F>,
    /// Фокус сняли сами, когда окно открылось.
    took: bool,
}

impl<F> Default for FocusTrail<F> {
    fn default() -> Self {
        Self { open: false, before: None, inside: None, took: false }
    }
}

impl<F: Clone + PartialEq> FocusTrail<F> {
    /// Окно только что открылось, а фокус остался там, где был, под ним: его пора снять,
    /// иначе набранное уходит в поле за окном.
    fn take(&mut self, open: bool, now: &Option<F>) -> bool {
        let take = open && !self.open && now.is_some() && *now == self.before;
        self.took |= take;
        take
    }

    /// `Some(куда)` — окно только что закрыли, а фокус остался в нём: вернуть его туда (`None` — снять).
    fn step(&mut self, open: bool, now: Option<F>) -> Option<Option<F>> {
        if open {
            self.open = true;
            self.inside = now;
        } else if std::mem::take(&mut self.open) {
            let took = std::mem::take(&mut self.took);
            let stuck = if now.is_none() { took } else { now == self.inside && now != self.before };
            return stuck.then(|| self.before.clone());
        } else {
            self.before = now;
        }
        None
    }
}

/// Окна и просмотр фото, видео и историй берут клавиши себе; закрывшись, возвращают их туда, где они были.
#[derive(Default)]
pub(super) struct Borrowed(FocusTrail<FocusHandle>);

impl Borrowed {
    pub(super) fn step(&mut self, open: bool, window: &mut Window, cx: &mut App) {
        if self.0.take(open, &window.focused(cx)) {
            window.blur(cx);
        }
        give_back(&mut self.0, open, window, cx);
    }
}

fn give_back(trail: &mut FocusTrail<FocusHandle>, open: bool, window: &mut Window, cx: &mut App) {
    match trail.step(open, window.focused(cx)) {
        Some(Some(back)) => back.focus(window, cx),
        Some(None) => window.blur(cx),
        None => {}
    }
}

impl<T: Clone> Leaving<T> {
    /// Открывать за `time` из `sample`, закрывать за `close`, без смягчения: `t` идёт по часам.
    pub(super) fn timed(&mut self, close: Duration) -> &mut Self {
        self.close = Some(close);
        self
    }

    /// `now` — что открыто сейчас. Отдаёт: что рисовать, насколько оно проявлено и открыто ли ещё.
    /// Вызывать в каждом кадре, в том числе когда закрыто.
    pub(super) fn sample(
        &mut self,
        id: &'static str,
        now: Option<T>,
        time: Duration,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(T, f32, bool)> {
        let open = now.is_some();
        give_back(&mut self.focus, open, window, cx);
        if let Some(v) = now {
            self.shown = Some(v);
        }
        let how = match self.close {
            Some(close) => Transition::new(if open { time } else { close }).ease(|t| t),
            None => policy(time, open),
        };
        let p = Presence::new(id, open).transition(how).sample(window, cx);
        if !p.should_render() {
            self.shown = None;
            return None;
        }
        self.shown.clone().map(|v| (v, p.progress, open))
    }
}

/// Щит должен лежать выше любого окна, которое он накрывает: иначе щелчки достаются окну.
const SHIELD_PRIORITY: usize = 900;

/// Щит поверх закрывающегося меню: пока оно гаснет, второй щелчок по пункту не проходит.
pub(super) fn shield(closing: AnyElement) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(closing)
        .child(deferred(div().absolute().top_0().left_0().size_full().occlude()).with_priority(SHIELD_PRIORITY))
        .into_any_element()
}

/// Второй щелчок двойного. Строка после первого уходит из списка, и под курсором уже другая:
/// действия, которые нельзя отменить, на такой щелчок не отвечают.
pub(super) fn repeated(click: &ClickEvent) -> bool {
    click.click_count() > 1
}

/// Слой окна или меню: закрывающийся уже не принимает щелчки.
pub(super) fn layer(view: AnyElement, open: bool) -> AnyElement {
    if open { view } else { shield(view) }
}

/// Полоса, меняющая высоту плавно: появляется, растёт и убирается, не дёргая соседей.
///
/// Первый показ сразу на месте (смена чата не должна ничего разворачивать). Ушедшее
/// содержимое уже не рисуется: на его месте плавно закрывается пустое.
#[derive(IntoElement)]
pub(super) struct Glide {
    id: &'static str,
    child: Option<AnyElement>,
}

impl Glide {
    pub(super) fn new(id: &'static str, child: Option<impl IntoElement>) -> Self {
        Self { id, child: child.map(IntoElement::into_any_element) }
    }
}

impl RenderOnce for Glide {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Высота содержимого по прошлому кадру; `None` — полосу ещё не показывали.
        let seen = window.use_keyed_state(self.id, cx, |_, _| None::<f32>);
        let full = *seen.read(cx);
        let present = self.child.is_some();
        let target = if present { full } else { Some(0.) };
        let height = target.map(|to| value(SharedString::from(format!("{}-height", self.id)), to, theme::SHORT, window, cx));
        let moving = height.zip(target).is_some_and(|(at, to)| (at - to).abs() > 0.5);
        // Пустое место тоже нужно запомнить: иначе первое появление встанет рывком.
        if !present && full != Some(0.) {
            seen.update(cx, |seen, _| *seen = Some(0.));
        }
        let inner = self.child.map(|child| {
            let seen = seen.clone();
            div()
                .w_full()
                .flex_none()
                .flex()
                .flex_col()
                .on_prepaint(move |bounds, window, cx| {
                    let now = f32::from(bounds.size.height);
                    if *seen.read(cx) != Some(now) {
                        seen.update(cx, |seen, _| *seen = Some(now));
                        window.request_animation_frame();
                    }
                })
                .child(child)
        });
        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .when_some(height.filter(|_| moving || !present), |d, at| {
                let shown = full.filter(|h| *h > 0.).map_or(1., |h| (at / h).clamp(0., 1.));
                d.h(px(at.max(0.))).overflow_hidden().opacity(shown)
            })
            .children(inner)
    }
}

/// То, что проявляется и гаснет по признаку; `build` получает долю проявления.
#[derive(IntoElement)]
pub(super) struct Fade {
    id: &'static str,
    on: bool,
    build: Box<dyn FnOnce(f32) -> AnyElement>,
}

impl Fade {
    pub(super) fn new(id: &'static str, on: bool, build: impl FnOnce(f32) -> AnyElement + 'static) -> Self {
        Self { id, on, build: Box::new(build) }
    }
}

impl RenderOnce for Fade {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = value(self.id, f32::from(u8::from(self.on)), theme::MENU, window, cx);
        // `display: contents` здесь не нужен: скрытое не занимает места и не ловит щелчки.
        if shown <= 0. { Empty.into_any_element() } else { (self.build)(shown) }
    }
}

/// Подсветка выбранного варианта, проявляется и гаснет. Кладётся первым ребёнком.
#[derive(IntoElement)]
pub(super) struct Highlight {
    pub on: bool,
    pub color: u32,
}

impl RenderOnce for Highlight {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let v = value("highlight", f32::from(u8::from(self.on)), theme::SHORT, window, cx);
        div().absolute().top_0().left_0().size_full().rounded_full().opacity(v).bg(c(self.color))
    }
}

/// Пилюля, переезжающая между равными долями ширины (нижняя панель).
#[derive(IntoElement)]
pub(super) struct SlidingPill {
    pub index: usize,
    pub count: usize,
}

impl RenderOnce for SlidingPill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let at = value("pill", self.index as f32, theme::WRAP, window, cx);
        let share = 1.0 / self.count.max(1) as f32;
        div()
            .absolute()
            .top_0()
            .h_full()
            .left(relative(at * share))
            .w(relative(share))
            .rounded_full()
            .bg(hsla(0., 0., 1., 0.10))
    }
}

/// Дальше стольких строк переезд не начинаем: чат из конца списка не летит через весь экран.
const MAX_TRAVEL: f32 = 8.0;

/// Переезд строк списка на новые места.
#[derive(Default)]
pub(super) struct Reorder {
    /// Что это за список: сменились папка или поиск — переезжать нечему.
    list: u64,
    rows: HashMap<i64, Row>,
}

#[derive(Clone, Copy)]
struct Row {
    index: usize,
    /// С какого смещения (в строках) и когда начали ехать.
    moving: Option<(f32, Instant)>,
}

impl Row {
    fn offset(&self, now: Instant, time: Duration) -> f32 {
        let Some((from, at)) = self.moving else { return 0.0 };
        let t = (now.saturating_duration_since(at).as_secs_f32() / time.as_secs_f32()).min(1.0);
        from * (1.0 - theme::ease_out_cubic(t))
    }
}

impl Reorder {
    /// Смещения строк `ids` от их мест, в высотах строки.
    pub(super) fn offsets(&mut self, list: u64, ids: &[i64], now: Instant, time: Duration) -> Vec<f32> {
        if self.list != list {
            self.list = list;
            self.rows.clear();
        }
        let mut next = HashMap::with_capacity(ids.len());
        let offsets = ids
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let mut row = self.rows.get(id).copied().unwrap_or(Row { index, moving: None });
                if row.index != index {
                    let from = row.offset(now, time) + row.index as f32 - index as f32;
                    row = Row { index, moving: Some((from.clamp(-MAX_TRAVEL, MAX_TRAVEL), now)) };
                }
                let offset = row.offset(now, time);
                if offset == 0.0 {
                    row.moving = None;
                }
                next.insert(*id, row);
                offset
            })
            .collect();
        self.rows = next;
        offsets
    }
}

/// Сколько строк за краями окна рисовать про запас.
const SPARE: usize = 4;

/// Какие из `len` строк высотой `row` видно, если прокручено на `scrolled` при окне высотой `view`.
pub(super) fn visible(scrolled: f32, view: f32, row: f32, len: usize) -> std::ops::Range<usize> {
    let row = row.max(1.0);
    let page = (view / row).ceil() as usize + 1;
    // Список мог укоротиться, а прокрутка ещё старая: показываем конец.
    let first = ((scrolled.max(0.0) / row) as usize).min(len.saturating_sub(page));
    first.saturating_sub(SPARE)..(first + page + SPARE).min(len)
}

/// Строки списка одной высоты на своих местах, с переездом. Поднимающиеся рисуются поверх.
/// Даются только видимые из `count` строк: (место, смещение, строка).
pub(super) fn moving_list(rows: Vec<(usize, f32, AnyElement)>, count: usize, height_rems: f32, backdrop: u32) -> Div {
    let mut placed: Vec<(f32, Div)> = rows
        .into_iter()
        .map(|(i, offset, row)| {
            let at = div()
                .absolute()
                .left_0()
                .w_full()
                .top(rems((i as f32 + offset) * height_rems))
                .h(rems(height_rems))
                .when(offset > 0.0, |d| d.bg(c(backdrop)))
                .child(row);
            (offset, at)
        })
        .collect();
    placed.sort_by_key(|(offset, _)| *offset > 0.0);
    div().relative().w_full().flex_none().h(rems(count as f32 * height_rems)).children(placed.into_iter().map(|(_, d)| d))
}

/// За сколько проходится около двух третей оставшегося пути прокрутки.
const WHEEL_TAU: f32 = 0.055;

#[derive(Default)]
struct Wheel {
    left: Point<Pixels>,
    last: Option<Instant>,
    running: bool,
}

thread_local! {
    static WHEEL: Rc<RefCell<Wheel>> = Rc::default();
}

/// Сколько пути пройти за кадр длиной `dt` секунд.
fn wheel_step(left: f32, dt: f32) -> f32 {
    let step = left * (1.0 - (-dt / WHEEL_TAU).exp());
    if (left - step).abs() < 1.0 { left } else { step }
}

fn wheel_frame(window: &mut Window) {
    window.on_next_frame(|window, cx| {
        let step = WHEEL.with(|w| {
            let mut w = w.borrow_mut();
            let now = Instant::now();
            let dt = w.last.replace(now).map_or(1.0 / 120.0, |l| now.duration_since(l).as_secs_f32().min(0.05));
            let step = point(px(wheel_step(w.left.x.into(), dt)), px(wheel_step(w.left.y.into(), dt)));
            w.left -= step;
            step
        });
        let position = window.mouse_position();
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent { position, delta: ScrollDelta::Pixels(step), ..Default::default() }),
            cx,
        );
        let more = WHEEL.with(|w| {
            let mut w = w.borrow_mut();
            w.running = w.left != Point::default();
            if !w.running {
                w.last = None;
            }
            w.running
        });
        if more {
            wheel_frame(window);
        }
    });
}

/// Плавная прокрутка колесом во всём окне: щелчок колеса не прыжком, а короткой доездкой.
/// Тачпад шлёт точные смещения сам и сюда не попадает. Кладётся в корень окна.
pub(super) fn smooth_wheel() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || cx.reduce_motion() || !matches!(event.delta, ScrollDelta::Lines(_)) {
                    return;
                }
                cx.stop_propagation();
                let delta = event.delta.pixel_delta(window.line_height());
                let start = WHEEL.with(|w| {
                    let mut w = w.borrow_mut();
                    // Крутнули в другую сторону — старый путь бросаем.
                    if f32::from(w.left.x) * f32::from(delta.x) < 0.0 {
                        w.left.x = px(0.);
                    }
                    if f32::from(w.left.y) * f32::from(delta.y) < 0.0 {
                        w.left.y = px(0.);
                    }
                    w.left += delta;
                    !std::mem::replace(&mut w.running, true)
                });
                if start {
                    wheel_frame(window);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Что сейчас движется в главном окне.
#[derive(Default)]
pub(super) struct State {
    pub menu: Leaving<(super::menu::Which, Point<Pixels>)>,
    pub forward: Leaving<(i64, i32)>,
    pub filters: Leaving<()>,
    pub invite: Leaving<crate::find::Preview>,
    pub kept: Leaving<super::kept_view::Sheet>,
    pub story_post: Leaving<super::story_post::Form>,
    pub group_form: Leaving<super::groups::Form>,
    pub group_confirm: Leaving<super::groups::Confirm>,
    pub sign_out: Leaving<String>,
    pub bot_dialog: Leaving<super::bots::Dialog>,
    pub proxy_offer: Leaving<crate::mtproxy::Server>,
    pub cleanup: Leaving<super::cleanup::Confirm>,
    pub link: Leaving<()>,
    pub export: Leaving<super::export::Job>,
    pub poll_form: Leaving<super::poll::Form>,
    pub poll_voters: Leaving<super::poll::Voters>,
    pub poll_stop: Leaving<(i64, i32)>,
    pub chats: Reorder,
    /// Открытый раздел боковой панели и откуда он въехал.
    side: Option<(usize, f32)>,
}

impl State {
    /// С какой стороны въезжает раздел боковой панели: -1 слева, 1 справа, 0 — первый показ.
    pub(super) fn side(&mut self, now: usize) -> f32 {
        let from = match self.side {
            Some((was, from)) if was == now => from,
            Some((was, _)) if now > was => 1.0,
            Some(_) => -1.0,
            None => 0.0,
        };
        self.side = Some((now, from));
        from
    }
}

/// Метка списка чатов: от папки и поиска.
pub(super) fn list_key(folder: usize, search: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    (folder, search).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    // Не `super::*`: вместе с ним приедет макрос `test` из gpui.
    use super::{FocusTrail, MAX_TRAVEL, Reorder, SHIELD_PRIORITY, spring, visible, wheel_step};
    use std::time::{Duration, Instant};

    /// Закрывающееся окно не должно принимать щелчки: щит выше всех окон (кроме замера `bench`).
    #[test]
    fn the_shield_is_above_every_dialog() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("ui.rs")];
        files.extend(std::fs::read_dir(src.join("ui")).unwrap().map(|e| e.unwrap().path()));
        let mut seen = 0;
        for path in files.iter().filter(|p| p.file_name().is_some_and(|n| n != "bench.rs" && n != "motion.rs")) {
            let text = std::fs::read_to_string(path).unwrap();
            for part in text.split("with_priority(").skip(1) {
                let n: usize = part.split(')').next().unwrap().parse().expect("приоритет числом");
                assert!(n < SHIELD_PRIORITY, "{}: {n}", path.display());
                seen += 1;
            }
        }
        assert!(seen > 10);
    }

    #[test]
    fn a_window_takes_the_keys_from_under_it_and_returns_them() {
        let mut t = FocusTrail::default();
        assert_eq!(t.step(false, Some(1)), None);
        assert!(t.take(true, &Some(1)));
        assert_eq!(t.step(true, None), None);
        assert!(!t.take(true, &None));
        assert_eq!(t.step(false, None), Some(Some(1)));
        // Окно со своим полем ввода: фокус уже там, снимать нечего.
        assert_eq!(t.step(false, Some(1)), None);
        assert!(!t.take(true, &Some(2)));
        assert_eq!(t.step(true, Some(2)), None);
        assert_eq!(t.step(false, Some(2)), Some(Some(1)));
    }

    /// Окно поверх переписки должно числиться в `covered`, иначе Enter за ним отправит набранное.
    #[test]
    fn every_window_over_the_chat_keeps_enter_to_itself() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui.rs");
        let text = std::fs::read_to_string(path).unwrap();
        let (before, after) = text.split_once("self.covered = ").expect("covered");
        let covered = after.split(';').next().unwrap();
        let taken = after.split("let taken = ").nth(1).unwrap().split(';').next().unwrap();
        let root = after.split("div().size_full()").nth(1).unwrap().lines().next().unwrap();
        let mut seen = 0;
        for part in root.split(".children(").skip(1) {
            let name = part.split(')').next().unwrap();
            // Меню переписку не закрывают.
            if name == "menu" {
                continue;
            }
            let word = |line: &str| line.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == name);
            // Экспорт свёрнутым переписку не закрывает, поэтому спрашивают само окно.
            assert!(word(covered) || word(taken), "окно `{name}` не числится в covered");
            assert!(before.contains(name));
            seen += 1;
        }
        assert!(seen > 12);
    }

    /// Всё, что закрывается с анимацией, проходит через `layer`.
    #[test]
    fn every_closing_layer_is_shielded() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("ui.rs")];
        files.extend(std::fs::read_dir(src.join("ui")).unwrap().map(|e| e.unwrap().path()));
        let mut seen = 0;
        for path in files.iter().filter(|p| p.file_name().is_some_and(|n| n != "motion.rs")) {
            let text = std::fs::read_to_string(path).unwrap();
            let closing = text.matches(".sample(\"").count();
            assert_eq!(closing, text.matches("motion::layer(").count(), "{}", path.display());
            seen += closing;
        }
        assert!(seen >= 12);
    }

    #[test]
    fn a_closing_window_gives_up_the_keys() {
        let mut t = FocusTrail::default();
        t.step(false, Some("compose"));
        t.step(true, Some("dialog input"));
        assert_eq!(t.step(false, Some("dialog input")), Some(Some("compose")));
        // Меню фокус не берёт, а закрытие само могло его куда-то перенести.
        t.step(true, Some("compose"));
        assert_eq!(t.step(false, Some("compose")), None);
        t.step(true, Some("dialog input"));
        assert_eq!(t.step(false, Some("search")), None);
        let mut t = FocusTrail::default();
        t.step(true, Some("dialog input"));
        assert_eq!(t.step(false, Some("dialog input")), Some(None));
    }

    #[test]
    fn a_row_that_moves_up_starts_from_its_old_place_and_arrives() {
        let time = Duration::from_millis(200);
        let t0 = Instant::now();
        let mut r = Reorder::default();
        assert_eq!(r.offsets(1, &[1, 2, 3], t0, time), [0.0, 0.0, 0.0]);
        assert_eq!(r.offsets(1, &[3, 1, 2], t0, time), [2.0, -1.0, -1.0]);
        assert_eq!(r.offsets(1, &[3, 1, 2], t0 + time, time), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn an_interrupted_move_continues_from_where_it_is() {
        let time = Duration::from_millis(200);
        let t0 = Instant::now();
        let mut r = Reorder::default();
        r.offsets(1, &[1, 2], t0, time);
        r.offsets(1, &[2, 1], t0, time);
        let half = t0 + time / 2;
        let on_the_way = r.offsets(1, &[2, 1], half, time)[0];
        assert!(on_the_way > 0.0 && on_the_way < 1.0);
        let back = r.offsets(1, &[1, 2], half, time);
        assert!((back[1] - (on_the_way - 1.0)).abs() < 1e-5, "{back:?}");
    }

    #[test]
    fn another_list_does_not_animate_and_long_jumps_are_short() {
        let time = Duration::from_millis(200);
        let t0 = Instant::now();
        let mut r = Reorder::default();
        r.offsets(1, &[1, 2], t0, time);
        assert_eq!(r.offsets(2, &[2, 1], t0, time), [0.0, 0.0]);
        let ids: Vec<i64> = (0..40).collect();
        r.offsets(3, &ids, t0, time);
        let mut moved = ids.clone();
        moved.rotate_right(1);
        assert_eq!(r.offsets(3, &moved, t0, time)[0], MAX_TRAVEL);
    }

    #[test]
    fn the_spring_overshoots_a_little_and_lands() {
        assert_eq!(spring(0.0), 0.0);
        assert_eq!(spring(1.0), 1.0);
        let peak = (0..=100).map(|i| spring(i as f32 / 100.0)).fold(0.0f32, f32::max);
        assert!(peak > 1.02 && peak < 1.1, "{peak}");
        assert!((spring(0.999) - 1.0).abs() < 0.001);
    }

    #[test]
    fn only_the_rows_in_sight_are_built() {
        assert_eq!(visible(0.0, 500.0, 50.0, 1000), 0..15);
        assert_eq!(visible(5000.0, 500.0, 50.0, 1000), 96..115);
        assert_eq!(visible(0.0, 500.0, 50.0, 3), 0..3);
        // Прокрутка осталась от длинного списка.
        assert_eq!(visible(40_000.0, 500.0, 50.0, 20), 5..20);
    }

    #[test]
    fn the_wheel_covers_the_whole_way() {
        let (mut left, mut done) = (-120.0f32, 0.0f32);
        for _ in 0..60 {
            let step = wheel_step(left, 1.0 / 60.0);
            left -= step;
            done += step;
        }
        assert_eq!(left, 0.0);
        assert!((done + 120.0).abs() < 0.01);
    }
}
