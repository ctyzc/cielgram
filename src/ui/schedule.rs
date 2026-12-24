//! Меню кнопки отправки (без звука, позже), выбор времени и список запланированных.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    assets::IconName,
    component::input::{InputEvent, InputState},
    *,
};

use super::{Cielgram, mac, motion, short};
use crate::{
    lang::tr,
    model::{Cmd, Event},
    privacy,
    schedule::{self, Entry, How, Item, Reply, Request, Stamp},
    theme::{self, c},
};

#[derive(Default)]
pub(super) struct State {
    /// Чат и точка правого щелчка по кнопке отправки.
    menu: Option<(i64, Point<Pixels>)>,
    picker: Option<Picker>,
    lists: HashMap<i64, Vec<Item>>,
    /// «Избранное»: там напоминания, а не отправка.
    own: HashSet<i64>,
    /// Чей список открыт.
    open: Option<i64>,
    editing: Option<Editing>,
    /// Запись, удаление которой ждёт второго щелчка.
    deleting: Option<i32>,
    error: Option<String>,
    /// Закрытое ещё дорисовывается, пока гаснет.
    menu_shown: motion::Leaving<(i64, Point<Pixels>)>,
    picker_shown: motion::Leaving<Picker>,
    list_shown: motion::Leaving<i64>,
}

#[derive(Clone)]
enum Target {
    /// То, что набрано в поле ввода.
    Compose,
    Move(Vec<i32>),
}

#[derive(Clone)]
struct Picker {
    chat: i64,
    target: Target,
    silent: bool,
    /// Выбранный день (от 1970-01-01).
    day: i64,
    /// Показанный месяц.
    month: (i32, u32),
    hour: Entity<InputState>,
    minute: Entity<InputState>,
    error: Option<String>,
}

struct Editing {
    chat: i64,
    id: i32,
    at: i64,
    has_media: bool,
    input: Entity<InputState>,
}

impl Picker {
    /// Выбранный момент; `None` — в полях времени не числа.
    fn at(&self, cx: &App) -> Option<i64> {
        let number = |input: &Entity<InputState>, max: u32| input.read(cx).value().trim().parse::<u32>().ok().filter(|v| *v <= max);
        let (year, month, day) = schedule::date_of(self.day);
        schedule::unix_of(Stamp { year, month, day, hour: number(&self.hour, 23)?, minute: number(&self.minute, 59)? })
    }
}

fn today() -> i64 {
    let s = schedule::local(schedule::now());
    schedule::day_number(s.year, s.month, s.day)
}

