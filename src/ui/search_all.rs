//! Результаты поиска сообщений по всем чатам под найденными чатами.

use super::*;
use crate::msg_search::{self, Hit, Hits};

impl Cielgram {
    /// Запрос в Telegram уходит, когда набор остановился.
    pub(super) fn search_all_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).value().to_string();
        let Some(kind) = super::column::kind(self.search_tab) else { return };
        let query = msg_search::asked(&typed, kind);
        if self.hits.as_ref().map(|h| (&h.query, h.kind)) != query.as_ref().map(|q| (q, kind)) {
            self.hits = None;
        }
        let Some(query) = query else { return };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            this.update(cx, |this, cx| {
                let now = msg_search::asked(&this.search.read(cx).value(), kind);
                if super::column::kind(this.search_tab) == Some(kind) && now.as_ref() == Some(&query) && this.hits.as_ref().is_none_or(|h| h.query != query || h.kind != kind) {
                    this.hits = Some(Hits::new(query.clone(), kind));
                    let _ = this.tg.cmds.send(Cmd::SearchAll { query, more: false, kind });
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn search_all_more(&mut self, cx: &mut Context<Self>) {
        let Some(hits) = &mut self.hits else { return };
        if hits.more() {
            let (query, kind) = (hits.query.clone(), hits.kind);
            let _ = self.tg.cmds.send(Cmd::SearchAll { query, more: true, kind });
            cx.notify();
        }
    }

    /// Открывает чат на найденном сообщении.
    fn open_hit(&mut self, hit: &Hit, window: &mut Window, cx: &mut Context<Self>) {
        let (chat, id, topic) = (hit.chat.id, hit.msg.id, hit.msg.topic);
        self.add_found(crate::find::Found { chat: hit.chat.clone(), outside: false, readonly: hit.readonly });
        self.contacts_open = false;
        self.info_open = false;
        if self.is_forum(chat) {
            self.open_chat(chat, window, cx);
            self.jump_to_topic(chat, topic, id, window, cx);
            return;
        }
        let already = self.selected == Some(chat) && self.synced.contains(&chat);
        self.jump_after = Some((chat, id));
        self.open_chat(chat, window, cx);
        // Переписка уже свежая: новая история не придёт, переходим сразу.
        if already {
            self.finish_jump(chat, cx);
        }
    }

    /// Раздел «Сообщения» под списком найденных чатов.
    pub(super) fn hit_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(kind) = super::column::kind(self.search_tab) else { return Vec::new() };
        let typed = msg_search::asked(&self.search.read(cx).value(), kind);
        let Some(hits) = self.hits.as_ref().filter(|h| h.kind == kind && typed.as_ref() == Some(&h.query)) else { return Vec::new() };
        let note = |t: String| div().flex_none().px_4().py_2().text_sm().text_color(c(theme::SUB)).child(t).into_any_element();
        let mut out = vec![super::column::section(tr("Сообщения", "Messages")).into_any_element()];
        let hide = privacy::on();
        let now = crate::days::now();
        let offset = crate::model::local_offset_secs();
        for hit in &hits.items {
            let m = &hit.msg;
            // Чат из списка знает своё имя лучше, чем ответ поиска.
            let chat = self.chats.iter().find(|c| c.id == hit.chat.id).unwrap_or(&hit.chat);
            let chat = privacy::chat(hide, chat);
            let text = if self.filters.list.borrow().hides(m.chat_id, m.id, m.outgoing, &m.text) {
                tr("Скрыто фильтром", "Hidden by a filter").to_string()
            } else {
                let line = if m.text.is_empty() { m.line() } else { crate::markup::mask(&m.text, &m.spans) };
                privacy::preview(hide, line.replace('\n', " "))
            };
            let who = if m.outgoing {
                format!("{}: ", tr("Вы", "You"))
            } else if chat.kind == ChatKind::Group && !m.sender.is_empty() && !hide {
                format!("{}: ", m.sender)
            } else {
                String::new()
            };
            let avatar = self.avatars.get(&chat.id).filter(|_| !hide).cloned();
            let open = hit.clone();
            out.push(
                div()
                    .id(SharedString::from(format!("hit-{}-{}", m.chat_id, m.id)))
                    .flex_none()
                    .flex()
                    .gap(px(10.))
                    .items_center()
                    .h(rems(theme::CHAT_ROW / 16.0))
                    .mx(px(3.5))
                    .px(px(6.5))
                    .rounded(px(theme::R_SELECTED))
                    .cursor_pointer()
                    .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_hit(&open, window, cx)))
                    .child(mac::avatar(chat.id, &chat.name, avatar, theme::CHAT_AVATAR))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().truncate().text_size(theme::text(theme::T_NAME)).font_weight(FontWeight::SEMIBOLD).child(chat.name.clone()))
                                    .child(div().flex_none().text_size(theme::text(theme::T_TIME)).text_color(c(theme::SUB)).child(crate::days::in_list(m.date, now, offset, crate::settings::english()))),
                            )
                            .child(div().truncate().text_size(theme::text(theme::T_BODY)).text_color(c(theme::DIALOG_TEXT)).child(format!("{who}{text}"))),
                    )
                    .into_any_element(),
            );
        }
        if let Some(e) = &hits.error {
            out.push(note(tf!("Поиск не удался: {e}", "The search failed: {e}")));
        } else if hits.loading {
            out.push(note(tr("Ищу…", "Searching…").to_string()));
        } else if hits.items.is_empty() {
            out.push(note(tr("Сообщений не найдено.", "No messages found.").to_string()));
        } else if !hits.end {
            // Метка в конце списка: показалась у нижнего края — пора грузить дальше.
            let weak = cx.entity().downgrade();
            let sentinel = canvas(
                move |bounds, window, _| {
                    if bounds.top() < window.viewport_size().height + px(300.) {
                        let weak = weak.clone();
                        window.on_next_frame(move |_, cx| {
                            weak.update(cx, |this, cx| this.search_all_more(cx)).ok();
                        });
                    }
                },
                |_, _, _, _| {},
            );
            out.push(sentinel.flex_none().w_full().h(px(1.)).into_any_element());
        }
        out
    }
}
