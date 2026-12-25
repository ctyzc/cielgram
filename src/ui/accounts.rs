//! Переключатель аккаунтов в боковой панели настроек и оболочка окна, которая меняет открытый
//! аккаунт: старый поток Telegram останавливается, а экран и всё его состояние создаются заново.
//! Черновики переживают переключение здесь, а неоткрытые аккаунты слушает `tg::background`.

use std::collections::HashMap;

use crate::lang::tr;
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac, motion};
use crate::accounts::{self, Account, Accounts};
use crate::calls::engine::Update as Call;
use crate::model::{Cmd, Drafts};
use crate::tg::{self, background::Watch};
use crate::theme::{self, c};

/// Просьбы экрана к оболочке.
pub enum Action {
    Switch(u32),
    Add,
    SignedIn(String),
    SignedOut,
    /// Передумали переключаться во время звонка.
    Stay,
}

impl EventEmitter<Action> for Cielgram {}

/// Что экран знает об аккаунтах.
#[derive(Default)]
pub(super) struct Bar {
    /// Где лежат папки аккаунтов (`None` в демо): оттуда берутся их фото.
    root: Option<std::path::PathBuf>,
    list: Vec<Account>,
    current: u32,
    /// Непрочитанные неоткрытых аккаунтов.
    unread: HashMap<u32, u32>,
    /// Спрашиваем, точно ли выйти.
    pub(super) leaving: bool,
    /// Нажали «Выйти», ждём ответ сервера.
    pending: bool,
    /// Нажали другой аккаунт (`Some(номер)`) или «Добавить» (`None`) во время звонка: спрашиваем.
    switching: Option<Option<u32>>,
    /// Почему выйти не вышло.
    note: Option<String>,
}

impl Bar {
    /// Имя открытого аккаунта, если оно известно.
    pub(super) fn current_name(&self) -> Option<String> {
        self.list.iter().find(|a| a.id == self.current).map(|a| a.name.clone()).filter(|n| !n.is_empty())
    }

    /// Пришла ошибка: если ждали выхода, показываем её прямо под списком.
    pub(super) fn failed(&mut self, error: &str) {
        if std::mem::take(&mut self.pending) {
            self.note = Some(error.to_string());
        }
    }
}

fn title(account: &Account) -> String {
    if crate::privacy::on() || account.name.is_empty() {
        let n = account.id + 1;
        tf!("Аккаунт {n}", "Account {n}")
    } else {
        account.name.clone()
    }
}

/// Недописанное одного аккаунта: по чатам и по темам.
fn leave_for(target: Option<u32>) -> Action {
    target.map_or(Action::Add, Action::Switch)
}

fn warning(in_call: bool, uploading: bool, unsent: usize, saving: bool) -> Option<&'static str> {
    if in_call {
        Some(tr("Идёт звонок. При переключении аккаунта он завершится.", "A call is in progress. Switching accounts will end it."))
    } else if uploading {
        Some(tr("Ещё идёт отправка файла или выгрузка переписки. При переключении аккаунта она прервётся.", "A file is still being sent or a chat is being exported. Switching accounts will stop it."))
    } else if unsent > 0 {
        Some(tr("Сообщения ещё не отправлены. Если переключить аккаунт сейчас, они пропадут.", "Messages have not been sent yet. If you switch accounts now, they will be lost."))
    } else if saving {
        Some(tr("Видео ещё сохраняется в «Загрузки». При переключении аккаунта оно не сохранится.", "A video is still being saved to Downloads. If you switch accounts now, it will not be saved."))
    } else {
        None
    }
}

type Saved = (Drafts, HashMap<(i64, i32), String>);

struct Watcher {
    id: u32,
    stopper: tg::Stopper,
    _events: Task<()>,
}

