//! Чат «Ответы» в окне: название группы в цитате и кнопка «Посмотреть в чате».

use std::collections::{HashMap, HashSet};

use gpui_kit::{assets::IconName, *};

use super::Cielgram;
use crate::lang::tr;
use crate::model::{Cmd, Msg};
use crate::replies::{CHAT, Reply, Request, Source};
use crate::theme::{self, c};

#[derive(Default)]
pub(super) struct State {
    pub(super) sources: HashMap<i32, Source>,
    /// Уже спрошенные: пока ответ идёт, второй раз не спрашиваем.
    asked: HashSet<i32>,
}

/// Кнопка под сообщением.
pub(super) fn bar(id: i32, weak: &WeakEntity<Cielgram>) -> AnyElement {
    let weak = weak.clone();
    div()
        .id(("view-in-chat", id as usize))
        .mt(px(2.))
        .px_3()
        .py(px(5.))
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(theme::R_BUTTON))
        .bg(c(theme::IN_BG))
        .text_sm()
        .text_color(c(theme::DIALOG_TEXT))
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_OVER)))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            weak.update(cx, |this, cx| this.view_in_chat(id, cx)).ok();
        })
        .child(super::mac::icon(IconName::MessageCircle, 16., theme::DIALOG_TEXT))
        .child(div().flex_1().child(tr("Посмотреть в чате", "View in chat")))
        .child(super::mac::icon(IconName::ChevronRight, 14., theme::DIALOG_TEXT))
        .into_any_element()
}

impl Cielgram {
    /// Спрашивает про сообщения «Ответов», о которых ещё ничего не известно.
    pub(super) fn want_sources(&mut self, list: &[Msg]) {
        if self.selected != Some(CHAT) {
            return;
        }
        let replies = &mut self.replies;
        let ids: Vec<i32> = list.iter().map(|m| m.id).filter(|id| *id > 0 && !replies.sources.contains_key(id) && replies.asked.insert(*id)).collect();
        if !ids.is_empty() {
            let _ = self.tg.cmds.send(Cmd::Replies(Request::Sources { ids }));
        }
    }

    /// Чат открыли заново: то, что не загрузилось, спросим ещё раз.
    pub(super) fn retry_sources(&mut self) {
        self.replies.asked.clear();
    }

    pub(super) fn view_in_chat(&mut self, id: i32, cx: &mut Context<Self>) {
        self.asked = Some(self.selected);
        self.error = None;
        let _ = self.tg.cmds.send(Cmd::Replies(Request::View { id }));
        cx.notify();
    }

    pub(super) fn replies_event(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Sources(list) => {
                self.replies.sources.extend(list);
                if self.selected == Some(CHAT) {
                    // Цитата стала выше: строки надо перемерить.
                    self.scroller.update(cx, |s, cx| s.remeasure(cx));
                }
            }
            Reply::Open { found, msg, topic, post } => {
                // Комментарий открывается под постом канала, остальное — в самой группе.
                let (found, post) = match post {
                    Some((channel, post)) => (channel, Some(post)),
                    None => (found, None),
                };
                let id = found.chat.id;
                self.add_found(*found);
                // Ответ мог опоздать: пока его ждали, ушли в другой чат или открыли окно.
                let busy = self.covered || self.covered_by_window() || self.photo_viewer.is_some() || self.stories.open() || self.voice.is_some();
                if !super::find::answer_wanted(self.asked.take(), self.selected, busy) {
                    return;
                }
                self.contacts_open = false;
                if let Some(post) = post {
                    self.open_chat(id, window, cx);
                    self.open_comment(id, post, msg, window, cx);
                } else if self.is_forum(id) {
                    self.open_chat(id, window, cx);
                    self.jump_to_topic(id, topic, msg, window, cx);
                } else {
                    let already = self.selected == Some(id) && self.synced.contains(&id);
                    self.jump_after = Some((id, msg));
                    self.open_chat(id, window, cx);
                    // Переписка уже свежая: новая история не придёт, переходим сразу.
                    if already {
                        self.finish_jump(id, cx);
                    }
                }
            }
        }
        cx.notify();
    }
}
