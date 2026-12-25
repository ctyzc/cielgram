//! Общее у просмотра фото и видео: затемнение, полёт из пузыря и обратно, нижняя панель.

use gpui_kit::{assets::IconName, component::Icon, *};

use super::{Cielgram, mac};
use crate::{model::Msg, theme::{self, c}};
use std::time::{Duration, Instant};

/// Насколько темнеет окно под просмотром.
pub(super) const DIM: f32 = 0.85;
/// Свободное место вокруг картинки: сверху крестик, снизу подпись и значки, по бокам стрелки.
pub(super) const TOP: f32 = 32.;
pub(super) const BOTTOM: f32 = 84.;
pub(super) const SIDE: f32 = 64.;

/// Доля пути за время `time`, начиная с `from`.
pub(super) fn passed(from: Instant, time: Duration) -> f32 {
    (from.elapsed().as_secs_f32() / time.as_secs_f32()).min(1.)
}

pub(super) fn lerp(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
    Bounds::new(
        point(mix(a.origin.x, b.origin.x), mix(a.origin.y, b.origin.y)),
        size(mix(a.size.width, b.size.width), mix(a.size.height, b.size.height)),
    )
}

/// Где лежит картинка с пропорциями `ratio`, чтобы закрыть `frame` целиком: так она обрезана в ленте.
pub(super) fn cover(frame: Bounds<Pixels>, ratio: f32) -> Bounds<Pixels> {
    let (w, h) = (frame.size.width, frame.size.height);
    let (w, h) = if w / h > ratio { (w, w / ratio) } else { (h * ratio, h) };
    Bounds::new(point((frame.size.width - w) / 2., (frame.size.height - h) / 2.), size(w, h))
}

/// Картинка по дороге из пузыря (`grown` 0) на своё место `rest` (`grown` 1).
/// Без места в ленте она просто чуть подрастает на свету.
pub(super) fn flying(picture: impl IntoElement + Styled, ratio: f32, origin: Option<Bounds<Pixels>>, rest: Bounds<Pixels>, grown: f32) -> Div {
    let from = origin.filter(|o| o.size.width > px(0.) && o.size.height > px(0.));
    let start = from.unwrap_or_else(|| {
        let c = rest.center();
        let (w, h) = (rest.size.width * 0.92, rest.size.height * 0.92);
        Bounds::new(point(c.x - w / 2., c.y - h / 2.), size(w, h))
    });
    let frame = if grown == 1. { rest } else { lerp(start, rest, grown) };
    let inside = cover(frame, ratio);
    let holder = div().absolute().left(frame.origin.x).top(frame.origin.y).w(frame.size.width).h(frame.size.height).overflow_hidden();
    let holder = if from.is_none() { holder.opacity(grown.clamp(0., 1.)) } else { holder };
    holder.child(picture.absolute().left(inside.origin.x).top(inside.origin.y).w(inside.size.width).h(inside.size.height))
}

pub(super) fn white(alpha: f32) -> Hsla {
    hsla(0., 0., 1.0, alpha)
}

/// Значок в выбранной пользователем толщине линий.
pub(super) fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    let drawing = match crate::icons::variant(crate::extras::icons()) {
        Some((prefix, _)) => Icon::default().path(format!("{prefix}{}", name.path())),
        None => Icon::default().path(name.path()),
    };
    drawing.size(px(size)).text_color(color)
}

/// Значок без подложки; она появляется только под курсором.
pub(super) fn action(id: &'static str, name: IconName) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .occlude()
        .hover(|s| s.bg(white(0.12)))
        .child(icon(name, 20., white(0.8)))
}

/// Кто и когда прислал то, что смотрят.
pub(super) struct Author {
    name: String,
    face: i64,
    picture: Option<std::path::PathBuf>,
    when: String,
}

impl Cielgram {
    pub(super) fn viewed_author(&self, chat: i64, id: i32) -> Author {
        let msg: Option<&Msg> = self.msgs.get(&chat).and_then(|l| l.iter().find(|m| m.id == id));
        let title = self.chats.iter().find(|c| c.id == chat).map(|c| c.name.clone()).unwrap_or_default();
        let mine = msg.is_some_and(|m| m.outgoing);
        let name = match msg {
            _ if mine => crate::lang::tr("Вы", "You").to_string(),
            Some(m) if !m.sender.is_empty() => m.sender.clone(),
            _ => title,
        };
        let face = msg.map(|m| m.sender_id).filter(|id| *id != 0).unwrap_or(if mine { 0 } else { chat });
        let picture = self.avatars.get(&face).filter(|_| !super::privacy::on()).cloned();
        let when = msg.map_or_else(String::new, |m| {
            let day = crate::days::separator(m.date, crate::days::now(), crate::model::local_offset_secs(), crate::settings::english());
            format!("{day}{}{}", crate::lang::tr(" в ", " at "), crate::model::fmt_time(m.date))
        });
        Author { name, face, picture, when }
    }
}

/// Нижняя панель: слева кто прислал, справа значки. Щелчки по ней не закрывают просмотр.
pub(super) fn bottom_bar(author: Author, extra: Option<String>, actions: Vec<AnyElement>) -> Div {
    let line = match extra {
        Some(extra) if author.when.is_empty() => extra,
        Some(extra) => format!("{} · {extra}", author.when),
        None => author.when,
    };
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(BOTTOM))
        .pl(px(24.))
        .pr(px(24.))
        .flex()
        .items_center()
        .gap(px(16.))
        .child(mac::avatar(author.face, &author.name, author.picture, 48.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().text_size(theme::text(theme::T_NAME)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::FG)).child(author.name))
                .child(div().truncate().text_size(theme::text(theme::T_TIME)).text_color(c(theme::SUB)).child(line)),
        )
        .children(actions)
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
}

/// Крестик в правом верхнем углу: на Mac его нет, но без него не видно, как выйти.
pub(super) fn close_cross(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top(px(2.))
        .right(px(8.))
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .occlude()
        .hover(|s| s.bg(white(0.12)))
        .child(icon(IconName::X, 16., white(0.7)))
}
