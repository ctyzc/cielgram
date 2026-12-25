//! Окно «Новая группа или канал», участники в профиле и подтверждение опасных действий.

use crate::lang::tr;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac, motion};
use gpui_kit::assets::IconName;
use crate::{
    groups::{Kind, Members, Person, Rank, Reply, Request},
    model::{ChatKind, Cmd},
    theme::{self, c},
};

#[derive(Clone, Copy)]
enum Mode {
    New { channel: bool },
    Add { chat: i64 },
}

#[derive(Clone)]
pub(super) struct Form {
    mode: Mode,
    photo: Option<PathBuf>,
    picked: HashSet<i64>,
    busy: bool,
    error: Option<String>,
}

#[derive(Clone)]
pub(super) struct Confirm {
    text: String,
    button: &'static str,
    request: Request,
}

pub(super) struct Groups {
    name: Entity<InputState>,
    find: Entity<InputState>,
    pub(super) form: Option<Form>,
    contacts: Option<Vec<Person>>,
    members: HashMap<i64, Members>,
    /// Участников чего уже запросили, пока открыта панель профиля.
    pub(super) asked: HashSet<i64>,
    /// Что не получилось с участниками; показывается в панели.
    notes: HashMap<i64, String>,
    confirm: Option<Confirm>,
}

impl Groups {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Название", "Name")));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Поиск по контактам", "Search contacts")));
        for input in [&name, &find] {
            cx.subscribe_in(input, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        }
        Self {
            name,
            find,
            form: None,
            contacts: None,
            members: HashMap::new(),
            asked: HashSet::new(),
            notes: HashMap::new(),
            confirm: None,
        }
    }

    /// Есть свой список участников: тогда и счётчик в профиле берётся из него.
    pub fn lists(&self, chat: i64) -> bool {
        self.members.get(&chat).is_some_and(|m| !m.list.is_empty())
    }

    /// Последний полученный список контактов.
    pub fn contacts(&self) -> Option<&[Person]> {
        self.contacts.as_deref()
    }

    /// Открыто окно группы поверх панели.
    pub fn covering(&self) -> bool {
        self.form.is_some() || self.confirm.is_some()
    }

    /// Esc: вопрос снимается, пустая форма закрывается. Набранное клавиша не выбрасывает,
    /// но и дальше, к чату под окном, нажатие не уходит.
    pub fn escape(&mut self, cx: &App) -> bool {
        if self.confirm.take().is_some() {
            return true;
        }
        let Some(form) = &self.form else { return false };
        let typed = [&self.name, &self.find].iter().any(|input| !input.read(cx).value().is_empty());
        if !form.busy && form.photo.is_none() && form.picked.is_empty() && !typed {
            self.form = None;
        }
        true
    }

    /// Панель профиля закрыта: в следующий раз участники запрашиваются заново.
    pub fn panel_closed(&mut self) {
        self.asked.clear();
        self.notes.clear();
    }
}

/// Окно по центру поверх затемнения.
fn modal(card: Div, shown: f32) -> AnyElement {
    deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element()
}

/// Маленькая кнопка в строке участника.
fn action(id: (&'static str, usize), label: &str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px_2()
        .rounded(px(theme::R_ROW))
        .text_xs()
        .text_color(c(theme::SUB))
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)).text_color(c(theme::FG)))
        .child(label.to_string())
}

impl Cielgram {
    fn group_request(&self, request: Request) {
        let _ = self.tg.cmds.send(Cmd::Group(request));
    }

