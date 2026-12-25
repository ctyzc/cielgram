//! Непрочитанное: черта в переписке, отметка «прочитано» по тому, что было на экране,
//! и круглая кнопка вниз со счётчиком.

use std::collections::HashMap;

use gpui_kit::{assets::IconName, component::Icon};

use super::*;

#[derive(Default)]
pub(super) struct Reading {
    /// Докуда прочитаны входящие в каждом чате.
    marks: HashMap<i64, i32>,
    /// Чат и сообщение, над которым стоит черта «Непрочитанные».
    pub(super) line: Option<(i64, i32)>,
    /// Открыли чат с непрочитанным: чат и их число. Ждём свежую историю.
    want: Option<(i64, i32)>,
    /// Чат, где ещё ждём окно переписки: на экране пока не то место, читать его рано.
    held: Option<i64>,
    /// Уже запрошенное продолжение.
    newer: Option<(i64, i32)>,
    /// Отметки, которые ждут отправки.
    queued: HashMap<i64, i32>,
}

impl Reading {
    pub(super) fn marks(&mut self, list: Vec<(i64, i32)>) {
        for (chat, id) in list {
            self.advance(chat, id);
        }
    }

    pub(super) fn mark(&self, chat: i64) -> i32 {
        self.marks.get(&chat).copied().unwrap_or(0)
    }

    /// Отметка с сервера: прочитали на другом устройстве.
    pub(super) fn server(&mut self, chat: i64, unread: i32, max: i32) {
        if max > 0 {
            self.advance(chat, max);
        }
        if unread == 0 && self.want.is_some_and(|(c, _)| c == chat) {
            self.want = None;
        }
    }

    /// Попросили другое место переписки: до ответа то, что на экране, прочитанным не считается.
    pub(super) fn hold(&mut self, chat: i64) {
        self.held = Some(chat);
    }

    pub(super) fn release(&mut self, chat: i64) {
        if self.held == Some(chat) {
            self.held = None;
        }
    }

    fn held(&self, chat: i64) -> bool {
        self.held == Some(chat)
    }

    fn advance(&mut self, chat: i64, id: i32) -> bool {
        let mark = self.marks.entry(chat).or_insert(0);
        let further = id > *mark;
        if further {
            *mark = id;
        }
        further
    }
}

/// Отметка, если сервер её не прислал: перед последними `unread` входящими.
fn guess_mark(msgs: &[Msg], unread: i32) -> i32 {
    let mut left = unread;
    for m in msgs.iter().rev() {
        if !m.outgoing {
            if left == 0 {
                return m.id;
            }
            left -= 1;
        }
    }
    0
}

/// Первое непрочитанное входящее.
fn first_unread(msgs: &[Msg], mark: i32) -> Option<usize> {
    msgs.iter().position(|m| !m.outgoing && m.id > mark)
}

/// Сколько остаётся непрочитанных, когда отметка дошла до `id`. `newest` — что дошли до конца.
fn left(unread: i32, msgs: &[Msg], mark: i32, id: i32, newest: bool) -> i32 {
    if newest {
        return 0;
    }
    let read = msgs.iter().filter(|m| !m.outgoing && m.id > mark && m.id <= id).count();
    unread.saturating_sub(read as i32).max(0)
}

/// Черта над первым непрочитанным.
pub(super) fn line() -> Div {
    div().w_full().px_3().py_1().child(
        div().h(px(20.)).w_full().flex().items_center().justify_center().rounded(px(7.)).bg(c(theme::IN_BG)).text_size(theme::text(12.)).text_color(c(theme::SUB))
            .child(tr("Непрочитанные сообщения", "Unread messages")),
    )
}

