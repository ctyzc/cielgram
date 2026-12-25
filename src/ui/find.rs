//! Поиск по всему Telegram, переход по ссылке `t.me` и кнопка «Вступить».

use super::*;

/// Открывать ли пришедший в ответ чат. `asked` — что было открыто, когда просили.
pub(super) fn answer_wanted(asked: Option<Option<i64>>, selected: Option<i64>, busy: bool) -> bool {
    !busy && asked.is_none_or(|was| was == selected)
}

impl Cielgram {
    /// Запрос в Telegram уходит, когда набор остановился: по запросу на букву он бы быстро запретил поиск.
    pub(super) fn search_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).value().to_string();
        let Some(query) = crate::find::query(&typed) else {
            self.found = None;
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            this.update(cx, |this, cx| {
                if crate::find::query(&this.search.read(cx).value()).as_ref() == Some(&query) {
                    let _ = this.tg.cmds.send(Cmd::Find { query });
                }
            })
            .ok();
        })
        .detach();
    }

    /// Найденное в Telegram под текущий запрос, чего ещё нет среди `listed`.
    pub(super) fn found_rows(&self, query: &str, listed: &[&Chat]) -> Vec<Chat> {
        let query = query.trim().trim_start_matches('@');
        let Some((asked, list)) = &self.found else { return Vec::new() };
        if self.folder == super::ARCHIVE || asked != query {
            return Vec::new();
        }
        list.iter()
            .filter(|f| !listed.iter().any(|c| c.id == f.chat.id))
            .map(|f| {
                let mut chat = f.chat.clone();
                // Вместо последнего сообщения — по чему его отличить.
                chat.last_text = match chat.username.as_str() {
                    "" => tr("Найдено в Telegram", "Found in Telegram").to_string(),
                    name => tf!("@{name} · найдено в Telegram", "@{name} · found in Telegram"),
                };
                chat
            })
            .collect()
    }

    /// Кладёт найденный чат в список, чтобы его можно было открыть.
    pub(super) fn add_found(&mut self, found: crate::find::Found) {
        let id = found.chat.id;
        if self.chats.iter().any(|c| c.id == id) {
            return;
        }
        if found.readonly {
            self.readonly.insert(id);
        }
        if found.outside {
            self.outside.insert(id);
        }
        self.chats.push(found.chat);
    }

    /// Щелчок по строке списка: найденного в Telegram в нём ещё нет.
    pub(super) fn open_row(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.found.as_ref().and_then(|(_, l)| l.iter().find(|f| f.chat.id == id)).cloned();
        if let Some(found) = found {
            self.add_found(found);
        }
        self.open_chat(id, window, cx);
    }

    /// Открытая ссылка на сообщение: переходим к нему, когда переписка пришла.
    pub(super) fn finish_jump(&mut self, chat: i64, cx: &mut Context<Self>) {
        if self.selected == Some(chat) {
            if let Some((_, msg)) = self.jump_after.take_if(|(c, _)| *c == chat) {
                self.jump_to(msg, cx);
            }
        }
    }

    /// Ссылка на человека, группу, канал или их сообщение открывается здесь, а не в браузере.
    pub(super) fn open_public_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(link) = crate::find::invite_link(url) {
            self.asked = Some(self.selected);
            let _ = self.tg.cmds.send(Cmd::CheckInvite(link));
            return true;
        }
        let Some((username, msg)) = crate::find::public_link(url) else { return false };
        match self.chats.iter().find(|c| c.username.eq_ignore_ascii_case(&username)).map(|c| c.id) {
            Some(id) => {
                let same = self.selected == Some(id);
                self.jump_after = msg.map(|msg| (id, msg));
                self.open_chat(id, window, cx);
                if same {
                    self.finish_jump(id, cx);
                }
            }
            None => {
                self.asked = Some(self.selected);
                let _ = self.tg.cmds.send(Cmd::OpenLink { username, msg });
            }
        }
        true
    }

    /// Вопрос перед вступлением по приглашению или добавлением набора.
    pub(super) fn invite_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::find::Invite;
        let now = self.invite.clone();
        let (preview, shown, open) = self.motion.invite.sample("invite", now, theme::BOX, window, cx)?;
        let (n, link) = (preview.count, preview.link.clone());
        let (text, button) = match link {
            Invite::Chat(_) if preview.channel => (tf!("Канал, подписчиков: {n}", "Channel, subscribers: {n}"), tr("Подписаться", "Subscribe")),
            Invite::Chat(_) => (tf!("Группа, участников: {n}", "Group, members: {n}"), tr("Вступить", "Join")),
            Invite::Stickers(_) => (tf!("Набор стикеров: {n}", "Sticker set: {n}"), tr("Добавить", "Add")),
        };
        let card = mac::sheet(theme::DIALOG_SMALL)
            .child(div().text_center().font_weight(FontWeight::SEMIBOLD).child(preview.title))
            .child(div().text_center().text_sm().text_color(c(theme::SUB)).child(text))
            .child(mac::primary("invite-yes", button).on_click(cx.listener(move |this, _, _, cx| {
                this.invite = None;
                this.asked = Some(this.selected);
                let _ = this.tg.cmds.send(Cmd::AcceptInvite(link.clone()));
                cx.notify();
            })))
            .child(mac::link("invite-no", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.invite = None;
                cx.notify();
            })));
        Some(motion::layer(mac::overlay_at(card, shown).into_any_element(), open))
    }

    /// Вместо поля ввода там, где писать нельзя.
    pub(super) fn readonly_bar(&self, chat: i64, cx: &mut Context<Self>) -> Div {
        // У группы обсуждения, где меня может и не быть, звук тут не настраивается.
        if self.comments.on(chat) {
            return div().flex_none().px_3().pt_2().pb_3().flex().justify_center().text_sm().text_color(c(theme::SUB)).child(tr("Писать в это обсуждение нельзя", "You cannot write in this discussion"));
        }
        let muted = self.chats.iter().any(|c| c.id == chat && c.muted);
        let label = if muted { tr("Включить звук", "Unmute") } else { tr("Выключить звук", "Mute") };
        // Кнопка-«таблетка» по центру, как в канале на macOS.
        div().flex_none().px_3().pt_1().pb_3().flex().justify_center().child(
            mac::capsule()
                .id("readonly-mute")
                .min_w(px(130.))
                .h(px(40.))
                .px_4()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.tg.cmds.send(Cmd::Mute { chat, on: !muted });
                    cx.notify();
                })),
        )
    }

    /// Вместо поля ввода там, где меня нет.
    pub(super) fn join_bar(&self, chat: i64, cx: &mut Context<Self>) -> Option<Div> {
        if !self.outside.contains(&chat) {
            return None;
        }
        let channel = self.chats.iter().any(|c| c.id == chat && c.kind == ChatKind::Channel);
        let label = if channel { tr("Подписаться на канал", "Subscribe to the channel") } else { tr("Вступить в группу", "Join the group") };
        Some(div().flex_none().px_3().pt_1().pb_2().flex().justify_center().child(mac::primary("join-chat", label).on_click(cx.listener(move |this, _, _, cx| {
            let _ = this.tg.cmds.send(Cmd::Join { chat });
            cx.notify();
        }))))
    }
}

#[cfg(test)]
mod tests {
    use super::answer_wanted;

    #[test]
    fn a_late_answer_does_not_switch_chats() {
        assert!(answer_wanted(Some(Some(1)), Some(1), false));
        assert!(!answer_wanted(Some(Some(1)), Some(2), false), "уже в другом чате");
        assert!(!answer_wanted(Some(Some(1)), Some(1), true), "открыто окно");
        assert!(answer_wanted(None, Some(2), false));
    }
}
