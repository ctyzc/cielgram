//! Устройства, приватность и чёрный список: карточки в разделе «Конфиденциальность»,
//! их страницы, кнопка в профиле и вопросы перед необратимым.

use gpui_kit::{
    assets::IconName,
    component::input::{Input, InputState},
    *,
};

use super::{Cielgram, mac, motion};
use crate::{
    account::{self, Area, Audience, Key, Request, State, Who},
    lang::tr,
    model::{ChatKind, Cmd},
    privacy,
    theme::{self, c},
};

/// Номер раздела «Конфиденциальность» в настройках.
pub(super) const SECTION: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Page {
    Devices,
    Key(Key),
    /// Выбор, кого добавить в исключения; `true` — «всегда разрешать».
    Pick(Key, bool),
    Blocked,
}

#[derive(Clone)]
struct Confirm {
    text: String,
    button: &'static str,
    request: Request,
}

pub(super) struct Account {
    pub state: State,
    pub page: Option<Page>,
    confirm: Option<Confirm>,
    /// Закрытый вопрос ещё гаснет.
    leaving: motion::Leaving<Confirm>,
    /// Значения уже спрошены, пока настройки открыты.
    asked: bool,
    search: Entity<InputState>,
}

impl Account {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Cielgram>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Поиск", "Search")));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self { state: State::default(), page: None, confirm: None, leaving: Default::default(), asked: false, search }
    }

    /// Настройки закрыты: в следующий раз значения спрашиваются заново.
    pub(super) fn settings_closed(&mut self) {
        self.page = None;
        self.asked = false;
    }

    pub(super) fn covering(&self) -> bool {
        self.confirm.is_some()
    }

    /// Esc или щелчок мимо: вопрос снимается без действия.
    pub(super) fn dismiss(&mut self) -> bool {
        self.confirm.take().is_some()
    }
}

fn chevron_row(id: impl Into<ElementId>, title: &str, value: String) -> Stateful<Div> {
    mac::row()
        .id(id)
        .cursor_pointer()
        .child(mac::label(title, ""))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_color(c(theme::SUB))
                .child(value)
                .child(mac::icon(IconName::ChevronRight, 15., theme::SUB)),
        )
}

/// Маленькое действие справа в строке.
fn small(id: impl Into<ElementId>, text: &str, color: u32) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px_2()
        .rounded(px(8.))
        .text_sm()
        .text_color(c(color))
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_ACTIVE)))
        .child(text.to_string())
}

/// Щелчок, открывающий страницу.
fn open(cx: &mut Context<Cielgram>, page: Page) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _: &ClickEvent, window, cx| this.open_account(page, window, cx))
}

fn count(n: Option<usize>) -> String {
    n.map_or_else(|| "…".into(), |n| n.to_string())
}

fn loading() -> AnyElement {
    mac::note(tr("Загрузка…", "Loading…")).into_any_element()
}

/// Отказ сервера по этой части, красным.
fn refusal(state: &State, area: Area) -> Option<AnyElement> {
    let error = state.errors.get(&area)?;
    Some(div().px_3().text_xs().text_color(c(theme::RED)).child(tf!("Не получилось: {error}", "Failed: {error}")).into_any_element())
}

impl Cielgram {
    fn account_request(&mut self, request: Request) {
        let state = &mut self.account.state;
        let area = match &request {
            Request::Sessions => Area::Sessions,
            Request::EndSession { .. } | Request::EndOthers => {
                state.ending = true;
                Area::Sessions
            }
            Request::Privacy { key } => Area::Privacy(*key),
            Request::SetPrivacy { key, rules } => {
                state.pending.insert(*key, rules.clone());
                Area::Privacy(*key)
            }
            Request::Contacts => Area::Contacts,
            Request::Blocked | Request::Unblock { .. } => Area::Blocked,
            Request::Status { chat } | Request::Block { chat } => Area::Profile(*chat),
        };
        state.errors.remove(&area);
        let _ = self.tg.cmds.send(Cmd::Account(request));
    }

