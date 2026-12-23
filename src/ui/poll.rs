//! Опросы в окне: карточка в пузыре, голосование, окно создания, список проголосовавших.

use crate::lang::tr;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    time::Duration,
};

use gpui_kit::{
    assets::IconName,
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};

use super::{Cielgram, MediaState, mac, motion};
use crate::{
    model::{Cmd, Msg},
    poll::{Draft, OPTIONS_MAX, Poll, Reply, Request},
    theme::{self, c},
};

const WIDTH: f32 = 330.;
/// Полосы растут чуть дольше обычных переходов.
const GROW: Duration = Duration::from_millis(420);
/// Как часто перечитывать итоги идущих опросов на экране.
const REFRESH: Duration = Duration::from_secs(30);
const GREEN: u32 = 0x4fbf67;

/// То, что нужно строкам ленты.
#[derive(Default)]
pub(super) struct Local {
    /// Отмеченное, но ещё не отправленное (опрос с несколькими вариантами).
    picked: HashMap<(i64, i32), BTreeSet<usize>>,
    sending: HashSet<(i64, i32)>,
}

#[derive(Clone)]
pub(super) struct Form {
    chat: i64,
    channel: bool,
    question: Entity<InputState>,
    options: Vec<Entity<InputState>>,
    solution: Entity<InputState>,
    draft: Draft,
    busy: bool,
    error: Option<String>,
}

/// Кто за что голосовал.
#[derive(Clone)]
pub(super) struct Voters {
    chat: i64,
    id: i32,
    poll: Poll,
    votes: Option<Result<Vec<(Vec<u8>, String)>, String>>,
}

#[derive(Default)]
pub(super) struct Polls {
    /// Чат → (можно ли создавать, канал ли это).
    can: HashMap<i64, (bool, bool)>,
    attach: Option<Point<Pixels>>,
    form: Option<Form>,
    voters: Option<Voters>,
    /// Опрос, который просят остановить: вернуть его будет нельзя.
    stop: Option<(i64, i32)>,
    refreshing: bool,
}

impl Polls {
    /// Закрывает меню скрепки, список голосов или вопрос об остановке. Форму нового опроса не трогает.
    pub(super) fn close_top(&mut self) -> bool {
        self.attach.take().is_some() || self.stop.take().is_some() || self.voters.take().is_some()
    }
}

/// Кружок или квадратик выбора; отмеченный залит и с галочкой.
fn mark(square: bool, on: bool, color: u32) -> Div {
    div()
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .map(|d| if square { d.rounded(px(5.)) } else { d.rounded_full() })
        .border_1()
        .border_color(c(color))
        .when(on, |d| d.bg(c(color)).child(mac::icon(IconName::Check, 12., theme::OUT_FG)))
}

/// Строка варианта. Проценты и полоса растут от нуля, когда появляются итоги.
#[derive(IntoElement)]
struct OptionRow {
    name: SharedString,
    text: String,
    results: bool,
    percent: u32,
    chosen: bool,
    /// Отмечен для голосования, но ещё не отправлен.
    picked: bool,
    square: bool,
    /// Для викторины после ответа: верный или неверно выбранный.
    verdict: Option<bool>,
    dim: u32,
    ink: u32,
}