pub struct Shell {
    accounts: Accounts,
    current: u32,
    /// `None`, пока останавливается прежний поток.
    view: Option<(Entity<Cielgram>, Subscription)>,
    stopper: Option<tg::Stopper>,
    error: Option<String>,
    /// Слушают неоткрытые аккаунты.
    watchers: Vec<Watcher>,
    unread: HashMap<u32, u32>,
    drafts: HashMap<u32, Saved>,
    /// Звонки неоткрытых аккаунтов, на которые ещё можно ответить, переключившись.
    calls: HashMap<u32, Call>,
    /// Щелчок по уведомлению другого аккаунта: открыть этот чат, когда переключимся.
    opening: Option<(u32, i64)>,
    _clicks: Task<()>,
}

/// Куда вести щелчок по уведомлению.
#[derive(Debug, PartialEq)]
enum Click {
    Here(i64),
    Switch(u32, i64),
    /// «Выход» из меню трея, пока не всё отправлено.
    Quit,
    /// Из этого аккаунта уже вышли.
    Nowhere,
}

fn route(current: u32, list: &[Account], account: u32, chat: i64) -> Click {
    if chat == crate::tray::QUIT_ASKED {
        Click::Quit
    } else if account == current {
        Click::Here(chat)
    } else if list.iter().any(|a| a.id == account) {
        Click::Switch(account, chat)
    } else {
        Click::Nowhere
    }
}

impl Shell {
    pub fn new(accounts: Accounts, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = accounts.active();
        // В демо у второго аккаунта «непрочитанные», чтобы было видно значок.
        let unread = if accounts.is_demo() { HashMap::from([(1, 3)]) } else { HashMap::new() };
        // Щелчки слушает оболочка: экран одного аккаунта не должен перехватить щелчок другого.
        let clicks = crate::tray::clicks();
        let _clicks = cx.spawn_in(window, async move |this, cx| {
            while let Ok((account, chat)) = clicks.recv().await {
                if this.update_in(cx, |this, window, cx| this.clicked(account, chat, window, cx)).is_err() {
                    break;
                }
            }
        });
        let mut shell = Self { accounts, current, view: None, stopper: None, error: None, watchers: Vec::new(), unread, drafts: HashMap::new(), calls: HashMap::new(), opening: None, _clicks };
        shell.open(current, window, cx);
        shell
    }

    fn clicked(&mut self, account: u32, chat: i64, window: &mut Window, cx: &mut Context<Self>) {
        match route(self.current, self.accounts.list(), account, chat) {
            Click::Here(chat) => {
                self.opening = None;
                match &self.view {
                    Some((view, _)) => view.update(cx, |view, cx| view.open_notified(chat, window, cx)),
                    // Тот же аккаунт ещё открывается.
                    None => self.opening = Some((account, chat)),
                }
            }
            Click::Switch(account, chat) => {
                let Some((view, _)) = &self.view else { return };
                if view.read(cx).busy() || view.read(cx).voice.is_some() {
                    return;
                }
                self.opening = Some((account, chat));
                view.update(cx, |view, cx| {
                    // Вопрос задаётся в боковой панели настроек: показываем её.
                    view.settings_open |= view.interrupted().is_some();
                    view.switch_to(Some(account), cx);
                });
            }
            Click::Quit => match &self.view {
                Some((view, _)) => view.update(cx, |view, cx| {
                    view.may_leave(super::leave::Leave::Close, cx);
                }),
                None => cx.quit(),
            },
            Click::Nowhere => {}
        }
    }

