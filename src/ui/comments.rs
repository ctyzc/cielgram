//! Комментарии в окне: счётчик под постом, обсуждение вместо ленты канала и возврат назад.
//!
//! Пока открыто обсуждение, выбранный чат — группа обсуждения, а не канал: всё набранное и
//! отправленное получает её номер и начало ветки (`topic_root`).

use std::path::PathBuf;

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::Cielgram;
use crate::comments::{Opened, Replies, Reply, Request, Thread};
use crate::lang::tr;
use crate::model::{Cmd, Msg};
use crate::theme::{self, c};

#[derive(Default)]
pub(super) struct State {
    pub(super) thread: Option<Thread>,
    /// Обсуждение какого поста запрошено и ещё не пришло.
    pending: Option<(i64, i32)>,
    /// Канал, пост и комментарий, к которому перейти, когда обсуждение откроется.
    jump: Option<(i64, i32, i32)>,
}

impl State {
    /// Открыто ли в этом чате обсуждение.
    pub(super) fn on(&self, chat: i64) -> bool {
        self.in_chat(chat).is_some()
    }

    pub(super) fn in_chat(&self, chat: i64) -> Option<&Thread> {
        self.thread.as_ref().filter(|t| t.chat == chat)
    }

    /// Начало ветки для отправки: есть, только пока выбрана сама группа обсуждения.
    pub(super) fn root_for(&self, selected: Option<i64>) -> Option<i32> {
        selected.and_then(|c| self.in_chat(c)).map(Thread::root)
    }

    /// Ответ нужен, только если его всё ещё ждут: тот же пост и тот же экран.
    fn accepts(&self, selected: Option<i64>, channel: i64, post: i32) -> bool {
        self.pending == Some((channel, post)) && (selected == Some(channel) || selected.is_some_and(|s| self.on(s)))
    }
}

/// Строка под постом: сколько комментариев и есть ли непрочитанные.
pub(super) fn bar(channel: i64, post: i32, replies: Replies, faces: Vec<(i64, String, Option<PathBuf>)>, weak: &WeakEntity<Cielgram>) -> AnyElement {
    let weak = weak.clone();
    div()
        .id(("comments", post as usize))
        .px_3()
        .py(px(7.))
        .flex()
        .items_center()
        .gap_2()
        .border_t_1()
        .border_color(hsla(0., 0., 0.5, 0.25))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.opacity(0.75))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            weak.update(cx, |this, cx| this.open_comments(channel, post, window, cx)).ok();
        })
        // Кружки последних комментаторов, чуть заходящие друг на друга.
        .children((!faces.is_empty()).then(|| {
            div().flex().flex_none().children(faces.into_iter().enumerate().map(|(i, (id, name, picture))| {
                div().when(i > 0, |d| d.ml(px(-8.))).child(super::mac::avatar(id, &name, picture, 24.))
            }))
        }))
        .children((replies.count <= 0).then(|| super::mac::icon(IconName::MessageCircle, 16., theme::FG)))
        .child(div().flex_1().child(replies.label()))
        .children(replies.unread.then(|| div().size(px(8.)).flex_none().rounded_full().bg(c(theme::FG))))
        .child(super::mac::icon(IconName::ChevronRight, 16., theme::SUB))
        .into_any_element()
}

impl Cielgram {
    pub(super) fn open_comments(&mut self, channel: i64, post: i32, _window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(channel) || self.comments.pending == Some((channel, post)) {
            return;
        }
        self.comments.pending = Some((channel, post));
        self.error = None;
        let upto = self.comments.jump.filter(|j| (j.0, j.1) == (channel, post)).map_or(0, |j| j.2);
        let _ = self.tg.cmds.send(Cmd::Comments(Request::Open { channel, post, upto }));
        cx.notify();
    }

    /// Открывает обсуждение поста на нужном комментарии. Канал уже должен быть выбран.
    pub(super) fn open_comment(&mut self, channel: i64, post: i32, msg: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.comments.pending = None;
        self.comments.jump = Some((channel, post, msg));
        self.open_comments(channel, post, window, cx);
    }

