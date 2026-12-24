//! «Очистить историю», «Удалить чат», «Покинуть группу» и удаление выделенного:
//! всегда с вопросом, в котором назван чат. «Также для собеседника» по умолчанию снято.

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac, motion};
use crate::{
    lang::tr,
    model::{Chat, ChatKind, Cmd},
    theme::{self, c},
};

#[derive(Clone)]
enum What {
    Messages(Vec<i32>),
    Clear,
    Remove,
}

#[derive(Clone)]
pub(super) struct Confirm {
    chat: i64,
    what: What,
    /// Отмечено «также для собеседника».
    revoke: bool,
}

/// Супергруппа или канал: удаление там всегда общее.
fn channel_like(chat: i64) -> bool {
    chat <= -1_000_000_000_000
}

fn private(ch: &Chat) -> bool {
    matches!(ch.kind, ChatKind::Contact | ChatKind::NonContact)
}

impl Confirm {
    fn title(&self, ch: &Chat) -> &'static str {
        match self.what {
            What::Messages(ref ids) if ids.len() == 1 => tr("Удалить сообщение", "Delete message"),
            What::Messages(_) => tr("Удалить сообщения", "Delete messages"),
            What::Clear => tr("Очистить историю", "Clear history"),
            What::Remove => remove_label(ch),
        }
    }

    fn question(&self, ch: &Chat, name: &str) -> String {
        match &self.what {
            What::Messages(ids) => {
                let count = ids.len();
                if count == 1 {
                    tf!("Удалить сообщение в чате «{name}»?", "Delete the message in “{name}”?")
                } else {
                    tf!("Удалить выбранные сообщения ({count}) в чате «{name}»?", "Delete the selected messages ({count}) in “{name}”?")
                }
            }
            What::Clear => tf!("Стереть всю переписку в чате «{name}»? Вернуть её будет нельзя.", "Erase all messages in “{name}”? This cannot be undone."),
            What::Remove => match ch.kind {
                ChatKind::Group => tf!("Покинуть группу «{name}»?", "Leave the group “{name}”?"),
                ChatKind::Channel => tf!("Покинуть канал «{name}»?", "Leave the channel “{name}”?"),
                _ => tf!("Удалить чат «{name}» вместе с перепиской? Вернуть её будет нельзя.", "Delete the chat “{name}” and its history? This cannot be undone."),
            },
        }
    }

    /// Подпись флажка, если удалить можно и у других.
    fn checkbox(&self, ch: &Chat, name: &str) -> Option<String> {
        let basic_group = ch.kind == ChatKind::Group && !channel_like(ch.id);
        if private(ch) || (basic_group && matches!(self.what, What::Messages(_))) {
            Some(match ch.kind {
                ChatKind::Group => tr("Также удалить у всех участников", "Also delete for all members").to_string(),
                _ => tf!("Также удалить для «{name}»", "Also delete for “{name}”"),
            })
        } else {
            None
        }
    }
}

fn remove_label(ch: &Chat) -> &'static str {
    match ch.kind {
        ChatKind::Group => tr("Покинуть группу", "Leave group"),
        ChatKind::Channel => tr("Покинуть канал", "Leave channel"),
        _ => tr("Удалить чат", "Delete chat"),
    }
}

