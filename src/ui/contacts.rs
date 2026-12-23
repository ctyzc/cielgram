//! Вкладка «Контакты» в боковой панели.

use gpui_kit::{component::input::Input, assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac, motion};
use crate::groups::{Person, Request};
use crate::lang::tr;
use crate::model::Cmd;
use crate::privacy;
use crate::theme::{self, c};

impl Cielgram {
    pub(super) fn open_contacts(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.contacts_open = true;
        self.contacts_error = None;
        let _ = self.tg.cmds.send(Cmd::Group(Request::Contacts));
        cx.notify();
    }

    /// Поиск и список контактов.
    pub(super) fn contacts_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let find = self.contacts_search.read(cx).value().to_lowercase();
        let hide = privacy::on();
        let all = self.groups.contacts();
        let people: Vec<Person> = all.iter().flat_map(|l| l.iter()).filter(|p| p.name.to_lowercase().contains(&find)).cloned().collect();
        let note = match (all, &self.contacts_error) {
            (None, Some(e)) => Some(e.clone()),
            (None, None) => Some(tr("Загрузка контактов…", "Loading contacts…").to_string()),
            _ if people.is_empty() => Some(tr("Никого не нашлось", "Nobody found").to_string()),
            _ => None,
        };
        let rows: Vec<AnyElement> = people
            .into_iter()
            .map(|p| {
                let id = p.id;
                let name = privacy::person(hide, id, &p.name);
                let picture = self.avatars.get(&id).filter(|_| !hide).cloned();
                let active = self.selected == Some(id);
                div()
                    .id(("contact", id as usize))
                    .flex()
                    .items_center()
                    .gap_3()
                    .mx_2()
                    .px_2()
                    .py_1()
                    .rounded(px(theme::R_BOX))
                    .cursor_pointer()
                    .when(active, |d| d.bg(c(theme::DIALOG_ACTIVE)))
                    .hover(|s| s.bg(c(if active { theme::DIALOG_ACTIVE } else { theme::DIALOG_OVER })))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Переписка уже есть в списке — открываем её, иначе сперва заводим.
                        if this.chats.iter().any(|ch| ch.id == id) {
                            this.open_chat(id, window, cx);
                        } else {
                            let _ = this.tg.cmds.send(Cmd::Group(Request::Open { user: id, name: p.name.clone() }));
                        }
                    }))
                    .child(mac::avatar(id, &name, picture, 36.))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .into_any_element()
            })
            .collect();
        let search = div()
            .mx_3()
            .mb_1()
            .pl_3()
            .py_1()
            .flex()
            .items_center()
            .gap_1()
            .rounded_full()
            .bg(c(theme::SEARCH_BG))
            .border_1()
            .border_color(c(theme::BORDER))
            .child(mac::icon(IconName::Search, 15., theme::SUB))
            .child(div().flex_1().child(Input::new(&self.contacts_search).appearance(false).bordered(false)));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(search)
            // Отступ внизу, чтобы последняя строка не пряталась под панелью.
            .child({
                // Список проявляется, когда контакты пришли.
                let loaded = usize::from(all.is_some());
                let list = div().id("contacts").flex_1().min_h_0().pt_1().pb(px(70.)).overflow_y_scroll().children(note.map(|n| mac::note(&n))).children(rows);
                motion::enter(list, ("contacts-list", loaded), theme::FADE, |el, t| el.opacity(t))
            })
    }
}