    pub(super) fn open_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_form(Mode::New { channel: false }, window, cx);
    }

    fn open_form(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.groups.name, &self.groups.find] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.groups.form = Some(Form { mode, photo: None, picked: HashSet::new(), busy: false, error: None });
        self.group_request(Request::Contacts);
        cx.notify();
    }

    pub(super) fn group_event(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Contacts(list) => self.groups.contacts = Some(list),
            Reply::Opened { chat } => {
                let id = chat.id;
                if !self.chats.iter().any(|c| c.id == id) {
                    self.chats.push(chat);
                }
                self.open_chat(id, window, cx);
            }
            Reply::Created { chat, note } => {
                self.groups.form = None;
                let id = chat.id;
                if !self.chats.iter().any(|c| c.id == id) {
                    self.chats.insert(0, chat);
                }
                self.open_chat(id, window, cx);
                if note.is_some() {
                    self.error = note;
                }
            }
            Reply::Members { chat, members, note } => {
                if matches!(self.groups.form, Some(Form { mode: Mode::Add { chat: c }, .. }) if c == chat) {
                    self.groups.form = None;
                }
                self.groups.members.insert(chat, members);
                match note {
                    Some(note) => self.groups.notes.insert(chat, note),
                    None => self.groups.notes.remove(&chat),
                };
            }
            Reply::Left { chat } => {
                self.chats.retain(|c| c.id != chat);
                self.groups.members.remove(&chat);
                if self.selected == Some(chat) {
                    self.selected = None;
                    self.info_open = false;
                }
            }
            Reply::Failed { chat, error } => match (&mut self.groups.form, chat) {
                // Окно открыто: ошибка показывается в нём, выбранное не теряется.
                (Some(form), _) => (form.busy, form.error) = (false, Some(error)),
                (None, Some(chat)) => {
                    self.groups.notes.insert(chat, error);
                }
                (None, None) if self.contacts_open && self.groups.contacts.is_none() => self.contacts_error = Some(error),
                (None, None) => self.error = Some(error),
            },
        }
        cx.notify();
    }

    fn pick_photo(&mut self, cx: &mut Context<Self>) {
        let paths = crate::desktop::pick(cx, PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Выбрать фото", "Choose a photo").into()),
        });
        cx.spawn(async move |this, cx| {
            let Some(mut paths) = paths.await else { return };
            this.update(cx, |this, cx| {
                if let Some(form) = &mut this.groups.form {
                    form.photo = paths.pop();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let title = self.groups.name.read(cx).value().trim().to_string();
        let Some(form) = &mut self.groups.form else { return };
        if form.busy {
            return;
        }
        let members: Vec<i64> = form.picked.iter().copied().collect();
        let problem = match form.mode {
            Mode::New { .. } if title.is_empty() => Some(tr("Введите название", "Enter a name")),
            Mode::New { channel: false } if members.is_empty() => Some(tr("Выберите хотя бы одного участника", "Pick at least one member")),
            Mode::Add { .. } if members.is_empty() => Some(tr("Выберите, кого добавить", "Pick whom to add")),
            _ => None,
        };
        if let Some(problem) = problem {
            form.error = Some(problem.into());
            cx.notify();
            return;
        }
        (form.busy, form.error) = (true, None);
        let request = match form.mode {
            Mode::New { channel } => Request::Create { channel, title, photo: form.photo.clone(), members },
            Mode::Add { chat } => Request::Add { chat, users: members },
        };
        self.group_request(request);
        cx.notify();
    }

    pub(super) fn group_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Закрытое окно ещё дорисовывается по последнему виду, пока гаснет.
        let now = self.groups.form.clone();
        let (form, shown, open) = self.motion.group_form.sample("group-form", now, theme::BOX, window, cx)?;
        let find = self.groups.find.read(cx).value().to_lowercase();
        let (title, button) = match form.mode {
            Mode::New { channel: false } => (tr("Новая группа", "New group"), tr("Создать группу", "Create group")),
            Mode::New { channel: true } => (tr("Новый канал", "New channel"), tr("Создать канал", "Create channel")),
            Mode::Add { .. } => (tr("Добавить участников", "Add members"), tr("Добавить", "Add")),
        };
        let already: HashSet<i64> = match form.mode {
            Mode::Add { chat } => self.groups.members.get(&chat).map(|m| m.list.iter().map(|x| x.person.id).collect()).unwrap_or_default(),
            _ => HashSet::new(),
        };
        let people: Vec<Person> = self
            .groups
            .contacts
            .iter()
            .flatten()
            .filter(|p| !already.contains(&p.id) && p.name.to_lowercase().contains(&find))
            .cloned()
            .collect();
        let empty = match (&self.groups.contacts, people.is_empty()) {
            (None, _) => Some(tr("Загрузка контактов…", "Loading contacts…")),
            (_, true) => Some(tr("Никого не нашлось", "Nobody found")),
            _ => None,
        };
        let rows: Vec<AnyElement> = people
            .into_iter()
            .map(|p| {
                let (id, on) = (p.id, form.picked.contains(&p.id));
                let name = crate::privacy::person(crate::privacy::on(), p.id, &p.name);
                mac::row()
                    .id(("pick", id as usize))
                    .justify_start()
                    .gap_3()
                    .cursor_pointer()
                    .child(mac::avatar(id, &name, None, 32.))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    // Кружок выбора, как в macOS.
                    .child(
                        div()
                            .size(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(c(theme::DIALOG_ACTIVE))
                            .when(on, |d| d.bg(c(theme::on_colors().0)).child(mac::icon(IconName::Check, 13., theme::on_colors().1))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = &mut this.groups.form {
                            if !form.picked.remove(&id) {
                                form.picked.insert(id);
                            }
                            cx.notify();
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let (mode_new, channel) = match form.mode {
            Mode::New { channel } => (true, channel),
            Mode::Add { .. } => (false, false),
        };
        let (busy, error, picked) = (form.busy, form.error.clone(), form.picked.len());
        let photo = form.photo.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().chars().take(28).collect::<String>());
        let mut card = mac::sheet(theme::DIALOG).child(mac::sheet_header(
            title,
            mac::close_button("form-close").on_click(cx.listener(|this, _, _, cx| {
                this.groups.form = None;
                cx.notify();
            })),
        ));
        if mode_new {
            let kind = |id: &'static str, label: &str, value: bool, cx: &mut Context<Self>| {
                mac::segment(id, label, value == channel).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Form { mode: Mode::New { channel }, .. }) = &mut this.groups.form {
                        *channel = value;
                        cx.notify();
                    }
                }))
            };
            card = card
                .child(mac::segments().child(kind("new-group", tr("Группа", "Group"), false, cx)).child(kind("new-channel", tr("Канал", "Channel"), true, cx)))
                .child(mac::field(&self.groups.name))
                .child(mac::card(vec![mac::row()
                    .id("form-photo")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.pick_photo(cx)))
                    .child(div().flex_1().child(tr("Фото", "Photo")))
                    .child(div().truncate().text_sm().text_color(c(theme::SUB)).child(photo.unwrap_or_else(|| tr("без фото", "no photo").into())))
                    .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
                    .into_any_element()]));
        }
        let count = if picked == 0 { String::new() } else { tf!("Выбрано: {picked}", "Selected: {picked}") };
        card = card
            .child(mac::field(&self.groups.find))
            .child(match empty {
                Some(text) => div().h(px(220.)).flex_none().child(mac::note(text)),
                None => mac::scroll_card("contact-list", 220., rows),
            })
            .children(error.map(|e| div().text_sm().text_color(c(theme::RED)).child(e)))
            .children((!count.is_empty()).then(|| mac::note(&count)))
            .child(mac::primary("form-submit", if busy { tr("Подождите…", "Please wait…") } else { button })
                .on_click(cx.listener(|this, _, _, cx| this.submit_form(cx))));
        let window = modal(card, shown);
        Some(motion::layer(window, open))
    }

    /// Участники и действия в панели профиля группы или канала.
    pub(super) fn members_section(&mut self, chat: i64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ch = self.chats.iter().find(|c| c.id == chat)?;
        if !matches!(ch.kind, ChatKind::Group | ChatKind::Channel) {
            return None;
        }
        let name = crate::privacy::chat_name(crate::privacy::on(), ch);
        if self.groups.asked.insert(chat) {
            self.group_request(Request::Members { chat });
        }
        let note = self.groups.notes.get(&chat).cloned();
        let note = note.map(|n| div().py_1().text_sm().text_color(c(theme::RED)).child(n));
        let Some(members) = self.groups.members.get(&chat).cloned() else {
            return Some(div().children(note).into_any_element());
        };
        let channel = members.kind == Kind::Channel;
        let mut col = div().flex().flex_col().gap_1().pt_2().children(note);
        if members.can_add {
            col = col.child(div().flex().child(self.pill("members-add", tr("Добавить участников", "Add members"), cx, move |this, window, cx| {
                this.open_form(Mode::Add { chat }, window, cx);
            })));
        }
        if !members.list.is_empty() {
            let shown = members.list.len() as i32;
            let head = if members.total > shown {
                tf!("Участников: {}, показаны первые {shown}", "Members: {}, showing the first {shown}", members.total)
            } else {
                tf!("Участников: {shown}", "Members: {shown}")
            };
            col = col.child(div().text_xs().text_color(c(theme::SUB)).child(head));
        }
        for (i, m) in members.list.iter().enumerate() {
            let user = m.person.id;
            let who = crate::privacy::person(crate::privacy::on(), user, &m.person.name);
            let rank = match m.rank {
                Rank::Owner => tr("владелец", "owner"),
                Rank::Admin => tr("админ", "admin"),
                Rank::Member => "",
            };
            let mut row = div()
                .flex()
                .items_center()
                .gap_1()
                .py_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_color(c(theme::FG)).child(if m.is_me { tf!("{who} (вы)", "{who} (you)") } else { who.clone() }))
                        .children((!rank.is_empty()).then(|| div().text_xs().text_color(c(theme::SUB)).child(rank))),
                );
            if m.can_change_admin {
                let on = m.rank != Rank::Admin;
                let text = if on {
                    tf!("«{name}»: назначить администратором участника {who}?", "“{name}”: make {who} an administrator?")
                } else {
                    tf!("«{name}»: снять администратора {who}?", "“{name}”: remove {who} from administrators?")
                };
                let button = if on { tr("Назначить", "Promote") } else { tr("Снять", "Demote") };
                row = row.child(action(("member-admin", i), if on { tr("Назначить", "Promote") } else { tr("Снять", "Demote") }).on_click(cx.listener(move |this, _, _, cx| {
                    let request = Request::Admin { chat, user, on };
                    this.groups.confirm = Some(Confirm { text: text.clone(), button, request });
                    cx.notify();
                })));
            }
            if m.can_remove {
                let text = tf!("«{name}»: удалить участника {who}?", "“{name}”: remove {who}?");
                row = row.child(action(("member-remove", i), tr("Удалить", "Delete")).on_click(cx.listener(move |this, _, _, cx| {
                    let request = Request::Remove { chat, user };
                    this.groups.confirm = Some(Confirm { text: text.clone(), button: tr("Удалить", "Delete"), request });
                    cx.notify();
                })));
            }
            col = col.child(row);
        }
        if members.can_leave {
            let mut text = tf!("Выйти из {} «{name}»?", "Leave the {} “{name}”?", if channel { tr("канала", "channel") } else { tr("группы", "group") });
            if members.owner {
                // Канал мужского рода, группа женского.
                text.push_str(if channel {
                    tr(" Вы его владелец: после выхода полноценно управлять им будет некому.", " You own it: after you leave nobody will be able to manage it fully.")
                } else {
                    tr(" Вы её владелец: после выхода полноценно управлять ею будет некому.", " You own it: after you leave nobody will be able to manage it fully.")
                });
            }
            let label = if channel { tr("Покинуть канал", "Leave channel") } else { tr("Покинуть группу", "Leave group") };
            col = col.child(div().flex().pt_2().child(
                div()
                    .id("members-leave")
                    .px_3()
                    .py_1()
                    .rounded(px(theme::R_BUTTON))
                    .bg(c(theme::DIALOG_ACTIVE))
                    .text_sm()
                    .text_color(c(theme::RED))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let request = Request::Leave { chat };
                        this.groups.confirm = Some(Confirm { text: text.clone(), button: tr("Выйти", "Leave"), request });
                        cx.notify();
                    })),
            ));
        }
        Some(col.into_any_element())
    }

    pub(super) fn group_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.groups.confirm.clone();
        let (confirm, shown, open) = self.motion.group_confirm.sample("group-confirm", now, theme::CONFIRM_IN, window, cx)?;
        let (text, button) = (confirm.text, confirm.button);
        let destructive = !matches!(confirm.request, Request::Admin { on: true, .. });
        let card = mac::confirm(
            &text,
            mac::answer("confirm-yes", button, destructive).on_click(cx.listener(|this, _, _, cx| {
                if let Some(confirm) = this.groups.confirm.take() {
                    this.group_request(confirm.request);
                }
                cx.notify();
            })),
            mac::cancel("confirm-no", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.groups.confirm = None;
                cx.notify();
            })),
            shown,
        );
        let window = modal(card, shown);
        Some(motion::layer(window, open))
    }
}