/// Маленькая текстовая кнопка в строке списка.
fn action(id: (&'static str, i32), text: &str, color: u32) -> Stateful<Div> {
    div()
        .id((id.0, id.1 as usize))
        .px_2()
        .py_1()
        .rounded_full()
        .text_xs()
        .text_color(c(color))
        .cursor_pointer()
        .hover(|s| s.bg(c(theme::DIALOG_OVER)))
        .child(text.to_string())
}

fn chip(id: &'static str, text: &str) -> Stateful<Div> {
    mac::capsule().id(id).flex_1().py_1().flex().justify_center().text_xs().cursor_pointer().hover(|s| s.opacity(0.8)).child(text.to_string())
}

impl Cielgram {
    fn schedule_send(&self, request: Request) {
        let _ = self.tg.cmds.send(Cmd::Scheduled(request));
    }

    /// Открыли чат: узнаём, есть ли в нём запланированные.
    pub(super) fn scheduled_opened(&mut self, chat: i64) {
        self.schedule_send(Request::List { chat });
    }

    pub(super) fn schedule_event(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::List { chat, items, own } => {
                if own {
                    self.schedule.own.insert(chat);
                }
                // Правили то, чего уже нет: набранное не теряем.
                if let Some(e) = self.schedule.editing.as_ref().filter(|e| e.chat == chat && !items.iter().any(|i| i.id == e.id)) {
                    let text = e.input.read(cx).value().to_string();
                    self.schedule.editing = None;
                    self.schedule.error = Some(tr("Это сообщение уже отправлено или удалено.", "This message is already sent or deleted.").into());
                    if self.selected == Some(chat) && self.compose.read(cx).value().is_empty() {
                        self.compose.update(cx, |s, cx| s.set_value(text, window, cx));
                    }
                }
                if items.is_empty() && self.schedule.open == Some(chat) && self.schedule.error.is_none() {
                    self.schedule.open = None;
                }
                self.schedule.lists.insert(chat, items);
            }
            Reply::Changed { chat } => {
                if self.selected == Some(chat) || self.schedule.lists.contains_key(&chat) {
                    self.schedule_send(Request::List { chat });
                }
            }
            Reply::Delivered { chat } => {
                if self.selected == Some(chat) {
                    self.reload(chat);
                }
            }
            Reply::Failed { chat, text, reply_to, paths, error } => {
                // В форуме файлы возвращаются в очередь, только пока открыта та же тема.
                let topic_left = self.threaded(chat) && self.forum.sent.get(&(chat, reply_to)).copied() != self.open_topic(chat);
                let here = self.selected == Some(chat) && !topic_left;
                let lost: Vec<String> = paths.iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
                self.on_event(Event::SendFailed { chat, text, reply_to, edit: None, error }, window, cx);
                if here {
                    self.stage(paths, cx);
                } else if !lost.is_empty() {
                    let files = lost.join(", ");
                    self.error = Some(tf!("Не отправлены файлы: {files}", "Files not sent: {files}"));
                }
            }
            Reply::ActionFailed { chat, error } => {
                let words = tf!("Не получилось: {error}", "It did not work: {error}");
                if self.schedule.open == Some(chat) {
                    self.schedule.error = Some(words);
                } else {
                    self.error = Some(words);
                }
            }
        }
        cx.notify();
    }

    /// Правый щелчок по кнопке отправки.
    pub(super) fn open_send_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(chat) = self.selected.filter(|_| self.editing.is_none()) else { return };
        if self.staged.is_empty() && self.compose.read(cx).value().trim().is_empty() {
            return;
        }
        self.schedule.menu = Some((chat, at));
        cx.notify();
    }

    /// Отправляет набранное (или файлы в очереди) без звука и/или в назначенное время.
    fn send_composed(&mut self, how: How, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected.filter(|_| self.editing.is_none()) else { return };
        let text = self.compose.read(cx).value().to_string();
        if self.staged.is_empty() && text.trim().is_empty() {
            return;
        }
        self.compose.update(cx, |s, cx| s.set_value("", window, cx));
        let paths = std::mem::take(&mut self.staged);
        let reply_to = self.take_reply();
        let request = if paths.is_empty() {
            Request::Text { chat, text, reply_to, how }
        } else {
            Request::Files { chat, paths, caption: text, reply_to, topic: self.topic_root(), how }
        };
        self.error = None;
        self.picked.set(None);
        self.schedule_send(request);
        cx.notify();
    }

    fn open_picker(&mut self, chat: i64, target: Target, from: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        // Через час, ровно по пяти минутам.
        let at = from.unwrap_or_else(|| (schedule::now() + 3600 + 299) / 300 * 300);
        let s = schedule::local(at);
        let mut field = |value: u32, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |i, cx| i.set_value(format!("{value:02}"), window, cx));
            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::PressEnter { .. } => this.confirm_picker(window, cx),
                    InputEvent::Change => {
                        if let Some(p) = &mut this.schedule.picker {
                            p.error = None;
                        }
                    }
                    _ => {}
                }
                cx.notify();
            })
            .detach();
            input
        };
        let (hour, minute) = (field(s.hour, cx), field(s.minute, cx));
        let day = schedule::day_number(s.year, s.month, s.day);
        self.schedule.picker = Some(Picker { chat, target, silent: false, day, month: (s.year, s.month), hour, minute, error: None });
        cx.notify();
    }

    fn set_picker(&mut self, at: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.schedule.picker else { return };
        let s = schedule::local(at);
        p.day = schedule::day_number(s.year, s.month, s.day);
        p.month = (s.year, s.month);
        p.error = None;
        p.hour.update(cx, |i, cx| i.set_value(format!("{:02}", s.hour), window, cx));
        p.minute.update(cx, |i, cx| i.set_value(format!("{:02}", s.minute), window, cx));
        cx.notify();
    }

    /// Время в прошлом или неразборчивое ничего не отправляет: набранное остаётся в поле.
    fn confirm_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.schedule.picker else { return };
        let checked = match p.at(cx) {
            Some(at) => schedule::check(at, schedule::now()).map(|()| at),
            None => Err(tr("Укажите время: часы 0–23, минуты 0–59.", "Enter the time: hours 0–23, minutes 0–59.")),
        };
        let at = match checked {
            Ok(at) => at,
            Err(e) => {
                p.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let (chat, target, silent) = (p.chat, p.target.clone(), p.silent);
        self.schedule.picker = None;
        match target {
            Target::Compose if self.selected == Some(chat) => self.send_composed(How { silent, at: Some(at) }, window, cx),
            Target::Compose => {}
            Target::Move(ids) => {
                self.schedule.error = None;
                self.schedule_send(Request::Move { chat, ids, at });
            }
        }
        cx.notify();
    }

    /// Esc закрывает верхнее из своего; `false` — закрывать было нечего.
    pub(super) fn schedule_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let s = &mut self.schedule;
        let closed = s.menu.take().is_some() || s.picker.take().is_some() || s.editing.take().is_some() || s.open.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    /// Кнопка в поле ввода, пока в чате есть запланированные.
    pub(super) fn scheduled_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.selected?;
        self.schedule.lists.get(&chat).filter(|l| !l.is_empty())?;
        Some(mac::icon_button("scheduled-open", IconName::CalendarClock).on_click(cx.listener(move |this, _, _, cx| {
            this.schedule.open = Some(chat);
            this.schedule.error = None;
            this.schedule.deleting = None;
            this.schedule.editing = None;
            // Время и правки могли поменять с телефона.
            this.schedule_send(Request::List { chat });
            cx.notify();
        })))
    }

    /// Всё, что рисуется поверх окна.
    pub(super) fn schedule_layers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Чат сменили — меню и окна к нему не относятся.
        let selected = self.selected;
        let s = &mut self.schedule;
        if s.menu.is_some_and(|(chat, _)| Some(chat) != selected) {
            s.menu = None;
        }
        if s.picker.as_ref().is_some_and(|p| Some(p.chat) != selected) {
            s.picker = None;
        }
        if s.open.is_some_and(|chat| Some(chat) != selected) {
            s.open = None;
            s.editing = None;
        }
        let menu = s.menu_shown.sample("send-menu", s.menu, theme::MENU, window, cx);
        let list = s.list_shown.sample("scheduled-list", s.open, theme::BOX, window, cx);
        let picker = s.picker_shown.sample("schedule-picker", s.picker.clone(), theme::BOX, window, cx);
        let mut out = Vec::new();
        out.extend(menu.map(|((chat, at), shown, open)| motion::layer(self.send_menu_view(chat, at, shown, cx), open)));
        out.extend(list.map(|(chat, shown, open)| motion::layer(self.scheduled_list_view(chat, shown, cx), open)));
        out.extend(picker.map(|(p, shown, open)| motion::layer(self.picker_view(&p, shown, cx), open)));
        out
    }

    fn send_menu_view(&self, chat: i64, at: Point<Pixels>, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let own = self.schedule.own.contains(&chat);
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
        let mut list = div()
            .w(px(240.))
            .py_1()
            .rounded(px(theme::R_BOX))
            .bg(c(theme::PANEL))
            .border_1()
            .border_color(c(theme::BORDER))
            .overflow_hidden();
        if !own {
            list = list.child(item("send-silent", IconName::BellOff, tr("Отправить без звука", "Send without sound")).on_click(cx.listener(
                |this, _, window, cx| {
                    this.schedule.menu = None;
                    this.send_composed(How { silent: true, at: None }, window, cx);
                },
            )));
        }
        let later = if own { tr("Напомнить", "Set a reminder") } else { tr("Отправить позже", "Schedule message") };
        list = list.child(item("send-later", IconName::CalendarClock, later).on_click(cx.listener(move |this, _, window, cx| {
            this.schedule.menu = None;
            this.open_picker(chat, Target::Compose, None, window, cx);
        })));
        let close = cx.listener(|this: &mut Self, _: &MouseDownEvent, _, cx| {
            this.schedule.menu = None;
            cx.notify();
        });
        let card = div()
            .relative()
            .top(px((1.0 - shown) * 8.0))
            .opacity(shown)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        deferred(div().absolute().top_0().left_0().size_full().occlude().on_mouse_down(MouseButton::Left, close).child(
            anchored().anchor(Anchor::BottomRight).position(at - point(px(0.), px(16.))).snap_to_window_with_margin(px(8.)).child(card),
        ))
        .with_priority(10)
        .into_any_element()
    }

    fn picker_view(&self, p: &Picker, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let own = self.schedule.own.contains(&p.chat);
        let moving = matches!(p.target, Target::Move(_));
        let title = match (moving, own) {
            (true, _) => tr("Новое время", "New time"),
            (false, true) => tr("Напомнить", "Set a reminder"),
            (false, false) => tr("Отправить позже", "Schedule message"),
        };
        let close = mac::icon_button("picker-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
            this.schedule.picker = None;
            cx.notify();
        }));

        let now = schedule::now();
        let here = schedule::local(now);
        let first_day = today();
        let at_time = |day: i64, hour: u32| {
            let (year, month, day) = schedule::date_of(day);
            schedule::unix_of(Stamp { year, month, day, hour, minute: 0 })
        };
        let presets = [
            ("in-hour", tr("Через час", "In an hour"), Some((now + 3600 + 59) / 60 * 60)),
            ("tonight", tr("Сегодня в 20:00", "Today at 20:00"), at_time(first_day, 20).filter(|at| *at >= now + schedule::MIN_AHEAD)),
            ("morning", tr("Завтра в 9:00", "Tomorrow at 9:00"), at_time(first_day + 1, 9)),
        ];
        let chips = div().flex().gap_1().children(presets.into_iter().filter_map(|(id, text, at)| {
            let at = at?;
            Some(chip(id, text).on_click(cx.listener(move |this, _, window, cx| this.set_picker(at, window, cx))))
        }));

        let (year, month) = p.month;
        let arrow = |id: &'static str, icon: IconName, by: i32, live: bool, cx: &mut Context<Self>| {
            mac::icon_button(id, icon).opacity(if live { 1.0 } else { 0.3 }).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.schedule.picker.as_mut().filter(|_| live) {
                    let (y, m) = p.month;
                    let index = y * 12 + m as i32 - 1 + by;
                    p.month = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
                    cx.notify();
                }
            }))
        };
        let last_day = first_day + schedule::MAX_AHEAD / 86400 - 1;
        let start = schedule::day_number(year, month, 1);
        let length = i64::from(schedule::days_in_month(year, month));
        let months = div()
            .flex()
            .items_center()
            .justify_between()
            .child(arrow("month-back", IconName::ChevronLeft, -1, start > first_day, cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} {year}", schedule::month_name(month))))
            .child(arrow("month-next", IconName::ChevronRight, 1, start + length <= last_day, cx));
        let cell = || div().flex_1().h(px(30.)).flex().items_center().justify_center().rounded_full().text_sm();
        let names = [("Пн", "Mo"), ("Вт", "Tu"), ("Ср", "We"), ("Чт", "Th"), ("Пт", "Fr"), ("Сб", "Sa"), ("Вс", "Su")];
        let mut grid = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex().children(names.map(|(ru, en)| cell().h(px(20.)).text_xs().text_color(c(theme::SUB)).child(tr(ru, en)))));
        let lead = i64::from(schedule::weekday(start));
        let (on_bg, on_ink) = theme::on_colors();
        for week in 0..6 {
            let mut row = div().flex();
            for column in 0..7 {
                let n = week * 7 + column - lead;
                let day = start + n;
                if n < 0 || n >= length {
                    row = row.child(cell());
                    continue;
                }
                let live = day >= first_day && day <= last_day;
                let chosen = day == p.day;
                let mut d = cell().child((n + 1).to_string());
                if chosen {
                    d = d.bg(c(on_bg)).text_color(c(on_ink));
                } else if !live {
                    d = d.text_color(c(theme::SUB)).opacity(0.4);
                }
                row = row.child(if live {
                    d.id(("day", day as usize))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.8))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(p) = &mut this.schedule.picker {
                                p.day = day;
                                p.error = None;
                                cx.notify();
                            }
                        }))
                        .into_any_element()
                } else {
                    d.into_any_element()
                });
            }
            grid = grid.child(row);
        }

        let time = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_sm().text_color(c(theme::SUB)).child(tr("Время", "Time")))
            .child(mac::field(&p.hour).w(px(76.)))
            .child(":")
            .child(mac::field(&p.minute).w(px(76.)));
        let silent = (!moving && !own).then(|| {
            mac::card(vec![
                mac::row()
                    .id("picker-silent")
                    .cursor_pointer()
                    .child(mac::label(tr("Без звука", "Without sound"), ""))
                    .child(mac::switch(p.silent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(p) = &mut this.schedule.picker {
                            p.silent = !p.silent;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            ])
        });
        let button = match p.at(cx) {
            Some(at) => {
                let words = schedule::when(schedule::local(at), here);
                match (moving, own) {
                    (true, _) => tf!("Перенести на {words}", "Move to {words}"),
                    (false, true) => tf!("Напомнить {words}", "Remind {words}"),
                    (false, false) => tf!("Отправить {words}", "Send {words}"),
                }
            }
            None => title.to_string(),
        };
        let sheet = mac::sheet(360.)
            .child(mac::sheet_header(title, close))
            .child(chips)
            .child(months)
            .child(grid)
            .child(time)
            .children(silent)
            .children(p.error.clone().map(|e| div().text_sm().text_color(c(theme::RED)).child(e)))
            .child(mac::primary("picker-ok", &button).on_click(cx.listener(|this, _, window, cx| this.confirm_picker(window, cx))));
        deferred(mac::overlay_at(sheet, shown)).with_priority(9).into_any_element()
    }

    fn scheduled_list_view(&self, chat: i64, shown: f32, cx: &mut Context<Self>) -> AnyElement {
        let own = self.schedule.own.contains(&chat);
        let entries = schedule::entries(self.schedule.lists.get(&chat).cloned().unwrap_or_default());
        let here = schedule::local(schedule::now());
        let mut list = div().id("scheduled-list").max_h(px(440.)).overflow_y_scroll().flex().flex_col().gap_2();
        if entries.is_empty() {
            list = list.child(mac::note(tr("Здесь пусто.", "Nothing here.")));
        }
        for e in entries {
            list = list.child(self.scheduled_row(chat, e, here, cx));
        }
        let close = mac::icon_button("scheduled-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
            this.schedule.open = None;
            this.schedule.editing = None;
            cx.notify();
        }));
        let title = if own { tr("Напоминания", "Reminders") } else { tr("Запланированные", "Scheduled messages") };
        let sheet = mac::sheet(440.)
            .child(mac::sheet_header(title, close))
            .children(self.schedule.error.clone().map(|e| div().text_sm().text_color(c(theme::RED)).child(e)))
            .child(list);
        deferred(mac::overlay_at(sheet, shown)).with_priority(8).into_any_element()
    }

    fn scheduled_row(&self, chat: i64, e: Entry, here: Stamp, cx: &mut Context<Self>) -> Div {
        let id = e.ids[0];
        let mut head = schedule::when(schedule::local(e.date), here);
        if e.silent {
            head = format!("{head} · {}", tr("без звука", "silent"));
        }
        let card = div().flex_none().p_3().flex().flex_col().gap_1().rounded(px(theme::R_BOX)).bg(c(theme::PANEL));
        let card = card.child(div().text_xs().text_color(c(theme::SUB)).child(head));
        let card = card.children(e.media.clone().map(|m| {
            let m = privacy::preview(privacy::on(), m);
            let count = e.ids.len();
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_sm()
                .text_color(c(theme::DIALOG_TEXT))
                .child(super::mac::icon(gpui_kit::assets::IconName::Paperclip, 14., theme::DIALOG_TEXT))
                .child(if count > 1 { format!("{m} (×{count})") } else { m })
        }));
        if let Some(editing) = self.schedule.editing.as_ref().filter(|x| x.chat == chat && x.id == e.text_id) {
            return card.child(mac::field(&editing.input)).child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .child(action(("edit-cancel", id), tr("Отмена", "Cancel"), theme::SUB).on_click(cx.listener(|this, _, _, cx| {
                        this.schedule.editing = None;
                        cx.notify();
                    })))
                    .child(action(("edit-save", id), tr("Сохранить", "Save"), theme::FG).on_click(cx.listener(|this, _, _, cx| this.save_scheduled(cx)))),
            );
        }
        let card = card.children((!e.text.is_empty()).then(|| {
            div().text_sm().child(privacy::preview(privacy::on(), short(&e.text, 300)))
        }));

        let (ids, at, text_id, text, has_media) = (e.ids.clone(), e.date, e.text_id, e.text.clone(), e.media.is_some());
        let move_ids = ids.clone();
        let now_ids = ids.clone();
        let sure = self.schedule.deleting == Some(id);
        let buttons = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_1()
            .child(action(("sched-edit", id), tr("Изменить текст", "Edit text"), theme::FG).on_click(cx.listener(move |this, _, window, cx| {
                let input = cx.new(|cx| InputState::new(window, cx));
                input.update(cx, |i, cx| {
                    i.set_value(text.clone(), window, cx);
                    i.focus(window, cx);
                });
                cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.save_scheduled(cx);
                    }
                })
                .detach();
                this.schedule.editing = Some(Editing { chat, id: text_id, at, has_media, input });
                this.schedule.error = None;
                cx.notify();
            })))
            .child(action(("sched-time", id), tr("Время", "Time"), theme::FG).on_click(cx.listener(move |this, _, window, cx| {
                this.schedule.error = None;
                this.open_picker(chat, Target::Move(move_ids.clone()), Some(at), window, cx);
            })))
            .child(action(("sched-now", id), tr("Отправить сейчас", "Send now"), theme::FG).on_click(cx.listener(move |this, click, _, cx| {
                if motion::repeated(click) {
                    return;
                }
                this.schedule.error = None;
                this.schedule_send(Request::SendNow { chat, ids: now_ids.clone() });
                cx.notify();
            })))
            .child(
                action(("sched-delete", id), if sure { tr("Точно удалить?", "Really delete?") } else { tr("Удалить", "Delete") }, theme::RED)
                    .on_click(cx.listener(move |this, click, _, cx| {
                        // Двойной щелчок не должен и спросить, и ответить.
                        if motion::repeated(click) {
                            return;
                        }
                        if this.schedule.deleting == Some(id) {
                            this.schedule.deleting = None;
                            this.schedule.error = None;
                            this.schedule_send(Request::Delete { chat, ids: ids.clone() });
                        } else {
                            this.schedule.deleting = Some(id);
                        }
                        cx.notify();
                    })),
            );
        card.child(buttons)
    }

    fn save_scheduled(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.schedule.editing else { return };
        let text = e.input.read(cx).value().to_string();
        if text.trim().is_empty() && !e.has_media {
            self.schedule.error = Some(tr("Пустое сообщение сохранить нельзя.", "An empty message cannot be saved.").into());
        } else {
            let request = Request::Edit { chat: e.chat, id: e.id, text, at: e.at };
            self.schedule.editing = None;
            self.schedule.error = None;
            self.schedule_send(request);
        }
        cx.notify();
    }
}
