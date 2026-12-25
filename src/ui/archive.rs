//! Архив чатов, как в Telegram Desktop: строка «Архив чатов» первой в списке, свой список внутри.

use super::*;
use crate::badges;

/// «Чат» меню по правой кнопке на строке архива: такого номера у настоящих чатов нет.
pub(super) const ROW_MENU: i64 = i64::MIN;
/// Высота свёрнутой строки, в пикселях.
const COLLAPSED: f32 = 40.0;
/// Переписка со служебными уведомлениями Telegram.
const SERVICE: i64 = 777_000;

/// Избранное и уведомления Telegram в архив не убирают; вернуть из архива можно всё.
pub(super) fn can_archive(chat: &Chat) -> bool {
    chat.archived || (chat.id != SERVICE && chat.name != crate::tg::saved_name())
}

/// Имена чатов архива одной строкой и куски в ней, где есть непрочитанное.
fn names<'a>(chats: impl Iterator<Item = (&'a str, bool)>) -> (String, Vec<std::ops::Range<usize>>) {
    let (mut text, mut unread) = (String::new(), Vec::new());
    // Дальше всё равно не поместится.
    for (name, new) in chats.take(12) {
        if !text.is_empty() {
            text.push_str(", ");
        }
        let start = text.len();
        text.extend(name.chars().map(|ch| if ch == '\n' { ' ' } else { ch }));
        if new {
            unread.push(start..text.len());
        }
    }
    (text, unread)
}

fn counter(count: usize) -> Div {
    div().flex_none().min_w(px(20.)).px_2().flex().justify_center().rounded_full().bg(c(theme::BADGE_MUTED)).text_color(c(theme::OUT_FG)).text_xs().child(count.to_string())
}

impl Cielgram {
    /// Показывать ли строку архива в списке: только над всеми чатами, не в поиске.
    pub(super) fn archive_row_shown(&self, q: &str) -> bool {
        self.folder == 0 && q.is_empty() && (self.chats.iter().any(|ch| ch.archived) || self.stories.any_hidden())
    }

    /// Сколько места строка архива занимает над чатами.
    pub(super) fn archive_row_height(row: f32) -> f32 {
        if crate::settings::archive_expanded() { row } else { COLLAPSED }
    }

    pub(super) fn open_archive(&mut self, on: bool, cx: &mut Context<Self>) {
        self.folder = if on { ARCHIVE } else { 0 };
        self.stories.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Esc без открытого чата возвращает из архива к общему списку.
    pub(super) fn archive_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let leave = self.folder == ARCHIVE && self.selected.is_none() && !self.info_open && !self.contacts_open && !self.settings_open;
        if leave {
            self.open_archive(false, cx);
        }
        leave
    }

    /// Пустой архив (и без скрытых историй) не держим открытым.
    pub(super) fn leave_empty_archive(&mut self) {
        if self.folder == ARCHIVE && !self.chats.iter().any(|ch| ch.archived) && !self.stories.any_hidden() {
            self.folder = 0;
        }
    }

    pub(super) fn archive_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = badges::archive(&self.chats);
        let row = div()
            .id("archive-row")
            .flex_none()
            .px(px(6.5))
            .mx(px(3.5))
            .rounded(px(theme::R_SELECTED))
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(c(theme::DIALOG_OVER)))
            .on_click(cx.listener(|this, _, _, cx| this.open_archive(true, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.chat_menu = Some((ROW_MENU, ev.position));
                cx.notify();
            }));
        if !crate::settings::archive_expanded() {
            // Свёрнутый архив — кнопка с тонкой обводкой, как в macOS.
            let button = div()
                .id("archive-row")
                .h(px(30.))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(11.))
                .border_1()
                .border_color(c(theme::BORDER))
                .text_size(theme::text(theme::T_BODY))
                .text_color(c(theme::SUB))
                .cursor_pointer()
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .on_click(cx.listener(|this, _, _, cx| this.open_archive(true, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.chat_menu = Some((ROW_MENU, ev.position));
                    cx.notify();
                }))
                .child(mac::icon(IconName::Archive, 15., theme::SUB))
                .child(tr("Архив чатов", "Archived Chats"))
                .child(mac::icon(IconName::ChevronRight, 13., theme::SUB))
                .children((count > 0).then(|| counter(count)));
            return div().flex_none().h(px(COLLAPSED)).w_full().px(px(4.)).flex().items_center().child(button).into_any_element();
        }
        // Как в Telegram Desktop: по времени последнего сообщения, закрепление на порядок имён не влияет.
        let mut recent: Vec<&Chat> = self.chats.iter().filter(|ch| ch.archived).collect();
        recent.sort_by_key(|ch| std::cmp::Reverse(ch.last_date));
        let shown: Vec<Chat> = recent.into_iter().take(12).map(|ch| privacy::chat(privacy::on(), ch)).collect();
        let (text, unread) = names(shown.iter().map(|ch| (ch.name.as_str(), ch.unread > 0 || ch.unread_mark)));
        let strong = HighlightStyle { color: Some(c(theme::FG).into()), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let preview = StyledText::new(text).with_highlights(unread.into_iter().map(|range| (range, strong)));
        row.gap(px(10.))
            .child(div().flex_none().size(px(crate::extras::density().row().1)).rounded_full().bg(c(theme::BADGE_MUTED)).flex().items_center().justify_center().child(mac::icon(IconName::Archive, 22., theme::OUT_FG)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(rems(crate::extras::density().row().0))
                    .py_1()
                    .flex()
                    .flex_col()
                    .relative()
                    .child(div().absolute().bottom_0().left_0().right_0().h(px(1.)).bg(c(theme::SEPARATOR)))
                    .child(div().truncate().text_size(theme::text(theme::T_NAME)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::FG)).child(tr("Архив чатов", "Archived Chats")))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().text_size(theme::text(theme::T_BODY)).line_height(theme::text(16.)).max_h(theme::text(32.)).overflow_hidden().line_clamp(2).text_ellipsis().text_color(c(theme::DIALOG_TEXT)).child(preview),
                            )
                            .children((count > 0).then(|| counter(count))),
                    ),
            )
            .into_any_element()
    }

    /// Отмечает прочитанным всё, что лежит в архиве.
    pub(super) fn read_archive(&mut self) {
        for ch in self.chats.iter_mut().filter(|ch| ch.archived && (ch.unread > 0 || ch.unread_mark)) {
            if ch.unread > 0 {
                let _ = self.tg.cmds.send(Cmd::MarkRead { chat: ch.id });
                ch.unread = 0;
            }
            if ch.unread_mark {
                let _ = self.tg.cmds.send(Cmd::MarkUnread { chat: ch.id, on: false });
            }
        }
        crate::tray::badge(badges::total(&self.chats, &self.mentions));
    }
}

#[cfg(test)]
mod tests {
    use super::names;

    #[test]
    fn names_mark_unread_ones() {
        let (text, unread) = names([("Анна", false), ("Клуб\nбега", true)].into_iter());
        assert_eq!(text, "Анна, Клуб бега");
        assert_eq!(&text[unread[0].clone()], "Клуб бега");
        assert_eq!(unread.len(), 1);
    }
}