    /// Крестик окна, пока не всё отправлено: спрашивает открытый аккаунт.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.view.as_ref().is_none_or(|(view, _)| view.update(cx, |view, cx| view.may_close(cx)))
    }

    fn open(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.current = id;
        crate::tray::set_account(id);
        let (handle, stopper) = match self.accounts.root() {
            Some(root) => {
                let dir = accounts::dir_of(root, id);
                accounts::set_current_dir(Some(dir.clone()));
                if let Some(call) = self.calls.remove(&id) {
                    tg::hand_over_call(dir.clone(), call);
                }
                crate::history_cache::init(dir.join("cache"));
                tg::spawn(root.to_path_buf(), dir, accounts::media_of(id))
            }
            None => {
                tg::unsent::reset();
                (tg::demo(), tg::Stopper::none())
            }
        };
        self.stopper = Some(stopper);
        let saved = self.drafts.remove(&id).unwrap_or_default();
        let view = cx.new(|cx| {
            let mut view = Cielgram::new(handle, window, cx);
            (view.drafts, view.forum.drafts) = saved;
            view
        });
        let subscription = cx.subscribe_in(&view, window, |this, _, action: &Action, window, cx| this.act(action, window, cx));
        if let Some((_, chat)) = self.opening.take().filter(|(account, _)| *account == id) {
            view.update(cx, |view, cx| view.open_notified(chat, window, cx));
        }
        // Число на значке в трее — по открытому аккаунту.
        let shown = view.read(cx);
        crate::tray::badge(crate::badges::total(&shown.chats, &shown.mentions));
        self.view = Some((view, subscription));
        self.unread.remove(&id);
        self.watch_others(cx);
        self.refresh(cx);
        cx.notify();
    }

    fn watch_others(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.accounts.root().map(|r| r.to_path_buf()) else { return };
        for id in self.accounts.list().iter().map(|a| a.id).filter(|id| *id != self.current) {
            if self.watchers.iter().any(|w| w.id == id) {
                continue;
            }
            let (events, stopper) = tg::background::watch(root.clone(), accounts::dir_of(&root, id));
            let task = cx.spawn(async move |this, cx| {
                while let Ok(event) = events.recv().await {
                    if this.update(cx, |this, cx| this.heard(id, event, cx)).is_err() {
                        break;
                    }
                }
            });
            self.watchers.push(Watcher { id, stopper, _events: task });
        }
    }

    /// Новости от неоткрытого аккаунта: значок в списке и уведомление.
    fn heard(&mut self, id: u32, event: Watch, cx: &mut Context<Self>) {
        match event {
            Watch::Ringing { user, name, call } => {
                self.calls.insert(id, call);
                if crate::settings::flash() {
                    super::flash_if_unfocused();
                }
                if crate::settings::notify() {
                    let text = tr("Входящий звонок. Нажмите, чтобы переключиться", "Incoming call. Click to switch").to_string();
                    let (name, body) = crate::privacy::notification(crate::privacy::on(), name, text);
                    let account = self.accounts.list().iter().find(|a| a.id == id).map(title).unwrap_or_default();
                    crate::tray::notify_for(id, user, &format!("{name} → {account}"), &body);
                }
            }
            Watch::Missed { call } => {
                self.calls.retain(|account, c| *account != id || !matches!(c, Call::Requested { peer, .. } if peer.id == call));
            }
            Watch::Unread(count) => {
                self.unread.insert(id, count);
                self.refresh(cx);
            }
            Watch::Message { id: chat_id, chat, text } => {
                if crate::settings::flash() {
                    super::flash_if_unfocused();
                }
                if crate::settings::notify() {
                    let (name, body) = crate::privacy::notification(crate::privacy::on(), chat, text);
                    let account = self.accounts.list().iter().find(|a| a.id == id).map(title).unwrap_or_default();
                    crate::tray::notify_for(id, chat_id, &format!("{name} → {account}"), &body);
                }
            }
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (list, current, unread) = (self.accounts.list().to_vec(), self.current, self.unread.clone());
        let root = self.accounts.root().map(std::path::Path::to_path_buf);
        if let Some((view, _)) = &self.view {
            view.update(cx, |view, cx| {
                view.accounts.root = root;
                view.accounts.list = list;
                view.accounts.current = current;
                view.accounts.unread = unread;
                cx.notify();
            });
        }
    }

    fn act(&mut self, action: &Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::SignedIn(name) => {
                // В демо имя всегда «demo»: заданные не трогаем.
                let name = match self.accounts.list().iter().find(|a| a.id == self.current) {
                    Some(a) if self.accounts.is_demo() => a.name.clone(),
                    _ => name.clone(),
                };
                self.accounts.signed_in(self.current, &name);
                self.refresh(cx);
            }
            Action::Switch(id) if *id != self.current => {
                let id = *id;
                self.accounts.select(id);
                self.change(Some(id), false, window, cx);
            }
            Action::Switch(_) => {}
            Action::Add => {
                let id = self.accounts.free_id();
                // Номер мог достаться от вышедшего: его входы на сайтах новому не нужны.
                self.accounts.forget_web(id);
                self.change(Some(id), false, window, cx);
            }
            Action::SignedOut => self.change(None, true, window, cx),
            Action::Stay => self.opening = None,
        }
    }

    /// Останавливает открытый аккаунт, при выходе стирает его данные и открывает следующий.
    fn change(&mut self, next: Option<u32>, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stopper) = self.stopper.take() else { return };
        let old = self.current;
        // Уведомление просило другой аккаунт, а выбрали не его.
        self.opening = self.opening.filter(|(account, _)| Some(*account) == next);
        crate::tray::badge(0);
        if let Some((view, _)) = &self.view {
            let saved = view.update(cx, |view, cx| {
                view.keep_draft(cx);
                view.flush_read();
                view.close_mini_app();
                (std::mem::take(&mut view.drafts), std::mem::take(&mut view.forum.drafts))
            });
            self.drafts.insert(old, saved);
        }
        if remove {
            self.calls.remove(&old);
            self.drafts.remove(&old);
        }
        let others: Vec<tg::Stopper> = self.watchers.drain(..).map(|w| w.stopper).collect();
        // Экран больше не слушаем, но держим, пока не положена трубка: вместе с ним закрывается
        // канал команд, и поток Telegram ушёл бы раньше, чем сервер узнал о конце звонка.
        let leaving = self.view.take().map(|(view, _)| view);
        self.error = None;
        cx.notify();
        // Останавливаем и слушающих: открываемому нужен его файл сессии.
        let hung_up = cx.background_executor().spawn(async move { tg::end_calls() });
        cx.spawn_in(window, async move |this, cx| {
            hung_up.await;
            drop(leaving);
            let stopped = cx
                .background_executor()
                .spawn(async move {
                    let stopped = stopper.stop();
                    for other in others {
                        other.stop();
                    }
                    stopped
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                if remove {
                    let removed = if stopped { this.accounts.remove(old) } else { Err(std::io::ErrorKind::TimedOut.into()) };
                    if let (Ok(()), Some(root)) = (&removed, this.accounts.root()) {
                        tg::forget_mutes(&accounts::dir_of(root, old));
                    }
                    if let Err(e) = removed {
                        this.error = Some(tf!("Вы вышли, но файлы аккаунта стереть не удалось: {e}", "Signed out, but the account files could not be removed: {e}"));
                    }
                }
                let next = next.unwrap_or_else(|| this.accounts.active());
                this.open(next, window, cx);
            })
            .ok();
        })
        .detach();
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let screen = div().relative().size_full().bg(c(theme::BACKDROP));
        let screen = match &self.view {
            Some((view, _)) => screen.child(view.clone()),
            None => screen.flex().items_center().justify_center().text_color(c(theme::SUB)).child(tr("Переключаемся…", "Switching…")),
        };
        screen.children(self.error.clone().map(|e| div().absolute().bottom(px(8.)).right(px(16.)).text_sm().text_color(c(theme::RED)).child(e)))
    }
}

