//! Профиль чата, как в macOS: крупный аватар, круглые кнопки и карточки.

use gpui_kit::{assets::IconName, *};

use super::{Cielgram, mac, motion};
use crate::{
    lang::tr,
    model::{ChatKind, Cmd},
    privacy,
    theme::{self, c},
};

/// Круглая кнопка действия с подписью.
fn action(id: &'static str, icon: IconName, text: &str) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(75.))
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .cursor_pointer()
        .child(mac::capsule().size(px(52.)).flex().items_center().justify_center().child(mac::icon(icon, 20., theme::FG)))
        .child(div().text_size(theme::text(theme::T_BODY)).text_color(c(theme::DIALOG_TEXT)).child(text.to_string()))
}

impl Cielgram {
    pub(super) fn profile_pane(&mut self, chat: i64, title: &str, cx: &mut Context<Self>) -> Div {
        let members = self.members_section(chat, cx);
        self.manage_probe(chat);
        let forum = self.shows_topics(chat);
        let ch = self.chats.iter().find(|c| c.id == chat);
        let muted = ch.is_some_and(|c| c.muted);
        let kind = match ch.map(|c| c.kind) {
            Some(ChatKind::Bot) => tr("бот", "bot"),
            Some(ChatKind::Group) => tr("группа", "group"),
            Some(ChatKind::Channel) => tr("канал", "channel"),
            _ => tr("личный чат", "private chat"),
        };
        let picture = self.avatars.get(&chat).filter(|_| !privacy::on()).cloned();

        let mut actions = div().flex().justify_center().py_2().child(
            action("profile-mute", if muted { IconName::BellOff } else { IconName::Bell }, if muted { tr("вкл. звук", "unmute") } else { tr("без звука", "mute") })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.tg.cmds.send(Cmd::Mute { chat, on: !muted });
                    cx.notify();
                })),
        );
        // В списке тем искать нечего.
        if !forum {
            actions = actions.child(action("profile-search", IconName::Search, tr("поиск", "search")).on_click(cx.listener(|this, _, window, cx| {
                this.info_open = false;
                this.search_open = true;
                this.results = None;
                this.msg_search.update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            })));
        }
        // «Изменить» — таблеткой справа в шапке.
        let edit = self.manage.allowed(chat).then(|| {
            mac::cancel("profile-manage", tr("Изменить", "Edit"))
                .h(px(theme::CAPSULE))
                .px_3()
                .occlude()
                .on_click(cx.listener(move |this, _, window, cx| this.manage_open(chat, window, cx)))
        });
        actions = actions.child(action("profile-more", IconName::Ellipsis, tr("ещё", "more")).on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
            this.chat_menu = Some((chat, ev.position()));
            cx.notify();
        })));

        let mut content = vec![
            div().flex().justify_center().child(mac::avatar(chat, title, picture, 120.)).into_any_element(),
            div().flex().justify_center().pt_4().text_size(theme::text(theme::T_TITLE)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()).into_any_element(),
            div().flex().justify_center().text_size(theme::text(theme::T_BODY)).text_color(c(theme::SUB)).child(kind).into_any_element(),
            actions.into_any_element(),
        ];
        let field = |label: &str, value: String| {
            div()
                .px(px(theme::ROW_INSET))
                .py_2()
                .child(div().text_size(theme::text(theme::T_TIME)).text_color(c(theme::SUB)).child(label.to_string()))
                .child(div().text_size(theme::text(theme::T_SETTING)).child(value))
                .into_any_element()
        };
        match self.info.get(&chat).map(|i| privacy::info(privacy::on(), i)) {
            None => content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element()),
            Some(i) => {
                let mut rows = Vec::new();
                if !i.username.is_empty() {
                    rows.push(field(tr("Имя пользователя", "Username"), format!("@{}", i.username)));
                }
                if !i.phone.is_empty() {
                    rows.push(field(tr("Телефон", "Phone"), crate::phone::format(&i.phone)));
                }
                if !i.about.is_empty() {
                    rows.push(field(tr("О себе", "Bio"), i.about.clone()));
                }
                if i.members > 0 && !self.groups.lists(chat) {
                    rows.push(field(tr("Участников", "Member count"), i.members.to_string()));
                }
                if crate::extras::get().show_id && !privacy::on() {
                    rows.push(
                        div()
                            .id("profile-id")
                            .cursor_pointer()
                            .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(chat.to_string())))
                            .child(field("ID", chat.to_string()))
                            .into_any_element(),
                    );
                }
                if !rows.is_empty() {
                    content.push(mac::card(rows).into_any_element());
                }
                if !i.list.is_empty() && members.is_none() {
                    content.push(mac::section_title(tr("Участники", "Members")).into_any_element());
                    let names = i.list.iter().map(|n| div().px_3().py_2().child(n.clone()).into_any_element()).collect();
                    content.push(mac::card(names).into_any_element());
                }
            }
        }
        content.extend(self.block_card(chat, title, cx));
        if let Some(members) = members {
            content.push(mac::card(vec![div().px_3().pb_3().child(members).into_any_element()]).into_any_element());
        }
        content.extend(self.posted_section(chat, cx));
        content.extend(self.shared_section(chat, cx));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                mac::page_header(
                    "",
                    mac::back_button("info-close").on_click(cx.listener(|this, _, _, cx| {
                        this.info_open = false;
                        cx.notify();
                    })),
                )
                .child(div().flex_1())
                .children(edit),
            )
            // Профиль въезжает справа, как подстраница.
            .child(motion::slide_in(mac::page_of("profile-page", theme::PROFILE_COLUMN, content), ("profile-in", chat as usize)))
    }
}