/// Следит, побывала ли строка на экране: видеть надо её низ, а окно должно быть активным.
pub(super) fn watch(row: AnyElement, chat: i64, id: i32, this: WeakEntity<Cielgram>) -> AnyElement {
    let probe = canvas(
        move |bounds, window, _| {
            let view = window.content_mask().bounds;
            if bounds.bottom() <= view.bottom() + px(8.) && bounds.bottom() > view.top() + px(8.) {
                let this = this.clone();
                window.on_next_frame(move |_, cx| {
                    this.update(cx, |this, cx| this.saw(chat, id, cx)).ok();
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div().relative().w_full().child(row).child(probe).into_any_element()
}

/// Демо-окно открывается без фокуса: для проверки непрочитанного он не нужен.
fn looking() -> bool {
    window_focused() || crate::tg::demo_unread()
}

impl Cielgram {
    /// Открывают чат: запоминаем, что в нём не прочитано.
    pub(super) fn want_unread(&mut self, chat: i64) {
        self.reading.line = None;
        self.reading.newer = None;
        self.reading.held = None;
        let jumping = self.jump_after.is_some_and(|(c, _)| c == chat);
        let unread = self.chats.iter().find(|c| c.id == chat).map_or(0, |c| c.unread);
        self.reading.want = (unread > 0 && !jumping && !self.threaded(chat)).then_some((chat, unread));
    }

    /// Пришло, пока окно было не на виду: черта встаёт над первым таким сообщением.
    pub(super) fn note_unread(&mut self, chat: i64, id: i32) {
        let first = self.chats.iter().any(|c| c.id == chat && c.unread <= 1);
        if self.selected == Some(chat) && !self.threaded(chat) && !looking() && first {
            self.reading.line = Some((chat, id));
        }
    }

    /// Пришла свежая история открытого чата: ставим черту и встаём на неё.
    pub(super) fn show_unread(&mut self, chat: i64, cx: &mut Context<Self>) {
        let Some((_, unread)) = self.reading.want.filter(|(c, _)| *c == chat) else { return };
        self.reading.want = None;
        let Some(msgs) = self.msgs.get(&chat) else { return };
        let mut mark = self.reading.mark(chat);
        if mark == 0 {
            mark = guess_mark(msgs, unread);
            self.reading.advance(chat, mark);
        }
        // Начало непрочитанного старше загруженного: берём окно вокруг отметки.
        if mark > 0 && msgs.len() >= crate::tg::PAGE && msgs.first().is_some_and(|m| m.id > mark) {
            // Пока идёт ответ, видны последние сообщения: без этого всё непрочитанное отметилось бы.
            self.reading.hold(chat);
            let _ = self.tg.cmds.send(Cmd::Unread { chat, mark });
            return;
        }
        self.stand_on_line(chat, mark, cx);
    }

    fn stand_on_line(&mut self, chat: i64, mark: i32, cx: &mut Context<Self>) {
        let Some(msgs) = self.msgs.get(&chat) else { return };
        let Some(ix) = first_unread(msgs, mark) else { return };
        let id = msgs[ix].id;
        // Альбом начинается с первой своей строки, черта стоит над ней.
        let start = album::group_of(msgs, ix).map_or(ix, |r| r.start);
        self.reading.line = Some((chat, msgs[start].id.min(id)));
        self.refresh_list(false, false, cx);
        let at = self.shown.borrow().iter().position(|m| m.id == id);
        if let Some(at) = at {
            self.scroller.update(cx, |s, cx| {
                s.scroll_to_item(at, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn on_unread_at(&mut self, chat: i64, msgs: Vec<Msg>, mark: i32, end: bool, cx: &mut Context<Self>) {
        self.reading.release(chat);
        // Опоздавший ответ не подменяет открытые с тех пор комментарии всей группой.
        if self.selected != Some(chat) || msgs.is_empty() || self.threaded(chat) {
            return;
        }
        self.msgs.insert(chat, msgs);
        self.restore(chat, false);
        self.loaded.insert(chat);
        self.ready.insert(chat);
        self.exhausted.remove(&chat);
        self.older_pending = None;
        if end {
            self.detached.remove(&chat);
        } else {
            self.detached.insert(chat);
        }
        self.apply_read(chat);
        self.refresh_list(false, true, cx);
        self.stand_on_line(chat, mark, cx);
    }

    /// Долистали до конца куска: просим продолжение.
    pub(super) fn load_newer(&mut self) {
        let Some(chat) = self.selected else { return };
        if !self.detached.contains(&chat) || !self.ready.contains(&chat) || self.threaded(chat) {
            return;
        }
        let Some(after) = self.msgs.get(&chat).and_then(|l| l.last()).map(|m| m.id) else { return };
        if crate::migrated::is_old(after) || self.reading.newer == Some((chat, after)) {
            return;
        }
        self.reading.newer = Some((chat, after));
        let _ = self.tg.cmds.send(Cmd::Newer { chat, after });
    }

    pub(super) fn on_newer(&mut self, chat: i64, after: i32, msgs: Vec<Msg>, end: bool, cx: &mut Context<Self>) {
        if self.reading.newer != Some((chat, after)) || !self.detached.contains(&chat) || self.threaded(chat) {
            return;
        }
        self.reading.newer = None;
        let Some(list) = self.msgs.get_mut(&chat).filter(|l| l.last().is_some_and(|m| m.id == after)) else { return };
        list.extend(msgs);
        if end {
            self.detached.remove(&chat);
            self.synced.insert(chat);
        }
        self.restore(chat, end);
        self.apply_read(chat);
        self.remember(chat);
        if self.selected == Some(chat) {
            // Место чтения остаётся: новое добавляется снизу, а не тянет за собой.
            let top = self.scroller.read(cx).logical_scroll_top();
            self.show_fresh(cx);
            self.scroller.update(cx, |s, cx| {
                s.scroll_to_offset(top, cx);
            });
        }
        cx.notify();
    }

    /// Поверх переписки что-то открыто: то, что под ним, не прочитано.
    fn under_something(&self) -> bool {
        self.covered || self.covered_by_window() || self.photo_viewer.is_some() || self.stories.open()
    }

    /// Входящее `id` было на экране.
    pub(super) fn saw(&mut self, chat: i64, id: i32, cx: &mut Context<Self>) {
        let mark = self.reading.mark(chat);
        if self.selected != Some(chat) || id <= mark || !looking() || self.threaded(chat) || self.under_something() || self.settings_open || self.info_open {
            return;
        }
        // Пока не нашли, откуда читать, отметку не двигаем: иначе черта пропадёт. То же, пока
        // не пришло место, куда переходим: перед ним на экране мелькают самые новые.
        if self.reading.want.is_some_and(|(c, _)| c == chat) || self.reading.held(chat) || self.jump_after.is_some_and(|(c, _)| c == chat) {
            return;
        }
        self.reading.advance(chat, id);
        let detached = self.detached.contains(&chat);
        if let (Some(msgs), Some(ch)) = (self.msgs.get(&chat), self.chats.iter_mut().find(|c| c.id == chat)) {
            let newest = !detached && msgs.iter().rev().find(|m| !m.outgoing).is_some_and(|m| m.id <= id);
            ch.unread = left(ch.unread, msgs, mark, id, newest);
        }
        // Значок @ и число в трее идут за отметкой: дочитали — упоминания увидены.
        if self.chats.iter().any(|c| c.id == chat && c.unread == 0) {
            self.see_mentions(chat, false);
        }
        crate::tray::badge(crate::badges::total(&self.chats, &self.mentions));
        // Строки на экране отмечаются разом: одна отправка на всю прокрутку за полсекунды.
        let idle = self.reading.queued.is_empty();
        self.reading.queued.insert(chat, id);
        if idle {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                this.update(cx, |this, _| this.flush_read()).ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Отправляет накопленные отметки прочтения.
    pub(super) fn flush_read(&mut self) {
        for (chat, max_id) in self.reading.queued.drain() {
            let _ = self.tg.cmds.send(Cmd::ReadUpTo { chat, max_id });
        }
    }

    /// Лента с круглой кнопкой вниз, когда внизу что-то осталось.
    pub(super) fn with_down_button(&self, chat: i64, list: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let away = self.detached.contains(&chat) || self.scroller.read(cx).is_scrolled_up();
        let unread = self.chats.iter().find(|c| c.id == chat && !self.comments.on(chat)).map_or(0, |c| c.unread);
        let button = motion::Fade::new("to-bottom-shown", away, {
            let click = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                if this.detached.contains(&chat) {
                    this.back_to_latest(chat, cx);
                } else {
                    this.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
                }
                cx.notify();
            });
            move |shown| mac::capsule()
                .id("to-bottom")
                .absolute()
                .right(px(16.))
                .bottom(px(10. - (1. - shown) * 12.))
                .opacity(shown.clamp(0., 1.))
                .size(px(theme::CAPSULE))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .occlude()
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .on_click(move |event, window, cx| click(event, window, cx))
                .child(Icon::new(IconName::ArrowDown).size_5())
                .children((unread > 0).then(|| {
                    div()
                        .absolute()
                        .top(px(-8.))
                        .right(px(-4.))
                        .min_w(px(20.))
                        .h(px(20.))
                        .px_1()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(c(theme::FG))
                        .text_color(c(theme::PANEL))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(unread.to_string())
                }))
                .into_any_element()
        });
        div().relative().size_full().child(list).child(button).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Reading, first_unread, guess_mark, left};
    use crate::model::Msg;

    fn msgs() -> Vec<Msg> {
        (1..=10).map(|i| Msg { outgoing: i % 3 == 0, ..Msg::blank(i) }).collect()
    }

    #[test]
    fn the_line_stands_before_the_first_unread_incoming() {
        // Входящие: 1 2 4 5 7 8 10. Три последних — 7, 8 и 10.
        assert_eq!(guess_mark(&msgs(), 3), 5);
        assert_eq!(first_unread(&msgs(), 5), Some(6));
        assert_eq!(guess_mark(&msgs(), 20), 0);
        assert_eq!(first_unread(&msgs(), 10), None);
    }

    #[test]
    fn the_counter_drops_by_what_was_on_screen() {
        assert_eq!(left(30, &msgs(), 5, 8, false), 28);
        assert_eq!(left(1, &msgs(), 5, 8, false), 0);
        assert_eq!(left(30, &msgs(), 5, 10, true), 0);
    }

    #[test]
    fn nothing_is_read_while_another_place_is_awaited() {
        let mut r = Reading::default();
        r.hold(1);
        assert!(r.held(1) && !r.held(2));
        r.release(2);
        assert!(r.held(1), "ответ про другой чат не отпускает");
        r.release(1);
        assert!(!r.held(1));
    }

    #[test]
    fn the_mark_only_moves_forward() {
        let mut r = Reading::default();
        r.marks(vec![(1, 7)]);
        assert!(!r.advance(1, 5));
        r.server(1, 0, 9);
        assert_eq!(r.mark(1), 9);
    }
}