impl RenderOnce for OptionRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = motion::value(SharedString::from(format!("{}-on", self.name)), f32::from(u8::from(self.results)), GROW, window, cx);
        let share = motion::value(
            self.name.clone(),
            if self.results { self.percent as f32 / 100. } else { 0. },
            GROW,
            window,
            cx,
        );
        let color = match self.verdict {
            Some(true) => GREEN,
            Some(false) => theme::RED,
            None => self.ink,
        };
        let left = div().w(px(40.)).flex_none().h(px(24.)).relative().flex().items_center().justify_center();
        let left = if self.results {
            left.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).opacity(shown).child(format!("{}%", (share * 100.).round() as u32)))
        } else {
            left.child(mark(self.square, self.picked, self.dim))
        };
        // Значок своего голоса или верного ответа — слева от полосы, как в Telegram.
        let sign = match (self.results, self.verdict) {
            (true, Some(true)) => Some(IconName::Check),
            (true, Some(false)) => Some(IconName::X),
            (true, None) if self.chosen => Some(IconName::Check),
            _ => None,
        };
        div()
            .flex()
            .items_start()
            .gap_2()
            .py(px(4.))
            .child(left)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().child(self.text))
                    .child(
                        div()
                            .relative()
                            .mt(px(3.))
                            .h(px(5.))
                            .w_full()
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .h_full()
                                    // Даже у нуля остаётся точка: видно, где полоса.
                                    .min_w(px(5. * shown))
                                    .w(relative(share))
                                    .rounded_full()
                                    .bg(c(color))
                                    .opacity(shown),
                            ),
                    ),
            )
            .child(
                div().w(px(16.)).flex_none().h(px(24.)).flex().items_center().children(sign.map(|name| {
                    div()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(c(color))
                        .opacity(shown)
                        .child(mac::icon(name, 11., theme::OUT_FG))
                })),
            )
    }
}

/// Карточка опроса внутри пузыря.
pub(super) fn card(m: &Msg, p: &Poll, st: &MediaState, weak: &WeakEntity<Cielgram>) -> AnyElement {
    let key = (m.chat_id, m.id);
    let (chat, id) = key;
    let (ink, dim) = if m.outgoing { (theme::out_fg(), theme::out_date()) } else { (theme::FG, theme::IN_DATE) };
    let results = p.shows_results();
    let sending = st.polls.sending.contains(&key);
    let open = p.can_vote() && !m.deleted && !sending;
    let picked = st.polls.picked.get(&key);
    let percents = p.percents();
    let mut body = div().w(px(WIDTH)).flex().flex_col().child(div().font_weight(FontWeight::SEMIBOLD).child(p.question.clone()));
    body = body.child(div().mb_1().text_xs().text_color(c(dim)).child(if p.multiple && open {
        tf!("{} · можно несколько", "{} · multiple answers", p.kind_line())
    } else {
        p.kind_line().to_string()
    }));
    for i in p.order() {
        let o = &p.options[i];
        let verdict = (p.quiz && results && (o.correct || o.chosen)).then_some(o.correct);
        let row = OptionRow {
            name: SharedString::from(format!("poll-{chat}-{id}-{i}")),
            text: o.text.clone(),
            results,
            percent: percents[i],
            chosen: o.chosen,
            // Голос в пути или итоги скрыты: свой выбор всё равно виден.
            picked: o.chosen || picked.is_some_and(|s| s.contains(&i)),
            square: p.multiple,
            verdict,
            dim,
            ink,
        };
        let w = weak.clone();
        body = body.child(
            div()
                .id(SharedString::from(format!("poll-option-{id}-{i}")))
                .rounded(px(8.))
                .when(open, |d| {
                    d.cursor_pointer().hover(|s| s.bg(hsla(0., 0., 0.5, 0.15))).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        w.update(cx, |this, cx| this.poll_pick(chat, id, i, cx)).ok();
                    })
                })
                .child(row),
        );
    }
    if results && !p.solution.is_empty() {
        body = body.child(
            div()
                .mt_1()
                .pl_2()
                .border_l_2()
                .border_color(c(dim))
                .text_sm()
                .child(div().text_xs().text_color(c(dim)).child(tr("💡 Пояснение", "💡 Explanation")))
                .child(p.solution.clone()),
        );
    }
    // Нижняя строка: кнопка или число голосов.
    let button = |text: &str, on: bool| {
        div()
            .id(SharedString::from(format!("poll-button-{id}")))
            .mt_1()
            .py_1()
            .flex()
            .justify_center()
            .rounded_full()
            .bg(hsla(0., 0., 0.5, 0.18))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .when(on, |d| d.cursor_pointer().hover(|s| s.opacity(0.8)))
            .when(!on, |d| d.opacity(0.5))
            .child(text.to_string())
    };
    if p.multiple && p.can_vote() && !m.deleted {
        let ready = !sending && picked.is_some_and(|s| !s.is_empty());
        let w = weak.clone();
        body = body.child(button(if sending { tr("Отправка…", "Sending…") } else { tr("Голосовать", "Vote") }, ready).when(ready, |d| {
            d.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                w.update(cx, |this, cx| this.poll_vote(chat, id, cx)).ok();
            })
        }));
    } else if p.public && results && p.voters > 0 && !m.deleted {
        let w = weak.clone();
        body = body.child(button(tr("Кто голосовал", "View results"), true).on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            w.update(cx, |this, cx| this.poll_voters(chat, id, cx)).ok();
        }));
    }
    let foot = if p.hide_results && p.voted() && !results {
        tf!("{} · итоги будут после завершения", "{} · results after the poll ends", p.total_line())
    } else {
        p.total_line()
    };
    body.child(div().mt_1().flex().justify_center().text_xs().text_color(c(dim)).child(foot)).into_any_element()
}

