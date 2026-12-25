//! Экран «Изменить» группы или канала: страницы вместо профиля в правой панели.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    assets::IconName,
    component::input::{Input, InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, mac, motion};
use crate::{
    groups::{Kind, Person},
    lang::tr,
    manage::{
        self, Admin, Info, Link, LinkForm, Reactions, Reply, Request, Restricted, Section, admin, allow,
    },
    model::{Chat, ChatKind, Cmd},
    privacy,
    theme::{self, c},
};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Page {
    Main,
    Type,
    Links,
    /// `None` — новая ссылка.
    Link(Option<String>),
    Requests,
    Permissions,
    Admins,
    Admin(i64),
    Exceptions,
    Exception(i64),
    Banned,
    Reactions,
    Pick(Pick),
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pick {
    Admin,
    Exception,
    Ban,
}

/// То, что уже выбрано на странице, но ещё не отправлено.
#[derive(Default)]
struct Draft {
    public: bool,
    perms: u32,
    slow: i32,
    rights: u32,
    reactions: Reactions,
    expire: i64,
    limit: i32,
    approval: bool,
}

struct Screen {
    chat: i64,
    pages: Vec<Page>,
    busy: bool,
    error: Option<String>,
    /// Заполнить поля заново тем, что на сервере.
    refill: bool,
    links: Option<Vec<Link>>,
    requests: Option<Vec<(Person, String)>>,
    admins: Option<(Vec<Admin>, Vec<Person>)>,
    restricted: Option<(Vec<Restricted>, Vec<Person>)>,
    draft: Draft,
    /// Куда перейти, когда группа станет супергруппой.
    then: Option<Page>,
}

#[derive(Clone)]
struct Confirm {
    text: String,
    button: &'static str,
    request: Request,
}

pub(super) struct ManageUi {
    info: HashMap<i64, Info>,
    /// Чьи сведения уже запрошены, пока открыт профиль.
    asked: HashSet<i64>,
    screen: Option<Screen>,
    confirm: Option<Confirm>,
    leaving: motion::Leaving<Confirm>,
    title: Entity<InputState>,
    about: Entity<InputState>,
    username: Entity<InputState>,
    link_title: Entity<InputState>,
    rank: Entity<InputState>,
    /// Название, набранное перед удалением.
    typed: Entity<InputState>,
}

impl ManageUi {
    pub fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let mut input = |ru, en| cx.new(|cx| InputState::new(window, cx).placeholder(tr(ru, en)));
        let this = Self {
            info: HashMap::new(),
            asked: HashSet::new(),
            screen: None,
            confirm: None,
            leaving: Default::default(),
            title: input("Название", "Name"),
            about: input("Описание", "Description"),
            username: input("имя_ссылки", "link_name"),
            link_title: input("Название ссылки (видно только админам)", "Link name (admins only)"),
            rank: input("Подпись, например «модератор»", "Title, for example “moderator”"),
            typed: input("Название", "Name"),
        };
        // Кнопка удаления загорается по мере набора.
        cx.subscribe_in(&this.typed, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        this
    }

    pub fn open(&self, chat: i64) -> bool {
        self.screen.as_ref().is_some_and(|s| s.chat == chat)
    }

    /// Есть ли что изменять: тогда в профиле появляется кнопка.
    pub fn allowed(&self, chat: i64) -> bool {
        self.info.get(&chat).is_some_and(|i| i.mine.manages())
    }

    pub fn panel_closed(&mut self) {
        self.asked.clear();
        self.screen = None;
        self.confirm = None;
    }

    pub fn covering(&self) -> bool {
        self.confirm.is_some()
    }
}

/// Строка, которую можно нажать: подпись, значение и стрелка.
fn entry(id: impl Into<ElementId>, text: &str, value: String) -> Stateful<Div> {
    mac::row()
        .id(id)
        .cursor_pointer()
        .child(div().flex_1().min_w_0().truncate().child(text.to_string()))
        .child(div().flex_none().max_w(px(220.)).truncate().text_sm().text_color(c(theme::SUB)).child(value))
        .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
}

/// Маленькая кнопка в строке.
fn chip(id: impl Into<ElementId>, text: &str, red: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px_2()
        .py_1()
        .rounded(px(8.))
        .text_xs()
        .text_color(c(if red { theme::RED } else { theme::SUB }))
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
        .child(text.to_string())
}

/// Варианты в ряд; выбранный подсвечен.
fn options(id: &'static str, items: Vec<(String, bool)>, cx: &mut Context<Cielgram>, pick: impl Fn(&mut Cielgram, usize) + Clone + 'static) -> Div {
    let mut row = mac::segments().flex_none();
    for (i, (text, on)) in items.into_iter().enumerate() {
        let pick = pick.clone();
        row = row.child(
            div()
                .id((id, i))
                .flex_1()
                .py_1()
                .flex()
                .justify_center()
                .rounded_full()
                .text_sm()
                .cursor_pointer()
                .relative()
                .child(motion::Highlight { on, color: theme::DIALOG_ACTIVE })
                .child(div().relative().child(text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, i);
                    cx.notify();
                })),
        );
    }
    row
}

impl Cielgram {
    /// Запрашивает права при открытии профиля группы или канала.
    pub(super) fn manage_probe(&mut self, chat: i64) {
        let group = self.chats.iter().any(|c| c.id == chat && matches!(c.kind, ChatKind::Group | ChatKind::Channel));
        if group && self.manage.asked.insert(chat) {
            let _ = self.tg.cmds.send(Cmd::Manage { chat, request: Request::Load });
        }
    }

    fn manage_send(&mut self, request: Request) {
        let Some(screen) = &mut self.manage.screen else { return };
        if !request.reads() {
            // Пока прошлое изменение в пути, следующее не отправляется.
            if screen.busy {
                return;
            }
            (screen.busy, screen.error) = (true, None);
        }
        let _ = self.tg.cmds.send(Cmd::Manage { chat: screen.chat, request });
    }

    pub(super) fn manage_open(&mut self, chat: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.manage.screen = Some(Screen {
            chat,
            pages: vec![Page::Main],
            busy: false,
            error: None,
            refill: true,
            links: None,
            requests: None,
            admins: None,
            restricted: None,
            draft: Draft::default(),
            then: None,
        });
        self.manage_send(Request::Load);
        self.manage_fill(window, cx);
        cx.notify();
    }

    fn manage_info(&self) -> Option<&Info> {
        self.manage.info.get(&self.manage.screen.as_ref()?.chat)
    }

