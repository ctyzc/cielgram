//! Группы с темами: список тем вместо общей ленты и открытая тема внутри чата.

use crate::lang::tr;
use std::collections::HashMap;

use gpui_kit::*;

use super::{Cielgram, short};
use crate::model::{Cmd, Msg, Topic, in_topic};
use crate::privacy;
use crate::theme::{self, c};

/// Название темы на экране.
fn topic_name(hide: bool, t: &Topic) -> String {
    if hide { tf!("Тема {}", "Topic {}", t.id) } else { t.title.clone() }
}

#[derive(Default)]
pub(super) struct Forum {
    /// Открытая тема: чат и номер темы.
    open: Option<(i64, i32)>,
    topics: HashMap<i64, Vec<Topic>>,
    /// Недописанный текст по темам.
    pub(super) drafts: HashMap<(i64, i32), String>,
    /// Из какой темы ушла отправка: по чату и тому, на что она отвечала.
    pub(super) sent: HashMap<(i64, Option<i32>), i32>,
}

impl Cielgram {
    pub(super) fn is_forum(&self, chat: i64) -> bool {
        self.chats.iter().any(|c| c.id == chat && c.forum)
    }

    pub(super) fn open_topic(&self, chat: i64) -> Option<i32> {
        if let Some(thread) = self.comments.in_chat(chat) {
            return Some(thread.root());
        }
        self.forum.open.filter(|(c, _)| *c == chat).map(|(_, t)| t)
    }

    /// В ленте чата не вся переписка, а одна её ветка: тема форума или комментарии к посту.
    pub(super) fn threaded(&self, chat: i64) -> bool {
        self.is_forum(chat) || self.comments.on(chat)
    }

    /// Вместо ленты показывается список тем.
    pub(super) fn shows_topics(&self, chat: i64) -> bool {
        self.is_forum(chat) && self.open_topic(chat).is_none()
    }

    /// Виден ли сейчас чату этот пришедший или найденный текст: в форуме — только своя тема.
    pub(super) fn topic_shows(&self, m: &Msg) -> bool {
        if let Some(thread) = self.comments.in_chat(m.chat_id) {
            return thread.shows(m);
        }
        !self.is_forum(m.chat_id) || self.open_topic(m.chat_id).is_some_and(|t| in_topic(m.topic, t))
    }

    /// Первое сообщение открытой темы: ответ на него и кладёт сообщение в тему.
    pub(super) fn topic_root(&self) -> Option<i32> {
        if let Some(root) = self.comments.root_for(self.selected) {
            return Some(root);
        }
        let chat = self.selected.filter(|c| self.is_forum(*c))?;
        // Общая тема — это сам чат, отвечать там не на что.
        self.open_topic(chat).filter(|t| *t > 1)
    }

    /// На что отвечает отправляемое сообщение.
    pub(super) fn take_reply(&mut self) -> Option<i32> {
        let reply_to = self.reply.take().or_else(|| self.topic_root());
        if let Some(chat) = self.selected {
            match self.open_topic(chat) {
                Some(topic) => self.forum.sent.insert((chat, reply_to), topic),
                None => self.forum.sent.remove(&(chat, reply_to)),
            };
        }
        reply_to
    }