    fn open_account(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.account.page = Some(page);
        match page {
            Page::Devices => self.account_request(Request::Sessions),
            Page::Key(key) => {
                self.account_request(Request::Privacy { key });
                if key == Key::Phone {
                    self.account_request(Request::Privacy { key: Key::FindByPhone });
                }
            }
            Page::Pick(..) => {
                self.account.search.update(cx, |s, cx| s.set_value("", window, cx));
                self.account_request(Request::Contacts);
            }
            Page::Blocked => self.account_request(Request::Blocked),
        }
        cx.notify();
    }

    fn ask(&mut self, text: String, button: &'static str, request: Request, cx: &mut Context<Self>) {
        self.account.confirm = Some(Confirm { text, button, request });
        cx.notify();
    }

    /// Карточки аккаунта под местными переключателями раздела.
    pub(super) fn account_cards(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // До входа спрашивать нечего.
        if !matches!(self.phase, crate::model::Phase::Ready { .. }) {
            return Vec::new();
        }
        if !self.account.asked {
            self.account.asked = true;
            self.account_request(Request::Sessions);
            self.account_request(Request::Blocked);
            for key in Key::ALL.into_iter().chain([Key::FindByPhone]) {
                self.account_request(Request::Privacy { key });
            }
        }
        let state = &self.account.state;
        let mut list = vec![
            mac::section_title(tr("Аккаунт Telegram", "Telegram account")).into_any_element(),
            mac::card(vec![
                chevron_row("acc-devices", tr("Устройства", "Devices"), count(state.sessions.as_ref().map(Vec::len))).on_click(open(cx, Page::Devices)).into_any_element(),
                chevron_row("acc-blocked", tr("Чёрный список", "Blocked users"), count(state.blocked.as_ref().map(Vec::len))).on_click(open(cx, Page::Blocked)).into_any_element(),
            ])
            .into_any_element(),
            mac::section_title(tr("Приватность", "Privacy")).into_any_element(),
        ];
        let rows = Key::ALL
            .into_iter()
            .enumerate()
            .map(|(i, key)| {
                let value = match state.shown(key) {
                    Some(rules) => rules.summary(),
                    None if state.errors.contains_key(&Area::Privacy(key)) => tr("ошибка", "error").into(),
                    None => "…".into(),
                };
                chevron_row(("acc-key", i), key.title(), value).on_click(open(cx, Page::Key(key))).into_any_element()
            })
            .collect();
        list.push(mac::card(rows).into_any_element());
        list.extend([Area::Sessions, Area::Blocked].into_iter().filter_map(|a| refusal(state, a)));
        list
    }

