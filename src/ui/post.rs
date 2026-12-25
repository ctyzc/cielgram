//! Как в Telegram: ответ с именем и миниатюрой, шапка закреплённого, кнопка пересылки у поста
//! канала и догрузка сообщений, на которые отвечают.

use std::path::PathBuf;

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, MediaState, mac};
use crate::lang::tr;
use crate::model::{Cmd, MediaKind, Msg};
use crate::theme::{self, c};

/// Шапка ответа над текстом сообщения.
pub(super) struct Quoted {
    pub(super) id: i32,
    /// Пусто, пока само сообщение не пришло, и в режиме стримера.
    pub(super) name: String,
    pub(super) text: String,
    pub(super) thumb: Option<PathBuf>,
    /// По нему выбирается цвет имени, как у автора.
    pub(super) seed: i64,
}

/// Картинка сообщения для маленького квадрата: фото, кадр видео, стикер или фото из карточки ссылки.
pub(super) fn thumb(m: &Msg, st: &MediaState) -> Option<PathBuf> {
    let key = (m.chat_id, m.id);
    let preview = || st.previews.get(&key).cloned();
    let linked = || m.link.as_ref().filter(|l| l.photo).and_then(|_| preview());
    let Some(media) = m.media.as_ref() else { return linked() };
    match media.kind {
        MediaKind::Photo => preview().or_else(|| st.done.get(&key).cloned()),
        MediaKind::Video => preview(),
        MediaKind::Sticker => st.stills.get(&key).cloned().or_else(|| preview().filter(|_| !media.animated)),
        _ => linked(),
    }
}

fn square(path: PathBuf, size: f32) -> impl IntoElement {
    img(crate::photo::source(path, size, size)).size(px(size)).flex_none().rounded(px(4.)).object_fit(ObjectFit::Cover)
}

/// Рамка ответа: полоса слева, бледная подложка, миниатюра, имя и строка сообщения.
pub(super) fn quote(q: Quoted, outgoing: bool, weak: &WeakEntity<Cielgram>) -> Div {
    let ink = if outgoing { theme::out_date() } else { mac::colors(q.seed).0 };
    let id = q.id;
    let weak = weak.clone();
    div()
        .mt(px(2.))
        .mb_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.))
        .overflow_hidden()
        .map(|d| if outgoing && theme::out_dark() { d.bg(c(theme::OUT_QUOTE)) } else { d.bg(c(ink).opacity(0.13)) })
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            // 0: сообщение из другого чата, прокручивать не к чему.
            if id != 0 {
                weak.update(cx, |this, cx| this.jump_to(id, cx)).ok();
            }
        })
        .child(div().flex_none().w(px(3.)).self_stretch().bg(c(ink)))
        .children(q.thumb.map(|path| div().flex_none().py(px(4.)).child(square(path, 34.))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(px(3.))
                .pr_2()
                .text_sm()
                .children((!q.name.is_empty()).then(|| div().truncate().font_weight(FontWeight::SEMIBOLD).text_color(c(ink)).child(q.name)))
                .child(div().truncate().child(q.text)),
        )
}

/// Круглая кнопка «переслать» сбоку от поста канала.
pub(super) fn forward_button(chat: i64, id: i32, weak: &WeakEntity<Cielgram>) -> AnyElement {
    let weak = weak.clone();
    div()
        .id(("side-forward", id as usize))
        .flex_none()
        .ml(px(8.))
        .mb(px(2.))
        .size(px(32.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(c(theme::IN_BG))
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            weak.update(cx, |this, cx| this.forward_post(chat, id, window, cx)).ok();
        })
        .child(mac::icon(IconName::Forward, 16., theme::FG))
        .into_any_element()
}

/// Шапка закреплённого сообщения: полоса, миниатюра, заголовок и строка.
pub(super) fn pinned(text: String, thumb: Option<PathBuf>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().flex_none().w(px(2.)).h(px(28.)).rounded_full().bg(c(theme::FG)))
        .children(thumb.map(|path| square(path, 28.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::FG)).child(tr("Закреплённое сообщение", "Pinned message")))
                .child(div().truncate().child(text)),
        )
        .child(mac::icon(IconName::Pin, 16., theme::FG).flex_none())
}

impl Cielgram {
    fn forward_post(&mut self, chat: i64, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.forwarding = Some((chat, id));
        self.forward_search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Спрашивает сообщения, на которые отвечают в открытом чате и которых в ленте нет:
    /// без них у ответа не будет ни имени, ни миниатюры.
    pub(super) fn want_replied(&mut self) {
        let Some(chat) = self.selected else { return };
        let ids: Vec<i32> = {
            let shown = self.shown.borrow();
            let have: std::collections::HashSet<i32> = shown.iter().map(|m| m.id).collect();
            shown
                .iter()
                .filter(|m| m.chat_id == chat)
                .filter_map(|m| m.reply_to)
                .filter(|id| *id > 0 && !have.contains(id) && self.replied_asked.insert((chat, *id)))
                .collect()
        };
        if !ids.is_empty() {
            let _ = self.tg.cmds.send(Cmd::Replied { chat, ids });
        }
    }
}