fn account_row(id: (&'static str, usize)) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .mx(px(12.))
        .px(px(12.))
        .h(px(theme::SETTING_ROW))
        .flex()
        .items_center()
        .gap(px(12.))
        .text_size(theme::text(theme::T_SETTING))
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_OVER)))
}

impl Cielgram {
    /// Верх боковой панели настроек: открытый аккаунт, остальные и добавление, как в Telegram для macOS.
    pub(super) fn account_profile(&self, cx: &mut Context<Self>) -> Div {
        let current = self.accounts.current;
        let others = self.accounts.list.iter().filter(|a| a.id != current).map(|account| {
            let id = account.id;
            let label = title(account);
            let unread = self.accounts.unread.get(&id).copied().unwrap_or(0);
            account_row(("account", id as usize))
                .child(mac::avatar(i64::from(id), &label, self.account_photo(id), 24.))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when(unread > 0, |d| {
                    d.child(div().px_2().rounded_full().text_xs().bg(c(theme::out_bg())).text_color(c(theme::out_fg())).child(unread.to_string()))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.switch_to(Some(id), cx)))
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .pt_1()
            .children(others)
            .child(
                account_row(("account-add", 0))
                    .child(div().size(px(24.)).flex().items_center().justify_center().child(mac::icon(IconName::Plus, 18., theme::SUB)))
                    .child(tr("Добавить аккаунт", "Add account"))
                    .on_click(cx.listener(|this, _, _, cx| this.switch_to(None, cx))),
            )
            .children(self.accounts.switching.zip(self.interrupted()).map(|(target, warning)| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().px_5().text_sm().text_color(c(theme::FG)).child(warning))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .px_5()
                            .child(self.pill("account-switch-yes", tr("Всё равно переключить", "Switch anyway"), cx, move |this, _, cx| {
                                this.accounts.switching = None;
                                cx.emit(leave_for(target));
                            }))
                            .child(self.pill("account-switch-no", tr("Отмена", "Cancel"), cx, |this, _, cx| {
                                this.accounts.switching = None;
                                cx.emit(Action::Stay);
                                cx.notify();
                            })),
                    )
            }))
    }

    /// Фото аккаунта для списка. У открытого — то же, что в строке профиля, как только оно пришло.
    fn account_photo(&self, id: u32) -> Option<std::path::PathBuf> {
        if crate::privacy::on() {
            return None;
        }
        if id == self.accounts.current
            && let Some(p) = self.me.profile.as_ref()
            && (p.photo.is_some() || !p.has_photo)
        {
            return p.photo.clone();
        }
        accounts::photo_in(&accounts::dir_of(self.accounts.root.as_deref()?, id))
    }

    /// Что оборвётся при переключении.
    fn interrupted(&self) -> Option<&'static str> {
        warning(self.in_call(), tg::uploading(), tg::unsent::count(), crate::stream::saving())
    }

    /// Другой аккаунт или новый. Если что-то оборвётся, сначала спрашиваем.
    fn switch_to(&mut self, target: Option<u32>, cx: &mut Context<Self>) {
        if self.interrupted().is_some() {
            self.accounts.switching = Some(target);
            cx.notify();
        } else {
            cx.emit(leave_for(target));
        }
    }

    /// Низ страницы «Мой профиль»: ещё один аккаунт и выход из открытого.
    pub(super) fn account_leave(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.accounts.current;
        let out = div().flex_none().flex().flex_col().gap_2().pt_4();
        if !self.accounts.list.iter().any(|a| a.id == current) {
            return out;
        }
        let add = mac::row()
            .id("account-add-card")
            .cursor_pointer()
            .child(mac::label(tr("Добавить аккаунт", "Add account"), ""))
            .on_click(cx.listener(|this, _, _, cx| this.switch_to(None, cx)));
        let leave = if self.accounts.pending {
            mac::row().id("account-leaving").text_color(c(theme::SUB)).child(mac::label(tr("Выходим…", "Signing out…"), ""))
        } else {
            mac::row()
                .id("account-leave")
                .cursor_pointer()
                .text_color(c(theme::RED))
                .child(mac::label(tr("Выйти из этого аккаунта…", "Sign out of this account…"), ""))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.accounts.leaving = true;
                    this.accounts.note = None;
                    cx.notify();
                }))
        };
        out.children(self.accounts.note.clone().map(|note| mac::note(&note).text_color(c(theme::RED))))
            .child(mac::card(vec![add.into_any_element(), leave.into_any_element()]))
    }

    /// Вопрос перед выходом из аккаунта.
    pub(super) fn leave_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.accounts.current;
        let name = self.accounts.list.iter().find(|a| a.id == current).map(title);
        let now = self.accounts.leaving.then_some(name).flatten();
        let (name, shown, open) = self.motion.sign_out.sample("sign-out", now, theme::CONFIRM_IN, window, cx)?;
        let text = tf!(
            "Выйти из «{name}»? Его сессия и сохранённые на этом компьютере удалённые сообщения будут стёрты. Остальные аккаунты не тронутся.",
            "Sign out of “{name}”? Its session and the deleted messages kept on this computer will be erased. Other accounts stay as they are."
        );
        let card = mac::confirm(
            &text,
            mac::danger("account-leave-yes", tr("Выйти", "Sign out")).on_click(cx.listener(|this, _, window, cx| this.sign_out(window, cx))),
            mac::cancel("account-leave-no", tr("Отмена", "Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.accounts.leaving = false;
                cx.notify();
            })),
            shown,
        );
        Some(motion::layer(deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element(), open))
    }

    fn sign_out(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        // Второй щелчок по гаснущему окну не выходит ещё раз.
        if !std::mem::take(&mut self.accounts.leaving) {
            return;
        }
        if std::env::var_os("CIEL_DEMO").is_some() {
            cx.emit(Action::SignedOut);
            return;
        }
        self.accounts.note = None;
        if tg::unsent::count() > 0 || tg::uploading() {
            self.accounts.note = Some(tr("Не всё отправлено. Дождитесь отправки и выходите.", "Not everything has been sent. Wait for it, then sign out.").into());
            cx.notify();
            return;
        }
        self.accounts.pending = self.tg.cmds.send(Cmd::SignOut).is_ok();
        if !self.accounts.pending {
            // Поток Telegram уже остановился с ошибкой, обычно нет связи.
            self.accounts.note = Some(tr("Выйти не удалось: нет связи с Telegram. Перезапустите программу и попробуйте ещё раз.", "Sign out failed: no connection to Telegram. Restart the app and try again.").into());
        }
        cx.notify();
    }

    /// На экранах входа: вернуться к другому аккаунту.
    pub(super) fn account_back(&self, cx: &mut Context<Self>) -> Option<Div> {
        let current = self.accounts.current;
        let other = self.accounts.list.iter().find(|a| a.id != current)?;
        let (id, label) = (other.id, title(other));
        let label = tf!("← Вернуться: {label}", "← Back to {label}");
        Some(div().absolute().top(px(16.)).left(px(16.)).child(self.pill("account-back", &label, cx, move |_, _, cx| cx.emit(Action::Switch(id)))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Account, Click, route, warning};

    #[test]
    fn a_notification_opens_in_the_account_it_came_for() {
        assert_eq!(route(0, &[], 0, crate::tray::QUIT_ASKED), Click::Quit);
        let account = |id| Account { id, name: String::new() };
        let list = [account(0), account(2)];
        assert_eq!(route(0, &list, 0, 7), Click::Here(7));
        assert_eq!(route(0, &list, 2, 7), Click::Switch(2, 7));
        assert_eq!(route(0, &list, 1, 7), Click::Nowhere);
    }

    #[::core::prelude::v1::test]
    fn switching_asks_while_something_is_unsent() {
        assert!(warning(false, false, 0, false).is_none());
        assert!(warning(false, false, 1, false).is_some());
        assert!(warning(false, false, 0, true).is_some());
        assert_ne!(warning(false, true, 1, false), warning(false, false, 1, false));
    }
}