/// Окно по центру поверх затемнения.
fn modal(card: Div, shown: f32) -> AnyElement {
    deferred(mac::overlay_at(card, shown)).with_priority(8).into_any_element()
}

/// Строка с переключателем.
fn toggle(id: &'static str, label: &str, on: bool) -> Stateful<Div> {
    mac::row().id(id).cursor_pointer().child(mac::label(label, "")).child(mac::switch(on))
}

impl Cielgram {
    fn poll_of(&self, chat: i64, id: i32) -> Option<Poll> {
        self.msgs.get(&chat)?.iter().find(|m| m.id == id)?.poll().cloned()
    }

    fn poll_send(&self, request: Request) {
        let _ = self.tg.cmds.send(Cmd::Poll(request));
    }

    /// Открыли чат: спрашиваем права и начинаем следить за итогами.
    pub(super) fn polls_opened(&mut self, chat: i64, cx: &mut Context<Self>) {
        self.polls.attach = None;
        self.poll_send(Request::CanCreate { chat });
        if std::mem::replace(&mut self.polls.refreshing, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |this, _| this.refresh_polls()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Итоги чужих голосов Telegram присылает не всегда: идущие опросы перечитываются сами.
    fn refresh_polls(&mut self) {
        let Some(chat) = self.selected else { return };
        if !super::window_focused() {
            return;
        }
        let polls: Vec<(i32, i64)> = self
            .shown
            .borrow()
            .iter()
            .rev()
            .filter(|m| !m.deleted)
            .filter_map(|m| m.poll().filter(|p| !p.closed).map(|p| (m.id, p.hash)))
            .take(5)
            .collect();
        if !polls.is_empty() {
            self.poll_send(Request::Refresh { chat, polls });
        }
    }

    /// Щелчок по варианту: с одним ответом голос уходит сразу.
    fn poll_pick(&mut self, chat: i64, id: i32, option: usize, cx: &mut Context<Self>) {
        let Some(p) = self.poll_of(chat, id) else { return };
        {
            let mut st = self.media.borrow_mut();
            let picked = st.polls.picked.entry((chat, id)).or_default();
            if !p.multiple {
                picked.clear();
                picked.insert(option);
            } else if !picked.remove(&option) {
                picked.insert(option);
            }
        }
        if !p.multiple {
            self.poll_vote(chat, id, cx);
        }
        self.refresh_list(false, false, cx);
        cx.notify();
    }

    fn poll_vote(&mut self, chat: i64, id: i32, cx: &mut Context<Self>) {
        let Some(p) = self.poll_of(chat, id) else { return };
        let options: Vec<Vec<u8>> = {
            let mut st = self.media.borrow_mut();
            let options: Vec<Vec<u8>> = st
                .polls
                .picked
                .get(&(chat, id))
                .map(|s| s.iter().filter_map(|&i| p.options.get(i).map(|o| o.data.clone())).collect())
                .unwrap_or_default();
            if options.is_empty() || !st.polls.sending.insert((chat, id)) {
                return;
            }
            options
        };
        self.poll_send(Request::Vote { chat, id, options });
        self.refresh_list(false, false, cx);
        cx.notify();
    }

    fn poll_retract(&mut self, chat: i64, id: i32) {
        if self.media.borrow_mut().polls.sending.insert((chat, id)) {
            self.poll_send(Request::Vote { chat, id, options: Vec::new() });
        }
    }

    fn poll_voters(&mut self, chat: i64, id: i32, cx: &mut Context<Self>) {
        let Some(poll) = self.poll_of(chat, id) else { return };
        self.polls.voters = Some(Voters { chat, id, poll, votes: None });
        self.poll_send(Request::Voters { chat, id });
        cx.notify();
    }

    pub(super) fn poll_event(&mut self, reply: Reply, cx: &mut Context<Self>) {
        match reply {
            Reply::CanCreate { chat, allowed, channel } => {
                self.polls.can.insert(chat, (allowed, channel));
            }
            Reply::Update { poll_id, poll, results } => {
                let mut touched = Vec::new();
                for (chat, list) in &mut self.msgs {
                    for m in list.iter_mut() {
                        let Some(p) = m.media.as_mut().and_then(|i| i.poll.as_mut()).filter(|p| p.id == poll_id) else { continue };
                        if let Some(new) = &poll {
                            p.redefine((**new).clone());
                        }
                        p.apply(&results);
                        if p.voted() || p.closed {
                            self.media.borrow_mut().polls.picked.remove(&(*chat, m.id));
                        }
                        touched.push(*chat);
                    }
                }
                for chat in touched {
                    self.remember(chat);
                    if self.selected == Some(chat) {
                        self.refresh_list(false, false, cx);
                    }
                }
            }
            Reply::Done { chat, id, error } => {
                {
                    let mut st = self.media.borrow_mut();
                    st.polls.sending.remove(&(chat, id));
                    st.polls.picked.remove(&(chat, id));
                }
                if let Some(e) = error {
                    self.error = Some(tf!("Опрос: {e}", "Poll: {e}"));
                }
                if self.selected == Some(chat) {
                    self.refresh_list(false, false, cx);
                }
            }
            Reply::Voters { chat, id, votes } => {
                if let Some(v) = self.polls.voters.as_mut().filter(|v| v.chat == chat && v.id == id) {
                    v.votes = Some(votes);
                }
            }
            Reply::Created { chat, error } => {
                if let Some(form) = self.polls.form.as_mut().filter(|f| f.chat == chat) {
                    match error {
                        Some(e) => (form.busy, form.error) = (false, Some(e)),
                        None => self.polls.form = None,
                    }
                } else if let Some(e) = error {
                    self.error = Some(tf!("Опрос не отправлен: {e}", "The poll was not sent: {e}"));
                }
            }
        }
        cx.notify();
    }

    /// Пункты меню сообщения: забрать голос и остановить опрос.
    pub(super) fn poll_actions(&self, m: &Msg) -> Vec<(&'static str, &'static str, PollAction)> {
        let Some(p) = m.poll().filter(|_| !m.deleted) else { return Vec::new() };
        let mut out = Vec::new();
        if p.can_retract() {
            out.push(("m-retract", tr("Отменить голос", "Retract vote"), PollAction::Retract));
        }
        // Остановить можно только свой непересланный опрос.
        if !p.closed && m.forwarded.is_none() && (m.outgoing || p.creator) {
            out.push(("m-stop-poll", tr("Остановить опрос", "Stop poll"), PollAction::Stop));
        }
        out
    }

    pub(super) fn poll_action(&mut self, action: PollAction, id: i32) {
        // Меню закрывается следом и само перерисует окно.
        let Some(chat) = self.selected else { return };
        match action {
            PollAction::Retract => self.poll_retract(chat, id),
            PollAction::Stop => self.polls.stop = Some((chat, id)),
        }
    }

    /// Скрепка: где опросы разрешены, сначала короткое меню, иначе сразу выбор файла.
    pub(super) fn attach_click(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = self.selected.and_then(|c| self.polls.can.get(&c)).is_some_and(|c| c.0);
        if allowed {
            self.polls.attach = Some(at);
            cx.notify();
        } else {
            self.pick_files(window, cx);
        }
    }

    fn open_poll_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        let channel = self.polls.can.get(&chat).is_some_and(|c| c.1);
        let question = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Задайте вопрос", "Ask a question")));
        let solution = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Пояснение к ответу (не обязательно)", "Explanation (optional)")));
        self.watch_poll_input(&question, window, cx);
        question.update(cx, |s, cx| s.focus(window, cx));
        let draft = Draft { anonymous: true, revoting: true, ..Default::default() };
        self.polls.form = Some(Form { chat, channel, question, options: Vec::new(), solution, draft, busy: false, error: None });
        self.add_poll_option(window, cx);
        self.add_poll_option(window, cx);
        cx.notify();
    }

    fn add_poll_option(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Вариант ответа", "Option")));
        self.watch_poll_input(&input, window, cx);
        if let Some(form) = &mut self.polls.form {
            form.options.push(input);
        }
    }

    fn watch_poll_input(&mut self, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(input, window, |this, input, ev: &InputEvent, window, cx| {
            let Some(form) = &this.polls.form else { return };
            match ev {
                // Enter переносит к следующему полю.
                InputEvent::PressEnter { .. } => {
                    let next = if *input == form.question { 0 } else { form.options.iter().position(|o| o == input).map_or(0, |i| i + 1) };
                    if let Some(next) = form.options.get(next).cloned() {
                        next.update(cx, |s, cx| s.focus(window, cx));
                    }
                }
                _ => {
                    // Начали писать в последнее поле — появляется следующее.
                    let grow = form.options.last() == Some(input) && form.options.len() < OPTIONS_MAX && !input.read(cx).value().is_empty();
                    if grow {
                        this.add_poll_option(window, cx);
                    }
                }
            }
            cx.notify();
        })
        .detach();
    }

    fn submit_poll(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.polls.form else { return };
        if form.busy || self.selected != Some(form.chat) {
            return;
        }
        let chat = form.chat;
        let mut draft = form.draft.clone();
        draft.question = form.question.read(cx).value().to_string();
        draft.options = form.options.iter().map(|o| o.read(cx).value().to_string()).collect();
        draft.solution = form.solution.read(cx).value().to_string();
        draft.anonymous |= form.channel;
        let checked = draft.checked();
        let reply_to = checked.is_ok().then(|| self.take_reply()).flatten();
        let Some(form) = &mut self.polls.form else { return };
        match checked {
            Ok(draft) => {
                (form.busy, form.error) = (true, None);
                self.poll_send(Request::Create { chat, draft, reply_to });
            }
            Err(e) => form.error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Всё, что опросы рисуют поверх окна.
    pub(super) fn poll_layers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Чат сменили — окно и меню к нему не относятся.
        if self.polls.form.as_ref().is_some_and(|f| Some(f.chat) != self.selected) {
            self.polls.form = None;
        }
        if self.polls.voters.as_ref().is_some_and(|v| Some(v.chat) != self.selected) {
            self.polls.voters = None;
        }
        let mut out = Vec::new();
        out.extend(self.attach_view(cx));
        let now = self.polls.form.clone();
        if let Some((form, shown, open)) = self.motion.poll_form.sample("poll-form", now, theme::BOX, window, cx) {
            out.push(motion::layer(self.poll_form_view(&form, shown, cx), open));
        }
        let now = self.polls.voters.clone();
        if let Some((voters, shown, open)) = self.motion.poll_voters.sample("poll-voters", now, theme::BOX, window, cx) {
            out.push(motion::layer(self.voters_view(&voters, shown, cx), open));
        }
        let now = self.polls.stop.filter(|s| Some(s.0) == self.selected);
        if let Some((stop, shown, open)) = self.motion.poll_stop.sample("poll-stop", now, theme::BOX, window, cx) {
            out.push(motion::layer(self.stop_view(stop, shown, cx), open));
        }
        out
    }

    fn stop_view(&self, (chat, id): (i64, i32), shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let close = mac::icon_button("stop-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
            this.polls.stop = None;
            cx.notify();
        }));
        modal(
            mac::sheet(340.)
                .child(mac::sheet_header(tr("Остановить опрос?", "Stop the poll?"), close))
                .child(div().text_sm().text_color(c(theme::DIALOG_TEXT)).child(tr(
                    "Голосовать больше никто не сможет. Запустить опрос снова нельзя.",
                    "Nobody will be able to vote any more. A stopped poll cannot be restarted.",
                )))
                .child(mac::primary("stop-yes", tr("Остановить", "Stop")).on_click(cx.listener(move |this, _, _, cx| {
                    this.polls.stop = None;
                    this.poll_send(Request::Stop { chat, id });
                    cx.notify();
                }))), shown)
    }