impl Cielgram {
    /// Пункты меню чата.
    pub(super) fn cleanup_menu_items(&self, chat: i64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(ch) = self.chats.iter().find(|c| c.id == chat) else { return Vec::new() };
        let item = |id: &'static str, label: &str, what: What, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_4()
                .py_2()
                .cursor_pointer()
                .text_color(c(theme::RED))
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm_cleanup = Some(Confirm { chat, what: what.clone(), revoke: false });
                    this.chat_menu = None;
                    cx.notify();
                }))
                .child(label.to_string())
                .into_any_element()
        };
        let mut out = Vec::new();
        // В каналах и темах чистить свою копию Telegram не даёт.
        if ch.kind != ChatKind::Channel && !ch.forum {
            out.push(item("chat-clear", tr("Очистить историю", "Clear history"), What::Clear, cx));
        }
        out.push(item("chat-remove", remove_label(ch), What::Remove, cx));
        out
    }

    pub(super) fn ask_delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        let ids: Vec<i32> = self.selected_msgs().iter().filter(|m| !m.deleted).map(|m| m.id).collect();
        if !ids.is_empty() {
            self.ask_delete(chat, ids);
            cx.notify();
        }
    }

    /// Вопрос перед удалением; «также у собеседника» сначала не отмечено.
    pub(super) fn ask_delete(&mut self, chat: i64, ids: Vec<i32>) {
        self.confirm_cleanup = Some(Confirm { chat, what: What::Messages(ids), revoke: false });
    }

    fn do_cleanup(&mut self, cx: &mut Context<Self>) {
        let Some(Confirm { chat, what, revoke }) = self.confirm_cleanup.take() else { return };
        // Своё удаление: такие сообщения не сохраняются как «удалённые собеседником».
        let own: Vec<i32> = match &what {
            What::Messages(ids) => ids.clone(),
            _ => self.msgs.get(&chat).into_iter().flatten().map(|m| m.id).collect(),
        };
        // Удалил сам — прежние тексты этих сообщений тоже не храним.
        for id in &own {
            self.kept.remove(chat, *id);
        }
        self.own_deleted.extend(own.into_iter().map(|id| (chat, id)));
        let cmd = match what {
            What::Messages(ids) => {
                self.end_selection(cx);
                Cmd::DeleteMany { chat, ids, revoke }
            }
            What::Clear => Cmd::ClearHistory { chat, revoke },
            What::Remove => Cmd::DeleteChat { chat, revoke },
        };
        let _ = self.tg.cmds.send(cmd);
        cx.notify();
    }

    /// Telegram подтвердил очистку: убираем всё, что помнили об этой переписке.
    pub(super) fn history_cleared(&mut self, chat: i64, cx: &mut Context<Self>) {
        if let Some(list) = self.msgs.get_mut(&chat) {
            list.clear();
        }
        self.kept.forget(chat);
        crate::history_cache::save(chat, &[]);
        self.pinned.remove(&chat);
        self.exhausted.insert(chat);
        if let Some(ch) = self.chats.iter_mut().find(|c| c.id == chat) {
            ch.last_text.clear();
            ch.unread = 0;
        }
        if self.selected == Some(chat) {
            self.selection.borrow_mut().clear();
            self.reply = None;
            self.editing = None;
            self.refresh_list(true, true, cx);
        }
        cx.notify();
    }

    /// Чат удалён или покинут.
    pub(super) fn chat_gone(&mut self, chat: i64, cx: &mut Context<Self>) {
        self.history_cleared(chat, cx);
        self.msgs.remove(&chat);
        self.loaded.remove(&chat);
        self.synced.remove(&chat);
        self.drafts.save(chat, "");
        self.chats.retain(|c| c.id != chat);
        if self.selected == Some(chat) {
            self.selected = None;
            self.info_open = false;
            self.cancel_staged(cx);
            self.refresh_list(true, true, cx);
        }
        cx.notify();
    }

    pub(super) fn cleanup_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.confirm_cleanup.clone();
        let (ask, shown, open) = self.motion.cleanup.sample("cleanup", now, theme::BOX, window, cx)?;
        let ch = self.chats.iter().find(|c| c.id == ask.chat)?;
        let name = crate::privacy::chat_name(crate::privacy::on(), ch);
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.confirm_cleanup = None;
            cx.notify();
        };
        let revoke = ask.revoke;
        let check = ask.checkbox(ch, &name).map(|label| {
            div()
                .id("cleanup-revoke")
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .text_sm()
                .child(
                    div().size(px(18.)).flex_none().flex().items_center().justify_center().rounded(px(5.)).border_1()
                        .border_color(c(theme::SUB))
                        .when(revoke, |d| d.bg(c(theme::out_bg())).child(mac::icon(IconName::Check, 12., theme::out_fg()))),
                )
                .child(div().flex_1().min_w_0().child(label))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(ask) = &mut this.confirm_cleanup {
                        ask.revoke = !ask.revoke;
                        cx.notify();
                    }
                }))
        });
        let everyone = (matches!(ask.what, What::Messages(_)) && channel_like(ch.id))
            .then(|| mac::note(tr("Здесь сообщения удаляются у всех.", "Messages are deleted for everyone here.")));
        let button = match ask.what {
            What::Messages(_) => tr("Удалить", "Delete"),
            What::Clear => tr("Очистить", "Clear"),
            What::Remove => remove_label(ch),
        };
        let card = mac::sheet(360.)
            .child(mac::sheet_header(
                ask.title(ch),
                mac::icon_button("cleanup-close", IconName::Close).on_click(cx.listener(move |this, _, _, cx| close(this, cx))),
            ))
            .child(div().text_sm().child(ask.question(ch, &name)))
            .children(check)
            .children(everyone)
            .child(
                div()
                    .id("cleanup-ok")
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(c(theme::RED))
                    .text_color(c(0xffffff))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .child(button)
                    .on_click(cx.listener(|this, _, _, cx| this.do_cleanup(cx))),
            );
        Some(motion::layer(deferred(mac::overlay_at(card, shown)).with_priority(21).into_any_element(), open))
    }

    /// Esc: сначала вопрос об удалении, потом само выделение.
    pub(super) fn cleanup_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm_cleanup.take().is_some() {
            cx.notify();
            return true;
        }
        self.forwarding.is_none() && self.end_selection(cx)
    }
}
