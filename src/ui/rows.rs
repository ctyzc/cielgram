//! Движение строк ленты: сообщение выезжает снизу, при изменении и реакциях строка плавно
//! меняет высоту, удалённое схлопывается.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Instant};

use gpui_kit::*;

use super::motion;
use crate::theme;

#[derive(Clone)]
struct Anim {
    start: Instant,
    /// Высота строки, с которой начинаем.
    from: f32,
    leave: bool,
    /// Прозрачность в начале.
    fade: f32,
    /// Реакции, которые появились или набрали голос.
    fresh: Vec<String>,
}

/// Ключ строки: чат и номер сообщения.
type Key = (i64, i32);

#[derive(Default)]
pub(super) struct Rows {
    /// Высоты нарисованных строк: отсюда начинается переход.
    heights: HashMap<Key, f32>,
    anims: HashMap<Key, Anim>,
}

impl Rows {
    pub(super) fn appear(&mut self, key: Key) {
        self.heights.remove(&key);
        self.anims.insert(key, Anim { start: Instant::now(), from: 0., leave: false, fade: 0., fresh: Vec::new() });
    }

    /// Строку, которую ещё не рисовали, анимировать не с чего.
    pub(super) fn change(&mut self, key: Key, fade: f32, fresh: Vec<String>) {
        let Some(&from) = self.heights.get(&key) else { return };
        self.anims.insert(key, Anim { start: Instant::now(), from, leave: false, fade, fresh });
    }

    /// `false`: строки на экране нет, убирать можно сразу.
    pub(super) fn leave(&mut self, key: Key) -> bool {
        let Some(&from) = self.heights.get(&key) else { return false };
        self.anims.insert(key, Anim { start: Instant::now(), from, leave: true, fade: 1., fresh: Vec::new() });
        true
    }

    fn progress(&self, key: Key) -> Option<(f32, &Anim)> {
        let a = self.anims.get(&key)?;
        let t = a.start.elapsed().as_secs_f32() / theme::WRAP.as_secs_f32();
        (t < 1. || a.leave).then_some((t.min(1.), a))
    }

    /// Как далеко зашло появление новой строки (0..1); `None` — она не новая.
    pub(super) fn morph(&self, key: Key) -> Option<f32> {
        let a = self.anims.get(&key)?;
        let t = a.start.elapsed().as_secs_f32() / theme::SEND.as_secs_f32();
        (!a.leave && a.from == 0. && t < 1.).then(|| theme::ease_out_cubic(t))
    }

    /// Насколько проявлены новые реакции и какие они.
    pub(super) fn pop(&self, key: Key) -> Option<(f32, Vec<String>)> {
        let (t, a) = self.progress(key)?;
        (!a.fresh.is_empty()).then(|| (motion::ease(t), a.fresh.clone()))
    }
}

/// Строка ленты с её движением. Пока ничего не происходит, кадров не просит.
pub(super) fn row(rows: &Rc<RefCell<Rows>>, key: Key, content: AnyElement, window: &mut Window) -> AnyElement {
    let store = rows.clone();
    let probe = canvas(
        move |bounds, _, _| {
            store.borrow_mut().heights.insert(key, bounds.size.height / px(1.));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let inner = div().relative().w_full().flex_none().child(content).child(probe);

    let st = rows.borrow();
    let Some((t, anim)) = st.progress(key) else { return inner.into_any_element() };
    if t < 1. {
        window.request_animation_frame();
    }
    let eased = motion::ease(t);
    let height = match st.heights.get(&key) {
        _ if anim.leave => anim.from * (1. - theme::ease_out_cubic(t)),
        Some(&natural) => anim.from + (natural - anim.from) * eased,
        None => anim.from,
    };
    let opacity = if anim.leave { 1. - t } else { anim.fade + (1. - anim.fade) * t };
    // Содержимое прижато к верху: новое сообщение выезжает из-за нижнего края.
    div()
        .w_full()
        .h(px(height.max(0.)))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(inner.opacity(opacity))
        .into_any_element()
}
