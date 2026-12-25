//! Боты в окне: кнопки под сообщением, клавиатура, команды, «Start», ответы на нажатия.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac, motion};
use crate::{
    bots::{self, Action, BotChat, Button, Markup, Reply, Request, Tint, Why},
    lang::tr,
    miniapp::{self, Launch, Source},
    model::{ChatKind, Cmd, Msg},
    theme::{self, c},
};

/// Нажатая кнопка, на которую ещё не ответили: чат, сообщение, данные кнопки.
pub(super) type Pressed = (i64, i32, Vec<u8>);

/// Окно поверх переписки.
#[derive(Clone)]
pub(super) enum Dialog {
    Link(String),
    Alert(String),
    /// Первый запуск мини-приложения: имя бота и что открыть.
    App(String, Launch),
}

#[derive(Default)]
pub(super) struct Bots {
    info: HashMap<i64, BotChat>,
    asked: HashSet<i64>,
    /// Спрятанные клавиатуры: чат и сообщение, которое клавиатуру принесло.
    hidden: HashMap<i64, i32>,
    /// Список команд открыт кнопкой «/».
    menu: bool,
    pub(super) dialog: Option<Dialog>,
    toast: Option<String>,
    toast_run: u64,
    /// Параметр из ссылки `?start=`, который уйдёт по кнопке «Start».
    start: HashMap<i64, String>,
}

fn why_text(why: Why) -> &'static str {
    match why {
        Why::Phone => tr("Бот просит номер телефона. cielgram не отправляет его ботам.", "The bot asks for your phone number. cielgram does not send it to bots."),
        Why::Location => tr("Бот просит геопозицию. cielgram не отправляет её ботам.", "The bot asks for your location. cielgram does not send it to bots."),
        Why::Poll => tr("Создать опрос по просьбе бота в cielgram пока нельзя.", "cielgram cannot create a poll for a bot yet."),
        Why::Peer => tr("Выбор чата или человека для бота пока не поддерживается.", "Choosing a chat or a person for a bot is not supported yet."),
        Why::Payment => tr("Оплата в cielgram не поддерживается.", "Payments are not supported in cielgram."),
        Why::Game => tr("Игры в cielgram пока не открываются.", "cielgram cannot open games yet."),
        Why::Password => tr("Это действие требует облачный пароль и пока не поддерживается.", "This action needs your cloud password and is not supported yet."),
        Why::SwitchInline => tr("Встроенный режим ботов пока не поддерживается.", "Inline mode of bots is not supported yet."),
        Why::Link => tr("Такую ссылку cielgram не открывает.", "cielgram does not open this kind of link."),
        Why::Other => tr("Эта кнопка пока не поддерживается.", "This button is not supported yet."),
    }
}

/// Значок в углу кнопки: что она сделает.
fn mark(action: &Action) -> Option<IconName> {
    match action {
        Action::Url(_) => Some(IconName::ExternalLink),
        Action::Copy(_) => Some(IconName::Copy),
        Action::WebApp(_) => Some(IconName::AppWindow),
        Action::Unsupported(_) => Some(IconName::Lock),
        _ => None,
    }
}

fn face(b: &Button, busy: bool, base: u32) -> Div {
    let dim = matches!(b.action, Action::Disabled | Action::Unsupported(_));
    // Неработающая кнопка остаётся серой, какой бы цвет ни просил бот.
    let tint = b.tint.filter(|_| !dim).map(|t| match t {
        Tint::Primary => 0x2f6ea8,
        Tint::Danger => 0x9c3f3a,
        Tint::Success => 0x3c7d46,
    });
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .min_h(px(34.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::extras::bubble_radius().min(12.)))
        .bg(c(tint.unwrap_or(base)))
        .text_sm()
        .text_color(c(if dim { theme::SUB } else { theme::FG }))
        .child(div().min_w_0().truncate().child(if busy { "…".to_string() } else { b.text.clone() }))
        .children(mark(&b.action).map(|name| div().absolute().top(px(3.)).right(px(4.)).child(mac::icon(name, 9., theme::SUB))))
}