    pub(super) fn comments_event(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Opened(opened) => self.comments_opened(*opened, window, cx),
            Reply::Failed { channel, post, error } => {
                if self.comments.pending == Some((channel, post)) {
                    self.comments.pending = None;
                    self.error = Some(error);
                }
            }
            Reply::Older { chat, root, msgs } => {
                let Some(thread) = self.comments.in_chat(chat).filter(|t| t.root() == root).cloned() else { return };
                self.older_pending = None;
                if !thread.merge(self.msgs.entry(chat).or_default(), msgs) {
                    self.exhausted.insert(chat);
                }
                self.apply_read(chat);
                if self.selected == Some(chat) {
                    self.show_fresh(cx);
                }
            }
        }
        cx.notify();
    }

    fn comments_opened(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        let Opened { channel, post, group, roots, msgs, read_outbox, must_join, readonly } = opened;
        if !self.comments.accepts(self.selected, channel, post) {
            return;
        }
        // Поверх канала открыто окно (опрос, расписание, пересылка): подменять под ним чат нельзя,
        // иначе набранное в нём ушло бы не туда.
        if self.covered || self.covered_by_window() || self.photo_viewer.is_some() || self.stories.open() {
            self.comments.pending = None;
            return;
        }
        self.comments.pending = None;
        let jump = self.comments.jump.take().filter(|j| (j.0, j.1) == (channel, post));
        let chat = group.id;
        let Some(thread) = Thread::new(channel, post, chat, roots) else {
            self.error = Some(tr("Комментарии к этому посту закрыты", "Comments on this post are closed").into());
            return;
        };
        if must_join {
            self.outside.insert(chat);
        } else {
            self.outside.remove(&chat);
        }
        if readonly {
            self.readonly.insert(chat);
        }
        // Повторный ответ для уже открытого обсуждения только освежает его.
        if self.comments.thread.as_ref() == Some(&thread) && self.selected == Some(chat) {
            thread.merge(self.msgs.entry(chat).or_default(), msgs);
            self.show_fresh(cx);
            return;
        }
        self.keep_draft(cx);
        self.leave_topic();
        self.selected = Some(chat);
        self.forget_history(chat);
        let mut list = Vec::new();
        thread.merge(&mut list, msgs);
        self.comments.thread = Some(thread);
        let root = self.topic_root().unwrap_or_default();
        let draft = self.thread_draft(chat, root);
        self.compose.update(cx, |s, cx| s.set_value(draft, window, cx));
        self.msgs.insert(chat, list);
        self.ready.insert(chat);
        self.read_out.insert(chat, read_outbox);
        self.apply_read(chat);
        self.older_pending = None;
        self.search_open = false;
        self.info_open = false;
        self.results = None;
        self.picked.set(None);
        self.menu = None;
        self.selection.borrow_mut().clear();
        self.cancel_staged(cx);
        self.reply = None;
        self.editing = None;
        self.screen_gen += 1;
        self.refresh_list(true, true, cx);
        self.read_topic(chat);
        if let Some((_, _, msg)) = jump {
            self.jump_to(msg, cx);
        }
    }

    /// Убирает из памяти показанное в чате: дальше там будет другое.
    fn forget_history(&mut self, chat: i64) {
        self.msgs.remove(&chat);
        self.ready.remove(&chat);
        self.detached.remove(&chat);
        self.exhausted.remove(&chat);
        self.loaded.remove(&chat);
        // Иначе несколько пришедших следом сообщений записались бы в кэш как весь чат.
        self.synced.remove(&chat);
    }

    /// Закрывает обсуждение, не выбирая другой чат. Ждущий ответа запрос тоже отменяется.
    pub(super) fn drop_comments(&mut self) {
        self.comments.pending = None;
        self.comments.jump = None;
        if let Some(thread) = self.comments.thread.take() {
            self.forget_history(thread.chat);
            self.outside.remove(&thread.chat);
        }
    }

    /// Назад в канал, к тому посту, под которым были.
    pub(super) fn back_to_channel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.comments.thread.clone() else { return };
        self.keep_draft(cx);
        self.drop_comments();
        // Иначе набранное в комментариях сохранилось бы ещё и черновиком самой группы.
        self.selected = None;
        // Пост прочитан: точка под ним гаснет сразу, не дожидаясь свежей ленты.
        if let Some(r) = self.msgs.get_mut(&thread.channel).and_then(|l| l.iter_mut().find(|m| m.id == thread.post)).and_then(|m| m.replies.as_mut()) {
            r.unread = false;
        }
        self.open_chat(thread.channel, window, cx);
        if self.msgs.get(&thread.channel).is_some_and(|l| l.iter().any(|m| m.id == thread.post)) {
            self.jump_to(thread.post, cx);
        }
    }

    /// Освежает открытое обсуждение.
    pub(super) fn reload_comments(&mut self, chat: i64) -> bool {
        let Some(thread) = self.comments.in_chat(chat) else { return false };
        let (channel, post) = (thread.channel, thread.post);
        self.comments.pending = Some((channel, post));
        let _ = self.tg.cmds.send(Cmd::Comments(Request::Open { channel, post, upto: 0 }));
        true
    }

    pub(super) fn older_comments(&mut self, chat: i64) {
        let Some(thread) = self.comments.in_chat(chat) else { return };
        let Some(before_id) = self.msgs.get(&chat).and_then(|l| thread.first_comment(l)) else { return };
        if self.older_pending == Some((chat, before_id)) || self.exhausted.contains(&chat) {
            return;
        }
        let root = thread.root();
        self.older_pending = Some((chat, before_id));
        let _ = self.tg.cmds.send(Cmd::Comments(Request::Older { chat, root, before_id }));
    }

    /// Убирает цитату самого поста у комментария, если он из открытой ветки.
    pub(super) fn tidy_comment(&self, m: &mut Msg) {
        if let Some(thread) = self.comments.in_chat(m.chat_id) {
            thread.tidy(m);
        }
    }

    /// Название и подпись шапки открытого обсуждения.
    pub(super) fn comments_title(&self, chat: i64) -> Option<(i64, String, String)> {
        let channel = self.comments.in_chat(chat)?.channel;
        let name = self.chats.iter().find(|c| c.id == channel).map(|c| crate::privacy::chat_name(crate::privacy::on(), c)).unwrap_or_default();
        Some((channel, tr("Комментарии", "Comments").into(), name))
    }

    /// Esc в обсуждении ведёт назад в канал, когда отменять в нём больше нечего.
    pub(super) fn comments_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let busy = self.info_open || self.reply.is_some() || self.emoji_open || self.covered_by_window();
        if busy || self.comments.root_for(self.selected).is_none() {
            return false;
        }
        self.back_to_channel(window, cx);
        true
    }

    pub(super) fn comments_back(&self, chat: i64, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.comments.on(chat).then(|| {
            self.pill("to-channel", tr("← К каналу", "← To the channel"), cx, move |this, window, cx| this.back_to_channel(window, cx))
                .into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::State;
    use crate::comments::Thread;

    #[test]
    fn replies_go_into_the_thread_only_from_its_own_chat() {
        let s = State { pending: None, jump: None, thread: Thread::new(-100, 7, -200, vec![11]) };
        assert_eq!(s.root_for(Some(-200)), Some(11));
        assert_eq!(s.root_for(Some(-100)), None, "в канале ветки нет");
        assert_eq!(s.root_for(Some(-300)), None, "в чужом чате тоже");
        assert_eq!(s.root_for(None), None);
        assert_eq!(State::default().root_for(Some(-200)), None, "комментарии закрыты");
    }

    #[test]
    fn a_late_answer_does_not_move_the_user() {
        let mut s = State { pending: Some((-100, 7)), jump: None, thread: None };
        assert!(s.accepts(Some(-100), -100, 7));
        assert!(!s.accepts(Some(-300), -100, 7), "пользователь уже в другом чате");
        assert!(!s.accepts(None, -100, 7));
        assert!(!s.accepts(Some(-100), -100, 8), "ждём уже другой пост");
        s.pending = None;
        assert!(!s.accepts(Some(-100), -100, 7));
        // Освежение открытого обсуждения: выбрана сама группа.
        s = State { pending: Some((-100, 7)), jump: None, thread: Thread::new(-100, 7, -200, vec![11]) };
        assert!(s.accepts(Some(-200), -100, 7));
        assert!(s.on(-200) && !s.on(-100), "канал обсуждением не считается");
    }
}
