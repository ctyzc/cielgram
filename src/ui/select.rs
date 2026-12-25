//! Выделение нескольких сообщений: щелчок, Shift или протяжка, панель «переслать, копировать, удалить».

use std::collections::BTreeSet;

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, album, mac};
use crate::{
    lang::tr,
    model::{Msg, fmt_date, fmt_time},
    theme::{self, c},
};

#[derive(Default)]
pub(super) struct Selection {
    chat: i64,
    ids: BTreeSet<i32>,
    /// Откуда тянется выделение по Shift и протяжкой.
    anchor: i32,
    /// Идёт протяжка: что было выделено до неё и добавляет она или снимает.
    drag: Option<(BTreeSet<i32>, bool)>,
    /// Что уйдёт по «Переслать», пока открыт выбор получателя.
    pub(super) forward: Vec<i32>,
}

impl Selection {
    pub(super) fn active_in(&self, chat: i64) -> bool {
        !self.ids.is_empty() && self.chat == chat
    }

    pub(super) fn has(&self, id: i32) -> bool {
        self.ids.contains(&id)
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Что выделяется целиком: сообщение или альбом. Служебные строки не выделяются.
fn units(list: &[Msg]) -> Vec<Vec<i32>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < list.len() {
        let range = album::group_of(list, at).unwrap_or(at..at + 1);
        at = range.end;
        let ids: Vec<i32> = list[range].iter().filter(|m| m.service.is_none()).map(|m| m.id).collect();
        if !ids.is_empty() {
            out.push(ids);
        }
    }
    out
}

/// `base` плюс (или минус) всё от `from` до `to` включительно.
fn stretch(base: &BTreeSet<i32>, units: &[Vec<i32>], from: i32, to: i32, add: bool) -> BTreeSet<i32> {
    let find = |id| units.iter().position(|u| u.contains(&id));
    let mut out = base.clone();
    let (Some(to), from) = (find(to), find(from)) else { return out };
    let from = from.unwrap_or(to);
    for id in units[from.min(to)..=from.max(to)].iter().flatten() {
        if add {
            out.insert(*id);
        } else {
            out.remove(id);
        }
    }
    out
}

impl Cielgram {
    /// Выделенное в открытом чате, по порядку ленты.
    pub(super) fn selected_msgs(&self) -> Vec<Msg> {
        let Some(chat) = self.selected else { return Vec::new() };
        let sel = self.selection.borrow();
        if !sel.active_in(chat) {
            return Vec::new();
        }
        self.shown.borrow().iter().filter(|m| sel.has(m.id)).cloned().collect()
    }

    pub(super) fn selecting(&self) -> bool {
        !self.selected_msgs().is_empty()
    }

    /// «Выбрать» в меню сообщения.
    pub(super) fn start_selection(&mut self, id: i32, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        let units = units(&self.shown.borrow());
        {
            let mut sel = self.selection.borrow_mut();
            *sel = Selection { chat, anchor: id, ids: stretch(&BTreeSet::new(), &units, id, id, true), ..Default::default() };
        }
        self.editing = None;
        self.reply = None;
        cx.notify();
    }

    /// Нажали на сообщение, пока идёт выделение.
    pub(super) fn select_press(&mut self, id: i32, shift: bool, cx: &mut Context<Self>) {
        let units = units(&self.shown.borrow());
        let mut sel = self.selection.borrow_mut();
        let base = sel.ids.clone();
        if shift {
            sel.ids = stretch(&base, &units, sel.anchor, id, true);
            sel.drag = None;
        } else {
            let add = !sel.has(id);
            sel.anchor = id;
            sel.ids = stretch(&base, &units, id, id, add);
            sel.drag = Some((base, add));
        }
        drop(sel);
        cx.notify();
    }

    /// Ведут с нажатой кнопкой над другим сообщением.
    pub(super) fn select_drag(&mut self, id: i32, cx: &mut Context<Self>) {
        let units = units(&self.shown.borrow());
        let mut sel = self.selection.borrow_mut();
        let Some((base, add)) = &sel.drag else { return };
        let ids = stretch(base, &units, sel.anchor, id, *add);
        if ids != sel.ids {
            sel.ids = ids;
            drop(sel);
            cx.notify();
        }
    }

    pub(super) fn end_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.selecting();
        self.selection.borrow_mut().clear();
        if had {
            cx.notify();
        }
        had
    }

    /// Как копирует Telegram: одно сообщение — только текст, несколько — с именами и временем.
    fn selection_text(&self) -> String {
        let list = self.selected_msgs();
        let chat_name = self.chats.iter().find(|ch| Some(ch.id) == self.selected).map(|ch| ch.name.clone()).unwrap_or_default();
        let body = |m: &Msg| match (&m.media, m.line()) {
            (_, text) if !text.is_empty() => text,
            (Some(media), _) if !media.label.is_empty() => media.label.clone(),
            _ => tr("[вложение]", "[attachment]").to_string(),
        };
        if let [one] = &list[..] {
            return body(one);
        }
        list.iter()
            .map(|m| {
                let who = if m.outgoing {
                    tr("Я", "Me")
                } else if m.sender.is_empty() {
                    chat_name.as_str()
                } else {
                    m.sender.as_str()
                };
                format!("{who}, [{} {}]\n{}", fmt_date(m.date), fmt_time(m.date), body(m))
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.selection_text()));
        self.end_selection(cx);
    }