/// Кнопки под пузырём.
pub(super) fn inline(m: &Msg, pressed: &HashSet<Pressed>, weak: &WeakEntity<Cielgram>) -> Option<AnyElement> {
    let Some(Markup::Inline(rows)) = m.markup.as_deref() else { return None };
    let (chat, id) = (m.chat_id, m.id);
    let rows = rows.iter().enumerate().map(|(r, row)| {
        div().flex().gap(px(3.)).children(row.iter().enumerate().map(|(col, b)| {
            let busy = matches!(&b.action, Action::Callback(data) if pressed.contains(&(chat, id, data.clone())));
            let weak = weak.clone();
            let off = matches!(b.action, Action::Disabled);
            face(b, busy, 0x333333)
                .id(("bot-inline", (r << 16) | (col + 1)))
                .when(!off, |d| {
                    d.cursor_pointer().hover(|s| s.opacity(0.8)).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        weak.update(cx, |this, cx| this.bot_press(chat, id, r, col, window, cx)).ok();
                    })
                })
        }))
    });
    Some(div().id(("bot-rows", id as usize)).mt(px(3.)).flex().flex_col().gap(px(3.)).children(rows).into_any_element())
}

impl Cielgram {
    fn bot_kind(&self, chat: i64) -> Option<ChatKind> {
        self.chats.iter().find(|c| c.id == chat).map(|c| c.kind)
    }

    /// Открыли чат: спрашиваем, какие команды у его ботов.
    pub(super) fn bot_opened(&mut self, chat: i64) {
        self.bots.menu = false;
        if matches!(self.bot_kind(chat), Some(ChatKind::Bot | ChatKind::Group)) && self.bots.asked.insert(chat) {
            let _ = self.tg.cmds.send(Cmd::Bot(Request::Info { chat }));
        }
    }

