//! Окна сохранённого: история изменений одного сообщения и удалённые сообщения чата.

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac};
use crate::{
    lang::tr,
    model::{Msg, fmt_time, local_offset_secs},
    privacy,
    theme::{self, c},
};

/// Что открыто поверх переписки.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Sheet {
    History { chat: i64, id: i32 },
    Deleted { chat: i64 },
    /// Переспрашиваем перед тем, как убрать все удалённые: вернуть их будет неоткуда.
    Clear { chat: i64 },
}

/// «Сегодня, 14:05». Пусто, если время неизвестно.
fn when(at: i64) -> String {
    if at == 0 {
        return String::new();
    }
    let day = crate::days::separator(at, crate::days::now(), local_offset_secs(), crate::settings::english());
    format!("{day}, {}", fmt_time(at))
}

/// Строка списка: подпись мелко сверху, под ней текст.
fn entry(head: String, text: String) -> AnyElement {
    div()
        .px_3()
        .py_2()
        .child(div().text_xs().text_color(c(theme::SUB)).child(head))
        .child(div().child(text))
        .into_any_element()
}

impl Cielgram {
    pub(super) fn open_edit_history(&mut self, id: i32) {
        self.kept_sheet = self.selected.map(|chat| Sheet::History { chat, id });
    }

    pub(super) fn deleted_menu_item(&self, chat: i64, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        crate::settings::keep_deleted().then(|| {
            div()
                .id("chat-deleted")
                .px_4()
                .py_2()
                .cursor_pointer()
                .text_color(c(theme::FG))
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.chat_menu = None;
                    this.kept_sheet = Some(Sheet::Deleted { chat });
                    cx.notify();
                }))
                .child(tr("Удалённые сообщения", "Deleted messages"))
        })
    }

    /// Убирает одно сохранённое удалённое сообщение из переписки и с диска.
    pub(super) fn drop_deleted(&mut self, id: i32, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        self.kept.remove(chat, id);
        if let Some(list) = self.msgs.get_mut(&chat) {
            list.retain(|m| !(m.id == id && m.deleted));
        }
        self.show_fresh(cx);
        cx.notify();
    }

    fn clear_deleted(&mut self, chat: i64, cx: &mut Context<Self>) {
        self.kept.clear_deleted(chat);
        if let Some(list) = self.msgs.get_mut(&chat) {
            list.retain(|m| !m.deleted);
        }
        self.kept_sheet = None;
        self.show_fresh(cx);
        cx.notify();
    }

    pub(super) fn kept_sheet_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.kept_sheet;
        let (sheet, shown, open) = self.motion.kept.sample("kept-sheet", now, theme::BOX, window, cx)?;
        let (title, rows) = match sheet {
            Sheet::History { chat, id } => {
                let m = self.msgs.get(&chat).filter(|_| self.selected == Some(chat)).and_then(|l| l.iter().find(|m| m.id == id));
                // Сообщения в открытом чате больше нет: окно не о чем.
                let Some(m) = m else {
                    self.kept_sheet = None;
                    return None;
                };
                let versions = m.versions();
                let last = versions.len() - 1;
                let rows = versions
                    .into_iter()
                    .enumerate()
                    .map(|(i, (text, at))| {
                        let what = match i {
                            0 => tr("Первый вариант", "Original"),
                            _ if i == last => tr("Сейчас", "Current"),
                            _ => tr("Изменено", "Edited"),
                        };
                        let text = if text.is_empty() { tr("Без текста", "No text") } else { text };
                        entry(format!("{what}  {}", when(at)), text.to_string())
                    })
                    .collect::<Vec<_>>();
                (tr("История изменений", "Edit history"), rows)
            }
            Sheet::Deleted { chat } => {
                let hidden = privacy::on();
                let rows = self
                    .kept
                    .chat(chat)
                    .values()
                    .rev()
                    .filter(|m| m.deleted)
                    .map(|m: &Msg| {
                        let who = match () {
                            _ if m.outgoing => tr("Вы", "You"),
                            _ if hidden => "",
                            _ => m.sender.as_str(),
                        };
                        entry(format!("{who}  {}", when(m.date)).trim().to_string(), crate::tg::preview_text(m))
                    })
                    .collect::<Vec<_>>();
                (tr("Удалённые сообщения", "Deleted messages"), rows)
            }
            Sheet::Clear { .. } => (tr("Очистить удалённые?", "Clear deleted messages?"), Vec::new()),
        };
        let empty = rows.is_empty();
        let close = mac::icon_button("kept-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
            this.kept_sheet = None;
            cx.notify();
        }));
        let card = mac::sheet(440.)
            .child(mac::sheet_header(title, close))
            .when(!empty, |d| d.child(div().id("kept-list").max_h(px(420.)).overflow_y_scroll().child(mac::card(rows))));
        let card = match sheet {
            Sheet::Deleted { .. } if empty => card.child(mac::note(tr("Здесь пока пусто", "Nothing here yet"))),
            Sheet::Deleted { chat } => card.child(mac::link("kept-clear", tr("Очистить", "Clear")).text_color(c(theme::RED)).on_click(cx.listener(move |this, _, _, cx| {
                this.kept_sheet = Some(Sheet::Clear { chat });
                cx.notify();
            }))),
            Sheet::Clear { chat } => card
                .child(mac::note(tr("Они сохранены только на этом компьютере, вернуть их будет неоткуда.", "They are stored only on this computer and cannot be brought back.")))
                .child(mac::primary("kept-clear-yes", tr("Очистить", "Clear")).on_click(cx.listener(move |this, _, _, cx| this.clear_deleted(chat, cx)))),
            Sheet::History { .. } => card,
        };
        let shade = mac::overlay_at(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(card), shown)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.kept_sheet = None;
                cx.notify();
            }));
        Some(super::motion::layer(deferred(shade).with_priority(12).into_any_element(), open))
    }
}