    fn attach_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.polls.attach?;
        let item = |id: &'static str, icon: IconName, text: &str| {
            div()
                .id(id)
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .hover(|s| s.bg(c(theme::DIALOG_OVER)))
                .child(mac::icon(icon, 16., theme::FG))
                .child(text.to_string())
        };
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.polls.attach = None;
            cx.notify();
        };
        let list = div()
            .w(px(210.))
            .py_1()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(theme::BORDER))
            .overflow_hidden()
            .child(item("attach-file", IconName::Paperclip, tr("Фото или файл", "Photo or file")).on_click(cx.listener(move |this, _, window, cx| {
                close(this, cx);
                this.pick_files(window, cx);
            })))
            .child(item("attach-poll", IconName::ListChecks, tr("Опрос", "Poll")).on_click(cx.listener(move |this, _, window, cx| {
                close(this, cx);
                this.open_poll_form(window, cx);
            })));
        Some(
            deferred(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)))
                    .child(
                        anchored()
                            .anchor(Anchor::BottomLeft)
                            .position(at - point(px(12.), px(24.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(motion::enter(
                                div().relative().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list),
                                "attach-menu",
                                theme::MENU,
                                |el, t| el.opacity(t).top(px((1.0 - t) * 8.0)),
                            )),
                    ),
            )
            .with_priority(10)
            .into_any_element(),
        )
    }

    fn poll_form_view(&self, form: &Form, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let d = &form.draft;
        let mut options = div().flex().flex_col().gap_1();
        let last = form.options.len().saturating_sub(1);
        for (i, input) in form.options.iter().enumerate() {
            let right = d.correct.contains(&i);
            let mut row = div().flex().items_center().gap_2();
            if d.quiz {
                row = row.child(
                    div().id(("poll-right", i)).cursor_pointer().child(mark(d.multiple, right, GREEN)).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = &mut this.polls.form {
                            if !f.draft.multiple {
                                f.draft.correct = vec![i];
                            } else if let Some(at) = f.draft.correct.iter().position(|&x| x == i) {
                                f.draft.correct.remove(at);
                            } else {
                                f.draft.correct.push(i);
                            }
                            cx.notify();
                        }
                    })),
                );
            }
            row = row.child(mac::field(input).flex_1().min_w_0());
            // Крестика нет у пустого поля в конце и пока вариантов всего два.
            let removable = form.options.len() > 2 && !(i == last && input.read(cx).value().is_empty());
            row = row.child(div().w(px(24.)).flex_none().children(removable.then(|| {
                mac::icon_button_id(("poll-drop", i), IconName::X).size(px(24.)).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(f) = &mut this.polls.form {
                        f.options.remove(i);
                        f.draft.correct.retain(|&x| x != i);
                        for x in &mut f.draft.correct {
                            *x -= usize::from(*x > i);
                        }
                        cx.notify();
                    }
                }))
            })));
            options = options.child(row);
        }

        let flip = |cx: &mut Context<Self>, row: Stateful<Div>, change: fn(&mut Draft)| {
            row.on_click(cx.listener(move |this, _, _, cx| {
                if let Some(f) = &mut this.polls.form {
                    change(&mut f.draft);
                    f.error = None;
                    cx.notify();
                }
            }))
            .into_any_element()
        };
        let mut switches = Vec::new();
        if !form.channel {
            switches.push(flip(cx, toggle("poll-anonymous", tr("Анонимное голосование", "Anonymous voting"), d.anonymous), |d| d.anonymous = !d.anonymous));
        }
        switches.push(flip(cx, toggle("poll-multiple", tr("Несколько ответов", "Multiple answers"), d.multiple), |d| {
            d.multiple = !d.multiple;
            d.correct.truncate(if d.multiple { OPTIONS_MAX } else { 1 });
        }));
        switches.push(flip(cx, toggle("poll-quiz", tr("Режим викторины", "Quiz mode"), d.quiz), |d| d.quiz = !d.quiz));
        if !d.quiz {
            switches.push(flip(cx, toggle("poll-revote", tr("Можно изменить голос", "Allow changing the vote"), d.revoting), |d| d.revoting = !d.revoting));
        }
        switches.push(flip(cx, toggle("poll-shuffle", tr("Перемешивать варианты", "Shuffle options"), d.shuffle), |d| d.shuffle = !d.shuffle));
        switches.push(flip(cx, toggle("poll-hide", tr("Итоги только после завершения", "Hide results until closed"), d.hide_results), |d| {
            d.hide_results = !d.hide_results;
        }));

        let body = div()
            .id("poll-form")
            .max_h(px(470.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(mac::field(&form.question))
            .child(mac::section_title(tr("Варианты ответа", "Options")))
            .child(options)
            .children(d.quiz.then(|| mac::note(tr("Отметьте кружком правильный ответ.", "Mark the correct answer with the circle."))))
            .children(d.quiz.then(|| mac::field(&form.solution)))
            .child(mac::card(switches));
        let close = mac::icon_button("poll-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
            this.polls.form = None;
            cx.notify();
        }));
        let title = if d.quiz { tr("Новая викторина", "New quiz") } else { tr("Новый опрос", "New poll") };
        modal(
            mac::sheet(400.)
                .child(mac::sheet_header(title, close))
                .child(body)
                .children(form.error.clone().map(|e| div().text_sm().text_color(c(theme::RED)).child(e)))
                .child(
                    mac::primary("poll-create", if form.busy { tr("Отправка…", "Sending…") } else { tr("Создать", "Create") })
                        .on_click(cx.listener(|this, _, _, cx| this.submit_poll(cx))),
                ), shown)
    }

    fn voters_view(&self, v: &Voters, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let hide = crate::privacy::on();
        let mut list = div().id("poll-voters").max_h(px(440.)).overflow_y_scroll().flex().flex_col().gap_2();
        match &v.votes {
            None => list = list.child(mac::note(tr("Загрузка…", "Loading…"))),
            Some(Err(e)) => list = list.child(div().text_sm().text_color(c(theme::RED)).child(e.clone())),
            Some(Ok(votes)) => {
                let percents = v.poll.percents();
                for i in v.poll.order() {
                    let o = &v.poll.options[i];
                    let names: Vec<AnyElement> = votes
                        .iter()
                        .filter(|(data, _)| *data == o.data)
                        .enumerate()
                        .map(|(n, (_, name))| {
                            let name = if hide { tf!("Участник {}", "Member {}", n + 1) } else { name.clone() };
                            mac::row().child(name).into_any_element()
                        })
                        .collect();
                    if names.is_empty() {
                        continue;
                    }
                    list = list.child(mac::section_title(&format!("{} — {}%", o.text, percents[i]))).child(mac::card(names));
                }
            }
        }
        let close = mac::icon_button("voters-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
            this.polls.voters = None;
            cx.notify();
        }));
        modal(
            mac::sheet(380.)
                .child(mac::sheet_header(tr("Кто голосовал", "Votes"), close))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(v.poll.question.clone()))
                .child(list), shown)
    }
}

#[derive(Clone, Copy)]
pub(super) enum PollAction {
    Retract,
    Stop,
}