    /// Не ушло, а открыта уже другая тема: текст возвращается в черновик своей темы,
    /// иначе его отправили бы не туда. `true` — в поле ввода класть не надо.
    pub(super) fn failed_elsewhere(&mut self, chat: i64, text: &str, reply_to: Option<i32>, edit: Option<i32>) -> bool {
        if !self.threaded(chat) && !self.forum.sent.contains_key(&(chat, reply_to)) {
            return false;
        }
        if let Some(id) = edit {
            // Правку возвращаем, только пока изменяемое сообщение на экране.
            return !self.msgs.get(&chat).is_some_and(|l| l.iter().any(|m| m.id == id));
        }
        let from = self.forum.sent.get(&(chat, reply_to)).copied();
        if from.is_some() && from == self.open_topic(chat) && self.selected == Some(chat) {
            return false;
        }
        // Писали в саму группу, а сейчас в ней открыты комментарии: текст ждёт в черновике группы.
        if from.is_none() && !self.is_forum(chat) {
            let typed = self.drafts.get(chat);
            let back = if typed.is_empty() { text.to_string() } else { format!("{text} {typed}") };
            self.drafts.save(chat, &back);
        }
        if let Some(topic) = from {
            let draft = self.forum.drafts.entry((chat, topic)).or_default();
            *draft = if draft.is_empty() { text.to_string() } else { format!("{text} {draft}") };
        }
        true
    }

    /// Заново запрашивает то, что сейчас открыто в чате.
    pub(super) fn reload(&mut self, chat: i64) {
        if self.reload_comments(chat) {
            return;
        }
        let cmd = match self.open_topic(chat) {
            Some(topic) if self.is_forum(chat) => Cmd::OpenTopic { chat, topic },
            _ if self.is_forum(chat) => Cmd::Topics { chat },
            _ => Cmd::OpenChat(chat),
        };
        let _ = self.tg.cmds.send(cmd);
    }