    /// Страница поверх раздела настроек.
    pub(super) fn account_pane(&mut self, page: Page, cx: &mut Context<Self>) -> Div {
        let (title, content) = match page {
            Page::Devices => (tr("Устройства", "Devices"), self.devices_page(cx)),
            Page::Key(key) => (key.title(), self.key_page(key, cx)),
            Page::Pick(key, allow) => (
                if allow { tr("Всегда разрешать", "Always allow") } else { tr("Никогда не разрешать", "Never allow") },
                self.pick_page(key, allow, cx),
            ),
            Page::Blocked => (tr("Чёрный список", "Blocked users"), self.blocked_page(cx)),
        };
        let back = match page {
            Page::Pick(key, _) => Some(Page::Key(key)),
            _ => None,
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(mac::page_header(
                title,
                mac::round_button("account-back", IconName::ChevronLeft, false).occlude().on_click(cx.listener(move |this, _, _, cx| {
                    this.account.page = back;
                    cx.notify();
                })),
            ))
            // Другая страница проявляется, как и разделы настроек.
            .child(motion::enter(mac::page("account-page", content), ElementId::Name(format!("account-{page:?}").into()), theme::FADE, |el, t| el.opacity(t)))
    }

    fn devices_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = &self.account.state;
        let hide = privacy::on();
        let mut out: Vec<AnyElement> = refusal(state, Area::Sessions).into_iter().collect();
        let Some(list) = &state.sessions else {
            if out.is_empty() {
                out.push(loading());
            }
            return out;
        };
        let ending = state.ending;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let when = |active: i64| {
            let day = |t: i64| (t + crate::model::local_offset_secs()).div_euclid(86400);
            if day(active) == day(now) { crate::model::fmt_time_short(active) } else { crate::model::fmt_date(active) }
        };
        let line = |text: String| div().text_xs().text_color(c(theme::SUB)).child(text);
        let row = |i: usize, s: &account::Session, cx: &mut Context<Self>| {
            let seen = if s.current { tr("в сети", "online").to_string() } else { when(s.active) };
            let mut about = div().flex_1().min_w_0().child(div().truncate().child(s.app.clone())).child(line(s.device.clone()));
            let place = s.place(hide);
            about = about.child(line(if place.is_empty() { seen } else { format!("{place} · {seen}") }));
            if s.incomplete {
                about = about.child(div().text_xs().text_color(c(theme::RED)).child(tr("Вход не завершён: не введён облачный пароль", "Sign-in not finished: cloud password not entered")));
            }
            let mut row = mac::row().child(about);
            if !s.current && !ending {
                let session = s.clone();
                row = row.child(small(("acc-end", i), tr("Завершить", "Terminate"), theme::RED).on_click(cx.listener(move |this, _, _, cx| {
                    let text = account::confirm_end(&session, privacy::on());
                    this.ask(text, tr("Завершить сеанс", "Terminate session"), Request::EndSession { hash: session.hash }, cx);
                })));
            }
            row.into_any_element()
        };
        out.push(mac::section_title(tr("Этот сеанс", "This session")).into_any_element());
        out.push(mac::card(list.iter().enumerate().filter(|(_, s)| s.current).map(|(i, s)| row(i, s, cx)).collect()).into_any_element());
        let others: Vec<AnyElement> = list.iter().enumerate().filter(|(_, s)| !s.current).map(|(i, s)| row(i, s, cx)).collect();
        if others.is_empty() {
            out.push(mac::note(tr("Других сеансов нет.", "No other sessions.")).into_any_element());
            return out;
        }
        if !ending {
            out.push(
                mac::card(vec![
                    mac::row()
                        .id("acc-end-all")
                        .cursor_pointer()
                        .text_color(c(theme::RED))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(list) = &this.account.state.sessions else { return };
                            let text = account::confirm_end_others(list, privacy::on());
                            this.ask(text, tr("Завершить все остальные", "Terminate all others"), Request::EndOthers, cx);
                        }))
                        .child(mac::label(tr("Завершить все другие сеансы", "Terminate all other sessions"), ""))
                        .into_any_element(),
                ])
                .into_any_element(),
            );
        }
        out.push(mac::section_title(tr("Активные сеансы", "Active sessions")).into_any_element());
        out.push(mac::card(others).into_any_element());
        out
    }

    fn who_name(&self, who: Who) -> String {
        let (Who::User(id) | Who::Chat(id)) = who;
        let name = self.account.state.names.get(&who).cloned().unwrap_or_else(|| format!("id {id}"));
        privacy::person(privacy::on(), id, &name)
    }

    fn key_page(&mut self, key: Key, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = &self.account.state;
        let mut out: Vec<AnyElement> = refusal(state, Area::Privacy(key)).into_iter().collect();
        let Some(rules) = state.shown(key).cloned() else {
            if out.is_empty() {
                out.push(loading());
            }
            return out;
        };
        let busy = state.pending.contains_key(&key);
        out.push(mac::section_title(key.question()).into_any_element());
        out.push(self.choices_card(key, &rules, cx));
        if busy {
            out.push(mac::note(tr("Сохраняется…", "Saving…")).into_any_element());
        }
        // Пока номер не виден никому, отдельно решается, кто найдёт по нему.
        if key == Key::Phone && rules.audience == Audience::Nobody {
            let state = &self.account.state;
            out.push(mac::section_title(Key::FindByPhone.question()).into_any_element());
            out.extend(refusal(state, Area::Privacy(Key::FindByPhone)));
            match state.shown(Key::FindByPhone).cloned() {
                Some(find) => out.push(self.choices_card(Key::FindByPhone, &find, cx)),
                None => out.push(loading()),
            }
        }
        // Имеют смысл только те исключения, что расходятся с общим выбором.
        for allow in [true, false] {
            if rules.audience == if allow { Audience::Everybody } else { Audience::Nobody } {
                continue;
            }
            out.push(mac::section_title(if allow { tr("Всегда разрешать", "Always allow") } else { tr("Никогда не разрешать", "Never allow") }).into_any_element());
            let list = if allow { &rules.allow } else { &rules.deny };
            let mut rows: Vec<AnyElement> = list
                .iter()
                .enumerate()
                .map(|(i, &who)| {
                    let mut name = self.who_name(who);
                    if matches!(who, Who::Chat(_)) {
                        name = tf!("Участники: {name}", "Members of {name}");
                    }
                    let next = rules.without(who);
                    let mut row = mac::row().child(mac::label(&name, ""));
                    if !busy {
                        row = row.child(small((if allow { "acc-drop-allow" } else { "acc-drop-deny" }, i), tr("Убрать", "Remove"), theme::SUB).on_click(cx.listener(move |this, _, _, cx| {
                            this.account_request(Request::SetPrivacy { key, rules: next.clone() });
                            cx.notify();
                        })));
                    }
                    row.into_any_element()
                })
                .collect();
            if !busy {
                rows.push(
                    chevron_row(if allow { "acc-add-allow" } else { "acc-add-deny" }, tr("Добавить…", "Add…"), String::new())
                        .on_click(cx.listener(move |this, _, window, cx| this.open_account(Page::Pick(key, allow), window, cx)))
                        .into_any_element(),
                );
            }
            out.push(mac::card(rows).into_any_element());
        }
        out
    }

    /// Варианты «кто» с отметкой у нынешнего.
    fn choices_card(&self, key: Key, rules: &account::Rules, cx: &mut Context<Self>) -> AnyElement {
        let choices = key
            .choices()
            .iter()
            .enumerate()
            .map(|(i, &audience)| {
                let mut row = mac::row().id((if key == Key::FindByPhone { "acc-find" } else { "acc-audience" }, i)).cursor_pointer().child(mac::label(audience.title(), ""));
                if rules.audience == audience {
                    row = row.child(mac::icon(IconName::Check, 16., theme::FG));
                }
                let next = account::Rules { audience, ..rules.clone() };
                row.on_click(cx.listener(move |this, _, _, cx| {
                    let state = &this.account.state;
                    if !state.pending.contains_key(&key) && state.rules.get(&key) != Some(&next) {
                        this.account_request(Request::SetPrivacy { key, rules: next.clone() });
                        cx.notify();
                    }
                }))
                .into_any_element()
            })
            .collect();
        mac::card(choices).into_any_element()
    }

    /// Контакты и группы, которых в этом списке ещё нет.
    fn pick_page(&mut self, key: Key, allow: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = &self.account.state;
        let mut out: Vec<AnyElement> = refusal(state, Area::Contacts).into_iter().collect();
        let Some(rules) = state.rules.get(&key).cloned() else {
            out.push(loading());
            return out;
        };
        let hide = privacy::on();
        let query = self.account.search.read(cx).value().to_lowercase();
        let groups = self
            .chats
            .iter()
            .filter(|ch| ch.kind == ChatKind::Group)
            .map(|ch| (Who::Chat(account::bare_chat(ch.id)), ch.name.clone()));
        let people = state.contacts.iter().flatten().map(|p| (Who::User(p.id), p.name.clone()));
        let taken = if allow { &rules.allow } else { &rules.deny };
        let found: Vec<(Who, String)> = people.chain(groups).filter(|(who, name)| !taken.contains(who) && name.to_lowercase().contains(&query)).take(200).collect();
        out.push(mac::capsule().px_3().py_1().child(Input::new(&self.account.search).appearance(false).bordered(false)).into_any_element());
        if state.contacts.is_none() && out.len() == 1 {
            out.push(loading());
        }
        if found.is_empty() {
            return out;
        }
        let rows = found
            .into_iter()
            .enumerate()
            .map(|(i, (who, name))| {
                let (Who::User(id) | Who::Chat(id)) = who;
                let shown = privacy::person(hide, id, &name);
                let text = if matches!(who, Who::Chat(_)) { tf!("Участники: {shown}", "Members of {shown}") } else { shown };
                let next = rules.with(who, allow);
                mac::row()
                    .id(("acc-pick", i))
                    .cursor_pointer()
                    .child(mac::label(&text, ""))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.account.state.names.insert(who, name.clone());
                        this.account_request(Request::SetPrivacy { key, rules: next.clone() });
                        this.account.page = Some(Page::Key(key));
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        out.push(mac::card(rows).into_any_element());
        out
    }

    fn blocked_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let state = &self.account.state;
        let mut out: Vec<AnyElement> = refusal(state, Area::Blocked).into_iter().collect();
        let Some(list) = &state.blocked else {
            if out.is_empty() {
                out.push(loading());
            }
            return out;
        };
        out.push(mac::note(tr("Заблокированные не могут писать вам и звонить. Заблокировать можно из профиля.", "Blocked users cannot message or call you. Block someone from their profile.")).into_any_element());
        if list.is_empty() {
            out.push(mac::note(tr("Список пуст.", "The list is empty.")).into_any_element());
            return out;
        }
        let rows = list
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let id = p.id;
                mac::row()
                    .child(mac::label(&privacy::person(privacy::on(), id, &p.name), ""))
                    .child(small(("acc-unblock", i), tr("Разблокировать", "Unblock"), theme::SUB).on_click(cx.listener(move |this, click, _, cx| {
                        if motion::repeated(click) {
                            return;
                        }
                        this.account_request(Request::Unblock { id });
                        cx.notify();
                    })))
                    .into_any_element()
            })
            .collect();
        out.push(mac::card(rows).into_any_element());
        out
    }

    /// «Заблокировать» в профиле личного чата и бота.
    pub(super) fn block_card(&mut self, chat: i64, title: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let person = self.chats.iter().any(|c| c.id == chat && matches!(c.kind, ChatKind::Contact | ChatKind::NonContact | ChatKind::Bot));
        if !person {
            return Vec::new();
        }
        if !self.account.state.status.contains_key(&chat) {
            self.account.state.status.insert(chat, None);
            self.account_request(Request::Status { chat });
        }
        let mut out = Vec::new();
        if let Some(Some(Some(blocked))) = self.account.state.status.get(&chat).copied() {
            let text = if blocked { tr("Разблокировать", "Unblock") } else { tr("Заблокировать", "Block") };
            let name = title.to_string();
            out.push(
                mac::card(vec![
                    mac::row()
                        .id("profile-block")
                        .cursor_pointer()
                        .text_color(c(if blocked { theme::FG } else { theme::RED }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if blocked {
                                this.account_request(Request::Unblock { id: chat });
                                cx.notify();
                            } else {
                                this.ask(account::confirm_block(&name), tr("Заблокировать", "Block"), Request::Block { chat }, cx);
                            }
                        }))
                        .child(mac::label(text, ""))
                        .into_any_element(),
                ])
                .into_any_element(),
            );
        }
        // Отказ разблокировать приходит на чёрный список: в профиле показываем и его.
        out.extend([Area::Profile(chat), Area::Blocked].into_iter().filter_map(|a| refusal(&self.account.state, a)));
        out
    }

    /// Вопрос перед завершением сеанса и блокировкой.
    pub(super) fn account_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.account.confirm.clone();
        let (confirm, shown, open) = self.account.leaving.sample("account-confirm", now, theme::BOX, window, cx)?;
        let (text, button) = (confirm.text, confirm.button);
        let lines = text.lines().map(|l| div().child(l.to_string()));
        let card = mac::sheet(380.)
            .child(div().w_full().flex().flex_col().gap_1().text_center().children(lines))
            .child(mac::primary("acc-confirm-yes", button).on_click(cx.listener(|this, _, _, cx| {
                if let Some(confirm) = this.account.confirm.take() {
                    this.account_request(confirm.request);
                }
                cx.notify();
            })))
            .child(mac::link("acc-confirm-no", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.account.dismiss();
                cx.notify();
            })));
        let dialog = deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element();
        Some(motion::layer(dialog, open))
    }
}
