//! Окно своих возможностей: раздел настроек «cielgram», подсказка над полем ввода, перевод
//! перед отправкой, двойной щелчок и «был(а) в сети».

use std::collections::{HashMap, HashSet};

use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

use super::{Cielgram, mac};
use crate::{
    calc::{self, Found},
    extras::{self, AvatarShape, DoubleClick, IconSet},
    lang::tr,
    model::{ChatKind, Cmd, Msg},
    rates,
    seen::Seen,
    theme::{self, c},
    translate::LANGUAGES,
};

/// Валюты для выбора «в какую переводить».
const MAIN: [&str; 4] = ["RSD", "RUB", "EUR", "USD"];

/// Неудачный запрос курса повторяется не раньше, чем через столько секунд.
const RETRY: i64 = 60;

/// Перевод набранного, который ещё не отправлен.
struct Draft {
    chat: i64,
    /// Что переводили: если поле поменялось, перевод к нему уже не относится.
    source: String,
    ticket: u64,
    result: Option<Result<String, String>>,
}

#[derive(Default)]
pub(super) struct State {
    seen: HashMap<i64, Seen>,
    rates: Option<rates::Cache>,
    asking: HashSet<String>,
    failed: HashMap<String, i64>,
    draft: Option<Draft>,
    ticket: u64,
    /// Текст сразу после «Вставить»: ответ не предлагается пересчитывать обратно.
    inserted: Option<String>,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Подписи «N минут назад» стареют сами по себе: раз в полминуты перерисовываемся.
pub(super) fn tick(cx: &mut Context<Cielgram>) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
            let alive = this.update(cx, |_, cx| {
                if extras::get().last_seen {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Кнопка выбора одного из вариантов.
fn pill(id: (&'static str, usize), label: &str, chosen: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded(px(theme::R_BUTTON))
        .text_sm()
        .cursor_pointer()
        .text_color(c(theme::FG))
        .when(chosen, |d| d.bg(c(theme::DIALOG_ACTIVE)))
        .child(label.to_string())
}

/// Строка карточки с рядом вариантов под подписью.
fn choice(label: &str, pills: Vec<Stateful<Div>>) -> AnyElement {
    div().px_3().py_2().child(div().child(label.to_string())).child(div().flex().flex_wrap().gap_1().children(pills)).into_any_element()
}

impl Cielgram {
    // ---- настройки ----

    fn extra_toggle(&self, key: &'static str, label: &str, hint: &str, on: bool, set: fn(&mut extras::Extras, bool), cx: &mut Context<Self>) -> AnyElement {
        mac::row()
            .id(key)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                extras::change(|e| set(e, !on));
                this.extras_changed(cx);
            }))
            .child(mac::label(label, hint))
            .child(mac::switch(on))
            .into_any_element()
    }

    fn extras_changed(&mut self, cx: &mut Context<Self>) {
        if !extras::get().translate_button {
            self.extra.draft = None;
        }
        if let Some(chat) = self.selected {
            self.ask_seen(chat);
        }
        // Время в пузырях могло измениться.
        self.refresh_list(false, false, cx);
        cx.notify();
    }

    pub(super) fn extras_cards(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = extras::get();

        let mut input = vec![self.extra_toggle(
            "x-hints",
            tr("Подсказки в поле ввода", "Hints in the message field"),
            tr("Набранный в конце строки пример, сумма в валюте или величина сразу считаются", "A sum, an amount of money or a measure at the end of the line is worked out at once"),
            now.hints,
            |e, v| e.hints = v,
            cx,
        )];
        if now.hints {
            let pills = MAIN
                .iter()
                .enumerate()
                .map(|(i, code)| {
                    let code = *code;
                    pill(("x-cur", i), code, now.currency == code).on_click(cx.listener(move |_, _, _, cx| {
                        extras::change(|e| e.currency = code.into());
                        cx.notify();
                    }))
                })
                .collect();
            input.push(choice(tr("Переводить суммы в", "Convert money into"), pills));
        }

        let mut translation = vec![self.extra_toggle(
            "x-translate",
            tr("Кнопка перевода перед отправкой", "Translate button before sending"),
            tr("Появляется у поля ввода. Перевод сначала показывается, сам не отправляется", "Appears by the message field. The translation is shown first and never sent by itself"),
            now.translate_button,
            |e, v| e.translate_button = v,
            cx,
        )];
        if now.translate_button {
            let pills = LANGUAGES
                .iter()
                .enumerate()
                .map(|(i, (code, name))| {
                    let code = *code;
                    pill(("x-to", i), name, now.translate_to == code).on_click(cx.listener(move |_, _, _, cx| {
                        extras::change(|e| e.translate_to = code.into());
                        cx.notify();
                    }))
                })
                .collect();
            translation.push(choice(tr("Обычно переводить на", "Usually translate into"), pills));
        }

        let actions = [
            (DoubleClick::Nothing, tr("Ничего", "Nothing")),
            (DoubleClick::Reply, tr("Ответить", "Reply")),
            (DoubleClick::Like, "👍"),
            (DoubleClick::Translate, tr("Перевести", "Translate")),
            (DoubleClick::Copy, tr("Копировать", "Copy")),
            (DoubleClick::Edit, tr("Изменить своё", "Edit mine")),
        ];
        let actions = actions
            .into_iter()
            .enumerate()
            .map(|(i, (action, name))| {
                pill(("x-double", i), name, now.double_click == action).on_click(cx.listener(move |_, _, _, cx| {
                    extras::change(|e| e.double_click = action);
                    cx.notify();
                }))
            })
            .collect();

        vec![
            mac::section_title(tr("Поле ввода", "Message field")).into_any_element(),
            mac::card(input).into_any_element(),
            mac::note(tr(
                "Примеры и единицы считаются на этом компьютере. За курсом валют программа обращается в интернет, на frankfurter.dev: уходят только два кода валют (например USD и RSD), без суммы и текста. Дата курса видна в подсказке.",
                "Sums and units are worked out on this computer. For exchange rates the app goes online to frankfurter.dev: only two currency codes are sent (for example USD and RSD), no amount and no text. The hint shows the date of the rate.",
            ))
            .into_any_element(),
            mac::section_title(tr("Перевод", "Translation")).into_any_element(),
            mac::card(translation).into_any_element(),
            mac::note(tr(
                "Переводит сам Telegram: набранный текст уходит ему, когда вы нажимаете кнопку.",
                "Telegram does the translating: the typed text goes to Telegram when you press the button.",
            ))
            .into_any_element(),
            mac::section_title(tr("Сообщения и профиль", "Messages and profile")).into_any_element(),
            mac::card(vec![
                choice(tr("Двойной щелчок по сообщению", "Double click on a message"), actions),
                self.extra_toggle("x-seconds", tr("Время с секундами", "Time with seconds"), "", now.seconds, |e, v| e.seconds = v, cx),
                self.extra_toggle("x-id", tr("ID в профиле", "ID in the profile"), tr("Щелчок по нему копирует", "Click it to copy"), now.show_id, |e, v| e.show_id = v, cx),
                self.extra_toggle(
                    "x-seen",
                    tr("Когда был(а) в сети", "Last seen"),
                    tr("Под именем: «был(а) 5 минут назад». Если человек скрыл время, будет только «недавно»", "Under the name: “last seen 5 min ago”. If the person hides the time, only “recently”"),
                    now.last_seen,
                    |e, v| e.last_seen = v,
                    cx,
                ),
            ])
            .into_any_element(),
        ]
    }

    pub(super) fn custom_cards(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = extras::get();
        let shapes = [(AvatarShape::Circle, tr("Круг", "Circle")), (AvatarShape::Rounded, tr("Скруглённые", "Rounded")), (AvatarShape::Square, tr("Квадрат", "Square"))]
            .into_iter()
            .enumerate()
            .map(|(i, (shape, name))| {
                pill(("x-shape", i), name, now.avatar_shape == shape).on_click(cx.listener(move |this, _, _, cx| {
                    extras::change(|e| e.avatar_shape = shape);
                    this.extras_changed(cx);
                }))
            })
            .collect();
        let radii = extras::BUBBLE_RADII
            .into_iter()
            .enumerate()
            .map(|(i, radius)| {
                pill(("x-radius", i), &radius.to_string(), now.bubble_radius == radius).on_click(cx.listener(move |this, _, _, cx| {
                    extras::change(|e| e.bubble_radius = radius);
                    this.extras_changed(cx);
                }))
            })
            .collect();
        let sets = [(IconSet::Thin, tr("Тонкие", "Thin")), (IconSet::Regular, tr("Обычные", "Regular")), (IconSet::Bold, tr("Жирные", "Bold"))]
            .into_iter()
            .enumerate()
            .map(|(i, (set, name))| {
                pill(("x-icons", i), name, now.icons == set).on_click(cx.listener(move |this, _, _, cx| {
                    extras::change(|e| e.icons = set);
                    this.extras_changed(cx);
                }))
            })
            .collect();
        // Образец: аватарка, пузырь и несколько значков с выбранными настройками.
        let sample = div()
            .px_3()
            .py_3()
            .flex()
            .items_center()
            .gap_3()
            .child(mac::avatar(3, "Анна", None, 44.))
            .child(div().px_3().py(px(6.)).rounded(px(extras::bubble_radius())).bg(c(theme::IN_BG)).child(tr("Привет!", "Hello!")))
            .child(div().flex_1())
            .children([IconName::Bell, IconName::Search, IconName::Send, IconName::Settings].map(|name| mac::icon(name, 20., theme::FG)))
            .into_any_element();
        vec![
            mac::card(vec![sample]).into_any_element(),
            mac::section_title(tr("Форма", "Shape")).into_any_element(),
            mac::card(vec![choice(tr("Аватарки", "Avatars"), shapes), choice(tr("Скругление сообщений", "Message corners"), radii)]).into_any_element(),
            mac::section_title(tr("Значки", "Icons")).into_any_element(),
            mac::card(vec![choice(tr("Набор", "Set"), sets)]).into_any_element(),
            mac::section_title(tr("Движение", "Motion")).into_any_element(),
            mac::card(vec![self.extra_toggle(
                "x-springs",
                tr("Пружинные анимации", "Spring animations"),
                tr("Заработают вместе с плавными анимациями", "Take effect together with the smooth animations"),
                now.springs,
                |e, v| e.springs = v,
                cx,
            )])
            .into_any_element(),
        ]
    }

    // ---- подсказки ----

    /// Полоса с ответом над полем ввода.
    pub(super) fn hint_strip(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let settings = extras::get();
        // Пока открыт перевод, две полосы над полем были бы лишними.
        if !settings.hints || self.editing.is_some() || self.extra.draft.is_some() {
            return None;
        }
        let text = self.compose.read(cx).value().to_string();
        if self.extra.inserted.as_deref() == Some(text.as_str()) {
            return None;
        }
        let found = calc::find(&text, &settings.currency)?;
        let comma = !crate::settings::english();
        // Что показать и что вставить вместо распознанного (`None` — пока нечего).
        let (start, shown, insert) = match found {
            Found::Sum { start, value, append } => {
                let n = calc::number(value, 8, comma);
                let insert = if append { format!("{}{n}", text[start..].trim_end()) } else { n.clone() };
                (start, format!("= {n}"), Some(insert))
            }
            Found::Unit { start, value, unit } => {
                let n = format!("{} {unit}", calc::number(value, 2, comma));
                (start, format!("= {n}"), Some(n))
            }
            Found::Money { start, amount, from, to } => match self.rate(from, to, cx) {
                Some(rate) => {
                    let n = format!("{} {to}", calc::number(amount * rate.rate, 2, comma));
                    let note = tf!("курс на {}", "rate of {}", rate.day());
                    (start, format!("≈ {n}   ·   {note}"), Some(n))
                }
                None if self.extra.failed.contains_key(&rates::key(from, to)) => (start, tr("Курс не получен, нет связи", "No rate, cannot connect").to_string(), None),
                None => (start, tr("Узнаю курс…", "Getting the rate…").to_string(), None),
            },
        };
        let button = insert.map(|insert| {
            let new = format!("{}{insert}", &text[..start]);
            self.pill("hint-insert", tr("Вставить", "Insert"), cx, move |this, window, cx| {
                let new = new.clone();
                this.extra.inserted = Some(new.clone());
                this.compose.update(cx, |s, cx| {
                    s.set_value(new, window, cx);
                    s.focus(window, cx);
                });
                cx.notify();
            })
            .into_any_element()
        });
        Some(
            div().px_3().pb_1().child(
                mac::capsule()
                    .px_4()
                    .py_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(shown))
                    .children(button),
            ),
        )
    }

    /// Курс из кэша; если его нет или он старый, спрашивает в фоне.
    fn rate(&mut self, from: &'static str, to: &'static str, cx: &mut Context<Self>) -> Option<rates::Rate> {
        let key = rates::key(from, to);
        let cache = self.extra.rates.get_or_insert_with(rates::load);
        let have = cache.get(&key).cloned();
        let time = now();
        let waiting = self.extra.failed.get(&key).is_some_and(|t| time - t < RETRY);
        if !have.as_ref().is_some_and(|r| r.fresh(time)) && !waiting && self.extra.asking.insert(key.clone()) {
            cx.spawn(async move |this, cx| {
                let got = cx.background_executor().spawn(async move { rates::fetch(from, to, time) }).await;
                this.update(cx, |this, cx| {
                    this.extra.asking.remove(&key);
                    match got {
                        Ok(rate) => {
                            this.extra.failed.remove(&key);
                            let cache = this.extra.rates.get_or_insert_with(rates::load);
                            cache.insert(key, rate);
                            rates::save(cache);
                        }
                        Err(_) => {
                            this.extra.failed.insert(key, time);
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        have
    }

    // ---- перевод перед отправкой ----

    /// Кнопка в поле ввода: только если включена и есть что переводить.
    pub(super) fn translate_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let empty = self.compose.read(cx).value().trim().is_empty();
        if !extras::get().translate_button || empty || self.editing.is_some() || !self.staged.is_empty() {
            return None;
        }
        Some(mac::icon_button("draft-translate", IconName::Languages).on_click(cx.listener(|this, _, _, cx| {
            if this.extra.draft.take().is_none() {
                this.translate_draft(cx);
            }
            cx.notify();
        })))
    }

    fn translate_draft(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        let source = self.compose.read(cx).value().to_string();
        if source.trim().is_empty() {
            return;
        }
        self.extra.ticket += 1;
        let ticket = self.extra.ticket;
        let lang = crate::translate::known(&extras::get().translate_to);
        let _ = self.tg.cmds.send(Cmd::TranslateText { ticket, text: source.clone(), lang });
        self.extra.draft = Some(Draft { chat, source, ticket, result: None });
        cx.notify();
    }

    pub(super) fn draft_translated(&mut self, ticket: u64, result: Result<String, String>, cx: &mut Context<Self>) {
        if let Some(d) = self.extra.draft.as_mut().filter(|d| d.ticket == ticket) {
            d.result = Some(result);
            cx.notify();
        }
    }

    /// Окошко с переводом над полем ввода.
    pub(super) fn translate_panel(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.extra.draft.as_ref()?;
        // Другой чат или редактирование: перевод больше не про это.
        if self.selected != Some(d.chat) || self.editing.is_some() {
            self.extra.draft = None;
            return None;
        }
        let text = self.compose.read(cx).value().to_string();
        if text.trim().is_empty() {
            self.extra.draft = None;
            return None;
        }
        let stale = text != d.source;
        let result = d.result.clone();
        let chosen = crate::translate::known(&extras::get().translate_to);
        let languages: Vec<_> = LANGUAGES
            .iter()
            .enumerate()
            .map(|(i, (code, name))| {
                let code = *code;
                pill(("draft-lang", i), name, chosen == code).on_click(cx.listener(move |this, _, _, cx| {
                    extras::change(|e| e.translate_to = code.into());
                    this.translate_draft(cx);
                }))
            })
            .collect();
        let body = match &result {
            None => div().text_color(c(theme::SUB)).child(tr("Перевожу…", "Translating…")),
            Some(Ok(done)) => div().child(done.clone()),
            Some(Err(why)) => div().text_color(c(theme::RED)).child(why.clone()),
        };
        let send = match (&result, stale) {
            (Some(Ok(done)), false) => {
                let done = done.clone();
                Some(self.pill("draft-send", tr("Отправить перевод", "Send translation"), cx, move |this, window, cx| {
                    this.send_translation(done.clone(), window, cx);
                }).into_any_element())
            }
            _ => None,
        };
        let again = (stale || matches!(result, Some(Err(_))))
            .then(|| self.pill("draft-again", tr("Перевести заново", "Translate again"), cx, |this, _, cx| this.translate_draft(cx)).into_any_element());
        let close = self.pill("draft-close", tr("Отмена", "Cancel"), cx, |this, _, cx| {
            this.extra.draft = None;
            cx.notify();
        })
        .into_any_element();
        Some(
            div().px_3().pb_1().child(
                div()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(theme::R_BOX))
                    .bg(c(theme::COMPOSE))
                    .border_1()
                    .border_color(c(theme::BORDER))
                    .child(div().flex().flex_wrap().gap_1().children(languages))
                    .child(div().id("draft-text").max_h(px(160.)).overflow_y_scroll().child(body))
                    .child(div().flex().flex_wrap().gap_2().justify_end().child(close).children(again).children(send)),
            ),
        )
    }

    fn send_translation(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.selected else { return };
        self.extra.draft = None;
        self.error = None;
        self.compose.update(cx, |s, cx| s.set_value("", window, cx));
        let reply_to = self.take_reply();
        let _ = self.tg.cmds.send(Cmd::Send { chat, text, reply_to });
        self.picked.set(None);
        cx.notify();
    }

    // ---- двойной щелчок ----

    pub(super) fn double_click(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let action = extras::get().double_click;
        let Some(chat) = self.selected else { return };
        let Some(m) = self.shown.borrow().iter().find(|m| m.id == id).cloned() else { return };
        if !applies(action, &m) {
            return;
        }
        match action {
            DoubleClick::Nothing => {}
            DoubleClick::Reply if crate::migrated::is_old(id) => {}
            DoubleClick::Reply => {
                self.reply = Some(id);
                self.editing = None;
                self.compose.update(cx, |s, cx| s.focus(window, cx));
            }
            DoubleClick::Like => {
                let mine = m.reactions.iter().any(|r| r.emoji == "👍" && r.mine);
                let _ = self.tg.cmds.send(Cmd::React { chat, id, emoji: "👍".into(), remove: mine, recent: false });
            }
            DoubleClick::Translate => self.translate_click(chat, id, &m.text, cx),
            DoubleClick::Copy => cx.write_to_clipboard(ClipboardItem::new_string(m.text.clone())),
            DoubleClick::Edit => {
                self.editing = Some(id);
                self.reply = None;
                let text = crate::markup::unparse(&m.text, &m.spans);
                self.compose.update(cx, |s, cx| {
                    s.set_value(text, window, cx);
                    s.focus(window, cx);
                });
            }
        }
        cx.notify();
    }

    // ---- когда был(а) в сети ----

    /// Спрашивает состояние собеседника в личном чате.
    pub(super) fn ask_seen(&self, chat: i64) {
        let person = self.chats.iter().any(|c| c.id == chat && matches!(c.kind, ChatKind::Contact | ChatKind::NonContact));
        if person && extras::get().last_seen {
            let _ = self.tg.cmds.send(Cmd::Seen { chat });
        }
    }

    pub(super) fn seen_changed(&mut self, chat: i64, seen: Seen, cx: &mut Context<Self>) {
        self.extra.seen.insert(chat, seen);
        if self.selected == Some(chat) {
            cx.notify();
        }
    }

    /// Подпись под именем в шапке чата.
    pub(super) fn seen_line(&self, chat: i64) -> Option<String> {
        if !extras::get().last_seen || crate::privacy::on() {
            return None;
        }
        let person = self.chats.iter().any(|c| c.id == chat && matches!(c.kind, ChatKind::Contact | ChatKind::NonContact));
        let seen = *self.extra.seen.get(&chat).filter(|_| person)?;
        Some(crate::seen::label(seen, now(), crate::model::local_offset_secs()))
    }
}

/// Есть ли смысл в действии для этого сообщения.
fn applies(action: DoubleClick, m: &Msg) -> bool {
    use crate::model::MediaKind::{Other, Sticker};
    // По вложению первый щелчок уже открывает файл: второе действие поверх него лишнее.
    let opens = m.media.as_ref().is_some_and(|x| !matches!(x.kind, Sticker | Other));
    if action == DoubleClick::Nothing || m.service.is_some() || opens {
        return false;
    }
    match action {
        DoubleClick::Copy => !m.text.is_empty(),
        DoubleClick::Translate => !m.text.is_empty() && !m.deleted,
        DoubleClick::Edit => m.outgoing && !m.deleted && !m.text.is_empty(),
        _ => !m.deleted,
    }
}
