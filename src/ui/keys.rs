//! Клавиши, как в Telegram Desktop: поиск, соседний чат, папки, «Избранное», правка и ответ стрелками.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shortcut {
    Search,
    NextChat,
    PrevChat,
    Saved,
    Archive,
    /// 0 — «Все чаты».
    Folder(usize),
    EditLast,
    ReplyUp,
    ReplyDown,
}

pub(super) fn shortcut(key: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Shortcut> {
    use Shortcut::*;
    Some(match (key, ctrl, alt, shift) {
        ("f", true, false, false) => Search,
        ("tab", true, false, false) | ("pagedown", true, false, false) | ("down", false, true, false) => NextChat,
        ("tab", true, false, true) | ("pageup", true, false, false) | ("up", false, true, false) => PrevChat,
        ("0", true, false, false) => Saved,
        ("up", false, false, false) => EditLast,
        ("up", true, false, false) => ReplyUp,
        ("down", true, false, false) => ReplyDown,
        ("9", true, false, false) => Archive,
        (digit, true, false, false) => match digit.parse::<usize>() {
            Ok(n @ 1..=8) => Folder(n - 1),
            _ => return None,
        },
        _ => return None,
    })
}

/// Соседний чат в списке; если открытого там нет, с какого конца начинать.
pub(super) fn neighbour(ids: &[i64], open: Option<i64>, next: bool) -> Option<i64> {
    match open.and_then(|id| ids.iter().position(|x| *x == id)) {
        Some(at) if next => ids.get(at + 1).copied(),
        Some(at) => at.checked_sub(1).map(|i| ids[i]),
        None => ids.first().copied(),
    }
}

/// Следующее сообщение для ответа: вверх по переписке или вниз, с выходом из ответа за последним.
pub(super) fn reply_step(ids: &[i32], now: Option<i32>, up: bool) -> Option<i32> {
    match now.and_then(|id| ids.iter().position(|x| *x == id)) {
        Some(at) if up => Some(ids[at.saturating_sub(1)]),
        Some(at) => ids.get(at + 1).copied(),
        None if up => ids.last().copied(),
        None => None,
    }
}

impl Cielgram {
    /// Нажатие вне окон поверх переписки. Ничего не делает, если это не наша клавиша.
    pub(super) fn window_shortcut(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let m = &key.modifiers;
        let Some(action) = shortcut(&key.key, m.control, m.alt, m.shift) else { return };
        // `covered` знает и об окнах, которых нет в `covered_by_window`: ссылка, опрос, отложенные, вопрос бота.
        if !matches!(self.phase, Phase::Ready { .. }) || self.covered || self.covered_by_window() {
            return;
        }
        match action {
            Shortcut::Saved => {
                self.asked = Some(self.selected);
                let _ = self.tg.cmds.send(Cmd::OpenSaved);
            }
            Shortcut::Folder(n) if n <= self.folders.len() => {
                self.folder = n;
                self.contacts_open = false;
            }
            Shortcut::Folder(_) => return,
            Shortcut::Archive if self.chats.iter().any(|ch| ch.archived) => {
                self.contacts_open = false;
                self.open_archive(true, cx);
            }
            Shortcut::Archive => return,
            Shortcut::NextChat | Shortcut::PrevChat => {
                let q = self.search.read(cx).value().to_lowercase();
                // Пока открыты комментарии, в списке стоим на их канале, а не на группе обсуждения.
                let current = self.selected.map(|chat| self.comments.in_chat(chat).map_or(chat, |t| t.channel));
                let ids: Vec<i64> = listed_chats(&self.chats, &self.folders, self.folder, &q).iter().map(|ch| ch.id).collect();
                if let Some(id) = neighbour(&ids, current, action == Shortcut::NextChat) {
                    self.open_chat(id, window, cx);
                }
            }
            Shortcut::Search => {
                if self.selected.is_none_or(|chat| self.shows_topics(chat) || self.comments.on(chat)) || self.info_open {
                    return;
                }
                self.search_open = true;
                self.msg_search.update(cx, |s, cx| s.focus(window, cx));
            }
            Shortcut::EditLast | Shortcut::ReplyUp | Shortcut::ReplyDown => {
                // Только из пустого поля ввода: в набранном тексте стрелки двигают курсор.
                let field = self.compose.read(cx);
                let typing = field.focus_handle(cx).is_focused(window);
                if !typing || self.info_open || self.search_open || self.selecting() || (action == Shortcut::EditLast && !field.value().is_empty()) {
                    return;
                }
                if action == Shortcut::EditLast {
                    self.edit_last(window, cx);
                } else if self.editing.is_none() {
                    let ids: Vec<i32> = self.shown.borrow().iter().filter(|m| m.service.is_none() && !m.deleted && !crate::migrated::is_old(m.id)).map(|m| m.id).collect();
                    self.reply = reply_step(&ids, self.reply, action == Shortcut::ReplyUp);
                    if let Some(id) = self.reply {
                        self.jump_to(id, cx);
                    } else {
                        self.picked.set(None);
                    }
                }
            }
        }
        cx.notify();
    }

    fn edit_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.reply.is_some() {
            return;
        }
        // Переписка открыта не с конца: последнего своего здесь не видно, старое править не даём.
        if self.selected.is_some_and(|c| self.detached.contains(&c)) {
            return;
        }
        let found = self.shown.borrow().iter().rev().find(|m| m.outgoing && m.service.is_none() && !m.deleted && m.poll().is_none() && m.forwarded.is_none() && !m.text.is_empty()).map(|m| (m.id, crate::markup::unparse(&m.text, &m.spans)));
        let Some((id, text)) = found else { return };
        self.begin_edit(id, text, window, cx);
    }

    /// Esc, когда закрывать больше нечего: поиск, потом ответ, потом сам чат, если поле пустое.
    pub(super) fn close_chat_on_esc(&mut self, cx: &mut Context<Self>) {
        if self.covered_by_window() || self.info_open || self.selected.is_none() {
            return;
        }
        if self.search_open {
            self.search_open = false;
            self.results = None;
        } else if self.reply.take().is_some() {
            self.picked.set(None);
        } else if std::mem::take(&mut self.emoji_open) {
        } else if self.compose.read(cx).value().is_empty() {
            self.keep_draft(cx);
            self.leave_topic();
            self.selected = None;
            self.screen_gen += 1;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Shortcut, neighbour, reply_step, shortcut};

    #[test]
    fn keys() {
        assert_eq!(shortcut("f", true, false, false), Some(Shortcut::Search));
        assert_eq!(shortcut("tab", true, false, true), Some(Shortcut::PrevChat));
        assert_eq!(shortcut("down", false, true, false), Some(Shortcut::NextChat));
        assert_eq!(shortcut("1", true, false, false), Some(Shortcut::Folder(0)));
        assert_eq!(shortcut("0", true, false, false), Some(Shortcut::Saved));
        assert_eq!(shortcut("f", false, false, false), None);
        assert_eq!(shortcut("b", true, false, false), None);
    }

    #[test]
    fn steps() {
        assert_eq!(neighbour(&[5, 6, 7], Some(6), true), Some(7));
        assert_eq!(neighbour(&[5, 6, 7], Some(5), false), None);
        assert_eq!(neighbour(&[5, 6, 7], Some(1), true), Some(5));
        assert_eq!(reply_step(&[1, 2, 3], None, true), Some(3));
        assert_eq!(reply_step(&[1, 2, 3], Some(3), true), Some(2));
        assert_eq!(reply_step(&[1, 2, 3], Some(1), true), Some(1));
        assert_eq!(reply_step(&[1, 2, 3], Some(3), false), None);
    }
}