    /// Запоминает недописанное перед уходом из чата или темы.
    pub(super) fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        // В поле текст изменяемого сообщения: черновик уже убран на хранение в `begin_edit`.
        if self.editing.is_some() {
            return;
        }
        let text = self.compose.read(cx).value().to_string();
        match self.open_topic(chat) {
            Some(topic) if text.trim().is_empty() => {
                self.forum.drafts.remove(&(chat, topic));
            }
            Some(topic) => {
                self.forum.drafts.insert((chat, topic), text);
            }
            // В списке тем поля ввода нет, сохранять нечего.
            None if self.is_forum(chat) => {}
            None => {
                self.drafts.save(chat, &text);
                self.sync_draft(chat, &text);
            }
        }
    }

    pub(super) fn drop_thread_draft(&mut self, chat: i64, topic: i32) {
        self.forum.drafts.remove(&(chat, topic));
    }

    pub(super) fn thread_draft(&self, chat: i64, topic: i32) -> String {
        self.forum.drafts.get(&(chat, topic)).cloned().unwrap_or_default()
    }

    /// Текст сообщения занимает поле ввода, набранное до этого не теряется.
    pub(super) fn begin_edit(&mut self, id: i32, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_draft(cx);
        self.editing = Some(id);
        self.compose.update(cx, |s, cx| s.set_value(text, window, cx));
    }

    /// Правка брошена или отправлена: в поле возвращается черновик. `false` — правки не было.
    pub(super) fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editing.take().is_none() {
            return false;
        }
        let draft = match self.selected {
            Some(chat) => match self.open_topic(chat) {
                Some(topic) => self.thread_draft(chat, topic),
                None => self.drafts.get(chat).to_string(),
            },
            None => String::new(),
        };
        self.compose.update(cx, |s, cx| s.set_value(draft, window, cx));
        true
    }

    pub(super) fn sync_draft(&mut self, chat: i64, text: &str) {
        if let Some(text) = self.drafts.push(chat, text) {
            let _ = self.tg.cmds.send(Cmd::SaveDraft { chat, text });
        }
    }

    /// Набор остановился: недописанное уходит в Telegram, даже если из чата не выходили.
    pub(super) fn draft_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        // Набранное в теме или комментариях — не черновик всего чата.
        if self.editing.is_some() || self.threaded(chat) {
            return;
        }
        let typed = self.compose.read(cx).value().to_string();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            this.update(cx, |this, cx| {
                if this.selected == Some(chat) && this.editing.is_none() && !this.threaded(chat) && *this.compose.read(cx).value() == *typed {
                    this.drafts.save(chat, &typed);
                    this.sync_draft(chat, &typed);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Чат открыт заново: тема не выбрана, комментарии закрыты.
    pub(super) fn leave_topic(&mut self) {
        self.drop_comments();
        self.forum.open = None;
    }

    fn clear_pane(&mut self, chat: i64, cx: &mut Context<Self>) {
        self.msgs.remove(&chat);
        self.ready.remove(&chat);
        self.detached.remove(&chat);
        self.exhausted.remove(&chat);
        self.older_pending = None;
        self.search_open = false;
        self.results = None;
        self.picked.set(None);
        self.reply = None;
        self.editing = None;
        self.cancel_staged(cx);
        self.screen_gen += 1;
        self.refresh_list(true, true, cx);
    }

    fn enter_topic(&mut self, chat: i64, topic: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.forum.open = Some((chat, topic));
        self.clear_pane(chat, cx);
        let draft = self.forum.drafts.get(&(chat, topic)).cloned().unwrap_or_default();
        self.compose.update(cx, |s, cx| s.set_value(draft, window, cx));
        if let Some(t) = self.forum.topics.get(&chat).and_then(|l| l.iter().find(|t| t.id == topic)) {
            self.read_out.insert(chat, t.read_outbox);
        }
        self.count_read(chat, topic);
        self.reload(chat);
        cx.notify();
    }

    /// Переход к сообщению темы из общих медиа: сразу в нужное место, без загрузки конца темы.
    pub(super) fn jump_to_topic(&mut self, chat: i64, topic: i32, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let topic = topic.max(1);
        if self.open_topic(chat) == Some(topic) {
            self.jump_to(id, cx);
            return;
        }
        self.keep_draft(cx);
        self.forum.open = Some((chat, topic));
        self.clear_pane(chat, cx);
        let draft = self.forum.drafts.get(&(chat, topic)).cloned().unwrap_or_default();
        self.compose.update(cx, |s, cx| s.set_value(draft, window, cx));
        let _ = self.tg.cmds.send(Cmd::Jump { chat, id });
        cx.notify();
    }

    fn back_to_topics(&mut self, chat: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_draft(cx);
        self.forum.open = None;
        self.clear_pane(chat, cx);
        self.compose.update(cx, |s, cx| s.set_value("", window, cx));
        // Список перечитывается: счётчики и последние сообщения могли измениться.
        self.reload(chat);
        cx.notify();
    }

    /// Снимает счётчик темы и вычитает его из счётчика чата. Возвращает, было ли что снимать.
    fn count_read(&mut self, chat: i64, topic: i32) -> bool {
        let Some(t) = self.forum.topics.get_mut(&chat).and_then(|l| l.iter_mut().find(|t| t.id == topic)) else {
            return false;
        };
        let n = std::mem::take(&mut t.unread);
        if let Some(ch) = self.chats.iter_mut().find(|c| c.id == chat) {
            ch.unread = (ch.unread - n).max(0);
        }
        n > 0
    }

    /// Открытую тему увидели.
    pub(super) fn read_topic(&mut self, chat: i64) {
        let Some(topic) = self.open_topic(chat) else { return };
        self.count_read(chat, topic);
        if let Some(max_id) = self.msgs.get(&chat).and_then(|l| l.last()).map(|m| m.id) {
            let _ = self.tg.cmds.send(Cmd::ReadTopic { chat, topic, max_id });
        }
    }

    /// Пришло новое сообщение в форуме, а его тема не открыта.
    pub(super) fn count_new(&mut self, m: &Msg) {
        let topic = m.topic.max(1);
        if let Some(t) = self.forum.topics.get_mut(&m.chat_id).and_then(|l| l.iter_mut().find(|t| in_topic(topic, t.id))) {
            t.last_text = crate::tg::preview_text(m);
            t.unread += i32::from(!m.outgoing);
        }
    }

    pub(super) fn set_topics(&mut self, chat: i64, list: Vec<Topic>) {
        self.forum.topics.insert(chat, list);
    }

    /// Кнопка «назад к темам» в шапке открытой темы.
    pub(super) fn topic_back(&self, chat: i64, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.comments.on(chat) {
            return self.comments_back(chat, cx);
        }
        (self.is_forum(chat) && self.open_topic(chat).is_some()).then(|| {
            self.pill("to-topics", tr("← Темы", "← Topics"), cx, move |this, window, cx| this.back_to_topics(chat, window, cx))
                .into_any_element()
        })
    }

    /// Заголовок чата, в открытой теме — вместе с её названием.
    pub(super) fn topic_title(&self, chat: i64, name: &str) -> String {
        let topic = self
            .open_topic(chat)
            .and_then(|id| self.forum.topics.get(&chat)?.iter().find(|t| t.id == id));
        match topic {
            Some(t) => format!("{name} › {}", topic_name(privacy::on(), t)),
            None => name.to_string(),
        }
    }

    pub(super) fn topics_pane(&mut self, chat: i64, cx: &mut Context<Self>) -> Div {
        let name = self.chats.iter().find(|c| c.id == chat).map(|c| privacy::chat_name(privacy::on(), c)).unwrap_or_default();
        let header = self.chat_header(chat, &name, cx);
        let hint = |t: &str| div().p_4().text_color(c(theme::SUB)).child(t.to_string()).into_any_element();
        let rows: Vec<AnyElement> = match self.forum.topics.get(&chat) {
            None => vec![hint(tr("Загружаю темы…", "Loading topics…"))],
            Some(list) if list.is_empty() => vec![hint(tr("Тем пока нет", "No topics yet"))],
            Some(list) => list.iter().map(|t| self.topic_row(chat, t, cx)).collect(),
        };
        div()
            .flex_1()
            .min_w_0()
            .relative()
            .flex()
            .flex_col()
            .child(header)
            .child(div().id("topics").flex_1().min_h_0().overflow_y_scroll().children(rows))
            .children(self.error.clone().map(|e| div().px_4().py_2().text_sm().text_color(c(theme::RED)).child(e)))
    }

    fn topic_row(&self, chat: i64, t: &Topic, cx: &mut Context<Self>) -> AnyElement {
        let id = t.id;
        // Режим стримера и фильтры действуют и на список тем.
        let title = topic_name(privacy::on(), t);
        let last = if privacy::on() {
            privacy::preview(true, String::new())
        } else if self.filters.list.borrow().matches(chat, &t.last_text) {
            tr("Скрыто фильтром", "Hidden by a filter").to_string()
        } else {
            short(&t.last_text, 90)
        };
        let mark = |icon| super::mac::icon(icon, 12., theme::DIALOG_TEXT);
        let title = div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().min_w_0().truncate().text_color(c(theme::FG)).child(title))
            .children(t.pinned.then(|| mark(gpui_kit::assets::IconName::Pin)))
            .children(t.closed.then(|| mark(gpui_kit::assets::IconName::Lock)));
        div()
            .id(("topic", id as usize))
            .mx_3()
            .mb_1()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(theme::R_BOX))
            .cursor_pointer()
            .hover(|s| s.bg(c(theme::DIALOG_OVER)))
            .on_click(cx.listener(move |this, _, window, cx| this.enter_topic(chat, id, window, cx)))
            .child(div().size(px(12.)).flex_none().rounded_full().bg(c(t.color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .child(div().truncate().text_sm().text_color(c(theme::DIALOG_TEXT)).child(last)),
            )
            .children((t.unread > 0).then(|| {
                div()
                    .flex_none()
                    .px_2()
                    .rounded_full()
                    .bg(c(theme::out_bg()))
                    .text_color(c(theme::out_fg()))
                    .text_xs()
                    .child(t.unread.to_string())
            }))
            .into_any_element()
    }
}