    fn forward_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        // Удалённое у собеседника переслать уже нельзя.
        let ids: Vec<i32> = self.selected_msgs().iter().filter(|m| !m.deleted).map(|m| m.id).collect();
        let Some(&first) = ids.first() else { return };
        self.selection.borrow_mut().forward = ids;
        self.forwarding = Some((chat, first));
        self.forward_search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Панель на месте поля ввода.
    pub(super) fn selection_bar(&self, cx: &mut Context<Self>) -> Div {
        let count = self.selected_msgs().len();
        let button = |id: &'static str, name: IconName, label: &str, color: u32| {
            div()
                .id(id)
                .h(px(34.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_full()
                .cursor_pointer()
                .text_sm()
                .text_color(c(color))
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .child(mac::icon(name, 16., color))
                .child(label.to_string())
        };
        div().flex_none().px_3().pt_1().pb_2().child(
            mac::capsule()
                .min_h(px(44.))
                .px_2()
                .flex()
                .items_center()
                // В узком окне кнопки уходят на вторую строку, а не выдавливают счётчик.
                .flex_wrap()
                .justify_end()
                .gap_1()
                .child(mac::icon_button("sel-close", IconName::Close).on_click(cx.listener(|this, _, _, cx| {
                    this.end_selection(cx);
                })))
                .child(div().flex_1().whitespace_nowrap().text_sm().font_weight(FontWeight::SEMIBOLD).child(tf!("Выбрано: {count}", "Selected: {count}")))
                .child(button("sel-forward", IconName::Forward, tr("Переслать", "Forward"), theme::FG)
                    .on_click(cx.listener(|this, _, window, cx| this.forward_selection(window, cx))))
                .child(button("sel-copy", IconName::Copy, tr("Копировать", "Copy"), theme::FG)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_selection(cx))))
                .child(button("sel-delete", IconName::Trash, tr("Удалить", "Delete"), theme::RED)
                    .on_click(cx.listener(|this, _, _, cx| this.ask_delete_selected(cx)))),
        )
    }
}

/// Строка ленты в режиме выделения: кружок слева и слой, который забирает все нажатия.
pub(super) fn selectable(row: AnyElement, id: i32, on: bool, weak: &WeakEntity<Cielgram>) -> AnyElement {
    let (press, drag) = (weak.clone(), weak.clone());
    div()
        .w_full()
        .relative()
        .when(on, |d| d.bg(hsla(0., 0., 1., 0.07)))
        .child(div().w_full().pl(px(28.)).child(row))
        .child(
            div().absolute().left(px(10.)).bottom(px(6.)).size(px(20.)).flex().items_center().justify_center().rounded_full().border_1()
                .border_color(c(theme::SUB))
                .when(on, |d| d.bg(c(theme::FG)).border_color(c(theme::FG)).child(mac::icon(IconName::Check, 13., theme::BACKDROP))),
        )
        .child(
            div()
                .id(("select", id as usize))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .cursor_pointer()
                .block_mouse_except_scroll()
                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                    let shift = ev.modifiers.shift;
                    press.update(cx, |this, cx| this.select_press(id, shift, cx)).ok();
                })
                .on_mouse_move(move |ev, _, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        drag.update(cx, |this, cx| this.select_drag(id, cx)).ok();
                    }
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, Msg, stretch, units};
    use crate::model::{MediaInfo, MediaKind};

    #[test]
    fn ranges_keep_albums_together_and_skip_service_rows() {
        let mut list: Vec<Msg> = (1..=6).map(Msg::blank).collect();
        for m in &mut list[1..3] {
            m.group = Some(5);
            m.media = Some(MediaInfo { kind: MediaKind::Photo, label: String::new(), size: 0, w: 1, h: 1, duration: 0, animated: false, poll: None, waveform: Vec::new(), round: false, unplayed: false });
        }
        list[3].service = Some("закрепил".into());
        let units = units(&list);
        assert_eq!(units, vec![vec![1], vec![2, 3], vec![5], vec![6]]);
        let set = |ids: &[i32]| ids.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(stretch(&set(&[]), &units, 3, 3, true), set(&[2, 3]));
        assert_eq!(stretch(&set(&[]), &units, 6, 2, true), set(&[2, 3, 5, 6]));
        assert_eq!(stretch(&set(&[1, 2, 3, 5]), &units, 2, 5, false), set(&[1]));
        // Начало пропало из ленты: берётся только то, над чем курсор.
        assert_eq!(stretch(&set(&[1]), &units, 99, 5, true), set(&[1, 5]));
    }
}