    /// Ставит в поля и в черновик то, что на сервере, для открытой страницы.
    fn manage_fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.manage_info().cloned() else { return };
        let Some(screen) = &mut self.manage.screen else { return };
        let page = screen.pages.last().cloned().unwrap_or(Page::Main);
        // Страница, чей список ещё не пришёл, заполнится, когда он придёт.
        screen.refill = match page {
            Page::Admin(_) => screen.admins.is_none(),
            Page::Exception(_) => screen.restricted.is_none(),
            _ => false,
        };
        let draft = &mut screen.draft;
        let mut texts = Vec::new();
        match &page {
            Page::Main => {
                texts.push((&self.manage.title, info.title.clone()));
                texts.push((&self.manage.about, info.about.clone()));
            }
            Page::Type => {
                draft.public = !info.username.is_empty();
                texts.push((&self.manage.username, info.username.clone()));
            }
            Page::Link(link) => {
                let old = screen.links.iter().flatten().find(|l| Some(&l.link) == link.as_ref()).cloned().unwrap_or_default();
                // Оставшийся срок не выставить вариантом из списка: «без изменений» — отрицательный.
                draft.expire = if old.expire == 0 { 0 } else { -old.expire };
                (draft.limit, draft.approval) = (old.limit, old.approval);
                texts.push((&self.manage.link_title, old.title));
            }
            Page::Permissions => (draft.perms, draft.slow) = (info.perms, info.slow),
            Page::Admin(user) => {
                let old = screen.admins.iter().flat_map(|a| &a.0).find(|a| a.person.id == *user);
                // Новому администратору — всё, что могу выдать, кроме назначения других и анонимности.
                draft.rights = old.map_or(info.mine.grantable() & !(admin::ADD_ADMINS | admin::ANONYMOUS), |a| a.rights);
                texts.push((&self.manage.rank, old.map(|a| a.rank.clone()).unwrap_or_default()));
            }
            Page::Exception(user) => {
                let old = screen.restricted.iter().flat_map(|r| &r.0).find(|r| r.person.id == *user);
                draft.perms = old.map_or(info.perms, |r| r.allowed);
            }
            Page::Reactions => draft.reactions = info.reactions.clone(),
            Page::Delete => texts.push((&self.manage.typed, String::new())),
            _ => {}
        }
        for (input, text) in texts {
            input.update(cx, |s, cx| s.set_value(text, window, cx));
        }
    }

    fn manage_go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let request = match &page {
            Page::Links => Some(Request::Links),
            Page::Requests => Some(Request::JoinRequests),
            Page::Admins => Some(Request::Admins),
            Page::Exceptions | Page::Banned => Some(Request::Restrictions),
            _ => None,
        };
        let Some(screen) = &mut self.manage.screen else { return };
        screen.error = None;
        screen.pages.push(page);
        if let Some(request) = request {
            self.manage_send(request);
        }
        self.manage_fill(window, cx);
        cx.notify();
    }

    /// Назад на страницу; с первой — в профиль.
    fn manage_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = &mut self.manage.screen else { return };
        screen.error = None;
        screen.pages.pop();
        if screen.pages.is_empty() {
            self.manage.screen = None;
        } else {
            self.manage_fill(window, cx);
        }
        cx.notify();
    }

    /// `true` — Esc потрачен здесь.
    pub(super) fn manage_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.manage.confirm.take().is_some() {
            cx.notify();
            return true;
        }
        if self.info_open && !self.settings_open && self.selected.is_some_and(|c| self.manage.open(c)) {
            self.manage_back(window, cx);
            return true;
        }
        false
    }

    /// Группа стала супергруппой: в списке и на экране вместо прежней — новая.
    fn manage_upgraded(&mut self, old: i64, new: Chat, window: &mut Window, cx: &mut Context<Self>) {
        let id = new.id;
        self.manage.info.remove(&old);
        let screen = self.manage.screen.as_mut().filter(|s| s.chat == old);
        let (here, then) = (screen.is_some() && self.info_open && self.selected == Some(old), screen.and_then(|s| s.then.take()));
        self.chats.retain(|c| c.id != old && c.id != id);
        self.chats.insert(0, new);
        // Ушли в другой чат, пока ждали ответа: туда не возвращаем.
        if self.selected != Some(old) {
            return;
        }
        self.open_chat(id, window, cx);
        if here {
            self.info_open = true;
            let _ = self.tg.cmds.send(Cmd::Info { chat: id });
            self.manage.asked.insert(id);
            self.manage_open(id, window, cx);
            if let Some(page) = then {
                self.manage_go(page, window, cx);
            }
        }
    }

    pub(super) fn manage_event(&mut self, chat: i64, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        let reply = match reply {
            Reply::Upgraded(new) => return self.manage_upgraded(chat, new, window, cx),
            Reply::Deleted => {
                self.manage.info.remove(&chat);
                if self.manage.open(chat) {
                    (self.manage.screen, self.manage.confirm) = (None, None);
                }
                return self.chat_gone(chat, cx);
            }
            reply => reply,
        };
        // Кого-то убрали, вернули или назначили: список участников в профиле читается заново.
        if matches!(reply, Reply::Restrictions { .. } | Reply::Admins { .. }) {
            self.groups.asked.remove(&chat);
        }
        if let Reply::Info(info) = &reply {
            if let Some(found) = self.chats.iter_mut().find(|c| c.id == chat) {
                found.name = info.title.clone();
                found.username = info.username.clone();
                found.forum = info.forum;
            }
            self.manage.info.insert(chat, info.clone());
        }
        let Some(screen) = self.manage.screen.as_mut().filter(|s| s.chat == chat) else {
            cx.notify();
            return;
        };
        // Свежие данные пришли для открытой страницы: поля берут значения с сервера.
        let fill = screen.refill
            && matches!(
                (&reply, screen.pages.last()),
                (Reply::Info(_), Some(Page::Main | Page::Type | Page::Permissions | Page::Reactions))
                    | (Reply::Admins { .. }, Some(Page::Admin(_)))
                    | (Reply::Restrictions { .. }, Some(Page::Exception(_)))
                    | (Reply::Links(_), Some(Page::Link(_)))
            );
        match reply {
            // Разобраны выше.
            Reply::Upgraded(_) | Reply::Deleted => {}
            Reply::Info(info) => {
                // Права забрали, пока экран был открыт.
                if !info.mine.manages() {
                    self.manage.screen = None;
                }
            }
            Reply::Links(links) => screen.links = Some(links),
            Reply::JoinRequests(list) => screen.requests = Some(list),
            Reply::Admins { admins, others } => screen.admins = Some((admins, others)),
            Reply::Restrictions { list, others } => screen.restricted = Some((list, others)),
            Reply::Done => {
                screen.busy = false;
                match screen.pages.last() {
                    Some(Page::Type | Page::Link(_) | Page::Permissions | Page::Admin(_) | Page::Exception(_) | Page::Reactions | Page::Pick(Pick::Ban)) => {
                        screen.pages.pop();
                    }
                    _ => {}
                }
                screen.refill = true;
            }
            Reply::Failed(error) => {
                screen.busy = false;
                screen.error = Some(error);
                screen.refill = true;
                // Список не пришёл: вместо вечной «загрузки» остаётся одна причина отказа.
                screen.links.get_or_insert_default();
                screen.requests.get_or_insert_default();
                screen.admins.get_or_insert_default();
                screen.restricted.get_or_insert_default();
            }
        }
        if fill {
            self.manage_fill(window, cx);
        }
        cx.notify();
    }

    fn manage_ask(&mut self, text: String, button: &'static str, request: Request) {
        self.manage.confirm = Some(Confirm { text, button, request });
    }

    /// Название чата для вопросов перед опасными действиями.
    fn manage_name(&self) -> String {
        let chat = self.manage.screen.as_ref().map_or(0, |s| s.chat);
        self.chats.iter().find(|c| c.id == chat).map(|c| privacy::chat_name(privacy::on(), c)).unwrap_or_default()
    }

    pub(super) fn manage_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.manage.confirm.clone();
        let (confirm, shown, open) = self.manage.leaving.sample("manage-confirm", now, theme::CONFIRM_IN, window, cx)?;
        let destructive = matches!(
            confirm.request,
            Request::DeleteLink(_) | Request::RevokeLink(_) | Request::Ban { .. } | Request::SetAdmin { rights: None, .. }
        );
        let card = mac::confirm(
            &confirm.text,
            mac::answer("manage-yes", confirm.button, destructive).on_click(cx.listener(|this, _, _, cx| {
                if let Some(confirm) = this.manage.confirm.take() {
                    this.manage_send(confirm.request);
                }
                cx.notify();
            })),
            mac::cancel("manage-no", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.manage.confirm = None;
                cx.notify();
            })),
            shown,
        );
        let view = deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element();
        Some(motion::layer(view, open))
    }

    pub(super) fn manage_pane(&mut self, chat: i64, cx: &mut Context<Self>) -> Div {
        let Some(screen) = &self.manage.screen else { return div() };
        let page = screen.pages.last().cloned().unwrap_or(Page::Main);
        let (depth, busy, error) = (screen.pages.len(), screen.busy, screen.error.clone());
        let info = self.manage.info.get(&chat).cloned();
        let title = match (&page, info.as_ref().map(|i| i.kind)) {
            (Page::Main, _) => tr("Изменить", "Edit"),
            (Page::Type, Some(Kind::Channel)) => tr("Тип канала", "Channel type"),
            (Page::Type, _) => tr("Тип группы", "Group type"),
            (Page::Links, _) => tr("Ссылки-приглашения", "Invite links"),
            (Page::Link(None), _) => tr("Новая ссылка", "New link"),
            (Page::Link(_), _) => tr("Ссылка", "Link"),
            (Page::Requests, _) => tr("Заявки на вступление", "Join requests"),
            (Page::Permissions, _) => tr("Что можно участникам", "Member permissions"),
            (Page::Admins, _) => tr("Администраторы", "Administrators"),
            (Page::Admin(_), _) => tr("Права администратора", "Admin rights"),
            (Page::Exceptions, _) => tr("Исключения", "Exceptions"),
            (Page::Exception(_), _) => tr("Права участника", "Member rights"),
            (Page::Banned, _) => tr("Чёрный список", "Banned users"),
            (Page::Reactions, _) => tr("Реакции", "Reactions"),
            (Page::Pick(_), _) => tr("Выберите участника", "Pick a member"),
            (Page::Delete, Some(Kind::Channel)) => tr("Удалить канал", "Delete channel"),
            (Page::Delete, _) => tr("Удалить группу", "Delete group"),
        };
        let mut content = Vec::new();
        if let Some(error) = error {
            content.push(div().flex_none().px_3().text_sm().text_color(c(theme::RED)).child(error).into_any_element());
        }
        match &info {
            None => content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element()),
            Some(info) => self.manage_page(&page, info, &mut content, cx),
        }
        if busy {
            content.push(mac::note(tr("Сохраняем…", "Saving…")).into_any_element());
        }
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(mac::page_header(
                title,
                mac::back_button("manage-back").on_click(cx.listener(|this, _, window, cx| this.manage_back(window, cx))),
            ))
            .child(motion::slide_in(mac::page("manage-page", content), ("manage-depth", depth)))
    }

    fn manage_page(&mut self, page: &Page, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        match page {
            Page::Main => self.manage_main(info, content, cx),
            Page::Type => self.manage_type(info, content, cx),
            Page::Links => self.manage_links(content, cx),
            Page::Link(link) => self.manage_link(link.clone(), content, cx),
            Page::Requests => self.manage_requests(content, cx),
            Page::Permissions => self.manage_permissions(info, content, cx),
            Page::Admins => self.manage_admins(info, content, cx),
            Page::Admin(user) => self.manage_admin(*user, info, content, cx),
            Page::Exceptions => self.manage_restricted(false, content, cx),
            Page::Banned => self.manage_restricted(true, content, cx),
            Page::Exception(user) => self.manage_exception(*user, info, content, cx),
            Page::Reactions => self.manage_reactions(info, content, cx),
            Page::Pick(purpose) => self.manage_pick(*purpose, content, cx),
            Page::Delete => self.manage_delete(info, content, cx),
        }
    }

    fn manage_main(&mut self, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let channel = info.kind == Kind::Channel;
        let sections = manage::sections(info.kind, info.mine);
        if sections.contains(&Section::Profile) {
            content.push(mac::field(&self.manage.title).into_any_element());
            content.push(
                mac::capsule()
                    .px_3()
                    .py_1()
                    .child(mac::plain(&self.manage.about))
                    .into_any_element(),
            );
            content.push(
                mac::primary("manage-save", tr("Сохранить название и описание", "Save name and description"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let title = this.manage.title.read(cx).value().trim().to_string();
                        let about = this.manage.about.read(cx).value().trim().to_string();
                        let Some(info) = this.manage_info() else { return };
                        if title.is_empty() {
                            if let Some(screen) = &mut this.manage.screen {
                                screen.error = Some(tr("Введите название", "Enter a name").into());
                            }
                        } else {
                            let title = (title != info.title).then_some(title);
                            let about = (about != info.about).then_some(about);
                            if title.is_some() || about.is_some() {
                                this.manage_send(Request::SetInfo { title, about });
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            content.push(mac::card(vec![entry("manage-photo", tr("Фото", "Photo"), tr("выбрать файл", "choose a file").into())
                .on_click(cx.listener(|this, _, _, cx| this.manage_photo(cx)))
                .into_any_element()])
            .into_any_element());
        }
        let mut rows = Vec::new();
        for section in sections {
            let (id, text, value, page) = match section {
                Section::Profile | Section::Topics => continue,
                Section::Type => (
                    "manage-type",
                    if channel { tr("Тип канала", "Channel type") } else { tr("Тип группы", "Group type") },
                    if info.username.is_empty() { tr("частный", "private").to_string() } else { tr("публичный", "public").to_string() },
                    Page::Type,
                ),
                Section::Links => ("manage-links", tr("Ссылки-приглашения", "Invite links"), String::new(), Page::Links),
                Section::Requests => (
                    "manage-requests",
                    tr("Заявки на вступление", "Join requests"),
                    if info.requests > 0 { info.requests.to_string() } else { String::new() },
                    Page::Requests,
                ),
                Section::Permissions => {
                    let on = manage::permission_items(info.forum);
                    let count = on.iter().filter(|(bit, _)| info.perms & bit != 0).count();
                    ("manage-perms", tr("Что можно участникам", "Member permissions"), format!("{count}/{}", on.len()), Page::Permissions)
                }
                Section::Admins => ("manage-admins", tr("Администраторы", "Administrators"), String::new(), Page::Admins),
                Section::Exceptions => ("manage-exceptions", tr("Исключения", "Exceptions"), String::new(), Page::Exceptions),
                Section::Banned => ("manage-banned", tr("Чёрный список", "Banned users"), String::new(), Page::Banned),
                Section::Reactions => (
                    "manage-reactions",
                    tr("Реакции", "Reactions"),
                    match &info.reactions {
                        Reactions::Off => tr("выключены", "off").to_string(),
                        Reactions::All => tr("все", "all").to_string(),
                        Reactions::Some(list) => list.len().to_string(),
                    },
                    Page::Reactions,
                ),
            };
            rows.push(entry(id, text, value).on_click(cx.listener(move |this, _, window, cx| this.manage_go(page.clone(), window, cx))).into_any_element());
        }
        if !rows.is_empty() {
            content.push(mac::card(rows).into_any_element());
        }
        if manage::sections(info.kind, info.mine).contains(&Section::Topics) {
            let on = info.forum;
            content.push(mac::card(vec![mac::row()
                .id("manage-topics")
                .cursor_pointer()
                .child(mac::label(tr("Темы", "Topics"), tr("Переписка делится на отдельные темы", "The chat is split into topics")))
                .child(mac::switch(on))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let name = this.manage_name();
                    if on {
                        let text = tf!("«{name}»: выключить темы? Переписка из тем соберётся в одну ленту.", "“{name}”: turn topics off? All topics merge into one feed.");
                        this.manage_ask(text, tr("Выключить", "Turn off"), Request::SetTopics(false));
                    } else {
                        this.manage_send(Request::SetTopics(true));
                    }
                    cx.notify();
                }))
                .into_any_element()])
            .into_any_element());
        }
        if info.kind == Kind::Basic && info.mine.owner {
            self.manage_locked(content, cx);
        }
        if info.mine.owner {
            let text = if channel { tr("Удалить канал", "Delete channel") } else { tr("Удалить группу", "Delete group") };
            content.push(
                mac::card(vec![entry("manage-delete", text, String::new())
                    .text_color(c(theme::RED))
                    .on_click(cx.listener(|this, _, window, cx| this.manage_go(Page::Delete, window, cx)))
                    .into_any_element()])
                .into_any_element(),
            );
        }
    }

    /// То, что есть только у супергрупп: по нажатию предлагает преобразовать и ведёт дальше.
    fn manage_locked(&mut self, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        content.push(mac::section_title(tr("Только в супергруппе", "Supergroups only")).into_any_element());
        let rows = [
            ("upgrade-type", tr("Публичная ссылка", "Public link"), Some(Page::Type)),
            ("upgrade-slow", tr("Медленный режим", "Slow mode"), Some(Page::Permissions)),
            ("upgrade-except", tr("Исключения", "Exceptions"), Some(Page::Exceptions)),
            ("upgrade-banned", tr("Чёрный список", "Banned users"), Some(Page::Banned)),
            ("upgrade-now", tr("Преобразовать в супергруппу", "Upgrade to a supergroup"), None),
        ]
        .into_iter()
        .map(|(id, text, page)| {
            entry(id, text, String::new())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let name = this.manage_name();
                    if let Some(screen) = &mut this.manage.screen {
                        screen.then = page.clone();
                    }
                    let question = tf!("«{name}»: преобразовать в супергруппу? Отменить это нельзя. Прошлые сообщения останутся выше начала новой группы.", "“{name}”: upgrade to a supergroup? This cannot be undone. Old messages stay above the start of the new group.");
                    this.manage_ask(question, tr("Преобразовать", "Upgrade"), Request::Upgrade);
                    cx.notify();
                }))
                .into_any_element()
        })
        .collect();
        content.push(mac::card(rows).into_any_element());
    }

    /// Удаление у всех: кнопка загорается, только когда набрано название.
    fn manage_delete(&mut self, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        if !info.mine.owner {
            return;
        }
        let name = self.manage_name();
        let warning = if info.kind == Kind::Channel {
            tf!("Канал «{name}» и все его публикации будут удалены у всех подписчиков. Вернуть его будет нельзя.", "The channel “{name}” and all its posts will be deleted for every subscriber. This cannot be undone.")
        } else {
            tf!("Группа «{name}» и вся переписка будут удалены у всех участников. Вернуть её будет нельзя.", "The group “{name}” and its history will be deleted for every member. This cannot be undone.")
        };
        content.push(div().flex_none().px_3().text_sm().child(warning).into_any_element());
        content.push(mac::note(&tf!("Чтобы подтвердить, введите название: {name}", "To confirm, type the name: {name}")).into_any_element());
        content.push(mac::field(&self.manage.typed).into_any_element());
        let ready = !name.is_empty() && self.manage.typed.read(cx).value().trim() == name.trim();
        content.push(
            div()
                .id("delete-yes")
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(c(theme::RED))
                .text_color(c(0xffffff))
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr("Удалить навсегда", "Delete forever"))
                .when(!ready, |d| d.opacity(0.35))
                .when(ready, |d| {
                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        this.manage_send(Request::Delete);
                        cx.notify();
                    }))
                })
                .into_any_element(),
        );
    }

    fn manage_photo(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.manage.screen.as_ref().map(|s| s.chat) else { return };
        let paths = crate::desktop::pick(cx, PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Выбрать фото", "Choose a photo").into()),
        });
        cx.spawn(async move |this, cx| {
            let Some(mut paths) = paths.await else { return };
            let Some(path) = paths.pop() else { return };
            this.update(cx, |this, cx| {
                // Пока выбирали файл, могли уйти в другой чат.
                if this.manage.open(chat) {
                    this.manage_send(Request::SetPhoto(path));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn manage_type(&mut self, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let public = screen.draft.public;
        content.push(
            options(
                "manage-kind",
                vec![(tr("Частный", "Private").into(), !public), (tr("Публичный", "Public").into(), public)],
                cx,
                |this, i| {
                    if let Some(screen) = &mut this.manage.screen {
                        screen.draft.public = i == 1;
                    }
                },
            )
            .into_any_element(),
        );
        if public {
            content.push(
                mac::capsule()
                    .px_3()
                    .py_1()
                    .flex()
                    .items_center()
                    .child(div().flex_none().text_color(c(theme::SUB)).child("t.me/"))
                    .child(div().flex_1().child(mac::plain(&self.manage.username)))
                    .into_any_element(),
            );
            content.push(mac::note(tr("Найти и вступить сможет любой. От 5 знаков: латиница, цифры и подчёркивание.", "Anyone can find and join. At least 5 characters: latin letters, digits and underscores.")).into_any_element());
        } else {
            content.push(mac::note(tr("Вступить можно только по приглашению.", "People join only by invitation.")).into_any_element());
        }
        let old = info.username.clone();
        content.push(
            mac::primary("manage-type-save", tr("Сохранить", "Save"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(public) = this.manage.screen.as_ref().map(|s| s.draft.public) else { return };
                    let new = if public { this.manage.username.read(cx).value().trim().to_string() } else { String::new() };
                    let name = this.manage_name();
                    if public && !manage::valid_username(&new) {
                        if let Some(screen) = &mut this.manage.screen {
                            screen.error = Some(tr("Такое имя не подходит", "This username is invalid").into());
                        }
                    } else if new != old {
                        let shown = if privacy::on() { "•••".to_string() } else { new.clone() };
                        let text = if new.is_empty() {
                            tf!("«{name}»: сделать частным? Публичная ссылка перестанет работать, а имя смогут занять другие.", "“{name}”: make it private? The public link stops working and others may take the name.")
                        } else if old.is_empty() {
                            tf!("«{name}»: сделать публичным по адресу t.me/{shown}? Найти и прочитать сможет любой.", "“{name}”: make it public at t.me/{shown}? Anyone will be able to find and read it.")
                        } else {
                            tf!("«{name}»: сменить адрес на t.me/{shown}? Старый перестанет работать.", "“{name}”: change the address to t.me/{shown}? The old one stops working.")
                        };
                        this.manage_ask(text, tr("Да, изменить", "Yes, change"), Request::SetUsername(new));
                    }
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    fn manage_links(&mut self, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        content.push(
            mac::primary("manage-link-new", tr("Создать ссылку", "Create a link"))
                .on_click(cx.listener(|this, _, window, cx| this.manage_go(Page::Link(None), window, cx)))
                .into_any_element(),
        );
        let Some(links) = self.manage.screen.as_ref().and_then(|s| s.links.clone()) else {
            content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
            return;
        };
        let name = self.manage_name();
        let hide = privacy::on();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        for revoked in [false, true] {
            let mut rows = Vec::new();
            for (i, l) in links.iter().filter(|l| l.revoked == revoked).enumerate() {
                let mut facts = vec![tf!("вошли: {}", "joined: {}", l.used)];
                if l.limit > 0 {
                    facts.push(tf!("из {}", "of {}", l.limit));
                }
                if l.approval {
                    facts.push(tr("по заявкам", "by request").to_string());
                }
                if l.expire > 0 {
                    facts.push(if l.expire <= now {
                        tr("срок истёк", "expired").to_string()
                    } else {
                        tf!("ещё {}", "{} left", manage::seconds_label(((l.expire - now + 59) / 60) * 60))
                    });
                }
                let shown = if hide { "t.me/+•••".to_string() } else { l.link.trim_start_matches("https://").to_string() };
                let head = if hide || l.title.is_empty() { shown.clone() } else { format!("{} · {shown}", l.title) };
                let mut row = mac::row().gap_1().child(mac::label(&head, &facts.join(" · ")));
                let link = l.link.clone();
                if revoked {
                    row = row.child(chip(("link-delete", i), tr("Удалить", "Delete"), true).on_click(cx.listener({
                        let (link, name) = (link.clone(), name.clone());
                        move |this, _, _, cx| {
                            let text = tf!("«{name}»: удалить отозванную ссылку из списка?", "“{name}”: delete the revoked link from the list?");
                            this.manage_ask(text, tr("Удалить", "Delete"), Request::DeleteLink(link.clone()));
                            cx.notify();
                        }
                    })));
                } else {
                    row = row.child(chip(("link-copy", i), tr("Копировать", "Copy"), false).on_click({
                        let link = link.clone();
                        move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(link.clone()))
                    }));
                    // У основной ссылки нет ни срока, ни ограничений.
                    if !l.permanent {
                        row = row.child(chip(("link-edit", i), tr("Изменить", "Edit"), false).on_click(cx.listener({
                            let link = link.clone();
                            move |this, _, window, cx| this.manage_go(Page::Link(Some(link.clone())), window, cx)
                        })));
                    }
                    row = row.child(chip(("link-revoke", i + if revoked { 100 } else { 0 }), tr("Отозвать", "Revoke"), true).on_click(cx.listener({
                        let (link, name) = (link.clone(), name.clone());
                        move |this, _, _, cx| {
                            let text = tf!("«{name}»: отозвать ссылку? По ней больше никто не сможет вступить.", "“{name}”: revoke the link? Nobody will be able to join with it.");
                            this.manage_ask(text, tr("Отозвать", "Revoke"), Request::RevokeLink(link.clone()));
                            cx.notify();
                        }
                    })));
                }
                rows.push(row.into_any_element());
            }
            if !rows.is_empty() {
                if revoked {
                    content.push(mac::section_title(tr("Отозванные", "Revoked")).into_any_element());
                }
                content.push(mac::card(rows).into_any_element());
            }
        }
    }

    fn manage_link(&mut self, link: Option<String>, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let (expire, limit, approval) = (screen.draft.expire, screen.draft.limit, screen.draft.approval);
        content.push(mac::field(&self.manage.link_title).into_any_element());
        content.push(mac::card(vec![mac::row()
            .id("link-approval")
            .cursor_pointer()
            .child(mac::label(tr("По заявкам", "Request to join"), tr("Каждого вступающего одобряет администратор", "An admin approves everyone who joins")))
            .child(mac::switch(approval))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(screen) = &mut this.manage.screen {
                    screen.draft.approval = !screen.draft.approval;
                    cx.notify();
                }
            }))
            .into_any_element()])
        .into_any_element());
        content.push(mac::section_title(tr("Срок действия", "Expires after")).into_any_element());
        let items = manage::EXPIRE.iter().map(|s| (if *s == 0 { tr("без срока", "never").to_string() } else { manage::seconds_label(*s) }, *s == expire)).collect();
        content.push(options("link-expire", items, cx, |this, i| {
            if let Some(screen) = &mut this.manage.screen {
                screen.draft.expire = manage::EXPIRE[i];
            }
        }).into_any_element());
        if expire < 0 {
            content.push(mac::note(tr("Срок останется прежним, пока не выбран другой.", "The expiry stays as it is until you pick another.")).into_any_element());
        }
        if !approval {
            content.push(mac::section_title(tr("Сколько людей может войти", "Number of uses")).into_any_element());
            let items = manage::USES.iter().map(|n| (if *n == 0 { tr("сколько угодно", "no limit").to_string() } else { n.to_string() }, *n == limit)).collect();
            content.push(options("link-uses", items, cx, |this, i| {
                if let Some(screen) = &mut this.manage.screen {
                    screen.draft.limit = manage::USES[i];
                }
            }).into_any_element());
        }
        content.push(
            mac::primary("link-save", if link.is_some() { tr("Сохранить", "Save") } else { tr("Создать", "Create") })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let title = this.manage.link_title.read(cx).value().trim().chars().take(32).collect();
                    let Some(screen) = &this.manage.screen else { return };
                    let d = &screen.draft;
                    // Отрицательный срок — прежний: отправляется остаток.
                    let expire_in = if d.expire < 0 {
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64);
                        (-d.expire - now).max(1)
                    } else {
                        d.expire
                    };
                    let form = LinkForm { title, expire_in, limit: d.limit, approval: d.approval };
                    let request = match &link {
                        Some(link) => Request::EditLink { link: link.clone(), form },
                        None => Request::CreateLink(form),
                    };
                    this.manage_send(request);
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    fn manage_requests(&mut self, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(list) = self.manage.screen.as_ref().and_then(|s| s.requests.clone()) else {
            content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
            return;
        };
        if list.is_empty() {
            content.push(mac::note(tr("Заявок нет", "No requests")).into_any_element());
            return;
        }
        let mut rows = Vec::new();
        for (i, (person, about)) in list.into_iter().enumerate() {
            let user = person.id;
            let who = privacy::person(privacy::on(), user, &person.name);
            let about = if privacy::on() { String::new() } else { about };
            let answer = |id: &'static str, text: &str, approve: bool, cx: &mut Context<Self>| {
                chip((id, i), text, !approve).on_click(cx.listener(move |this, click, _, cx| {
                    if motion::repeated(click) {
                        return;
                    }
                    this.manage_send(Request::AnswerJoin { user, approve });
                    cx.notify();
                }))
            };
            rows.push(
                mac::row()
                    .gap_1()
                    .child(mac::label(&who, &about))
                    .child(answer("join-yes", tr("Принять", "Accept"), true, cx))
                    .child(answer("join-no", tr("Отклонить", "Decline"), false, cx))
                    .into_any_element(),
            );
        }
        content.push(mac::card(rows).into_any_element());
    }

    /// Переключатели прав. `locked` — биты, которые менять нельзя.
    fn manage_toggles(&self, id: &'static str, items: Vec<(u32, &'static str)>, bits: u32, locked: u32, rights: bool, cx: &mut Context<Self>) -> AnyElement {
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(i, (bit, text))| {
                let fixed = locked & bit != 0;
                mac::row()
                    .id((id, i))
                    .child(div().flex_1().child(text))
                    .child(mac::switch(bits & bit != 0))
                    .when(fixed, |d| d.opacity(0.45))
                    .when(!fixed, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(screen) = &mut this.manage.screen {
                                if rights {
                                    screen.draft.rights ^= bit;
                                } else {
                                    screen.draft.perms ^= bit;
                                }
                                cx.notify();
                            }
                        }))
                    })
                    .into_any_element()
            })
            .collect();
        mac::card(rows).into_any_element()
    }

    fn manage_permissions(&mut self, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let (perms, slow) = (screen.draft.perms, screen.draft.slow);
        content.push(self.manage_toggles("perm", manage::permission_items(info.forum), perms, 0, false, cx));
        if info.kind == Kind::Supergroup {
            content.push(mac::section_title(tr("Медленный режим", "Slow mode")).into_any_element());
            let items = manage::SLOW.iter().map(|s| (manage::seconds_label(i64::from(*s)), *s == slow)).collect();
            content.push(options("slow", items, cx, |this, i| {
                if let Some(screen) = &mut this.manage.screen {
                    screen.draft.slow = manage::SLOW[i];
                }
            }).into_any_element());
            content.push(mac::note(tr("Как часто участник может отправлять сообщения.", "How often a member may send a message.")).into_any_element());
        }
        content.push(
            mac::primary("perm-save", tr("Сохранить", "Save"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let Some(screen) = &this.manage.screen else { return };
                    let (perms, slow) = (screen.draft.perms, screen.draft.slow);
                    this.manage_send(Request::SetPermissions { perms, slow });
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    fn manage_admins(&mut self, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let can_add = info.mine.has(admin::ADD_ADMINS) && (info.kind != Kind::Basic || info.mine.owner);
        if can_add {
            content.push(
                mac::primary("admin-add", tr("Назначить администратора", "Add an administrator"))
                    .on_click(cx.listener(|this, _, window, cx| this.manage_go(Page::Pick(Pick::Admin), window, cx)))
                    .into_any_element(),
            );
        }
        let Some((admins, _)) = self.manage.screen.as_ref().and_then(|s| s.admins.clone()) else {
            content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
            return;
        };
        let rows: Vec<AnyElement> = admins
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let user = a.person.id;
                let who = privacy::person(privacy::on(), user, &a.person.name);
                let who = if a.is_me { tf!("{who} (вы)", "{who} (you)") } else { who };
                let role = if a.owner { tr("владелец", "owner").to_string() } else if privacy::on() { String::new() } else { a.rank.clone() };
                let editable = can_add && !a.owner && !a.is_me && (a.editable || info.mine.owner);
                let row = mac::row().id(("admin", i)).child(mac::label(&who, &role));
                if editable {
                    row.cursor_pointer()
                        .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
                        .on_click(cx.listener(move |this, _, window, cx| this.manage_go(Page::Admin(user), window, cx)))
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect();
        if !rows.is_empty() {
            content.push(mac::card(rows).into_any_element());
        }
    }

    /// Имя человека из загруженных списков.
    fn manage_person(&self, user: i64) -> String {
        let Some(screen) = &self.manage.screen else { return String::new() };
        let admins = screen.admins.iter().flat_map(|(a, o)| a.iter().map(|a| &a.person).chain(o));
        let restricted = screen.restricted.iter().flat_map(|(r, o)| r.iter().map(|r| &r.person).chain(o));
        let found = admins.chain(restricted).find(|p| p.id == user);
        privacy::person(privacy::on(), user, found.map_or("", |p| &p.name))
    }

    fn manage_admin(&mut self, user: i64, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let bits = screen.draft.rights;
        let promoted = screen.admins.iter().flat_map(|a| &a.0).any(|a| a.person.id == user);
        let who = self.manage_person(user);
        content.push(div().flex_none().px_3().font_weight(FontWeight::SEMIBOLD).child(who.clone()).into_any_element());
        // В обычной группе права у всех администраторов одинаковые.
        if info.kind == Kind::Basic {
            content.push(mac::note(tr("В обычной группе у администраторов одинаковые права.", "In a basic group all admins have the same rights.")).into_any_element());
        } else {
            let locked = !info.mine.grantable();
            content.push(self.manage_toggles("right", manage::admin_items(info.kind, info.forum), bits, locked, true, cx));
            content.push(mac::field(&self.manage.rank).into_any_element());
        }
        let name = self.manage_name();
        let basic = info.kind == Kind::Basic;
        content.push(
            mac::primary("admin-save", if promoted { tr("Сохранить", "Save") } else { tr("Назначить", "Promote") })
                .on_click(cx.listener({
                    let (who, name) = (who.clone(), name.clone());
                    move |this, _, _, cx| {
                        let rank = this.manage.rank.read(cx).value().trim().chars().take(16).collect::<String>();
                        let Some(rights) = this.manage.screen.as_ref().map(|s| s.draft.rights) else { return };
                        let request = Request::SetAdmin { user, rights: Some(rights), rank };
                        if promoted {
                            this.manage_send(request);
                        } else {
                            let text = tf!("«{name}»: назначить администратором участника {who}?", "“{name}”: make {who} an administrator?");
                            this.manage_ask(text, tr("Назначить", "Promote"), request);
                        }
                        cx.notify();
                    }
                }))
                .when(basic && promoted, |d| d.hidden())
                .into_any_element(),
        );
        if promoted {
            content.push(
                mac::link("admin-remove", tr("Снять администратора", "Remove administrator"))
                    .text_color(c(theme::RED))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let text = tf!("«{name}»: снять администратора {who}?", "“{name}”: remove {who} from administrators?");
                        this.manage_ask(text, tr("Снять", "Demote"), Request::SetAdmin { user, rights: None, rank: String::new() });
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
    }

    /// Исключения (`banned == false`) или чёрный список.
    fn manage_restricted(&mut self, banned: bool, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let purpose = if banned { Pick::Ban } else { Pick::Exception };
        content.push(
            mac::primary("restrict-add", if banned { tr("Заблокировать участника", "Ban a member") } else { tr("Добавить исключение", "Add an exception") })
                .on_click(cx.listener(move |this, _, window, cx| this.manage_go(Page::Pick(purpose), window, cx)))
                .into_any_element(),
        );
        let Some((list, _)) = self.manage.screen.as_ref().and_then(|s| s.restricted.clone()) else {
            content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
            return;
        };
        let name = self.manage_name();
        let rows: Vec<AnyElement> = list
            .into_iter()
            .filter(|r| r.banned == banned)
            .enumerate()
            .map(|(i, r)| {
                let user = r.person.id;
                let who = privacy::person(privacy::on(), user, &r.person.name);
                if banned {
                    let text = tf!("«{name}»: разблокировать {who}?", "“{name}”: unban {who}?");
                    mac::row()
                        .child(mac::label(&who, ""))
                        .child(chip(("unban", i), tr("Разблокировать", "Unban"), false).on_click(cx.listener(move |this, _, _, cx| {
                            this.manage_ask(text.clone(), tr("Разблокировать", "Unban"), Request::Unban { user });
                            cx.notify();
                        })))
                        .into_any_element()
                } else {
                    let denied: Vec<&str> = manage::permission_items(true).into_iter().filter(|(bit, _)| r.allowed & bit == 0).map(|(_, t)| t).collect();
                    let hint = tf!("нельзя: {}", "not allowed: {}", denied.join(", ").to_lowercase());
                    mac::row()
                        .id(("exception", i))
                        .cursor_pointer()
                        .child(mac::label(&who, &hint))
                        .child(mac::icon(IconName::ChevronRight, 15., theme::SUB))
                        .on_click(cx.listener(move |this, _, window, cx| this.manage_go(Page::Exception(user), window, cx)))
                        .into_any_element()
                }
            })
            .collect();
        if rows.is_empty() {
            content.push(mac::note(tr("Здесь никого нет", "Nobody here")).into_any_element());
        } else {
            content.push(mac::card(rows).into_any_element());
        }
    }

    fn manage_exception(&mut self, user: i64, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let bits = screen.draft.perms;
        let listed = screen.restricted.iter().flat_map(|r| &r.0).any(|r| r.person.id == user);
        let who = self.manage_person(user);
        content.push(div().flex_none().px_3().font_weight(FontWeight::SEMIBOLD).child(who.clone()).into_any_element());
        // Запрещённое всем одному человеку не разрешить.
        content.push(self.manage_toggles("except", manage::permission_items(info.forum), bits & info.perms, !info.perms, false, cx));
        content.push(
            mac::primary("except-save", tr("Сохранить", "Save"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(screen) = &this.manage.screen else { return };
                    let Some(info) = this.manage.info.get(&screen.chat) else { return };
                    // Ничего сверх общих запретов — значит, исключения нет.
                    let allowed = if screen.draft.perms & info.perms == info.perms { allow::ALL } else { screen.draft.perms };
                    this.manage_send(Request::Restrict { user, allowed });
                    cx.notify();
                }))
                .into_any_element(),
        );
        if listed {
            content.push(
                mac::link("except-remove", tr("Убрать исключение", "Remove the exception"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.manage_send(Request::Restrict { user, allowed: allow::ALL });
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let name = self.manage_name();
        content.push(
            mac::link("except-ban", tr("Удалить и заблокировать", "Remove and ban"))
                .text_color(c(theme::RED))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let text = tf!("«{name}»: удалить и заблокировать {who}? Вернуться по ссылке не получится.", "“{name}”: remove and ban {who}? They cannot return by a link.");
                    this.manage_ask(text, tr("Заблокировать", "Ban"), Request::Ban { user });
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    fn manage_pick(&mut self, purpose: Pick, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let people = match purpose {
            Pick::Admin => screen.admins.as_ref().map(|a| a.1.clone()),
            _ => screen.restricted.as_ref().map(|r| r.1.clone()),
        };
        let Some(people) = people else {
            content.push(mac::note(tr("Загрузка…", "Loading…")).into_any_element());
            return;
        };
        if people.is_empty() {
            content.push(mac::note(tr("Выбрать некого", "Nobody to pick")).into_any_element());
            return;
        }
        let name = self.manage_name();
        let rows = people
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let user = p.id;
                let who = privacy::person(privacy::on(), user, &p.name);
                let name = name.clone();
                mac::row()
                    .id(("pick-member", i))
                    .justify_start()
                    .gap_3()
                    .cursor_pointer()
                    .child(mac::avatar(user, &who, None, 30.))
                    .child(div().flex_1().min_w_0().truncate().child(who.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if purpose == Pick::Ban {
                            let text = tf!("«{name}»: удалить и заблокировать {who}? Вернуться по ссылке не получится.", "“{name}”: remove and ban {who}? They cannot return by a link.");
                            this.manage_ask(text, tr("Заблокировать", "Ban"), Request::Ban { user });
                            cx.notify();
                            return;
                        }
                        // Выбранный заменяет собой список: «Назад» с его страницы ведёт к разделу.
                        if let Some(screen) = &mut this.manage.screen {
                            screen.pages.pop();
                        }
                        let page = if purpose == Pick::Admin { Page::Admin(user) } else { Page::Exception(user) };
                        this.manage_go(page, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        content.push(mac::card(rows).into_any_element());
    }

    fn manage_reactions(&mut self, info: &Info, content: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let Some(screen) = &self.manage.screen else { return };
        let chosen = screen.draft.reactions.clone();
        let channel = info.kind == Kind::Channel;
        let mut kinds = vec![(tr("Выключены", "Off"), Reactions::Off), (tr("Выбранные", "Selected"), Reactions::Some(info.emojis.clone()))];
        // У канала «всех» реакций нет: только список.
        if !channel {
            kinds.push((tr("Все", "All"), Reactions::All));
        }
        let items = kinds.iter().map(|(t, r)| (t.to_string(), std::mem::discriminant(r) == std::mem::discriminant(&chosen))).collect();
        let values: Vec<Reactions> = kinds.into_iter().map(|k| k.1).collect();
        content.push(options("react-kind", items, cx, move |this, i| {
            if let Some(screen) = &mut this.manage.screen {
                if std::mem::discriminant(&screen.draft.reactions) != std::mem::discriminant(&values[i]) {
                    screen.draft.reactions = values[i].clone();
                }
            }
        }).into_any_element());
        if let Reactions::Some(list) = &chosen {
            let mut grid = div().flex_none().flex().flex_wrap().gap_1();
            for (i, emoji) in info.emojis.iter().enumerate() {
                let on = list.contains(emoji);
                let emoji = emoji.clone();
                grid = grid.child(
                    div()
                        .id(("react", i))
                        .size(px(40.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .text_size(px(20.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(c(theme::DIALOG_ACTIVE)))
                        .when(!on, |d| d.opacity(0.4))
                        .child(emoji.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Draft { reactions: Reactions::Some(list), .. }) = this.manage.screen.as_mut().map(|s| &mut s.draft) {
                                match list.iter().position(|e| *e == emoji) {
                                    Some(at) => {
                                        list.remove(at);
                                    }
                                    None => list.push(emoji.clone()),
                                }
                                cx.notify();
                            }
                        })),
                );
            }
            content.push(grid.into_any_element());
        }
        content.push(
            mac::primary("react-save", tr("Сохранить", "Save"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let Some(chosen) = this.manage.screen.as_ref().map(|s| s.draft.reactions.clone()) else { return };
                    this.manage_send(Request::SetReactions(chosen));
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    /// CIEL_DEMO_MANAGE=main|type|links|link|requests|perms|admins|admin|exceptions|banned|reactions:
    /// открывает экран без щелчков, чтобы снять его в демо. CIEL_DEMO_CHAT — номер чата.
    pub(super) fn manage_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(page) = std::env::var("CIEL_DEMO_MANAGE") else { return };
        if std::env::var_os("CIEL_DEMO").is_none() || self.manage.screen.is_some() {
            return;
        }
        let chat = std::env::var("CIEL_DEMO_CHAT").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
        self.open_chat(chat, window, cx);
        self.info_open = true;
        let _ = self.tg.cmds.send(Cmd::Info { chat });
        self.manage.asked.insert(chat);
        self.manage_open(chat, window, cx);
        let page = match page.as_str() {
            "type" => Page::Type,
            "links" => Page::Links,
            "link" => Page::Link(None),
            "requests" => Page::Requests,
            "perms" => Page::Permissions,
            "admins" => Page::Admins,
            "admin" => Page::Admin(100),
            "exceptions" => Page::Exceptions,
            "banned" => Page::Banned,
            "reactions" => Page::Reactions,
            "delete" => Page::Delete,
            "profile" => {
                self.manage.screen = None;
                return;
            }
            _ => return,
        };
        // Праву администратора нужен загруженный список.
        if matches!(page, Page::Admin(_)) {
            self.manage_go(Page::Admins, window, cx);
        }
        self.manage_go(page, window, cx);
    }
}
