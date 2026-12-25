//! Альбом: фото и видео, отправленные группой, в одном пузыре сеткой.

use crate::lang::tr;
use gpui_kit::*;

use super::{Cielgram, MediaState, media_press};
use crate::model::{MediaKind, Msg};

pub(super) const WIDTH: f32 = 400.;
const GAP: f32 = 3.;

/// Соседние сообщения той же группы вокруг `ix`. `None`: сообщение само по себе.
pub(super) fn group_of(all: &[Msg], ix: usize) -> Option<std::ops::Range<usize>> {
    let visual = |m: &Msg| m.media.as_ref().is_some_and(|i| matches!(i.kind, MediaKind::Photo | MediaKind::Video) && !i.round);
    let group = all.get(ix)?.group?;
    let same = |m: &&Msg| m.group == Some(group) && visual(m);
    if !same(&&all[ix]) {
        return None;
    }
    let start = ix - all[..ix].iter().rev().take_while(same).count();
    let end = ix + all[ix..].iter().take_while(same).count();
    (end - start > 1).then_some(start..end)
}

/// Сколько плиток в каждом ряду: 4 дают 2×2, остаток от трёх уходит в верхние ряды по две.
fn rows(n: usize) -> Vec<usize> {
    let (twos, threes) = match (n, n % 3) {
        (0, _) => return Vec::new(),
        (1, _) => return vec![1],
        (3, _) => return vec![1, 2],
        (_, 0) => (0, n / 3),
        (_, 1) => (2, (n - 4) / 3),
        _ => (1, (n - 2) / 3),
    };
    std::iter::repeat_n(2, twos).chain(std::iter::repeat_n(3, threes)).collect()
}

/// От чьего имени пузырь: подпись, меню, ответ и реакции берутся у сообщения с подписью.
pub(super) fn representative(members: &[Msg]) -> Msg {
    let Some(last) = members.last() else { unreachable!("{}", tr("в группе не меньше двух сообщений", "a group has at least two messages")) };
    let mut rep = members.iter().find(|m| !m.text.is_empty()).unwrap_or(last).clone();
    rep.date = last.date;
    rep.read = members.iter().all(|m| m.read);
    rep.deleted = members.iter().all(|m| m.deleted);
    rep.reactions = members.iter().find(|m| !m.reactions.is_empty()).map(|m| m.reactions.clone()).unwrap_or_default();
    rep
}

/// `corners` — скругления всей сетки: каждый достаётся своей угловой плитке.
pub(super) fn grid(members: &[Msg], st: &MediaState, weak: &WeakEntity<Cielgram>, corners: Corners<Pixels>) -> AnyElement {
    let mut rest = members.iter();
    let layout = rows(members.len());
    let total = layout.len();
    let lines = layout.into_iter().enumerate().map(|(row, k)| {
        let w = (WIDTH - GAP * (k as f32 - 1.)) / k as f32;
        let h = match k {
            1 => 220.,
            2 => 170.,
            _ => 132.,
        };
        let (top, bottom) = (row == 0, row + 1 == total);
        let tiles = rest.by_ref().take(k).enumerate().map(|(i, m)| {
            let (left, right) = (i == 0, i + 1 == k);
            let pick = |on: bool, r: Pixels| if on { r } else { px(0.) };
            let own = Corners {
                top_left: pick(top && left, corners.top_left),
                top_right: pick(top && right, corners.top_right),
                bottom_right: pick(bottom && right, corners.bottom_right),
                bottom_left: pick(bottom && left, corners.bottom_left),
            };
            tile(m, (w, h), st, weak, own)
        });
        div().flex().gap(px(GAP)).children(tiles.collect::<Vec<_>>())
    });
    div().flex().flex_col().gap(px(GAP)).children(lines.collect::<Vec<_>>()).into_any_element()
}

fn round<E: Styled>(el: E, c: Corners<Pixels>) -> E {
    el.rounded_tl(c.top_left).rounded_tr(c.top_right).rounded_br(c.bottom_right).rounded_bl(c.bottom_left)
}

/// Плитка: клик открывает именно этот снимок, правый клик даёт его меню.
pub(super) fn tile(m: &Msg, (w, h): (f32, f32), st: &MediaState, weak: &WeakEntity<Cielgram>, corners: Corners<Pixels>) -> AnyElement {
    let key = (m.chat_id, m.id);
    let id = m.id;
    let video = m.media.as_ref().filter(|i| i.kind == MediaKind::Video);
    let mut note = video.map(|i| super::fmt_duration(i.duration));
    if let Some(p) = st.progress.get(&key) {
        note = Some(tf!("{p}% · отменить", "{p}% · cancel"));
    } else if st.busy.contains(&key) {
        note = Some(tr("загрузка…", "loading…").into());
    }
    if m.deleted {
        note = Some(format!("{} {}", tr("удалено", "deleted"), note.unwrap_or_default()).trim_end().to_string());
    }
    let menu = weak.clone();
    let holder = div()
        .id(("tile", id as usize))
        .relative()
        .w(px(w))
        .h(px(h))
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0.5, 0.15))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, media_press(m.chat_id, id, weak.clone()))
        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
            cx.stop_propagation();
            let pos = ev.position;
            menu.update(cx, |this, cx| this.open_menu(id, pos, cx)).ok();
        });
    let holder = round(holder, corners);
    let holder = match st.previews.get(&key) {
        Some(p) => {
            let picture = img(crate::photo::source(p.clone(), w, h)).absolute().top_0().left_0().w(px(w)).h(px(h)).object_fit(ObjectFit::Cover);
            holder.child(round(picture, corners))
        }
        None => holder.child(super::mac::icon(if video.is_some() { gpui_kit::assets::IconName::Film } else { gpui_kit::assets::IconName::Image }, 24., crate::theme::SUB)),
    };
    // Запоминаем, где плитка оказалась на экране: просмотр открывает фото оттуда.
    let places = st.places.clone();
    let holder = holder.child(canvas(move |bounds, _, _| {
        places.borrow_mut().insert(key, bounds);
    }, |_, _, _, _| {}).absolute().top_0().left_0().size_full());
    holder
        .children(video.map(|_| {
            div().absolute().size(px(40.)).flex().items_center().justify_center().rounded_full().bg(hsla(0., 0., 0.0, 0.55)).text_color(hsla(0., 0., 1.0, 0.95)).child("▶")
        }))
        .children(note.map(|n| {
            div().absolute().left(px(6.)).bottom(px(6.)).px_2().rounded_full().bg(hsla(0., 0., 0.0, 0.55)).text_xs().text_color(hsla(0., 0., 1.0, 0.95)).child(n)
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn rows_cover_every_tile() {
        assert_eq!(super::rows(4), [2, 2]);
        for n in 1..=10 {
            assert_eq!(super::rows(n).iter().sum::<usize>(), n);
        }
    }
}