    pub(super) fn bot_reply(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::Info { chat, info } => match info {
                Ok(info) => {
                    self.bots.info.insert(chat, info);
                }
                // Спросим снова при следующем открытии.
                Err(_) => {
                    self.bots.asked.remove(&chat);
                }
            },
            Reply::App { launch, page } => self.mini_open(launch, page, window, cx),
            Reply::AppInvoked { bot, req, result } => self.mini_invoked(bot, req, result),
            Reply::Answer { chat, id, data, result } => {
                self.media.borrow_mut().pressed.remove(&(chat, id, data));
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                    // Ответ на нажатие в чате, из которого уже ушли, не показываем.
                    match result {
                        Ok(a) => {
                            if !a.url.is_empty() {
                                if bots::web_link(&a.url) {
                                    self.bots.dialog = Some(Dialog::Link(a.url));
                                } else {
                                    self.toast(why_text(Why::Game).into(), cx);
                                }
                            } else if a.alert && !a.message.is_empty() {
                                self.bots.dialog = Some(Dialog::Alert(a.message));
                            } else if !a.message.is_empty() {
                                self.toast(a.message, cx);
                            }
                        }
                        Err(e) => self.toast(e, cx),
                    }
                }
            }
            Reply::Resolved { username, chat, start } => match chat {
                Some(found) => {
                    let id = found.id;
                    if !self.chats.iter().any(|c| c.id == id) {
                        self.chats.push(found);
                    }
                    if let Some(param) = start {
                        self.bots.start.insert(id, param);
                    }
                    self.open_chat(id, window, cx);
                }
                None => crate::desktop::open_url(cx, &format!("https://t.me/{username}")),
            },
        }
        cx.notify();
    }

    pub(super) fn toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.bots.toast = Some(text);
        self.bots.toast_run += 1;
        let run = self.bots.toast_run;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            this.update(cx, |this, cx| {
                if this.bots.toast_run == run {
                    this.bots.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Ссылка `t.me/<бот>` открывается здесь же. `false` — это что-то другое.
    pub(super) fn open_bot_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some((username, source)) = miniapp::app_link(url) {
            let chat = self.selected.unwrap_or(0);
            self.mini_launch(Launch { username, chat, source }, cx);
            return true;
        }
        let Some((username, start)) = bots::bot_link(url) else { return self.open_public_link(url, window, cx) };
        match self.chats.iter().find(|c| c.username.eq_ignore_ascii_case(&username)).map(|c| c.id) {
            Some(id) => {
                if let Some(param) = start {
                    self.bots.start.insert(id, param);
                }
                self.open_chat(id, window, cx);
            }
            None => {
                let _ = self.tg.cmds.send(Cmd::Bot(Request::Resolve { username, start }));
            }
        }
        true
    }

    /// Нажатие кнопки под сообщением.
    fn bot_press(&mut self, chat: i64, id: i32, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.msgs.get(&chat).and_then(|l| l.iter().find(|m| m.id == id)).and_then(|m| match m.markup.as_deref() {
            Some(Markup::Inline(rows)) => rows.get(row)?.get(col).map(|b| b.action.clone()),
            _ => None,
        });
        let Some(action) = found else { return };
        match action {
            Action::Callback(data) => {
                if self.media.borrow_mut().pressed.insert((chat, id, data.clone())) {
                    let _ = self.tg.cmds.send(Cmd::Bot(Request::Callback { chat, id, data }));
                    self.refresh_list(false, false, cx);
                }
            }
            Action::Url(url) => self.bots.dialog = Some(Dialog::Link(url)),
            Action::WebApp(url) => self.mini_launch(Launch { username: String::new(), chat, source: Source::Inline { url } }, cx),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.toast(tr("Скопировано", "Copied").into(), cx);
            }
            Action::Profile(user) => {
                if self.chats.iter().any(|c| c.id == user) {
                    self.open_chat(user, window, cx);
                } else {
                    self.toast(tr("С этим человеком ещё нет переписки", "There is no chat with this person yet").into(), cx);
                }
            }
            Action::Unsupported(why) => self.toast(why_text(why).into(), cx),
            Action::Send | Action::Disabled => {}
        }
        cx.notify();
    }

    /// Нажатие кнопки клавиатуры: подпись уходит сообщением.
    fn bot_key(&mut self, msg: i32, action: Action, label: String, single_use: bool, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        match action {
            Action::Send => {
                // В группе бот узнаёт, что отвечают ему, по ответу на его сообщение.
                if self.reply.is_none() && !crate::migrated::is_old(msg) && self.bot_kind(chat) == Some(ChatKind::Group) {
                    self.reply = Some(msg);
                }
                let reply_to = self.take_reply();
                let _ = self.dispatch(Cmd::Send { chat, text: label, reply_to, quote: None });
                if single_use {
                    self.bots.hidden.insert(chat, msg);
                }
            }
            Action::WebApp(url) => {
                self.mini_launch(Launch { username: String::new(), chat, source: Source::Keyboard { url, button: label } }, cx);
            }
            Action::Unsupported(why) => self.toast(why_text(why).into(), cx),
            _ => {}
        }
        cx.notify();
    }

    /// Бот попросил ответить на своё сообщение: ставим ответ на него.
    pub(super) fn bot_force_reply(&mut self, m: &Msg) {
        if !m.outgoing && !crate::migrated::is_old(m.id) && matches!(m.markup.as_deref(), Some(Markup::ForceReply)) && self.editing.is_none() {
            self.reply = Some(m.id);
        }
    }

    fn send_command(&mut self, line: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        self.bots.menu = false;
        // Набранное начало команды заменяется ею; прочий черновик не трогаем.
        if self.compose.read(cx).value().starts_with('/') {
            self.compose.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let reply_to = self.take_reply();
        let _ = self.dispatch(Cmd::Send { chat, text: line, reply_to, quote: None });
        cx.notify();
    }

    /// Команда, нажатая прямо в тексте сообщения.
    pub(super) fn tap_command(&mut self, line: String, window: &mut Window, cx: &mut Context<Self>) {
        self.send_command(line, window, cx);
    }

    /// Кнопка меню бота слева в поле ввода: открывает его мини-приложение.
    pub(super) fn menu_app_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.selected?;
        if self.editing.is_some() {
            return None;
        }
        let (text, url) = self.bots.info.get(&chat)?.menu.clone()?;
        let button = div()
            .id("bot-menu-app")
            .flex_none()
            .h(px(30.))
            .max_w(px(140.))
            .px_3()
            .mr_1()
            .flex()
            .items_center()
            .rounded_full()
            .bg(c(theme::DIALOG_ACTIVE))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.opacity(0.85))
            .child(div().min_w_0().truncate().child(text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mini_launch(Launch { username: String::new(), chat, source: Source::Menu { url: url.clone() } }, cx);
            }));
        Some(button)
    }

    /// Кнопка «/» в поле ввода: только там, где у ботов есть команды.
    pub(super) fn command_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.selected?;
        if self.editing.is_some() || self.bots.info.get(&chat).is_none_or(|i| i.commands.is_empty()) {
            return None;
        }
        Some(mac::icon_button("bot-commands", IconName::SquareSlash).on_click(cx.listener(|this, _, _, cx| {
            this.bots.menu = !this.bots.menu;
            cx.notify();
        })))
    }

    /// Кнопка, прячущая и возвращающая клавиатуру бота.
    pub(super) fn keyboard_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.selected.filter(|c| !self.detached.contains(c))?;
        let (msg, _) = bots::keyboard(self.msgs.get(&chat)?)?;
        Some(mac::icon_button("bot-keyboard", IconName::Keyboard).on_click(cx.listener(move |this, _, _, cx| {
            if this.bots.hidden.remove(&chat) != Some(msg) {
                this.bots.hidden.insert(chat, msg);
            }
            cx.notify();
        })))
    }

    /// Список команд над полем ввода: по «/» или по кнопке.
    pub(super) fn command_list(&self, chat: i64, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.editing.is_some() {
            return None;
        }
        let info = self.bots.info.get(&chat)?;
        let typed = self.compose.read(cx).value().to_string();
        let found = bots::matching(&info.commands, &typed)
            .or_else(|| (self.bots.menu && !info.commands.is_empty()).then(|| info.commands.iter().collect()))?;
        let rows = found.into_iter().enumerate().map(|(i, command)| {
            let line = command.line();
            div()
                .id(("bot-command", i))
                .flex_none()
                .px_3()
                .py(px(6.))
                .flex()
                .gap_3()
                .items_center()
                .cursor_pointer()
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .on_click(cx.listener(move |this, _, window, cx| this.send_command(line.clone(), window, cx)))
                .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_sm().child(command.line()))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(c(theme::SUB)).child(command.description.clone()))
        });
        let list = div()
            .id("bot-command-list")
            .max_h(px(216.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::COMPOSE))
            .border_1()
            .border_color(c(theme::BORDER))
            .children(rows);
        let shown = motion::enter(div().px_3().pb_1().child(list), "bot-command-enter", theme::MENU, |el, t| el.opacity(t));
        Some(shown.into_any_element())
    }

    /// Клавиатура бота под полем ввода.
    pub(super) fn reply_keyboard(&self, chat: i64, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.detached.contains(&chat) || self.editing.is_some() {
            return None;
        }
        let (msg, board) = bots::keyboard(self.msgs.get(&chat)?)?;
        if self.bots.hidden.get(&chat) == Some(&msg) {
            return None;
        }
        let single = board.single_use;
        let rows = board.rows.iter().enumerate().map(|(r, row)| {
            div().flex().flex_none().gap(px(4.)).children(row.iter().enumerate().map(|(col, b)| {
                let (action, label) = (b.action.clone(), b.text.clone());
                face(b, false, theme::COMPOSE)
                    .id(("bot-key", (r << 16) | col))
                    .border_1()
                    .border_color(c(theme::BORDER))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.8))
                    .on_click(cx.listener(move |this, _, _, cx| this.bot_key(msg, action.clone(), label.clone(), single, cx)))
            }))
        });
        let title = (!board.placeholder.is_empty()).then(|| div().flex_none().text_xs().text_color(c(theme::SUB)).child(board.placeholder.clone()));
        let body = div().id("bot-keys").max_h(px(220.)).overflow_y_scroll().px_3().pb_2().flex().flex_col().gap(px(4.)).children(title).children(rows);
        let shown = motion::enter(div().flex_none().child(body), ("bot-keys-enter", msg as u64), theme::SHORT, |el, t| el.opacity(t));
        Some(shown.into_any_element())
    }

    /// Вместо поля ввода в пустой переписке с ботом — «Start».
    pub(super) fn start_bar(&self, chat: i64, cx: &mut Context<Self>) -> Option<Div> {
        if self.bot_kind(chat) != Some(ChatKind::Bot) {
            return None;
        }
        let param = self.bots.start.get(&chat).cloned();
        // Пустоту подтверждает только свежий ответ Telegram, не кэш и не загрузка.
        let empty = self.synced.contains(&chat) && self.ready.contains(&chat) && self.msgs.get(&chat).is_none_or(|l| bots::needs_start(l));
        if param.is_none() && !empty {
            return None;
        }
        let about = self.bots.info.get(&chat).map(|i| i.about.clone()).filter(|a| !a.is_empty() && empty);
        let start = mac::primary("bot-start", tr("Start — запустить бота", "Start")).on_click(cx.listener(move |this, _, _, cx| {
            match this.bots.start.remove(&chat) {
                Some(param) => {
                    let _ = this.tg.cmds.send(Cmd::Bot(Request::Start { chat, param }));
                }
                None => {
                    let _ = this.dispatch(Cmd::Send { chat, text: "/start".into(), reply_to: None, quote: None });
                }
            }
            cx.notify();
        }));
        let about = about.map(|text| {
            mac::capsule()
                .px_4()
                .py_3()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_sm().child(tr("Что умеет этот бот?", "What can this bot do?")))
                .child(div().text_sm().child(text))
        });
        Some(div().flex_none().px_3().pt_1().pb_2().flex().flex_col().gap_2().children(about).child(start))
    }

    /// Короткий ответ бота поверх переписки.
    pub(super) fn bot_toast(&self) -> Option<AnyElement> {
        let text = self.bots.toast.clone()?;
        let card = div()
            .max_w(px(420.))
            .px_4()
            .py_2()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::COMPOSE))
            .border_1()
            .border_color(c(theme::BORDER))
            .text_sm()
            .child(text);
        let shown = motion::enter(div().flex().justify_center().px_3().child(card), ("bot-toast", self.bots.toast_run), theme::FADE, |el, t| el.opacity(t));
        Some(div().absolute().top(px(64.)).left_0().w_full().child(shown).into_any_element())
    }

    /// Окно бота или подтверждение ссылки.
    pub(super) fn bot_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.bots.dialog.clone();
        let (dialog, shown, open) = self.motion.bot_dialog.sample("bot-dialog", now, theme::BOX, window, cx)?;
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.bots.dialog = None;
            cx.notify();
        };
        let sheet = match dialog {
            Dialog::Alert(text) => mac::sheet(theme::DIALOG_SMALL)
                .child(div().id("bot-alert-text").max_h(px(320.)).overflow_y_scroll().child(text))
                .child(mac::primary("bot-ok", "OK").on_click(cx.listener(move |this, _, _, cx| close(this, cx)))),
            Dialog::App(who, launch) => {
                let (title, text) = Self::mini_question(&who);
                mac::sheet(theme::DIALOG)
                    .child(div().text_center().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().child(text))
                    .child(mac::primary("app-open", tr("Запустить", "Launch")).on_click(cx.listener(move |this, _, _, cx| {
                        this.bots.dialog = None;
                        this.mini_allow(launch.clone(), cx);
                    })))
                    .child(mac::link("app-cancel", tr("Отмена", "Cancel")).on_click(cx.listener(move |this, _, _, cx| close(this, cx))))
            }
            Dialog::Link(url) => {
                let open = url.clone();
                mac::sheet(theme::DIALOG)
                    .child(div().text_center().font_weight(FontWeight::SEMIBOLD).child(tr("Открыть ссылку?", "Open this link?")))
                    .child(div().id("bot-link-text").max_h(px(200.)).overflow_y_scroll().text_sm().text_color(c(theme::SUB)).child(url))
                    .child(mac::primary("bot-open", tr("Открыть", "Open")).on_click(cx.listener(move |this, _, window, cx| {
                        this.bots.dialog = None;
                        if !this.open_bot_link(&open, window, cx) {
                            crate::desktop::open_url(cx, &open);
                        }
                        cx.notify();
                    })))
                    .child(mac::link("bot-cancel", tr("Отмена", "Cancel")).on_click(cx.listener(move |this, _, _, cx| close(this, cx))))
            }
        };
        Some(motion::layer(mac::overlay_at(sheet, shown).into_any_element(), open))
    }
}
